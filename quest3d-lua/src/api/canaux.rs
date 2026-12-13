//! TSK-950 -- API des canaux de discussion (`ChannelFrame`, `ChatFrame`) et des emotes (`DoEmote`).
//!
//! L'etat (`canaux`) ne contient que ce que le serveur a confirme (`SMSG_CHANNEL_NOTIFY`
//! `YOU_JOINED` / `YOU_LEFT`, listes) ; les demandes partent en `intentions_canal`.

use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::state::{IntentionCanal, LuaGameState};

/// Drapeaux de membre (`MEMBER_FLAG_*` d'AzerothCore).
const MEMBRE_PROPRIETAIRE: u8 = 0x01;
const MEMBRE_MODERATEUR: u8 = 0x02;
const MEMBRE_MUET: u8 = 0x08;

/// Indice 1-base et canal designe par un numero ou un nom.
fn canal_de(s: &LuaGameState, cle: &LuaValue) -> Option<(usize, usize)> {
    let index = match cle {
        LuaValue::Integer(i) => Some(*i as usize),
        LuaValue::Number(n) => Some(*n as usize),
        LuaValue::String(texte) => {
            let t = texte.to_str().ok()?.to_string();
            t.parse::<usize>().ok().or_else(|| s.canaux.iter().position(|c| c.nom.eq_ignore_ascii_case(&t) || c.nom.split(" - ").next().is_some_and(|n| n.eq_ignore_ascii_case(&t))).map(|p| p + 1))
        }
        _ => None,
    }?;
    (index >= 1 && index <= s.canaux.len()).then_some((index, index - 1))
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let globals = lua.globals();

    // GetChannelList() -> id1, nom1, desactive1, ...
    let st = state.clone();
    globals.set(
        "GetChannelList",
        lua.create_function(move |lua, ()| {
            let s = st.read();
            let mut v = Vec::new();
            for (i, c) in s.canaux.iter().enumerate() {
                v.push(LuaValue::Integer(i as mlua::Integer + 1));
                v.push(LuaValue::String(lua.create_string(&c.nom)?));
                v.push(LuaValue::Boolean(false));
            }
            Ok(LuaMultiValue::from_vec(v))
        })?,
    )?;

    // GetChannelName(numero ou nom) -> numero, nom, instance
    let st = state.clone();
    globals.set(
        "GetChannelName",
        lua.create_function(move |lua, cle: LuaValue| {
            let s = st.read();
            match canal_de(&s, &cle) {
                Some((n, i)) => Ok(LuaMultiValue::from_vec(vec![LuaValue::Integer(n as mlua::Integer), LuaValue::String(lua.create_string(&s.canaux[i].nom)?), LuaValue::Integer(0)])),
                None => Ok(LuaMultiValue::from_vec(vec![LuaValue::Integer(0), LuaValue::Nil, LuaValue::Integer(0)])),
            }
        })?,
    )?;

    for nom_fn in ["JoinChannelByName", "JoinPermanentChannel", "JoinTemporaryChannel"] {
        let st = state.clone();
        globals.set(
            nom_fn,
            lua.create_function(move |lua, (nom, mot_de_passe, _cadre, _voix): (String, Option<String>, Option<LuaValue>, Option<LuaValue>)| {
                if nom.trim().is_empty() {
                    return Ok(LuaMultiValue::from_vec(vec![LuaValue::Integer(0), LuaValue::Nil]));
                }
                st.write().intentions_canal.push(IntentionCanal::Rejoindre { nom: nom.clone(), mot_de_passe: mot_de_passe.unwrap_or_default() });
                Ok(LuaMultiValue::from_vec(vec![LuaValue::Integer(0), LuaValue::String(lua.create_string(&nom)?)]))
            })?,
        )?;
    }

    // Ordres a un seul nom de canal.
    #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
    let simples: [(&str, fn(String) -> IntentionCanal); 6] = [
        ("LeaveChannelByName", IntentionCanal::Quitter),
        ("ListChannelByName", IntentionCanal::Lister),
        ("DisplayChannelOwner", IntentionCanal::Proprietaire),
        ("ChannelToggleAnnouncements", IntentionCanal::Annonces),
        ("ChannelModerate", IntentionCanal::Moderer),
        ("ChannelSilenceAll", IntentionCanal::Moderer),
    ];
    for (nom_fn, fabrique) in simples {
        let st = state.clone();
        globals.set(
            nom_fn,
            lua.create_function(move |_, canal: LuaValue| {
                let nom = match &canal {
                    LuaValue::String(t) => t.to_str()?.to_string(),
                    autre => {
                        let s = st.read();
                        canal_de(&s, autre).map(|(_, i)| s.canaux[i].nom.clone()).unwrap_or_default()
                    }
                };
                if !nom.is_empty() {
                    st.write().intentions_canal.push(fabrique(nom));
                }
                Ok(())
            })?,
        )?;
    }

    // Ordres canal + joueur.
    #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
    let doubles: [(&str, fn(String, String) -> IntentionCanal); 10] = [
        ("ChannelInvite", |canal, joueur| IntentionCanal::Inviter { canal, joueur }),
        ("ChannelKick", |canal, joueur| IntentionCanal::Expulser { canal, joueur }),
        ("ChannelBan", |canal, joueur| IntentionCanal::Bannir { canal, joueur }),
        ("ChannelUnban", |canal, joueur| IntentionCanal::Debannir { canal, joueur }),
        ("ChannelMute", |canal, joueur| IntentionCanal::Muet { canal, joueur }),
        ("ChannelUnmute", |canal, joueur| IntentionCanal::NonMuet { canal, joueur }),
        ("ChannelModerator", |canal, joueur| IntentionCanal::Moderateur { canal, joueur }),
        ("ChannelUnmoderator", |canal, joueur| IntentionCanal::Demoderateur { canal, joueur }),
        ("SetChannelOwner", |canal, joueur| IntentionCanal::DefinirProprietaire { canal, joueur }),
        ("SetChannelPassword", |canal, mot_de_passe| IntentionCanal::MotDePasse { canal, mot_de_passe }),
    ];
    for (nom_fn, fabrique) in doubles {
        let st = state.clone();
        globals.set(
            nom_fn,
            lua.create_function(move |_, (canal, joueur): (LuaValue, Option<String>)| {
                let nom = match &canal {
                    LuaValue::String(t) => t.to_str()?.to_string(),
                    autre => {
                        let s = st.read();
                        canal_de(&s, autre).map(|(_, i)| s.canaux[i].nom.clone()).unwrap_or_default()
                    }
                };
                if !nom.is_empty() {
                    st.write().intentions_canal.push(fabrique(nom, joueur.unwrap_or_default()));
                }
                Ok(())
            })?,
        )?;
    }

    // EnumerateServerChannels() -> noms des canaux du serveur (`ChatChannels.dbc`).
    let st = state.clone();
    globals.set(
        "EnumerateServerChannels",
        lua.create_function(move |lua, ()| {
            let s = st.read();
            let mut v = Vec::new();
            for (_, nom) in &s.canaux_du_serveur {
                v.push(LuaValue::String(lua.create_string(nom)?));
            }
            Ok(LuaMultiValue::from_vec(v))
        })?,
    )?;

    // Fenetre des canaux : une ligne par canal rejoint.
    let st = state.clone();
    globals.set("GetNumDisplayChannels", lua.create_function(move |_, ()| Ok(st.read().canaux.len() as u32))?)?;
    let st = state.clone();
    globals.set(
        "GetChannelDisplayInfo",
        lua.create_function(move |lua, index: usize| {
            let s = st.read();
            let Some(c) = s.canaux.get(index.wrapping_sub(1)) else { return Ok(LuaMultiValue::new()) };
            let categorie = if c.id != 0 { "CHANNEL_CATEGORY_WORLD" } else { "CHANNEL_CATEGORY_CUSTOM" };
            let nombre = if c.nombre != 0 { c.nombre } else { c.membres.len() as u32 };
            Ok(LuaMultiValue::from_vec(vec![
                LuaValue::String(lua.create_string(&c.nom)?),
                LuaValue::Boolean(false),
                LuaValue::Boolean(false),
                LuaValue::Integer(index as mlua::Integer),
                LuaValue::Integer((nombre) as mlua::Integer),
                LuaValue::Boolean(true),
                LuaValue::String(lua.create_string(categorie)?),
                LuaValue::Boolean(false),
                LuaValue::Boolean(false),
            ]))
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "GetChannelRosterInfo",
        lua.create_function(move |lua, (canal, index): (usize, usize)| {
            let s = st.read();
            let Some((guid_ignore, nom, drapeaux)) = s.canaux.get(canal.wrapping_sub(1)).and_then(|c| c.membres.get(index.wrapping_sub(1))) else { return Ok(LuaMultiValue::new()) };
            let _ = guid_ignore;
            Ok(LuaMultiValue::from_vec(vec![
                LuaValue::String(lua.create_string(nom)?),
                LuaValue::Boolean(drapeaux & MEMBRE_PROPRIETAIRE != 0),
                LuaValue::Boolean(drapeaux & MEMBRE_MODERATEUR != 0),
                LuaValue::Boolean(drapeaux & MEMBRE_MUET != 0),
                LuaValue::Boolean(false),
                LuaValue::Boolean(false),
            ]))
        })?,
    )?;
    let st = state.clone();
    // TSK-1000 : le canal selectionne dans `ChannelFrame` a son roster affiche et surveille
    // (`CMSG_CHANNEL_DISPLAY_LIST`, `CMSG_SET_CHANNEL_WATCH`) ; `ClearChannelWatch()` cesse ;
    // `DeclineChannelInvite(nom)` refuse une invitation.
    globals.set("SetSelectedDisplayChannel", lua.create_function(move |_, id: u32| {
        let mut s = st.write();
        s.canal_selectionne = id;
        if let Some(nom) = s.canaux.iter().find(|c| c.id == id).map(|c| c.nom.clone()).filter(|n| !n.is_empty()) {
            s.intentions_requete.push(crate::state::IntentionRequete::AfficherCanal(nom.clone()));
            s.intentions_requete.push(crate::state::IntentionRequete::SurveillerCanal(nom));
        }
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("ClearChannelWatch", lua.create_function(move |_, ()| {
        let mut s = st.write();
        let selectionne = s.canal_selectionne;
        if let Some(nom) = s.canaux.iter().find(|c| c.id == selectionne).map(|c| c.nom.clone()).filter(|n| !n.is_empty()) {
            s.intentions_requete.push(crate::state::IntentionRequete::CesserDeSurveiller(nom));
        }
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("DeclineChannelInvite", lua.create_function(move |_, nom: Option<String>| {
        if let Some(nom) = nom.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()) {
            st.write().intentions_requete.push(crate::state::IntentionRequete::RefuserInvitationDeCanal(nom));
        }
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("GetSelectedDisplayChannel", lua.create_function(move |_, ()| Ok(st.read().canal_selectionne))?)?;
    for nom_fn in ["ChannelList_SetSelectedDisplayChannel", "ChannelRoster_ToggleDisplay", "AddChatWindowChannel", "RemoveChatWindowChannel"] {
        globals.set(nom_fn, lua.create_function(|_, _a: LuaMultiValue| Ok(()))?)?;
    }

    // GetChatWindowChannels(index) -> nom1, zone1, ... : la premiere fenetre montre tous les canaux.
    let st = state.clone();
    globals.set(
        "GetChatWindowChannels",
        lua.create_function(move |lua, index: Option<u32>| {
            if index.unwrap_or(1) != 1 {
                return Ok(LuaMultiValue::new());
            }
            let s = st.read();
            let mut v = Vec::new();
            for c in &s.canaux {
                v.push(LuaValue::String(lua.create_string(&c.nom)?));
                v.push(LuaValue::Integer(0));
            }
            Ok(LuaMultiValue::from_vec(v))
        })?,
    )?;

    // DoEmote(jeton, unite) : `/wave`, menus d'emotes. L'hote resout le jeton (`EmotesText.dbc`) et la cible.
    let st = state.clone();
    globals.set(
        "DoEmote",
        lua.create_function(move |_, (jeton, unite): (String, Option<String>)| {
            st.write().intentions_emote.push((jeton.to_ascii_uppercase(), unite.unwrap_or_default()));
            Ok(())
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::CanalLua;

    /// TSK-1000 : le canal selectionne est affiche et surveille, `ClearChannelWatch` cesse,
    /// `DeclineChannelInvite` refuse.
    #[test]
    fn le_canal_selectionne_est_surveille() {
        use crate::state::{CanalLua, IntentionRequete as R};
        let e = crate::LuaEngine::new().unwrap();
        e.state.write().canaux = vec![CanalLua { id: 1, nom: "General - Elwynn Forest".into(), ..Default::default() }];
        e.lua.load("SetSelectedDisplayChannel(1) ClearChannelWatch() SetSelectedDisplayChannel(9) DeclineChannelInvite('Secret')").exec().unwrap();
        assert_eq!(
            e.state.read().intentions_requete,
            vec![R::AfficherCanal("General - Elwynn Forest".into()), R::SurveillerCanal("General - Elwynn Forest".into()), R::CesserDeSurveiller("General - Elwynn Forest".into()), R::RefuserInvitationDeCanal("Secret".into())]
        );
    }

    #[test]
    fn un_canal_se_designe_par_numero_ou_par_nom() {
        let mut s = LuaGameState::default();
        s.canaux.push(CanalLua { id: 1, nom: "General - Elwynn".into(), ..Default::default() });
        s.canaux.push(CanalLua { id: 0, nom: "Amis".into(), ..Default::default() });
        assert_eq!(canal_de(&s, &LuaValue::Integer(2)), Some((2, 1)));
        let lua = Lua::new();
        assert_eq!(canal_de(&s, &LuaValue::String(lua.create_string("general").unwrap())), Some((1, 0)));
        assert_eq!(canal_de(&s, &LuaValue::String(lua.create_string("amis").unwrap())), Some((2, 1)));
        assert_eq!(canal_de(&s, &LuaValue::Integer(3)), None);
    }
}
