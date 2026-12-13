//! TSK-601 / TSK-584 -- ce que le menu contextuel d'une unite demande au client
//!
//! `UIDropDownMenu_Initialize` appelle sa fonction d'initialisation **des le
//! chargement**, comme dans le client (`UIDropDownMenu.lua:69`). Monter
//! `PlayerFrame` ou `TargetFrame` construit donc aussitot leur menu, et
//! `UnitPopup_ShowMenu` interroge une quarantaine de globales pour decider
//! quelles entrees afficher ou griser. Chaque absente interrompait l'`OnLoad`
//! du cadre.
//!
//! **Uniquement des interrogations ici, aucune action.** Les entrees du menu
//! qui agissent (`InviteUnit`, `StartDuel`, `PetDismiss`, `SetLootMethod`…) ne
//! sont pas appelees au montage : les boucher ferait croire a un menu
//! fonctionnel alors que rien ne partirait au serveur. Elles restent absentes,
//! et leur manque se verra au clic, la ou il doit se voir.
//!
//! Les reponses decrivent ce que ce client est reellement : un joueur solo,
//! sans groupe ni raid, sans guilde ni equipe d'arene, sans canal vocal, sans
//! Battle.net, hors instance et hors vehicule.

use std::sync::Arc;
use parking_lot::RwLock;
use mlua::prelude::*;
use crate::state::LuaGameState;

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let globals = lua.globals();

    // Sans groupe : aucune fonction de chef, aucune assignation, aucun raid.
    for nom in [
        "UnitIsRaidOfficer",
        "UnitPlayerOrPetInRaid",
        "UnitIsInMyGuild",
        "IsGuildLeader",
    ] {
        globals.set(nom, lua.create_function(|_, _: LuaMultiValue| Ok(false))?)?;
    }

    // Sans canal vocal ni moderation de canal.
    for nom in [
        "IsVoiceChatEnabled",
        "IsMuted",
        "IsSilenced",
        "UnitIsSilenced",
        "IsDisplayChannelModerator",
        "IsDisplayChannelOwner",
    ] {
        globals.set(nom, lua.create_function(|_, _: LuaMultiValue| Ok(false))?)?;
    }
    // Aucune session vocale ouverte : le menu de la minicarte le demande au
    // chargement (`VoiceChat.xml.lua`).
    globals.set("GetNumVoiceSessions", lua.create_function(|_, ()| Ok(0i32))?)?;
    // Sans session, il n'y a pas de session courante a designer.
    globals.set("GetVoiceCurrentSessionID", lua.create_function(|_, ()| Ok(LuaValue::Nil))?)?;

    // `GetVoiceStatus` rend nil quand l'unite n'est sur aucun canal.
    globals.set("GetVoiceStatus", lua.create_function(|_, _: LuaMultiValue| Ok(LuaValue::Nil))?)?;

    // Sans Battle.net, sans parrainage, sans plainte.
    for nom in [
        "BNFeaturesEnabledAndConnected",
        "CanCooperateWithToon",
        "IsReferAFriendLinked",
        "CanGrantLevel",
        "CanSummonFriend",
        "CanChangePlayerDifficulty",
        "HasLFGRestrictions",
        "InCombatLockdown",
        "PlayerIsPVPInactive",
    ] {
        globals.set(nom, lua.create_function(|_, _: LuaMultiValue| Ok(false))?)?;
    }
    globals.set("BNGetFriendInfoByID", lua.create_function(|_, _: LuaMultiValue| Ok(LuaValue::Nil))?)?;
    // TSK-1000 : plainte pour pourriel sur une ligne de chat d'un autre joueur (`CMSG_COMPLAIN`).
    let st = state.clone();
    globals.set("CanComplainChat", lua.create_function(move |_, ligne: Option<u32>| {
        let s = st.read();
        Ok(ligne.and_then(|l| s.lignes_de_chat.iter().find(|x| x.id == l)).is_some_and(|x| x.auteur != 0 && x.auteur != s.player.guid && (x.auteur >> 48) == 0))
    })?)?;
    let st = state.clone();
    globals.set("ComplainChat", lua.create_function(move |_, ligne: Option<u32>| {
        let mut s = st.write();
        let Some(x) = ligne.and_then(|l| s.lignes_de_chat.iter().find(|x| x.id == l)).cloned() else { return Ok(()) };
        if x.auteur == 0 || x.auteur == s.player.guid {
            return Ok(());
        }
        let secondes = (f64::from(s.current_time) - x.heure).max(0.0) as u32;
        s.intentions_requete.push(crate::state::IntentionRequete::PlainteDeChat { auteur: x.auteur, genre: x.genre as u32, secondes, texte: x.texte });
        Ok(())
    })?)?;

    // Le joueur garde le controle de son personnage : ni charme, ni possession.
    globals.set("HasFullControl", lua.create_function(|_, ()| Ok(true))?)?;

    // Le rappel d'ami n'a jamais ete lance : pas de recharge en cours.
    globals.set("GetSummonFriendCooldown", lua.create_function(|_, ()| Ok((0.0f32, 0.0f32)))?)?;

    // Pas de marqueur de raid (la ligne de roster vient de `unit.rs`, TSK-787). Les equipes d'arene
    // sont reelles depuis TSK-954 (`api/pvp.rs`), la guilde depuis TSK-659 (`api/social.rs`).
    globals.set("GetRaidTargetIndex", lua.create_function(|_, _: LuaMultiValue| Ok(LuaValue::Nil))?)?;

    // Aucune fenetre de discussion dediee a une unite.
    globals.set("FCFManager_GetNumDedicatedFrames", lua.create_function(|_, _: LuaMultiValue| Ok(0i32))?)?;

    // La portee d'interaction n'est pas encore calculee : le client ne promet
    // pas qu'on puisse echanger ou inspecter a distance.
    globals.set("CheckInteractDistance", lua.create_function(|_, _: LuaMultiValue| Ok(false))?)?;

    // `UnitIsDeadOrGhost` : mort ou fantome (TSK-1143).
    let st = state.clone();
    globals.set("UnitIsGhost", lua.create_function(move |_, unit: String| Ok(crate::api::unit::unite_est_un_fantome(&st.read(), &unit)))?)?;
    let st = state.clone();
    globals.set(
        "UnitIsDeadOrGhost",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            Ok(crate::api::unit::unite_est_morte(&s, &unit))
        })?,
    )?;

    // Un seul royaume : toute unite vue vient du meme serveur.
    globals.set("UnitIsSameServer", lua.create_function(|_, _: LuaMultiValue| Ok(true))?)?;

    // `SecondsToTime` met en mots une duree ; le menu s'en sert pour la
    // recharge du rappel d'ami. Forme abregee du client, sans localisation.
    globals.set(
        "SecondsToTime",
        lua.create_function(|_, (secondes, _abrege): (f64, Option<bool>)| {
            let s = secondes.max(0.0) as u64;
            Ok(if s >= 3600 {
                format!("{} h {} min", s / 3600, (s % 3600) / 60)
            } else if s >= 60 {
                format!("{} min", s / 60)
            } else {
                format!("{s} s")
            })
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests_tsk1000 {
    /// Une ligne de chat d'un autre joueur se signale ; la sienne et une ligne inconnue, non.
    #[test]
    fn la_plainte_sur_une_ligne_de_chat() {
        use crate::state::{IntentionRequete as R, LigneDeChat};
        let e = crate::LuaEngine::new().unwrap();
        {
            let mut s = e.state.write();
            s.player.guid = 1;
            s.current_time = 100.0;
            s.lignes_de_chat = vec![LigneDeChat { id: 7, auteur: 9, genre: 1, texte: "wts gold".into(), heure: 40.0 }, LigneDeChat { id: 8, auteur: 1, genre: 1, texte: "moi".into(), heure: 50.0 }];
        }
        let (a, b, c): (bool, bool, bool) = e.lua.load("return CanComplainChat(7), CanComplainChat(8), CanComplainChat(99)").eval().unwrap();
        assert!(a && !b && !c);
        e.lua.load("ComplainChat(7) ComplainChat(8)").exec().unwrap();
        assert_eq!(e.state.read().intentions_requete, vec![R::PlainteDeChat { auteur: 9, genre: 1, secondes: 60, texte: "wts gold".into() }]);
    }
}
