//! TSK-987 (suite) -- son du direct : capture du micro et du son du jeu par `cpal`, melange, mise
//! a 48 kHz stereo, encodage AAC-LC par l'encodeur natif de ffmpeg, lance comme processus a part
//! (TSK-1428 : remplace `fdk-aac`, dont la licence Fraunhofer est incompatible avec l'AGPL-3.0 ;
//! sans ffmpeg, la piste reste muette et le direct continue). Le son du jeu
//! est pris en boucle de retour sur la sortie par defaut (WASAPI sous Windows) ou sur le
//! peripherique d'entree nomme par `QUEST3D_STREAM_GAME_DEVICE` (moniteur PulseAudio, BlackHole,
//! etc.). Sans capture, le melangeur rend du silence : la piste AAC existe toujours.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use bevy::log::warn;

pub const CADENCE: u32 = 48_000;
pub const VOIES: usize = 2;
/// Echantillons (par voie) d'une image AAC.
pub const IMAGE_AAC: usize = 1024;
/// Profondeur maximale de chaque file (2 s) : au-dela, le plus ancien est jete (pas de derive).
const PROFONDEUR_MAX: usize = CADENCE as usize * VOIES * 2;

/// Une source melangee : file d'echantillons f32 stereo entrelaces a 48 kHz, et son gain.
#[derive(Default)]
pub struct Source {
    pub file: VecDeque<f32>,
    pub gain: f32,
    pub active: bool,
}

/// Le melangeur partage entre les rappels `cpal` et le fil de diffusion.
#[derive(Default)]
pub struct Melangeur {
    pub micro: Source,
    pub jeu: Source,
}

impl Melangeur {
    /// Tire `trames` trames stereo melangees en i16 ; une source vide rend du silence.
    pub fn tirer(&mut self, trames: usize) -> Vec<i16> {
        let n = trames * VOIES;
        let mut sortie = vec![0i16; n];
        for echantillon in sortie.iter_mut() {
            let mut v = 0.0f32;
            for s in [&mut self.micro, &mut self.jeu] {
                if let Some(x) = s.file.pop_front() {
                    v += x * s.gain;
                }
            }
            *echantillon = (v.clamp(-1.0, 1.0) * 32767.0) as i16;
        }
        sortie
    }
}

/// Met des echantillons entrelaces (`voies` voies, `cadence` Hz) en stereo 48 kHz dans `file`
/// (interpolation lineaire, voies au-dela de 2 ignorees, mono duplique).
pub fn verser(file: &mut VecDeque<f32>, donnees: &[f32], voies: usize, cadence: u32) {
    if voies == 0 || cadence == 0 {
        return;
    }
    let trames = donnees.len() / voies;
    if trames == 0 {
        return;
    }
    let rapport = f64::from(cadence) / f64::from(CADENCE);
    let trames_sortie = (trames as f64 / rapport).floor().max(1.0) as usize;
    let lire = |t: usize, v: usize| donnees.get(t.min(trames - 1) * voies + v.min(voies - 1)).copied().unwrap_or(0.0);
    for i in 0..trames_sortie {
        let pos = i as f64 * rapport;
        let t0 = pos.floor() as usize;
        let f = (pos - t0 as f64) as f32;
        for v in 0..VOIES {
            let a = lire(t0, v);
            let b = lire(t0 + 1, v);
            file.push_back(a + (b - a) * f);
        }
    }
    while file.len() > PROFONDEUR_MAX {
        file.pop_front();
    }
}

/// Reglages de capture.
#[derive(Clone, Debug, PartialEq)]
pub struct ReglagesAudio {
    pub micro: bool,
    pub jeu: bool,
    pub gain_micro: f32,
    pub gain_jeu: f32,
}

impl Default for ReglagesAudio {
    fn default() -> Self {
        Self { micro: false, jeu: true, gain_micro: 1.0, gain_jeu: 0.8 }
    }
}

/// Les flux `cpal` ouverts ; ils vivent tant que la capture existe.
pub struct Capture {
    _flux: Vec<cpal::Stream>,
    pub melangeur: Arc<Mutex<Melangeur>>,
    pub description: String,
}

/// Nom lisible d'un peripherique.
fn nom_du_peripherique(d: &cpal::Device) -> String {
    use cpal::traits::DeviceTrait;
    #[allow(deprecated)]
    d.name().unwrap_or_default()
}

