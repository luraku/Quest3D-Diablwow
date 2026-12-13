//! TSK-679 / TSK-458 -- minuteries miroir du serveur (souffle, fatigue, feu) pour `MirrorTimer.xml`.
//!
//! Le serveur envoie `SMSG_START_MIRROR_TIMER` / `PAUSE` / `STOP` ; l'hote recopie chaque paquet
//! dans `LuaGameState::minuteries_miroir` par [`demarrer`], [`suspendre`] et [`arreter`], puis tire
//! `MIRROR_TIMER_START` (nom, valeur, max, echelle, pause, libelle), `MIRROR_TIMER_PAUSE` et
//! `MIRROR_TIMER_STOP` (nom). `MirrorTimer.lua` du client lit ensuite `GetMirrorTimerInfo(i)` a
//! l'entree dans le monde et `GetMirrorTimerProgress(nom)` a chaque image.

use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::state::{LuaGameState, MinuterieMiroirLua};

/// Noms des minuteries du client, par genre du serveur (AC `MirrorTimerType` : 0 fatigue,
/// 1 souffle, 2 feu ; `MirrorTimerColors` de `MirrorTimer.lua`).
pub const NOMS: [&str; 3] = ["EXHAUSTION", "BREATH", "FEIGNDEATH"];

/// Chaine globale du libelle et repli anglais.
fn libelle(lua: &Lua, genre: usize) -> String {
    let (cle, repli) = match genre {
        0 => ("EXHAUSTION_LABEL", "Fatigue"),
        1 => ("BREATH_LABEL", "Breath"),
        _ => ("FEIGNDEATH_LABEL", "Feign Death"),
    };
    lua.globals().get::<Option<String>>(cle).ok().flatten().unwrap_or_else(|| repli.to_string())
}

/// Genre du serveur d'apres un nom du client ou un indice 1..3.
pub fn genre_de(nom: &str) -> Option<usize> {
    NOMS.iter().position(|n| n.eq_ignore_ascii_case(nom))
}

/// Valeur courante (ms) : la valeur recue avance de `echelle` secondes par seconde, bornee.
pub fn progression(m: &MinuterieMiroirLua, maintenant: f64) -> u32 {
    if !m.active {
        return 0;
    }
    if m.en_pause {
        return m.valeur.min(m.max);
    }
    let ecoule = (maintenant - m.depuis).max(0.0) * 1000.0 * f64::from(m.echelle);
    (f64::from(m.valeur) + ecoule).clamp(0.0, f64::from(m.max)) as u32
}

/// `SMSG_START_MIRROR_TIMER` : demarrage ou rafraichissement.
pub fn demarrer(st: &mut LuaGameState, genre: u32, valeur: u32, max: u32, echelle: i32, en_pause: bool, sort: u32) -> bool {
    let Some(m) = st.minuteries_miroir.get_mut(genre as usize) else { return false };
    *m = MinuterieMiroirLua { active: true, valeur, max, echelle, en_pause, depuis: f64::from(st.current_time), sort };
    true
}

/// `SMSG_PAUSE_MIRROR_TIMER` : la valeur est figee a l'instant de la pause, reprise a la reprise.
pub fn suspendre(st: &mut LuaGameState, genre: u32, en_pause: bool) -> bool {
    let maintenant = f64::from(st.current_time);
    let Some(m) = st.minuteries_miroir.get_mut(genre as usize).filter(|m| m.active) else { return false };
    m.valeur = progression(m, maintenant);
    m.depuis = maintenant;
    m.en_pause = en_pause;
    true
}

/// `SMSG_STOP_MIRROR_TIMER`.
pub fn arreter(st: &mut LuaGameState, genre: u32) -> bool {
    let Some(m) = st.minuteries_miroir.get_mut(genre as usize).filter(|m| m.active) else { return false };
    *m = MinuterieMiroirLua::default();
    true
}

