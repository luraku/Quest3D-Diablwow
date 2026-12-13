//! TSK-294 -- journal texte dédié au streaming des tuiles (ADT natif MPQ,
//! fallback baked JSON, manifeste de textures, placements) : `smsg.log`
//! (voir `smsg_log.rs`) duplique DÉJÀ toute la console, ce qui le rend
//! inutilisable pour cibler spécifiquement les diagnostics de chargement de
//! terrain (noyés dans les milliers de lignes SMSG/spawn de créatures). Ce
//! fichier ne reçoit que les lignes explicitement écrites via `log_tile`,
//! depuis `adt_loader.rs` et `tiles.rs`.
//!
//! Comme `smsg_log.rs` : réinitialisé à chaque lancement, écriture
//! best-effort (une erreur d'E/S ne doit jamais interrompre la boucle de jeu).

use std::io::Write;

use bevy::prelude::*;

fn tiles_log_path() -> std::path::PathBuf {
    crate::chemins::fichier_de_log("tiles.log")
}

/// Vide/recrée le journal au lancement.
pub fn init_tiles_log_system() {
    if let Some(dir) = tiles_log_path().parent() {
        let _ = quest3d_plateforme::fs::create_dir_all(dir);
    }
    if let Err(e) = quest3d_plateforme::fs::write(tiles_log_path(), "") {
        warn!("tiles_log: impossible d'initialiser {} -- {e}", tiles_log_path().display());
    }
}

/// Ajoute une ligne horodatée (secondes écoulées depuis le process, cohérent
/// avec `smsg_log.rs`) au journal dédié aux tuiles.
pub fn log_tile(line: &str) {
    let Ok(mut file) = quest3d_plateforme::fs::OpenOptions::new().append(true).open(tiles_log_path()) else {
        return;
    };
    let secs = quest3d_plateforme::time::SystemTime::now()
        .duration_since(quest3d_plateforme::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let _ = writeln!(file, "{secs:.3} {line}");
}