fn ouvrir(device: &cpal::Device, config: cpal::SupportedStreamConfig, melangeur: Arc<Mutex<Melangeur>>, micro: bool) -> Result<cpal::Stream, String> {
    use cpal::traits::{DeviceTrait, StreamTrait};
    let voies = usize::from(config.channels());
    let cadence = config.sample_rate();
    let format = config.sample_format();
    let erreur = |e: cpal::StreamError| warn!("[stream] capture audio : {e}");
    let pousser = move |donnees: &[f32]| {
        if let Ok(mut m) = melangeur.lock() {
            let s = if micro { &mut m.micro } else { &mut m.jeu };
            verser(&mut s.file, donnees, voies, cadence);
        }
    };
    let flux = match format {
        cpal::SampleFormat::F32 => device.build_input_stream(&config.into(), move |d: &[f32], _| pousser(d), erreur, None),
        cpal::SampleFormat::I16 => device.build_input_stream(&config.into(), move |d: &[i16], _| pousser(&d.iter().map(|x| f32::from(*x) / 32768.0).collect::<Vec<_>>()), erreur, None),
        cpal::SampleFormat::U16 => device.build_input_stream(&config.into(), move |d: &[u16], _| pousser(&d.iter().map(|x| (f32::from(*x) - 32768.0) / 32768.0).collect::<Vec<_>>()), erreur, None),
        autre => return Err(format!("format d'echantillon non gere : {autre:?}")),
    }
    .map_err(|e| e.to_string())?;
    flux.play().map_err(|e| e.to_string())?;
    Ok(flux)
}

/// Le peripherique du son du jeu : `QUEST3D_STREAM_GAME_DEVICE` (nom d'une entree) ; sinon, sous
/// Windows, la sortie par defaut en boucle de retour (WASAPI) ; ailleurs, aucun.
fn peripherique_du_jeu(host: &cpal::Host) -> Option<(cpal::Device, cpal::SupportedStreamConfig, String)> {
    use cpal::traits::{DeviceTrait, HostTrait};
    if let Ok(nom) = quest3d_plateforme::env::var("QUEST3D_STREAM_GAME_DEVICE") {
        let voulu = nom.to_lowercase();
        let d = host.input_devices().ok()?.find(|d| nom_du_peripherique(d).to_lowercase().contains(&voulu))?;
        let c = d.default_input_config().ok()?;
        let n = nom_du_peripherique(&d);
        return Some((d, c, n));
    }
    if cfg!(target_os = "windows") {
        let d = host.default_output_device()?;
        let c = d.default_output_config().ok()?;
        let n = format!("{} (boucle de retour)", nom_du_peripherique(&d));
        return Some((d, c, n));
    }
    // Linux / macOS : la premiere entree qui est une boucle de retour (moniteur PulseAudio ou
    // PipeWire, BlackHole, Soundflower, Loopback), de preference celle de la sortie par defaut.
    let sortie = host.default_output_device().map(|d| nom_du_peripherique(&d).to_lowercase()).unwrap_or_default();
    let entrees: Vec<cpal::Device> = host.input_devices().ok()?.collect();
    let noms: Vec<String> = entrees.iter().map(nom_du_peripherique).collect();
    let choisi = choisir_la_boucle_de_retour(&noms, &sortie)?;
    let d = entrees.into_iter().nth(choisi)?;
    let c = d.default_input_config().ok()?;
    let n = format!("{} (boucle de retour detectee)", nom_du_peripherique(&d));
    Some((d, c, n))
}

/// Indice de la boucle de retour parmi des noms d'entrees : un moniteur qui nomme la sortie par
/// defaut d'abord, puis n'importe quel moniteur ou cable virtuel.
pub fn choisir_la_boucle_de_retour(noms: &[String], sortie_par_defaut: &str) -> Option<usize> {
    const MARQUES: [&str; 5] = ["monitor", "blackhole", "soundflower", "loopback", "virtual cable"];
    let est_une_boucle = |n: &str| MARQUES.iter().any(|m| n.contains(m));
    let minuscules: Vec<String> = noms.iter().map(|n| n.to_lowercase()).collect();
    if !sortie_par_defaut.is_empty() {
        if let Some(i) = minuscules.iter().position(|n| est_une_boucle(n) && n.contains(sortie_par_defaut)) {
            return Some(i);
        }
    }
    minuscules.iter().position(|n| est_une_boucle(n))
}

