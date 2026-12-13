//! TSK-987 -- diffusion en direct (Twitch ou tout serveur RTMP) depuis le client, sans outil video
//! externe. Memes captures que TSK-957 (`Screenshot` a cadence fixe), redimensionnees a la hauteur
//! cible, converties en I420 et encodees en H.264 par `openh264` (logiciel, image cle toutes les
//! 2 s), emballees en messages video FLV (AVCC, en-tete de sequence SPS/PPS) et envoyees par
//! `rml_rtmp` (`connect`, `publish`, `onMetaData`). Une piste AAC silencieuse accompagne la video
//! (Twitch tolere mal l'absence de son). La cle de diffusion vient de `WTF/stream.json` et n'est
//! jamais ecrite dans un journal ni dans le chat. Commande `/stream` (voir `api/quest3d.rs`).

use std::io::{Read, Write};
use std::net::TcpStream;
use rand::Rng;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use quest3d_plateforme::time::{Duration, Instant};

use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use bevy::window::PrimaryWindow;

use crate::diffusion_capture::{CaptureGpu, Demande, ImageCapturee, Remise, TrameDiffusion, VoieDeCapture};
use crate::enregistrement_video::{CaptureEnVol, JetonEnVol};

/// TSK-1428 : trames au plus dans le canal vers le fil de diffusion ; au-dela, la capture est
/// sautee avant d'etre payee.
pub const CAPACITE_DU_CANAL: usize = 4;

/// Reglages (CVars) de la diffusion.
#[derive(Clone, Debug, PartialEq)]
pub struct ReglagesDiffusion {
    /// Images par seconde envoyees (30 par defaut ; Twitch accepte jusqu'a 60).
    pub cadence: u32,
    /// Hauteur cible en pixels (720 par defaut ; largeur deduite du rapport de la fenetre, paire).
    pub hauteur: u32,
    /// Debit video cible en kbit/s (3 000 par defaut ; Twitch conseille 3 000 a 6 000).
    pub debit_kbps: u32,
    /// Son : 0 aucun, 1 piste AAC silencieuse, 2 capture reelle (micro, jeu) ; 2 par defaut.
    pub son: u8,
    /// Debit audio AAC en kbit/s (128 par defaut).
    pub debit_audio_kbps: u32,
    /// Encodeur video : 0 auto (materiel via ffmpeg s'il existe, sinon logiciel), 1 logiciel
    /// (openh264), 2 materiel impose.
    pub encodeur: u8,
    /// Capture audio (micro, son du jeu, gains).
    pub audio: crate::diffusion_audio::ReglagesAudio,
}

impl Default for ReglagesDiffusion {
    fn default() -> Self {
        Self { cadence: 30, hauteur: 720, debit_kbps: 3000, son: 2, debit_audio_kbps: 128, encodeur: 0, audio: Default::default() }
    }
}

impl ReglagesDiffusion {
    pub fn son_silencieux(&self) -> bool {
        self.son >= 1
    }

    /// Le prereglage auquel correspondent les reglages fins, ou `Personnalise`.
    pub fn prereglage(&self) -> Prereglage {
        Prereglage::TOUS.into_iter().find(|p| p.correspond(self)).unwrap_or(Prereglage::Personnalise)
    }
}

/// TSK-1428 : prereglages du direct (CVar `quest3dStreamPreset`) ; les reglages fins restent
/// modifiables ensuite (le prereglage lu devient alors « personnalise »).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prereglage {
    /// 540p, 1 800 kbit/s, AAC 96 kbit/s : machine modeste ou faible debit montant.
    Leger,
    /// 720p, 3 000 kbit/s, AAC 128 kbit/s : le standard Twitch (defaut).
    Equilibre,
    /// 1080p, 6 000 kbit/s, AAC 160 kbit/s : encodeur materiel conseille, 6 Mbit/s montants.
    Qualite,
    Personnalise,
}

impl Prereglage {
    pub const TOUS: [Prereglage; 3] = [Prereglage::Leger, Prereglage::Equilibre, Prereglage::Qualite];

    pub fn depuis_le_numero(n: u8) -> Self {
        match n {
            0 => Self::Leger,
            1 => Self::Equilibre,
            2 => Self::Qualite,
            _ => Self::Personnalise,
        }
    }

    pub fn numero(self) -> u8 {
        match self {
            Self::Leger => 0,
            Self::Equilibre => 1,
            Self::Qualite => 2,
            Self::Personnalise => 3,
        }
    }

    pub fn nom(self) -> &'static str {
        match self {
            Self::Leger => "leger",
            Self::Equilibre => "equilibre",
            Self::Qualite => "qualite",
            Self::Personnalise => "personnalise",
        }
    }

    /// (hauteur, cadence, debit video, debit audio).
    pub fn valeurs(self) -> Option<(u32, u32, u32, u32)> {
        match self {
            Self::Leger => Some((540, 30, 1800, 96)),
            Self::Equilibre => Some((720, 30, 3000, 128)),
            Self::Qualite => Some((1080, 30, 6000, 160)),
            Self::Personnalise => None,
        }
    }

    pub fn appliquer(self, r: &mut ReglagesDiffusion) {
        if let Some((hauteur, cadence, debit, audio)) = self.valeurs() {
            r.hauteur = hauteur;
            r.cadence = cadence;
            r.debit_kbps = debit;
            r.debit_audio_kbps = audio;
        }
    }

    fn correspond(self, r: &ReglagesDiffusion) -> bool {
        self.valeurs() == Some((r.hauteur, r.cadence, r.debit_kbps, r.debit_audio_kbps))
    }
}

/// TSK-1428 : fils internes d'openh264 selon la hauteur du flux (1 jusqu'a 540p, 2 en 720p, 3 en
/// 1080p et au-dela), jamais plus que `coeurs - 2` (au moins 1) : chaque fil en plus prend un
/// coeur aux systemes du jeu.
pub fn fils_de_l_encodeur(hauteur: u32, coeurs: usize) -> u16 {
    let voulu: u16 = if hauteur <= 540 {
        1
    } else if hauteur < 1080 {
        2
    } else {
        3
    };
    let plafond = coeurs.saturating_sub(2).max(1).min(u16::MAX as usize) as u16;
    voulu.min(plafond)
}

/// TSK-1428 : abaisse la priorite du fil courant (le jeu garde la main si la machine sature ;
/// les fils qu'openh264 cree ensuite en heritent sous Linux, Android et macOS). Sans dependance :
/// `setpriority` (nice 10, propre au fil sous Linux et Android), QoS `utility` sous macOS,
/// `THREAD_PRIORITY_BELOW_NORMAL` sous Windows ; rien ailleurs (le web n'a pas la feature `direct`).
pub fn abaisser_la_priorite_du_fil() -> bool {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        unsafe extern "C" {
            fn setpriority(which: std::ffi::c_int, who: std::ffi::c_uint, prio: std::ffi::c_int) -> std::ffi::c_int;
        }
        // PRIO_PROCESS = 0, who = 0 : le fil appelant (la valeur de nice est propre au fil sous Linux).
        unsafe { setpriority(0, 0, 10) == 0 }
    }
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        unsafe extern "C" {
            fn pthread_set_qos_class_self_np(qos: std::ffi::c_uint, relative: std::ffi::c_int) -> std::ffi::c_int;
        }
        const QOS_CLASS_UTILITY: std::ffi::c_uint = 0x11;
        unsafe { pthread_set_qos_class_self_np(QOS_CLASS_UTILITY, 0) == 0 }
    }
    #[cfg(windows)]
    {
        unsafe extern "system" {
            fn GetCurrentThread() -> *mut std::ffi::c_void;
            fn SetThreadPriority(fil: *mut std::ffi::c_void, priorite: std::ffi::c_int) -> std::ffi::c_int;
        }
        const THREAD_PRIORITY_BELOW_NORMAL: std::ffi::c_int = -1;
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) != 0 }
    }
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos", target_os = "ios", windows)))]
    {
        false
    }
}

/// TSK-1428 : un temps mesure par trame (moyenne glissante et maximum), en millisecondes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesure {
    pub n: u64,
    pub moyenne_ms: f64,
    pub max_ms: f64,
}

impl Mesure {
    pub fn ajouter(&mut self, ms: f64) {
        self.n += 1;
        self.moyenne_ms = if self.n == 1 { ms } else { self.moyenne_ms + (ms - self.moyenne_ms) * 0.1 };
        self.max_ms = self.max_ms.max(ms);
    }

    pub fn texte(&self) -> String {
        if self.n == 0 {
            "-".to_string()
        } else {
            format!("{:.1} ms (max {:.1})", self.moyenne_ms, self.max_ms)
        }
    }
}

/// Ce que le fil de diffusion rapporte au jeu.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Statut {
    pub connecte: bool,
    pub trames_envoyees: u64,
    pub trames_perdues: u64,
    pub octets_envoyes: u64,
    pub reconnexions: u32,
    pub erreur: Option<String>,
    pub termine: bool,
    /// Encodeur video retenu et sources audio ouvertes (pour `/stream status`).
    pub encodeur: String,
    pub audio: String,
    /// TSK-1428 : captures sautees avant d'etre faites (canal ou anneau plein, captures en vol),
    /// jetees apres (canal plein a l'arrivee) ; `trames_perdues` : perdues par le fil (connexion).
    pub trames_sautees: u64,
    pub trames_jetees: u64,
    /// Voie de capture (« GPU (calcul) » ou « Screenshot (repli) »).
    pub voie_capture: String,
    /// Fil principal (repli) ou fil de rendu (GPU) pour une capture.
    pub mesure_capture: Mesure,
    /// De la demande de capture a la prise par le fil de diffusion.
    pub mesure_latence: Mesure,
    /// Reduction et conversion I420 sur le fil de diffusion (repli seulement).
    pub mesure_conversion: Mesure,
    pub mesure_encodage: Mesure,
    pub mesure_envoi: Mesure,
    /// TSK-1428 etape 6 : fil son (capture, melange et encodage d'une image AAC), images remises
    /// au fil reseau et jetees (canal plein).
    pub mesure_son: Mesure,
    pub images_audio: u64,
    pub images_audio_jetees: u64,
}

/// Une session en cours.
pub struct SessionDiffusion {
    pub remise: Remise,
    pub statut: Arc<Mutex<Statut>>,
    pub fil: Option<std::thread::JoinHandle<()>>,
    pub debut: f64,
    pub prochaine: u64,
}

#[derive(Resource)]
pub struct Diffusion {
    pub reglages: ReglagesDiffusion,
    pub en_cours: Option<SessionDiffusion>,
    /// Captures `Screenshot` en vol (voie de repli ; voir `JetonEnVol`).
    pub en_vol: Arc<AtomicU32>,
    accumule: f64,
}

impl Default for Diffusion {
    fn default() -> Self {
        Self { reglages: ReglagesDiffusion::default(), en_cours: None, en_vol: Arc::default(), accumule: 0.0 }
    }
}

/// Destination : `rtmp://hote[:port]/application` et la cle de diffusion.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Destination {
    pub url: String,
    pub cle: String,
    /// Chat Twitch : pseudo du compte, jeton OAuth (`oauth:...`), salon (le pseudo par defaut).
    #[serde(default)]
    pub pseudo: String,
    #[serde(default)]
    pub jeton_chat: String,
    #[serde(default)]
    pub chaine: String,
    /// Identifiant d'application Twitch (Client-Id) du jeton, pour EventSub.
    #[serde(default)]
    pub client_id: String,
}

impl Default for Destination {
    fn default() -> Self {
        Self { url: "rtmp://live.twitch.tv/app".to_string(), cle: String::new(), pseudo: String::new(), jeton_chat: String::new(), chaine: String::new(), client_id: String::new() }
    }
}

impl Destination {
    pub fn identite_du_chat(&self) -> crate::diffusion_chat::Identite {
        crate::diffusion_chat::Identite { pseudo: self.pseudo.clone(), jeton: self.jeton_chat.clone(), chaine: self.chaine.clone() }
    }

    pub fn identite_des_evenements(&self) -> crate::diffusion_eventsub::Identite {
        let chaine = if self.chaine.is_empty() { self.pseudo.clone() } else { self.chaine.clone() };
        crate::diffusion_eventsub::Identite { jeton: self.jeton_chat.clone(), client_id: self.client_id.clone(), chaine }
    }
}

/// `WTF/stream.json` (a cote des SavedVariables).
pub fn fichier_de_destination() -> PathBuf {
    crate::chemins::dossier_des_saved_variables().parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("WTF")).join("stream.json")
}

pub fn lire_la_destination() -> Destination {
    let mut d: Destination = quest3d_plateforme::fs::read_to_string(fichier_de_destination()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let secret = lire_le_secret_local();
    d.cle = dechiffrer(&d.cle, secret.as_deref());
    d.jeton_chat = dechiffrer(&d.jeton_chat, secret.as_deref());
    d
}

/// La cle de diffusion et le jeton sont chiffres avec un secret propre a la machine
/// (`WTF/stream.key`, cree au premier enregistrement, lisible par le seul utilisateur sous Unix) :
/// un `stream.json` copie ailleurs ne livre plus la cle en clair.
pub fn ecrire_la_destination(d: &Destination) -> std::io::Result<()> {
    let f = fichier_de_destination();
    if let Some(p) = f.parent() {
        quest3d_plateforme::fs::create_dir_all(p)?;
    }
    let secret = lire_ou_creer_le_secret_local()?;
    let mut copie = d.clone();
    copie.cle = chiffrer(&d.cle, &secret);
    copie.jeton_chat = chiffrer(&d.jeton_chat, &secret);
    quest3d_plateforme::fs::write(f, serde_json::to_string_pretty(&copie).unwrap_or_default())
}

fn fichier_du_secret() -> PathBuf {
    fichier_de_destination().with_file_name("stream.key")
}

fn lire_le_secret_local() -> Option<Vec<u8>> {
    let hex = quest3d_plateforme::fs::read_to_string(fichier_du_secret()).ok()?;
    depuis_l_hexa(hex.trim())
}

fn lire_ou_creer_le_secret_local() -> std::io::Result<Vec<u8>> {
    if let Some(s) = lire_le_secret_local() {
        return Ok(s);
    }
    let mut secret = [0u8; 32];
    rand::rng().fill_bytes(&mut secret);
    let f = fichier_du_secret();
    quest3d_plateforme::fs::write(&f, vers_l_hexa(&secret))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = quest3d_plateforme::fs::set_permissions(&f, quest3d_plateforme::fs::Permissions::from_mode(0o600));
    }
    Ok(secret.to_vec())
}

