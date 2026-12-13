//! Relevé de la mémoire du client (pression mémoire sur mobile : lancements erratiques sous Android).
//!
//! Un fil indépendant du rendu note, toutes les 2 s pendant les 2 premières minutes puis toutes les 10 s, la mémoire
//! résidente du processus (`VmRSS`, pic `VmHWM`), la mémoire graphique du système (`GpuTotal`, pilote Adreno) et la
//! mémoire disponible (`MemAvailable`), lues dans `/proc`, avec la pire durée de trame de l'intervalle. Le fil n'attend
//! pas les trames : un chargement qui bloque l'image est quand même mesuré. Les étapes du chargement s'y ajoutent par
//! [`etape`], et une panique y est écrite avant que le processus meure.
//!
//! Chaque lancement a son fichier, `<QUEST3D_LOGS_DIR>/lancements/<horodatage>.log`, écrit ligne à ligne (rien n'est
//! perdu si le système tue le processus) ; les 30 derniers sont gardés. Les lignes vont aussi sur la sortie d'erreur
//! (logcat `RustStdoutStderr` sous Android). Sans `/proc` (macOS, navigateur), rien n'est journalisé.

use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

/// Fichiers de lancement gardés.
const LANCEMENTS_GARDES: usize = 30;

static FICHIER: Mutex<Option<std::fs::File>> = Mutex::new(None);
/// Pire durée de trame (ms) depuis le dernier relevé, tenue par [`noter_la_trame`].
static PIRE_TRAME_MS: AtomicU32 = AtomicU32::new(0);
static TRAMES: AtomicU32 = AtomicU32::new(0);

/// Champ `nom` (en kio) d'un fichier au format de `/proc/self/status` ou `/proc/meminfo`.
fn champ_kio(texte: &str, nom: &str) -> Option<u64> {
    texte.lines().find_map(|l| l.strip_prefix(nom)?.strip_prefix(':')?.split_whitespace().next()?.parse().ok())
}

/// Mémoire du moment, en Mio.
pub struct Mesure {
    pub residente: u64,
    pub pic: u64,
    pub disponible: u64,
    /// Mémoire graphique de tout le système (`GpuTotal`) ; absente hors Adreno.
    pub gpu: Option<u64>,
    /// TSK-1107 : part anonyme de la résidente (tas : Lua, ECS, textures et maillages côté CPU, pilote) et
    /// part adossée à des fichiers (pages lues des MPQ projetés en mémoire, bibliothèques), que le système
    /// peut reprendre sans tuer le processus.
    pub anonyme: Option<u64>,
    pub fichiers: Option<u64>,
}

pub fn mesure() -> Option<Mesure> {
    let soi = std::fs::read_to_string("/proc/self/status").ok()?;
    let systeme = std::fs::read_to_string("/proc/meminfo").ok()?;
    Some(Mesure {
        residente: champ_kio(&soi, "VmRSS")? / 1024,
        pic: champ_kio(&soi, "VmHWM")? / 1024,
        disponible: champ_kio(&systeme, "MemAvailable")? / 1024,
        gpu: champ_kio(&systeme, "GpuTotal").map(|k| k / 1024),
        anonyme: champ_kio(&soi, "RssAnon").map(|k| k / 1024),
        fichiers: champ_kio(&soi, "RssFile").map(|k| k / 1024),
    })
}

fn texte(m: &Mesure) -> String {
    let gpu = m.gpu.map_or(String::new(), |g| format!(", gpu {g} Mio"));
    let parts = match (m.anonyme, m.fichiers) {
        (Some(a), Some(f)) => format!(" [anonyme {a}, fichiers {f}]"),
        _ => String::new(),
    };
    format!("residente {} Mio (pic {}){parts}{gpu}, disponible systeme {} Mio", m.residente, m.pic, m.disponible)
}

/// Une ligne horodatée, dans le fichier du lancement et sur la sortie d'erreur.
fn ecrire(ligne: &str) {
    let horodatage = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    eprintln!("[memoire] {ligne}");
    if let Ok(mut f) = FICHIER.lock() {
        if let Some(f) = f.as_mut() {
            let _ = writeln!(f, "{horodatage} {ligne}");
            let _ = f.flush();
        }
    }
}