impl Capture {
    /// Ouvre ce qui est demande ; ce qui n'ouvre pas est signale et laisse en silence.
    pub fn ouvrir(reglages: &ReglagesAudio) -> Capture {
        use cpal::traits::{DeviceTrait, HostTrait};
        let host = cpal::default_host();
        let melangeur = Arc::new(Mutex::new(Melangeur::default()));
        let mut flux = Vec::new();
        let mut parties = Vec::new();
        if let Ok(mut m) = melangeur.lock() {
            m.micro.gain = reglages.gain_micro;
            m.jeu.gain = reglages.gain_jeu;
        }
        if reglages.micro {
            match host.default_input_device().and_then(|d| d.default_input_config().ok().map(|c| (d, c))) {
                Some((d, c)) => match ouvrir(&d, c, melangeur.clone(), true) {
                    Ok(f) => {
                        parties.push(format!("micro {}", nom_du_peripherique(&d)));
                        flux.push(f);
                        if let Ok(mut m) = melangeur.lock() {
                            m.micro.active = true;
                        }
                    }
                    Err(e) => warn!("[stream] micro non ouvert : {e}"),
                },
                None => warn!("[stream] aucun micro par defaut"),
            }
        }
        if reglages.jeu {
            match peripherique_du_jeu(&host) {
                Some((d, c, nom)) => match ouvrir(&d, c, melangeur.clone(), false) {
                    Ok(f) => {
                        parties.push(format!("jeu {nom}"));
                        flux.push(f);
                        if let Ok(mut m) = melangeur.lock() {
                            m.jeu.active = true;
                        }
                    }
                    Err(e) => warn!("[stream] son du jeu non ouvert ({nom}) : {e}"),
                },
                None => warn!("[stream] son du jeu : aucune boucle de retour trouvee (moniteur PulseAudio/PipeWire, BlackHole...) ; QUEST3D_STREAM_GAME_DEVICE=<nom> pour en imposer une"),
            }
        }
        let description = if parties.is_empty() { "silence".to_string() } else { parties.join(", ") };
        Capture { _flux: flux, melangeur, description }
    }
}

/// L'encodeur AAC-LC 48 kHz stereo : `ffmpeg -c:a aac` recoit le PCM sur son entree et rend de
/// l'ADTS sur sa sortie, decoupe par un fil en images brutes. `asc` : sa configuration.
pub struct EncodeurAac {
    enfant: std::process::Child,
    images: std::sync::mpsc::Receiver<Vec<u8>>,
    pub asc: Vec<u8>,
}

/// `AudioSpecificConfig` AAC-LC (type 2), 48 kHz (indice 3), stereo (2) : 00010 0011 0010 000.
pub const ASC_AAC_LC_48K_STEREO: [u8; 2] = [0x11, 0x90];

