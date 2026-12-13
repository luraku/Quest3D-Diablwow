//! TSK-957 -- enregistrement video de la vue du joueur. A cadence fixe (`quest3dRecordFps`), une
//! capture asynchrone de la fenetre (`Screenshot`, relue par `map_async` sur le pool de taches,
//! interface comprise) part vers un fil d'ecriture qui la pousse dans `ffmpeg` (H.264, `-crf`
//! `quest3dRecordQuality`) ; sans `ffmpeg`, une suite de PNG. Touche `Action::ToggleRecording`,
//! fichier `videos/quest3d_<date>.mp4` sous la racine, indicateur rouge en haut a gauche.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};

use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};

/// Une trame capturee, dans le format de la surface (BGRA ou RGBA, 8 bits).
pub struct Trame {
    pub numero: u64,
    pub largeur: u32,
    pub hauteur: u32,
    pub bgra: bool,
    pub octets: Vec<u8>,
}

/// TSK-1428 : une capture `Screenshot` en vol. Le jeton vit dans la fermeture de l'observateur ;
/// il rend sa place quand l'observateur est detruit, donc aussi quand Bevy ecarte la capture sans
/// la declencher (deux `Screenshot` de la meme fenetre dans la meme trame, enregistrement et direct
/// : `extract_screenshots` detruit le doublon). Avant, le compteur ne baissait qu'au
/// declenchement et restait bloque apres deux collisions.
pub struct JetonEnVol(Arc<AtomicU32>);

impl JetonEnVol {
    pub fn prendre(compteur: &Arc<AtomicU32>) -> Self {
        compteur.fetch_add(1, Ordering::SeqCst);
        Self(compteur.clone())
    }
}

impl Drop for JetonEnVol {
    #[allow(deprecated)] // `try_update` n'existe pas dans les chaines plus anciennes du Mac et du PC.
    fn drop(&mut self) {
        let _ = self.0.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| Some(n.saturating_sub(1)));
    }
}

/// TSK-1428 : marque une capture du jeu (enregistrement ou direct) ; une capture jamais servie
/// (fenetre inconnue du rendu) est detruite apres `CAPTURE_PERIMEE_S`, ce qui rend son jeton.
#[derive(Component)]
pub struct CaptureEnVol {
    pub depuis: f64,
}

pub const CAPTURE_PERIMEE_S: f64 = 2.0;

pub fn purger_les_captures_perimees_system(mut commands: Commands, time: Res<Time<Real>>, captures: Query<(Entity, &CaptureEnVol)>) {
    let maintenant = time.elapsed_secs_f64();
    for (e, c) in &captures {
        if maintenant - c.depuis > CAPTURE_PERIMEE_S {
            warn!("[video] capture {e} jamais servie : abandonnee");
            commands.entity(e).despawn();
        }
    }
}

/// Reglages (CVars) et etat courant.
#[derive(Resource)]
pub struct Enregistrement {
    /// Images par seconde demandees (15, 24, 30, 60).
    pub cadence: u32,
    /// Qualite H.264 (`-crf`) : 0 (sans perte) a 51 ; 20 par defaut.
    pub qualite: u32,
    /// TSK-986 : encodeur 0 auto (materiel s'il existe), 1 logiciel (libx264), 2 materiel impose.
    pub encodeur: u8,
    /// TSK-986 : resolution 0 fenetre, 1 = 720p, 2 = 1080p (redimensionnement ffmpeg, rapport conserve).
    pub resolution: u8,
    /// TSK-986 : son par le peripherique `QUEST3D_RECORD_AUDIO` (`format:peripherique`, par exemple
    /// `pulse:default`, `dshow:audio=Stereo Mix`, `avfoundation::0`).
    pub audio: bool,
    pub en_cours: Option<Session>,
    /// Trames en attente de la relecture GPU (une par capture demandee ; voir `JetonEnVol`).
    pub en_vol: Arc<AtomicU32>,
    /// Encodeur retenu a la derniere session (affiche dans le message de depart).
    pub encodeur_choisi: String,
    accumule: f64,
}