fn vers_l_hexa(octets: &[u8]) -> String {
    octets.iter().map(|o| format!("{o:02x}")).collect()
}

fn depuis_l_hexa(texte: &str) -> Option<Vec<u8>> {
    if !texte.len().is_multiple_of(2) {
        return None;
    }
    (0..texte.len()).step_by(2).map(|i| u8::from_str_radix(&texte[i..i + 2], 16).ok()).collect()
}

/// Flux de cle SHA-256(secret | nonce | compteur), XOR sur le texte.
fn flux_de_cle(secret: &[u8], nonce: &[u8], longueur: usize) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    let mut sortie = Vec::with_capacity(longueur + 32);
    let mut compteur = 0u32;
    while sortie.len() < longueur {
        let mut h = Sha256::new();
        h.update(secret);
        h.update(nonce);
        h.update(compteur.to_le_bytes());
        sortie.extend_from_slice(&h.finalize());
        compteur += 1;
    }
    sortie.truncate(longueur);
    sortie
}

/// `enc:<nonce hexa 16 octets><texte chiffre hexa>` ; une valeur vide reste vide.
pub fn chiffrer(texte: &str, secret: &[u8]) -> String {
    if texte.is_empty() || texte.starts_with("enc:") {
        return texte.to_string();
    }
    let mut nonce = [0u8; 16];
    rand::rng().fill_bytes(&mut nonce);
    let masque = flux_de_cle(secret, &nonce, texte.len());
    let chiffre: Vec<u8> = texte.bytes().zip(masque).map(|(a, b)| a ^ b).collect();
    format!("enc:{}{}", vers_l_hexa(&nonce), vers_l_hexa(&chiffre))
}

/// L'inverse de `chiffrer` ; une valeur en clair (ancien fichier) est rendue telle quelle.
pub fn dechiffrer(texte: &str, secret: Option<&[u8]>) -> String {
    let Some(hex) = texte.strip_prefix("enc:") else { return texte.to_string() };
    let (Some(secret), Some(octets)) = (secret, depuis_l_hexa(hex)) else { return String::new() };
    if octets.len() < 16 {
        return String::new();
    }
    let (nonce, chiffre) = octets.split_at(16);
    let masque = flux_de_cle(secret, nonce, chiffre.len());
    String::from_utf8(chiffre.iter().zip(masque).map(|(a, b)| a ^ b).collect()).unwrap_or_default()
}

/// `rtmp://hote[:port]/app[/...]` ou `rtmps://` (TLS, port 443 par defaut) -> (hote, port,
/// application, tcUrl). Le TLS se lit sur le prefixe du tcUrl (`est_en_tls`).
pub fn decomposer_l_url(url: &str) -> Option<(String, u16, String, String)> {
    let (reste, tls) = match url.strip_prefix("rtmps://") {
        Some(r) => (r, true),
        None => (url.strip_prefix("rtmp://")?, false),
    };
    let (autorite, chemin) = reste.split_once('/').unwrap_or((reste, "app"));
    let (hote, port) = match autorite.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse::<u16>().ok()?),
        None => (autorite.to_string(), if tls { 443 } else { 1935 }),
    };
    if hote.is_empty() {
        return None;
    }
    let app = chemin.trim_matches('/').to_string();
    let app = if app.is_empty() { "app".to_string() } else { app };
    let schema = if tls { "rtmps" } else { "rtmp" };
    Some((hote.clone(), port, app.clone(), format!("{schema}://{hote}:{port}/{app}")))
}

pub fn est_en_tls(tc_url: &str) -> bool {
    tc_url.starts_with("rtmps://")
}

/// Cle masquee pour les messages : 4 premiers caracteres puis des etoiles.
pub fn cle_masquee(cle: &str) -> String {
    if cle.is_empty() {
        return "(aucune)".to_string();
    }
    let visibles: String = cle.chars().take(4).collect();
    format!("{visibles}{}", "*".repeat(cle.chars().count().saturating_sub(4).min(12)))
}

// ---------------------------------------------------------------------------------------------
// Image : redimensionnement et conversion.

/// Dimensions cibles : hauteur donnee (paire), largeur au rapport de la source, multiple de 8
/// (TSK-1428 : le shader de capture ecrit l'I420 par blocs de 8 x 2 pixels).
pub fn dimensions_cibles(largeur: u32, hauteur: u32, hauteur_cible: u32) -> (u32, u32) {
    if hauteur == 0 || largeur == 0 {
        return (8, 2);
    }
    let h = hauteur_cible.min(hauteur).max(2) & !1;
    let w = ((u64::from(largeur) * u64::from(h) / u64::from(hauteur)) as u32).max(8) & !7;
    (w, h)
}

/// Reduit une image BGRA/RGBA (moyenne de bloc quand on reduit, plus proche voisin sinon) en RGB 8 bits.
/// TSK-1428 : ancien chemin, garde comme reference des tests (`convertir_en_i420` le remplace).
#[cfg(test)]
#[allow(clippy::manual_checked_ops)] // TSK-1417 : trois divisions par le meme compte
pub fn reduire_en_rgb(octets: &[u8], largeur: u32, hauteur: u32, bgra: bool, cible: (u32, u32)) -> Vec<u8> {
    let (cw, ch) = cible;
    let (sw, sh) = (largeur as usize, hauteur as usize);
    let mut sortie = vec![0u8; cw as usize * ch as usize * 3];
    let (r_i, b_i) = if bgra { (2usize, 0usize) } else { (0, 2) };
    for y in 0..ch as usize {
        let y0 = y * sh / ch as usize;
        let y1 = ((y + 1) * sh / ch as usize).max(y0 + 1).min(sh);
        for x in 0..cw as usize {
            let x0 = x * sw / cw as usize;
            let x1 = ((x + 1) * sw / cw as usize).max(x0 + 1).min(sw);
            let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
            for yy in y0..y1 {
                let ligne = yy * sw * 4;
                for xx in x0..x1 {
                    let p = ligne + xx * 4;
                    if p + 3 < octets.len() {
                        r += u32::from(octets[p + r_i]);
                        g += u32::from(octets[p + 1]);
                        b += u32::from(octets[p + b_i]);
                        n += 1;
                    }
                }
            }
            let o = (y * cw as usize + x) * 3;
            if n > 0 {
                sortie[o] = (r / n) as u8;
                sortie[o + 1] = (g / n) as u8;
                sortie[o + 2] = (b / n) as u8;
            }
        }
    }
    sortie
}

// ---------------------------------------------------------------------------------------------
// FLV : messages video (AVCC) et audio (AAC).

/// Type d'une NALU Annex B (sans son code de depart).
fn nalu_sans_code_de_depart(nal: &[u8]) -> &[u8] {
    if nal.starts_with(&[0, 0, 0, 1]) {
        &nal[4..]
    } else if nal.starts_with(&[0, 0, 1]) {
        &nal[3..]
    } else {
        nal
    }
}

/// `AVCDecoderConfigurationRecord` emballe dans un message video FLV (en-tete de sequence).
pub fn message_video_de_sequence(sps: &[u8], pps: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(16 + sps.len() + pps.len());
    m.extend_from_slice(&[0x17, 0x00, 0, 0, 0]);
    m.push(1);
    m.push(sps.get(1).copied().unwrap_or(0x42)); // profil
    m.push(sps.get(2).copied().unwrap_or(0)); // compatibilite
    m.push(sps.get(3).copied().unwrap_or(0x1F)); // niveau
    m.push(0xFF); // longueur des NALU sur 4 octets
    m.push(0xE1); // un SPS
    m.extend_from_slice(&(sps.len() as u16).to_be_bytes());
    m.extend_from_slice(sps);
    m.push(1); // un PPS
    m.extend_from_slice(&(pps.len() as u16).to_be_bytes());
    m.extend_from_slice(pps);
    m
}

/// Message video FLV d'une image : NALU de tranche en AVCC (longueur sur 4 octets), image cle ou non.
pub fn message_video_d_image(nalus: &[&[u8]], image_cle: bool) -> Vec<u8> {
    let mut m = Vec::with_capacity(5 + nalus.iter().map(|n| n.len() + 4).sum::<usize>());
    m.extend_from_slice(&[if image_cle { 0x17 } else { 0x27 }, 0x01, 0, 0, 0]);
    for n in nalus {
        m.extend_from_slice(&(n.len() as u32).to_be_bytes());
        m.extend_from_slice(n);
    }
    m
}

/// Separe les NALU d'une image encodee : (SPS, PPS, tranches), codes de depart retires.
#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
pub fn trier_les_nalus<'a>(nalus: impl Iterator<Item = &'a [u8]>) -> (Option<&'a [u8]>, Option<&'a [u8]>, Vec<&'a [u8]>) {
    let (mut sps, mut pps, mut tranches) = (None, None, Vec::new());
    for n in nalus {
        let n = nalu_sans_code_de_depart(n);
        if n.is_empty() {
            continue;
        }
        match n[0] & 0x1F {
            7 => sps = Some(n),
            8 => pps = Some(n),
            9 | 6 => {} // delimiteur d'unite d'acces, SEI : inutiles en FLV
            _ => tranches.push(n),
        }
    }
    (sps, pps, tranches)
}

/// `AudioSpecificConfig` AAC-LC 48 kHz mono, en message audio FLV (en-tete de sequence).
pub const AUDIO_SEQUENCE: [u8; 4] = [0xAF, 0x00, 0x11, 0x88];
/// Une image AAC-LC muette (mono), 1 024 echantillons.
pub const AUDIO_SILENCE: [u8; 8] = [0xAF, 0x01, 0x00, 0xC8, 0x00, 0x80, 0x23, 0x80];
/// Duree d'une image AAC a 48 kHz, en millisecondes.
pub const AUDIO_PAS_MS: f64 = 1024.0 * 1000.0 / 48_000.0;

// ---------------------------------------------------------------------------------------------
// Le fil de diffusion.

/// Le flux vers le serveur : TCP en clair (`rtmp://`) ou TLS (`rtmps://`, `rustls`).
enum Flux {
    Clair(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

impl Flux {
    fn tcp(&self) -> &TcpStream {
        match self {
            Flux::Clair(t) => t,
            Flux::Tls(s) => s.get_ref(),
        }
    }

    fn set_read_timeout(&self, d: Option<Duration>) -> std::io::Result<()> {
        self.tcp().set_read_timeout(d)
    }
}

impl Read for Flux {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Flux::Clair(t) => t.read(buf),
            Flux::Tls(s) => s.read(buf),
        }
    }
}

impl Write for Flux {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Flux::Clair(t) => t.write(buf),
            Flux::Tls(s) => s.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Flux::Clair(t) => t.flush(),
            Flux::Tls(s) => s.flush(),
        }
    }
}

/// Enveloppe TLS d'une connexion `rtmps://` (racines webpki, comme le chat).
fn envelopper_en_tls(tcp: TcpStream, hote: &str) -> Result<Flux, String> {
    let racines = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = rustls::ClientConfig::builder().with_root_certificates(racines).with_no_client_auth();
    let nom = rustls::pki_types::ServerName::try_from(hote.to_string()).map_err(erreur)?;
    let conn = rustls::ClientConnection::new(Arc::new(config), nom).map_err(erreur)?;
    Ok(Flux::Tls(Box::new(rustls::StreamOwned::new(conn, tcp))))
}

struct Liaison {
    flux: Flux,
    session: rml_rtmp::sessions::ClientSession,
}

fn erreur<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// Envoie les resultats d'une session (paquets sortants) ; les evenements sont rendus.
fn traiter(liaison: &mut Liaison, resultats: Vec<rml_rtmp::sessions::ClientSessionResult>, statut: &Arc<Mutex<Statut>>) -> Result<Vec<rml_rtmp::sessions::ClientSessionEvent>, String> {
    use rml_rtmp::sessions::ClientSessionResult as R;
    let mut evenements = Vec::new();
    for r in resultats {
        match r {
            R::OutboundResponse(p) => {
                liaison.flux.write_all(&p.bytes).map_err(erreur)?;
                if let Ok(mut s) = statut.lock() {
                    s.octets_envoyes += p.bytes.len() as u64;
                }
            }
            R::RaisedEvent(e) => evenements.push(e),
            R::UnhandleableMessageReceived(_) => {}
        }
    }
    Ok(evenements)
}

