//! API C du cadre de lecture (`ItemTextFrame`, TSK-688).
//!
//! Comme WoWee (`lua_quest_api.cpp`) : le texte est toujours une chaine (le
//! cadre le concatene, un nil l'abattrait), le titre et la matiere sont nil
//! quand on ne les connait pas, et tourner une page se fait parmi les pages deja
//! recues. L'hote annonce `ITEM_TEXT_READY` / `ITEM_TEXT_CLOSED`.

use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::state::{IntentionLivre, LuaGameState};

/// Enregistre l'API de lecture.
pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let g = lua.globals();

    let st = state.clone();
    g.set(
        "ItemTextGetText",
        lua.create_function(move |_, ()| {
            let s = st.read();
            // Une page hors bornes retombe sur la derniere, comme WoWee.
            Ok(s.livre_pages.get(s.livre_page).or(s.livre_pages.last()).cloned().unwrap_or_default())
        })?,
    )?;

    let st = state.clone();
    g.set("ItemTextGetItem", lua.create_function(move |_, ()| Ok(st.read().livre_titre.clone()))?)?;

    // Une page n'a pas d'auteur sur ce fil.
    g.set("ItemTextGetCreator", lua.create_function(|_, ()| Ok(LuaValue::Nil))?)?;

    let st = state.clone();
    g.set("ItemTextGetMaterial", lua.create_function(move |_, ()| Ok(st.read().livre_matiere.clone()))?)?;

    let st = state.clone();
    g.set("ItemTextGetPage", lua.create_function(move |_, ()| Ok(st.read().livre_page + 1))?)?;

    let st = state.clone();
    g.set(
        "ItemTextHasNextPage",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(s.livre_page + 1 < s.livre_pages.len())
        })?,
    )?;

    let st = state.clone();
    g.set(
        "ItemTextPrevPage",
        lua.create_function(move |_, ()| {
            let mut s = st.write();
            if s.livre_page > 0 {
                s.livre_page -= 1;
                s.intentions_livre.push(IntentionLivre::PageTournee);
            }
            Ok(())
        })?,
    )?;

    let st = state.clone();
    g.set(
        "ItemTextNextPage",
        lua.create_function(move |_, ()| {
            let mut s = st.write();
            if s.livre_page + 1 < s.livre_pages.len() {
                s.livre_page += 1;
                s.intentions_livre.push(IntentionLivre::PageTournee);
            }
            Ok(())
        })?,
    )?;

    // Le cadre l'appelle aussi depuis son `OnHide` : sur un livre deja ferme,
    // rien ne se passe (sinon `ITEM_TEXT_CLOSED` -> HideUIPanel -> OnHide
    // rebondirait).
    let st = state;
    g.set(
        "CloseItemText",
        lua.create_function(move |_, ()| {
            let mut s = st.write();
            if s.livre_pages.is_empty() && s.livre_titre.is_none() {
                return Ok(());
            }
            s.livre_pages.clear();
            s.livre_titre = None;
            s.livre_matiere = None;
            s.livre_page = 0;
            s.intentions_livre.push(IntentionLivre::Fermer);
            Ok(())
        })?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LuaEngine;

    fn livre(engine: &LuaEngine) {
        let mut s = engine.state.write();
        s.livre_pages = vec!["Page un".into(), "Page deux".into()];
        s.livre_titre = Some("Journal d'un mage".into());
        s.livre_matiere = Some("Marble".into());
    }

    #[test]
    fn le_cadre_lit_texte_titre_matiere_et_page() {
        let engine = LuaEngine::new().unwrap();
        // Rien d'ouvert : une chaine, jamais nil ; titre et matiere nil.
        let r: String = engine
            .lua
            .load(r#"return ItemTextGetText() .. "|" .. tostring(ItemTextGetItem()) .. "|" .. tostring(ItemTextGetMaterial()) .. "|" .. tostring(ItemTextGetCreator()) .. "|" .. ItemTextGetPage() .. "|" .. tostring(ItemTextHasNextPage())"#)
            .eval()
            .unwrap();
        assert_eq!(r, "|nil|nil|nil|1|false");
        livre(&engine);
        let r: String = engine
            .lua
            .load(r#"return ItemTextGetText() .. "|" .. ItemTextGetItem() .. "|" .. ItemTextGetMaterial() .. "|" .. ItemTextGetPage() .. "|" .. tostring(ItemTextHasNextPage())"#)
            .eval()
            .unwrap();
        assert_eq!(r, "Page un|Journal d'un mage|Marble|1|true");
    }

    #[test]
    fn tourner_les_pages_reste_dans_les_pages_recues() {
        let engine = LuaEngine::new().unwrap();
        livre(&engine);
        let r: String = engine
            .lua
            .load(
                r#"ItemTextPrevPage()  -- deja a la premiere : rien
                   ItemTextNextPage()
                   local a = ItemTextGetText() .. ItemTextGetPage() .. tostring(ItemTextHasNextPage())
                   ItemTextNextPage()  -- deja a la derniere : rien
                   ItemTextPrevPage()
                   return a .. "|" .. ItemTextGetText()"#,
            )
            .eval()
            .unwrap();
        assert_eq!(r, "Page deux2false|Page un");
        assert_eq!(
            engine.state.read().intentions_livre,
            vec![IntentionLivre::PageTournee, IntentionLivre::PageTournee]
        );
    }

    #[test]
    fn fermer_vide_le_livre_une_seule_fois() {
        let engine = LuaEngine::new().unwrap();
        livre(&engine);
        engine.state.write().livre_page = 1;
        engine.lua.load("CloseItemText() CloseItemText()").exec().unwrap();
        let s = engine.state.read();
        assert!(s.livre_pages.is_empty() && s.livre_titre.is_none() && s.livre_matiere.is_none());
        assert_eq!(s.livre_page, 0);
        assert_eq!(s.intentions_livre, vec![IntentionLivre::Fermer]);
    }
}