/// TSK-1107 : note un fait du lancement (réglage effectif, capacité du GPU) sans mesure de mémoire.
pub fn noter(ligne: &str) {
    ecrire(ligne);
}

/// Note une étape du chargement avec la mémoire du moment.
pub fn etape(nom: &str) {
    if let Some(m) = mesure() {
        ecrire(&format!("etape « {nom} » : {}", texte(&m)));
    }
}

/// Système Bevy : retient la pire durée de trame entre deux relevés.
pub fn noter_la_trame(temps: bevy::prelude::Res<bevy::prelude::Time>) {
    PIRE_TRAME_MS.fetch_max((temps.delta_secs() * 1000.0) as u32, Ordering::Relaxed);
    TRAMES.fetch_add(1, Ordering::Relaxed);
}

/// Ouvre le fichier du lancement et efface les plus anciens.
fn ouvrir_le_fichier() {
    let Ok(dossier) = std::env::var("QUEST3D_LOGS_DIR") else { return };
    let dossier = std::path::Path::new(&dossier).join("lancements");
    if std::fs::create_dir_all(&dossier).is_err() {
        return;
    }
    if let Ok(entrees) = std::fs::read_dir(&dossier) {
        let mut anciens: Vec<_> = entrees.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "log")).collect();
        anciens.sort();
        let trop = anciens.len().saturating_sub(LANCEMENTS_GARDES - 1);
        for p in &anciens[..trop] {
            let _ = std::fs::remove_file(p);
        }
    }
    let nom = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    if let Ok(f) = std::fs::File::create(dossier.join(format!("{nom}.log"))) {
        *FICHIER.lock().unwrap() = Some(f);
    }
}

/// Lance le fil de relevé et le report des paniques (une seule fois).
pub fn demarrer_le_releve() {
    static LANCE: AtomicBool = AtomicBool::new(false);
    if LANCE.swap(true, Ordering::SeqCst) || mesure().is_none() {
        return;
    }
    ouvrir_le_fichier();
    ecrire(&format!("lancement, version {}", env!("QUEST3D_BUILD")));
    let precedent = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let fil = std::thread::current().name().unwrap_or("sans nom").to_string();
        ecrire(&format!("PANIQUE dans le fil « {fil} » : {info}"));
        if let Some(m) = mesure() {
            ecrire(&format!("memoire a la panique : {}", texte(&m)));
        }
        precedent(info);
        // TSK-1430 : sous Android, une panique laissait le processus figé (écran noir, 0 trame) ; on le termine
        // pour revenir à l'écran de démarrage, qui vit dans un autre processus.
        #[cfg(target_os = "android")]
        std::process::exit(101);
    }));
    let debut = std::time::Instant::now();
    let _ = std::thread::Builder::new().name("releve-memoire".into()).spawn(move || loop {
        let t = debut.elapsed().as_secs();
        if let Some(m) = mesure() {
            let (pire, trames) = (PIRE_TRAME_MS.swap(0, Ordering::Relaxed), TRAMES.swap(0, Ordering::Relaxed));
            ecrire(&format!("t={t}s {} ; {trames} trames, pire {pire} ms", texte(&m)));
        }
        std::thread::sleep(std::time::Duration::from_secs(if t < 120 { 2 } else { 10 }));
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn les_champs_de_proc_se_lisent_en_kio() {
        let status = "Name:\tquest3d\nVmHWM:\t  204800 kB\nVmRSS:\t  102400 kB\n";
        assert_eq!(super::champ_kio(status, "VmRSS"), Some(102400));
        assert_eq!(super::champ_kio(status, "VmHWM"), Some(204800));
        assert_eq!(super::champ_kio("MemAvailable:   5242880 kB\nGpuTotal:         454356 kB\n", "GpuTotal"), Some(454356));
        assert_eq!(super::champ_kio(status, "Absent"), None);
        let m = super::Mesure { residente: 3000, pic: 3500, disponible: 900, gpu: Some(1900), anonyme: Some(2200), fichiers: Some(780) };
        assert_eq!(super::texte(&m), "residente 3000 Mio (pic 3500) [anonyme 2200, fichiers 780], gpu 1900 Mio, disponible systeme 900 Mio");
    }
}