/// Lit ce que le serveur a envoye (sans bloquer) et le donne a la session.
fn lire_le_serveur(liaison: &mut Liaison, statut: &Arc<Mutex<Statut>>) -> Result<Vec<rml_rtmp::sessions::ClientSessionEvent>, String> {
    let mut tampon = [0u8; 4096];
    let mut evenements = Vec::new();
    loop {
        match liaison.flux.read(&mut tampon) {
            Ok(0) => return Err("connexion fermee par le serveur".to_string()),
            Ok(n) => {
                let resultats = liaison.session.handle_input(&tampon[..n]).map_err(erreur)?;
                evenements.extend(traiter(liaison, resultats, statut)?);
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut => return Ok(evenements),
            Err(e) => return Err(erreur(e)),
        }
    }
}

/// Attend un evenement precis (au plus `delai`).
fn attendre(liaison: &mut Liaison, statut: &Arc<Mutex<Statut>>, delai: Duration, voulu: impl Fn(&rml_rtmp::sessions::ClientSessionEvent) -> Result<bool, String>) -> Result<(), String> {
    let debut = Instant::now();
    while debut.elapsed() < delai {
        for e in lire_le_serveur(liaison, statut)? {
            if voulu(&e)? {
                return Ok(());
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Err("le serveur ne repond pas".to_string())
}

/// Poignee de main, `connect`, `publish`, `onMetaData`.
fn se_connecter(destination: &Destination, reglages: &ReglagesDiffusion, dimensions: (u32, u32), statut: &Arc<Mutex<Statut>>) -> Result<Liaison, String> {
    use rml_rtmp::handshake::{Handshake, HandshakeProcessResult, PeerType};
    use rml_rtmp::sessions::{ClientSessionConfig, ClientSessionEvent as E, PublishRequestType, StreamMetadata};
    let (hote, port, app, tc_url) = decomposer_l_url(&destination.url).ok_or_else(|| format!("url invalide : {}", destination.url))?;
    let adresse = std::net::ToSocketAddrs::to_socket_addrs(&(hote.as_str(), port)).map_err(erreur)?.next().ok_or_else(|| format!("hote inconnu : {hote}"))?;
    let tcp = TcpStream::connect_timeout(&adresse, Duration::from_secs(10)).map_err(erreur)?;
    tcp.set_nodelay(true).map_err(erreur)?;
    tcp.set_read_timeout(Some(Duration::from_secs(10))).map_err(erreur)?;
    tcp.set_write_timeout(Some(Duration::from_secs(10))).map_err(erreur)?;
    let mut flux = if est_en_tls(&tc_url) { envelopper_en_tls(tcp, &hote)? } else { Flux::Clair(tcp) };
    // Poignee de main.
    let mut poignee = Handshake::new(PeerType::Client);
    let p0p1 = poignee.generate_outbound_p0_and_p1().map_err(erreur)?;
    flux.write_all(&p0p1).map_err(erreur)?;
    let mut tampon = [0u8; 4096];
    let reste = loop {
        let n = flux.read(&mut tampon).map_err(erreur)?;
        if n == 0 {
            return Err("poignee de main interrompue".to_string());
        }
        match poignee.process_bytes(&tampon[..n]).map_err(erreur)? {
            HandshakeProcessResult::InProgress { response_bytes } => flux.write_all(&response_bytes).map_err(erreur)?,
            HandshakeProcessResult::Completed { response_bytes, remaining_bytes } => {
                flux.write_all(&response_bytes).map_err(erreur)?;
                break remaining_bytes;
            }
        }
    };
    let mut config = ClientSessionConfig::new();
    config.tc_url = Some(tc_url);
    config.flash_version = "FMLE/3.0 (compatible; Quest3D)".to_string();
    let (session, initiaux) = rml_rtmp::sessions::ClientSession::new(config).map_err(erreur)?;
    let mut liaison = Liaison { flux, session };
    traiter(&mut liaison, initiaux, statut)?;
    if !reste.is_empty() {
        let r = liaison.session.handle_input(&reste).map_err(erreur)?;
        traiter(&mut liaison, r, statut)?;
    }
    liaison.flux.set_read_timeout(Some(Duration::from_millis(20))).map_err(erreur)?;
    // connect.
    let r = liaison.session.request_connection(app).map_err(erreur)?;
    traiter(&mut liaison, vec![r], statut)?;
    attendre(&mut liaison, statut, Duration::from_secs(10), |e| match e {
        E::ConnectionRequestAccepted => Ok(true),
        E::ConnectionRequestRejected { description } => Err(format!("connexion refusee : {description}")),
        _ => Ok(false),
    })?;
    // publish.
    let r = liaison.session.request_publishing(destination.cle.clone(), PublishRequestType::Live).map_err(erreur)?;
    traiter(&mut liaison, vec![r], statut)?;
    attendre(&mut liaison, statut, Duration::from_secs(10), |e| match e {
        E::PublishRequestAccepted => Ok(true),
        E::UnhandleableOnStatusCode { code } if code.contains("Fail") || code.contains("BadName") => Err(format!("publication refusee ({code}) : cle invalide ?")),
        _ => Ok(false),
    })?;
    let mut meta = StreamMetadata::new();
    meta.video_width = Some(dimensions.0);
    meta.video_height = Some(dimensions.1);
    meta.video_codec_id = Some(7);
    meta.video_frame_rate = Some(reglages.cadence as f32);
    meta.video_bitrate_kbps = Some(reglages.debit_kbps);
    if reglages.son_silencieux() {
        meta.audio_codec_id = Some(10);
        meta.audio_sample_rate = Some(48_000);
        meta.audio_channels = Some(if reglages.son >= 2 { 2 } else { 1 });
        meta.audio_is_stereo = Some(reglages.son >= 2);
        meta.audio_bitrate_kbps = Some(if reglages.son >= 2 { reglages.debit_audio_kbps } else { 8 });
    }
    meta.encoder = Some("Quest3D".to_string());
    let r = liaison.session.publish_metadata(&meta).map_err(erreur)?;
    traiter(&mut liaison, vec![r], statut)?;
    if let Ok(mut s) = statut.lock() {
        s.connecte = true;
        s.erreur = None;
    }
    Ok(liaison)
}

/// Premier `ue(v)` (Exp-Golomb) du corps d'une NALU de tranche : `first_mb_in_slice`.
fn premier_mb(nal: &[u8]) -> Option<u32> {
    let corps = nal.get(1..)?;
    let mut bits = corps.iter().flat_map(|b| (0..8).rev().map(move |i| (b >> i) & 1));
    let mut zeros = 0;
    while bits.next()? == 0 {
        zeros += 1;
        if zeros > 31 {
            return None;
        }
    }
    let mut v = 0u32;
    for _ in 0..zeros {
        v = (v << 1) | u32::from(bits.next()?);
    }
    Some((1 << zeros) - 1 + v)
}

/// Decoupe un flux de NALU Annex B en unites d'acces (une image chacune) : une nouvelle image
/// commence a une tranche dont `first_mb_in_slice` vaut 0, ou a un delimiteur (AUD).
#[derive(Default)]
pub struct DecoupeurDUnites {
    courante: Vec<Vec<u8>>,
    a_une_tranche: bool,
}

impl DecoupeurDUnites {
    /// Ajoute une NALU (sans code de depart) ; rend l'unite d'acces terminee, le cas echeant.
    pub fn pousser(&mut self, nal: &[u8]) -> Option<Vec<Vec<u8>>> {
        let &t = nal.first()?;
        let genre = t & 0x1F;
        let est_tranche = matches!(genre, 1..=5);
        let nouvelle_image = if est_tranche { premier_mb(nal) == Some(0) } else { true };
        let mut terminee = None;
        if self.a_une_tranche && nouvelle_image {
            terminee = Some(std::mem::take(&mut self.courante));
            self.a_une_tranche = false;
        }
        self.courante.push(nal.to_vec());
        if est_tranche {
            self.a_une_tranche = true;
        }
        terminee
    }
}

/// Separe un tampon Annex B en NALU (codes de depart retires) ; rend le reste incomplet.
pub fn separer_annex_b(tampon: &[u8]) -> (Vec<Vec<u8>>, Vec<u8>) {
    let mut debuts = Vec::new();
    let mut i = 0;
    while i + 2 < tampon.len() {
        if tampon[i] == 0 && tampon[i + 1] == 0 && tampon[i + 2] == 1 {
            let debut = if i > 0 && tampon[i - 1] == 0 { i - 1 } else { i };
            debuts.push((debut, i + 3));
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut nalus = Vec::new();
    for k in 0..debuts.len() {
        let (_, corps) = debuts[k];
        if let Some(&(fin, _)) = debuts.get(k + 1) {
            if fin > corps {
                nalus.push(tampon[corps..fin].to_vec());
            }
        }
    }
    let reste = debuts.last().map(|&(d, _)| tampon[d..].to_vec()).unwrap_or_else(|| tampon.to_vec());
    (nalus, reste)
}

/// Arguments `ffmpeg` d'un encodeur materiel : I420 brut en entree (TSK-1428 : deux fois moins
/// d'octets dans le tube que le RGB24), H.264 Annex B sur la sortie.
pub fn arguments_ffmpeg_direct(encodeur: &str, dimensions: (u32, u32), reglages: &ReglagesDiffusion) -> Vec<String> {
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "yuv420p", "-s"].iter().map(|s| s.to_string()).collect();
    a.push(format!("{}x{}", dimensions.0, dimensions.1));
    a.extend(["-r".to_string(), reglages.cadence.to_string(), "-i".to_string(), "-".to_string(), "-an".to_string(), "-c:v".to_string(), encodeur.to_string()]);
    let g = (reglages.cadence * 2).to_string();
    let k = format!("{}k", reglages.debit_kbps);
    a.extend(["-g".to_string(), g, "-bf".to_string(), "0".to_string(), "-b:v".to_string(), k.clone(), "-maxrate".to_string(), k, "-bufsize".to_string(), format!("{}k", reglages.debit_kbps * 2), "-pix_fmt".to_string(), "yuv420p".to_string()]);
    let propres: &[&str] = match encodeur {
        "h264_nvenc" => &["-preset", "p4", "-tune", "ll", "-rc", "cbr", "-zerolatency", "1", "-forced-idr", "1"],
        "h264_qsv" => &["-preset", "veryfast", "-look_ahead", "0"],
        "h264_amf" => &["-usage", "lowlatency", "-rc", "cbr"],
        "h264_videotoolbox" => &["-realtime", "1"],
        _ => &[],
    };
    a.extend(propres.iter().map(|s| s.to_string()));
    a.extend(["-flush_packets", "1", "-f", "h264", "-"].iter().map(|s| s.to_string()));
    a
}

/// L'encodeur video du direct.
#[allow(clippy::large_enum_variant)] // TSK-1417 : un encodeur par direct : pas de Box pour ne rien changer
enum EncodeurVideo {
    Logiciel { enc: openh264::encoder::Encoder },
    Ffmpeg { enfant: std::process::Child, nalus: Receiver<Vec<u8>>, decoupeur: DecoupeurDUnites, horodatages: std::collections::VecDeque<u32> },
}

/// Une image encodee : ses NALU (sans code de depart), son horodatage, si c'est une image cle.
struct ImageEncodee {
    nalus: Vec<Vec<u8>>,
    horodatage_ms: u32,
    image_cle: bool,
}

impl EncodeurVideo {
    /// Choisit selon `reglages.encodeur` : materiel par ffmpeg (TSK-986 en detecte la liste) ou openh264.
    fn ouvrir(dimensions: (u32, u32), reglages: &ReglagesDiffusion) -> Result<(Self, String), String> {
        let materiel = || -> Option<(std::path::PathBuf, String)> {
            let ffmpeg = crate::movie_player::trouver_ffmpeg()?;
            let disponibles = crate::enregistrement_video::encodeurs_h264(&ffmpeg);
            let nom = crate::enregistrement_video::encodeur_materiel(&disponibles)?;
            if nom == "h264_vaapi" || nom == "h264_v4l2m2m" {
                return None;
            }
            Some((ffmpeg, nom.to_string()))
        };
        let choix = match reglages.encodeur {
            1 => None,
            2 => Some(materiel().ok_or("aucun encodeur materiel : ffmpeg absent ou sans h264_nvenc/qsv/amf/videotoolbox/mf")?),
            _ => materiel(),
        };
        match choix {
            Some((ffmpeg, nom)) => Self::ouvrir_ffmpeg(&ffmpeg, &nom, dimensions, reglages),
            None => {
                let enc = nouvel_encodeur(dimensions, reglages)?;
                Ok((Self::Logiciel { enc }, format!("openh264 ({} fil(s))", fils_de_l_encodeur(dimensions.1, coeurs()))))
            }
        }
    }

    /// Lance `ffmpeg` avec l'encodeur `nom` et un fil qui decoupe sa sortie Annex B en NALU.
    fn ouvrir_ffmpeg(ffmpeg: &std::path::Path, nom: &str, dimensions: (u32, u32), reglages: &ReglagesDiffusion) -> Result<(Self, String), String> {
        {
            {
                let args = arguments_ffmpeg_direct(nom, dimensions, reglages);
                let mut enfant = std::process::Command::new(ffmpeg).args(&args).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::inherit()).spawn().map_err(|e| format!("ffmpeg ({nom}) : {e}"))?;
                let mut sortie = enfant.stdout.take().ok_or("ffmpeg sans sortie")?;
                let (envoi, nalus) = std::sync::mpsc::channel::<Vec<u8>>();
                std::thread::Builder::new()
                    .name("quest3d-stream-ffmpeg".into())
                    .spawn(move || {
                        let mut reste = Vec::new();
                        let mut tampon = [0u8; 65_536];
                        loop {
                            let n = match sortie.read(&mut tampon) {
                                Ok(0) | Err(_) => break,
                                Ok(n) => n,
                            };
                            reste.extend_from_slice(&tampon[..n]);
                            let (prets, r) = separer_annex_b(&reste);
                            reste = r;
                            for nal in prets {
                                if envoi.send(nal).is_err() {
                                    return;
                                }
                            }
                        }
                    })
                    .map_err(|e| e.to_string())?;
                Ok((Self::Ffmpeg { enfant, nalus, decoupeur: DecoupeurDUnites::default(), horodatages: Default::default() }, format!("ffmpeg {nom}")))
            }
        }
    }

    fn forcer_image_cle(&mut self) {
        if let Self::Logiciel { enc, .. } = self {
            enc.force_intra_frame();
        }
    }

    /// Encode une image I420 (contigue : Y, U, V) ; rend les images pretes (zero, une ou plusieurs
    /// avec ffmpeg).
    fn encoder(&mut self, i420: &[u8], dimensions: (u32, u32), horodatage_ms: u32) -> Result<Vec<ImageEncodee>, String> {
        if i420.len() < crate::diffusion_capture::taille_i420(dimensions.0, dimensions.1) {
            return Err("image I420 tronquee".to_string());
        }
        match self {
            Self::Logiciel { enc } => {
                let (y, u, v) = crate::diffusion_capture::plans_i420(i420, dimensions.0, dimensions.1);
                let (w, h) = (dimensions.0 as usize, dimensions.1 as usize);
                let source = openh264::formats::YUVSlices::new((y, u, v), (w, h), (w, w / 2, w / 2));
                let flux = enc.encode_at(&source, openh264::Timestamp::from_millis(u64::from(horodatage_ms))).map_err(erreur)?;
                let mut nalus = Vec::new();
                for i in 0..flux.num_layers() {
                    if let Some(couche) = flux.layer(i) {
                        for j in 0..couche.nal_count() {
                            if let Some(n) = couche.nal_unit(j) {
                                nalus.push(nalu_sans_code_de_depart(n).to_vec());
                            }
                        }
                    }
                }
                let image_cle = matches!(flux.frame_type(), openh264::encoder::FrameType::IDR | openh264::encoder::FrameType::I);
                Ok(vec![ImageEncodee { nalus, horodatage_ms, image_cle }])
            }
            Self::Ffmpeg { enfant, nalus, decoupeur, horodatages } => {
                let entree = enfant.stdin.as_mut().ok_or("ffmpeg sans entree")?;
                entree.write_all(&i420[..crate::diffusion_capture::taille_i420(dimensions.0, dimensions.1)]).map_err(|e| format!("ffmpeg : {e}"))?;
                horodatages.push_back(horodatage_ms);
                let mut images = Vec::new();
                while let Ok(nal) = nalus.try_recv() {
                    if let Some(unite) = decoupeur.pousser(&nal) {
                        let image_cle = unite.iter().any(|n| n.first().is_some_and(|t| t & 0x1F == 5));
                        let h = horodatages.pop_front().unwrap_or(horodatage_ms);
                        images.push(ImageEncodee { nalus: unite, horodatage_ms: h, image_cle });
                    }
                }
                if let Ok(Some(s)) = enfant.try_wait() {
                    return Err(format!("ffmpeg s'est arrete ({s})"));
                }
                Ok(images)
            }
        }
    }
}

impl Drop for EncodeurVideo {
    fn drop(&mut self) {
        if let Self::Ffmpeg { enfant, .. } = self {
            drop(enfant.stdin.take());
            let _ = enfant.wait();
        }
    }
}

fn coeurs() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4)
}

/// TSK-1428 : reglages d'openh264 pour un jeu en direct. `CameraVideoRealTime` (le mode ecran vise
/// le bureau), complexite basse (le principal reglage vitesse/qualite), images sautees par le
/// controle de debit plutot que mal codees, fils selon la resolution, profil Baseline (ce
/// qu'openh264 produit vraiment) et VUI BT.601 plage limitee (la matrice de la conversion I420).
pub fn configuration_openh264(dimensions: (u32, u32), reglages: &ReglagesDiffusion, coeurs: usize) -> openh264::encoder::EncoderConfig {
    use openh264::encoder::{BitRate, Complexity, EncoderConfig, FrameRate, IntraFramePeriod, Level, Profile, RateControlMode, UsageType, VuiConfig};
    EncoderConfig::new()
        .bitrate(BitRate::from_bps(reglages.debit_kbps.max(200) * 1000))
        .max_frame_rate(FrameRate::from_hz(reglages.cadence.max(1) as f32))
        .rate_control_mode(RateControlMode::Bitrate)
        .usage_type(UsageType::CameraVideoRealTime)
        .complexity(Complexity::Low)
        .intra_frame_period(IntraFramePeriod::from_num_frames(reglages.cadence.max(1) * 2))
        .profile(Profile::Baseline)
        .level(Level::Level_4_1)
        .skip_frames(true)
        .vui(VuiConfig::bt601())
        .num_threads(fils_de_l_encodeur(dimensions.1, coeurs))
}

fn nouvel_encodeur(dimensions: (u32, u32), reglages: &ReglagesDiffusion) -> Result<openh264::encoder::Encoder, String> {
    let config = configuration_openh264(dimensions, reglages, coeurs());
    openh264::encoder::Encoder::with_api_config(openh264::OpenH264API::from_source(), config).map_err(erreur)
}

/// TSK-1428 : horodatage d'une trame dans le flux, en millisecondes depuis le debut de la session :
/// l'instant de la capture (et non celui de l'encodage, qui ajoutait la latence de la file),
/// jamais en arriere de la trame precedente (FLV exige des horodatages croissants).
pub fn horodatage_de_capture(debut: Instant, capturee: Instant, precedent: Option<u32>) -> u32 {
    let ms = capturee.saturating_duration_since(debut).as_millis().min(u128::from(u32::MAX)) as u32;
    match precedent {
        Some(p) if ms <= p => p + 1,
        _ => ms,
    }
}

// ---------------------------------------------------------------------------------------------
// TSK-1428 etape 6 : trois fils relies par un canal borne. Le fil video encode, le fil son capture,
// melange et encode l'AAC, le fil reseau entrelace les deux flux par horodatage, se connecte,
// envoie et se reconnecte. Un producteur ne bloque jamais : canal plein, le paquet est jete et
// compte.

/// Paquets au plus dans le canal vers le fil reseau (~2 s de son et de video a 30 i/s).
pub const CAPACITE_RESEAU: usize = 160;
/// Retard maximal d'un flux sur l'autre avant que l'entrelaceur n'envoie sans l'attendre.
pub const FENETRE_D_ENTRELACEMENT_MS: u32 = 1000;

/// Un message FLV pret a partir, horodate sur l'horloge de la session.
#[derive(Clone, Debug, PartialEq)]
pub enum Paquet {
    /// En-tete de sequence video (SPS/PPS) et dimensions du flux (pour `onMetaData`).
    EnTeteVideo { horodatage_ms: u32, dimensions: (u32, u32), message: Vec<u8> },
    Video { horodatage_ms: u32, message: Vec<u8>, image_cle: bool },
    EnTeteAudio { horodatage_ms: u32, message: Vec<u8> },
    Audio { horodatage_ms: u32, message: Vec<u8> },
}

impl Paquet {
    pub fn horodatage_ms(&self) -> u32 {
        match self {
            Paquet::EnTeteVideo { horodatage_ms, .. } | Paquet::Video { horodatage_ms, .. } | Paquet::EnTeteAudio { horodatage_ms, .. } | Paquet::Audio { horodatage_ms, .. } => *horodatage_ms,
        }
    }

    fn est_video(&self) -> bool {
        matches!(self, Paquet::EnTeteVideo { .. } | Paquet::Video { .. })
    }
}

/// Entrelace video et son par horodatage croissant (ordre attendu par les serveurs RTMP). Tant
/// que les deux files ont un paquet, le plus ancien part ; un flux en retard est attendu au plus
/// `fenetre_ms`. Chaque flux reste monotone (un horodatage en arriere est releve).
pub struct Entrelaceur {
    video: std::collections::VecDeque<Paquet>,
    audio: std::collections::VecDeque<Paquet>,
    avec_son: bool,
    fenetre_ms: u32,
    dernier_video: u32,
    dernier_audio: u32,
}

impl Entrelaceur {
    pub fn nouveau(avec_son: bool, fenetre_ms: u32) -> Self {
        Self { video: Default::default(), audio: Default::default(), avec_son, fenetre_ms, dernier_video: 0, dernier_audio: 0 }
    }

    pub fn pousser(&mut self, p: Paquet) {
        if p.est_video() {
            self.video.push_back(p);
        } else {
            self.audio.push_back(p);
        }
    }

    /// Les paquets qui peuvent partir a `maintenant_ms` (tout, si `vider`).
    pub fn sortir(&mut self, maintenant_ms: u32, vider: bool) -> Vec<Paquet> {
        let mut sortie = Vec::new();
        loop {
            let (v, a) = (self.video.front().map(Paquet::horodatage_ms), self.audio.front().map(Paquet::horodatage_ms));
            let mur = |t: u32| vider || t.saturating_add(self.fenetre_ms) <= maintenant_ms;
            let video_d_abord = match (v, a) {
                (Some(v), Some(a)) => v <= a,
                (Some(v), None) if !self.avec_son || mur(v) => true,
                (None, Some(a)) if mur(a) => false,
                _ => break,
            };
            let mut p = if video_d_abord { self.video.pop_front() } else { self.audio.pop_front() }.expect("file non vide");
            let dernier = if video_d_abord { &mut self.dernier_video } else { &mut self.dernier_audio };
            match &mut p {
                Paquet::EnTeteVideo { horodatage_ms, .. } | Paquet::Video { horodatage_ms, .. } | Paquet::EnTeteAudio { horodatage_ms, .. } | Paquet::Audio { horodatage_ms, .. } => {
                    *horodatage_ms = (*horodatage_ms).max(*dernier);
                    *dernier = *horodatage_ms;
                }
            }
            sortie.push(p);
        }
        sortie
    }
}

/// Ce que partagent les trois fils d'une session.
#[derive(Clone)]
struct Partage {
    debut: Instant,
    statut: Arc<Mutex<Statut>>,
    /// Pose par le fil video a sa fin : le fil son s'arrete et le fil reseau finit.
    arret: Arc<AtomicBool>,
    /// Pose par le fil reseau (reconnexion, paquet perdu) : le fil video force une image cle.
    image_cle_voulue: Arc<AtomicBool>,
}

impl Partage {
    fn maintenant_ms(&self) -> u32 {
        self.debut.elapsed().as_millis().min(u128::from(u32::MAX)) as u32
    }

    fn statut(&self, f: impl FnOnce(&mut Statut)) {
        if let Ok(mut s) = self.statut.lock() {
            f(&mut s);
        }
    }
}

/// Envoie sans attendre ; `Some(false)` canal plein (paquet jete), `None` fil reseau parti.
fn deposer(envoi: &SyncSender<Paquet>, p: Paquet) -> Option<bool> {
    match envoi.try_send(p) {
        Ok(()) => Some(true),
        Err(TrySendError::Full(_)) => Some(false),
        Err(TrySendError::Disconnected(_)) => None,
    }
}

/// Le fil video : encode les trames capturees et remet les messages FLV au fil reseau.
fn fil_video(reception: Receiver<TrameDiffusion>, en_attente: Arc<AtomicUsize>, envoi: SyncSender<Paquet>, reglages: ReglagesDiffusion, partage: Partage) {
    if !abaisser_la_priorite_du_fil() {
        warn!("[stream] priorite du fil de diffusion inchangee");
    }
    let statut = &partage.statut;
    let mut encodeur: Option<EncodeurVideo> = None;
    let mut dimensions = (0u32, 0u32);
    let mut sps_pps: Option<(Vec<u8>, Vec<u8>)> = None;
    let mut en_tete_a_envoyer = true;
    // Apres un paquet jete, les images suivantes dependent de lui : attendre une image cle.
    let mut attendre_image_cle = false;
    let mut dernier_horodatage: Option<u32> = None;
    // Tampon I420 de la voie de repli, reutilise d'une trame a l'autre.
    let mut i420_repli: Vec<u8> = Vec::new();
    'trames: for trame in reception {
        let _ = en_attente.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| Some(n.saturating_sub(1)));
        let latence_ms = Instant::now().saturating_duration_since(trame.capturee).as_secs_f64() * 1000.0;
        let cible = match &trame.image {
            ImageCapturee::Brute { largeur, hauteur, .. } => dimensions_cibles(*largeur, *hauteur, reglages.hauteur),
            ImageCapturee::Gpu(l) => (l.largeur, l.hauteur),
        };
        if cible != dimensions || encodeur.is_none() {
            dimensions = cible;
            match EncodeurVideo::ouvrir(dimensions, &reglages) {
                Ok((e, nom)) => {
                    info!("[stream] encodeur video : {nom}");
                    partage.statut(|s| s.encodeur = nom);
                    encodeur = Some(e);
                }
                Err(e) => {
                    warn!("[stream] encodeur H.264 : {e}");
                    partage.statut(|s| s.erreur = Some(format!("encodeur H.264 : {e}")));
                    break;
                }
            }
            en_tete_a_envoyer = true;
            sps_pps = None;
        }
        let Some(enc) = encodeur.as_mut() else { break };
        if partage.image_cle_voulue.swap(false, Ordering::SeqCst) {
            enc.forcer_image_cle();
        }
        let horodatage_ms = horodatage_de_capture(partage.debut, trame.capturee, dernier_horodatage);
        dernier_horodatage = Some(horodatage_ms);
        let t = Instant::now();
        let mut conversion_ms = None;
        let images = match &trame.image {
            ImageCapturee::Brute { largeur, hauteur, bgra, octets } => {
                crate::diffusion_capture::convertir_en_i420(octets, *largeur, *hauteur, *bgra, dimensions, &mut i420_repli);
                conversion_ms = Some(t.elapsed().as_secs_f64() * 1000.0);
                enc.encoder(&i420_repli, dimensions, horodatage_ms)
            }
            // Encode directement depuis la memoire projetee du tampon GPU.
            ImageCapturee::Gpu(lecture) => lecture.lire(|octets| enc.encoder(octets, dimensions, horodatage_ms)).unwrap_or_else(|| Err("tampon GPU illisible".to_string())),
        };
        let encodage_ms = t.elapsed().as_secs_f64() * 1000.0 - conversion_ms.unwrap_or(0.0);
        // Libere tout de suite l'emplacement GPU.
        let numero = trame.numero;
        drop(trame);
        let images = match images {
            Ok(i) => i,
            Err(e) => {
                warn!("[stream] trame {numero} : {e}");
                partage.statut(|s| s.erreur = Some(format!("trame {numero} : {e}")));
                break;
            }
        };
        partage.statut(|s| {
            s.mesure_latence.ajouter(latence_ms);
            if let Some(c) = conversion_ms {
                s.mesure_conversion.ajouter(c);
            }
            s.mesure_encodage.ajouter(encodage_ms);
        });
        for image in images {
            let (sps, pps, tranches) = trier_les_nalus(image.nalus.iter().map(|n| n.as_slice()));
            if let (Some(a), Some(b)) = (sps, pps) {
                if sps_pps.as_ref().is_none_or(|(x, y)| x != a || y != b) {
                    sps_pps = Some((a.to_vec(), b.to_vec()));
                    en_tete_a_envoyer = true;
                }
            }
            if en_tete_a_envoyer {
                let Some((a, b)) = sps_pps.as_ref() else {
                    enc.forcer_image_cle();
                    continue;
                };
                match deposer(&envoi, Paquet::EnTeteVideo { horodatage_ms: image.horodatage_ms, dimensions, message: message_video_de_sequence(a, b) }) {
                    Some(true) => en_tete_a_envoyer = false,
                    Some(false) => {
                        statut.lock().map(|mut s| s.trames_jetees += 1).ok();
                        attendre_image_cle = true;
                        enc.forcer_image_cle();
                        continue;
                    }
                    None => break 'trames,
                }
            }
            if tranches.is_empty() {
                continue;
            }
            if attendre_image_cle && !image.image_cle {
                statut.lock().map(|mut s| s.trames_jetees += 1).ok();
                continue;
            }
            match deposer(&envoi, Paquet::Video { horodatage_ms: image.horodatage_ms, message: message_video_d_image(&tranches, image.image_cle), image_cle: image.image_cle }) {
                Some(true) => attendre_image_cle = false,
                Some(false) => {
                    statut.lock().map(|mut s| s.trames_jetees += 1).ok();
                    attendre_image_cle = true;
                    enc.forcer_image_cle();
                }
                None => break 'trames,
            }
        }
    }
    partage.arret.store(true, Ordering::SeqCst);
    drop(encodeur);
}

