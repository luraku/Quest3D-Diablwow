//! TSK-756 -- sonde : quelles lectures sous `objects_dir()` (le bake) sont réellement faites ?
//!
//! Sonde temporaire, active seulement avec `QUEST3D_SONDE_BAKE=1`. Chaque lecture distincte
//! est ajoutée une seule fois à `<QUEST3D_LOGS_DIR ou logs>/sonde_bake.log`, au format
//! `categorie<TAB>existe|absent<TAB>chemin`. Aucun effet sur le rendu ni sur les chemins lus.
//!
//! Résumé après un parcours :
//! `cut -f1,2 logs/sonde_bake.log | sort | uniq -c | sort -rn`
//!
//! À retirer quand TSK-756 C07 est vérifié (plus aucune lecture du bake).

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::collections::HashSet;
use std::io::Write;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

fn active() -> bool {
    static ACTIVE: OnceLock<bool> = OnceLock::new();
    *ACTIVE.get_or_init(|| quest3d_plateforme::env::var("QUEST3D_SONDE_BAKE").is_ok_and(|v| v == "1"))
}

/// Note une lecture du bake (`categorie` : `eau`, `wmoliquid`, `modele`, `creature`,
/// `gameobject`, `avatar`, `json`).
pub fn lecture(categorie: &str, chemin: &Path) {
    if !active() {
        return;
    }
    static VUS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let ligne = format!(
        "{categorie}\t{}\t{}",
        if chemin.existe() { "existe" } else { "absent" },
        chemin.display()
    );
    let Ok(mut vus) = VUS.get_or_init(Default::default).lock() else {
        return;
    };
    if !vus.insert(ligne.clone()) {
        return;
    }
    let dossier = quest3d_plateforme::env::var("QUEST3D_LOGS_DIR").unwrap_or_else(|_| "logs".into());
    let _ = quest3d_plateforme::fs::create_dir_all(&dossier);
    if let Ok(mut f) = quest3d_plateforme::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(Path::new(&dossier).join("sonde_bake.log"))
    {
        let _ = writeln!(f, "{ligne}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inactive_par_defaut_ne_cree_rien() {
        // Sans QUEST3D_SONDE_BAKE=1 dans l'environnement du test, aucun fichier n'est écrit.
        lecture("eau", Path::new("/inexistant/water_1_1.json"));
        assert!(!active());
    }
}