/// Arguments `ffmpeg` de l'encodeur AAC (PCM s16le 48 kHz stereo en entree, ADTS en sortie).
pub fn arguments_ffmpeg_aac(debit_kbps: u32) -> Vec<String> {
    let debit = format!("{}k", debit_kbps.clamp(32, 320));
    ["-hide_banner", "-loglevel", "error", "-f", "s16le", "-ar", "48000", "-ac", "2", "-i", "-", "-c:a", "aac", "-profile:a", "aac_low", "-b:a", &debit, "-f", "adts", "-flush_packets", "1", "-"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

impl EncodeurAac {
    pub fn nouveau(debit_kbps: u32) -> Result<Self, String> {
        use std::io::Read;
        let ffmpeg = crate::movie_player::trouver_ffmpeg().ok_or("ffmpeg introuvable (PATH, /opt/homebrew/bin, /usr/local/bin, /usr/bin) : installez ffmpeg pour avoir le son du direct")?;
        let mut enfant = std::process::Command::new(ffmpeg)
            .args(arguments_ffmpeg_aac(debit_kbps))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::inherit())
            .spawn()
            .map_err(|e| format!("ffmpeg (aac) : {e}"))?;
        let mut sortie = enfant.stdout.take().ok_or("ffmpeg sans sortie")?;
        let (envoi, images) = std::sync::mpsc::channel::<Vec<u8>>();
        std::thread::Builder::new()
            .name("quest3d-stream-aac".into())
            .spawn(move || {
                let mut reste = Vec::new();
                let mut tampon = [0u8; 16_384];
                while let Ok(n @ 1..) = sortie.read(&mut tampon) {
                    reste.extend_from_slice(&tampon[..n]);
                    while let Some(longueur) = longueur_adts(&reste) {
                        let image = reste.drain(..longueur).collect::<Vec<u8>>();
                        let Some(brut) = sans_en_tete_adts(&image) else { return };
                        if envoi.send(brut.to_vec()).is_err() {
                            return;
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { enfant, images, asc: ASC_AAC_LC_48K_STEREO.to_vec() })
    }

    /// Donne une image (1 024 trames stereo entrelacees) ; rend les images AAC brutes deja pretes
    /// (sans en-tete ADTS : FLV porte les images nues), dans l'ordre. ffmpeg en retient trois
    /// (64 ms) tant que le flux coule.
    pub fn encoder(&mut self, pcm: &[i16]) -> Result<Vec<Vec<u8>>, String> {
        use std::io::Write;
        let entree = self.enfant.stdin.as_mut().ok_or("ffmpeg sans entree")?;
        let octets: Vec<u8> = pcm.iter().flat_map(|x| x.to_le_bytes()).collect();
        entree.write_all(&octets).map_err(|e| format!("ffmpeg (aac) : {e}"))?;
        if let Ok(Some(s)) = self.enfant.try_wait() {
            return Err(format!("ffmpeg (aac) s'est arrete ({s})"));
        }
        Ok(self.images.try_iter().collect())
    }
}

impl Drop for EncodeurAac {
    fn drop(&mut self) {
        // Arret immediat : le fil son ne doit pas attendre la fin d'ffmpeg.
        let _ = self.enfant.kill();
        let _ = self.enfant.wait();
    }
}

/// Longueur de l'image ADTS en tete de `tampon`, si elle est complete.
fn longueur_adts(tampon: &[u8]) -> Option<usize> {
    if tampon.len() < 7 {
        return None;
    }
    let longueur = (usize::from(tampon[3] & 0x03) << 11) | (usize::from(tampon[4]) << 3) | usize::from(tampon[5] >> 5);
    (longueur >= 7 && tampon.len() >= longueur).then_some(longueur)
}

/// Corps d'une image ADTS (une seule `raw_data_block`) : saute l'en-tete de 7 octets, 9 avec CRC.
pub fn sans_en_tete_adts(adts: &[u8]) -> Option<&[u8]> {
    if adts.len() < 7 || adts[0] != 0xFF || adts[1] & 0xF6 != 0xF0 {
        return None;
    }
    let longueur = (usize::from(adts[3] & 0x03) << 11) | (usize::from(adts[4]) << 3) | usize::from(adts[5] >> 5);
    let en_tete = if adts[1] & 0x01 == 1 { 7 } else { 9 };
    adts.get(en_tete..longueur)
}

/// Message audio FLV : en-tete de sequence (`AudioSpecificConfig`).
pub fn message_audio_de_sequence(asc: &[u8]) -> Vec<u8> {
    let mut m = vec![0xAF, 0x00];
    m.extend_from_slice(asc);
    m
}

/// Message audio FLV : une image AAC brute.
pub fn message_audio_d_image(aac: &[u8]) -> Vec<u8> {
    let mut m = vec![0xAF, 0x01];
    m.extend_from_slice(aac);
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_boucle_de_retour_est_detectee() {
        let noms: Vec<String> = ["Casque USB", "Monitor of Casque USB", "Monitor of HDMI", "BlackHole 2ch"].iter().map(|s| s.to_string()).collect();
        assert_eq!(choisir_la_boucle_de_retour(&noms, "hdmi"), Some(2));
        assert_eq!(choisir_la_boucle_de_retour(&noms, "inconnu"), Some(1));
        assert_eq!(choisir_la_boucle_de_retour(&noms[..1], ""), None);
    }

    #[test]
    fn reechantillonnage_et_melange() {
        let mut file = VecDeque::new();
        // 2 trames mono a 24 kHz -> 4 trames stereo a 48 kHz.
        verser(&mut file, &[0.0, 1.0], 1, 24_000);
        assert_eq!(file.len(), 8);
        assert!((file[2] - 0.5).abs() < 1e-6 && (file[3] - 0.5).abs() < 1e-6);
        let mut m = Melangeur::default();
        m.micro.gain = 0.5;
        m.jeu.gain = 1.0;
        m.micro.file.extend([1.0, 1.0]);
        m.jeu.file.extend([0.25, -2.0]);
        let s = m.tirer(2);
        assert_eq!(s.len(), 4);
        assert_eq!(s[0], (0.75f32 * 32767.0) as i16);
        assert_eq!(s[1], -32767);
        assert_eq!(&s[2..], &[0, 0], "sources vides : silence");
    }

    /// Signal synthetique (440 Hz a gauche, 1 kHz a droite) par ffmpeg (saute sans ffmpeg) :
    /// images ADTS LC 48 kHz stereo (= l'ASC annonce), une image par image donnee, debit proche
    /// de la consigne, et ffmpeg relit le flux avec un son proche de l'original (TSK-1428).
    #[test]
    fn aac_encode_un_signal_synthetique() {
        let Some(ffmpeg) = crate::movie_player::trouver_ffmpeg() else {
            eprintln!("ffmpeg absent : test saute");
            return;
        };
        let mut enc = EncodeurAac::nouveau(128).expect("encodeur AAC");
        assert_eq!(enc.asc, vec![0x11, 0x90]);
        let images = 94; // ~2 s
        let pcm: Vec<i16> = (0..IMAGE_AAC * images)
            .flat_map(|n| {
                let t = n as f32 / CADENCE as f32;
                [(f32::sin(t * 440.0 * std::f32::consts::TAU) * 8000.0) as i16, (f32::sin(t * 1000.0 * std::f32::consts::TAU) * 8000.0) as i16]
            })
            .collect();
        let debut = std::time::Instant::now();
        let mut bruts = Vec::new();
        for bloc in pcm.chunks(IMAGE_AAC * VOIES) {
            bruts.extend(enc.encoder(bloc).expect("encode"));
        }
        let ecoule = debut.elapsed();
        // Les dernieres images arrivent un peu apres (tube et fil de lecture).
        let attente = std::time::Instant::now();
        while bruts.len() < images - 3 && attente.elapsed() < std::time::Duration::from_secs(5) {
            bruts.extend(enc.images.try_iter());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        drop(enc);
        assert!(bruts.len() >= images - 3 && bruts.len() <= images + 1, "{} images AAC pour {images}", bruts.len());
        assert!(bruts.iter().all(|b| !b.is_empty() && b.len() < 2048));
        let total: usize = bruts.iter().map(Vec::len).sum();
        let kbps = total as f64 * 8.0 / (bruts.len() as f64 * IMAGE_AAC as f64 / CADENCE as f64) / 1000.0;
        eprintln!("AAC : {} images, {kbps:.1} kbit/s, {:.2} ms par image donnee", bruts.len(), ecoule.as_secs_f64() * 1000.0 / images as f64);
        assert!((40.0..=150.0).contains(&kbps), "debit {kbps:.1} kbit/s pour 128 demandes");
        // Relecture : images nues + ASC remises en ADTS (comme un serveur FLV), decodees par ffmpeg.
        let mut adts = Vec::new();
        for b in &bruts {
            let longueur = b.len() + 7;
            // LC (profil 1), indice 3, 2 voies, sans CRC.
            adts.extend_from_slice(&[0xFF, 0xF1, 0x4C, 0x80 | (longueur >> 11) as u8, (longueur >> 3) as u8, ((longueur & 7) << 5) as u8 | 0x1F, 0xFC]);
            adts.extend_from_slice(b);
        }
        let fichier = std::env::temp_dir().join(format!("quest3d-aac-{}.aac", std::process::id()));
        std::fs::write(&fichier, &adts).unwrap();
        let sortie = std::process::Command::new(ffmpeg).args(["-hide_banner", "-loglevel", "error", "-i"]).arg(&fichier).args(["-f", "s16le", "-ac", "2", "-ar", "48000", "-"]).output().expect("ffmpeg decode");
        let _ = std::fs::remove_file(&fichier);
        assert!(sortie.status.success(), "{}", String::from_utf8_lossy(&sortie.stderr));
        let decode: Vec<i16> = sortie.stdout.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
        // Energie de la voie gauche sur 1 s au milieu (le retard d'ffmpeg ne change pas l'energie).
        let rms = |x: &[i16]| (x.iter().step_by(2).map(|v| f64::from(*v).powi(2)).sum::<f64>() / (x.len() / 2) as f64).sqrt();
        let (a, b) = (rms(&pcm[24_000 * 2..72_000 * 2]), rms(&decode[24_000 * 2..72_000 * 2]));
        eprintln!("AAC : energie {a:.0} en entree, {b:.0} apres decodage");
        assert!((b / a - 1.0).abs() < 0.1, "energie {a:.0} -> {b:.0}");
        assert_eq!(message_audio_de_sequence(&ASC_AAC_LC_48K_STEREO), vec![0xAF, 0, 0x11, 0x90]);
        assert_eq!(message_audio_d_image(&[1, 2])[..2], [0xAF, 1]);
    }

    #[test]
    fn en_tete_adts_retire() {
        // En-tete ADTS sans CRC, longueur 9 (7 + 2 octets de charge).
        let adts = [0xFF, 0xF1, 0x4C, 0x80, 0x01, 0x3F, 0xFC, 0xAA, 0xBB];
        assert_eq!(sans_en_tete_adts(&adts), Some(&[0xAA, 0xBB][..]));
        assert_eq!(sans_en_tete_adts(&[0u8; 9]), None);
    }
}
