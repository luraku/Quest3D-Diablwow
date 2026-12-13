//! API C de la fenetre sociale (`FriendsFrame`, TSK-658) : amis, ignores,
//! recherche « Qui ».
//!
//! Les donnees viennent de l'hote (`social` cote Quest3D, depuis
//! `SMSG_CONTACT_LIST`, `SMSG_FRIEND_STATUS`, `SMSG_WHO`) ; les gestes du
//! joueur partent en `intentions_sociales`, que l'hote envoie au serveur. Rien
//! n'est modifie localement avant la reponse du serveur.
//!
//! Battle.net (`BN*`), la guilde et la sourdine vocale n'existent pas sur un
//! serveur 3.3.5a prive : leurs fonctions repondent « rien » (0, faux, nil),
//! ce que le FrameXML sait afficher -- des onglets vides.

use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::state::{IntentionGuilde, IntentionRequete, IntentionSociale, LuaGameState};

/// Fonctions sans objet ici, par forme de reponse attendue par le FrameXML.
const REPONDENT_ZERO: &[&str] = &[
    "BNGetNumFriendInvites", "BNGetNumBlocked", "BNGetNumBlockedToons", "BNGetNumFriendToons",
    "GetNumMutes",
    "BNGetSelectedFriend", "BNGetSelectedBlock", "BNGetSelectedToonBlock",
    "GetSelectedMute",
];
const REPONDENT_DEUX_ZEROS: &[&str] = &["BNGetNumFriends", "BNGetNumFOF"];
const REPONDENT_FAUX: &[&str] = &[
    // TSK-714 : `UnitIsTapped*` lisent les drapeaux dynamiques de l'unite (`api/unit.rs`).
    "UnitIsTalking", "GetMuteStatus",
    "BNFeaturesEnabled", "BNConnected", "IsReferAFriendLinked", "CanSummonFriend",
    // Discussion vocale : absente d'un serveur 3.3.5a prive.
    "IsVoiceChatAllowedByServer", "IsVoiceChatAllowed", "IsVoiceChatEnabled",
];
const REPONDENT_NIL: &[&str] = &[
    // TSK-779 : l'auto-completion des noms (`/w nom texte`) n'a pas de source ici.
    "GetAutoCompleteResults",
    // TSK-1205 : le menu « Chuchoter » cherche un ami Battle.net du meme nom (`ChatFrame.lua`) ; aucun ici.
    "GetAutoCompletePresenceID",
    // Menace, vehicules, canal vocal : sans objet sur ce serveur (cadres d'unite, TSK-779).
    "UnitDetailedThreatSituation", "UnitVehicleSkin",
    "BNGetBlockedInfo", "BNGetBlockedToonInfo", "BNGetCustomMessageTable", "BNGetFOFInfo",
    "BNGetFriendInfo", "BNGetFriendInviteInfo", "BNGetFriendToonInfo", "BNGetInfo", "BNGetToonInfo",
    "GetMuteName",
];
const NE_FONT_RIEN: &[&str] = &[
    "BNRequestFOFInfo", "BNSendFriendInvite", "BNSendFriendInviteByID", "BNSetBlocked",
    "BNSetCustomMessage", "BNSetSelectedBlock", "BNSetSelectedFriend", "BNSetSelectedToonBlock",
    "BNSetToonBlocked", "DelMute", "SetSelectedMute",
    // Les droits par onglet du coffre se posent avec `GuildControlSaveRank` ; ces deux-la n'ont pas d'opcode propre.
    "SetGuildBankTabPermissions", "SetGuildBankTabWithdraw",
    "SummonFriend", "ClearFocus",
];

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let g = lua.globals();
    for nom in REPONDENT_ZERO {
        g.set(*nom, lua.create_function(|_, _: LuaMultiValue| Ok(0u32))?)?;
    }
    for nom in REPONDENT_DEUX_ZEROS {
        g.set(*nom, lua.create_function(|_, _: LuaMultiValue| Ok((0u32, 0u32)))?)?;
    }
    for nom in REPONDENT_FAUX {
        g.set(*nom, lua.create_function(|_, _: LuaMultiValue| Ok(false))?)?;
    }
    for nom in REPONDENT_NIL {
        g.set(*nom, lua.create_function(|_, _: LuaMultiValue| Ok(LuaValue::Nil))?)?;
    }
    for nom in NE_FONT_RIEN {
        g.set(*nom, lua.create_function(|_, _: LuaMultiValue| Ok(()))?)?;
    }

    // Amis
    let st = state.clone();
    g.set("GetNumFriends", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok((s.amis.len() as u32, s.amis.iter().filter(|a| a.en_ligne).count() as u32))
    })?)?;
    // SetFriendNotes(nom ou indice, note) : le serveur ne repond pas, la note s'affiche des l'envoi.
    let st = state.clone();
    g.set("SetFriendNotes", lua.create_function(move |_, (ami, note): (LuaValue, Option<String>)| {
        let mut s = st.write();
        let note = note.unwrap_or_default();
        let indice = match ami {
            LuaValue::Integer(i) => (i as usize).checked_sub(1),
            LuaValue::Number(n) => (n as usize).checked_sub(1),
            LuaValue::String(n) => {
                let n = n.to_str()?.to_string();
                s.amis.iter().position(|a| a.nom.eq_ignore_ascii_case(&n))
            }
            _ => None,
        };
        let Some(i) = indice.filter(|i| *i < s.amis.len()) else { return Ok(()) };
        s.amis[i].note = note.clone();
        let guid = s.amis[i].guid;
        s.intentions_sociales.push(IntentionSociale::NoteAmi(guid, note));
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("GetFriendInfo", lua.create_function(move |lua, index: LuaValue| {
        let s = st.read();
        let ami = match index {
            LuaValue::Integer(i) => s.amis.get((i as usize).wrapping_sub(1)),
            LuaValue::Number(n) => s.amis.get((n as usize).wrapping_sub(1)),
            LuaValue::String(n) => {
                let n = n.to_str()?.to_string();
                s.amis.iter().find(|a| a.nom.eq_ignore_ascii_case(&n))
            }
            _ => None,
        };
        let Some(a) = ami else { return Ok(LuaMultiValue::new()) };
        Ok(LuaMultiValue::from_vec(vec![
            LuaValue::String(lua.create_string(&a.nom)?),
            LuaValue::Integer(a.niveau as mlua::Integer),
            LuaValue::String(lua.create_string(&a.classe)?),
            LuaValue::String(lua.create_string(&a.zone)?),
            LuaValue::Boolean(a.en_ligne),
            LuaValue::String(lua.create_string(&a.statut)?),
            LuaValue::String(lua.create_string(&a.note)?),
            LuaValue::Boolean(false),
        ]))
    })?)?;
    let st = state.clone();
    g.set("SetSelectedFriend", lua.create_function(move |_, i: u32| {
        st.write().ami_choisi = i;
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("GetSelectedFriend", lua.create_function(move |_, ()| Ok(st.read().ami_choisi))?)?;
    let st = state.clone();
    g.set("ShowFriends", lua.create_function(move |_, ()| {
        st.write().intentions_sociales.push(IntentionSociale::DemanderContacts);
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("AddFriend", lua.create_function(move |_, nom: String| {
        if !nom.trim().is_empty() {
            st.write().intentions_sociales.push(IntentionSociale::AjouterAmi(nom.trim().to_string()));
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("RemoveFriend", lua.create_function(move |_, qui: LuaValue| {
        let mut s = st.write();
        let guid = match qui {
            LuaValue::String(n) => {
                let n = n.to_str()?.to_string();
                s.amis.iter().find(|a| a.nom.eq_ignore_ascii_case(&n)).map(|a| a.guid)
            }
            LuaValue::Integer(i) => s.amis.get((i as usize).wrapping_sub(1)).map(|a| a.guid),
            LuaValue::Number(n) => s.amis.get((n as usize).wrapping_sub(1)).map(|a| a.guid),
            _ => None,
        };
        if let Some(guid) = guid {
            s.intentions_sociales.push(IntentionSociale::RetirerAmi(guid));
        }
        Ok(())
    })?)?;

    // Ignores
    let st = state.clone();
    g.set("GetNumIgnores", lua.create_function(move |_, ()| Ok(st.read().ignores.len() as u32))?)?;
    let st = state.clone();
    g.set("GetIgnoreName", lua.create_function(move |_, i: usize| {
        Ok(st.read().ignores.get(i.wrapping_sub(1)).map(|(_, n)| n.clone()))
    })?)?;
    let st = state.clone();
    g.set("SetSelectedIgnore", lua.create_function(move |_, i: u32| {
        st.write().ignore_choisi = i;
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("GetSelectedIgnore", lua.create_function(move |_, ()| Ok(st.read().ignore_choisi))?)?;
    let st = state.clone();
    g.set("AddIgnore", lua.create_function(move |_, nom: String| {
        if !nom.trim().is_empty() {
            st.write().intentions_sociales.push(IntentionSociale::AjouterIgnore(nom.trim().to_string()));
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("DelIgnore", lua.create_function(move |_, qui: LuaValue| {
        let mut s = st.write();
        let guid = match qui {
            LuaValue::String(n) => {
                let n = n.to_str()?.to_string();
                s.ignores.iter().find(|(_, x)| x.eq_ignore_ascii_case(&n)).map(|(g, _)| *g)
            }
            LuaValue::Integer(i) => s.ignores.get((i as usize).wrapping_sub(1)).map(|(g, _)| *g),
            LuaValue::Number(n) => s.ignores.get((n as usize).wrapping_sub(1)).map(|(g, _)| *g),
            _ => None,
        };
        if let Some(guid) = guid {
            s.intentions_sociales.push(IntentionSociale::RetirerIgnore(guid));
        }
        Ok(())
    })?)?;

    // Qui
    let st = state.clone();
    g.set("GetNumWhoResults", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok((s.qui.len() as u32, s.qui_total))
    })?)?;
    let st = state.clone();
    g.set("GetWhoInfo", lua.create_function(move |lua, i: usize| {
        let s = st.read();
        let Some(j) = s.qui.get(i.wrapping_sub(1)) else { return Ok(LuaMultiValue::new()) };
        Ok(LuaMultiValue::from_vec(vec![
            LuaValue::String(lua.create_string(&j.nom)?),
            LuaValue::String(lua.create_string(&j.guilde)?),
            LuaValue::Integer(j.niveau as mlua::Integer),
            LuaValue::String(lua.create_string(&j.race)?),
            LuaValue::String(lua.create_string(&j.classe)?),
            LuaValue::String(lua.create_string(&j.zone)?),
            LuaValue::String(lua.create_string(&j.jeton_classe)?),
        ]))
    })?)?;
    // TSK-1204 : `FriendsFrame` passe a 1 quand l'onglet Qui est ouvert, a 0 sinon (chat).
    let st = state.clone();
    g.set("SetWhoToUI", lua.create_function(move |_, v: LuaValue| {
        st.write().qui_vers_l_interface = match v {
            LuaValue::Integer(i) => i != 0,
            LuaValue::Number(n) => n != 0.0,
            LuaValue::Boolean(b) => b,
            _ => false,
        };
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("SendWho", lua.create_function(move |_, texte: Option<String>| {
        st.write().intentions_sociales.push(IntentionSociale::Qui(texte.unwrap_or_default()));
        Ok(())
    })?)?;
    // TSK-984 lot S : `/whois nom` (CMSG_WHOIS, reserve aux MJ sur un serveur reel).
    let st = state.clone();
    g.set("SendWhois", lua.create_function(move |_, nom: Option<String>| {
        if let Some(n) = nom.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()) {
            st.write().intentions_sociales.push(IntentionSociale::Whois(n));
        }
        Ok(())
    })?)?;

    // TSK-779 -- gestes de groupe : chacun note son intention, l'hote l'envoie
    // au serveur ; rien ne change localement avant la reponse.
    #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
    let a_noms: [(&str, fn(String) -> IntentionSociale); 2] = [
        ("InviteUnit", IntentionSociale::InviterGroupe),
        ("PromoteToLeader", IntentionSociale::ChefDeGroupe),
    ];
    for (nom_api, intention) in a_noms {
        let st = state.clone();
        g.set(nom_api, lua.create_function(move |_, nom: Option<String>| {
            if let Some(n) = nom.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()) {
                let mut s = st.write();
                // TSK-938 : un jeton d'unite (`raid2`, `party1`, `target`) ou un nom.
                let n = super::unit::resolve_unit(&s, &n).map(|u| u.name.clone()).filter(|u| !u.is_empty()).unwrap_or(n);
                s.intentions_sociales.push(intention(n));
            }
            Ok(())
        })?)?;
    }
    register_instances(lua, &g, &state)?;
    register_guilde(lua, &g, &state)?;
    // TSK-787 -- raid : le serveur seul decide (chef, assistant, place libre) ; rien ne change en local.
    let st = state.clone();
    g.set("ConvertToRaid", lua.create_function(move |_, _: LuaMultiValue| {
        st.write().intentions_sociales.push(IntentionSociale::ConvertirEnRaid);
        Ok(())
    })?)?;
    // SetRaidSubgroup(indice, sous-groupe 1..8) : l'indice du roster designe le membre.
    let st = state.clone();
    g.set("SetRaidSubgroup", lua.create_function(move |_, (indice, sous): (usize, u8)| {
        let mut s = st.write();
        let nom = match indice {
            0 => None,
            1 => Some(s.player.name.clone()),
            i => s.groupe.get(i - 2).map(|u| u.name.clone()),
        };
        if let (Some(nom), true) = (nom, (1..=8).contains(&sous) && super::unit::est_raid(&s)) {
            s.intentions_sociales.push(IntentionSociale::SousGroupe { nom, groupe: sous - 1 });
        }
        Ok(())
    })?)?;
    for (nom_api, actif) in [("PromoteToAssistant", true), ("DemoteAssistant", false)] {
        let st = state.clone();
        g.set(nom_api, lua.create_function(move |_, unite: String| {
            let mut s = st.write();
            // Un jeton (`raid3`, `target`) ou un nom de membre.
            let nom = super::unit::resolve_unit(&s, &unite).map(|u| u.name.clone()).unwrap_or(unite);
            if super::unit::est_raid(&s) && !nom.trim().is_empty() {
                s.intentions_sociales.push(IntentionSociale::Assistant { nom, actif });
            }
            Ok(())
        })?)?;
    }
    // TSK-938 : verification de disponibilite (ReadyCheck.lua du FrameXML).
    let st = state.clone();
    g.set("DoReadyCheck", lua.create_function(move |_, ()| {
        st.write().intentions_sociales.push(IntentionSociale::LancerDisponibilite);
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("ConfirmReadyCheck", lua.create_function(move |_, prete: Option<bool>| {
        let mut s = st.write();
        let prete = prete.unwrap_or(false);
        let moi = s.player.guid;
        if let Some((_, _, reponses)) = s.disponibilite.as_mut() {
            reponses.insert(moi, prete);
        }
        s.intentions_sociales.push(IntentionSociale::RepondreDisponibilite(prete));
        Ok(())
    })?)?;
    // `GetReadyCheckStatus(unit)` : "ready", "notready", "waiting" pendant la verification, nil sinon.
    let st = state.clone();
    g.set("GetReadyCheckStatus", lua.create_function(move |_, unite: String| {
        let s = st.read();
        let Some((_, _, reponses)) = s.disponibilite.as_ref() else { return Ok(None) };
        let Some(guid) = super::unit::resolve_unit(&s, &unite).map(|u| u.guid) else { return Ok(None) };
        Ok(Some(match reponses.get(&guid) {
            Some(true) => "ready",
            Some(false) => "notready",
            None => "waiting",
        }))
    })?)?;
    let st = state.clone();
    g.set("GetReadyCheckTimeLeft", lua.create_function(move |_, ()| {
        let s = st.read();
        let maintenant = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
        Ok(s.disponibilite.as_ref().map(|(_, debut, _)| (30.0 - (maintenant - debut)).max(0.0)).unwrap_or(0.0))
    })?)?;
    // Affectations de raid : `SetPartyAssignment("MAINTANK" | "MAINASSIST", unit, exactMatch)`,
    // `ClearPartyAssignment(role, unit)`, `GetPartyAssignment(role, unit)` (bits 2 et 4 du serveur).
    for (nom, actif) in [("SetPartyAssignment", true), ("ClearPartyAssignment", false)] {
        let st = state.clone();
        g.set(nom, lua.create_function(move |_, (role, unite, _exact): (String, String, Option<bool>)| {
            let mut s = st.write();
            let Some(guid) = super::unit::resolve_unit(&s, &unite).map(|u| u.guid) else { return Ok(()) };
            let role = match role.to_ascii_uppercase().as_str() {
                "MAINTANK" => 0u8,
                "MAINASSIST" => 1u8,
                _ => return Ok(()),
            };
            s.intentions_sociales.push(IntentionSociale::Affectation { role, guid, actif });
            Ok(())
        })?)?;
    }
    let st = state.clone();
    g.set("GetPartyAssignment", lua.create_function(move |_, (role, unite, _exact): (String, String, Option<bool>)| {
        let s = st.read();
        let bit = match role.to_ascii_uppercase().as_str() {
            "MAINTANK" => 2u8,
            "MAINASSIST" => 4u8,
            _ => return Ok(false),
        };
        let Some(guid) = super::unit::resolve_unit(&s, &unite).map(|u| u.guid) else { return Ok(false) };
        if guid == s.player.guid {
            return Ok(s.drapeaux_locaux & bit != 0);
        }
        Ok(s.groupe.iter().position(|u| u.guid == guid).and_then(|i| s.groupe_drapeaux.get(i)).map(|d| d & bit != 0).unwrap_or(false))
    })?)?;
    // SetRaidTarget(unit, index) : index 1 a 8 pose la marque, 0 retire celle de l'unite.
    // Le serveur indexe de 0 a 7 et retire par le symbole avec une cible nulle.
    let st = state.clone();
    g.set("SetRaidTarget", lua.create_function(move |_, (unite, index): (String, Option<i64>)| {
        let mut s = st.write();
        let Some(guid) = super::unit::resolve_unit(&s, &unite).map(|u| u.guid) else { return Ok(()) };
        match index.unwrap_or(0) {
            1..=8 => {
                let i = index.unwrap_or(0) as u8;
                s.intentions_sociales.push(IntentionSociale::MarqueDeRaid { symbole: i - 1, guid });
            }
            _ => {
                if let Some(i) = s.marques_de_raid.get(&guid).copied() {
                    s.intentions_sociales.push(IntentionSociale::MarqueDeRaid { symbole: i - 1, guid: 0 });
                }
            }
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("GetRaidTargetIndex", lua.create_function(move |_, unite: String| {
        let s = st.read();
        Ok(super::unit::resolve_unit(&s, &unite).and_then(|u| s.marques_de_raid.get(&u.guid).copied()))
    })?)?;
    // TSK-999 : UninviteUnit(nom, motif) -- avec un motif, l'exclusion passe par le GUID.
    let st = state.clone();
    g.set("UninviteUnit", lua.create_function(move |_, (nom, motif): (Option<String>, Option<String>)| {
        if let Some(n) = nom.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()) {
            let intention = match motif.map(|m| m.trim().to_string()).filter(|m| !m.is_empty()) {
                Some(motif) => IntentionSociale::ExclureAvecMotif { nom: n, motif },
                None => IntentionSociale::ExclureGroupe(n),
            };
            st.write().intentions_sociales.push(intention);
        }
        Ok(())
    })?)?;
    // TSK-999 : LeaveParty() sans groupe forme annule l'invitation que l'on a lancee.
    let st = state.clone();
    g.set("LeaveParty", lua.create_function(move |_, _: LuaMultiValue| {
        let mut s = st.write();
        let intention = if s.groupe.is_empty() { IntentionSociale::AnnulerInvitation } else { IntentionSociale::QuitterGroupe };
        s.intentions_sociales.push(intention);
        Ok(())
    })?)?;
    // TSK-1000 : requetes restantes -- joueur absent en champ de bataille, sauvegarde de raid
    // prolongee, or retirable au coffre, metier abandonne, mode de reference des vols.
    let st = state.clone();
    g.set("ReportPlayerIsPVPAFK", lua.create_function(move |_, unite: String| {
        let mut s = st.write();
        if let Some(guid) = super::unit::resolve_unit(&s, &unite).map(|u| u.guid).filter(|g| *g != 0 && *g != s.player.guid) {
            s.intentions_requete.push(IntentionRequete::SignalerAbsent(guid));
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("SetSavedInstanceExtend", lua.create_function(move |_, (i, prolonger): (usize, bool)| {
        let mut s = st.write();
        if let Some(v) = i.checked_sub(1).and_then(|i| s.verrous_de_raid.get(i)).filter(|v| v.raid).cloned() {
            s.intentions_requete.push(IntentionRequete::ProlongerSauvegarde { carte: v.carte, difficulte: v.difficulte, prolonger });
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("GetGuildBankWithdrawMoney", lua.create_function(move |_, ()| Ok(st.read().retrait_restant_guilde))?)?;
    let st = state.clone();
    g.set("AbandonSkill", lua.create_function(move |_, id: u32| {
        if id != 0 {
            st.write().intentions_requete.push(IntentionRequete::Desapprendre(id));
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("SetTaxiBenchmarkMode", lua.create_function(move |_, actif: LuaValue| {
        let actif = match actif {
            LuaValue::Boolean(b) => b,
            LuaValue::Integer(i) => i != 0,
            LuaValue::Number(n) => n != 0.0,
            LuaValue::String(s) => s.to_str().map(|s| s != "0" && !s.is_empty()).unwrap_or(false),
            _ => false,
        };
        st.write().intentions_requete.push(IntentionRequete::ModeDeReference(actif));
        Ok(())
    })?)?;
    // TSK-999 : SwapRaidSubgroup(i, j) -- deux indices du roster, les membres echangent de sous-groupe.
    let st = state.clone();
    g.set("SwapRaidSubgroup", lua.create_function(move |_, (i, j): (usize, usize)| {
        let mut s = st.write();
        let nom_de = |s: &crate::state::LuaGameState, indice: usize| match indice {
            0 => None,
            1 => Some(s.player.name.clone()),
            k => s.groupe.get(k - 2).map(|u| u.name.clone()),
        };
        if let (Some(a), Some(b), true) = (nom_de(&s, i), nom_de(&s, j), super::unit::est_raid(&s)) {
            if a != b {
                s.intentions_sociales.push(IntentionSociale::EchangerSousGroupes(a, b));
            }
        }
        Ok(())
    })?)?;
    let sans_argument: [(&str, IntentionSociale); 3] = [
        ("AcceptGroup", IntentionSociale::AccepterGroupe),
        ("DeclineGroup", IntentionSociale::RefuserGroupe),
        ("RequestTimePlayed", IntentionSociale::TempsJoue),
    ];
    for (nom_api, intention) in sans_argument {
        let st = state.clone();
        g.set(nom_api, lua.create_function(move |_, _: LuaMultiValue| {
            st.write().intentions_sociales.push(intention.clone());
            Ok(())
        })?)?;
    }
    let st = state.clone();
    g.set("SetLootMethod", lua.create_function(move |_, (methode, maitre): (String, Option<String>)| {
        st.write().intentions_sociales.push(IntentionSociale::ModeButin { methode, maitre });
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("SetLootThreshold", lua.create_function(move |_, seuil: u32| {
        st.write().intentions_sociales.push(IntentionSociale::SeuilButin(seuil));
        Ok(())
    })?)?;
    // `RandomRoll(min, max)` : 1 a 100 par defaut, comme `/roll`.
    let st = state.clone();
    g.set("RandomRoll", lua.create_function(move |_, (min, max): (Option<u32>, Option<u32>)| {
        st.write().intentions_sociales.push(IntentionSociale::Jet { min: min.unwrap_or(1), max: max.unwrap_or(100) });
        Ok(())
    })?)?;
    // `/friend nom` ajoute ou retire selon que le nom est deja dans la liste.
    let st = state.clone();
    g.set("AddOrRemoveFriend", lua.create_function(move |_, (nom, _note): (String, Option<String>)| {
        let mut s = st.write();
        let nom = nom.trim().to_string();
        if nom.is_empty() {
            return Ok(());
        }
        let existant = s.amis.iter().find(|a| a.nom.eq_ignore_ascii_case(&nom)).map(|a| a.guid);
        s.intentions_sociales.push(match existant {
            Some(guid) => IntentionSociale::RetirerAmi(guid),
            None => IntentionSociale::AjouterAmi(nom),
        });
        Ok(())
    })?)?;
    // `/ignore nom` : retire le nom s'il est deja ignore, sinon l'ajoute.
    let st = state.clone();
    g.set("AddOrDelIgnore", lua.create_function(move |_, nom: String| {
        let mut s = st.write();
        let nom = nom.trim().to_string();
        if nom.is_empty() {
            return Ok(());
        }
        let existant = s.ignores.iter().find(|(_, x)| x.eq_ignore_ascii_case(&nom)).map(|(g, _)| *g);
        s.intentions_sociales.push(match existant {
            Some(guid) => IntentionSociale::RetirerIgnore(guid),
            None => IntentionSociale::AjouterIgnore(nom),
        });
        Ok(())
    })?)?;
    // Pas de Battle.net sur un serveur 3.3.5a : aucun nom n'y correspond.
    g.set("BNet_GetPresenceID", lua.create_function(|_, _: LuaMultiValue| Ok(LuaValue::Nil))?)?;
    // Le role de groupe (outil de donjons) : aucun en groupe simple.
    // 3.3.5a : trois booleens (tank, soigneur, degats), pas une chaine -- une
    // chaine est vraie en Lua et le cadre affichait un bouclier de tank.
    let st = state.clone();
    g.set("UnitGroupRolesAssigned", lua.create_function(move |_, unit: Option<String>| {
        let s = st.read();
        let unit = unit.unwrap_or_default().to_lowercase();
        let role = if unit == "player" {
            s.role_local
        } else {
            unit.strip_prefix("party")
                .and_then(|n| n.parse::<usize>().ok())
                .and_then(|i| s.groupe_roles.get(i.wrapping_sub(1)).copied())
                .unwrap_or(0)
        };
        Ok((role & 2 != 0, role & 4 != 0, role & 8 != 0))
    })?)?;
    // Couleur de selection d'une unite : blanc (aucune hostilite lue ici).
    g.set("UnitSelectionColor", lua.create_function(|_, _: LuaMultiValue| Ok((1.0f32, 1.0f32, 1.0f32, 1.0f32)))?)?;
    g.set("GetThreatStatusColor", lua.create_function(|_, _: LuaMultiValue| Ok((1.0f32, 1.0f32, 1.0f32)))?)?;
    g.set("ArenaEnemyBackground_SetOpacity", lua.create_function(|_, _: LuaMultiValue| Ok(()))?)?;
    // `/script` et `/run`.
    g.set("RunScript", lua.create_function(|lua, code: String| lua.load(&code).set_name("=RunScript").exec())?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::state::{AmiLua, IntentionSociale};
    use crate::LuaEngine;

    #[test]
    fn la_liste_d_amis_se_lit_et_les_gestes_partent_en_intentions() {
        let e = LuaEngine::new().unwrap();
        e.state.write().amis = vec![
            AmiLua { guid: 7, nom: "Locki".into(), niveau: 3, classe: "Warrior".into(), zone: "Elwynn Forest".into(), en_ligne: true, ..Default::default() },
            AmiLua { guid: 8, nom: "Travis".into(), ..Default::default() },
        ];
        let (total, en_ligne): (u32, u32) = e.lua.load("return GetNumFriends()").eval().unwrap();
        assert_eq!((total, en_ligne), (2, 1));
        let (nom, niveau, _, zone, connecte): (String, u32, String, String, bool) =
            e.lua.load("return GetFriendInfo(1)").eval().unwrap();
        assert_eq!((nom.as_str(), niveau, zone.as_str(), connecte), ("Locki", 3, "Elwynn Forest", true));

        e.lua.load("AddFriend('Clarice') RemoveFriend('Travis') SendWho('n-Locki')").exec().unwrap();
        assert_eq!(
            e.state.read().intentions_sociales,
            vec![
                IntentionSociale::AjouterAmi("Clarice".into()),
                IntentionSociale::RetirerAmi(8),
                IntentionSociale::Qui("n-Locki".into()),
            ]
        );
        assert!(e.state.read().amis.len() == 2, "rien ne change avant la reponse du serveur");
    }

    /// TSK-1001 : pierre d'ame, enchantement temporaire, glyphe retire, mascotte renvoyee, aura du familier.
    #[test]
    fn les_gestes_secondaires_partent_en_intentions() {
        use crate::state::{AuraLua, IntentionRequete as R, UnitData};
        let e = LuaEngine::new().unwrap();
        e.lua.load("UseSoulstone() DismissCompanion('CRITTER')").exec().unwrap();
        assert!(e.state.read().intentions_requete.is_empty(), "sans pierre d'ame ni mascotte, rien");
        let sans: Option<String> = e.lua.load("return HasSoulstone()").eval().unwrap();
        assert!(sans.is_none());
        {
            let mut s = e.state.write();
            s.self_res_spell = 3026;
            s.mascotte_guid = 0xF130_0000_0000_0042;
            s.pet = Some(UnitData { guid: 9, exists: true, auras: vec![AuraLua { spell_id: 136, nom: "Mend Pet".into(), ..Default::default() }], ..Default::default() });
        }
        let avec: Option<String> = e.lua.load("return HasSoulstone()").eval().unwrap();
        assert_eq!(avec.as_deref(), Some("Soulstone Resurrection"));
        e.lua.load("UseSoulstone() CancelItemTempEnchantment(16) RemoveGlyphFromSocket(2) DismissCompanion('CRITTER') CancelUnitBuff('pet', 1)").exec().unwrap();
        let s = e.state.read();
        assert_eq!(s.intentions_requete, vec![R::AutoResurrection, R::AnnulerEnchantementTemporaire(15), R::RetirerGlyphe(1), R::RenvoyerLaMascotte]);
        assert_eq!(s.auras_du_familier_a_annuler, vec![136]);
    }

    /// TSK-1000 : joueur absent signale, sauvegarde de raid prolongee, metier abandonne, mode de
    /// reference, annulation de deconnexion, or retirable au coffre.
    #[test]
    fn les_requetes_restantes_partent_en_intentions() {
        use crate::state::{IntentionRequete as R, UnitData, VerrouDeRaid};
        let e = LuaEngine::new().unwrap();
        {
            let mut s = e.state.write();
            s.player.guid = 1;
            s.groupe = vec![UnitData { guid: 5, name: "Toile".into(), exists: true, ..Default::default() }];
            s.verrous_de_raid = vec![VerrouDeRaid { carte: 533, difficulte: 1, raid: true, ..Default::default() }, VerrouDeRaid { carte: 36, raid: false, ..Default::default() }];
            s.retrait_restant_guilde = -1;
        }
        e.lua.load("ReportPlayerIsPVPAFK('party1') ReportPlayerIsPVPAFK('player') SetSavedInstanceExtend(1, true) SetSavedInstanceExtend(2, true) AbandonSkill(171) SetTaxiBenchmarkMode(1) CancelLogout()").exec().unwrap();
        assert_eq!(
            e.state.read().intentions_requete,
            vec![R::SignalerAbsent(5), R::ProlongerSauvegarde { carte: 533, difficulte: 1, prolonger: true }, R::Desapprendre(171), R::ModeDeReference(true), R::AnnulerDeconnexion]
        );
        let retrait: i32 = e.lua.load("return GetGuildBankWithdrawMoney()").eval().unwrap();
        assert_eq!(retrait, -1);
    }

    /// TSK-999 : exclusion avec motif, depart d'un groupe forme, echange de sous-groupes en raid.
    #[test]
    fn les_gestes_de_groupe_du_lot_2_partent_en_intentions() {
        use crate::state::UnitData;
        let e = LuaEngine::new().unwrap();
        {
            let mut s = e.state.write();
            s.player.name = "Moi".into();
            s.groupe = vec![UnitData { guid: 5, name: "Toile".into(), ..Default::default() }, UnitData { guid: 6, name: "Lutop".into(), ..Default::default() }];
            s.type_de_groupe = 2;
        }
        e.lua.load("UninviteUnit('Lutop', 'afk') LeaveParty() SwapRaidSubgroup(2, 3) SwapRaidSubgroup(2, 2)").exec().unwrap();
        assert_eq!(
            e.state.read().intentions_sociales,
            vec![
                IntentionSociale::ExclureAvecMotif { nom: "Lutop".into(), motif: "afk".into() },
                IntentionSociale::QuitterGroupe,
                IntentionSociale::EchangerSousGroupes("Toile".into(), "Lutop".into()),
            ]
        );
    }

    #[test]
    fn les_gestes_de_groupe_partent_en_intentions() {
        let e = LuaEngine::new().unwrap();
        e.lua
            .load("InviteUnit('Toile') UninviteUnit('Lutop') LeaveParty() SetLootMethod('master','Toile') SetLootThreshold(3) RandomRoll() RequestTimePlayed() AcceptGroup()")
            .exec()
            .unwrap();
        assert_eq!(
            e.state.read().intentions_sociales,
            vec![
                IntentionSociale::InviterGroupe("Toile".into()),
                IntentionSociale::ExclureGroupe("Lutop".into()),
                // TSK-999 : sans groupe forme, `LeaveParty` annule l'invitation lancee.
                IntentionSociale::AnnulerInvitation,
                IntentionSociale::ModeButin { methode: "master".into(), maitre: Some("Toile".into()) },
                IntentionSociale::SeuilButin(3),
                IntentionSociale::Jet { min: 1, max: 100 },
                IntentionSociale::TempsJoue,
                IntentionSociale::AccepterGroupe,
            ]
        );
    }

    #[test]
    fn battle_net_et_la_guilde_repondent_rien() {
        let e = LuaEngine::new().unwrap();
        let (bn, en_ligne, guilde, connecte): (u32, u32, bool, bool) =
            e.lua.load("local a, b = BNGetNumFriends() return a, b, IsInGuild(), BNConnected()").eval().unwrap();
        assert_eq!((bn, en_ligne, guilde, connecte), (0, 0, false, false));
        // TSK-939 : seul, le choix de difficulte se lit aussitot (le serveur ne le renvoie pas).
        let d: (i32, i32) = e.lua.load("SetDungeonDifficulty(2) SetRaidDifficulty(3) return GetDungeonDifficulty(), GetRaidDifficulty()").eval().unwrap();
        assert_eq!(d, (2, 3));
        // TSK-1205 : le menu « Chuchoter » l'appelle ; il doit exister et ne rien trouver.
        assert!(e.lua.load("return GetAutoCompletePresenceID('Qatestobjb')").eval::<Option<u32>>().unwrap().is_none());
    }
}

/// TSK-788 -- sauvegardes d'instance et difficulte. Le client n'invente ni identifiant de copie
/// ni echeance : tout vient de `SMSG_RAID_INSTANCE_INFO` et de `MSG_SET_*_DIFFICULTY`.
fn register_instances(lua: &Lua, g: &LuaTable, state: &Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let st = state.clone();
    g.set("RequestRaidInfo", lua.create_function(move |_, _: LuaMultiValue| {
        st.write().intentions_sociales.push(IntentionSociale::DemanderSauvegardes);
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("ResetInstances", lua.create_function(move |_, _: LuaMultiValue| {
        st.write().intentions_sociales.push(IntentionSociale::ReinitialiserInstances);
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("GetNumSavedInstances", lua.create_function(move |_, ()| Ok(st.read().verrous_de_raid.len() as i32))?)?;
    // GetSavedInstanceInfo(i) -> nom, id, reste, difficulte (de 1), verrouille, etendu, id haut, raid, joueurs max, nom de difficulte
    let st = state.clone();
    g.set("GetSavedInstanceInfo", lua.create_function(move |lua, i: i32| {
        let s = st.read();
        let Some(v) = usize::try_from(i - 1).ok().and_then(|i| s.verrous_de_raid.get(i)) else {
            return Ok(LuaMultiValue::new());
        };
        let reste = (v.fin - f64::from(s.current_time)).max(0.0).round() as i64;
        let (max, nom_diff) = match (v.raid, v.difficulte) {
            (false, 0) => (5, "Normal"),
            (false, _) => (5, "Heroique"),
            (true, 0) => (10, "10 joueurs"),
            (true, 1) => (25, "25 joueurs"),
            (true, 2) => (10, "10 joueurs (heroique)"),
            (true, _) => (25, "25 joueurs (heroique)"),
        };
        let nom = if v.nom.is_empty() { format!("Carte {}", v.carte) } else { v.nom.clone() };
        (
            nom,
            (v.instance & 0xFFFF_FFFF) as i64,
            reste,
            v.difficulte as i32 + 1,
            v.verrouille,
            v.etendu,
            (v.instance >> 32) as i64,
            v.raid,
            max,
            nom_diff.to_string(),
        )
            .into_lua_multi(lua)
    })?)?;
    let st = state.clone();
    g.set("GetDungeonDifficulty", lua.create_function(move |_, ()| Ok(st.read().difficulte_donjon as i32 + 1))?)?;
    // TSK-939 : proposition de verrou (StaticPopup `INSTANCE_LOCK` du FrameXML).
    let st = state.clone();
    g.set("RespondInstanceLock", lua.create_function(move |_, accepte: Option<bool>| {
        let mut s = st.write();
        s.verrou_propose = None;
        s.intentions_sociales.push(IntentionSociale::RepondreVerrou(accepte.unwrap_or(false)));
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("GetInstanceLockTimeRemaining", lua.create_function(move |_, ()| {
        let s = st.read();
        let maintenant = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
        Ok(s.verrou_propose.map(|(debut, delai_ms, _)| (f64::from(delai_ms) / 1000.0 - (maintenant - debut)).max(0.0)).unwrap_or(0.0))
    })?)?;
    // Sans `Achievement_Criteria` des rencontres, la liste des boss vaincus reste vide.
    g.set("GetInstanceLockTimeRemainingEncounter", lua.create_function(|_, _index: Option<i64>| Ok(LuaValue::Nil))?)?;
    // `CanShowResetInstances()` : chef de groupe (ou seul) et hors instance.
    let st = state.clone();
    g.set("CanShowResetInstances", lua.create_function(move |_, ()| {
        let s = st.read();
        let chef = s.groupe.is_empty() || s.chef_du_groupe == s.player.guid;
        Ok(chef && s.instance_courante.is_none())
    })?)?;
    let st = state.clone();
    g.set("GetRaidDifficulty", lua.create_function(move |_, ()| Ok(st.read().difficulte_raid as i32 + 1))?)?;
    // Le choix n'est pris en compte qu'a la reponse du serveur (chef, instance, delai de changement).
    let st = state.clone();
    // TSK-939 : seul, AzerothCore applique le choix sans rien renvoyer (`HandleSetDungeonDifficultyOpcode`) : la
    // valeur locale suit la demande. En groupe, ou dans un donjon, la reponse du serveur fait foi (et corrige).
    g.set("SetDungeonDifficulty", lua.create_function(move |_, n: u32| {
        if (1..=2).contains(&n) {
            let mut s = st.write();
            s.intentions_sociales.push(IntentionSociale::DifficulteDonjon(n - 1));
            if s.groupe.is_empty() {
                s.difficulte_donjon = (n - 1) as _;
            }
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("SetRaidDifficulty", lua.create_function(move |_, n: u32| {
        if (1..=4).contains(&n) {
            let mut s = st.write();
            s.intentions_sociales.push(IntentionSociale::DifficulteRaid(n - 1));
            if s.groupe.is_empty() {
                s.difficulte_raid = (n - 1) as _;
            }
        }
        Ok(())
    })?)?;
    Ok(())
}

#[cfg(test)]
mod tsk788_instances {
    use crate::state::{IntentionSociale as I, VerrouDeRaid};
    use crate::LuaEngine;

    #[test]
    fn les_sauvegardes_se_lisent_comme_le_client_d_origine() {
        let e = LuaEngine::new().unwrap();
        {
            let mut s = e.state.write();
            s.current_time = 100.0;
            s.verrous_de_raid = vec![VerrouDeRaid {
                carte: 533, nom: "Naxxramas".into(), instance: 0x0000_0001_0000_002A, difficulte: 1,
                verrouille: true, etendu: false, fin: 3700.0, raid: true,
            }];
        }
        assert_eq!(e.lua.load("return GetNumSavedInstances()").eval::<i32>().unwrap(), 1);
        let (nom, id, reste, diff, verrou, etendu, haut, raid, max, nom_diff): (String, i64, i64, i32, bool, bool, i64, bool, i32, String) =
            e.lua.load("return GetSavedInstanceInfo(1)").eval().unwrap();
        assert_eq!((nom.as_str(), id, reste, diff), ("Naxxramas", 42, 3600, 2));
        assert!(verrou && !etendu && raid);
        assert_eq!((haut, max, nom_diff.as_str()), (1, 25, "25 joueurs"));
        assert!(e.lua.load("return GetSavedInstanceInfo(2)").eval::<mlua::MultiValue>().unwrap().is_empty());
    }

    #[test]
    fn les_gestes_notent_une_intention_et_ne_changent_rien_en_local() {
        let e = LuaEngine::new().unwrap();
        // En groupe, le choix n'est pris qu'a la reponse du serveur (chef, instance, delai de changement).
        e.state.write().groupe = vec![Default::default()];
        e.lua.load("RequestRaidInfo(); ResetInstances(); SetDungeonDifficulty(2); SetRaidDifficulty(4); SetRaidDifficulty(9)").exec().unwrap();
        assert_eq!(
            std::mem::take(&mut e.state.write().intentions_sociales),
            vec![I::DemanderSauvegardes, I::ReinitialiserInstances, I::DifficulteDonjon(1), I::DifficulteRaid(3)]
        );
        assert_eq!(e.lua.load("return GetDungeonDifficulty() + GetRaidDifficulty()").eval::<i32>().unwrap(), 2);
        e.state.write().difficulte_raid = 3;
        assert_eq!(e.lua.load("return GetRaidDifficulty()").eval::<i32>().unwrap(), 4);
    }
}

/// Droits de rang (`GR_RIGHT_*` d'AzerothCore) lus par les fonctions `CanGuild...`.
mod droit {
    pub const INVITE: u32 = 0x10;
    pub const REMOVE: u32 = 0x20;
    pub const PROMOTE: u32 = 0x80;
    pub const DEMOTE: u32 = 0x100;
    pub const SETMOTD: u32 = 0x1000;
    pub const EPNOTE: u32 = 0x2000;
    pub const VIEWOFFNOTE: u32 = 0x4000;
    pub const EOFFNOTE: u32 = 0x8000;
    pub const MODIFY_INFO: u32 = 0x10000;
}

/// TSK-659 -- guilde. Tout vient du roster et des evenements du serveur : un joueur sans guilde
/// n'a ni droit, ni membre, ni nom. Aucun geste ne modifie l'etat local avant la reponse du serveur.
fn register_guilde(lua: &Lua, g: &LuaTable, state: &Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let droit_local = |s: &LuaGameState, bit: u32| {
        s.guilde.dans_guilde
            && s.guilde.rang_local.and_then(|r| s.guilde.rangs.get(r as usize)).is_some_and(|r| r.droits & bit != 0)
    };
    for (nom, bit) in [
        ("CanGuildInvite", droit::INVITE),
        ("CanGuildRemove", droit::REMOVE),
        ("CanGuildPromote", droit::PROMOTE),
        ("CanGuildDemote", droit::DEMOTE),
        ("CanEditMOTD", droit::SETMOTD),
        ("CanEditPublicNote", droit::EPNOTE),
        ("CanViewOfficerNote", droit::VIEWOFFNOTE),
        ("CanEditOfficerNote", droit::EOFFNOTE),
        ("CanEditGuildInfo", droit::MODIFY_INFO),
    ] {
        let st = state.clone();
        g.set(nom, lua.create_function(move |_, _: LuaMultiValue| Ok(droit_local(&st.read(), bit)))?)?;
    }
    let st = state.clone();
    g.set("IsInGuild", lua.create_function(move |_, _: LuaMultiValue| Ok(st.read().guilde.dans_guilde))?)?;
    let st = state.clone();
    g.set("IsGuildLeader", lua.create_function(move |_, _: LuaMultiValue| {
        let s = st.read();
        Ok(s.guilde.dans_guilde && s.guilde.rang_local == Some(0))
    })?)?;
    // GetGuildInfo("player") -> nom, rang, indice de rang ; nil pour toute autre unite (le serveur ne l'annonce pas).
    let st = state.clone();
    g.set("GetGuildInfo", lua.create_function(move |lua, unit: Option<String>| {
        let s = st.read();
        let gd = &s.guilde;
        if !gd.dans_guilde || !unit.as_deref().is_some_and(|u| u.eq_ignore_ascii_case("player")) {
            return Ok(LuaMultiValue::new());
        }
        let rang = gd.rang_local.unwrap_or(0);
        let nom_rang = gd.rangs.get(rang as usize).map(|r| r.nom.clone()).unwrap_or_default();
        (gd.nom.clone(), nom_rang, rang).into_lua_multi(lua)
    })?)?;
    let st = state.clone();
    g.set("GetNumGuildMembers", lua.create_function(move |_, _: LuaMultiValue| {
        let s = st.read();
        Ok((s.guilde.membres.len() as u32, s.guilde.membres.iter().filter(|m| m.en_ligne).count() as u32))
    })?)?;
    // GetGuildRosterInfo(i) : nom, rang, indice de rang, niveau, classe, zone, note, note d'officier, en ligne, statut, jeton.
    let st = state.clone();
    g.set("GetGuildRosterInfo", lua.create_function(move |lua, i: i32| {
        let s = st.read();
        let Some(m) = usize::try_from(i - 1).ok().and_then(|i| s.guilde.membres.get(i)) else {
            return Ok(LuaMultiValue::new());
        };
        let rang = s.guilde.rangs.get(m.rang as usize).map(|r| r.nom.clone()).unwrap_or_default();
        let statut = match m.statut {
            s if s & 2 != 0 => "<Absent>",
            s if s & 4 != 0 => "<Occupe>",
            _ => "",
        };
        (
            m.nom.clone(), rang, m.rang, m.niveau, m.classe.clone(), m.zone.clone(), m.note.clone(),
            m.note_officier.clone(), m.en_ligne, statut.to_string(), m.jeton_classe.clone(),
        )
            .into_lua_multi(lua)
    })?)?;
    // GetGuildRosterLastOnline(i) : annees, mois, jours, heures depuis la derniere connexion.
    let st = state.clone();
    g.set("GetGuildRosterLastOnline", lua.create_function(move |lua, i: i32| {
        let s = st.read();
        let Some(m) = usize::try_from(i - 1).ok().and_then(|i| s.guilde.membres.get(i)).filter(|m| !m.en_ligne) else {
            return Ok(LuaMultiValue::new());
        };
        let jours = m.jours_hors_ligne.max(0.0);
        let (annees, mois) = ((jours / 365.0) as u32, ((jours % 365.0) / 30.0) as u32);
        ((annees), (mois), ((jours % 365.0) % 30.0) as u32, (jours.fract() * 24.0) as u32).into_lua_multi(lua)
    })?)?;
    let st = state.clone();
    g.set("GetGuildRosterMOTD", lua.create_function(move |_, _: LuaMultiValue| Ok(st.read().guilde.motd.clone()))?)?;
    let st = state.clone();
    g.set("GetGuildInfoText", lua.create_function(move |_, _: LuaMultiValue| Ok(st.read().guilde.info.clone()))?)?;
    let st = state.clone();
    g.set("GuildControlGetNumRanks", lua.create_function(move |_, _: LuaMultiValue| Ok(st.read().guilde.rangs.len() as u32))?)?;
    let st = state.clone();
    g.set("GuildControlGetRankName", lua.create_function(move |_, i: i32| {
        let s = st.read();
        Ok(usize::try_from(i - 1).ok().and_then(|i| s.guilde.rangs.get(i)).map(|r| r.nom.clone()))
    })?)?;
    let st = state.clone();
    g.set("GetGuildRosterSelection", lua.create_function(move |_, _: LuaMultiValue| Ok(st.read().guilde.selection))?)?;
    let st = state.clone();
    g.set("SetGuildRosterSelection", lua.create_function(move |_, i: i32| {
        st.write().guilde.selection = i;
        Ok(())
    })?)?;
    // TSK-686 -- charte : titre, signataires et vendeur viennent du serveur.
    // GetPetitionInfo() : type, titre, texte, signatures max, proprietaire, est proprietaire, signatures requises.
    let st = state.clone();
    g.set("GetPetitionInfo", lua.create_function(move |lua, _: LuaMultiValue| {
        let s = st.read();
        let c = &s.guilde.charte;
        if !c.ouverte {
            return Ok(LuaMultiValue::new());
        }
        let moi = c.proprietaire.eq_ignore_ascii_case(&s.player.name);
        ("guild".to_string(), c.titre.clone(), String::new(), c.maximum, c.proprietaire.clone(), moi, c.requises).into_lua_multi(lua)
    })?)?;
    let st = state.clone();
    g.set("GetNumPetitionNames", lua.create_function(move |_, _: LuaMultiValue| Ok(st.read().guilde.charte.signataires.len() as u32))?)?;
    let st = state.clone();
    g.set("GetPetitionNameInfo", lua.create_function(move |_, i: i32| {
        let s = st.read();
        Ok(usize::try_from(i - 1).ok().and_then(|i| s.guilde.charte.signataires.get(i)).cloned())
    })?)?;
    // On ne signe pas sa propre charte (le serveur le refuse aussi, code 3) ni celle d'une charte non ouverte.
    let st = state.clone();
    g.set("CanSignPetition", lua.create_function(move |_, _: LuaMultiValue| {
        let s = st.read();
        let c = &s.guilde.charte;
        Ok(c.ouverte && !c.proprietaire.eq_ignore_ascii_case(&s.player.name) && !c.signataires.iter().any(|n| n.eq_ignore_ascii_case(&s.player.name)))
    })?)?;
    let st = state.clone();
    g.set("GetNumPetitionItems", lua.create_function(move |_, _: LuaMultiValue| Ok(u32::from(st.read().guilde.charte.vendeur.is_some())))?)?;
    // GetPetitionItemInfo(1) : nom, icone, prix, objet, signatures requises.
    let st = state.clone();
    g.set("GetPetitionItemInfo", lua.create_function(move |lua, i: i32| {
        let s = st.read();
        let Some((_, prix)) = s.guilde.charte.vendeur.filter(|_| i == 1) else { return Ok(LuaMultiValue::new()) };
        ("Charte de guilde".to_string(), "Interface\\Icons\\INV_Misc_Note_01".to_string(), prix, 5863u32, s.guilde.charte.requises).into_lua_multi(lua)
    })?)?;
    let st = state.clone();
    g.set("BuyGuildCharter", lua.create_function(move |_, nom: String| {
        let nom = nom.trim().to_string();
        if !nom.is_empty() {
            st.write().intentions_guilde.push(IntentionGuilde::AcheterCharte(nom));
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("OfferPetition", lua.create_function(move |_, nom: Option<String>| {
        let mut s = st.write();
        let cible = nom.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| s.target.as_ref().map(|t| t.name.clone()).unwrap_or_default());
        if !cible.is_empty() {
            s.intentions_guilde.push(IntentionGuilde::ProposerCharte(cible));
        }
        Ok(())
    })?)?;
    // TSK-996 : renommer ou refuser la charte.
    let st = state.clone();
    g.set("RenamePetition", lua.create_function(move |_, nom: String| {
        if !nom.trim().is_empty() {
            st.write().intentions_guilde.push(IntentionGuilde::RenommerCharte(nom));
        }
        Ok(())
    })?)?;
    for (nom, intention) in [("SignPetition", IntentionGuilde::SignerCharte), ("TurnInGuildCharter", IntentionGuilde::RendreCharte), ("ClosePetition", IntentionGuilde::FermerCharte), ("DeclinePetition", IntentionGuilde::RefuserCharte)] {
        let st = state.clone();
        g.set(nom, lua.create_function(move |_, _: LuaMultiValue| {
            st.write().intentions_guilde.push(intention.clone());
            Ok(())
        })?)?;
    }
    // TSK-545 -- objets du coffre. Les indices de la 3.3.5a partent de 1 ; le serveur compte de 0.
    // Le serveur reste seul juge (droits de rang, retraits du jour, sac plein).
    let st = state.clone();
    g.set("AutoStoreGuildBankItem", lua.create_function(move |_, (onglet, case): (u8, u8)| {
        if onglet >= 1 && case >= 1 {
            st.write().intentions_guilde.push(IntentionGuilde::CoffreVersSac { onglet: onglet - 1, emplacement: case - 1, nombre: 0 });
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("MoveGuildBankItem", lua.create_function(move |_, (de_onglet, de_case, onglet, case, nombre): (u8, u8, u8, u8, Option<i32>)| {
        if de_onglet >= 1 && de_case >= 1 && onglet >= 1 && case >= 1 {
            st.write().intentions_guilde.push(IntentionGuilde::CoffreDeplacer {
                de_onglet: de_onglet - 1, de_emplacement: de_case - 1, onglet: onglet - 1, emplacement: case - 1, nombre: nombre.unwrap_or(0),
            });
        }
        Ok(())
    })?)?;
    // Gestes : ils partent vers le serveur, rien ne change ici avant sa reponse.
    #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
    let sans_argument: [(&str, fn() -> IntentionGuilde); 6] = [
        ("GuildRoster", || IntentionGuilde::Roster),
        ("GuildInfo", || IntentionGuilde::Info),
        ("AcceptGuild", || IntentionGuilde::Accepter),
        ("DeclineGuild", || IntentionGuilde::Refuser),
        ("GuildLeave", || IntentionGuilde::Quitter),
        ("GuildDisband", || IntentionGuilde::Dissoudre),
    ];
    for (nom, intention) in sans_argument {
        let st = state.clone();
        g.set(nom, lua.create_function(move |_, _: LuaMultiValue| {
            st.write().intentions_guilde.push(intention());
            Ok(())
        })?)?;
    }
    #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
    let avec_nom: [(&str, fn(String) -> IntentionGuilde); 8] = [
        ("GuildInvite", IntentionGuilde::Inviter),
        ("GuildUninvite", IntentionGuilde::Exclure),
        ("GuildPromote", IntentionGuilde::Promouvoir),
        ("GuildDemote", IntentionGuilde::Retrograder),
        ("GuildSetLeader", IntentionGuilde::Chef),
        ("GuildSetMOTD", IntentionGuilde::Motd),
        ("SetGuildInfoText", IntentionGuilde::TexteInfo),
        ("GuildMOTD", IntentionGuilde::Motd),
    ];
    for (nom, intention) in avec_nom {
        let st = state.clone();
        g.set(nom, lua.create_function(move |_, texte: Option<String>| {
            if let Some(t) = texte.map(|t| t.trim().to_string()).filter(|t| !t.is_empty() || nom.ends_with("MOTD") || nom == "SetGuildInfoText") {
                st.write().intentions_guilde.push(intention(t));
            }
            Ok(())
        })?)?;
    }
    for (nom, officier) in [("GuildRosterSetPublicNote", false), ("GuildRosterSetOfficerNote", true)] {
        let st = state.clone();
        g.set(nom, lua.create_function(move |_, (i, note): (i32, String)| {
            let mut s = st.write();
            let Some(m) = usize::try_from(i - 1).ok().and_then(|i| s.guilde.membres.get(i)).map(|m| m.nom.clone()) else {
                return Ok(());
            };
            s.intentions_guilde.push(if officier {
                IntentionGuilde::NoteOfficier { nom: m, note }
            } else {
                IntentionGuilde::NotePublique { nom: m, note }
            });
            Ok(())
        })?)?;
    }
    register_journaux_et_rangs(lua, g, state)?;
    register_contenu_cata(lua, g, state)?;
    Ok(())
}

/// Annees, mois, jours et heures ecoules, comme le client les rend pour un journal.
fn age(depuis_s: u32) -> (u32, u32, u32, u32) {
    let heures = depuis_s / 3600;
    (heures / (24 * 30 * 12), heures / (24 * 30) % 12, heures / 24 % 30, heures % 24)
}

/// TSK-1346 : demandes et lecture brute du contenu de guilde Cata (actualites, recompenses, defis). L'API du client
/// 4.4 (`GetGuildNewsInfo`, `GetGuildRewardInfo`...) est ecrite en Lua dans `c_club_guilde.lua`, qui y ajoute noms
/// d'objets et de hauts faits.
fn register_contenu_cata(lua: &Lua, g: &LuaTable, state: &Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    for (nom, intention) in [("QueryGuildNews", IntentionGuilde::Actualites), ("RequestGuildRewards", IntentionGuilde::Recompenses), ("RequestGuildChallengeInfo", IntentionGuilde::Defis)] {
        let st = state.clone();
        g.set(nom, lua.create_function(move |_, _: LuaMultiValue| {
            st.write().intentions_guilde.push(intention.clone());
            Ok(())
        })?)?;
    }
    let st = state.clone();
    g.set("__guilde_nombres", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok((s.guilde.actualites.len() as u32, s.guilde.recompenses.len() as u32, s.guilde.defis.len() as u32))
    })?)?;
    // (genre, epinglee, qui, donnee 1, donnee 2, jour de semaine, jour, mois, annee, id)
    let st = state.clone();
    g.set("__guilde_actualite", lua.create_function(move |lua, i: i32| {
        let s = st.read();
        let Some(a) = usize::try_from(i - 1).ok().and_then(|i| s.guilde.actualites.get(i)) else { return Ok(LuaMultiValue::new()) };
        (a.genre, a.epinglee, a.qui.clone(), a.donnees[0], a.donnees[1], a.jour_semaine, a.jour, a.mois, a.annee, a.id).into_lua_multi(lua)
    })?)?;
    // (objet, haut fait, reputation minimale, cout, autorisee pour la race donnee de 1)
    let st = state.clone();
    g.set("__guilde_recompense", lua.create_function(move |lua, (i, race): (i32, Option<u32>)| {
        let s = st.read();
        let Some(&(objet, haut_fait, races, rep, cout)) = usize::try_from(i - 1).ok().and_then(|i| s.guilde.recompenses.get(i)) else {
            return Ok(LuaMultiValue::new());
        };
        // Masque nul (base `guild_rewards` de TrinityCore) : toutes les races.
        let permise = races == 0 || race.and_then(|r| r.checked_sub(1)).filter(|r| *r < 64).is_none_or(|r| races & (1 << r) != 0);
        (objet, haut_fait, rep, cout, permise).into_lua_multi(lua)
    })?)?;
    // (nom, icone, qualite) d'un objet cite, s'il est deja decrit
    let st = state.clone();
    g.set("__guilde_objet", lua.create_function(move |lua, id: u32| {
        let s = st.read();
        let Some((nom, icone, qualite)) = s.guilde.objets_cites.get(&id) else { return Ok(LuaMultiValue::new()) };
        (nom.clone(), icone.clone(), *qualite).into_lua_multi(lua)
    })?)?;
    // (fait, requis, or au niveau maximal, or) du defi `i` (type de 0)
    let st = state.clone();
    g.set("__guilde_defi", lua.create_function(move |lua, i: i32| {
        let s = st.read();
        let Some(&(fait, requis, or_max, or)) = usize::try_from(i).ok().and_then(|i| s.guilde.defis.get(i)) else { return Ok(LuaMultiValue::new()) };
        (fait, requis, or_max, or).into_lua_multi(lua)
    })?)?;
    Ok(())
}

/// TSK-984 lot S : journaux (evenements, coffre), droits du joueur et edition des rangs (`GuildControlPopupFrame`).
fn register_journaux_et_rangs(lua: &Lua, g: &LuaTable, state: &Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let st = state.clone();
    g.set("QueryGuildEventLog", lua.create_function(move |_, _: LuaMultiValue| {
        st.write().intentions_guilde.push(IntentionGuilde::JournalDEvenements);
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("GetNumGuildEvents", lua.create_function(move |_, _: LuaMultiValue| Ok(st.read().guilde.journal_d_evenements.len() as u32))?)?;
    // GetGuildEventInfo(i) : type, joueur 1, joueur 2, rang, annees, mois, jours, heures.
    let st = state.clone();
    g.set("GetGuildEventInfo", lua.create_function(move |lua, i: i32| {
        let s = st.read();
        let Some(e) = usize::try_from(i - 1).ok().and_then(|i| s.guilde.journal_d_evenements.get(i)) else {
            return Ok(LuaMultiValue::new());
        };
        let (a, m, j, h) = age(e.depuis_s);
        (e.genre.clone(), e.joueur1.clone(), e.joueur2.clone(), e.rang as u32 + 1, a, m, j, h).into_lua_multi(lua)
    })?)?;
    // Le journal du coffre : l'onglet `MAX_GUILDBANK_TABS + 1` (7) est celui de l'or.
    let st = state.clone();
    g.set("QueryGuildBankLog", lua.create_function(move |_, onglet: i32| {
        if let Ok(o) = u8::try_from(onglet - 1) {
            st.write().intentions_guilde.push(IntentionGuilde::JournalDeBanque(o));
        }
        Ok(())
    })?)?;
    let journal = |s: &LuaGameState, onglet: i32| -> Vec<crate::state::TransactionGuildeLua> {
        s.guilde.journaux_de_banque.iter().find(|(o, _)| i32::from(*o) + 1 == onglet).map(|(_, l)| l.clone()).unwrap_or_default()
    };
    let st = state.clone();
    g.set("GetNumGuildBankTransactions", lua.create_function(move |_, onglet: i32| Ok(journal(&st.read(), onglet).len() as u32))?)?;
    // GetGuildBankTransaction(onglet, i) : type, nom, lien d'objet, nombre, onglet 1, onglet 2, annees, mois, jours, heures.
    let st = state.clone();
    g.set("GetGuildBankTransaction", lua.create_function(move |lua, (onglet, i): (i32, i32)| {
        let s = st.read();
        let lignes = journal(&s, onglet);
        let Some(t) = usize::try_from(i - 1).ok().and_then(|i| lignes.get(i)) else {
            return Ok(LuaMultiValue::new());
        };
        let (a, m, j, h) = age(t.depuis_s);
        // Pas de cache d'objets ici : le lien est l'entree brute, que `GetItemInfo` sait lire.
        let lien = format!("item:{}", t.objet);
        (t.genre.clone(), t.joueur.clone(), lien, t.nombre, t.onglet1 as u32 + 1, t.onglet2 as u32 + 1, a, m, j, h).into_lua_multi(lua)
    })?)?;
    let st = state.clone();
    g.set("GetNumGuildBankMoneyTransactions", lua.create_function(move |_, _: LuaMultiValue| Ok(journal(&st.read(), 7).len() as u32))?)?;
    // GetGuildBankMoneyTransaction(i) : type, nom, montant, annees, mois, jours, heures.
    let st = state.clone();
    g.set("GetGuildBankMoneyTransaction", lua.create_function(move |lua, i: i32| {
        let s = st.read();
        let lignes = journal(&s, 7);
        let Some(t) = usize::try_from(i - 1).ok().and_then(|i| lignes.get(i)) else {
            return Ok(LuaMultiValue::new());
        };
        let (a, m, j, h) = age(t.depuis_s);
        (t.genre.clone(), t.joueur.clone(), t.argent, a, m, j, h).into_lua_multi(lua)
    })?)?;
    // Droits du joueur : plafond de retrait et droits par onglet (voir, deposer, modifier le texte, retraits restants).
    let st = state.clone();
    g.set("GetGuildBankWithdrawLimit", lua.create_function(move |_, _: LuaMultiValue| {
        let s = st.read();
        Ok(if s.guilde.rang_edite > 0 { s.guilde.retrait_edite } else { s.guilde.permissions.as_ref().map_or(0, |p| p.retrait_or) })
    })?)?;
    let st = state.clone();
    g.set("SetGuildBankWithdrawLimit", lua.create_function(move |_, n: u32| {
        st.write().guilde.retrait_edite = n;
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("GetGuildBankTabPermissions", lua.create_function(move |lua, onglet: i32| {
        let s = st.read();
        let Some((droits, retraits)) = usize::try_from(onglet - 1).ok().and_then(|i| s.guilde.permissions.as_ref()?.onglets.get(i).copied()) else {
            return (false, false, false, 0u32).into_lua_multi(lua);
        };
        (droits & 0x01 != 0, droits & 0x02 != 0, droits & 0x04 != 0, retraits).into_lua_multi(lua)
    })?)?;
    // Edition d'un rang : GuildControlSetRank(i) le choisit, les drapeaux se lisent et se posent, GuildControlSaveRank(nom) envoie.
    let st = state.clone();
    g.set("GuildControlSetRank", lua.create_function(move |_, i: i32| {
        let mut s = st.write();
        s.guilde.rang_edite = i;
        s.guilde.droits_edites = usize::try_from(i - 1).ok().and_then(|i| s.guilde.rangs.get(i)).map_or(0, |r| r.droits);
        s.guilde.retrait_edite = s.guilde.permissions.as_ref().map_or(0, |p| p.retrait_or);
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("GuildControlGetRankFlags", lua.create_function(move |lua, _: LuaMultiValue| {
        let droits = st.read().guilde.droits_edites;
        LuaMultiValue::from_vec((0..32).map(|b| LuaValue::Boolean(droits & (1 << b) != 0)).collect()).into_lua_multi(lua)
    })?)?;
    let st = state.clone();
    g.set("GuildControlSetRankFlag", lua.create_function(move |_, (i, actif): (i32, bool)| {
        if let Ok(b) = u32::try_from(i - 1).map(|b| b.min(31)) {
            let mut s = st.write();
            if actif {
                s.guilde.droits_edites |= 1 << b;
            } else {
                s.guilde.droits_edites &= !(1 << b);
            }
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("GuildControlSaveRank", lua.create_function(move |_, nom: String| {
        let mut s = st.write();
        if let Ok(id) = u32::try_from(s.guilde.rang_edite - 1) {
            let (droits, retrait_or) = (s.guilde.droits_edites, s.guilde.retrait_edite);
            s.intentions_guilde.push(IntentionGuilde::DefinirRang { id, droits, nom, retrait_or });
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("GuildControlAddRank", lua.create_function(move |_, nom: String| {
        st.write().intentions_guilde.push(IntentionGuilde::AjouterRang(nom));
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("GuildControlDelRank", lua.create_function(move |_, _: Option<String>| {
        st.write().intentions_guilde.push(IntentionGuilde::SupprimerRang);
        Ok(())
    })?)?;
    Ok(())
}

#[cfg(test)]
mod tsk659_guilde {
    use crate::state::{GuildeLua, IntentionGuilde as I, MembreGuildeLua, RangGuildeLua};
    use crate::LuaEngine;

    fn guilde() -> LuaEngine {
        let e = LuaEngine::new().unwrap();
        e.state.write().guilde = GuildeLua {
            dans_guilde: true,
            nom: "Les Gardiens".into(),
            motd: "Bienvenue".into(),
            rangs: vec![
                RangGuildeLua { nom: "Maitre".into(), droits: 0x1DF1FF },
                RangGuildeLua { nom: "Membre".into(), droits: 0x41 },
            ],
            rang_local: Some(1),
            membres: vec![
                MembreGuildeLua { nom: "Toile".into(), rang: 0, niveau: 80, classe: "Chevalier de la mort".into(), jeton_classe: "DEATHKNIGHT".into(), zone: "Dalaran".into(), note: "chef".into(), en_ligne: true, ..Default::default() },
                MembreGuildeLua { nom: "Moi".into(), rang: 1, niveau: 80, en_ligne: true, ..Default::default() },
                MembreGuildeLua { nom: "Lutop".into(), rang: 1, niveau: 70, jours_hors_ligne: 35.5, ..Default::default() },
            ],
            ..Default::default()
        };
        e
    }

    #[test]
    fn tsk1346_contenu_de_guilde_cata() {
        let e = guilde();
        {
            let mut s = e.state.write();
            s.guilde.actualites = vec![crate::state::ActualiteGuildeLua { id: 4, genre: 3, epinglee: true, qui: "Toile".into(), donnees: [2589, 0], jour_semaine: 4, jour: 24, mois: 10, annee: 2026 }];
            // Recompense reservee aux races 1 et 3 (masque 0b101).
            s.guilde.recompenses = vec![(62287, 4912, 0b101, 5, 30000), (65274, 0, 0, 4, 1000)];
            s.guilde.defis = vec![(0, 0, 0, 0), (2, 7, 250, 125)];
        }
        e.lua.load("QueryGuildNews() RequestGuildRewards() RequestGuildChallengeInfo()").exec().unwrap();
        assert_eq!(e.state.read().intentions_guilde, vec![crate::state::IntentionGuilde::Actualites, crate::state::IntentionGuilde::Recompenses, crate::state::IntentionGuilde::Defis]);
        let (na, nr, nd): (u32, u32, u32) = e.lua.load("return __guilde_nombres()").eval().unwrap();
        assert_eq!((na, nr, nd), (1, 2, 2));
        assert!(e.lua.load("return (select(5, __guilde_recompense(2, 2)))").eval::<bool>().unwrap(), "masque nul : toutes les races");
        let (genre, epinglee, qui, d1, _d2, js, j, m, a, id): (i32, bool, String, i32, i32, u32, u32, u32, u32, i32) = e.lua.load("return __guilde_actualite(1)").eval().unwrap();
        assert_eq!((genre, epinglee, qui.as_str(), d1, js, j, m, a, id), (3, true, "Toile", 2589, 4, 24, 10, 2026, 4));
        let (objet, hf, rep, cout, humain, nain): (u32, u32, i32, u64, bool, bool) = e.lua.load("local a = {__guilde_recompense(1, 1)} return a[1], a[2], a[3], a[4], a[5], (select(5, __guilde_recompense(1, 2)))").eval().unwrap();
        assert_eq!((objet, hf, rep, cout, humain, nain), (62287, 4912, 5, 30000, true, false));
        let (fait, requis): (i32, i32) = e.lua.load("return __guilde_defi(1)").eval().unwrap();
        assert_eq!((fait, requis), (2, 7));
        assert!(e.lua.load("return __guilde_actualite(2) == nil and __guilde_defi(9) == nil and __guilde_objet(1) == nil").eval::<bool>().unwrap());
        e.state.write().guilde.objets_cites.insert(62287, ("Tabard".into(), "Interface\\Icons\\INV_Tabard".into(), 3));
        let (nom, qualite): (String, u32) = e.lua.load("local n, _, q = __guilde_objet(62287) return n, q").eval().unwrap();
        assert_eq!((nom.as_str(), qualite), ("Tabard", 3));
    }

    #[test]
    fn sans_guilde_aucun_droit_ni_membre() {
        let e = LuaEngine::new().unwrap();
        let (en, droit, n, info): (bool, bool, u32, bool) = e
            .lua
            .load("return IsInGuild(), CanGuildInvite(), GetNumGuildMembers(), GetGuildInfo('player') ~= nil")
            .eval()
            .unwrap();
        assert!(!en && !droit && n == 0 && !info);
    }

    #[test]
    fn le_roster_et_les_droits_viennent_du_serveur() {
        let e = guilde();
        let (nom, rang, idx, niveau, classe, zone, note, _off, en_ligne, _st, jeton): (String, String, i32, u32, String, String, String, String, bool, String, String) =
            e.lua.load("return GetGuildRosterInfo(1)").eval().unwrap();
        assert_eq!((nom.as_str(), rang.as_str(), idx, niveau), ("Toile", "Maitre", 0, 80));
        assert_eq!((classe.as_str(), zone.as_str(), note.as_str(), en_ligne, jeton.as_str()), ("Chevalier de la mort", "Dalaran", "chef", true, "DEATHKNIGHT"));
        let (total, en_ligne_n): (u32, u32) = e.lua.load("return GetNumGuildMembers()").eval().unwrap();
        assert_eq!((total, en_ligne_n), (3, 2));
        let (g, r, i): (String, String, i32) = e.lua.load("return GetGuildInfo('player')").eval().unwrap();
        assert_eq!((g.as_str(), r.as_str(), i), ("Les Gardiens", "Membre", 1));
        // Rang "Membre" : droits 0x41 = ecouter et parler, rien d'autre.
        let droits: (bool, bool, bool, bool) = e.lua.load("return CanGuildInvite(), CanEditMOTD(), CanViewOfficerNote(), IsGuildLeader()").eval().unwrap();
        assert_eq!(droits, (false, false, false, false));
        e.state.write().guilde.rang_local = Some(0);
        let droits: (bool, bool, bool) = e.lua.load("return CanGuildInvite(), CanEditMOTD(), IsGuildLeader()").eval().unwrap();
        assert_eq!(droits, (true, true, true));
        let (annees, mois, jours): (u32, u32, u32) = e.lua.load("local a,b,c = GetGuildRosterLastOnline(3) return a,b,c").eval().unwrap();
        assert_eq!((annees, mois, jours), (0, 1, 5));
        assert!(e.lua.load("return GetGuildRosterLastOnline(1)").eval::<mlua::MultiValue>().unwrap().is_empty(), "en ligne : pas de derniere connexion");
        assert_eq!(e.lua.load("return GuildControlGetRankName(2)").eval::<String>().unwrap(), "Membre");
    }

    #[test]
    fn les_journaux_et_l_edition_des_rangs_passent_par_l_etat() {
        use crate::state::{EvenementDeGuildeLua, IntentionGuilde, IntentionSociale, PermissionsGuildeLua, TransactionGuildeLua};
        let e = guilde();
        {
            let mut s = e.state.write();
            s.guilde.permissions = Some(PermissionsGuildeLua { rang: 1, droits: 0x41, retrait_or: 5000, onglets_achetes: 1, onglets: vec![(0x03, 10)] });
            s.guilde.journal_d_evenements = vec![EvenementDeGuildeLua { genre: "promote".into(), joueur1: "Toile".into(), joueur2: "Moi".into(), rang: 1, depuis_s: 90_000 }];
            s.guilde.journaux_de_banque = vec![
                (0, vec![TransactionGuildeLua { genre: "deposit".into(), joueur: "Toile".into(), objet: 2589, nombre: 5, depuis_s: 3600, ..Default::default() }]),
                (6, vec![TransactionGuildeLua { genre: "withdraw".into(), joueur: "Moi".into(), argent: 1234, ..Default::default() }]),
            ];
        }
        e.lua.load("QueryGuildEventLog() QueryGuildBankLog(1) QueryGuildBankLog(7)").exec().unwrap();
        assert_eq!(e.state.read().intentions_guilde, vec![IntentionGuilde::JournalDEvenements, IntentionGuilde::JournalDeBanque(0), IntentionGuilde::JournalDeBanque(6)]);
        let (genre, p1, p2, rang, a, m, j, h): (String, String, String, u32, u32, u32, u32, u32) = e.lua.load("return GetGuildEventInfo(1)").eval().unwrap();
        assert_eq!((genre.as_str(), p1.as_str(), p2.as_str(), rang, a, m, j, h), ("promote", "Toile", "Moi", 2, 0, 0, 1, 1));
        assert_eq!(e.lua.load("return GetNumGuildEvents()").eval::<u32>().unwrap(), 1);
        let (genre, nom, lien, n, o1): (String, String, String, u32, u32) = e.lua.load("return GetGuildBankTransaction(1, 1)").eval().unwrap();
        assert_eq!((genre.as_str(), nom.as_str(), lien.as_str(), n, o1), ("deposit", "Toile", "item:2589", 5, 1));
        let (genre, nom, argent): (String, String, u32) = e.lua.load("return GetGuildBankMoneyTransaction(1)").eval().unwrap();
        assert_eq!((genre.as_str(), nom.as_str(), argent), ("withdraw", "Moi", 1234));
        assert_eq!(e.lua.load("return GetNumGuildBankMoneyTransactions()").eval::<u32>().unwrap(), 1);
        let (voir, deposer, texte, retraits): (bool, bool, bool, u32) = e.lua.load("return GetGuildBankTabPermissions(1)").eval().unwrap();
        assert_eq!((voir, deposer, texte, retraits), (true, true, false, 10));
        assert_eq!(e.lua.load("return GetGuildBankWithdrawLimit()").eval::<u32>().unwrap(), 5000);
        // Edition du rang 2 : drapeau 1 (ecouter) actif, on pose le 7 (inviter), on enregistre.
        e.state.write().intentions_guilde.clear();
        e.lua.load("GuildControlSetRank(2) GuildControlSetRankFlag(7, true) SetGuildBankWithdrawLimit(100) GuildControlSaveRank('Veteran')").exec().unwrap();
        let (f1, f7): (bool, bool) = e.lua.load("local f = {GuildControlGetRankFlags()} return f[1], f[7]").eval().unwrap();
        assert!(f1 && f7);
        e.lua.load("GuildControlAddRank('Recrue') GuildControlDelRank()").exec().unwrap();
        assert_eq!(
            e.state.read().intentions_guilde,
            vec![
                IntentionGuilde::DefinirRang { id: 1, droits: 0x41 | 0x40, nom: "Veteran".into(), retrait_or: 100 },
                IntentionGuilde::AjouterRang("Recrue".into()),
                IntentionGuilde::SupprimerRang,
            ]
        );
        e.lua.load("SendWhois(' Aldric ')").exec().unwrap();
        assert!(e.state.read().intentions_sociales.contains(&IntentionSociale::Whois("Aldric".into())));
    }

    #[test]
    fn la_charte_vient_du_serveur_et_les_gestes_partent() {
        let e = guilde();
        assert!(e.lua.load("return GetPetitionInfo()").eval::<mlua::MultiValue>().unwrap().is_empty());
        assert!(!e.lua.load("return CanSignPetition()").eval::<bool>().unwrap());
        {
            let mut s = e.state.write();
            s.player.name = "Moi".into();
            s.guilde.charte = crate::state::CharteLua {
                ouverte: true, guid: 100, proprietaire: "Toile".into(), titre: "Les Gardiens".into(), requises: 9, maximum: 9,
                signataires: vec!["Lutop".into()], ..Default::default()
            };
        }
        let (tp, titre, _t, max, prop, est_moi, requises): (String, String, String, u32, String, bool, u32) =
            e.lua.load("return GetPetitionInfo()").eval().unwrap();
        assert_eq!((tp.as_str(), titre.as_str(), max, prop.as_str(), est_moi, requises), ("guild", "Les Gardiens", 9, "Toile", false, 9));
        assert_eq!(e.lua.load("return GetNumPetitionNames(), GetPetitionNameInfo(1)").eval::<(u32, String)>().unwrap(), (1, "Lutop".to_string()));
        assert!(e.lua.load("return CanSignPetition()").eval::<bool>().unwrap());
        e.lua.load("SignPetition(); BuyGuildCharter('  '); BuyGuildCharter('Les Gardiens'); OfferPetition('Lutop'); TurnInGuildCharter(); ClosePetition()").exec().unwrap();
        assert_eq!(
            std::mem::take(&mut e.state.write().intentions_guilde),
            vec![I::SignerCharte, I::AcheterCharte("Les Gardiens".into()), I::ProposerCharte("Lutop".into()), I::RendreCharte, I::FermerCharte]
        );
    }

    #[test]
    fn les_gestes_d_objet_du_coffre_comptent_de_zero_pour_le_serveur() {
        let e = guilde();
        e.lua.load("AutoStoreGuildBankItem(2, 5); AutoStoreGuildBankItem(0, 1); MoveGuildBankItem(1, 1, 3, 4, 2)").exec().unwrap();
        assert_eq!(
            std::mem::take(&mut e.state.write().intentions_guilde),
            vec![
                I::CoffreVersSac { onglet: 1, emplacement: 4, nombre: 0 },
                I::CoffreDeplacer { de_onglet: 0, de_emplacement: 0, onglet: 2, emplacement: 3, nombre: 2 },
            ]
        );
    }

    #[test]
    fn les_gestes_notent_une_intention_sans_toucher_l_etat() {
        let e = guilde();
        e.lua
            .load("GuildInvite('Nouveau'); GuildPromote('Lutop'); GuildSetMOTD('Salut'); GuildRosterSetPublicNote(3, 'tank'); GuildRoster(); AcceptGuild(); GuildInvite('  ')")
            .exec()
            .unwrap();
        assert_eq!(
            std::mem::take(&mut e.state.write().intentions_guilde),
            vec![
                I::Inviter("Nouveau".into()),
                I::Promouvoir("Lutop".into()),
                I::Motd("Salut".into()),
                I::NotePublique { nom: "Lutop".into(), note: "tank".into() },
                I::Roster,
                I::Accepter,
            ]
        );
        assert_eq!(e.state.read().guilde.membres.len(), 3);
    }

    #[test]
    fn la_note_d_un_ami_part_et_s_affiche_des_l_envoi() {
        let e = crate::LuaEngine::new().unwrap();
        e.state.write().amis = vec![crate::state::AmiLua { guid: 9, nom: "Abel".into(), ..Default::default() }];
        e.lua.load("SetFriendNotes('abel', 'tank'); SetFriendNotes(5, 'x'); SetFriendNotes('Inconnu', 'y')").exec().unwrap();
        assert_eq!(std::mem::take(&mut e.state.write().intentions_sociales), vec![crate::state::IntentionSociale::NoteAmi(9, "tank".into())]);
        assert_eq!(e.state.read().amis[0].note, "tank");
        let note: String = e.lua.load("local _, _, _, _, _, _, n = GetFriendInfo(1) return n").eval().unwrap();
        assert_eq!(note, "tank");
    }
}