impl Default for Enregistrement {
    fn default() -> Self {
        Self { cadence: 30, qualite: 20, encodeur: 0, resolution: 0, audio: false, en_cours: None, en_vol: Arc::default(), encodeur_choisi: String::new(), accumule: 0.0 }
    }
}

/// TSK-986 : les encodeurs H.264 que `ffmpeg` annonce (`-encoders`), lus une fois.
pub fn encodeurs_h264(ffmpeg: &std::path::Path) -> Vec<String> {
    static CACHE: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| {
            let sortie = Command::new(ffmpeg).args(["-hide_banner", "-encoders"]).output().ok();
            let texte = sortie.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
            lire_les_encodeurs(&texte)
        })
        .clone()
}

pub fn lire_les_encodeurs(texte: &str) -> Vec<String> {
    texte
        .lines()
        .filter_map(|l| {
            let mut mots = l.split_whitespace();
            let drapeaux = mots.next()?;
            let nom = mots.next()?;
            (drapeaux.starts_with('V') && (nom.contains("264") || nom == "h264")).then(|| nom.to_string())
        })
        .collect()
}

/// L'encodeur materiel a preferer parmi ceux disponibles, selon la plateforme.
pub fn encodeur_materiel(disponibles: &[String]) -> Option<&str> {
    const PREFERENCE: &[&str] = &["h264_nvenc", "h264_videotoolbox", "h264_qsv", "h264_amf", "h264_vaapi", "h264_mf", "h264_v4l2m2m"];
    PREFERENCE.iter().copied().find(|e| disponibles.iter().any(|d| d == e))
}

/// Le peripherique audio demande : (`-f` format, entree).
pub fn peripherique_audio() -> Option<(String, String)> {
    let v = quest3d_plateforme::env::var("QUEST3D_RECORD_AUDIO").ok()?;
    let (format, entree) = v.split_once(':')?;
    (!format.is_empty() && !entree.is_empty()).then(|| (format.to_string(), entree.to_string()))
}

/// Une session : le canal vers le fil d'ecriture et ses compteurs.
pub struct Session {
    pub fichier: PathBuf,
    pub envoi: SyncSender<Trame>,
    pub prochaine: u64,
    pub perdues: Arc<Mutex<u64>>,
    pub ecrites: Arc<Mutex<u64>>,
    pub fil: Option<std::thread::JoinHandle<()>>,
    pub debut: f64,
}

/// Dossier des videos : `QUEST3D_VIDEOS_DIR`, sinon `<racine>/videos`.
pub fn dossier_des_videos() -> PathBuf {
    quest3d_plateforme::env::var("QUEST3D_VIDEOS_DIR")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::chemins::racine().join("videos"))
}

fn horodatage() -> String {
    let s = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    // Date civile UTC sans dependance : jours depuis l'epoque -> annee, mois, jour.
    let (jours, reste) = (s / 86_400, s % 86_400);
    let (h, m, sec) = (reste / 3600, reste % 3600 / 60, reste % 60);
    let (a, mo, j) = date_civile(jours);
    format!("{a:04}-{mo:02}-{j:02}_{h:02}h{m:02}m{sec:02}")
}

