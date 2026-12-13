//! [Réseau] TSK-097 -- journal texte des événements SMSG reçus (Create/
//! Movement/Spline/OutOfRange/Values, statut de connexion, combat), en plus
//! des `info!`/`debug!` déjà envoyés vers la console. Sert à inspecter une
//! session sans dépendre de copiés-collés manuels du terminal : le fichier
//! est réinitialisé à chaque lancement (`init_smsg_log_system`, `Startup`)
//! puis complété en continu par `log_smsg`, appelée depuis les mêmes points
//! de diagnostic déjà existants dans `net_entities.rs`/`net_movement.rs`.

use std::io::Write;

use bevy::prelude::*;

/// Chemin absolu (même convention que `OBJECTS_DIR`, `main.rs`) -- pas de
/// dépendance au répertoire courant du process.
fn smsg_log_path() -> std::path::PathBuf {
    crate::chemins::fichier_de_log("smsg.log")
}

/// Vide/recrée le journal au lancement, pour ne pas accumuler des sessions
/// précédentes sans rapport avec la session en cours.
pub fn init_smsg_log_system() {
    if let Some(dir) = smsg_log_path().parent() {
        let _ = quest3d_plateforme::fs::create_dir_all(dir);
    }
    if let Err(e) = quest3d_plateforme::fs::write(smsg_log_path(), "") {
        warn!("smsg_log: impossible d'initialiser {} -- {e}", smsg_log_path().display());
    }
}

/// Ajoute une ligne au journal (best-effort -- une erreur d'écriture ne doit
/// jamais interrompre la boucle de jeu, seulement être signalée une fois).
pub fn log_smsg(line: &str) {
    let Ok(mut file) = quest3d_plateforme::fs::OpenOptions::new().append(true).open(smsg_log_path()) else {
        return;
    };
    let _ = writeln!(file, "{line}");
}
