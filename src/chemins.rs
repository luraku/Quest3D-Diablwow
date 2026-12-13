//! TSK-708 -- emplacements de fichiers du client, sans chemin propre a une machine.
//!
//! La racine du projet suit la convention deja utilisee par `loading.rs` :
//! `BEVY_ASSET_ROOT`, sinon le dossier courant. Chaque emplacement a une
//! variable d'environnement qui prime.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Racine du projet : `BEVY_ASSET_ROOT`, sinon le dossier courant.
pub fn racine() -> &'static Path {
    static RACINE: OnceLock<PathBuf> = OnceLock::new();
    RACINE.get_or_init(|| racine_depuis(quest3d_plateforme::env::var("BEVY_ASSET_ROOT").ok()))
}

fn racine_depuis(env: Option<String>) -> PathBuf {
    env.filter(|v| !v.trim().is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// TSK-1039 : sans `BEVY_ASSET_ROOT`, Bevy cherche `assets/` a cote de l'executable
/// (`target-q3d/release/assets`, qui n'existe pas) : ecrans sans texte ni ciel. On la pose
/// donc au demarrage, avant tout autre usage, sur le premier dossier qui contient vraiment
/// les assets : le dossier courant, puis celui de l'executable et ses parents.
/// Rend la racine retenue, ou `None` si la variable etait deja posee ou si rien n'a ete trouve.
pub fn poser_la_racine_des_assets() -> Option<PathBuf> {
    if quest3d_plateforme::env::var("BEVY_ASSET_ROOT").is_ok_and(|v| !v.trim().is_empty()) {
        return None;
    }
    let courant = quest3d_plateforme::env::current_dir().ok();
    let executable = quest3d_plateforme::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf));
    let trouvee = trouver_la_racine(courant.as_deref(), executable.as_deref())?;
    // Edition 2021, premier appel de `main`, aucun autre fil n'est encore lance.
    quest3d_plateforme::env::set_var("BEVY_ASSET_ROOT", &trouvee);
    Some(trouvee)
}

/// TSK-1124 : `assets/shaders` (suivi par git) suffit ; les polices peuvent venir du client au lancement.
fn contient_les_assets(d: &Path) -> bool {
    d.join("assets").join("shaders").est_dossier()
}

fn trouver_la_racine(courant: Option<&Path>, executable: Option<&Path>) -> Option<PathBuf> {
    if let Some(c) = courant.filter(|c| contient_les_assets(c)) {
        return Some(c.to_path_buf());
    }
    executable?.ancestors().find(|d| contient_les_assets(d)).map(Path::to_path_buf)
}

/// Dossier des journaux : `QUEST3D_LOGS_DIR`, sinon `<racine>/logs`.
pub fn dossier_des_logs() -> &'static Path {
    static LOGS: OnceLock<PathBuf> = OnceLock::new();
    LOGS.get_or_init(|| logs_depuis(quest3d_plateforme::env::var("QUEST3D_LOGS_DIR").ok(), racine()))
}

fn logs_depuis(env: Option<String>, racine: &Path) -> PathBuf {
    env.filter(|v| !v.trim().is_empty()).map(PathBuf::from).unwrap_or_else(|| racine.join("logs"))
}

/// Un fichier de journal, par exemple `fichier_de_log("net.log")`.
pub fn fichier_de_log(nom: &str) -> PathBuf {
    dossier_des_logs().join(nom)
}

/// TSK-1030 : dossiers du pack d'interface compile d'un profil, dans l'ordre de recherche :
/// celui calcule au lancement (`QUEST3D_UI_CACHE/<profil>/ui/compiled_lua/<profil>`, `zero_extraction`),
/// puis `assets/ui/compiled_lua/<profil>` relatif au dossier courant, puis sous la racine.
pub fn packs_d_interface(profil: &str) -> Vec<PathBuf> {
    // TSK-1117 : en test, sans pack installe, l'interface se compile une fois depuis le client
    // (`QUEST3D_MPQ_CLIENT`), comme au lancement du jeu ; les tests la lisent dans le cache.
    #[cfg(test)]
    {
        static PREPARE: std::sync::Once = std::sync::Once::new();
        PREPARE.call_once(|| {
            crate::zero_extraction::preparer_l_interface(racine());
        });
    }
    let relatif = Path::new("assets").join("ui").join("compiled_lua").join(profil);
    let cache = quest3d_plateforme::env::var_os("QUEST3D_UI_CACHE").filter(|c| !c.is_empty());
    let cache = cache.map(|c| PathBuf::from(c).join(profil).join("ui").join("compiled_lua").join(profil));
    cache.into_iter().chain([relatif.clone(), racine().join(&relatif)]).collect()
}

