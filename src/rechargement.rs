//! TSK-964 -- rechargement a chaud : surveillance du dossier des addons (`quest3dAddonWatch`,
//! sondage chaque seconde des dates de modification des `.lua`, `.xml`, `.toc`) et rechargement
//! du seul addon touche par `ReloadAddOn` (api `addons.rs`) ; enveloppe `/reload <nom>` ;
//! shaders WGSL du depot suivis par `QUEST3D_SHADERS_WATCH=1` (feature Cargo `shaders_watch`).

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::collections::HashMap;
use std::path::Path;
use quest3d_plateforme::time::SystemTime;

use bevy::prelude::*;

#[derive(Resource, Default)]
pub struct SurveillanceDesAddons {
    pub active: bool,
    /// Par addon : la date de modification la plus recente vue.
    pub empreintes: HashMap<String, SystemTime>,
    prochain: f64,
}

/// Date de modification la plus recente des sources d'un addon (recursif, profondeur 6).
pub fn derniere_modification(dossier: &Path) -> Option<SystemTime> {
    fn parcourir(d: &Path, profondeur: u32, max: &mut Option<SystemTime>) {
        if profondeur > 6 {
            return;
        }
        let Ok(entrees) = quest3d_plateforme::fs::read_dir(d) else { return };
        for e in entrees.flatten() {
            let p = e.path();
            if p.est_dossier() {
                parcourir(&p, profondeur + 1, max);
                continue;
            }
            let ext = p.extension().and_then(|x| x.to_str()).map(|x| x.to_lowercase());
            if !matches!(ext.as_deref(), Some("lua" | "xml" | "toc")) || p.to_string_lossy().ends_with(".xml.lua") {
                continue;
            }
            if let Ok(m) = e.metadata().and_then(|m| m.modified()) {
                if max.is_none_or(|x| m > x) {
                    *max = Some(m);
                }
            }
        }
    }
    let mut max = None;
    parcourir(dossier, 0, &mut max);
    max
}

/// Les addons dont les sources ont change depuis la derniere passe ; les nouveaux venus sont
/// seulement memorises.
pub fn addons_modifies(racine: &Path, empreintes: &mut HashMap<String, SystemTime>) -> Vec<String> {
    let mut modifies = Vec::new();
    let Ok(entrees) = quest3d_plateforme::fs::read_dir(racine) else { return modifies };
    for e in entrees.flatten() {
        let p = e.path();
        if !p.est_dossier() {
            continue;
        }
        let nom = e.file_name().to_string_lossy().to_string();
        let Some(m) = derniere_modification(&p) else { continue };
        match empreintes.get(&nom) {
            Some(avant) if *avant < m => {
                modifies.push(nom.clone());
                empreintes.insert(nom, m);
            }
            Some(_) => {}
            None => {
                empreintes.insert(nom, m);
            }
        }
    }
    modifies
}

/// Chaque seconde, quand la surveillance est active : recharge les addons modifies.
pub fn surveiller_les_addons_system(
    time: Res<Time<Real>>,
    mut surveillance: ResMut<SurveillanceDesAddons>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut chat: Option<ResMut<crate::chat_ui::ChatLog>>,
) {
    if !surveillance.active {
        return;
    }
    let maintenant = time.elapsed_secs_f64();
    if maintenant < surveillance.prochain {
        return;
    }
    surveillance.prochain = maintenant + 1.0;
    let racine = crate::chemins::dossier_des_addons();
    let premiere = surveillance.empreintes.is_empty();
    let modifies = addons_modifies(&racine, &mut surveillance.empreintes);
    if premiere || modifies.is_empty() {
        return;
    }
    let Some(rt) = lua_runtime.as_ref() else { return };
    let Ok(engine) = rt.0.read() else { return };
    for nom in modifies {
        let Ok(f) = engine.lua.globals().get::<quest3d_lua::mlua::Function>("ReloadAddOn") else { return };
        let message = match f.call::<(bool, String)>(nom.clone()) {
            Ok((_, texte)) => texte,
            Err(e) => format!("{nom} : {e}"),
        };
        info!("[addons] surveillance : {message}");
        if let Some(c) = chat.as_deref_mut() {
            c.push_system(&format!("Addons : {message}"));
        }
    }
}

pub struct RechargementPlugin;

impl Plugin for RechargementPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SurveillanceDesAddons>().add_systems(Update, surveiller_les_addons_system);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detection_des_addons_modifies() {
        let racine = quest3d_plateforme::env::temp_dir().join(format!("quest3d_watch_{}", std::process::id()));
        let _ = quest3d_plateforme::fs::remove_dir_all(&racine);
        quest3d_plateforme::fs::create_dir_all(racine.join("Un/sous")).unwrap();
        quest3d_plateforme::fs::write(racine.join("Un/Un.toc"), "## Title: Un").unwrap();
        quest3d_plateforme::fs::write(racine.join("Un/sous/a.lua"), "x = 1").unwrap();
        quest3d_plateforme::fs::write(racine.join("Un/notes.txt"), "ignore").unwrap();
        let mut empreintes = HashMap::new();
        assert!(addons_modifies(&racine, &mut empreintes).is_empty(), "premiere passe : memorisation seule");
        assert_eq!(empreintes.len(), 1);
        assert!(addons_modifies(&racine, &mut empreintes).is_empty());
        // Une modification datee dans le futur proche (les systemes de fichiers arrondissent a la seconde).
        let fichier = racine.join("Un/sous/a.lua");
        quest3d_plateforme::fs::write(&fichier, "x = 2").unwrap();
        let f = quest3d_plateforme::fs::File::options().write(true).open(&fichier).unwrap();
        f.set_modified(SystemTime::now() + quest3d_plateforme::time::Duration::from_secs(5)).unwrap();
        assert_eq!(addons_modifies(&racine, &mut empreintes), vec!["Un".to_string()]);
        assert!(addons_modifies(&racine, &mut empreintes).is_empty(), "une seule fois");
        let _ = quest3d_plateforme::fs::remove_dir_all(&racine);
    }
}