/// Le fil son : capture (micro, jeu), melange, encodage AAC, une image toutes les 21,3 ms sur
/// l'horloge de la session. Sans encodeur, la trame muette fixe ; `son == 0`, le fil n'existe pas.
fn fil_du_son(envoi: SyncSender<Paquet>, reglages: ReglagesDiffusion, partage: Partage) {
    use crate::diffusion_audio::{self as audio, EncodeurAac, IMAGE_AAC, VOIES};
    abaisser_la_priorite_du_fil();
    // Sans encodeur (ffmpeg absent), ni capture ni AAC : la trame muette fixe, et la raison.
    let mut aac = None;
    let mut sans_son = String::new();
    if reglages.son >= 2 {
        match EncodeurAac::nouveau(reglages.debit_audio_kbps) {
            Ok(e) => aac = Some(e),
            Err(e) => {
                warn!("[stream] encodeur AAC indisponible ({e}) : piste muette fixe");
                sans_son = format!(" ; {e}");
            }
        }
    }
    let capture = aac.is_some().then(|| audio::Capture::ouvrir(&reglages.audio));
    partage.statut(|s| {
        s.audio = match &capture {
            Some(c) => format!("{} (AAC ffmpeg)", c.description),
            None => format!("silence (trame fixe){sans_son}"),
        }
    });
    let en_tete = match aac.as_ref() {
        Some(e) => audio::message_audio_de_sequence(&e.asc),
        None => AUDIO_SEQUENCE.to_vec(),
    };
    let mut en_tete_envoye = false;
    let mut prochain_ms = f64::from(partage.maintenant_ms());
    // Horodatages des images donnees a ffmpeg, dans l'ordre (il les rend avec du retard).
    let mut horodatages = std::collections::VecDeque::new();
    while !partage.arret.load(Ordering::SeqCst) {
        // Une image AAC par pas ecoule (rattrape le retard si le fil a ete suspendu).
        while prochain_ms + AUDIO_PAS_MS <= f64::from(partage.maintenant_ms()) {
            horodatages.push_back(prochain_ms as u32);
            prochain_ms += AUDIO_PAS_MS;
            let t = Instant::now();
            let messages = match aac.as_mut() {
                Some(e) => {
                    let pcm = match capture.as_ref().and_then(|c| c.melangeur.lock().ok()) {
                        Some(mut mel) => mel.tirer(IMAGE_AAC),
                        None => vec![0i16; IMAGE_AAC * VOIES],
                    };
                    match e.encoder(&pcm) {
                        Ok(images) => images.iter().map(|b| audio::message_audio_d_image(b)).collect(),
                        Err(err) => {
                            // L'en-tete AAC stereo est deja parti : la trame muette (mono) ne s'y
                            // decode pas ; on n'envoie plus rien et le direct continue sans son.
                            warn!("[stream] AAC : {err} ; le direct continue sans son");
                            partage.statut(|s| s.audio = format!("coupe ({err})"));
                            return;
                        }
                    }
                }
                None => vec![AUDIO_SILENCE.to_vec()],
            };
            let son_ms = t.elapsed().as_secs_f64() * 1000.0;
            partage.statut(|s| s.mesure_son.ajouter(son_ms));
            for message in messages {
                let horodatage_ms = horodatages.pop_front().unwrap_or(prochain_ms as u32);
                if !en_tete_envoye {
                    match deposer(&envoi, Paquet::EnTeteAudio { horodatage_ms, message: en_tete.clone() }) {
                        Some(ok) => en_tete_envoye = ok,
                        None => return,
                    }
                }
                let depose = deposer(&envoi, Paquet::Audio { horodatage_ms, message });
                partage.statut(|s| match depose {
                    Some(true) => s.images_audio += 1,
                    _ => s.images_audio_jetees += 1,
                });
                if depose.is_none() {
                    return;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Le fil reseau : entrelace, se connecte (5 tentatives espacees de 3 s), envoie, se reconnecte.
fn fil_reseau(reception: Receiver<Paquet>, destination: Destination, reglages: ReglagesDiffusion, partage: Partage) {
    use rml_rtmp::time::RtmpTimestamp;
    let statut = &partage.statut;
    let mut entrelaceur = Entrelaceur::nouveau(reglages.son_silencieux(), FENETRE_D_ENTRELACEMENT_MS);
    let mut liaison: Option<Liaison> = None;
    let mut en_tete_video: Option<Paquet> = None;
    let mut en_tete_audio: Option<Paquet> = None;
    let mut attendre_image_cle = true;
    let mut tentatives = 0u32;
    let mut derniere_tentative = Instant::now() - Duration::from_secs(10);
    let mut fini = false;
    let signaler = |e: String| {
        warn!("[stream] {e}");
        partage.statut(|s| {
            s.erreur = Some(e);
            s.connecte = false;
        });
    };
    // Publie un paquet (les en-tetes sont gardes pour les reconnexions).
    let publier = |l: &mut Liaison, p: &Paquet| -> Result<(), String> {
        let r = match p {
            Paquet::EnTeteVideo { horodatage_ms, message, .. } => l.session.publish_video_data(bytes::Bytes::from(message.clone()), RtmpTimestamp::new(*horodatage_ms), false),
            Paquet::Video { horodatage_ms, message, image_cle } => l.session.publish_video_data(bytes::Bytes::from(message.clone()), RtmpTimestamp::new(*horodatage_ms), !image_cle),
            Paquet::EnTeteAudio { horodatage_ms, message } | Paquet::Audio { horodatage_ms, message } => l.session.publish_audio_data(bytes::Bytes::from(message.clone()), RtmpTimestamp::new(*horodatage_ms), false),
        }
        .map_err(erreur)?;
        traiter(l, vec![r], statut).map(|_| ())
    };
    while !fini {
        match reception.recv_timeout(Duration::from_millis(10)) {
            Ok(p) => entrelaceur.pousser(p),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => fini = true,
        }
        while let Ok(p) = reception.try_recv() {
            entrelaceur.pousser(p);
        }
        let t = Instant::now();
        let mut envoyes = 0u32;
        for p in entrelaceur.sortir(partage.maintenant_ms(), fini) {
            match &p {
                Paquet::EnTeteVideo { .. } => en_tete_video = Some(p.clone()),
                Paquet::EnTeteAudio { .. } => en_tete_audio = Some(p.clone()),
                _ => {}
            }
            let image_cle = matches!(p, Paquet::Video { image_cle: true, .. });
            if let Some(l) = liaison.as_mut() {
                if matches!(p, Paquet::Video { .. }) && attendre_image_cle && !image_cle {
                    statut.lock().map(|mut s| s.trames_perdues += 1).ok();
                    continue;
                }
                match publier(l, &p) {
                    Ok(()) => {
                        envoyes += 1;
                        if matches!(p, Paquet::Video { .. }) {
                            attendre_image_cle = false;
                            statut.lock().map(|mut s| s.trames_envoyees += 1).ok();
                        }
                    }
                    Err(e) => {
                        signaler(format!("envoi : {e}"));
                        liaison = None;
                    }
                }
            } else if matches!(p, Paquet::Video { .. }) {
                statut.lock().map(|mut s| s.trames_perdues += 1).ok();
            }
        }
        if envoyes > 0 && liaison.is_some() {
            partage.statut(|s| s.mesure_envoi.ajouter(t.elapsed().as_secs_f64() * 1000.0));
        }
        // Accuses et pings du serveur (attend au plus le delai de lecture, 20 ms).
        if let Some(l) = liaison.as_mut() {
            if let Err(e) = lire_le_serveur(l, statut) {
                signaler(e);
                liaison = None;
            }
        }
        // Connexion : il faut les dimensions du flux (premier en-tete video).
        let Some(Paquet::EnTeteVideo { dimensions, .. }) = en_tete_video.as_ref() else { continue };
        if liaison.is_some() || fini || derniere_tentative.elapsed() < Duration::from_secs(3) {
            continue;
        }
        if tentatives >= 5 {
            signaler("diffusion abandonnee apres 5 tentatives".to_string());
            break;
        }
        derniere_tentative = Instant::now();
        tentatives += 1;
        match se_connecter(&destination, &reglages, *dimensions, statut) {
            Ok(mut l) => {
                info!("[stream] en direct vers {} ({}x{}, {} i/s, {} kbit/s)", destination.url, dimensions.0, dimensions.1, reglages.cadence, reglages.debit_kbps);
                // Les en-tetes de sequence d'abord, puis la video a partir d'une image cle.
                let entetes = [en_tete_video.as_ref(), en_tete_audio.as_ref()];
                match entetes.into_iter().flatten().try_for_each(|p| publier(&mut l, p)) {
                    Ok(()) => liaison = Some(l),
                    Err(e) => signaler(format!("en-tetes : {e}")),
                }
                attendre_image_cle = true;
                partage.image_cle_voulue.store(true, Ordering::SeqCst);
                if tentatives > 1 {
                    partage.statut(|s| s.reconnexions += 1);
                }
            }
            Err(e) => signaler(format!("connexion (tentative {tentatives}) : {e}")),
        }
    }
    if let Some(mut l) = liaison.take() {
        if let Ok(r) = l.session.stop_publishing() {
            let _ = traiter(&mut l, r, statut);
        }
    }
    partage.arret.store(true, Ordering::SeqCst);
    let audio = partage.statut.lock().map(|s| s.images_audio).unwrap_or(0);
    partage.statut(|s| {
        s.connecte = false;
        s.termine = true;
    });
    info!("[stream] diffusion terminee ({audio} images audio)");
}

/// TSK-1428 : la ligne de mesures de `/stream status`, par fil.
pub fn texte_des_mesures(s: &Statut) -> String {
    format!(
        "capture {} : {} ; fil video : attente {}, conversion {}, encodage {} ; fil son : encodage {}, {} images, {} jetees ; fil reseau : envoi {} ; trames sautees {}, jetees {}, perdues {}",
        if s.voie_capture.is_empty() { "(aucune encore)" } else { &s.voie_capture },
        s.mesure_capture.texte(),
        s.mesure_latence.texte(),
        s.mesure_conversion.texte(),
        s.mesure_encodage.texte(),
        s.mesure_son.texte(),
        s.images_audio,
        s.images_audio_jetees,
        s.mesure_envoi.texte(),
        s.trames_sautees,
        s.trames_jetees,
        s.trames_perdues
    )
}

impl Diffusion {
    pub fn demarrer(&mut self, destination: Destination, maintenant: f64) -> Result<(), String> {
        if destination.cle.trim().is_empty() {
            return Err("aucune cle de diffusion : /stream key <cle>".to_string());
        }
        decomposer_l_url(&destination.url).ok_or_else(|| format!("url invalide : {}", destination.url))?;
        let (envoi, reception) = sync_channel::<TrameDiffusion>(CAPACITE_DU_CANAL);
        let statut = Arc::new(Mutex::new(Statut::default()));
        let en_attente: Arc<AtomicUsize> = Arc::default();
        let reglages = self.reglages.clone();
        let attente = en_attente.clone();
        // TSK-1428 : horloge de la session, commune aux trames (instant de capture) et au son.
        let partage = Partage { debut: Instant::now(), statut: statut.clone(), arret: Arc::default(), image_cle_voulue: Arc::default() };
        let (envoi_reseau, reception_reseau) = sync_channel::<Paquet>(CAPACITE_RESEAU);
        let lancer = |nom: &str, f: Box<dyn FnOnce() + Send>| std::thread::Builder::new().name(nom.into()).spawn(f).map_err(|e| e.to_string());
        // Le fil reseau finit le dernier (quand video et son ont lache le canal) : c'est lui qu'on suit.
        let (r, p) = (reglages.clone(), partage.clone());
        let fil = lancer("quest3d-stream-reseau", Box::new(move || fil_reseau(reception_reseau, destination, r, p)))?;
        if reglages.son_silencieux() {
            let (e, r, p) = (envoi_reseau.clone(), reglages.clone(), partage.clone());
            lancer("quest3d-stream-son", Box::new(move || fil_du_son(e, r, p)))?;
        }
        lancer("quest3d-stream", Box::new(move || fil_video(reception, attente, envoi_reseau, reglages, partage)))?;
        self.en_cours = Some(SessionDiffusion { remise: Remise { envoi, en_attente, statut: statut.clone() }, statut, fil: Some(fil), debut: maintenant, prochaine: 0 });
        self.accumule = 0.0;
        Ok(())
    }

    /// TSK-1428 : ferme le canal et rend la main aussitot. Le fil finit seul (fin de publication,
    /// arret d'ffmpeg) ; s'il est coince dans une ecriture reseau (delai 10 s), le jeu ne gele plus.
    pub fn arreter(&mut self, maintenant: f64) -> Option<(Statut, f64)> {
        self.arreter_en_attendant(maintenant, Duration::ZERO)
    }

    /// Comme `arreter`, en laissant au fil au plus `delai` pour finir (sortie du jeu : la fin de
    /// publication part si le reseau repond). Le fil n'est jamais joint au-dela : il est detache.
    pub fn arreter_en_attendant(&mut self, maintenant: f64, delai: Duration) -> Option<(Statut, f64)> {
        let mut s = self.en_cours.take()?;
        drop(s.remise);
        if let Some(fil) = s.fil.take() {
            let debut = Instant::now();
            while !fil.is_finished() && debut.elapsed() < delai {
                std::thread::sleep(Duration::from_millis(5));
            }
            if fil.is_finished() {
                let _ = fil.join();
            } else {
                // Detache : le fil se termine de lui-meme a la fin de son operation en cours.
                drop(fil);
            }
        }
        let statut = s.statut.lock().map(|x| x.clone()).unwrap_or_default();
        Some((statut, maintenant - s.debut))
    }

    pub fn statut(&self) -> Option<Statut> {
        self.en_cours.as_ref().and_then(|s| s.statut.lock().ok().map(|x| x.clone()))
    }

    /// Vrai si une capture est due (cadence fixe, au plus une par trame rendue).
    pub fn capture_due(&mut self, dt: f64) -> bool {
        if self.en_cours.is_none() {
            return false;
        }
        self.accumule += dt;
        let pas = 1.0 / f64::from(self.reglages.cadence.max(1));
        if self.accumule >= pas {
            self.accumule = (self.accumule - pas).min(pas);
            return true;
        }
        false
    }
}

// ---------------------------------------------------------------------------------------------
// Systemes.

/// `/stream key <cle>|url <url>|start|stop|status` (intentions `stream` venues de Lua).
pub fn commandes_system(
    time: Res<Time<Real>>,
    mut diffusion: ResMut<Diffusion>,
    mut chat_twitch: ResMut<crate::diffusion_chat::ChatTwitch>,
    mut evenements_twitch: ResMut<crate::diffusion_eventsub::EvenementsTwitch>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut chat: Option<ResMut<crate::chat_ui::ChatLog>>,
) {
    let Some(rt) = lua_runtime.as_ref() else { return };
    let Ok(engine) = rt.0.read() else { return };
    let mut ordres = Vec::new();
    {
        let mut st = engine.state.write();
        st.intentions_quest3d.retain(|(c, a)| {
            if c == "stream" {
                ordres.push(a.clone());
                false
            } else if c == "twitch" {
                ordres.push(format!("say {a}"));
                false
            } else {
                true
            }
        });
    }
    drop(engine);
    for ordre in ordres {
        let (verbe, reste) = ordre.split_once(char::is_whitespace).map(|(a, b)| (a, b.trim())).unwrap_or((ordre.as_str(), ""));
        let message = match verbe {
            "key" => {
                let mut d = lire_la_destination();
                d.cle = reste.to_string();
                match ecrire_la_destination(&d) {
                    Ok(()) => format!("cle enregistree ({}) dans {}", cle_masquee(&d.cle), fichier_de_destination().display()),
                    Err(e) => format!("cle non enregistree : {e}"),
                }
            }
            "url" => {
                let mut d = lire_la_destination();
                d.url = if reste.is_empty() { Destination::default().url } else { reste.to_string() };
                match (decomposer_l_url(&d.url), ecrire_la_destination(&d)) {
                    (None, _) => format!("url invalide : {} (attendu rtmp://hote[:port]/app ou rtmps://)", d.url),
                    (_, Err(e)) => format!("url non enregistree : {e}"),
                    _ => format!("destination : {}", d.url),
                }
            }
            "token" | "nick" | "channel" | "clientid" => {
                let mut d = lire_la_destination();
                match verbe {
                    "token" => d.jeton_chat = reste.to_string(),
                    "nick" => d.pseudo = reste.to_string(),
                    "clientid" => d.client_id = reste.to_string(),
                    _ => d.chaine = reste.trim_start_matches('#').to_string(),
                }
                match ecrire_la_destination(&d) {
                    Ok(()) => format!("chat Twitch : pseudo {}, salon {}, jeton {}", if d.pseudo.is_empty() { "(aucun)" } else { &d.pseudo }, if d.chaine.is_empty() { "(le pseudo)" } else { &d.chaine }, cle_masquee(&d.jeton_chat)),
                    Err(e) => format!("non enregistre : {e}"),
                }
            }
            "events" => match reste {
                "off" => {
                    if evenements_twitch.arreter() { "evenements Twitch fermes".to_string() } else { "evenements Twitch deja fermes".to_string() }
                }
                _ => {
                    if evenements_twitch.en_cours.is_some() {
                        "evenements Twitch deja ouverts".to_string()
                    } else {
                        match evenements_twitch.demarrer(lire_la_destination().identite_des_evenements()) {
                            Ok(()) => "connexion aux evenements Twitch (EventSub)...".to_string(),
                            Err(e) => format!("evenements Twitch : {e}"),
                        }
                    }
                }
            },
            "chat" => match reste {
                "off" => {
                    if chat_twitch.arreter() { "chat Twitch ferme".to_string() } else { "chat Twitch deja ferme".to_string() }
                }
                _ => {
                    if chat_twitch.en_cours.is_some() {
                        "chat Twitch deja ouvert".to_string()
                    } else {
                        match chat_twitch.demarrer(lire_la_destination().identite_du_chat()) {
                            Ok(()) => "connexion au chat Twitch...".to_string(),
                            Err(e) => format!("chat Twitch : {e}"),
                        }
                    }
                }
            },
            "say" => match chat_twitch.envoyer(reste) {
                Ok(()) => {
                    if let Some(c) = chat.as_deref_mut() {
                        let d = lire_la_destination();
                        c.push(crate::chat_ui::ChatMessageEntry {
                            sender_name: if d.pseudo.is_empty() { "Vous".to_string() } else { d.pseudo },
                            sender_guid: 0,
                            channel_name: Some("Twitch".to_string()),
                            text: reste.to_string(),
                            chat_type: quest3d_net::world::chat::CHAT_MSG_CHANNEL,
                            color: Color::srgb(0.6, 0.4, 1.0),
                            timestamp: crate::chat_ui::chrono_lite_timestamp(),
                        });
                    }
                    continue;
                }
                Err(e) => e,
            },
            "start" => {
                if diffusion.en_cours.is_some() {
                    "deja en direct".to_string()
                } else {
                    let d = lire_la_destination();
                    match diffusion.demarrer(d.clone(), time.elapsed_secs_f64()) {
                        Ok(()) => {
                            let chat_msg = if chat_twitch.en_cours.is_none() && !d.jeton_chat.is_empty() && !d.pseudo.is_empty() {
                                match chat_twitch.demarrer(d.identite_du_chat()) {
                                    Ok(()) => " ; chat Twitch en connexion",
                                    Err(_) => "",
                                }
                            } else {
                                ""
                            };
                            let r = &diffusion.reglages;
                            format!("connexion a {} (prereglage {}, {}p, {} i/s, {} kbit/s, cle {}){chat_msg}...", d.url, r.prereglage().nom(), r.hauteur, r.cadence, r.debit_kbps, cle_masquee(&d.cle))
                        }
                        Err(e) => format!("impossible de demarrer : {e}"),
                    }
                }
            }
            "stop" => {
                chat_twitch.arreter();
                match diffusion.arreter(time.elapsed_secs_f64()) {
                    Some((s, duree)) => format!("diffusion arretee apres {duree:.0} s : {} images envoyees, {} sautees, {} jetees, {} perdues, {:.1} Mo", s.trames_envoyees, s.trames_sautees, s.trames_jetees, s.trames_perdues, s.octets_envoyes as f64 / 1e6),
                    None => "aucune diffusion en cours".to_string(),
                }
            }
            _ => match diffusion.statut() {
                Some(s) => {
                    let duree = time.elapsed_secs_f64() - diffusion.en_cours.as_ref().map(|x| x.debut).unwrap_or(0.0);
                    let debit = if duree > 0.0 { s.octets_envoyes as f64 * 8.0 / duree / 1000.0 } else { 0.0 };
                    format!(
                        "{} : {} images, {debit:.0} kbit/s, {} reconnexion(s), video {}, son {}{} ; {}{}",
                        if s.connecte { "en direct" } else { "connexion..." },
                        s.trames_envoyees,
                        s.reconnexions,
                        s.encodeur,
                        s.audio,
                        if chat_twitch.en_cours.as_ref().is_some_and(|c| c.connecte) { ", chat Twitch ouvert" } else { "" },
                        texte_des_mesures(&s),
                        s.erreur.as_ref().map(|e| format!(" ; derniere erreur : {e}")).unwrap_or_default()
                    )
                }
                None => {
                    let d = lire_la_destination();
                    format!("hors ligne ; destination {} ; cle {}", d.url, cle_masquee(&d.cle))
                }
            },
        };
        info!("[stream] {message}");
        if let Some(chat) = chat.as_deref_mut() {
            chat.push_system(&format!("Direct : {message}"));
        }
    }
}

/// Capture a cadence fixe ; termine la session si le fil s'est arrete (erreur definitive).
/// TSK-1428 : voie GPU, le fil principal ne fait que deposer une demande (aucune copie d'image) ;
/// voie de repli, `Screenshot` comme avant, avec le jeton `JetonEnVol` et sans capture quand le
/// canal est plein.
pub fn capturer_system(
    mut commands: Commands,
    time: Res<Time<Real>>,
    mut diffusion: ResMut<Diffusion>,
    capture_gpu: Option<Res<CaptureGpu>>,
    fenetre: Query<Entity, With<PrimaryWindow>>,
    mut chat: Option<ResMut<crate::chat_ui::ChatLog>>,
) {
    if let Some(s) = diffusion.statut() {
        if s.termine {
            let message = format!("diffusion interrompue{}", s.erreur.map(|e| format!(" : {e}")).unwrap_or_default());
            warn!("[stream] {message}");
            if let Some(chat) = chat.as_deref_mut() {
                chat.push_system(&format!("Direct : {message}"));
            }
            diffusion.arreter(time.elapsed_secs_f64());
        }
    }
    if let Some(c) = capture_gpu.as_deref() {
        let actif = diffusion.en_cours.is_some();
        c.0.actif.store(actif, Ordering::SeqCst);
        if !actif {
            if let Ok(mut d) = c.0.demande.lock() {
                d.take();
            }
        }
    }
    if !diffusion.capture_due(time.delta_secs_f64()) {
        return;
    }
    let voie = capture_gpu.as_deref().map(CaptureGpu::voie).unwrap_or(VoieDeCapture::Repli);
    let hauteur = diffusion.reglages.hauteur;
    let en_vol = diffusion.en_vol.clone();
    let Some(session) = diffusion.en_cours.as_mut() else { return };
    // Le fil ne suivra pas : la capture n'est pas faite (elle ne coute rien).
    if session.remise.sature(CAPACITE_DU_CANAL) {
        session.remise.sauter();
        return;
    }
    let numero = session.prochaine;
    let capturee = Instant::now();
    if voie == VoieDeCapture::Gpu {
        let (Some(c), Ok(fenetre)) = (capture_gpu.as_deref(), fenetre.single()) else {
            session.remise.sauter();
            return;
        };
        if c.demander(Demande { numero, capturee, hauteur_cible: hauteur, fenetre, remise: session.remise.clone() }) {
            session.prochaine += 1;
        } else {
            session.remise.sauter();
        }
        return;
    }
    if en_vol.load(Ordering::SeqCst) >= 2 {
        session.remise.sauter();
        return;
    }
    session.prochaine += 1;
    let remise = session.remise.clone();
    if let Ok(mut s) = remise.statut.lock() {
        s.voie_capture = "Screenshot (repli)".to_string();
    }
    let jeton = JetonEnVol::prendre(&en_vol);
    commands.spawn((Screenshot::primary_window(), CaptureEnVol { depuis: time.elapsed_secs_f64() })).observe(move |capture: On<ScreenshotCaptured>| {
        let _ = &jeton;
        let debut = Instant::now();
        let image = &capture.image;
        let Some(octets) = image.data.clone() else { return };
        let bgra = matches!(image.texture_descriptor.format, TextureFormat::Bgra8Unorm | TextureFormat::Bgra8UnormSrgb);
        let trame = TrameDiffusion { numero, capturee, image: ImageCapturee::Brute { largeur: image.width(), hauteur: image.height(), bgra, octets } };
        if let Ok(mut s) = remise.statut.lock() {
            s.mesure_capture.ajouter(debut.elapsed().as_secs_f64() * 1000.0);
        }
        remise.remettre(trame);
    });
}

#[derive(Component)]
pub struct IndicateurDirect;

/// « EN DIRECT » en haut a gauche (sous REC), avec le debit.
pub fn indicateur_system(mut commands: Commands, time: Res<Time<Real>>, diffusion: Res<Diffusion>, mut indicateur: Query<(Entity, &mut Text, &mut TextColor), With<IndicateurDirect>>) {
    let actif = diffusion.en_cours.is_some();
    match indicateur.iter_mut().next() {
        Some((e, _, _)) if !actif => commands.entity(e).despawn(),
        Some((_, mut texte, mut couleur)) => {
            let (debut, statut) = diffusion.en_cours.as_ref().map(|s| (s.debut, s.statut.lock().map(|x| x.clone()).unwrap_or_default())).unwrap_or_default();
            let duree = time.elapsed_secs_f64() - debut;
            let debit = if duree > 0.0 { statut.octets_envoyes as f64 * 8.0 / duree / 1000.0 } else { 0.0 };
            texte.0 = if statut.connecte {
                format!("\u{25CF} EN DIRECT {:02}:{:02}  {debit:.0} kbit/s", (duree / 60.0) as u32, duree as u32 % 60)
            } else {
                "\u{25CF} DIRECT : connexion...".to_string()
            };
            let a = if statut.connecte || crate::accessibilite::clignotement_reduit() || ((time.elapsed_secs_f64() * 2.0) as u64).is_multiple_of(2) { 1.0 } else { 0.35 };
            couleur.0 = Color::srgba(0.6, 0.3, 1.0, a);
        }
        None if actif => {
            commands.spawn((
                Text::new("\u{25CF} DIRECT"),
                TextFont { font_size: bevy::text::FontSize::Px(20.0), ..default() },
                TextColor(Color::srgb(0.6, 0.3, 1.0)),
                Node { position_type: PositionType::Absolute, top: Val::Px(64.0), left: Val::Px(10.0), ..default() },
                GlobalZIndex(1001),
                IndicateurDirect,
            ));
        }
        None => {}
    }
}

pub fn fermer_a_la_sortie_system(mut sorties: MessageReader<AppExit>, time: Res<Time<Real>>, mut diffusion: ResMut<Diffusion>) {
    if sorties.read().next().is_some() && diffusion.en_cours.is_some() {
        // TSK-1428 : au plus 300 ms pour la fin de publication, jamais l'attente d'un reseau bloque.
        diffusion.arreter_en_attendant(time.elapsed_secs_f64(), Duration::from_millis(300));
        info!("[stream] fermee a la sortie");
    }
}

pub struct DiffusionPlugin;

impl Plugin for DiffusionPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(crate::diffusion_capture::CaptureGpuPlugin);
        app.init_resource::<Diffusion>()
            .init_resource::<crate::diffusion_chat::ChatTwitch>()
            .init_resource::<crate::diffusion_eventsub::EvenementsTwitch>()
            .add_systems(Update, (commandes_system, capturer_system, indicateur_system, crate::diffusion_chat::relais_system, crate::diffusion_eventsub::relais_system, fermer_a_la_sortie_system).chain());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_dimensions_et_cle() {
        assert_eq!(decomposer_l_url("rtmp://live.twitch.tv/app"), Some(("live.twitch.tv".into(), 1935, "app".into(), "rtmp://live.twitch.tv:1935/app".into())));
        assert_eq!(decomposer_l_url("rtmp://localhost:1936/live/"), Some(("localhost".into(), 1936, "live".into(), "rtmp://localhost:1936/live".into())));
        assert_eq!(decomposer_l_url("rtmps://live.twitch.tv/app"), Some(("live.twitch.tv".into(), 443, "app".into(), "rtmps://live.twitch.tv:443/app".into())));
        assert!(est_en_tls("rtmps://live.twitch.tv:443/app") && !est_en_tls("rtmp://localhost:1935/live"));
        assert_eq!(decomposer_l_url("https://x"), None);
        assert_eq!(dimensions_cibles(1920, 1080, 720), (1280, 720));
        assert_eq!(dimensions_cibles(1366, 768, 720), (1280, 720));
        assert_eq!(dimensions_cibles(800, 600, 720), (800, 600));
        assert_eq!(cle_masquee("live_123456_abcdef"), "live************");
        assert_eq!(cle_masquee(""), "(aucune)");
    }

    #[test]
    fn reduction_moyenne_de_bloc() {
        // 4x2 BGRA : gauche rouge, droite bleu -> 2x1 RGB.
        let mut px = Vec::new();
        for x in 0..4 {
            for _ in 0..1 {
                px.extend_from_slice(if x < 2 { &[0, 0, 255, 255] } else { &[255, 0, 0, 255] });
            }
        }
        let ligne = px.clone();
        px.extend_from_slice(&ligne);
        let rgb = reduire_en_rgb(&px, 4, 2, true, (2, 1));
        assert_eq!(rgb, vec![255, 0, 0, 0, 0, 255]);
    }

    #[test]
    fn messages_flv() {
        let sps = [0x67, 0x4D, 0x40, 0x29, 0xAA];
        let pps = [0x68, 0xEE, 0x3C, 0x80];
        let seq = message_video_de_sequence(&sps, &pps);
        assert_eq!(&seq[..5], &[0x17, 0, 0, 0, 0]);
        assert_eq!(&seq[5..11], &[1, 0x4D, 0x40, 0x29, 0xFF, 0xE1]);
        assert_eq!(&seq[11..13], &[0, 5]);
        assert_eq!(&seq[18..21], &[1, 0, 4]);
        assert_eq!(seq.len(), 25);
        let annexb_sps = [0, 0, 0, 1, 0x67, 1, 2];
        let annexb_pps = [0, 0, 1, 0x68, 3];
        let tranche = [0, 0, 0, 1, 0x65, 9, 9];
        let aud = [0, 0, 0, 1, 0x09, 0xF0];
        let (s, p, t) = trier_les_nalus([&annexb_sps[..], &annexb_pps[..], &aud[..], &tranche[..]].into_iter());
        assert_eq!(s, Some(&[0x67, 1, 2][..]));
        assert_eq!(p, Some(&[0x68, 3][..]));
        assert_eq!(t, vec![&[0x65, 9, 9][..]]);
        let img = message_video_d_image(&t, true);
        assert_eq!(img, vec![0x17, 1, 0, 0, 0, 0, 0, 0, 3, 0x65, 9, 9]);
        assert_eq!(message_video_d_image(&t, false)[0], 0x27);
        assert!((AUDIO_PAS_MS - 21.333).abs() < 0.01);
    }

    /// L'encodeur logiciel produit bien SPS, PPS et une image cle a la premiere image, puis des
    /// images P : ce que l'en-tete de sequence FLV et le direct attendent.
    #[test]
    fn encodeur_h264_sps_pps_puis_images_p() {
        let reglages = ReglagesDiffusion { cadence: 30, hauteur: 144, debit_kbps: 500, ..Default::default() };
        let dims = dimensions_cibles(320, 180, 144);
        let mut enc = nouvel_encodeur(dims, &reglages).expect("encodeur");
        let mut y = openh264::formats::YUVBuffer::new(dims.0 as usize, dims.1 as usize);
        let mut types = Vec::new();
        for i in 0..4u8 {
            let rgb: Vec<u8> = (0..dims.0 * dims.1).flat_map(|p| [(p % 251) as u8 ^ i, (p / 7 % 253) as u8, i * 40]).collect();
            y.read_rgb8(openh264::formats::RgbSliceU8::new(&rgb, (dims.0 as usize, dims.1 as usize)));
            let flux = enc.encode_at(&y, openh264::Timestamp::from_millis(u64::from(i) * 33)).expect("encode");
            let mut nalus = Vec::new();
            for l in 0..flux.num_layers() {
                let c = flux.layer(l).unwrap();
                for j in 0..c.nal_count() {
                    nalus.push(c.nal_unit(j).unwrap().to_vec());
                }
            }
            let (sps, pps, tranches) = trier_les_nalus(nalus.iter().map(|n| n.as_slice()));
            if i == 0 {
                assert!(sps.is_some() && pps.is_some(), "SPS/PPS a la premiere image");
                assert!(message_video_de_sequence(sps.unwrap(), pps.unwrap()).len() > 16);
            }
            assert!(!tranches.is_empty(), "image {i} sans tranche");
            types.push(flux.frame_type());
        }
        assert_eq!(types[0], openh264::encoder::FrameType::IDR);
        assert!(types[1..].iter().all(|t| *t == openh264::encoder::FrameType::P), "{types:?}");
    }

    #[test]
    fn decoupage_annex_b_et_unites_d_acces() {
        // Deux NALU completes et un debut de troisieme.
        let flux = [0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 3, 0, 0, 0, 1, 0x65, 0x88];
        let (nalus, reste) = separer_annex_b(&flux);
        assert_eq!(nalus, vec![vec![0x67, 1, 2], vec![0x68, 3]]);
        assert_eq!(reste, vec![0, 0, 0, 1, 0x65, 0x88]);
        // first_mb_in_slice : 0x88 = 1000 1000 -> ue(v) = 0 ; 0x48 = 0100 1000 -> ue(v) = 1.
        assert_eq!(premier_mb(&[0x65, 0x88]), Some(0));
        assert_eq!(premier_mb(&[0x65, 0x48]), Some(1));
        let mut d = DecoupeurDUnites::default();
        assert!(d.pousser(&[0x67, 1]).is_none());
        assert!(d.pousser(&[0x68, 1]).is_none());
        assert!(d.pousser(&[0x65, 0x88]).is_none(), "premiere tranche : rien d'emis");
        assert!(d.pousser(&[0x65, 0x48]).is_none(), "suite de la meme image");
        let u = d.pousser(&[0x41, 0x88]).expect("nouvelle image : la precedente est emise");
        assert_eq!(u.len(), 4);
        assert!(u.iter().any(|n| n[0] & 0x1F == 5));
        let u = d.pousser(&[0x09, 0xF0]).expect("AUD : image emise");
        assert_eq!(u, vec![vec![0x41, 0x88]]);
        let args = arguments_ffmpeg_direct("h264_nvenc", (1280, 720), &ReglagesDiffusion::default());
        assert!(args.windows(2).any(|w| w[0] == "-s" && w[1] == "1280x720"));
        assert!(args.windows(2).any(|w| w[0] == "-g" && w[1] == "60"));
        assert!(args.contains(&"-zerolatency".to_string()) && args.last().unwrap() == "-");
    }

    /// La chaine ffmpeg (entree RGB brute, sortie Annex B decoupee en unites d'acces) avec
    /// libx264 quand ffmpeg est la : la premiere unite porte SPS, PPS et une IDR.
    #[test]
    fn chaine_ffmpeg_annex_b() {
        let Some(ffmpeg) = crate::movie_player::trouver_ffmpeg() else {
            eprintln!("ffmpeg absent : test saute");
            return;
        };
        if !crate::enregistrement_video::encodeurs_h264(&ffmpeg).iter().any(|e| e == "libx264") {
            eprintln!("libx264 absent : test saute");
            return;
        }
        let reglages = ReglagesDiffusion { cadence: 30, hauteur: 144, debit_kbps: 500, ..Default::default() };
        let dims = (256, 144);
        let (mut enc, nom) = EncodeurVideo::ouvrir_ffmpeg(&ffmpeg, "libx264", dims, &reglages).expect("ffmpeg");
        assert_eq!(nom, "ffmpeg libx264");
        let mut images = Vec::new();
        let debut = Instant::now();
        let mut i420 = Vec::new();
        for i in 0..90u32 {
            let rgba: Vec<u8> = (0..dims.0 * dims.1).flat_map(|p| [(p % 251) as u8 ^ (i as u8), (p / 7 % 253) as u8, (i * 3) as u8, 255]).collect();
            crate::diffusion_capture::convertir_en_i420(&rgba, dims.0, dims.1, false, dims, &mut i420);
            images.extend(enc.encoder(&i420, dims, i * 33).expect("encode"));
            if !images.is_empty() || debut.elapsed() > Duration::from_secs(20) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(enc);
        let premiere = images.first().expect("aucune unite d'acces en 90 images");
        let (sps, pps, tranches) = trier_les_nalus(premiere.nalus.iter().map(|n| n.as_slice()));
        assert!(sps.is_some() && pps.is_some(), "SPS/PPS attendus dans la premiere unite");
        assert!(!tranches.is_empty() && premiere.image_cle, "premiere image : IDR");
        assert_eq!(premiere.horodatage_ms, 0);
    }

    fn session_de_test(capacite: usize) -> (SessionDiffusion, Receiver<TrameDiffusion>) {
        let (envoi, reception) = sync_channel::<TrameDiffusion>(capacite);
        let statut: Arc<Mutex<Statut>> = Arc::default();
        (SessionDiffusion { remise: Remise { envoi, en_attente: Arc::default(), statut: statut.clone() }, statut, fil: None, debut: 0.0, prochaine: 0 }, reception)
    }

    #[test]
    fn cadence_de_capture() {
        let mut d = Diffusion::default();
        assert!(!d.capture_due(1.0));
        let (session, _r) = session_de_test(1);
        d.en_cours = Some(session);
        let n = (0..60).filter(|_| d.capture_due(1.0 / 60.0)).count();
        assert!((29..=31).contains(&n), "{n}");
    }

    /// TSK-1428 : la trame porte l'instant de sa capture ; la latence de la file ne decale plus
    /// l'horodatage, qui reste croissant.
    #[test]
    fn tsk1428_horodatage_a_la_capture() {
        let debut = Instant::now();
        let a = debut + Duration::from_millis(33);
        let b = debut + Duration::from_millis(66);
        assert_eq!(horodatage_de_capture(debut, a, None), 33);
        assert_eq!(horodatage_de_capture(debut, b, Some(33)), 66);
        // Encodee 200 ms plus tard : l'horodatage reste celui de la capture.
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(horodatage_de_capture(debut, b, Some(33)), 66);
        // Jamais en arriere ni egal au precedent.
        assert_eq!(horodatage_de_capture(debut, a, Some(66)), 67);
        assert_eq!(horodatage_de_capture(debut, debut, None), 0);
    }

    /// TSK-1428 : `/stream stop` et la sortie du jeu rendent la main tout de suite, meme si le fil
    /// est coince (ecriture reseau bloquee simulee par un fil qui dort 3 s).
    #[test]
    fn tsk1428_arret_sans_attente_bloquante() {
        let mut d = Diffusion::default();
        let (mut session, _r) = session_de_test(4);
        session.fil = Some(std::thread::spawn(|| std::thread::sleep(Duration::from_secs(3))));
        d.en_cours = Some(session);
        let t = Instant::now();
        let (_, duree) = d.arreter(10.0).expect("session");
        assert!(t.elapsed() < Duration::from_millis(200), "arret bloquant : {:?}", t.elapsed());
        assert_eq!(duree, 10.0);
        assert!(d.en_cours.is_none());
        // Sortie du jeu : attente bornee.
        let (mut session, _r) = session_de_test(4);
        session.fil = Some(std::thread::spawn(|| std::thread::sleep(Duration::from_secs(3))));
        d.en_cours = Some(session);
        let t = Instant::now();
        d.arreter_en_attendant(0.0, Duration::from_millis(100));
        let ecoule = t.elapsed();
        assert!(ecoule >= Duration::from_millis(100) && ecoule < Duration::from_millis(600), "{ecoule:?}");
        // Un fil qui finit vite est joint dans le delai.
        let (mut session, _r) = session_de_test(4);
        session.fil = Some(std::thread::spawn(|| std::thread::sleep(Duration::from_millis(20))));
        d.en_cours = Some(session);
        let t = Instant::now();
        d.arreter_en_attendant(0.0, Duration::from_millis(500));
        assert!(t.elapsed() < Duration::from_millis(400));
    }

    /// TSK-1428 : le fil reel s'arrete quand le canal se ferme, sans que `arreter` l'attende.
    #[test]
    fn tsk1428_le_fil_reel_se_termine_seul() {
        let mut d = Diffusion::default();
        d.reglages.son = 0;
        // Destination injoignable : le fil tente sa connexion a la premiere trame, en arriere-plan.
        d.demarrer(Destination { url: "rtmp://127.0.0.1:9/app".into(), cle: "x".into(), ..Default::default() }, 0.0).expect("demarrer");
        let statut = d.en_cours.as_ref().unwrap().statut.clone();
        let t = Instant::now();
        d.arreter(1.0);
        assert!(t.elapsed() < Duration::from_millis(200));
        let debut = Instant::now();
        while !statut.lock().unwrap().termine && debut.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(statut.lock().unwrap().termine, "le fil detache doit finir seul");
    }

    /// TSK-1428 : canal plein, la capture n'est pas faite (sautee) ; le compteur d'attente baisse
    /// quand le fil prend la trame.
    #[test]
    fn tsk1428_pas_de_capture_canal_plein() {
        let (session, reception) = session_de_test(CAPACITE_DU_CANAL);
        let trame = || TrameDiffusion { numero: 0, capturee: Instant::now(), image: ImageCapturee::Brute { largeur: 8, hauteur: 2, bgra: true, octets: vec![0; 64] } };
        for _ in 0..CAPACITE_DU_CANAL {
            assert!(!session.remise.sature(CAPACITE_DU_CANAL));
            assert!(session.remise.remettre(trame()));
        }
        assert!(session.remise.sature(CAPACITE_DU_CANAL));
        let _ = reception.recv().unwrap();
        session.remise.en_attente.fetch_sub(1, Ordering::SeqCst);
        assert!(!session.remise.sature(CAPACITE_DU_CANAL));
    }

    /// TSK-1428 : fils d'openh264 selon la resolution, plafonnes par les coeurs.
    #[test]
    fn tsk1428_fils_de_l_encodeur() {
        assert_eq!(fils_de_l_encodeur(360, 16), 1);
        assert_eq!(fils_de_l_encodeur(540, 16), 1);
        assert_eq!(fils_de_l_encodeur(720, 16), 2);
        assert_eq!(fils_de_l_encodeur(900, 16), 2);
        assert_eq!(fils_de_l_encodeur(1080, 16), 3);
        assert_eq!(fils_de_l_encodeur(2160, 16), 3);
        assert_eq!(fils_de_l_encodeur(1080, 4), 2, "jamais plus que coeurs - 2");
        assert_eq!(fils_de_l_encodeur(1080, 2), 1);
        assert_eq!(fils_de_l_encodeur(720, 1), 1);
        // L'encodeur s'ouvre avec la configuration retenue (720p, 2 fils) et encode.
        let reglages = ReglagesDiffusion::default();
        let dims = dimensions_cibles(1280, 720, 720);
        let config = configuration_openh264(dims, &reglages, 8);
        let mut enc = openh264::encoder::Encoder::with_api_config(openh264::OpenH264API::from_source(), config).expect("encodeur");
        let i420 = vec![128u8; crate::diffusion_capture::taille_i420(dims.0, dims.1)];
        let (y, u, v) = crate::diffusion_capture::plans_i420(&i420, dims.0, dims.1);
        let (w, h) = (dims.0 as usize, dims.1 as usize);
        let flux = enc.encode(&openh264::formats::YUVSlices::new((y, u, v), (w, h), (w, w / 2, w / 2))).expect("encode");
        assert_eq!(flux.frame_type(), openh264::encoder::FrameType::IDR);
        let mut nalus = Vec::new();
        flux.write_vec(&mut nalus);
        let (premiere, _) = separer_annex_b(&[nalus.as_slice(), &[0, 0, 0, 1]].concat());
        let sps = premiere.iter().find(|n| n[0] & 0x1F == 7).expect("SPS");
        assert_eq!(sps[1], 66, "profil Baseline annonce dans le SPS");
    }

    /// TSK-1428 : prereglages ; Equilibre est le defaut ; un reglage fin rend « personnalise ».
    #[test]
    fn tsk1428_prereglages() {
        let mut r = ReglagesDiffusion::default();
        assert_eq!(r.prereglage(), Prereglage::Equilibre);
        Prereglage::Leger.appliquer(&mut r);
        assert_eq!((r.hauteur, r.cadence, r.debit_kbps, r.debit_audio_kbps), (540, 30, 1800, 96));
        assert_eq!(r.prereglage(), Prereglage::Leger);
        Prereglage::Qualite.appliquer(&mut r);
        assert_eq!((r.hauteur, r.cadence, r.debit_kbps, r.debit_audio_kbps), (1080, 30, 6000, 160));
        r.debit_kbps = 5000;
        assert_eq!(r.prereglage(), Prereglage::Personnalise);
        let avant = r.clone();
        Prereglage::Personnalise.appliquer(&mut r);
        assert_eq!(r, avant, "personnalise ne touche a rien");
        for n in 0..=3 {
            assert_eq!(Prereglage::depuis_le_numero(n).numero(), n);
        }
        assert_eq!(dimensions_cibles(2560, 1440, 540), (960, 540));
        assert_eq!(dimensions_cibles(1920, 1080, 1080), (1920, 1080));
        assert_eq!(dimensions_cibles(3440, 1440, 720), (1720, 720));
        assert_eq!(dimensions_cibles(1366, 768, 540) .0 % 8, 0);
    }

    #[test]
    fn tsk1428_mesures_et_priorite() {
        let mut m = Mesure::default();
        assert_eq!(m.texte(), "-");
        m.ajouter(10.0);
        m.ajouter(20.0);
        assert_eq!(m.n, 2);
        assert!((m.moyenne_ms - 11.0).abs() < 1e-9 && m.max_ms == 20.0);
        let s = Statut { trames_sautees: 3, trames_jetees: 2, trames_perdues: 1, voie_capture: "GPU (calcul)".into(), ..Default::default() };
        let t = texte_des_mesures(&s);
        assert!(t.contains("GPU (calcul)") && t.contains("sautees 3, jetees 2, perdues 1"), "{t}");
        // Le fil de test peut abaisser sa propre priorite (Linux : nice 10 sur ce fil seulement).
        let fil = std::thread::spawn(abaisser_la_priorite_du_fil);
        assert!(fil.join().unwrap());
    }

    /// TSK-1428 etape 6 : entrelacement par horodatage sur des trames simulees (video en retard de
    /// 100 ms sur le son, comme l'encodage), flux monotones, fenetre d'attente bornee.
    #[test]
    fn tsk1428_entrelacement_et_horodatages() {
        let video = |t: u32| Paquet::Video { horodatage_ms: t, message: vec![0x27, 1], image_cle: false };
        let audio = |t: u32| Paquet::Audio { horodatage_ms: t, message: vec![0xAF, 1] };
        let mut e = Entrelaceur::nouveau(true, 1000);
        let mut sortis = Vec::new();
        for ms in 0..2000 {
            if ms % 21 == 0 {
                e.pousser(audio(ms));
            }
            if ms >= 100 && (ms - 100) % 33 == 0 {
                e.pousser(video(ms - 100));
            }
            sortis.extend(e.sortir(ms, false));
        }
        sortis.extend(e.sortir(2000, true));
        assert_eq!(sortis.iter().filter(|p| p.est_video()).count(), 58);
        let h: Vec<u32> = sortis.iter().map(Paquet::horodatage_ms).collect();
        assert!(h.windows(2).all(|w| w[0] <= w[1]), "ordre croissant entre les flux : {h:?}");
        // Le son seul attend la video au plus la fenetre ; sans son, la video part tout de suite.
        let mut e = Entrelaceur::nouveau(true, 1000);
        e.pousser(audio(0));
        assert!(e.sortir(999, false).is_empty());
        assert_eq!(e.sortir(1000, false).len(), 1);
        let mut e = Entrelaceur::nouveau(false, 1000);
        e.pousser(video(40));
        assert_eq!(e.sortir(0, false).len(), 1);
        // Un horodatage en arriere dans un flux est releve (FLV : monotone par flux).
        e.pousser(video(30));
        assert_eq!(e.sortir(0, false)[0].horodatage_ms(), 40);
    }

    fn trame_brute(numero: u64) -> TrameDiffusion {
        let octets = (0..128 * 72 * 4).map(|i| (i * 7 + numero as usize * 13) as u8).collect();
        TrameDiffusion { numero, capturee: Instant::now(), image: ImageCapturee::Brute { largeur: 128, hauteur: 72, bgra: true, octets } }
    }

    fn reglages_de_test(son: u8) -> ReglagesDiffusion {
        let mut r = ReglagesDiffusion { hauteur: 72, encodeur: 1, son, ..Default::default() };
        r.audio.jeu = false;
        r.audio.micro = false;
        r
    }

    fn partage_de_test() -> Partage {
        Partage { debut: Instant::now(), statut: Arc::default(), arret: Arc::default(), image_cle_voulue: Arc::default() }
    }

    /// TSK-1428 etape 6 : fil reseau sature (personne ne lit) : le fil video et le fil son ne
    /// bloquent pas, jettent et comptent ; ils finissent des que la session s'arrete.
    #[test]
    fn tsk1428_saturation_jette_et_compte() {
        let partage = partage_de_test();
        let (envoi_reseau, reception_reseau) = sync_channel::<Paquet>(3);
        let (envoi, reception) = sync_channel::<TrameDiffusion>(CAPACITE_DU_CANAL);
        let p = partage.clone();
        let (e, r) = (envoi_reseau.clone(), reglages_de_test(1));
        let son = std::thread::spawn(move || fil_du_son(e, r, p));
        let p = partage.clone();
        let video = std::thread::spawn(move || fil_video(reception, Arc::default(), envoi_reseau, reglages_de_test(0), p));
        let t = Instant::now();
        for n in 0..30 {
            envoi.send(trame_brute(n)).unwrap();
        }
        drop(envoi);
        video.join().unwrap();
        assert!(t.elapsed() < Duration::from_secs(5), "fil video bloque : {:?}", t.elapsed());
        assert!(partage.arret.load(Ordering::SeqCst), "fin du fil video : arret pose");
        let t = Instant::now();
        son.join().unwrap();
        assert!(t.elapsed() < Duration::from_millis(200), "fil son lent a s'arreter : {:?}", t.elapsed());
        let s = partage.statut.lock().unwrap().clone();
        assert!(s.trames_jetees > 0, "trames video jetees : {s:?}");
        assert!(s.mesure_encodage.n == 30, "30 trames encodees : {}", s.mesure_encodage.n);
        assert_eq!(reception_reseau.try_iter().count(), 3, "le canal borne est plein, rien de plus");
    }

    /// TSK-1428 etape 6 : un serveur RTMP factice (127.0.0.1) recoit le flux des trois fils :
    /// en-tetes de sequence d'abord (AVC, AAC), images, horodatages croissants par flux et entre
    /// les flux, fin de publication a l'arret.
    #[test]
    fn tsk1428_serveur_rtmp_factice() {
        use rml_rtmp::handshake::{Handshake, HandshakeProcessResult, PeerType};
        use rml_rtmp::sessions::{ServerSession, ServerSessionConfig, ServerSessionEvent as E, ServerSessionResult as R};
        let ecoute = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = ecoute.local_addr().unwrap().port();
        // (video ?, horodatage, octets) ; fin de publication vue.
        let serveur = std::thread::spawn(move || -> (Vec<(bool, u32, Vec<u8>)>, bool) {
            // Accept borne : si le client ne vient pas, le test echoue au lieu de pendre.
            ecoute.set_nonblocking(true).unwrap();
            let attente = Instant::now();
            let mut tcp = loop {
                match ecoute.accept() {
                    Ok((t, _)) => break t,
                    Err(_) if attente.elapsed() < Duration::from_secs(20) => std::thread::sleep(Duration::from_millis(10)),
                    Err(e) => panic!("aucune connexion du client : {e}"),
                }
            };
            tcp.set_nonblocking(false).unwrap();
            tcp.set_read_timeout(Some(Duration::from_secs(15))).unwrap();
            let mut poignee = Handshake::new(PeerType::Server);
            let mut tampon = [0u8; 65_536];
            let reste = loop {
                let n = tcp.read(&mut tampon).unwrap();
                match poignee.process_bytes(&tampon[..n]).unwrap() {
                    HandshakeProcessResult::InProgress { response_bytes } => tcp.write_all(&response_bytes).unwrap(),
                    HandshakeProcessResult::Completed { response_bytes, remaining_bytes } => {
                        tcp.write_all(&response_bytes).unwrap();
                        break remaining_bytes;
                    }
                }
            };
            let (mut session, initiaux) = ServerSession::new(ServerSessionConfig::new()).unwrap();
            let mut recus = Vec::new();
            let mut a_traiter = initiaux;
            let mut entree = reste;
            loop {
                if !entree.is_empty() {
                    a_traiter.extend(session.handle_input(&entree).unwrap());
                }
                while !a_traiter.is_empty() {
                    for r in std::mem::take(&mut a_traiter) {
                        match r {
                            R::OutboundResponse(p) => tcp.write_all(&p.bytes).unwrap(),
                            R::RaisedEvent(E::ConnectionRequested { request_id, .. }) | R::RaisedEvent(E::PublishStreamRequested { request_id, .. }) => a_traiter.extend(session.accept_request(request_id).unwrap()),
                            R::RaisedEvent(E::VideoDataReceived { data, timestamp, .. }) => recus.push((true, timestamp.value, data.to_vec())),
                            R::RaisedEvent(E::AudioDataReceived { data, timestamp, .. }) => recus.push((false, timestamp.value, data.to_vec())),
                            R::RaisedEvent(E::PublishStreamFinished { .. }) => return (recus, true),
                            _ => {}
                        }
                    }
                }
                let n = match tcp.read(&mut tampon) {
                    Ok(0) | Err(_) => return (recus, false),
                    Ok(n) => n,
                };
                entree = tampon[..n].to_vec();
            }
        });
        let mut d = Diffusion::default();
        // Son reel (AAC par ffmpeg) s'il est la, sinon la trame muette fixe.
        let avec_ffmpeg = crate::movie_player::trouver_ffmpeg().is_some();
        d.reglages = reglages_de_test(if avec_ffmpeg { 2 } else { 1 });
        d.demarrer(Destination { url: format!("rtmp://127.0.0.1:{port}/app"), cle: "test".into(), ..Default::default() }, 0.0).expect("demarrer");
        let session = d.en_cours.as_ref().unwrap();
        let statut = session.statut.clone();
        for n in 0..90 {
            session.remise.remettre(trame_brute(n));
            std::thread::sleep(Duration::from_millis(33));
        }
        let t = Instant::now();
        d.arreter(3.0);
        assert!(t.elapsed() < Duration::from_millis(200), "arret bloquant : {:?}", t.elapsed());
        let (recus, fin) = serveur.join().unwrap();
        let s = statut.lock().unwrap().clone();
        eprintln!("serveur factice : {} messages ; {}", recus.len(), texte_des_mesures(&s));
        assert!(fin, "fin de publication attendue");
        assert!(s.termine && s.erreur.is_none(), "{s:?}");
        let videos: Vec<_> = recus.iter().filter(|m| m.0).collect();
        let audios: Vec<_> = recus.iter().filter(|m| !m.0).collect();
        assert_eq!(videos[0].2[..2], [0x17, 0x00], "en-tete de sequence AVC d'abord");
        assert_eq!(videos[1].2[..2], [0x17, 0x01], "puis une image cle");
        assert!(videos.len() > 60, "{} messages video", videos.len());
        assert!(videos[1..].iter().all(|m| m.2[1] == 1 && (m.2[0] == 0x17 || m.2[0] == 0x27)));
        let attendu_asc: &[u8] = if avec_ffmpeg { &[0xAF, 0x00, 0x11, 0x90] } else { &AUDIO_SEQUENCE };
        assert_eq!(&audios[0].2[..], attendu_asc, "en-tete AAC d'abord");
        assert!(audios.len() > 100 && audios[1..].iter().all(|m| m.2[..2] == [0xAF, 0x01]), "{} messages audio", audios.len());
        for flux in [&videos, &audios] {
            assert!(flux.windows(2).all(|w| w[0].1 <= w[1].1), "horodatages croissants par flux");
        }
        // Entre les flux : ordre croissant, sauf l'attente bornee de l'entrelaceur.
        let h: Vec<u32> = recus.iter().map(|m| m.1).collect();
        assert!(h.windows(2).all(|w| w[1] + FENETRE_D_ENTRELACEMENT_MS >= w[0]), "{h:?}");
        let desordre = h.windows(2).filter(|w| w[1] < w[0]).count();
        assert!(desordre <= 2, "{desordre} inversions entre flux : {h:?}");
        // Le son couvre la duree de la video (meme horloge).
        let (fin_v, fin_a) = (videos.last().unwrap().1, audios.last().unwrap().1);
        assert!(fin_v.abs_diff(fin_a) < 500, "fin video {fin_v} ms, fin son {fin_a} ms");
    }

}
