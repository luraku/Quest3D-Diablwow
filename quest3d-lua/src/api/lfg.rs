//! TSK-646 -- API de recherche de donjons (`LFDFrame`, `LFGFrame`, `LFRFrame`).
//!
//! Expose l'ensemble des fonctions globales WoW 3.3.5a nécessaires au bon
//! fonctionnement de la recherche de groupe et de donjons aléatoires / spécifiques.

use std::sync::Arc;
use parking_lot::RwLock;
use mlua::prelude::*;
use crate::state::{LfgDungeonData, LfgRoles, LuaGameState};

/// Vrai si le serveur ferme ce donjon a ce personnage.
fn verrouille(s: &LuaGameState, id: i32) -> bool {
    s.lfg.verrous.get(&id).is_some_and(|v| *v != 0)
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let globals = lua.globals();

    // TSK-996 : `SetLFGComment(texte)` part en `CMSG_SET_LFG_COMMENT`.
    let st = state.clone();
    globals.set("SetLFGComment", lua.create_function(move |_, texte: Option<String>| {
        st.write().commentaire_lfg = Some(texte.unwrap_or_default());
        Ok(())
    })?)?;

    // TSK-654 : demandes de verrous, relayees au serveur par l'hote.
    for (nom, groupe) in [("RequestLFDPlayerLockInfo", false), ("RequestLFDPartyLockInfo", true)] {
        let st = state.clone();
        globals.set(
            nom,
            lua.create_function(move |_, ()| {
                st.write().pending_lfg_lock_request.push(groupe);
                Ok(())
            })?,
        )?;
    }

    // TSK-654 : roles que la classe peut offrir. Degats pour tous ; tank et
    // soin par classe (WoWee, `GetAvailableRoles`) -- la specialisation
    // n'est pas lue ici, et offrir trop vaut un refus du serveur plutot
    // qu'un role cache.
    let st = state.clone();
    globals.set(
        "GetAvailableRoles",
        lua.create_function(move |_, ()| {
            let classe = st.read().player.class_id;
            // Guerrier 1, Paladin 2, Pretre 5, Chevalier de la mort 6, Chaman 7, Druide 11
            Ok((matches!(classe, 1 | 2 | 6 | 11), matches!(classe, 2 | 5 | 7 | 11), true))
        })?,
    )?;

    // TSK-654 : navigateur de raids (`LFRFrame`). `LFGDungeonList_Setup` le
    // met a jour avec le chercheur de donjons, mais il n'est pas construit ici
    // (le catalogue ne liste que les donjons) : reponses vides, comme WoWee
    // pour sa famille `SearchLFG`, plutot qu'une erreur qui interrompt la mise
    // a jour de la liste des donjons.
    // TSK-984 suite : les raids viennent du catalogue (`lfg.raids`), la liste des inscrits du
    // serveur (`SMSG_LFG_UPDATE_LIST`), l'inscription part par `pending_lfr`.
    let st = state.clone();
    globals.set("GetLFRChoiceOrder", lua.create_function(move |lua, tbl: Option<LuaTable>| {
        let res = match tbl { Some(t) => t, None => lua.create_table()? };
        let s = st.read();
        for (i, d) in s.lfg.raids.iter().enumerate() {
            res.set(i + 1, d.id)?;
        }
        Ok(res)
    })?)?;
    let st = state.clone();
    globals.set("SearchLFGJoin", lua.create_function(move |_, (_type_id, raid): (Option<LuaValue>, Option<u32>)| {
        if let Some(raid) = raid.filter(|&r| r > 0) {
            let mut s = st.write();
            s.lfg.lfr.recherche = Some(raid);
            s.pending_lfr = Some(Some(raid));
        }
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("SearchLFGLeave", lua.create_function(move |_, ()| {
        let mut s = st.write();
        if s.lfg.lfr.recherche.take().is_some() {
            s.pending_lfr = Some(None);
        }
        s.lfg.lfr.joueurs.clear();
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("RefreshLFGList", lua.create_function(move |_, ()| {
        let mut s = st.write();
        if let Some(raid) = s.lfg.lfr.recherche {
            s.pending_lfr = Some(Some(raid));
        }
        Ok(())
    })?)?;
    globals.set("SearchLFGSort", lua.create_function(|_, _args: LuaMultiValue| Ok(()))?)?;
    let st = state.clone();
    globals.set("SearchLFGGetJoinedID", lua.create_function(move |_, ()| Ok(st.read().lfg.lfr.recherche))?)?;
    let st = state.clone();
    globals.set("SearchLFGGetNumResults", lua.create_function(move |_, ()| {
        let n = st.read().lfg.lfr.joueurs.len() as u32;
        Ok((n, n))
    })?)?;
    // name, level, areaName, className, comment, partyMembers, status, class, encountersTotal,
    // encountersComplete, isLeader, isTank, isHealer, isDamage.
    let st = state.clone();
    globals.set("SearchLFGGetResults", lua.create_function(move |lua, index: i32| {
        let s = st.read();
        let Some(j) = usize::try_from(index - 1).ok().and_then(|i| s.lfg.lfr.joueurs.get(i)) else {
            return Ok(LuaMultiValue::new());
        };
        (
            j.nom.clone(), j.niveau, j.zone.clone(), j.classe.clone(), j.commentaire.clone(), j.membres, 1u32, j.jeton_classe.clone(),
            0u32, 0u32, j.chef, j.tank, j.soigneur, j.degats,
        )
            .into_lua_multi(lua)
    })?)?;
    // Les membres du groupe d'un inscrit ne sont pas detailles par le serveur : rien.
    for nom in ["SearchLFGGetPartyResults", "SearchLFGGetEncounterResults"] {
        globals.set(nom, lua.create_function(|_, _args: LuaMultiValue| Ok(LuaNil))?)?;
    }
    // Verrous d'instance par rencontre : non suivis, rien a afficher.
    globals.set("GetInstanceLockTimeRemainingEncounter", lua.create_function(|_, _args: LuaMultiValue| Ok(LuaNil))?)?;
    // Desertion et temps de recharge de l'aleatoire : ce sont des auras
    // (71041, 71328) que le serveur refuse de toute facon a l'inscription ;
    // non lues ici.
    for nom in ["UnitHasLFGDeserter", "UnitHasLFGRandomCooldown"] {
        globals.set(nom, lua.create_function(|_, _unit: Option<String>| Ok(false))?)?;
    }

    // Expansion Level (2 = WotLK)
    globals.set(
        "GetExpansionLevel",
        lua.create_function(|_, ()| Ok(2u32))?,
    )?;

    // --- Rôles ---

    let st = state.clone();
    globals.set(
        "GetLFGRoles",
        lua.create_function(move |_, ()| {
            let s = st.read();
            let roles = s.lfg.roles;
            Ok((roles.leader, roles.tank, roles.healer, roles.dps))
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "SetLFGRoles",
        lua.create_function(move |_, (leader, tank, healer, dps): (bool, bool, bool, bool)| {
            let mut s = st.write();
            let roles = LfgRoles { leader, tank, healer, dps };
            s.lfg.roles = roles;
            s.pending_lfg_roles = Some(roles);
            Ok(())
        })?,
    )?;

    globals.set(
        "CompleteLFGRoleCheck",
        // Accepter renvoie les roles choisis (le serveur attend `CMSG_LFG_SET_ROLES`) ; refuser quitte la file.
        lua.create_function({
            let st = state.clone();
            move |_, accept: bool| {
                let mut s = st.write();
                if accept {
                    s.pending_lfg_roles = Some(s.lfg.roles);
                } else {
                    s.pending_lfg_leave = true;
                }
                Ok(true)
            }
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetLFGRoleUpdate",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(match s.lfg.role_check.as_ref() {
                Some(r) => (r.in_progress, r.donjons.len() as u32, r.membres),
                None => (false, 0u32, 0u32),
            })
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetLFGRoleUpdateSlot",
        lua.create_function(move |lua, index: u32| {
            let s = st.read();
            let Some((id, genre)) = s
                .lfg
                .role_check
                .as_ref()
                .and_then(|r| r.donjons.get((index as usize).saturating_sub(1)))
            else {
                return Ok(LuaMultiValue::new());
            };
            (*genre, *id).into_lua_multi(lua)
        })?,
    )?;

    // SetLFGBootVote(accord) : le serveur compte le vote ; rien ne change en local avant sa reponse.
    let st = state.clone();
    globals.set(
        "SetLFGBootVote",
        lua.create_function(move |_, accord: bool| {
            st.write().pending_lfg_boot_vote = Some(accord);
            Ok(())
        })?,
    )?;

    // LFGTeleport(versLaSortie) : `CMSG_LFG_TELEPORT`.
    let st = state.clone();
    globals.set(
        "LFGTeleport",
        lua.create_function(move |_, sortie: bool| {
            st.write().pending_lfg_teleport = Some(sortie);
            Ok(())
        })?,
    )?;

    // --- Statuts & Éligibilité ---

    let st = state.clone();
    globals.set(
        "CanJoinLFG",
        lua.create_function(move |_, ()| {
            let _s = st.read();
            Ok((true, true))
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetLFGDeserterExpiration",
        lua.create_function(move |_, ()| {
            let s = st.read();
            if s.lfg.deserter_expiration > 0.0 {
                Ok(Some(s.lfg.deserter_expiration))
            } else {
                Ok(None)
            }
        })?,
    )?;

    globals.set(
        "GetLFGRandomCooldownExpiration",
        lua.create_function(|_, ()| Ok(Option::<f64>::None))?,
    )?;

    let st = state.clone();
    globals.set(
        "GetLFGCooldownRefund",
        lua.create_function(move |_, ()| {
            Ok(st.read().lfg.cooldown_refund)
        })?,
    )?;

    // TSK-942 : recompense du donjon aleatoire termine (`LFGDungeonReadyDialog`,
    // `LFDDungeonReadyDialogReward`). Pas de variation d'argent ni d'experience en 3.3.5 :
    // les deux « Var » rendent 0. La texture d'un objet vient de son `displayId`, que le
    // moteur ne resout pas ici : chaine vide.
    let st = state.clone();
    globals.set(
        "GetLFGCompletionReward",
        lua.create_function(move |lua, ()| {
            let s = st.read();
            let Some(r) = s.lfg.recompense_terminee.as_ref() else { return Ok(LuaMultiValue::new()) };
            Ok(LuaMultiValue::from_vec(vec![
                LuaValue::String(lua.create_string(&r.nom)?),
                LuaValue::String(lua.create_string("")?),
                LuaValue::Integer((r.argent) as mlua::Integer),
                LuaValue::Integer(0),
                LuaValue::Integer((r.experience) as mlua::Integer),
                LuaValue::Integer(0),
                LuaValue::Integer((r.etrangers) as mlua::Integer),
                LuaValue::Integer(r.objets.len() as mlua::Integer),
            ]))
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "GetLFGCompletionRewardItem",
        lua.create_function(move |lua, index: usize| {
            let s = st.read();
            let objet = s.lfg.recompense_terminee.as_ref().and_then(|r| r.objets.get(index.wrapping_sub(1)));
            let Some((_, _, nombre)) = objet else { return Ok(LuaMultiValue::new()) };
            Ok(LuaMultiValue::from_vec(vec![LuaValue::String(lua.create_string("")?), LuaValue::Integer((*nombre) as mlua::Integer), LuaValue::Boolean(false)]))
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "GetLFGCompletionRewardItemLink",
        lua.create_function(move |lua, index: usize| {
            let s = st.read();
            let objet = s.lfg.recompense_terminee.as_ref().and_then(|r| r.objets.get(index.wrapping_sub(1)));
            let Some((id, _, _)) = objet else { return Ok(LuaValue::Nil) };
            Ok(LuaValue::String(lua.create_string(format!("|cffffffff|Hitem:{id}:0:0:0:0:0:0:0|h[objet {id}]|h|r"))?))
        })?,
    )?;
    // --- Donjons Aléatoires ---

    let st = state.clone();
    globals.set(
        "GetNumRandomDungeons",
        lua.create_function(move |_, ()| {
            Ok(st.read().lfg.random_dungeons.len() as u32)
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetLFGRandomDungeonInfo",
        lua.create_function(move |lua, index: u32| {
            let s = st.read();
            let idx = (index as usize).saturating_sub(1);
            let Some(d) = s.lfg.random_dungeons.get(idx) else {
                return Ok(LuaMultiValue::new());
            };
            (
                d.id,
                d.name.clone(),
                d.type_id,
                d.min_level,
                d.max_level,
                d.rec_level,
                d.min_rec_level,
                d.max_rec_level,
                d.expansion_level,
                d.group_id,
                d.texture.clone(),
                d.difficulty,
                d.max_players,
                d.description.clone(),
                d.is_holiday,
            )
                .into_lua_multi(lua)
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetRandomDungeonBestChoice",
        lua.create_function(move |_, ()| {
            // Le premier aleatoire que le serveur ouvre sans verrou ; aucun
            // tant qu'il n'a pas repondu (le panneau passe alors en liste).
            let s = st.read();
            Ok(s.lfg.random_dungeons.iter().find(|d| !verrouille(&s, d.id)).map(|d| d.id))
        })?,
    )?;

    // --- Informations Générales de Donjon ---

    let find_dungeon = |s: &LuaGameState, id: i32| -> Option<LfgDungeonData> {
        s.lfg.random_dungeons.iter().find(|d| d.id == id).cloned()
            .or_else(|| s.lfg.specific_dungeons.iter().find(|d| d.id == id).cloned())
            .or_else(|| s.lfg.catalogue_aleatoires.iter().find(|d| d.id == id).cloned())
    };

    let st = state.clone();
    globals.set(
        "GetLFGDungeonInfo",
        lua.create_function(move |lua, id: i32| {
            let s = st.read();
            let Some(d) = find_dungeon(&s, id) else {
                return Ok(LuaMultiValue::new());
            };
            (
                d.name,
                d.type_id,
                d.min_level,
                d.max_level,
                d.rec_level,
                d.min_rec_level,
                d.max_rec_level,
                d.expansion_level,
                d.group_id,
                d.texture,
                d.difficulty,
                d.max_players,
                d.description,
                d.is_holiday,
            )
                .into_lua_multi(lua)
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetLFGDungeonRewards",
        lua.create_function(move |lua, id: i32| {
            let s = st.read();
            // TSK-654 : doneToday, moneyBase, moneyVar, experienceBase,
            // experienceVar, numRewards (`LFDDungeonReadyDialogReward_OnEnter`).
            let Some(d) = find_dungeon(&s, id) else {
                return (false, 0u32, 0u32, 0u32, 0u32, 0u32).into_lua_multi(lua);
            };
            (d.done_today, d.money_base, 0u32, d.xp_base, 0u32, d.rewards.len() as u32).into_lua_multi(lua)
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetLFGDungeonRewardInfo",
        lua.create_function(move |lua, (id, reward_index): (i32, u32)| {
            let s = st.read();
            let idx = (reward_index as usize).saturating_sub(1);
            let Some(d) = find_dungeon(&s, id) else {
                return Ok(LuaMultiValue::new());
            };
            let Some(r) = d.rewards.get(idx) else {
                return Ok(LuaMultiValue::new());
            };
            (
                r.name.clone(),
                r.texture.clone(),
                r.num_items,
                r.is_bonus,
                r.reward_type,
            )
                .into_lua_multi(lua)
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetLFGDungeonRewardCap",
        lua.create_function(move |_, id: i32| {
            let s = st.read();
            if let Some(d) = find_dungeon(&s, id) {
                Ok((d.money_base, d.xp_base))
            } else {
                Ok((0, 0))
            }
        })?,
    )?;

    // --- Listes & Choix de Donjons ---

    let st = state.clone();
    globals.set(
        "GetLFDChoiceInfo",
        lua.create_function(move |lua, tbl: Option<LuaTable>| {
            let res = match tbl {
                Some(t) => t,
                None => lua.create_table()?,
            };
            let s = st.read();
            for d in s.lfg.specific_dungeons.iter().chain(s.lfg.random_dungeons.iter()).chain(s.lfg.raids.iter()) {
                let entry = lua.create_table()?;
                entry.set(1, d.name.clone())?;
                entry.set(2, d.type_id)?;
                entry.set(3, d.min_level)?;
                entry.set(4, d.max_level)?;
                entry.set(5, d.rec_level)?;
                entry.set(6, d.min_rec_level)?;
                entry.set(7, d.max_rec_level)?;
                entry.set(8, d.expansion_level)?;
                entry.set(9, d.group_id)?;
                entry.set(10, d.texture.clone())?;
                entry.set(11, d.difficulty)?;
                entry.set(12, d.max_players)?;
                entry.set(13, d.description.clone())?;
                entry.set(14, d.is_holiday)?;
                res.set(d.id, entry)?;
            }
            Ok(res)
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetLFDChoiceOrder",
        lua.create_function(move |lua, tbl: Option<LuaTable>| {
            let res = match tbl {
                Some(t) => t,
                None => lua.create_table()?,
            };
            let s = st.read();
            for (idx, d) in (1..).zip(&s.lfg.specific_dungeons) {
                res.set(idx, d.id)?;
            }
            Ok(res)
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetLFDChoiceLockedState",
        lua.create_function(move |lua, tbl: Option<LuaTable>| {
            let res = match tbl {
                Some(t) => t,
                None => lua.create_table()?,
            };
            // TSK-654 : ce que le serveur ferme a ce personnage, et rien
            // d'autre ; le filtre de niveau est celui du FrameXML.
            let s = st.read();
            for (id, statut) in &s.lfg.verrous {
                if *statut != 0 {
                    res.set(*id, true)?;
                }
            }
            Ok(res)
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetLFDChoiceCollapseState",
        lua.create_function(move |lua, tbl: Option<LuaTable>| {
            let res = match tbl {
                Some(t) => t,
                None => lua.create_table()?,
            };
            let _s = st.read();
            Ok(res)
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetLFDChoiceEnabledState",
        lua.create_function(move |lua, tbl: Option<LuaTable>| {
            let res = match tbl {
                Some(t) => t,
                None => lua.create_table()?,
            };
            let s = st.read();
            for id in &s.lfg.queued_dungeons {
                res.set(*id, true)?;
            }
            Ok(res)
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetLFDLockInfo",
        // TSK-654 : playerName, lockedReason. Le bloc du joueur ne nomme
        // personne ; la raison indexe `LFG_INSTANCE_INVALID_CODES`.
        lua.create_function(move |_, (id, _index): (i32, u32)| {
            let s = st.read();
            Ok((LuaNil, s.lfg.verrous.get(&id).copied().filter(|v| *v != 0)))
        })?,
    )?;

    globals.set(
        "GetLFDLockPlayerCount",
        lua.create_function(|_, (_id, _index): (i32, u32)| Ok(1u32))?,
    )?;

    let st = state.clone();
    globals.set(
        "GetLFDLockDescription",
        lua.create_function(move |_, (id, _index): (i32, u32)| {
            let s = st.read();
            if let Some(d) = find_dungeon(&s, id) {
                Ok(d.lock_description.clone())
            } else {
                Ok("".to_string())
            }
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "IsLFGDungeonJoinable",
        lua.create_function(move |_, id: i32| {
            // TSK-654 : connu et non ferme par le serveur ; un aleatoire doit
            // en plus avoir ete ouvert par lui.
            let s = st.read();
            let connu = s.lfg.specific_dungeons.iter().any(|d| d.id == id && id > 0)
                || s.lfg.random_dungeons.iter().any(|d| d.id == id);
            Ok(connu && !verrouille(&s, id))
        })?,
    )?;

    // --- Sélection & Inscription en File ---

    let st = state.clone();
    globals.set(
        "ClearAllLFGDungeons",
        lua.create_function(move |_, _args: LuaMultiValue| {
            let mut s = st.write();
            s.lfg.queued_dungeons.clear();
            Ok(())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "SetLFGDungeon",
        lua.create_function(move |_, args: LuaMultiValue| {
            let mut s = st.write();
            let id = match args.len() {
                0 => return Ok(()),
                1 => args.front().and_then(|v| v.as_i32()).unwrap_or(0),
                _ => args.get(1).and_then(|v| v.as_i32()).unwrap_or(0),
            };
            s.lfg.queued_dungeons.clear();
            s.lfg.queued_dungeons.push(id);
            Ok(())
        })?,
    )?;

    globals.set(
        "IsListedInLFR",
        lua.create_function(|_, ()| Ok(false))?,
    )?;

    globals.set(
        "IsPartyLFG",
        lua.create_function(|_, ()| Ok(false))?,
    )?;

    let st = state.clone();
    globals.set(
        "SetLFGDungeonEnabled",
        lua.create_function(move |_, (id, enabled): (i32, bool)| {
            let mut s = st.write();
            if enabled {
                if !s.lfg.queued_dungeons.contains(&id) {
                    s.lfg.queued_dungeons.push(id);
                }
            } else {
                s.lfg.queued_dungeons.retain(|&x| x != id);
            }
            Ok(())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "JoinLFG",
        lua.create_function(move |_, args: LuaMultiValue| {
            let category = args.front().and_then(|v| v.as_u32()).unwrap_or(1);
            let mut s = st.write();
            let list = s.lfg.queued_dungeons.clone();
            s.pending_lfg_join = Some((category, list));
            Ok(())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "LeaveLFG",
        lua.create_function(move |_, _category: Option<u32>| {
            let mut s = st.write();
            s.lfg.is_queued = false;
            s.lfg.queued_dungeons.clear();
            s.pending_lfg_leave = true;
            Ok(())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetLFGMode",
        lua.create_function(move |_, ()| {
            let s = st.read();
            if let Some(ref _p) = s.lfg.proposal {
                Ok((Some("proposal"), Some("random")))
            } else if s.lfg.is_queued {
                Ok((Some("queued"), Some("random")))
            } else if s.lfg.lfr.recherche.is_some() {
                // TSK-984 suite : inscrit au navigateur de raids.
                Ok((Some("listed"), Some("raid")))
            } else {
                Ok((None, None))
            }
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetLFGQueueStats",
        // 3.3.5a : hasData, leaderNeeds, tankNeeds, healerNeeds, dpsNeeds, instanceType, instanceName,
        // averageWait, tankWait, healerWait, damageWait, myWait, queuedTime. Rien n'est invente :
        // sans `SMSG_LFG_QUEUE_STATUS`, `hasData` reste faux.
        lua.create_function(move |lua, _category: Option<u32>| {
            let s = st.read();
            let Some(q) = s.lfg.queue_stats.values().next().filter(|q| q.has_data) else {
                return (false,).into_lua_multi(lua);
            };
            (
                true,
                q.leader_needs,
                q.tank_needs,
                q.healer_needs,
                q.dps_needs,
                q.instance_type,
                q.instance_name.clone(),
                q.average_wait,
                q.tank_wait,
                q.healer_wait,
                q.damage_wait,
                q.my_wait,
                q.queued_time,
            )
                .into_lua_multi(lua)
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetLFGQueuedList",
        // 3.3.5a : `GetLFGQueuedList(table)` (LFGFrame.lua:158) ; la forme a deux
        // arguments (categorie, table) reste acceptee.
        lua.create_function(move |lua, args: LuaMultiValue| {
            let tbl = args.iter().find_map(|v| v.as_table().cloned());
            let res = match tbl {
                Some(t) => t,
                None => lua.create_table()?,
            };
            let s = st.read();
            for id in &s.lfg.queued_dungeons {
                res.set(*id, true)?;
            }
            Ok(res)
        })?,
    )?;

    globals.set(
        "GetLFGTypes",
        lua.create_function(|_, ()| Ok((1u32, 6u32)))?,
    )?;

    // --- Propositions de Donjon Trouvé ---

    let st = state.clone();
    globals.set(
        "GetLFGProposal",
        // 3.3.5a : proposalExists, typeID, id, name, texture, role, hasResponded, totalEncounters,
        // completedEncounters, numMembers.
        lua.create_function(move |lua, ()| {
            let s = st.read();
            let Some(p) = s.lfg.proposal.as_ref().filter(|p| p.exists) else {
                return (false,).into_lua_multi(lua);
            };
            (
                true,
                p.type_id,
                p.id,
                p.name.clone(),
                p.texture.clone(),
                p.role.clone(),
                p.has_responded,
                0u32,
                p.encounters,
                p.members.len() as u32,
            )
                .into_lua_multi(lua)
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetLFGProposalMember",
        // 3.3.5a : isLeader, role, level, responded, accepted, name, class. Le serveur n'envoie ni
        // nom, ni niveau, ni classe dans une proposition : ils restent vides.
        lua.create_function(move |lua, member_index: u32| {
            let s = st.read();
            let Some(m) = s
                .lfg
                .proposal
                .as_ref()
                .and_then(|p| p.members.get((member_index as usize).saturating_sub(1)))
            else {
                return Ok(LuaMultiValue::new());
            };
            (m.is_leader, m.role.clone(), 0u32, m.responded, m.is_accepted, String::new(), String::new()).into_lua_multi(lua)
        })?,
    )?;

    globals.set(
        "GetLFGProposalEncounter",
        lua.create_function(|lua, _index: u32| {
            ("".to_string(), false).into_lua_multi(lua)
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "AcceptProposal",
        lua.create_function(move |_, ()| {
            st.write().pending_lfg_proposal_response = Some(true);
            Ok(())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "RejectProposal",
        lua.create_function(move |_, ()| {
            st.write().pending_lfg_proposal_response = Some(false);
            Ok(())
        })?,
    )?;

    // --- Votes & Backfill ---

    let st = state.clone();
    globals.set(
        "GetLFGBootProposal",
        lua.create_function(move |lua, ()| {
            let s = st.read();
            let Some(ref b) = s.lfg.boot_proposal else {
                return (false, false, false, "".to_string(), 0u32, 0u32, 0u32, "".to_string()).into_lua_multi(lua);
            };
            (
                b.in_progress,
                b.did_vote,
                b.my_vote,
                b.target_name.clone(),
                b.total_votes,
                b.boot_votes,
                b.time_left,
                b.reason.clone(),
            )
                .into_lua_multi(lua)
        })?,
    )?;

    globals.set(
        "CanPartyLFGBackfill",
        lua.create_function(|_, ()| Ok(false))?,
    )?;

    globals.set(
        "GetPartyLFGBackfillInfo",
        lua.create_function(|_, ()| Ok(LuaMultiValue::new()))?,
    )?;

    let st = state.clone();
    globals.set(
        "GetLFGInfoServer",
        lua.create_function(move |_, ()| {
            let s = st.read();
            // inParty, joined, queued, noPartialClear, achievements, lfgComment, slotCount
            Ok((
                false,
                s.lfg.is_queued,
                s.lfg.is_queued,
                false,
                false,
                "".to_string(),
                s.lfg.queued_dungeons.len() as u32,
            ))
        })?,
    )?;

    // --- Lower/Raise Frame Level helpers (pour les portraits et sous-cadres) ---
    globals.set(
        "LowerFrameLevel",
        lua.create_function(|_, frame: LuaTable| {
            if let Ok(parent) = frame.get::<LuaTable>("__parent") {
                if let Ok(lvl) = parent.get::<i32>("frameLevel") {
                    let _ = frame.set("frameLevel", lvl.saturating_sub(1));
                }
            }
            Ok(())
        })?,
    )?;

    globals.set(
        "RaiseFrameLevel",
        lua.create_function(|_, frame: LuaTable| {
            if let Ok(parent) = frame.get::<LuaTable>("__parent") {
                if let Ok(lvl) = parent.get::<i32>("frameLevel") {
                    let _ = frame.set("frameLevel", lvl + 1);
                }
            }
            Ok(())
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::LuaEngine;

    /// TSK-984 suite : le navigateur de raids lit les raids du catalogue et la liste du serveur.
    #[test]
    fn le_navigateur_de_raids_s_inscrit_et_lit_la_liste() {
        use crate::state::{JoueurLfrLua, LfgDungeonData};
        let engine = LuaEngine::new().expect("LuaEngine");
        {
            let mut s = engine.state.write();
            s.lfg.raids = vec![
                LfgDungeonData { id: -2, name: "Lich King".into(), ..Default::default() },
                LfgDungeonData { id: 249, name: "Onyxia's Lair".into(), type_id: 2, min_level: 80, max_level: 80, ..Default::default() },
            ];
        }
        let ordre: Vec<i32> = engine.eval("return GetLFRChoiceOrder()").unwrap();
        assert_eq!(ordre, vec![-2, 249]);
        let nom: String = engine.eval("return GetLFDChoiceInfo()[249][1]").unwrap();
        assert_eq!(nom, "Onyxia's Lair");
        engine.eval::<()>("SearchLFGJoin(2, 249)").unwrap();
        assert_eq!(engine.state.read().pending_lfr, Some(Some(249)));
        let (mode, sous): (Option<String>, Option<String>) = engine.eval("return GetLFGMode()").unwrap();
        assert_eq!((mode.as_deref(), sous.as_deref()), (Some("listed"), Some("raid")));
        assert_eq!(engine.eval::<u32>("return SearchLFGGetJoinedID()").unwrap(), 249);
        engine.state.write().lfg.lfr.joueurs.push(JoueurLfrLua { guid: 7, nom: "Aldric".into(), niveau: 80, zone: "Elwynn Forest".into(), classe: "Mage".into(), jeton_classe: "MAGE".into(), commentaire: "LFR".into(), membres: 0, chef: false, tank: false, soigneur: false, degats: true });
        let (n, total): (u32, u32) = engine.eval("return SearchLFGGetNumResults()").unwrap();
        assert_eq!((n, total), (1, 1));
        #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
        let (nom, niveau, zone, classe, com, membres, _statut, jeton, _t, _c, chef, tank, soin, degats): (String, u32, String, String, String, u32, u32, String, u32, u32, bool, bool, bool, bool) =
            engine.eval("return SearchLFGGetResults(1)").unwrap();
        assert_eq!((nom.as_str(), niveau, zone.as_str(), classe.as_str(), com.as_str(), membres, jeton.as_str()), ("Aldric", 80, "Elwynn Forest", "Mage", "LFR", 0, "MAGE"));
        assert_eq!((chef, tank, soin, degats), (false, false, false, true));
        engine.eval::<()>("SearchLFGLeave()").unwrap();
        assert_eq!(engine.state.read().pending_lfr, Some(None));
        assert!(engine.eval::<Option<u32>>("return SearchLFGGetJoinedID()").unwrap().is_none());
    }

    #[test]
    fn tsk646_roles_lfg_get_and_set() {
        let engine = LuaEngine::new().expect("LuaEngine");
        
        let (leader, tank, healer, dps): (bool, bool, bool, bool) = engine
            .eval("return GetLFGRoles()")
            .expect("GetLFGRoles");
        assert_eq!((leader, tank, healer, dps), (false, false, false, true));

        engine
            .eval::<()>("SetLFGRoles(true, true, false, false)")
            .expect("SetLFGRoles");

        let (leader, tank, healer, dps): (bool, bool, bool, bool) = engine
            .eval("return GetLFGRoles()")
            .expect("GetLFGRoles after set");
        assert_eq!((leader, tank, healer, dps), (true, true, false, false));

        let state = engine.state.read();
        assert_eq!(state.pending_lfg_roles, Some(LfgRoles { leader: true, tank: true, healer: false, dps: false }));
    }

    /// TSK-654 : ni aleatoire ni verrou avant la reponse du serveur ; ensuite
    /// l'aleatoire ouvert est propose, un donjon ferme ne l'est pas, et la
    /// raison est celle du serveur.
    #[test]
    fn tsk654_aleatoires_et_verrous_du_serveur() {
        let engine = LuaEngine::new().expect("LuaEngine");
        let avant: (u32, Option<i32>) = engine
            .eval("return GetNumRandomDungeons(), GetRandomDungeonBestChoice()")
            .expect("avant la reponse");
        assert_eq!(avant, (0, None));

        {
            let mut s = engine.state.write();
            s.lfg.specific_dungeons = vec![
                LfgDungeonData { id: -1, name: "Classic Dungeons".into(), group_id: -1, ..Default::default() },
                LfgDungeonData { id: 6, name: "Deadmines".into(), type_id: 1, group_id: -1, ..Default::default() },
                LfgDungeonData { id: 2, name: "Scholomance".into(), type_id: 1, group_id: -1, ..Default::default() },
            ];
            s.lfg.random_dungeons =
                vec![LfgDungeonData { id: 258, name: "Random Classic Dungeon".into(), type_id: 6, money_base: 1500, ..Default::default() }];
            s.lfg.verrous.insert(2, 2);
        }
        let (n, choix, ouvert, ferme, raison): (u32, i32, bool, bool, u32) = engine
            .eval(
                "local _, r = GetLFDLockInfo(2, 1) \
                 return GetNumRandomDungeons(), GetRandomDungeonBestChoice(), IsLFGDungeonJoinable(6), IsLFGDungeonJoinable(2), r",
            )
            .expect("apres la reponse");
        assert_eq!((n, choix, ouvert, ferme, raison), (1, 258, true, false, 2));
        let (fait, argent, _, _, _, recompenses): (bool, u32, u32, u32, u32, u32) =
            engine.eval("return GetLFGDungeonRewards(258)").expect("recompenses");
        assert_eq!((fait, argent, recompenses), (false, 1500, 0));
        let verrous: u32 = engine
            .eval("local n = 0 for _ in pairs(GetLFDChoiceLockedState()) do n = n + 1 end return n")
            .expect("verrous");
        assert_eq!(verrous, 1);
    }

    #[test]
    fn tsk646_inscription_et_desinscription_lfg() {
        let engine = LuaEngine::new().expect("LuaEngine");

        engine.eval::<()>("ClearAllLFGDungeons()").expect("ClearAllLFGDungeons");
        engine.eval::<()>("SetLFGDungeon(242)").expect("SetLFGDungeon");
        engine.eval::<()>("JoinLFG(1)").expect("JoinLFG");

        // Le geste part vers le serveur ; la file n'existe qu'a sa reponse (`SMSG_LFG_UPDATE_PLAYER`).
        {
            let state = engine.state.read();
            assert_eq!(state.pending_lfg_join, Some((1, vec![242])));
            assert!(!state.lfg.is_queued, "pas de file avant la reponse du serveur");
        }
        engine.state.write().lfg.is_queued = true;
        let (mode, _): (Option<String>, Option<String>) = engine.eval("return GetLFGMode()").expect("GetLFGMode");
        assert_eq!(mode.as_deref(), Some("queued"));

        engine.eval::<()>("LeaveLFG()").expect("LeaveLFG");
        assert!(engine.state.read().pending_lfg_leave);
    }

    #[test]
    fn tsk646_statut_de_file_sans_invention_et_gestes_du_cycle() {
        let engine = LuaEngine::new().expect("LuaEngine");
        // En file mais sans statut du serveur : aucune donnee.
        engine.state.write().lfg.is_queued = true;
        let (a_des_donnees,): (bool,) = engine.eval("return (GetLFGQueueStats())").map(|v: bool| (v,)).expect("stats");
        assert!(!a_des_donnees);
        engine.state.write().lfg.queue_stats.insert(
            1,
            crate::state::LfgQueueStats { has_data: true, tank_needs: 1, dps_needs: 2, instance_name: "Utgarde".into(), average_wait: 300, my_wait: 120, queued_time: 45, ..Default::default() },
        );
        let (tanks, dps, nom, attente, ma_file): (u32, u32, String, i32, u32) = engine
            .eval("local _, _, t, _, d, _, n, a, _, _, _, _, q = GetLFGQueueStats() return t, d, n, a, q")
            .map(|(t, d, n, a, q): (u32, u32, String, i32, u32)| (t, d, n, a, q))
            .expect("stats");
        assert_eq!((tanks, dps, nom.as_str(), attente, ma_file), (1, 2, "Utgarde", 300, 45));

        engine.state.write().lfg.role_check = Some(crate::state::LfgRoleCheck { in_progress: true, donjons: vec![(242, 6)], membres: 3 });
        let (en_cours, slots, membres): (bool, u32, u32) = engine.eval("return GetLFGRoleUpdate()").expect("role update");
        assert_eq!((en_cours, slots, membres), (true, 1, 3));
        let (genre, id): (u32, u32) = engine.eval("return GetLFGRoleUpdateSlot(1)").expect("slot");
        assert_eq!((genre, id), (6, 242));

        engine.eval::<()>("SetLFGBootVote(true); LFGTeleport(true); CompleteLFGRoleCheck(true)").expect("gestes");
        let s = engine.state.read();
        assert_eq!(s.pending_lfg_boot_vote, Some(true));
        assert_eq!(s.pending_lfg_teleport, Some(true));
        assert!(s.pending_lfg_roles.is_some());
    }

    #[test]
    fn tsk646_proposition_donjon_accepter_refuser() {
        let engine = LuaEngine::new().expect("LuaEngine");

        {
            let mut state = engine.state.write();
            state.lfg.proposal = Some(crate::state::LfgProposal {
                exists: true,
                type_id: 1,
                id: 242,
                name: "Donjon d'Utgarde".into(),
                texture: "Interface\\LFGFrame\\UI-LFG-BACKGROUND-UTGARDEKEEP".into(),
                role: "DAMAGER".into(),
                has_responded: false,
                encounters: 0,
                members: vec![
                    crate::state::LfgProposalMember { is_leader: false, role: "TANK".into(), responded: true, is_accepted: true },
                    crate::state::LfgProposalMember { is_leader: false, role: "HEALER".into(), responded: false, is_accepted: false },
                ],
            });
        }

        let (exists, type_id, id, name, membres): (bool, u32, u32, String, u32) = engine
            .eval("local a, b, c, d, _, _, _, _, _, n = GetLFGProposal() return a, b, c, d, n")
            .expect("GetLFGProposal");
        assert!(exists);
        assert_eq!((type_id, id, membres), (1, 242, 2));
        assert_eq!(name, "Donjon d'Utgarde");

        let (role, responded, accepted): (String, bool, bool) = engine
            .eval("local _, role, _, responded, accepted = GetLFGProposalMember(1) return role, responded, accepted")
            .expect("GetLFGProposalMember");
        assert_eq!(role, "TANK");
        assert!(responded && accepted);

        engine.eval::<()>("AcceptProposal()").expect("AcceptProposal");
        assert_eq!(engine.state.read().pending_lfg_proposal_response, Some(true));

        engine.eval::<()>("RejectProposal()").expect("RejectProposal");
        assert_eq!(engine.state.read().pending_lfg_proposal_response, Some(false));
    }
}
