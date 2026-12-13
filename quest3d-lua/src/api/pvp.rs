//! TSK-656 -- API du Système JcJ / PvP (PVPFrame, PVPBattlegroundFrame, BattlefieldFrame).
//!
//! Expose l'ensemble des fonctions globales WoW 3.3.5a nécessaires au bon
//! fonctionnement des fenêtres de Champs de bataille, Arènes et Honneur :
//! - Gestion des types de BG (`GetNumBattlegroundTypes`, `GetBattlegroundInfo`, `RequestBattlegroundInstanceInfo`, etc.)
//! - Gestion des files d'attente (`GetBattlefieldStatus`, `JoinBattlefield`, `AcceptBattlefieldPort`, `LeaveBattlefield`)
//! - Statistiques d'honneur et monnaies (`GetPVPLifetimeStats`, `GetPVPSessionStats`, `GetPVPYesterdayStats`, `GetHonorCurrency`, `GetArenaCurrency`)
//! - Équipes d'arènes (`GetArenaTeam`, `ArenaTeamRoster`, `GetNumArenaTeamMembers`, `GetArenaTeamRosterInfo`, etc.)
//! - Joug d'hiver / Wintergrasp (`CanQueueForWintergrasp`, `GetWintergraspWaitTime`)
//! - PNJ Battlemaster (`GetBattlefieldInfo`, `GetNumBattlefields`, `GetSelectedBattlefield`, `SetSelectedBattlefield`, `GetBattlefieldInstanceInfo`)

use std::sync::Arc;
use parking_lot::RwLock;
use mlua::prelude::*;
use crate::state::LuaGameState;

/// TSK-954 : le sort « Duel » que `StartDuel` lance sur la cible.
const SORT_DUEL: u32 = 7266;

/// TSK-954 : identifiant serveur de l'equipe d'arene a l'indice Lua (1..=3), si elle existe.
fn id_d_equipe(s: &LuaGameState, index: usize) -> Option<u32> {
    index.checked_sub(1).and_then(|i| s.arena_teams.get(i)).and_then(|t| t.as_ref()).map(|t| t.team_id).filter(|id| *id != 0)
}