/// TSK-930 : dossier des addons tiers : `QUEST3D_ADDONS_DIR`, sinon `<QUEST3D_INTERFACE_DIR>/AddOns`,
/// sinon `<racine>/Interface/AddOns`.
pub fn dossier_des_addons() -> PathBuf {
    if let Ok(v) = quest3d_plateforme::env::var("QUEST3D_ADDONS_DIR") {
        if !v.trim().is_empty() {
            return PathBuf::from(v);
        }
    }
    if let Ok(v) = quest3d_plateforme::env::var("QUEST3D_INTERFACE_DIR") {
        if !v.trim().is_empty() {
            return PathBuf::from(v).join("AddOns");
        }
    }
    racine().join("Interface").join("AddOns")
}

/// TSK-930 : dossier des SavedVariables : `QUEST3D_SAVED_VARIABLES_DIR`, sinon
/// `<racine>/WTF/SavedVariables` (convention du client).
pub fn dossier_des_saved_variables() -> PathBuf {
    quest3d_plateforme::env::var("QUEST3D_SAVED_VARIABLES_DIR")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| racine().join("WTF").join("SavedVariables"))
}

#[cfg(test)]
/// TSK-931 : le pack FrameXML compile (`assets/ui/compiled_lua/wotlk-stock`) est-il la ? Il manque
/// a l'instantane public ; les tests qui le lisent s'ignorent sans lui au lieu d'echouer.
pub fn pack_compile_present() -> bool {
    packs_d_interface("wotlk-stock").iter().any(|p| p.join("Interface").est_dossier())
}

/// Dossier des donnees d'objets : `<racine>/assets/objects`.
pub fn objets_par_defaut() -> String {
    racine().join("assets").join("objects").to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arbre_temoin(nom: &str) -> PathBuf {
        let r = quest3d_plateforme::env::temp_dir().join(format!("tsk1039-{nom}-{}", std::process::id()));
        let _ = quest3d_plateforme::fs::remove_dir_all(&r);
        // TSK-1124 : un clone neuf, sans polices extraites.
        quest3d_plateforme::fs::create_dir_all(r.join("assets/shaders")).unwrap();
        quest3d_plateforme::fs::create_dir_all(r.join("target-q3d/release")).unwrap();
        r
    }

    #[test]
    fn tsk1039_la_racine_est_trouvee_en_remontant_depuis_l_executable() {
        let r = arbre_temoin("exe");
        let ailleurs = quest3d_plateforme::env::temp_dir();
        assert_eq!(trouver_la_racine(Some(&ailleurs), Some(&r.join("target-q3d/release"))), Some(r.clone()));
        let _ = quest3d_plateforme::fs::remove_dir_all(&r);
    }

    #[test]
    fn tsk1039_le_dossier_courant_prime_s_il_a_les_assets() {
        let r = arbre_temoin("courant");
        let autre = arbre_temoin("autre");
        assert_eq!(trouver_la_racine(Some(&r), Some(&autre.join("target-q3d/release"))), Some(r.clone()));
        assert_eq!(trouver_la_racine(Some(&r.join("target-q3d")), None), None, "un dossier sans assets ne compte pas");
        let _ = quest3d_plateforme::fs::remove_dir_all(&r);
        let _ = quest3d_plateforme::fs::remove_dir_all(&autre);
    }

    #[test]
    fn la_racine_vient_de_l_environnement_sinon_du_dossier_courant() {
        assert_eq!(racine_depuis(Some("/x/y".into())), PathBuf::from("/x/y"));
        assert_eq!(racine_depuis(Some("  ".into())), PathBuf::from("."));
        assert_eq!(racine_depuis(None), PathBuf::from("."));
    }

    #[test]
    fn les_journaux_suivent_la_variable_puis_la_racine() {
        assert_eq!(logs_depuis(Some("/l".into()), Path::new("/r")), PathBuf::from("/l"));
        assert_eq!(logs_depuis(None, Path::new("/r")), PathBuf::from("/r/logs"));
    }
}