/// Algorithme de Howard Hinnant (jours depuis 1970-01-01 -> date gregorienne).
fn date_civile(jours: u64) -> (u64, u64, u64) {
    let z = jours + 719_468;
    let ere = z / 146_097;
    let doe = z - ere * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + ere * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Ce qui parametre la ligne `ffmpeg` au-dela des trames (TSK-986).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reglages {
    /// Nom d'encodeur ffmpeg (`libx264`, `h264_nvenc`...).
    pub encodeur: String,
    /// Hauteur cible (0 : celle des trames).
    pub hauteur: u32,
    pub audio: Option<(String, String)>,
}

/// Les arguments `ffmpeg` : trames brutes sur l'entree standard, H.264 compatible lecteurs.
#[cfg(test)]
pub fn arguments_ffmpeg(largeur: u32, hauteur: u32, bgra: bool, cadence: u32, qualite: u32, sortie: &std::path::Path) -> Vec<String> {
    arguments_ffmpeg_avec(largeur, hauteur, bgra, cadence, qualite, sortie, &Reglages { encodeur: "libx264".into(), ..Default::default() })
}

pub fn arguments_ffmpeg_avec(largeur: u32, hauteur: u32, bgra: bool, cadence: u32, qualite: u32, sortie: &std::path::Path, r: &Reglages) -> Vec<String> {
    let mut a: Vec<String> = [
        "-hide_banner", "-loglevel", "error", "-y",
        "-f", "rawvideo", "-pix_fmt", if bgra { "bgra" } else { "rgba" },
        "-s", &format!("{largeur}x{hauteur}"), "-r", &cadence.to_string(), "-thread_queue_size", "64", "-i", "-",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    match &r.audio {
        Some((format, entree)) => a.extend(["-f", format, "-thread_queue_size", "1024", "-i", entree, "-c:a", "aac", "-b:a", "160k", "-shortest"].iter().map(|s| s.to_string())),
        None => a.push("-an".into()),
    }
    if r.hauteur > 0 && r.hauteur != hauteur {
        a.extend(["-vf".to_string(), format!("scale=-2:{}", r.hauteur)]);
    }
    let encodeur = if r.encodeur.is_empty() { "libx264" } else { r.encodeur.as_str() };
    a.extend(["-c:v".to_string(), encodeur.to_string()]);
    match encodeur {
        "libx264" => a.extend(["-preset", "veryfast", "-crf", &qualite.to_string()].iter().map(|s| s.to_string())),
        // Encodeurs materiels : qualite constante quand ils la connaissent, sinon un debit selon la hauteur.
        "h264_nvenc" => a.extend(["-preset", "p4", "-rc", "vbr", "-cq", &qualite.to_string(), "-b:v", "0"].iter().map(|s| s.to_string())),
        "h264_qsv" => a.extend(["-global_quality", &qualite.to_string()].iter().map(|s| s.to_string())),
        _ => {
            let h = if r.hauteur > 0 { r.hauteur } else { hauteur };
            let debit = if h >= 1080 { "8M" } else if h >= 720 { "5M" } else { "3M" };
            a.extend(["-b:v".to_string(), debit.to_string()]);
        }
    }
    a.extend(["-pix_fmt", "yuv420p", "-movflags", "+faststart"].iter().map(|s| s.to_string()));
    a.push(sortie.to_string_lossy().into_owned());
    a
}

enum Encodeur {
    Ffmpeg(Child),
    /// Suite de PNG dans un dossier, sans `ffmpeg`.
    Png(PathBuf),
}

/// Le fil d'ecriture : ouvre l'encodeur a la premiere trame (il faut sa taille), ecrit, ferme.
fn fil_d_ecriture(reception: Receiver<Trame>, fichier: PathBuf, cadence: u32, qualite: u32, ffmpeg: Option<PathBuf>, ecrites: Arc<Mutex<u64>>, reglages: Reglages) {
    let mut encodeur: Option<Encodeur> = None;
    for trame in reception {
        if encodeur.is_none() {
            encodeur = Some(match ffmpeg.as_ref() {
                Some(exe) => {
                    let args = arguments_ffmpeg_avec(trame.largeur, trame.hauteur, trame.bgra, cadence, qualite, &fichier, &reglages);
                    match Command::new(exe).args(&args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::inherit()).spawn() {
                        Ok(enfant) => Encodeur::Ffmpeg(enfant),
                        Err(e) => {
                            warn!("[video] ffmpeg ne demarre pas ({e}) : suite de PNG");
                            Encodeur::Png(fichier.with_extension(""))
                        }
                    }
                }
                None => Encodeur::Png(fichier.with_extension("")),
            });
            if let Some(Encodeur::Png(d)) = encodeur.as_ref() {
                let _ = quest3d_plateforme::fs::create_dir_all(d);
            }
        }
        let ok = match encodeur.as_mut() {
            Some(Encodeur::Ffmpeg(enfant)) => enfant.stdin.as_mut().is_some_and(|e| e.write_all(&trame.octets).is_ok()),
            Some(Encodeur::Png(dossier)) => ecrire_png(dossier, &trame),
            None => false,
        };
        if ok {
            if let Ok(mut n) = ecrites.lock() {
                *n += 1;
            }
        } else {
            warn!("[video] trame {} perdue a l'ecriture", trame.numero);
        }
    }
    match encodeur {
        Some(Encodeur::Ffmpeg(mut enfant)) => {
            drop(enfant.stdin.take());
            match enfant.wait() {
                Ok(s) if s.success() => info!("[video] fichier ferme : {}", fichier.display()),
                Ok(s) => warn!("[video] ffmpeg a fini avec {s}"),
                Err(e) => warn!("[video] ffmpeg : {e}"),
            }
        }
        Some(Encodeur::Png(d)) => info!("[video] suite de PNG dans {}", d.display()),
        None => {}
    }
}

fn ecrire_png(dossier: &std::path::Path, trame: &Trame) -> bool {
    let mut rgba = trame.octets.clone();
    if trame.bgra {
        for px in rgba.as_chunks_mut::<4>().0.iter_mut() {
            px.swap(0, 2);
        }
    }
    let Some(img) = image::RgbaImage::from_raw(trame.largeur, trame.hauteur, rgba) else { return false };
    img.save(dossier.join(format!("{:06}.png", trame.numero))).is_ok()
}

impl Enregistrement {
    /// Demarre une session ; rend le chemin du fichier.
    pub fn demarrer(&mut self, maintenant: f64) -> PathBuf {
        let dossier = dossier_des_videos();
        let _ = quest3d_plateforme::fs::create_dir_all(&dossier);
        let fichier = dossier.join(format!("quest3d_{}.mp4", horodatage()));
        let (envoi, reception) = sync_channel::<Trame>(8);
        let ecrites = Arc::new(Mutex::new(0u64));
        let ffmpeg = crate::movie_player::trouver_ffmpeg();
        if ffmpeg.is_none() {
            warn!("[video] ffmpeg introuvable : suite de PNG dans {}", fichier.with_extension("").display());
        }
        // TSK-986 : encodeur, resolution et son.
        let disponibles = ffmpeg.as_deref().map(encodeurs_h264).unwrap_or_default();
        let materiel = encodeur_materiel(&disponibles).map(str::to_string);
        let encodeur = match (self.encodeur, materiel) {
            (1, _) | (_, None) => "libx264".to_string(),
            (_, Some(m)) => m,
        };
        if self.encodeur == 2 && encodeur == "libx264" {
            warn!("[video] aucun encodeur materiel annonce par ffmpeg : libx264");
        }
        let reglages = Reglages {
            encodeur: encodeur.clone(),
            hauteur: match self.resolution {
                1 => 720,
                2 => 1080,
                _ => 0,
            },
            audio: if self.audio { peripherique_audio() } else { None },
        };
        if self.audio && reglages.audio.is_none() {
            warn!("[video] son demande mais QUEST3D_RECORD_AUDIO n'est pas de la forme format:peripherique : video seule");
        }
        info!("[video] encodeur {encodeur}, hauteur {}, son {}", reglages.hauteur, reglages.audio.is_some());
        self.encodeur_choisi = encodeur;
        let (f, c, q, e) = (fichier.clone(), self.cadence, self.qualite, ecrites.clone());
        let fil = std::thread::Builder::new().name("video".into()).spawn(move || fil_d_ecriture(reception, f, c, q, ffmpeg, e, reglages)).ok();
        self.en_cours = Some(Session { fichier: fichier.clone(), envoi, prochaine: 0, perdues: Arc::new(Mutex::new(0)), ecrites, fil, debut: maintenant });
        self.accumule = 0.0;
        fichier
    }

    /// Arrete la session : ferme le canal, attend le fil ; rend (fichier, ecrites, perdues, duree).
    pub fn arreter(&mut self, maintenant: f64) -> Option<(PathBuf, u64, u64, f64)> {
        let mut s = self.en_cours.take()?;
        let envoi = s.envoi.clone();
        drop(s.envoi);
        drop(envoi);
        if let Some(fil) = s.fil.take() {
            let _ = fil.join();
        }
        let ecrites = s.ecrites.lock().map(|n| *n).unwrap_or(0);
        let perdues = s.perdues.lock().map(|n| *n).unwrap_or(0);
        Some((s.fichier, ecrites, perdues, maintenant - s.debut))
    }

    /// Vrai si une capture est due a cette trame (cadence fixe, au plus une par trame rendue).
    pub fn capture_due(&mut self, dt: f64) -> bool {
        if self.en_cours.is_none() {
            return false;
        }
        self.accumule += dt;
        let pas = 1.0 / f64::from(self.cadence.max(1));
        if self.accumule >= pas {
            // Une seule capture par trame rendue : si le rendu est plus lent que la cadence, on
            // n'accumule pas de dette (ffmpeg recevra moins de trames, la video restera a l'heure
            // a la cadence pres).
            self.accumule = (self.accumule - pas).min(pas);
            return true;
        }
        false
    }
}

/// Touche : demarre ou arrete.
pub fn basculer_system(
    keyboard: Res<ButtonInput<KeyCode>>,
    bindings: Option<Res<crate::keybindings::KeyBindings>>,
    time: Res<Time<Real>>,
    mut enregistrement: ResMut<Enregistrement>,
    mut chat: Option<ResMut<crate::chat_ui::ChatLog>>,
) {
    let appuyee = bindings.is_some_and(|b| crate::keybindings::action_just_pressed(&b, &keyboard, crate::keybindings::Action::ToggleRecording));
    if !appuyee {
        return;
    }
    let maintenant = time.elapsed_secs_f64();
    let message = if enregistrement.en_cours.is_some() {
        match enregistrement.arreter(maintenant) {
            Some((fichier, ecrites, perdues, duree)) => format!("Enregistrement termine : {} ({ecrites} images, {perdues} perdues, {duree:.1} s).", fichier.display()),
            None => "Enregistrement termine.".to_string(),
        }
    } else {
        let fichier = enregistrement.demarrer(maintenant);
        format!("Enregistrement demarre ({} i/s, crf {}, {}) : {}", enregistrement.cadence, enregistrement.qualite, enregistrement.encodeur_choisi, fichier.display())
    };
    info!("[video] {message}");
    if let Some(chat) = chat.as_deref_mut() {
        chat.push_system(&message);
    }
}

/// A chaque trame due, une capture de la fenetre ; l'observateur pousse la trame au fil.
pub fn capturer_system(mut commands: Commands, time: Res<Time<Real>>, mut enregistrement: ResMut<Enregistrement>) {
    if !enregistrement.capture_due(time.delta_secs_f64()) {
        return;
    }
    // Pas plus de trois relectures en attente : au-dela, on saute (le GPU ou le disque ne suit pas).
    if enregistrement.en_vol.load(Ordering::SeqCst) >= 3 {
        if let Some(s) = enregistrement.en_cours.as_ref() {
            if let Ok(mut n) = s.perdues.lock() {
                *n += 1;
            }
        }
        return;
    }
    let Some(session) = enregistrement.en_cours.as_mut() else { return };
    let numero = session.prochaine;
    session.prochaine += 1;
    let envoi = session.envoi.clone();
    let perdues = session.perdues.clone();
    let jeton = JetonEnVol::prendre(&enregistrement.en_vol);
    commands.spawn((Screenshot::primary_window(), CaptureEnVol { depuis: time.elapsed_secs_f64() })).observe(move |capture: On<ScreenshotCaptured>| {
        let _ = &jeton;
        let image = &capture.image;
        let Some(octets) = image.data.clone() else { return };
        let bgra = matches!(image.texture_descriptor.format, TextureFormat::Bgra8Unorm | TextureFormat::Bgra8UnormSrgb);
        let trame = Trame { numero, largeur: image.width(), hauteur: image.height(), bgra, octets };
        if let Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) = envoi.try_send(trame) {
            if let Ok(mut n) = perdues.lock() {
                *n += 1;
            }
        }
    });
}

#[derive(Component)]
pub struct IndicateurVideo;

/// Le point rouge « REC » : visible pendant l'enregistrement, clignotant.
pub fn indicateur_system(
    mut commands: Commands,
    time: Res<Time<Real>>,
    enregistrement: Res<Enregistrement>,
    mut indicateur: Query<(Entity, &mut Text, &mut TextColor), With<IndicateurVideo>>,
) {
    let actif = enregistrement.en_cours.is_some();
    match indicateur.iter_mut().next() {
        Some((e, _, _)) if !actif => commands.entity(e).despawn(),
        Some((_, mut texte, mut couleur)) => {
            let duree = enregistrement.en_cours.as_ref().map(|s| time.elapsed_secs_f64() - s.debut).unwrap_or(0.0);
            texte.0 = format!("\u{25CF} REC {:02}:{:02}", (duree / 60.0) as u32, duree as u32 % 60);
            let a = if crate::accessibilite::clignotement_reduit() || ((time.elapsed_secs_f64() * 2.0) as u64).is_multiple_of(2) { 1.0 } else { 0.35 };
            couleur.0 = Color::srgba(1.0, 0.15, 0.15, a);
        }
        None if actif => {
            commands.spawn((
                Text::new("\u{25CF} REC"),
                TextFont { font_size: bevy::text::FontSize::Px(20.0), ..default() },
                TextColor(Color::srgb(1.0, 0.15, 0.15)),
                Node { position_type: PositionType::Absolute, top: Val::Px(40.0), left: Val::Px(10.0), ..default() },
                GlobalZIndex(1001),
                IndicateurVideo,
            ));
        }
        None => {}
    }
}

/// A la sortie du programme, une session ouverte est fermee proprement (le fichier reste lisible).
pub fn fermer_a_la_sortie_system(mut sorties: MessageReader<AppExit>, time: Res<Time<Real>>, mut enregistrement: ResMut<Enregistrement>) {
    if sorties.read().next().is_some() && enregistrement.en_cours.is_some() {
        if let Some((fichier, ecrites, ..)) = enregistrement.arreter(time.elapsed_secs_f64()) {
            info!("[video] ferme a la sortie : {} ({ecrites} images)", fichier.display());
        }
    }
}

pub struct EnregistrementVideoPlugin;

impl Plugin for EnregistrementVideoPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Enregistrement>()
            .add_systems(Update, (basculer_system, capturer_system, indicateur_system, fermer_a_la_sortie_system, purger_les_captures_perimees_system).chain());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;

    #[test]
    fn cadence_fixe_une_capture_par_pas() {
        let mut e = Enregistrement { cadence: 30, ..Default::default() };
        assert!(!e.capture_due(1.0), "sans session, jamais");
        let (envoi, _reception) = sync_channel::<Trame>(1);
        e.en_cours = Some(Session { fichier: PathBuf::new(), envoi, prochaine: 0, perdues: Arc::default(), ecrites: Arc::default(), fil: None, debut: 0.0 });
        // A 60 i/s rendues, une capture sur deux.
        let captures = (0..60).filter(|_| e.capture_due(1.0 / 60.0)).count();
        assert!((29..=31).contains(&captures), "{captures}");
        // Rendu lent (10 i/s) : une capture par trame, sans dette.
        let captures = (0..10).filter(|_| e.capture_due(0.1)).count();
        assert_eq!(captures, 10);
    }

    /// TSK-1428 : le compteur de captures en vol baisse quand la capture est servie (observateur
    /// declenche puis entite detruite, comme `clear_screenshots`) et aussi quand Bevy ecarte un
    /// doublon (entite detruite sans declenchement, `extract_screenshots`) ; une capture jamais
    /// servie est abandonnee apres `CAPTURE_PERIMEE_S`.
    #[test]
    fn tsk1428_en_vol_ne_fuit_pas_en_cas_de_collision() {
        let mut monde = World::new();
        let compteur: Arc<AtomicU32> = Arc::default();
        let declenchements: Arc<AtomicU32> = Arc::default();
        let lancer = |monde: &mut World| {
            let jeton = JetonEnVol::prendre(&compteur);
            let vus = declenchements.clone();
            let e = monde.spawn((Screenshot::primary_window(), CaptureEnVol { depuis: 0.0 })).id();
            monde.entity_mut(e).observe(move |_: On<ScreenshotCaptured>| {
                let _ = &jeton;
                vus.fetch_add(1, Ordering::SeqCst);
            });
            monde.flush();
            e
        };
        // Deux captures dans la meme trame : enregistrement et direct sur la meme fenetre.
        let a = lancer(&mut monde);
        let b = lancer(&mut monde);
        assert_eq!(compteur.load(Ordering::SeqCst), 2);
        // La premiere est servie : declenchement, puis destruction a la trame suivante.
        monde.trigger(ScreenshotCaptured { entity: a, image: Image::default() });
        monde.flush();
        assert_eq!(declenchements.load(Ordering::SeqCst), 1);
        monde.despawn(a);
        monde.flush();
        assert_eq!(compteur.load(Ordering::SeqCst), 1);
        // La seconde est le doublon ecarte par Bevy : detruite sans declenchement.
        monde.despawn(b);
        monde.flush();
        assert_eq!(compteur.load(Ordering::SeqCst), 0, "le doublon doit rendre sa place");
        assert_eq!(declenchements.load(Ordering::SeqCst), 1);
        // Plus de dix collisions de suite : le compteur revient toujours a zero.
        for _ in 0..12 {
            let x = lancer(&mut monde);
            let y = lancer(&mut monde);
            monde.despawn(x);
            monde.despawn(y);
            monde.flush();
        }
        assert_eq!(compteur.load(Ordering::SeqCst), 0);
        // Capture jamais servie : abandonnee par la purge apres le delai.
        let c = lancer(&mut monde);
        assert_eq!(compteur.load(Ordering::SeqCst), 1);
        let mut temps = Time::<Real>::default();
        let depart = temps.startup();
        temps.update_with_instant(depart);
        temps.update_with_instant(temps.startup() + std::time::Duration::from_secs_f64(CAPTURE_PERIMEE_S + 1.0));
        monde.insert_resource(temps);
        monde.run_system_once(purger_les_captures_perimees_system).unwrap();
        monde.flush();
        assert!(monde.get_entity(c).is_err());
        assert_eq!(compteur.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn encodeurs_resolution_et_son() {
        let liste = lire_les_encodeurs(" V....D libx264              libx264 H.264\n V....D h264_nvenc           NVIDIA NVENC\n A....D aac                  AAC\n V..... hevc_nvenc  x\n");
        assert_eq!(liste, vec!["libx264".to_string(), "h264_nvenc".to_string()]);
        assert_eq!(encodeur_materiel(&liste), Some("h264_nvenc"));
        assert_eq!(encodeur_materiel(&["libx264".to_string()]), None);
        let r = Reglages { encodeur: "h264_nvenc".into(), hauteur: 720, audio: Some(("pulse".into(), "default".into())) };
        let a = arguments_ffmpeg_avec(2560, 1440, true, 30, 20, std::path::Path::new("x.mp4"), &r);
        assert!(a.windows(2).any(|w| w == ["-vf", "scale=-2:720"]), "{a:?}");
        assert!(a.windows(2).any(|w| w == ["-c:v", "h264_nvenc"]) && a.windows(2).any(|w| w == ["-cq", "20"]), "{a:?}");
        assert!(a.windows(2).any(|w| w == ["-f", "pulse"]) && a.windows(2).any(|w| w == ["-c:a", "aac"]) && !a.contains(&"-an".to_string()), "{a:?}");
    }

    #[test]
    fn arguments_ffmpeg_et_date() {
        let a = arguments_ffmpeg(1920, 1080, true, 30, 20, std::path::Path::new("x.mp4"));
        assert!(a.windows(2).any(|w| w == ["-pix_fmt", "bgra"]));
        assert!(a.windows(2).any(|w| w == ["-s", "1920x1080"]));
        assert_eq!(a.last().map(String::as_str), Some("x.mp4"));
        assert_eq!(date_civile(0), (1970, 1, 1));
        assert_eq!(date_civile(20_747), (2026, 10, 21));
    }
}
