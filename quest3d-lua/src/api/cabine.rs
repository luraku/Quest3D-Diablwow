//! TSK-1420 -- cabine d'essayage (`DressUpFrame.lua`, `DressUpModel`).
//!
//! `DressUpItemLink` (FrameXML) appelle `IsDressableItem(lien)`, ouvre `DressUpFrame`, puis
//! `DressUpModel:TryOn(lien)`. Le bouton « Reinitialiser » appelle `DressUpModel:Dress()`.
//! Ces methodes ne font que noter les essais dans `LuaGameState::cabines` (par nom du modele) ;
//! l'hote (`src/cabine_essayage.rs`) habille le modele 3D d'apres cette liste.

use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::state::LuaGameState;

/// Essais en cours d'un modele de cabine.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CabineLua {
    /// Objets essayes (entrees), dans l'ordre ; le dernier d'un emplacement l'emporte.
    pub essais: Vec<u32>,
    /// `Undress()` : le modele part sans son equipement.
    pub deshabille: bool,
    /// Augmente a chaque geste : l'hote rebatit le modele quand elle change.
    pub revision: u32,
}

/// Identifiant d'objet d'un lien (`|Hitem:1234:...|h`, `item:1234`), d'une chaine numerique ou d'un nombre.
pub fn id_d_objet(valeur: &LuaValue) -> Option<u32> {
    match valeur {
        LuaValue::Integer(i) => u32::try_from(*i).ok().filter(|&i| i > 0),
        LuaValue::Number(n) if *n > 0.0 => Some(*n as u32),
        LuaValue::String(s) => {
            let texte = s.to_str().ok()?.to_string();
            if let Some(pos) = texte.find("item:") {
                let reste = &texte[pos + 5..];
                let fin = reste.find(|c: char| !c.is_ascii_digit()).unwrap_or(reste.len());
                reste[..fin].parse().ok().filter(|&i: &u32| i > 0)
            } else {
                texte.trim().parse().ok().filter(|&i: &u32| i > 0)
            }
        }
        _ => None,
    }
}

/// Types d'inventaire visibles sur le modele (`InventoryType`) : armure portee, armes, tabard, cape.
/// Cou, doigts, bijoux, sacs, munitions et reliques ne s'essaient pas.
pub fn type_essayable(inventaire: u32) -> bool {
    matches!(inventaire, 1 | 3..=10 | 13..=17 | 19..=23 | 25 | 26)
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let globals = lua.globals();

    // IsDressableItem(lien | id) : vrai pour une piece visible ; un objet que le serveur n'a pas encore decrit
    // passe (l'hote saura le resoudre par `Item.dbc`).
    let st = state.clone();
    globals.set(
        "IsDressableItem",
        lua.create_function(move |_, objet: LuaValue| {
            let Some(id) = id_d_objet(&objet) else { return Ok(false) };
            Ok(st.read().item_templates.get(&id).is_none_or(|t| type_essayable(t.inventory_type)))
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "__quest3d_cabine_essayer",
        lua.create_function(move |_, (modele, objet): (String, LuaValue)| {
            let Some(id) = id_d_objet(&objet) else { return Ok(false) };
            let mut s = st.write();
            let cabine = s.cabines.entry(modele).or_default();
            cabine.essais.retain(|&e| e != id);
            cabine.essais.push(id);
            cabine.revision += 1;
            Ok(true)
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "__quest3d_cabine_deshabiller",
        lua.create_function(move |_, modele: String| {
            let mut s = st.write();
            let cabine = s.cabines.entry(modele).or_default();
            cabine.essais.clear();
            cabine.deshabille = true;
            cabine.revision += 1;
            Ok(())
        })?,
    )?;
    let st = state;
    globals.set(
        "__quest3d_cabine_rhabiller",
        lua.create_function(move |_, modele: String| {
            let mut s = st.write();
            let cabine = s.cabines.entry(modele).or_default();
            cabine.essais.clear();
            cabine.deshabille = false;
            cabine.revision += 1;
            Ok(())
        })?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::LuaEngine;

    #[test]
    fn tsk1420_lien_essayable_et_gestes_du_modele() {
        let e = LuaEngine::new().unwrap();
        e.lua
            .load(
                r#"
                M = CreateFrame("DressUpModel", "DressUpModel")
                M:SetUnit("player")
                assert(M:TryOn("|cff1eff00|Hitem:2575:0:0:0:0:0:0:0:0|h[Chemise]|h|r"))
                M:TryOn(25)
                M:TryOn("item:2575")
            "#,
            )
            .exec()
            .unwrap();
        let c = e.state.read().cabines.get("DressUpModel").cloned().unwrap();
        assert_eq!(c.essais, vec![25, 2575], "un objet reessaye passe en dernier, sans doublon");
        assert!(!c.deshabille);
        assert_eq!(c.revision, 3);
        e.lua.load("M:Undress()").exec().unwrap();
        let c = e.state.read().cabines.get("DressUpModel").cloned().unwrap();
        assert!(c.deshabille && c.essais.is_empty());
        e.lua.load("M:TryOn(25) M:Dress()").exec().unwrap();
        let c = e.state.read().cabines.get("DressUpModel").cloned().unwrap();
        assert!(!c.deshabille && c.essais.is_empty(), "Dress() remet l'equipement porte : {c:?}");
        assert_eq!(c.revision, 6);

        // Un anneau ne s'essaie pas ; une chemise, si ; un objet inconnu passe.
        {
            let mut s = e.state.write();
            s.item_templates.insert(1, crate::state::ItemTemplate { inventory_type: 11, ..Default::default() });
            s.item_templates.insert(2, crate::state::ItemTemplate { inventory_type: 4, ..Default::default() });
        }
        let essayable = |x: &str| e.lua.load(format!("return IsDressableItem({x})")).eval::<bool>().unwrap();
        assert!(!essayable("'item:1'"));
        assert!(essayable("'|Hitem:2:0|h[x]|h'"));
        assert!(essayable("999"));
        assert!(!essayable("nil"));
    }

    /// Ctrl + clic gauche declenche l'essayage (`DRESSUP` = `CTRL-BUTTON1`) ; Ctrl + clic droit, non ;
    /// hors d'un clic (bouton absent), non plus.
    #[test]
    fn tsk1420_ctrl_clic_gauche_est_l_essayage() {
        let e = LuaEngine::new().unwrap();
        let essai = |code: &str| e.lua.load(code).eval::<bool>().unwrap();
        assert!(!essai("__QUEST3D_MODS__.ctrl = true return IsModifiedClick('DRESSUP')"), "sans clic en cours");
        assert!(essai("__QUEST3D_BOUTON__ = 'LeftButton' return IsModifiedClick('DRESSUP')"));
        assert!(!essai("__QUEST3D_BOUTON__ = 'RightButton' return IsModifiedClick('DRESSUP')"));
        assert!(!essai("__QUEST3D_BOUTON__ = 'LeftButton' __QUEST3D_MODS__.ctrl = false return IsModifiedClick('DRESSUP')"));
        assert!(essai("__QUEST3D_MODS__.shift = true return IsModifiedClick('CHATLINK')"), "Maj + clic gauche : lien");
    }
}
