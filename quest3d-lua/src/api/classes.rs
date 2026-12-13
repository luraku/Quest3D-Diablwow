//! TSK-952 -- API des mecaniques de classe et de rencontre : points de combo, runes, menace,
//! compagnons et montures du grimoire.

use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::api::unit::resolve_unit;
use crate::state::LuaGameState;

fn liste<'a>(s: &'a LuaGameState, genre: &str) -> &'a [crate::state::CompagnonLua] {
    if genre.eq_ignore_ascii_case("MOUNT") { &s.montures } else { &s.compagnons }
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let globals = lua.globals();

    // GetComboPoints(unite, cible) : les points du joueur sur sa cible courante.
    let st = state.clone();
    globals.set(
        "GetComboPoints",
        lua.create_function(move |_, (unite, cible): (Option<String>, Option<String>)| {
            let s = st.read();
            if !unite.as_deref().unwrap_or("player").eq_ignore_ascii_case("player") {
                return Ok(0u8);
            }
            let cible = resolve_unit(&s, cible.as_deref().unwrap_or("target")).map(|u| u.guid);
            Ok(if cible == Some(s.combo.0) && s.combo.0 != 0 { s.combo.1 } else { 0 })
        })?,
    )?;

    // Runes : GetRuneCooldown(i) -> debut, duree, prete ; GetRuneType(i) -> 1..4 ; GetRuneCount(i).
    let st = state.clone();
    globals.set(
        "GetRuneCooldown",
        lua.create_function(move |_, index: usize| {
            let s = st.read();
            let Some(r) = s.runes.get(index.wrapping_sub(1)) else { return Ok((0.0, 0.0, true)) };
            Ok(if r.prete { (0.0, 0.0, true) } else { (r.debut, r.duree, false) })
        })?,
    )?;
    let st = state.clone();
    globals.set("GetRuneType", lua.create_function(move |_, index: usize| Ok(st.read().runes.get(index.wrapping_sub(1)).map_or(1, |r| i64::from(r.genre) + 1)))?)?;
    let st = state.clone();
    globals.set("GetRuneCount", lua.create_function(move |_, index: usize| Ok(st.read().runes.get(index.wrapping_sub(1)).map_or(0, |r| u8::from(r.prete))))?)?;

    // Menace : UnitThreatSituation(unite, monstre) -> 0 pas de menace, 1 menace haute, 2 insecure, 3 tank ;
    // UnitDetailedThreatSituation -> tank, statut, pourcentage relatif, brut, valeur.
    let detail = |s: &LuaGameState, unite: &str, monstre: &str| -> Option<(bool, u8, f32, f32, f32)> {
        let u = resolve_unit(s, unite)?.guid;
        let m = resolve_unit(s, monstre)?.guid;
        let (plus_haute, liste) = s.menaces.get(&m)?;
        let mienne = liste.iter().find(|(g, _)| *g == u).map(|(_, t)| *t)?;
        let max = liste.iter().map(|(_, t)| *t).max().unwrap_or(0).max(1);
        let tank = plus_haute.map_or(mienne == max, |h| h == u);
        let relatif = mienne as f32 / max as f32 * 100.0;
        let statut = if tank { 3 } else if relatif >= 100.0 { 2 } else if relatif >= 80.0 { 1 } else { 0 };
        Some((tank, statut, relatif, relatif, mienne as f32 / 100.0))
    };
    let st = state.clone();
    globals.set(
        "UnitThreatSituation",
        lua.create_function(move |_, (unite, monstre): (String, Option<String>)| {
            let s = st.read();
            Ok(detail(&s, &unite, monstre.as_deref().unwrap_or("target")).map(|d| d.1))
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "UnitDetailedThreatSituation",
        lua.create_function(move |_, (unite, monstre): (String, Option<String>)| {
            let s = st.read();
            match detail(&s, &unite, monstre.as_deref().unwrap_or("target")) {
                Some((tank, statut, relatif, brut, valeur)) => Ok(LuaMultiValue::from_vec(vec![
                    LuaValue::Boolean(tank),
                    LuaValue::Integer((statut) as mlua::Integer),
                    LuaValue::Number(f64::from(relatif)),
                    LuaValue::Number(f64::from(brut)),
                    LuaValue::Number(f64::from(valeur)),
                ])),
                None => Ok(LuaMultiValue::new()),
            }
        })?,
    )?;

    // Compagnons et montures (`PetPaperDollFrame`) : GetNumCompanions(genre), GetCompanionInfo(genre, i)
    // -> creature (0), nom, sort, icone, invoque ; CallCompanion / DismissCompanion.
    let st = state.clone();
    globals.set("GetNumCompanions", lua.create_function(move |_, genre: String| Ok(liste(&st.read(), &genre).len() as u32))?)?;
    let st = state.clone();
    globals.set(
        "GetCompanionInfo",
        lua.create_function(move |lua, (genre, index): (String, usize)| {
            let s = st.read();
            let Some(c) = liste(&s, &genre).get(index.wrapping_sub(1)) else { return Ok(LuaMultiValue::new()) };
            // L'etat « invoque » demanderait l'aura du compagnon ; non suivi (faux).
            let invoque = false;
            Ok(LuaMultiValue::from_vec(vec![
                LuaValue::Integer(0),
                LuaValue::String(lua.create_string(&c.nom)?),
                LuaValue::Integer((c.sort) as mlua::Integer),
                LuaValue::String(lua.create_string(&c.icone)?),
                LuaValue::Boolean(invoque),
            ]))
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "CallCompanion",
        lua.create_function(move |_, (genre, index): (String, usize)| {
            let mut s = st.write();
            if let Some(sort) = liste(&s, &genre).get(index.wrapping_sub(1)).map(|c| c.sort) {
                s.intentions_compagnon.push(sort);
            }
            Ok(())
        })?,
    )?;
    // TSK-1093 : `Dismount()` descend de monture (`CMSG_CANCEL_MOUNT_AURA`), comme
    // `DismissCompanion("MOUNT")`.
    let st = state.clone();
    globals.set("Dismount", lua.create_function(move |_, ()| {
        st.write().descente_demandee = true;
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set(
        "DismissCompanion",
        lua.create_function(move |_, genre: String| {
            if genre.eq_ignore_ascii_case("MOUNT") {
                st.write().descente_demandee = true;
            }
            // TSK-1001 : la mascotte invoquee est renvoyee (`CMSG_DISMISS_CRITTER`).
            if genre.eq_ignore_ascii_case("CRITTER") {
                let mut s = st.write();
                if s.mascotte_guid != 0 {
                    s.intentions_requete.push(crate::state::IntentionRequete::RenvoyerLaMascotte);
                }
            }
            Ok(())
        })?,
    )?;
    globals.set("PickupCompanion", lua.create_function(|_, _: LuaMultiValue| Ok(()))?)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::LuaEngine;

    /// TSK-1093 : `IsMounted()` suit le serveur et `Dismount()` demande la descente (la campagne
    /// de nuit TSK-1071 restait montee : 73 refus « You are mounted »).
    #[test]
    fn tsk1093_monte_et_descente() {
        let engine = LuaEngine::new().expect("moteur");
        assert!(!engine.lua.load("return IsMounted()").eval::<bool>().unwrap());
        engine.state.write().joueur_monte = true;
        assert!(engine.lua.load("return IsMounted()").eval::<bool>().unwrap());
        engine.lua.load("Dismount()").exec().unwrap();
        assert!(engine.state.read().descente_demandee);
    }
}
