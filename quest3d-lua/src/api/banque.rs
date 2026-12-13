//! API C de la banque personnelle (`BankFrame`, TSK-545).
//!
//! Le contenu passe par l'API des conteneurs (`BANK_CONTAINER = -1`, sacs de
//! banque 5 a 11, cf. `state::cle_de_sac`). Ici : l'ouverture, l'achat de
//! sacs et la conversion des boutons en emplacements d'inventaire.

use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::state::{IntentionBanque, IntentionGuilde, LuaGameState};

/// Sacs de banque achetables en 3.3.5 (`NUM_BANKBAGSLOTS`).
const SACS_DE_BANQUE: u32 = 7;

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let g = lua.globals();

    // GetNumBankSlots() -> sacs achetes, tous achetes
    let st = state.clone();
    g.set("GetNumBankSlots", lua.create_function(move |_, ()| {
        let n = st.read().sacs_de_banque_achetes;
        Ok((n, n >= SACS_DE_BANQUE))
    })?)?;

    // GetBankSlotCost(achetes) -> prix du suivant, en cuivre
    let st = state.clone();
    g.set("GetBankSlotCost", lua.create_function(move |_, achetes: Option<usize>| {
        let s = st.read();
        let n = achetes.unwrap_or(s.sacs_de_banque_achetes as usize);
        Ok(s.prix_des_sacs_de_banque.get(n).copied().unwrap_or(0))
    })?)?;

    let st = state.clone();
    g.set("PurchaseSlot", lua.create_function(move |_, ()| {
        st.write().intentions_banque.push(IntentionBanque::AcheterSac);
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("CloseBankFrame", lua.create_function(move |_, ()| {
        st.write().intentions_banque.push(IntentionBanque::Fermer);
        Ok(())
    })?)?;

    // BankButtonIDToInvSlotID(bouton, sac) -> emplacement d'inventaire :
    // cases 40 a 67 (reseau 39 a 66), sacs 68 a 74 (reseau 67 a 73).
    g.set("BankButtonIDToInvSlotID", lua.create_function(|_, (id, sac): (u32, Option<LuaValue>)| {
        let est_un_sac = matches!(sac, Some(LuaValue::Boolean(true)) | Some(LuaValue::Integer(1)) | Some(LuaValue::Number(_)));
        Ok(if est_un_sac { 67 + id } else { 39 + id })
    })?)?;
    // TSK-996 : texte des onglets du coffre (`GetGuildBankText`, `SetGuildBankText`, `QueryGuildBankText`).
    let st = state.clone();
    g.set("GetGuildBankText", lua.create_function(move |_, onglet: u32| {
        let s = st.read();
        Ok(s.guilde.textes_de_banque.get(&(onglet.saturating_sub(1) as u8)).cloned().unwrap_or_default())
    })?)?;
    let st = state.clone();
    g.set("SetGuildBankText", lua.create_function(move |_, (onglet, texte): (u32, Option<String>)| {
        let mut s = st.write();
        let onglet = onglet.saturating_sub(1) as u8;
        let texte = texte.unwrap_or_default();
        s.guilde.textes_de_banque.insert(onglet, texte.clone());
        s.intentions_guilde.push(IntentionGuilde::TexteDeBanque { onglet, texte });
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("QueryGuildBankText", lua.create_function(move |_, onglet: u32| {
        st.write().intentions_guilde.push(IntentionGuilde::DemanderTexteDeBanque(onglet.saturating_sub(1) as u8));
        Ok(())
    })?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::LuaEngine;

    /// Les boutons de la banque designent les emplacements du client, et
    /// le prix suit le nombre de sacs deja achetes.
    #[test]
    fn emplacements_et_prix_de_la_banque() {
        let e = LuaEngine::new().unwrap();
        {
            let mut s = e.state.write();
            s.sacs_de_banque_achetes = 2;
            s.prix_des_sacs_de_banque = vec![1000, 10000, 100000, 250000];
        }
        let (case, sac, n, tous, prix): (u32, u32, u32, bool, u32) = e
            .lua
            .load("local n, tous = GetNumBankSlots() return BankButtonIDToInvSlotID(1), BankButtonIDToInvSlotID(1, 1), n, tous, GetBankSlotCost(n)")
            .eval()
            .unwrap();
        assert_eq!((case, sac, n, tous, prix), (40, 68, 2, false, 100000));
        e.lua.load("PurchaseSlot() CloseBankFrame()").exec().unwrap();
        assert_eq!(
            e.state.read().intentions_banque,
            vec![crate::state::IntentionBanque::AcheterSac, crate::state::IntentionBanque::Fermer]
        );
    }
}
