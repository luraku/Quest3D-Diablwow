//! TSK-663 -- Bindings Lua pour la fenêtre d'inspection de joueur (`Blizzard_InspectUI`).
//!
//! Fonctions officielles WotLK 3.3.5a:
//! - CanInspect(unit, checkDistance)
//! - NotifyInspect(unit)
//! - ClearInspectPlayer()
//! - HasInspectHonorData()
//! - RequestInspectHonorData()
//! - GetInspectHonorData()
//! - GetInspectArenaTeamData(teamIndex)
//! - GetInspectSpecialization(unit)
//! - GetInspectGlyph(socketIndex, talentGroup)

use std::sync::Arc;
use parking_lot::RwLock;
use mlua::prelude::*;
use crate::state::LuaGameState;

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let globals = lua.globals();

    // 1. CanInspect(unit, checkDistance) -> bool
    // Permet d'inspecter un joueur à portée (par ex. "target", "focus", "party1", etc.)
    let st = state.clone();
    globals.set(
        "CanInspect",
        lua.create_function(move |_, (unit, _check_distance): (String, Option<bool>)| {
            let s = st.read();
            if unit == "player" {
                return Ok(false);
            }
            if unit == "target" {
                return Ok(s.target.as_ref().map(|u| u.exists && !u.is_dead).unwrap_or(false));
            }
            if unit == "focus" {
                return Ok(s.focus.as_ref().map(|u| u.exists && !u.is_dead).unwrap_or(false));
            }
            // Unité valide par défaut si elle existe dans la table
            Ok(true)
        })?,
    )?;

    // 2. NotifyInspect(unit)
    // Envoie la requête d'inspection au serveur et arme pending_inspect
    let st = state.clone();
    globals.set(
        "NotifyInspect",
        lua.create_function(move |_, unit: String| {
            let mut s = st.write();
            s.inspect.unit = Some(unit.clone());
            s.pending_inspect = Some(unit);
            Ok(())
        })?,
    )?;

    // 3. InspectUnit(unit)
    // Raccourci appelant NotifyInspect et InspectFrame_Show
    globals.set(
        "InspectUnit",
        lua.create_function(|lua, unit: String| {
            if let Ok(show_fn) = lua.globals().get::<LuaFunction>("InspectFrame_Show") {
                let _ = show_fn.call::<()>(unit);
            } else if let Ok(notify_fn) = lua.globals().get::<LuaFunction>("NotifyInspect") {
                let _ = notify_fn.call::<()>(unit);
            }
            Ok(())
        })?,
    )?;

    // 4. ClearInspectPlayer()
    // Nettoie la cible inspectée à la fermeture de la fenêtre
    let st = state.clone();
    globals.set(
        "ClearInspectPlayer",
        lua.create_function(move |_, ()| {
            let mut s = st.write();
            s.inspect.unit = None;
            s.pending_clear_inspect = true;
            Ok(())
        })?,
    )?;

    // 5. HasInspectHonorData() -> bool
    let st = state.clone();
    globals.set(
        "HasInspectHonorData",
        lua.create_function(move |_, ()| {
            Ok(st.read().inspect.has_honor_data)
        })?,
    )?;

    // 6. RequestInspectHonorData()
    let st = state.clone();
    globals.set(
        "RequestInspectHonorData",
        lua.create_function(move |_, ()| {
            st.write().pending_request_inspect_honor = true;
            Ok(())
        })?,
    )?;

    // 7. GetInspectHonorData() -> todayHK, todayHonor, yesterdayHK, yesterdayHonor, lifetimeHK, lifetimeRank
    let st = state.clone();
    globals.set(
        "GetInspectHonorData",
        lua.create_function(move |lua, ()| {
            let s = st.read();
            let h = &s.inspect.honor;
            (
                h.today_hk,
                h.today_honor,
                h.yesterday_hk,
                h.yesterday_honor,
                h.lifetime_hk,
                h.lifetime_rank,
            )
                .into_lua_multi(lua)
        })?,
    )?;

    // 8. GetInspectArenaTeamData(teamIndex) ->
    // teamName, teamSize, teamRating, teamPlayed, teamWins, playerPlayed, playerRating,
    // bg.r, bg.g, bg.b, emblem, emblemColor.r, emblemColor.g, emblemColor.b, border, borderColor.r, borderColor.g, borderColor.b
    let st = state.clone();
    globals.set(
        "GetInspectArenaTeamData",
        lua.create_function(move |lua, index: usize| {
            if index == 0 || index > 3 {
                return Ok(LuaMultiValue::new());
            }
            let s = st.read();
            let Some(team) = s.inspect.arena_teams[index - 1].as_ref() else {
                return Ok(LuaMultiValue::new());
            };
            let vals = vec![
                team.team_name.clone().into_lua(lua)?,
                team.team_size.into_lua(lua)?,
                team.team_rating.into_lua(lua)?,
                team.team_played.into_lua(lua)?,
                team.team_wins.into_lua(lua)?,
                team.player_played.into_lua(lua)?,
                team.player_rating.into_lua(lua)?,
                team.background_color.0.into_lua(lua)?,
                team.background_color.1.into_lua(lua)?,
                team.background_color.2.into_lua(lua)?,
                team.emblem_style.into_lua(lua)?,
                team.emblem_color.0.into_lua(lua)?,
                team.emblem_color.1.into_lua(lua)?,
                team.emblem_color.2.into_lua(lua)?,
                team.border_style.into_lua(lua)?,
                team.border_color.0.into_lua(lua)?,
                team.border_color.1.into_lua(lua)?,
                team.border_color.2.into_lua(lua)?,
            ];
            Ok(LuaMultiValue::from_vec(vals))
        })?,
    )?;

    // 9. GetInspectSpecialization(unit) -> specIndex (WotLK / Cata stub)
    globals.set(
        "GetInspectSpecialization",
        lua.create_function(|_, _unit: Option<String>| Ok(0u32))?,
    )?;

    // 10. GetInspectGlyph(socketIndex, talentGroup) -> enabled, glyphType, spellId, icon
    globals.set(
        "GetInspectGlyph",
        lua.create_function(|lua, (_socket, _group): (u32, Option<u32>)| {
            (false, 1u32, LuaValue::Nil, LuaValue::Nil).into_lua_multi(lua)
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{InspectArenaTeamLua, InspectHonorLua};

    #[test]
    fn test_inspect_api_registration_and_calls() {
        let lua = Lua::new();
        let state = Arc::new(RwLock::new(LuaGameState::default()));

        // Configurer des données d'inspection fictives
        {
            let mut s = state.write();
            s.target = Some(crate::state::UnitData {
                guid: 0x999,
                name: "Arthas".into(),
                class_name: "Paladin".into(),
                class_id: 2,
                race_name: "Humain".into(),
                race_id: 1,
                level: 80,
                health: 30000,
                max_health: 30000,
                power: 10000,
                max_power: 10000,
                base_mana: 0,
                base_health: 0,
                power_type: 0,
                is_dead: false,
                can_attack: false,
                exists: true,
                speed: 7.0,
                casting: None,
                channeling: None,
                auras: Vec::new(),
                ..Default::default()
            });
            s.inspect.has_honor_data = true;
            s.inspect.honor = InspectHonorLua {
                today_hk: 15,
                today_honor: 1200,
                yesterday_hk: 45,
                yesterday_honor: 4500,
                lifetime_hk: 85000,
                lifetime_rank: 11,
            };
            s.inspect.arena_teams[0] = Some(InspectArenaTeamLua {
                team_name: "Shadow Cleave".into(),
                team_size: 2,
                team_rating: 2150,
                team_played: 140,
                team_wins: 95,
                player_played: 135,
                player_rating: 2130,
                background_color: (0.1, 0.2, 0.3),
                emblem_style: 5,
                emblem_color: (0.8, 0.7, 0.1),
                border_style: 2,
                border_color: (0.9, 0.8, 0.2),
            });
        }

        register(&lua, state.clone()).expect("register inspect api");

        // Tester CanInspect
        let can_inspect_target: bool = lua.load("return CanInspect('target')").eval().unwrap();
        assert!(can_inspect_target);
        let can_inspect_player: bool = lua.load("return CanInspect('player')").eval().unwrap();
        assert!(!can_inspect_player);

        // Tester NotifyInspect
        lua.load("NotifyInspect('target')").exec().unwrap();
        assert_eq!(state.read().pending_inspect.as_deref(), Some("target"));
        assert_eq!(state.read().inspect.unit.as_deref(), Some("target"));

        // Tester ClearInspectPlayer
        lua.load("ClearInspectPlayer()").exec().unwrap();
        assert!(state.read().pending_clear_inspect);
        assert_eq!(state.read().inspect.unit, None);

        // Tester Honor APIs
        let has_honor: bool = lua.load("return HasInspectHonorData()").eval().unwrap();
        assert!(has_honor);
        let (today_hk, today_h, yest_hk, yest_h, life_hk, rank): (u32, u32, u32, u32, u32, u32) =
            lua.load("return GetInspectHonorData()").eval().unwrap();
        assert_eq!(today_hk, 15);
        assert_eq!(today_h, 1200);
        assert_eq!(yest_hk, 45);
        assert_eq!(yest_h, 4500);
        assert_eq!(life_hk, 85000);
        assert_eq!(rank, 11);

        // Tester Arena API
        let (name, size, rating, played, wins): (String, u32, u32, u32, u32) =
            lua.load("local name, size, rating, played, wins = GetInspectArenaTeamData(1); return name, size, rating, played, wins").eval().unwrap();
        assert_eq!(name, "Shadow Cleave");
        assert_eq!(size, 2);
        assert_eq!(rating, 2150);
        assert_eq!(played, 140);
        assert_eq!(wins, 95);
    }
}
