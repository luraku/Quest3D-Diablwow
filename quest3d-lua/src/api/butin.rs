//! API C de la fenetre de butin (`LootFrame`, TSK-681).
//!
//! Comme le client (et WoWee, `lua_inventory_api.cpp`) : l'argent, s'il y en
//! a, occupe l'emplacement 1 ; les objets suivent. Les gestes (`LootSlot`,
//! `CloseLoot`) sont des intentions que l'hote envoie au serveur.

use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::state::{IntentionButin, LuaGameState};

/// Emplacement de l'API (1..) -> `None` pour l'argent, `Some(index)` d'objet.
fn resoudre(s: &LuaGameState, emplacement: usize) -> Option<Option<usize>> {
    let argent = usize::from(s.butin_argent > 0);
    if !s.butin_ouvert || emplacement == 0 {
        return None;
    }
    if argent == 1 && emplacement == 1 {
        return Some(None);
    }
    let i = emplacement - 1 - argent;
    (i < s.butin_objets.len()).then_some(Some(i))
}

/// « 1 Gold 2 Silver 5 Copper », comme le client.
fn texte_argent(cuivre: u32) -> String {
    let (or, argent, cu) = (cuivre / 10000, (cuivre % 10000) / 100, cuivre % 100);
    let mut parts = Vec::new();
    if or > 0 { parts.push(format!("{or} Gold")); }
    if argent > 0 { parts.push(format!("{argent} Silver")); }
    if cu > 0 || parts.is_empty() { parts.push(format!("{cu} Copper")); }
    parts.join("\n")
}