/// Arguments de `MIRROR_TIMER_START` : nom, valeur, max, echelle, pause (0/1), libelle.
pub fn arguments_de_depart(lua: &Lua, st: &LuaGameState, genre: u32) -> LuaResult<LuaMultiValue> {
    let g = genre as usize;
    let Some(m) = st.minuteries_miroir.get(g).filter(|m| m.active) else { return Ok(LuaMultiValue::new()) };
    Ok(LuaMultiValue::from_vec(vec![
        LuaValue::String(lua.create_string(NOMS[g])?),
        LuaValue::Integer(progression(m, f64::from(st.current_time)) as LuaInteger),
        LuaValue::Integer(m.max as LuaInteger),
        LuaValue::Integer(m.echelle as LuaInteger),
        LuaValue::Integer(LuaInteger::from(m.en_pause)),
        LuaValue::String(lua.create_string(libelle(lua, g))?),
    ]))
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let g = lua.globals();

    // GetMirrorTimerInfo(i) -> nom, valeur, max, echelle, pause, libelle ; "UNKNOWN" sans minuterie.
    let st = state.clone();
    g.set(
        "GetMirrorTimerInfo",
        lua.create_function(move |lua, index: LuaValue| {
            let genre = match &index {
                LuaValue::Integer(i) => (*i as usize).checked_sub(1),
                LuaValue::Number(n) => (*n as usize).checked_sub(1),
                LuaValue::String(s) => genre_de(&s.to_string_lossy()),
                _ => None,
            };
            let s = st.read();
            match genre.and_then(|g| s.minuteries_miroir.get(g).filter(|m| m.active).map(|_| g)) {
                Some(g) => arguments_de_depart(lua, &s, g as u32),
                None => Ok(LuaMultiValue::from_vec(vec![
                    LuaValue::String(lua.create_string("UNKNOWN")?),
                    LuaValue::Integer(0),
                    LuaValue::Integer(0),
                    LuaValue::Integer(0),
                    LuaValue::Integer(0),
                    LuaValue::String(lua.create_string("")?),
                ])),
            }
        })?,
    )?;

    // GetMirrorTimerProgress(nom) -> valeur courante en millisecondes.
    let st = state;
    g.set(
        "GetMirrorTimerProgress",
        lua.create_function(move |_, nom: Option<String>| {
            let s = st.read();
            let Some(m) = nom.as_deref().and_then(genre_de).and_then(|g| s.minuteries_miroir.get(g)) else { return Ok(0u32) };
            Ok(progression(m, f64::from(s.current_time)))
        })?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::LuaEngine;

    /// TSK-679 : le souffle demarre, decroit, se fige en pause et s'arrete.
    #[test]
    fn tsk679_la_minuterie_du_souffle_suit_le_serveur() {
        let e = LuaEngine::new().unwrap();
        let info = |e: &LuaEngine| -> (String, i64, i64, i64, i64, String) { e.lua.load("return GetMirrorTimerInfo(2)").eval().unwrap() };
        assert_eq!(info(&e).0, "UNKNOWN");
        {
            let mut s = e.state.write();
            s.current_time = 100.0;
            assert!(demarrer(&mut s, 1, 180_000, 180_000, -1, false, 0));
        }
        assert_eq!(info(&e), ("BREATH".into(), 180_000, 180_000, -1, 0, "Breath".into()));
        e.state.write().current_time = 110.0;
        let p: u32 = e.lua.load("return GetMirrorTimerProgress('BREATH')").eval().unwrap();
        assert_eq!(p, 170_000);
        assert!(suspendre(&mut e.state.write(), 1, true));
        e.state.write().current_time = 150.0;
        let p: u32 = e.lua.load("return GetMirrorTimerProgress('BREATH')").eval().unwrap();
        assert_eq!(p, 170_000, "en pause la valeur ne bouge pas");
        assert_eq!(info(&e).4, 1);
        assert!(arreter(&mut e.state.write(), 1));
        assert_eq!(info(&e).0, "UNKNOWN");
        assert!(!arreter(&mut e.state.write(), 1));
        assert!(!demarrer(&mut e.state.write(), 7, 1, 1, -1, false, 0), "genre inconnu refuse");
    }

    /// La fatigue (genre 0) occupe l'indice 1 ; la recharge a l'air (echelle 10) borne au maximum.
    #[test]
    fn tsk679_fatigue_et_recharge_bornee() {
        let e = LuaEngine::new().unwrap();
        demarrer(&mut e.state.write(), 0, 50_000, 60_000, 10, false, 0);
        e.state.write().current_time = 5.0;
        let (nom, max): (String, i64) = e.lua.load("local n, _, m = GetMirrorTimerInfo(1) return n, m").eval().unwrap();
        assert_eq!((nom.as_str(), max), ("EXHAUSTION", 60_000));
        let p: u32 = e.lua.load("return GetMirrorTimerProgress('EXHAUSTION')").eval().unwrap();
        assert_eq!(p, 60_000);
    }
}