/// Vrai Lua large : `1`, `true`, toute chaine ; `nil`, `false` et `0` sont faux.
fn vrai(v: &Option<LuaValue>) -> bool {
    match v {
        None | Some(LuaValue::Nil) | Some(LuaValue::Boolean(false)) => false,
        Some(LuaValue::Integer(n)) => *n != 0,
        Some(LuaValue::Number(n)) => *n != 0.0,
        Some(_) => true,
    }
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let globals = lua.globals();

    // -------------------------------------------------------------------------
    // Champs de bataille : Liste & Informations
    // -------------------------------------------------------------------------

    // GetNumBattlegroundTypes() -> int
    let st = state.clone();
    globals.set(
        "GetNumBattlegroundTypes",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(s.battleground_types.len() as u32)
        })?,
    )?;

    // GetBattlegroundInfo(index) -> localizedName, canEnter, isHoliday, isRandom, BattleGroundID, maxGroup
    let st = state.clone();
    globals.set(
        "GetBattlegroundInfo",
        lua.create_function(move |_, index: usize| {
            let s = st.read();
            if index > 0 && index <= s.battleground_types.len() {
                let bg = &s.battleground_types[index - 1];
                Ok((
                    Some(bg.name.clone()),
                    bg.can_enter,
                    bg.is_holiday,
                    bg.is_random,
                    bg.id,
                    bg.max_players,
                ))
            } else {
                Ok((None, false, false, false, 0, 0))
            }
        })?,
    )?;

    // RequestBattlegroundInstanceInfo(bgIndex)
    let st = state.clone();
    globals.set(
        "RequestBattlegroundInstanceInfo",
        lua.create_function(move |_, index: u32| {
            let mut s = st.write();
            s.selected_battleground = index;
            // TSK-996 : la liste des instances se demande au serveur (`CMSG_BATTLEFIELD_LIST`).
            let type_bg = s.battleground_types.get(index.saturating_sub(1) as usize).map(|b| b.id);
            if let Some(type_bg) = type_bg {
                s.intentions_pvp.push(crate::state::IntentionPvp::ListeDesChamps(type_bg));
                // TSK-999 : le client demande aussi l'etat de ses files.
                s.intentions_pvp.push(crate::state::IntentionPvp::StatistiquesDeFile);
            }
            Ok(())
        })?,
    )?;

    // SortBGList()
    globals.set(
        "SortBGList",
        lua.create_function(|_, ()| {
            // No-op : la liste est déjà ordonnée
            Ok(())
        })?,
    )?;

    // -------------------------------------------------------------------------
    // Statut des files & Téléportation (BattlefieldStatus)
    // -------------------------------------------------------------------------

    // GetBattlefieldStatus(slot) -> status, mapName, instanceID, minLevel, maxLevel, teamSize, registeredMatch
    let st = state.clone();
    // GetWorldPVPQueueStatus(index) -> status, mapName, queueID
    //
    // File du JcJ sauvage (Joug-d'hiver). `BattlefieldFrame.lua:324` la lit a
    // chaque `UPDATE_BATTLEFIELD_STATUS` ; absente, toute mise a jour de file
    // s'interrompait. Quest3D ne gere pas ces files : « none » est la verite.
    globals.set(
        "GetWorldPVPQueueStatus",
        lua.create_function(|_, _index: u32| Ok(("none", LuaValue::Nil, 0u32)))?,
    )?;

    globals.set(
        "GetBattlefieldStatus",
        lua.create_function(move |_, slot: usize| {
            let s = st.read();
            if slot > 0 && slot <= 4 {
                if let Some(ref st_info) = s.battlefield_status[slot - 1] {
                    return Ok((
                        st_info.status.clone(),
                        st_info.map_name.clone(),
                        st_info.instance_id,
                        st_info.min_level,
                        st_info.max_level,
                        st_info.team_size,
                        st_info.is_registered_match,
                    ));
                }
            }
            Ok(("none".to_string(), "".to_string(), 0, 0, 0, 0, false))
        })?,
    )?;

    // GetBattlefieldTimeWaited(slot) -> int (ms)
    let st = state.clone();
    globals.set(
        "GetBattlefieldTimeWaited",
        lua.create_function(move |_, slot: usize| {
            let s = st.read();
            if slot > 0 && slot <= 4 {
                if let Some(ref st_info) = s.battlefield_status[slot - 1] {
                    return Ok(st_info.time_waited_ms);
                }
            }
            Ok(0u32)
        })?,
    )?;

    // GetBattlefieldEstimatedWaitTime(slot) -> int (ms)
    let st = state.clone();
    globals.set(
        "GetBattlefieldEstimatedWaitTime",
        lua.create_function(move |_, slot: usize| {
            let s = st.read();
            if slot > 0 && slot <= 4 {
                if let Some(ref st_info) = s.battlefield_status[slot - 1] {
                    return Ok(st_info.avg_wait_time_ms);
                }
            }
            Ok(0u32)
        })?,
    )?;

    // GetBattlefieldInstanceExpiration(slot) -> int (ms)
    let st = state.clone();
    globals.set(
        "GetBattlefieldInstanceExpiration",
        lua.create_function(move |_, slot: usize| {
            let s = st.read();
            if slot > 0 && slot <= 4 {
                if let Some(ref st_info) = s.battlefield_status[slot - 1] {
                    return Ok(st_info.time_to_remove_ms);
                }
            }
            Ok(0u32)
        })?,
    )?;

    // JoinBattlefield(instanceId, joinAsGroup)
    let st = state.clone();
    globals.set(
        "JoinBattlefield",
        lua.create_function(move |lua, (instance_id, join_as_group, rated): (u32, Option<LuaValue>, Option<LuaValue>)| {
            // `JoinBattlefield(0)` veut dire « celui qui est choisi ». La
            // fenetre JcJ tient ce choix dans `PVPBattlegroundFrame.selectedBG`
            // et ne le signale par `RequestBattlegroundInstanceInfo` qu'au clic :
            // a l'ouverture, le premier de la liste est choisi sans appel.
            let choisi_lua = lua
                .globals()
                .get::<Option<LuaTable>>("PVPBattlegroundFrame")?
                .and_then(|f| f.get::<Option<u32>>("selectedBG").ok().flatten());
            let mut s = st.write();
            let as_group = vrai(&join_as_group);
            // TSK-954 : chez un maitre d'arene, `ArenaFrame` passe l'emplacement (1 : 2c2, 2 : 3c3, 3 : 5c5),
            // en groupe (1) et cotee (1) : `CMSG_BATTLEMASTER_JOIN_ARENA`.
            if s.maitre_d_arene.is_some() {
                let emplacement = instance_id.clamp(1, 3) as u8 - 1;
                s.intentions_pvp.push(crate::state::IntentionPvp::RejoindreArene { emplacement, en_groupe: as_group, cotee: vrai(&rated) });
                return Ok(());
            }
            let index = match instance_id {
                0 if s.selected_battleground > 0 => s.selected_battleground,
                0 => choisi_lua.unwrap_or(0),
                n => n,
            };
            s.pending_battlemaster_join = Some((index, as_group));
            Ok(())
        })?,
    )?;

    // AcceptBattlefieldPort(slot, accept)
    let st = state.clone();
    globals.set(
        "AcceptBattlefieldPort",
        lua.create_function(move |_, (slot, accept): (usize, Option<i32>)| {
            let mut s = st.write();
            let action = accept.unwrap_or(1) as u8;
            s.pending_battlefield_port = Some((slot as u8, 0, action));
            Ok(())
        })?,
    )?;

    // LeaveBattlefield(slot)
    let st = state.clone();
    globals.set(
        "LeaveBattlefield",
        lua.create_function(move |_, slot: usize| {
            let mut s = st.write();
            // TSK-999 : depuis un champ en cours, c'est une sortie (`CMSG_LEAVE_BATTLEFIELD`),
            // depuis une file, un refus de port.
            let en_cours = s.battlefield_status.get(slot.saturating_sub(1)).and_then(|b| b.as_ref()).is_some_and(|b| b.status == "active");
            if en_cours {
                s.pending_leave_battlefield = Some(slot as u8);
            } else {
                s.pending_battlefield_port = Some((slot as u8, 0, 0));
            }
            Ok(())
        })?,
    )?;

    // CloseBattlefield()
    globals.set(
        "CloseBattlefield",
        lua.create_function(|_, ()| {
            Ok(())
        })?,
    )?;

    // -------------------------------------------------------------------------
    // Détails de la carte et PNJ Maître de guerre (BattlefieldFrame)
    // -------------------------------------------------------------------------

    // GetBattlefieldInfo() -> mapName, mapDescription, maxGroup, canEnter, isHoliday, isRandom
    let st = state.clone();
    globals.set(
        "GetBattlefieldInfo",
        lua.create_function(move |_, ()| {
            let s = st.read();
            let bg_idx = if s.selected_battleground > 0 && (s.selected_battleground as usize) <= s.battleground_types.len() {
                (s.selected_battleground - 1) as usize
            } else {
                0
            };

            if let Some(bg) = s.battleground_types.get(bg_idx) {
                Ok((
                    bg.name.clone(),
                    bg.map_description.clone(),
                    bg.max_players,
                    bg.can_enter,
                    bg.is_holiday,
                    bg.is_random,
                ))
            } else {
                Ok(("".to_string(), "".to_string(), 0, false, false, false))
            }
        })?,
    )?;

    // GetNumBattlefields() -> int
    globals.set(
        "GetNumBattlefields",
        lua.create_function(|_, ()| {
            // 1 instance disponible par défaut
            Ok(1u32)
        })?,
    )?;

    // GetSelectedBattlefield() -> int
    let st = state.clone();
    globals.set(
        "GetSelectedBattlefield",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(s.selected_battleground)
        })?,
    )?;

    // SetSelectedBattlefield(index)
    let st = state.clone();
    globals.set(
        "SetSelectedBattlefield",
        lua.create_function(move |_, index: u32| {
            let mut s = st.write();
            s.selected_battleground = index;
            Ok(())
        })?,
    )?;

    // GetBattlefieldInstanceInfo(index) -> instanceID
    globals.set(
        "GetBattlefieldInstanceInfo",
        lua.create_function(|_, index: u32| {
            // L'instance 1 correspond à l'instance ID 1 (ou l'index lui-même)
            Ok(index)
        })?,
    )?;

    // GetBattlefieldWinner() -> nil ou u32
    globals.set(
        "GetBattlefieldWinner",
        lua.create_function(|_, ()| {
            let res: Option<u32> = None;
            Ok(res)
        })?,
    )?;

    // IsActiveBattlefieldArena() -> bool
    globals.set(
        "IsActiveBattlefieldArena",
        lua.create_function(|_, ()| {
            Ok(false)
        })?,
    )?;

    // IsBattlefieldArena() -> bool
    globals.set(
        "IsBattlefieldArena",
        lua.create_function(|_, ()| {
            Ok(false)
        })?,
    )?;

    // CanJoinBattlefieldAsGroup() -> bool
    globals.set(
        "CanJoinBattlefieldAsGroup",
        lua.create_function(|_, ()| {
            Ok(true)
        })?,
    )?;

    // TSK-1000 : CanHearthAndResurrectFromArea() -- dans Joug-d'hiver (bataille entree) ;
    // HearthAndResurrectFromArea() -> `CMSG_HEARTH_AND_RESURRECT`.
    let st = state.clone();
    globals.set("CanHearthAndResurrectFromArea", lua.create_function(move |_, ()| Ok(st.read().joug.entre))?)?;
    let st = state.clone();
    globals.set("HearthAndResurrectFromArea", lua.create_function(move |_, ()| {
        let mut s = st.write();
        if s.joug.entre {
            s.intentions_requete.push(crate::state::IntentionRequete::PierreEtResurrection);
        }
        Ok(())
    })?)?;

    // BattlegroundShineFadeIn()
    globals.set(
        "BattlegroundShineFadeIn",
        lua.create_function(|_, ()| {
            Ok(())
        })?,
    )?;

    // MiniMapBattlefieldDropDown_OnLoad()
    globals.set(
        "MiniMapBattlefieldDropDown_OnLoad",
        lua.create_function(|_, ()| {
            Ok(())
        })?,
    )?;

    // -------------------------------------------------------------------------
    // Statistiques d'honneur et Monnaies JcJ
    // -------------------------------------------------------------------------

    // GetPVPLifetimeStats() -> hk, contribution
    let st = state.clone();
    globals.set(
        "GetPVPLifetimeStats",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok((s.pvp_stats.lifetime_hk, s.pvp_stats.lifetime_cp))
        })?,
    )?;

    // GetPVPSessionStats() -> hk, cp
    let st = state.clone();
    globals.set(
        "GetPVPSessionStats",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok((s.pvp_stats.session_hk, s.pvp_stats.session_cp))
        })?,
    )?;

    // GetPVPYesterdayStats() -> hk, contribution
    let st = state.clone();
    globals.set(
        "GetPVPYesterdayStats",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok((s.pvp_stats.yesterday_hk, s.pvp_stats.yesterday_cp))
        })?,
    )?;

    // GetHonorCurrency() -> int
    let st = state.clone();
    globals.set(
        "GetHonorCurrency",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(s.pvp_stats.honor_currency)
        })?,
    )?;

    // GetArenaCurrency() -> int
    let st = state.clone();
    globals.set(
        "GetArenaCurrency",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(s.pvp_stats.arena_currency)
        })?,
    )?;

    // GetCurrentArenaSeason() -> int
    let st = state.clone();
    globals.set(
        "GetCurrentArenaSeason",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(s.pvp_stats.arena_season)
        })?,
    )?;

    // GetPreviousArenaSeason() -> int
    let st = state.clone();
    globals.set(
        "GetPreviousArenaSeason",
        lua.create_function(move |_, ()| {
            let s = st.read();
            let prev = if s.pvp_stats.arena_season > 0 {
                s.pvp_stats.arena_season - 1
            } else {
                0
            };
            Ok(prev)
        })?,
    )?;

    // GetRandomBGHonorCurrencyBonuses() -> hasWin, winHonor, winArena, lossHonor, lossArena
    globals.set(
        "GetRandomBGHonorCurrencyBonuses",
        lua.create_function(|_, ()| {
            Ok((false, 30u32, 25u32, 15u32, 0u32))
        })?,
    )?;

    // GetHolidayBGHonorCurrencyBonuses() -> hasWin, winHonor, winArena, lossHonor, lossArena
    globals.set(
        "GetHolidayBGHonorCurrencyBonuses",
        lua.create_function(|_, ()| {
            Ok((false, 30u32, 25u32, 15u32, 0u32))
        })?,
    )?;

    // -------------------------------------------------------------------------
    // Équipes d'Arènes
    // -------------------------------------------------------------------------

    // GetArenaTeam(index)
    let st = state.clone();
    globals.set(
        "GetArenaTeam",
        lua.create_function(move |lua, index: usize| {
            let s = st.read();
            let mut vals = LuaMultiValue::new();
            if index > 0 && index <= 3 {
                if let Some(ref team) = s.arena_teams[index - 1] {
                    vals.push_back(team.team_name.clone().into_lua(lua)?);
                    vals.push_back(team.team_size.into_lua(lua)?);
                    vals.push_back(team.team_rating.into_lua(lua)?);
                    vals.push_back(team.team_played.into_lua(lua)?);
                    vals.push_back(team.team_wins.into_lua(lua)?);
                    vals.push_back(team.season_team_played.into_lua(lua)?);
                    vals.push_back(team.season_team_wins.into_lua(lua)?);
                    vals.push_back(team.player_played.into_lua(lua)?);
                    vals.push_back(team.player_season_played.into_lua(lua)?);
                    vals.push_back(team.team_rank.into_lua(lua)?);
                    vals.push_back(team.player_rating.into_lua(lua)?);
                    vals.push_back(team.background_color.0.into_lua(lua)?);
                    vals.push_back(team.background_color.1.into_lua(lua)?);
                    vals.push_back(team.background_color.2.into_lua(lua)?);
                    vals.push_back(team.emblem_style.into_lua(lua)?);
                    vals.push_back(team.emblem_color.0.into_lua(lua)?);
                    vals.push_back(team.emblem_color.1.into_lua(lua)?);
                    vals.push_back(team.emblem_color.2.into_lua(lua)?);
                    vals.push_back(team.border_style.into_lua(lua)?);
                    vals.push_back(team.border_color.0.into_lua(lua)?);
                    vals.push_back(team.border_color.1.into_lua(lua)?);
                    vals.push_back(team.border_color.2.into_lua(lua)?);
                    return Ok(vals);
                }
            }
            // Equipe absente : retourne nil
            Ok(vals)
        })?,
    )?;

    // ArenaTeamRoster(teamIndex) : TSK-954, demande l'effectif au serveur (`CMSG_ARENA_TEAM_ROSTER`).
    let st = state.clone();
    globals.set(
        "ArenaTeamRoster",
        lua.create_function(move |_, index: usize| {
            let mut s = st.write();
            if let Some(id) = id_d_equipe(&s, index) {
                s.intentions_pvp.push(crate::state::IntentionPvp::AreneDemanderEffectif(id));
            }
            Ok(())
        })?,
    )?;

    // TSK-954 : ordres d'equipe d'arene, par indice d'equipe (1..=3) et nom de joueur.
    for (nom_lua, fabrique) in [
        ("ArenaTeamInviteByName", (|id, nom| crate::state::IntentionPvp::AreneInviter { id, nom }) as fn(u32, String) -> crate::state::IntentionPvp),
        ("ArenaTeamUninviteByName", |id, nom| crate::state::IntentionPvp::AreneExclure { id, nom }),
        ("ArenaTeamSetLeaderByName", |id, nom| crate::state::IntentionPvp::AreneChef { id, nom }),
    ] {
        let st = state.clone();
        globals.set(
            nom_lua,
            lua.create_function(move |_, (index, nom): (usize, String)| {
                let mut s = st.write();
                if let Some(id) = id_d_equipe(&s, index) {
                    s.intentions_pvp.push(fabrique(id, nom));
                }
                Ok(())
            })?,
        )?;
    }
    for (nom_lua, fabrique) in [
        ("ArenaTeamLeave", (|id| crate::state::IntentionPvp::AreneQuitter(id)) as fn(u32) -> crate::state::IntentionPvp),
        ("ArenaTeamDisband", |id| crate::state::IntentionPvp::AreneDissoudre(id)),
    ] {
        let st = state.clone();
        globals.set(
            nom_lua,
            lua.create_function(move |_, index: usize| {
                let mut s = st.write();
                if let Some(id) = id_d_equipe(&s, index) {
                    s.intentions_pvp.push(fabrique(id));
                }
                Ok(())
            })?,
        )?;
    }
    for (nom_lua, intention) in [
        ("AcceptArenaTeam", crate::state::IntentionPvp::AreneAccepter),
        ("DeclineArenaTeam", crate::state::IntentionPvp::AreneRefuser),
        ("AcceptDuel", crate::state::IntentionPvp::AccepterDuel),
        ("CancelDuel", crate::state::IntentionPvp::RefuserDuel),
        ("BattlefieldMgrQueueRequest", crate::state::IntentionPvp::JougDemanderFile),
        ("BattlefieldMgrExitRequest", crate::state::IntentionPvp::JougSortir),
    ] {
        let st = state.clone();
        globals.set(
            nom_lua,
            lua.create_function(move |_, _: LuaMultiValue| {
                let mut s = st.write();
                if matches!(intention, crate::state::IntentionPvp::AreneAccepter | crate::state::IntentionPvp::AreneRefuser) {
                    s.invitation_d_arene = None;
                }
                s.intentions_pvp.push(intention.clone());
                Ok(())
            })?,
        )?;
    }
    // BattlefieldMgrQueueInviteResponse(battleId, accept) / BattlefieldMgrEntryInviteResponse(battleId, accept)
    for (nom_lua, fabrique) in [
        ("BattlefieldMgrQueueInviteResponse", (|ok| crate::state::IntentionPvp::JougReponseFile(ok)) as fn(bool) -> crate::state::IntentionPvp),
        ("BattlefieldMgrEntryInviteResponse", |ok| crate::state::IntentionPvp::JougReponseEntree(ok)),
    ] {
        let st = state.clone();
        globals.set(
            nom_lua,
            lua.create_function(move |_, (_bataille, accepte): (Option<LuaValue>, Option<LuaValue>)| {
                let mut s = st.write();
                s.joug.invitation_entree = None;
                s.intentions_pvp.push(fabrique(vrai(&accepte)));
                Ok(())
            })?,
        )?;
    }
    // StartDuel(unit) : le sort « Duel » (7266) sur l'unite (AzerothCore `SpellEffects::EffectDuel`).
    let st = state.clone();
    globals.set(
        "StartDuel",
        lua.create_function(move |_, unite: Option<String>| {
            st.write().pending_casts.push((SORT_DUEL, Some(unite.unwrap_or_else(|| "target".to_string()))));
            Ok(())
        })?,
    )?;

    // CloseArenaTeamRoster()
    globals.set(
        "CloseArenaTeamRoster",
        lua.create_function(|_, ()| {
            Ok(())
        })?,
    )?;

    // GetNumArenaTeamMembers(teamId, countOffline) -> count
    let st = state.clone();
    globals.set(
        "GetNumArenaTeamMembers",
        lua.create_function(move |_, (team_id, _count_offline): (usize, Option<i32>)| {
            let s = st.read();
            if team_id > 0 && team_id <= 3 {
                if let Some(ref team) = s.arena_teams[team_id - 1] {
                    return Ok(team.members.len() as u32);
                }
            }
            Ok(0u32)
        })?,
    )?;

    // GetArenaTeamRosterInfo(teamId, memberIndex) -> name, rank, level, class, online, played, win, seasonPlayed, seasonWin, rating
    let st = state.clone();
    globals.set(
        "GetArenaTeamRosterInfo",
        lua.create_function(move |_, (team_id, member_idx): (usize, usize)| {
            let s = st.read();
            if team_id > 0 && team_id <= 3 {
                if let Some(ref team) = s.arena_teams[team_id - 1] {
                    if member_idx > 0 && member_idx <= team.members.len() {
                        let m = &team.members[member_idx - 1];
                        return Ok((
                            m.name.clone(),
                            m.rank,
                            m.level,
                            m.class_name.clone(),
                            m.online,
                            m.played,
                            m.win,
                            m.season_played,
                            m.season_win,
                            m.personal_rating,
                        ));
                    }
                }
            }
            Ok(("".to_string(), 0, 0, "".to_string(), false, 0, 0, 0, 0, 0))
        })?,
    )?;

    // GetArenaTeamRosterSelection(teamId) -> index
    let st = state.clone();
    globals.set(
        "GetArenaTeamRosterSelection",
        lua.create_function(move |_, _team_id: u32| {
            let s = st.read();
            Ok(s.selected_arena_team)
        })?,
    )?;

    // SetArenaTeamRosterSelection(teamId, index)
    let st = state.clone();
    globals.set(
        "SetArenaTeamRosterSelection",
        lua.create_function(move |_, (_team_id, index): (u32, u32)| {
            let mut s = st.write();
            s.selected_arena_team = index;
            Ok(())
        })?,
    )?;

    // IsArenaTeamCaptain(teamIndex) -> bool (TSK-954 : d'apres l'effectif recu).
    let st = state.clone();
    globals.set(
        "IsArenaTeamCaptain",
        lua.create_function(move |_, index: usize| {
            let s = st.read();
            Ok(index.checked_sub(1).and_then(|i| s.arena_teams.get(i)).and_then(|t| t.as_ref()).is_some_and(|t| t.is_captain))
        })?,
    )?;

    // -------------------------------------------------------------------------
    // Joug d'hiver / Wintergrasp
    // -------------------------------------------------------------------------

    // CanQueueForWintergrasp() -> bool : TSK-954, tant qu'on n'est ni en file ni dans la bataille.
    let st = state.clone();
    globals.set("CanQueueForWintergrasp", lua.create_function(move |_, ()| Ok(!st.read().joug.en_file && !st.read().joug.entre))?)?;

    // GetWintergraspWaitTime() -> secondes avant la prochaine bataille, d'apres l'horloge
    // d'etat du monde (`BATTLEFIELD_WG_WORLD_STATE_CLOCK` 4354, heure d'epoque) ; nil sans elle.
    let st = state.clone();
    globals.set(
        "GetWintergraspWaitTime",
        lua.create_function(move |_, ()| {
            let s = st.read();
            let maintenant = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            Ok(s.etats_du_monde.get(&4354).map(|&fin| u64::from(fin).saturating_sub(maintenant) as u32))
        })?,
    )?;

    // -------------------------------------------------------------------------
    // TSK-940 : etats du monde (AlwaysUpFrame), tableau des scores, instances, gardien de zone.
    // -------------------------------------------------------------------------
    let st = state.clone();
    globals.set("GetNumWorldStateUI", lua.create_function(move |_, ()| Ok(entrees_visibles(&st.read()).len()))?)?;
    // uiType, state, text, icon, dynamicIcon, tooltip, dynamicTooltip, extendedUI, extendedUIState1..3
    let st = state.clone();
    globals.set(
        "GetWorldStateUIInfo",
        lua.create_function(move |lua, index: usize| {
            let s = st.read();
            let visibles = entrees_visibles(&s);
            let Some(e) = index.checked_sub(1).and_then(|i| visibles.get(i)) else { return Ok(LuaMultiValue::new()) };
            let valeur = |v: u32| s.etats_du_monde.get(&v).copied().unwrap_or(0);
            let texte = |t: &str| remplacer_les_etats(t, &s.etats_du_monde);
            let etat = valeur(e.variable);
            let chaine = |t: String| lua.create_string(&t).map(LuaValue::String);
            Ok(LuaMultiValue::from_vec(vec![
                LuaValue::Integer((e.genre) as mlua::Integer),
                LuaValue::Integer((etat) as mlua::Integer),
                chaine(texte(&e.texte))?,
                chaine(e.icone.clone())?,
                chaine(e.icone_dynamique.clone())?,
                chaine(texte(&e.infobulle))?,
                chaine(texte(&e.infobulle_dynamique))?,
                chaine(e.ui_etendue.clone())?,
                LuaValue::Integer((valeur(e.variables_etendues[0])) as mlua::Integer),
                LuaValue::Integer((valeur(e.variables_etendues[1])) as mlua::Integer),
                LuaValue::Integer((valeur(e.variables_etendues[2])) as mlua::Integer),
            ]))
        })?,
    )?;
    let st = state.clone();
    globals.set("RequestBattlefieldScoreData", lua.create_function(move |_, ()| {
        st.write().intentions_pvp.push(crate::state::IntentionPvp::DemanderScores);
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("GetNumBattlefieldScores", lua.create_function(move |_, ()| Ok(st.read().scores_de_champ.len()))?)?;
    // name, killingBlows, honorableKills, deaths, honorGained, faction, rank, race, class, classToken, damageDone, healingDone
    let st = state.clone();
    globals.set(
        "GetBattlefieldScore",
        lua.create_function(move |lua, index: usize| {
            let s = st.read();
            let Some(l) = index.checked_sub(1).and_then(|i| s.scores_de_champ.get(i)) else { return Ok(LuaMultiValue::new()) };
            let chaine = |t: &str| lua.create_string(t).map(LuaValue::String);
            let n = |v: u32| LuaValue::Integer((v) as mlua::Integer);
            Ok(LuaMultiValue::from_vec(vec![
                chaine(&l.nom)?,
                n(l.coups_fatals),
                n(l.kills_honorables),
                n(l.morts),
                n(l.honneur),
                n(l.faction),
                n(0),
                chaine(&l.race)?,
                chaine(&l.classe)?,
                chaine(&l.jeton_de_classe)?,
                n(l.degats),
                n(l.soins),
            ]))
        })?,
    )?;
    let st = state.clone();
    globals.set("GetNumBattlefieldStats", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok(s.scores_de_champ.first().map(|l| l.objectifs.len()).unwrap_or(0))
    })?)?;
    // text, icon, tooltip : les colonnes propres au champ, par carte (comme le client les nomme).
    let st = state.clone();
    globals.set(
        "GetBattlefieldStatInfo",
        lua.create_function(move |_, index: usize| {
            let s = st.read();
            let carte = s.lieu_des_etats.0;
            let colonnes = colonnes_du_champ(carte);
            let Some((texte, icone)) = index.checked_sub(1).and_then(|i| colonnes.get(i)) else {
                return Ok((format!("Objective {index}"), String::new(), String::new()));
            };
            Ok((texte.to_string(), icone.to_string(), texte.to_string()))
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "GetBattlefieldStatData",
        lua.create_function(move |_, (index, colonne): (usize, usize)| {
            let s = st.read();
            Ok(index
                .checked_sub(1)
                .and_then(|i| s.scores_de_champ.get(i))
                .and_then(|l| colonne.checked_sub(1).and_then(|c| l.objectifs.get(c)))
                .copied()
                .unwrap_or(0))
        })?,
    )?;
    // teamName, teamRating, newTeamRating, teamSkill (arene) ; en champ de bataille : le camp.
    let st = state.clone();
    globals.set(
        "GetBattlefieldTeamInfo",
        lua.create_function(move |_, index: usize| {
            let s = st.read();
            if let Some((note, nouvelle, mmr, nom)) = s.equipes_d_arene.get(index) {
                return Ok((nom.clone(), *note, *nouvelle, *mmr));
            }
            Ok((if index == 0 { "Horde".to_string() } else { "Alliance".to_string() }, 0, 0, 0))
        })?,
    )?;
    let st = state.clone();
    globals.set("GetBattlefieldWinner", lua.create_function(move |_, ()| Ok(st.read().vainqueur_du_champ))?)?;
    let st = state.clone();
    globals.set("IsActiveBattlefieldArena", lua.create_function(move |_, ()| Ok((st.read().champ_arene, false)))?)?;
    let st = state.clone();
    globals.set("GetNumBattlefields", lua.create_function(move |_, ()| Ok(st.read().instances_de_champ.len().max(1) as u32))?)?;
    let st = state.clone();
    globals.set(
        "GetBattlefieldInstanceInfo",
        lua.create_function(move |_, index: usize| {
            let s = st.read();
            Ok(index.checked_sub(1).and_then(|i| s.instances_de_champ.get(i)).copied().unwrap_or(0))
        })?,
    )?;
    // Gardien des ames de zone (cimetieres de champ de bataille).
    let st = state.clone();
    globals.set("GetAreaSpiritHealerTime", lua.create_function(move |_, ()| {
        let s = st.read();
        let maintenant = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
        Ok(s.soigneur_de_zone.map(|(_, fin)| (fin - maintenant).max(0.0)).unwrap_or(0.0))
    })?)?;
    let st = state.clone();
    globals.set("AcceptAreaSpiritHeal", lua.create_function(move |_, ()| {
        let mut s = st.write();
        if let Some((guid, _)) = s.soigneur_de_zone {
            s.intentions_pvp.push(crate::state::IntentionPvp::SoigneurRejoindre(guid));
        }
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("CancelAreaSpiritHeal", lua.create_function(move |_, ()| {
        st.write().soigneur_de_zone = None;
        Ok(())
    })?)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::BattlefieldStatusLua;

    /// TSK-999 : quitter un champ en cours est une sortie, quitter une file un refus de port ;
    /// la liste des instances s'accompagne de l'etat des files.
    #[test]
    fn quitter_un_champ_en_cours_est_une_sortie() {
        let lua = Lua::new();
        let state = Arc::new(RwLock::new(LuaGameState::default()));
        register(&lua, state.clone()).unwrap();
        state.write().battlefield_status[0] = Some(BattlefieldStatusLua { queue_slot: 1, status: "active".into(), ..Default::default() });
        state.write().battlefield_status[1] = Some(BattlefieldStatusLua { queue_slot: 2, status: "queued".into(), ..Default::default() });
        lua.load("LeaveBattlefield(1)").exec().unwrap();
        assert_eq!(state.read().pending_leave_battlefield, Some(1));
        assert!(state.read().pending_battlefield_port.is_none());
        lua.load("LeaveBattlefield(2)").exec().unwrap();
        assert_eq!(state.read().pending_battlefield_port, Some((2, 0, 0)));
        lua.load("RequestBattlegroundInstanceInfo(2)").exec().unwrap();
        let s = state.read();
        assert!(matches!(s.intentions_pvp.as_slice(), [crate::state::IntentionPvp::ListeDesChamps(_), crate::state::IntentionPvp::StatistiquesDeFile]), "{:?}", s.intentions_pvp);
    }

    #[test]
    fn test_pvp_api_registration_and_calls() {
        let lua = Lua::new();
        let state = Arc::new(RwLock::new(LuaGameState::default()));
        register(&lua, state.clone()).expect("Enregistrement API PvP");

        // Test GetNumBattlegroundTypes
        let count: u32 = lua.load("GetNumBattlegroundTypes()").eval().unwrap();
        assert_eq!(count, 7);

        // Test GetBattlegroundInfo
        let (name, can_enter, _, _, id, _): (Option<String>, bool, bool, bool, u32, u32) =
            lua.load("GetBattlegroundInfo(1)").eval().unwrap();
        assert_eq!(name, Some("Champ de bataille aléatoire".to_string()));
        assert!(can_enter);
        assert_eq!(id, 32);

        // Test JoinBattlefield
        lua.load("JoinBattlefield(32, true)").exec().unwrap();
        assert_eq!(state.read().pending_battlemaster_join, Some((32, true)));

        // Test BattlefieldStatus
        {
            let mut s = state.write();
            s.battlefield_status[0] = Some(BattlefieldStatusLua {
                queue_slot: 1,
                status: "queued".to_string(),
                map_name: "Goulet des Chanteguerres".to_string(),
                instance_id: 0,
                min_level: 10,
                max_level: 19,
                team_size: 10,
                is_registered_match: false,
                time_waited_ms: 12000,
                avg_wait_time_ms: 60000,
                time_to_remove_ms: 0,
                bg_type_id: 2,
            });
        }

        let (status, map_name, _, _, _, _, _): (String, String, u32, u32, u32, u32, bool) =
            lua.load("GetBattlefieldStatus(1)").eval().unwrap();
        assert_eq!(status, "queued");
        assert_eq!(map_name, "Goulet des Chanteguerres");

        let time_waited: u32 = lua.load("GetBattlefieldTimeWaited(1)").eval().unwrap();
        assert_eq!(time_waited, 12000);

        // Test AcceptBattlefieldPort
        lua.load("AcceptBattlefieldPort(1, 1)").exec().unwrap();
        assert_eq!(state.read().pending_battlefield_port, Some((1, 0, 1)));
    }
}

/// TSK-940 : les entrees de `WorldStateUI.dbc` qui s'appliquent au lieu courant (carte, zone 0 ou
/// la zone courante) et dont l'etat n'est pas nul.
fn entrees_visibles(s: &LuaGameState) -> Vec<&crate::state::EntreeUiEtatDuMonde> {
    let (carte, zone, _) = s.lieu_des_etats;
    s.ui_etats_du_monde
        .iter()
        .filter(|e| e.carte == carte && (e.zone == 0 || e.zone == zone))
        .filter(|e| e.variable == 0 || s.etats_du_monde.get(&e.variable).copied().unwrap_or(0) != 0)
        .collect()
}

/// TSK-940 : `%1581w` dans un texte devient la valeur de l'etat 1581.
pub fn remplacer_les_etats(texte: &str, etats: &std::collections::HashMap<u32, u32>) -> String {
    let mut sortie = String::with_capacity(texte.len());
    let mut reste = texte;
    while let Some(i) = reste.find('%') {
        sortie.push_str(&reste[..i]);
        let apres = &reste[i + 1..];
        let chiffres: String = apres.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !chiffres.is_empty() && apres[chiffres.len()..].starts_with('w') {
            let id: u32 = chiffres.parse().unwrap_or(0);
            sortie.push_str(&etats.get(&id).copied().unwrap_or(0).to_string());
            reste = &apres[chiffres.len() + 1..];
        } else {
            sortie.push('%');
            reste = apres;
        }
    }
    sortie.push_str(reste);
    sortie
}

/// TSK-940 : les colonnes propres a chaque champ de bataille, par carte, telles que le client les
/// intitule (`GetBattlefieldStatInfo`).
fn colonnes_du_champ(carte: u32) -> &'static [(&'static str, &'static str)] {
    match carte {
        // Vallee d'Alterac.
        30 => &[
            ("Graveyards Assaulted", "Interface\\Icons\\INV_Misc_Bone_HumanSkull_01"),
            ("Graveyards Defended", "Interface\\Icons\\INV_Misc_Bone_HumanSkull_01"),
            ("Towers Assaulted", "Interface\\Icons\\INV_Misc_Bone_HumanSkull_01"),
            ("Towers Defended", "Interface\\Icons\\INV_Misc_Bone_HumanSkull_01"),
            ("Mines Captured", "Interface\\Icons\\INV_Misc_Bone_HumanSkull_01"),
        ],
        // Goulet des Chanteguerres, Oeil du cyclone.
        489 | 566 => &[("Flags Captured", "Interface\\PVPFrame\\PVP-Banner-Alliance"), ("Flags Returned", "Interface\\PVPFrame\\PVP-Banner-Horde")],
        // Bassin Arathi, Ile des Conquerants.
        529 | 628 => &[("Bases Assaulted", "Interface\\Icons\\INV_Misc_Bone_HumanSkull_01"), ("Bases Defended", "Interface\\Icons\\INV_Misc_Bone_HumanSkull_01")],
        // Rivage des Anciens.
        607 => &[("Demolishers Destroyed", "Interface\\Icons\\INV_Misc_Bone_HumanSkull_01"), ("Gates Destroyed", "Interface\\Icons\\INV_Misc_Bone_HumanSkull_01")],
        _ => &[],
    }
}

#[cfg(test)]
mod tests_tsk940 {
    use super::*;

    #[test]
    fn les_etats_remplacent_les_jetons() {
        let mut etats = std::collections::HashMap::new();
        etats.insert(1581u32, 2u32);
        etats.insert(1582, 1);
        assert_eq!(remplacer_les_etats("Alliance %1581w/3 - Horde %1582w/3 (100%)", &etats), "Alliance 2/3 - Horde 1/3 (100%)");
        assert_eq!(remplacer_les_etats("%9999w", &etats), "0");
    }

    #[test]
    fn l_interface_des_etats_suit_le_lieu() {
        let engine = crate::LuaEngine::new().unwrap();
        {
            let mut s = engine.state.write();
            s.lieu_des_etats = (489, 3277, 0);
            s.etats_du_monde = [(1581u32, 2u32), (1582, 1), (1545, 1)].into_iter().collect();
            s.ui_etats_du_monde = vec![
                crate::state::EntreeUiEtatDuMonde { id: 1, carte: 489, zone: 0, texte: "%1581w/3".into(), variable: 1545, ..Default::default() },
                crate::state::EntreeUiEtatDuMonde { id: 2, carte: 30, zone: 0, texte: "ailleurs".into(), variable: 0, ..Default::default() },
                crate::state::EntreeUiEtatDuMonde { id: 3, carte: 489, zone: 0, texte: "cache".into(), variable: 7777, ..Default::default() },
            ];
            s.scores_de_champ = vec![crate::state::ScoreDeChamp { nom: "Toto".into(), coups_fatals: 3, objectifs: vec![1, 4], ..Default::default() }];
        }
        let (n, texte): (usize, String) = engine.eval("local _, _, t = GetWorldStateUIInfo(1) return GetNumWorldStateUI(), t").unwrap();
        assert_eq!((n, texte.as_str()), (1, "2/3"));
        let (nom, cf, obj): (String, u32, u32) = engine.eval("local n, kb = GetBattlefieldScore(1) return n, kb, GetBattlefieldStatData(1, 2)").unwrap();
        assert_eq!((nom.as_str(), cf, obj), ("Toto", 3, 4));
        assert_eq!(engine.eval::<usize>("GetNumBattlefieldStats()").unwrap(), 2);
    }
}

#[cfg(test)]
mod tests_tsk954 {
    use super::*;

    #[test]
    fn duel_arene_et_joug_d_hiver() {
        let engine = crate::LuaEngine::new().unwrap();
        engine.lua.load("StartDuel('target'); AcceptDuel(); BattlefieldMgrQueueInviteResponse(1, 1)").exec().unwrap();
        {
            let s = engine.state.read();
            assert_eq!(s.pending_casts, vec![(SORT_DUEL, Some("target".to_string()))]);
            assert_eq!(s.intentions_pvp, vec![crate::state::IntentionPvp::AccepterDuel, crate::state::IntentionPvp::JougReponseFile(true)]);
        }
        engine.state.write().intentions_pvp.clear();
        {
            let mut s = engine.state.write();
            s.arena_teams[1] = Some(crate::state::ArenaTeamLua { team_id: 12, team_name: "Les Loups".into(), team_size: 3, is_captain: true, ..Default::default() });
            s.maitre_d_arene = Some(0x42);
        }
        engine.lua.load("ArenaTeamRoster(2); ArenaTeamInviteByName(2, 'Bob'); ArenaTeamLeave(1); JoinBattlefield(2, 1, 1)").exec().unwrap();
        let s = engine.state.read();
        use crate::state::IntentionPvp as I;
        assert_eq!(
            s.intentions_pvp,
            vec![I::AreneDemanderEffectif(12), I::AreneInviter { id: 12, nom: "Bob".into() }, I::RejoindreArene { emplacement: 1, en_groupe: true, cotee: true }]
        );
        drop(s);
        assert!(engine.eval::<bool>("IsArenaTeamCaptain(2)").unwrap());
        assert!(!engine.eval::<bool>("IsArenaTeamCaptain(1)").unwrap());
        assert_eq!(engine.eval::<String>("local n = GetArenaTeam(2) return n").unwrap(), "Les Loups");
    }
}