fn icone_argent(cuivre: u32) -> &'static str {
    if cuivre >= 10000 {
        "Interface\\Icons\\INV_Misc_Coin_01"
    } else if cuivre >= 100 {
        "Interface\\Icons\\INV_Misc_Coin_03"
    } else {
        "Interface\\Icons\\INV_Misc_Coin_05"
    }
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let g = lua.globals();

    let st = state.clone();
    g.set("GetNumLootItems", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok(if s.butin_ouvert { s.butin_objets.len() + usize::from(s.butin_argent > 0) } else { 0 })
    })?)?;

    // GetLootSlotInfo(i) -> texture, nom, quantite, qualite, verrouille
    let st = state.clone();
    g.set("GetLootSlotInfo", lua.create_function(move |lua, i: usize| {
        let s = st.read();
        let v = match resoudre(&s, i) {
            None => LuaMultiValue::new(),
            Some(None) => (icone_argent(s.butin_argent), texte_argent(s.butin_argent), 0u32, 0u32, false).into_lua_multi(lua)?,
            Some(Some(k)) => {
                let o = &s.butin_objets[k];
                (o.icone.clone(), o.nom.clone(), o.quantite, o.qualite, false).into_lua_multi(lua)?
            }
        };
        Ok(v)
    })?)?;

    let st = state.clone();
    g.set("LootSlotIsCoin", lua.create_function(move |_, i: usize| Ok(matches!(resoudre(&st.read(), i), Some(None))))?)?;
    let st = state.clone();
    g.set("LootSlotIsItem", lua.create_function(move |_, i: usize| Ok(matches!(resoudre(&st.read(), i), Some(Some(_)))))?)?;

    // GetLootSlotLink(i) -> lien d'objet (nil pour l'argent)
    let st = state.clone();
    g.set("GetLootSlotLink", lua.create_function(move |_, i: usize| {
        let s = st.read();
        Ok(match resoudre(&s, i) {
            Some(Some(k)) => {
                let o = &s.butin_objets[k];
                Some(format!("|cffffffff|Hitem:{}:0:0:0:0:0:0:0:0|h[{}]|h|r", o.id, o.nom))
            }
            _ => None,
        })
    })?)?;

    let st = state.clone();
    g.set("LootSlot", lua.create_function(move |_, i: usize| {
        let mut s = st.write();
        let geste = match resoudre(&s, i) {
            Some(None) => IntentionButin::Prendre(None),
            Some(Some(k)) => IntentionButin::Prendre(Some(s.butin_objets[k].slot)),
            None => return Ok(()),
        };
        s.intentions_butin.push(geste);
        Ok(())
    })?)?;
    // Pas de confirmation (objets lies au ramassage) : le serveur tranche.
    let st = state.clone();
    g.set("ConfirmLootSlot", lua.create_function(move |lua, i: usize| {
        let f: LuaFunction = lua.globals().get("LootSlot")?;
        let _ = &st;
        f.call::<()>(i)
    })?)?;

    // Mise aux des du groupe : `GroupLootFrame` interroge chaque jet par son numero.
    // GetLootRollItemInfo(n) -> texture, nom, quantite, qualite, lie_au_ramassage, besoin,
    // cupidite, desenchantement, raison_besoin, raison_cupidite, raison_desenchantement, competence
    let st = state.clone();
    g.set("GetLootRollItemInfo", lua.create_function(move |lua, id: u32| {
        let s = st.read();
        let Some(j) = s.jets_de_butin.iter().find(|j| j.id == id) else { return Ok(LuaMultiValue::new()) };
        (
            j.icone.clone(), j.nom.clone(), j.quantite, j.qualite, false,
            j.masque & 2 != 0, j.masque & 4 != 0, j.masque & 8 != 0,
            0u32, 0u32, 0u32, 0u32,
        )
            .into_lua_multi(lua)
    })?)?;
    let st = state.clone();
    g.set("GetLootRollTimeLeft", lua.create_function(move |_, id: u32| {
        let s = st.read();
        Ok(s.jets_de_butin.iter().find(|j| j.id == id).map_or(0, |j| ((j.fin - s.current_time as f64) * 1000.0).clamp(0.0, j.delai_ms as f64) as u32))
    })?)?;
    let st = state.clone();
    g.set("GetLootRollItemLink", lua.create_function(move |_, id: u32| {
        let s = st.read();
        Ok(s.jets_de_butin.iter().find(|j| j.id == id).map(|j| {
            let couleur = match j.qualite {
                0 => "ff9d9d9d",
                2 => "ff1eff00",
                3 => "ff0070dd",
                4 => "ffa335ee",
                5 => "ffff8000",
                _ => "ffffffff",
            };
            format!("|c{couleur}|Hitem:{}:0:0:0:0:0:0:0:0|h[{}]|h|r", j.objet, j.nom)
        }))
    })?)?;
    // RollOnLoot(numero, choix) : le choix part au serveur, qui clot la mise aux des.
    let st = state.clone();
    g.set("RollOnLoot", lua.create_function(move |_, (id, choix): (u32, u8)| {
        if choix <= 3 {
            st.write().intentions_butin.push(IntentionButin::Jet { id, choix });
        }
        Ok(())
    })?)?;

    let st = state.clone();
    g.set("CloseLoot", lua.create_function(move |_, _: LuaMultiValue| {
        st.write().intentions_butin.push(IntentionButin::Fermer);
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("IsFishingLoot", lua.create_function(move |_, ()| Ok(st.read().butin_peche))?)?;
    g.set("GetLootThreshold", lua.create_function(|_, ()| Ok(2u32))?)?;
    // TSK-938 : maitre du butin -- `GetMasterLootCandidate(index)` rend le nom du candidat
    // (`SMSG_LOOT_MASTER_LIST`), `GiveMasterLoot(emplacement, index)` donne l'objet.
    let st = state.clone();
    g.set("GetMasterLootCandidate", lua.create_function(move |_, index: usize| {
        let s = st.read();
        let Some(guid) = index.checked_sub(1).and_then(|i| s.candidats_du_butin.get(i)).copied() else { return Ok(None) };
        if guid == s.player.guid {
            return Ok(Some(s.player.name.clone()));
        }
        Ok(s.groupe.iter().find(|u| u.guid == guid).map(|u| u.name.clone()).or_else(|| s.units_by_guid.get(&guid).map(|u| u.name.clone())))
    })?)?;
    let st = state.clone();
    g.set("GiveMasterLoot", lua.create_function(move |_, (emplacement, index): (u8, usize)| {
        let mut s = st.write();
        let Some(candidat) = index.checked_sub(1).and_then(|i| s.candidats_du_butin.get(i)).copied() else { return Ok(()) };
        s.intentions_sociales.push(crate::state::IntentionSociale::DonnerLeButin { emplacement, candidat });
        Ok(())
    })?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::state::{IntentionButin, ObjetDeButin};
    use crate::LuaEngine;

    #[test]
    fn l_argent_prend_le_premier_emplacement() {
        let engine = LuaEngine::new().unwrap();
        {
            let mut s = engine.state.write();
            s.butin_ouvert = true;
            s.butin_argent = 205;
            s.butin_objets = vec![ObjetDeButin { slot: 3, id: 2589, nom: "Linen Cloth".into(), icone: "Interface\\Icons\\INV_Fabric_Linen_01".into(), quantite: 2, qualite: 1 }];
        }
        let r: String = engine
            .lua
            .load(r#"
                local t, n, q, qu = GetLootSlotInfo(1)
                local t2, n2, q2, qu2 = GetLootSlotInfo(2)
                LootSlot(1) LootSlot(2) CloseLoot()
                return GetNumLootItems() .. "|" .. tostring(LootSlotIsCoin(1)) .. tostring(LootSlotIsItem(2)) .. "|" .. n:gsub("\n", " ") .. "|" .. t .. "|" .. n2 .. " x" .. q2 .. " q" .. qu2 .. "|" .. tostring((GetLootSlotInfo(3)))"#)
            .eval()
            .unwrap();
        assert_eq!(r, "2|truetrue|2 Silver 5 Copper|Interface\\Icons\\INV_Misc_Coin_03|Linen Cloth x2 q1|nil");
        assert_eq!(
            engine.state.read().intentions_butin,
            vec![IntentionButin::Prendre(None), IntentionButin::Prendre(Some(3)), IntentionButin::Fermer]
        );
    }

    use crate::state::JetDeButin;

    fn jet(id: u32, masque: u8) -> JetDeButin {
        JetDeButin { id, source: 7, emplacement: 2, objet: 6948, nom: "Hearthstone".into(), icone: "Interface\\Icons\\X".into(), quantite: 1, qualite: 4, fin: 110.0, delai_ms: 60000, masque, ..Default::default() }
    }

    #[test]
    fn un_jet_se_decrit_par_son_numero_avec_les_choix_du_masque() {
        let e = LuaEngine::new().unwrap();
        {
            let mut s = e.state.write();
            s.current_time = 100.0;
            s.jets_de_butin = vec![jet(5, 0x0D)]; // passer, cupidite, desenchanter : pas de besoin
        }
        let (nom, qualite, besoin, cupidite, dese): (String, u32, bool, bool, bool) =
            e.lua.load("local _, n, _, q, _, b, c, d = GetLootRollItemInfo(5); return n, q, b, c, d").eval().unwrap();
        assert_eq!((nom.as_str(), qualite, besoin, cupidite, dese), ("Hearthstone", 4, false, true, true));
        let temps: u32 = e.lua.load("return GetLootRollTimeLeft(5)").eval().unwrap();
        assert_eq!(temps, 10000);
        let lien: String = e.lua.load("return GetLootRollItemLink(5)").eval().unwrap();
        assert_eq!(lien, "|cffa335ee|Hitem:6948:0:0:0:0:0:0:0:0|h[Hearthstone]|h|r");
        let inconnu: Option<String> = e.lua.load("return (select(2, GetLootRollItemInfo(99)))").eval().unwrap();
        assert_eq!(inconnu, None);
    }

    #[test]
    fn le_temps_restant_ne_depasse_pas_le_delai_et_ne_passe_pas_sous_zero() {
        let e = LuaEngine::new().unwrap();
        e.state.write().jets_de_butin = vec![jet(5, 0x0F)];
        e.state.write().current_time = 200.0;
        assert_eq!(e.lua.load("return GetLootRollTimeLeft(5)").eval::<u32>().unwrap(), 0);
        e.state.write().current_time = 0.0;
        assert_eq!(e.lua.load("return GetLootRollTimeLeft(5)").eval::<u32>().unwrap(), 60000);
    }

    #[test]
    fn roll_on_loot_note_le_choix_et_refuse_un_choix_hors_borne() {
        let e = LuaEngine::new().unwrap();
        e.lua.load("RollOnLoot(5, 1) RollOnLoot(5, 0) RollOnLoot(5, 4) RollOnLoot(5, 9)").exec().unwrap();
        assert_eq!(
            e.state.read().intentions_butin,
            vec![IntentionButin::Jet { id: 5, choix: 1 }, IntentionButin::Jet { id: 5, choix: 0 }]
        );
    }
}
