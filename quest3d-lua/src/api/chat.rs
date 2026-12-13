//! Bindings de l'API Blizzard Chat* (SendChatMessage, DEFAULT_CHAT_FRAME, print)

use std::sync::Arc;
use parking_lot::RwLock;
use mlua::prelude::*;
use crate::state::LuaGameState;

/// Types de discussion du client 3.3.5a, dans l'ordre de l'enumeration native.
///
/// Cette liste vit cote client (ici, Quest3D) et non dans le FrameXML : le
/// `ChatTypeInfo` de `ChatFrame.lua` la recopie dans le meme ordre puis demande
/// son indice a chaque entree par `GetChatTypeIndex`. Les deux doivent rester
/// alignes -- c'est ce que verifie `les_indices_suivent_l_ordre_du_framexml`.
const TYPES_DE_DISCUSSION: [&str; 73] = [
    "SYSTEM", "SAY", "PARTY", "RAID", "GUILD", "OFFICER", "YELL", "WHISPER",
    "WHISPER_INFORM", "REPLY", "EMOTE", "TEXT_EMOTE", "MONSTER_SAY", "MONSTER_PARTY",
    "MONSTER_YELL", "MONSTER_WHISPER", "MONSTER_EMOTE", "CHANNEL", "CHANNEL_JOIN",
    "CHANNEL_LEAVE", "CHANNEL_LIST", "CHANNEL_NOTICE", "CHANNEL_NOTICE_USER",
    "TARGETICONS", "AFK", "DND", "IGNORED", "SKILL", "LOOT", "MONEY", "OPENING",
    "TRADESKILLS", "PET_INFO", "COMBAT_MISC_INFO", "COMBAT_XP_GAIN", "COMBAT_HONOR_GAIN",
    "COMBAT_FACTION_CHANGE", "BG_SYSTEM_NEUTRAL", "BG_SYSTEM_ALLIANCE", "BG_SYSTEM_HORDE",
    "RAID_LEADER", "RAID_WARNING", "RAID_BOSS_WHISPER", "RAID_BOSS_EMOTE", "FILTERED",
    "BATTLEGROUND", "BATTLEGROUND_LEADER", "RESTRICTED", "CHANNEL1", "CHANNEL2",
    "CHANNEL3", "CHANNEL4", "CHANNEL5", "CHANNEL6", "CHANNEL7", "CHANNEL8", "CHANNEL9",
    "CHANNEL10", "ACHIEVEMENT", "GUILD_ACHIEVEMENT", "PARTY_LEADER", "BN_WHISPER",
    "BN_WHISPER_INFORM", "BN_CONVERSATION", "BN_CONVERSATION_NOTICE",
    "BN_CONVERSATION_LIST", "BN_ALERT", "BN_BROADCAST", "BN_BROADCAST_INFORM",
    "BN_INLINE_TOAST_ALERT", "BN_INLINE_TOAST_BROADCAST",
    "BN_INLINE_TOAST_BROADCAST_INFORM", "BN_INLINE_TOAST_CONVERSATION"
];

/// TSK-721 : langues d'un personnage 3.3.5a (`Languages.dbc`), celle de la faction d'abord :
/// commun 7 ou orc 1, puis la langue de la race (nain 6, darnassien 2, gnome 13, draenei 35,
/// bas-parler 33, taurahe 3, troll 14, thalassien 10). Race inconnue : l'Alliance.
pub fn langues_de_la_race(race_id: u8) -> &'static [u32] {
    match race_id {
        2 => &[1],
        3 => &[7, 6],
        4 => &[7, 2],
        5 => &[1, 33],
        6 => &[1, 3],
        7 => &[7, 13],
        8 => &[1, 14],
        10 => &[1, 10],
        11 => &[7, 35],
        _ => &[7],
    }
}

/// TSK-721 : nom d'une langue tel que le client de la locale l'affiche (`Languages.dbc`,
/// colonne du nom). frFR et enUS ; les autres locales prennent l'anglais.
pub fn nom_de_langue(id: u32, locale: &str) -> &'static str {
    let fr = locale.eq_ignore_ascii_case("frFR");
    match (id, fr) {
        (1, true) => "Orc",
        (1, false) => "Orcish",
        (2, true) => "Darnassien",
        (2, false) => "Darnassian",
        (3, _) => "Taurahe",
        (6, true) => "Nain",
        (6, false) => "Dwarvish",
        (7, true) => "Commun",
        (7, false) => "Common",
        (10, true) => "Thalassien",
        (10, false) => "Thalassian",
        (13, true) => "Gnome",
        (13, false) => "Gnomish",
        (14, _) => "Troll",
        (33, true) => "Bas-parler",
        (33, false) => "Gutterspeak",
        (35, true) => "Draeneï",
        (35, false) => "Draenei",
        (_, true) => "Commun",
        (_, false) => "Common",
    }
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let globals = lua.globals();

    // SendChatMessage(msg, [chatType], [language], [channel])
    let st = state.clone();
    globals.set(
        "SendChatMessage",
        lua.create_function(move |_, (msg, chat_type, _lang, channel): (String, Option<String>, Option<String>, Option<String>)| {
            let mut s = st.write();
            let c_type = chat_type.unwrap_or_else(|| "SAY".into());
            let target = channel.unwrap_or_default();
            s.pending_chat_messages.push((msg, format!("{c_type}:{target}")));
            Ok(())
        })?,
    )?;

    // Table globale DEFAULT_CHAT_FRAME avec méthode AddMessage
    let chat_frame = lua.create_table()?;
    let st = state.clone();
    chat_frame.set(
        "AddMessage",
        lua.create_function(move |_, (_this, msg, r, g, b): (LuaValue, String, Option<f32>, Option<f32>, Option<f32>)| {
            let mut s = st.write();
            let _color = (r.unwrap_or(1.0), g.unwrap_or(1.0), b.unwrap_or(1.0));
            s.chat_messages.push(("SYSTEM".into(), "System".into(), msg));
            Ok(())
        })?,
    )?;
    globals.set("DEFAULT_CHAT_FRAME", chat_frame)?;

    // print(...) -> redirige vers DEFAULT_CHAT_FRAME:AddMessage
    globals.set(
        "print",
        lua.create_function(|lua, args: LuaMultiValue| {
            let mut parts = Vec::new();
            for arg in args {
                match arg {
                    LuaValue::String(s) => parts.push(s.to_str()?.to_string()),
                    LuaValue::Integer(i) => parts.push(i.to_string()),
                    LuaValue::Number(n) => parts.push(n.to_string()),
                    LuaValue::Boolean(b) => parts.push(b.to_string()),
                    LuaValue::Nil => parts.push("nil".to_string()),
                    _ => parts.push(format!("<{}>", arg.type_name())),
                }
            }
            let text = parts.join(" ");
            let default_frame: LuaTable = lua.globals().get("DEFAULT_CHAT_FRAME")?;
            let add_msg: LuaFunction = default_frame.get("AddMessage")?;
            add_msg.call::<()>((default_frame, text, 1.0f32, 1.0f32, 0.0f32))?;
            Ok(())
        })?,
    )?;

    // GetDefaultLanguage() -> "Commun", 7
    //
    // TSK-721 : la langue parlee par defaut est celle de la faction (commun pour
    // l'Alliance, orc pour la Horde), au nom du client (`Languages.dbc` de la
    // locale). `ChatFrame_OnLoad` (`ChatFrame.lua:2294`) et `ChatEdit_ResetChatType`
    // l'appellent ; absente, ChatFrame1 mourait avant de se poser en
    // `DEFAULT_CHAT_FRAME` (TSK-650).
    let st = state.clone();
    globals.set(
        "GetDefaultLanguage",
        lua.create_function(move |_, _unit: Option<String>| {
            let s = st.read();
            let id = langues_de_la_race(s.player.race_id)[0];
            Ok((nom_de_langue(id, &s.locale), id))
        })?,
    )?;

    // GetNumLanguages() / GetLanguageByIndex(i) : les langues que le personnage
    // parle -- celle de sa faction, puis celle de sa race -- dans l'ordre du menu
    // de langue de la saisie (`ChatFrame.lua:4365`, `GetLanguageByIndex(1)`).
    let st = state.clone();
    globals.set(
        "GetNumLanguages",
        lua.create_function(move |_, ()| Ok(langues_de_la_race(st.read().player.race_id).len() as u32))?,
    )?;
    let st = state.clone();
    globals.set(
        "GetLanguageByIndex",
        lua.create_function(move |_, i: Option<usize>| {
            let s = st.read();
            let langues = langues_de_la_race(s.player.race_id);
            Ok(match i.and_then(|i| langues.get(i.wrapping_sub(1))) {
                Some(id) => (Some(nom_de_langue(*id, &s.locale)), Some(*id)),
                None => (None, None),
            })
        })?,
    )?;

    // GetChatWindowMessages(index) -> type1, type2, ...
    //
    // Types de message abonnes a une fenetre. `ChatFrame_ConfigEventHandler`
    // (`ChatFrame.lua:2510`) les passe a `ChatFrame_RegisterForMessages`, qui
    // decide quels `CHAT_MSG_*` la fenetre ecoute. La premiere fenetre recoit
    // le jeu par defaut du client ; le journal de combat (fenetre 2) n'en
    // ecoute aucun, il est alimente par `Blizzard_CombatLog`.
    globals.set(
        "GetChatWindowMessages",
        lua.create_function(|lua, index: Option<u32>| {
            let types: &[&str] = if index.unwrap_or(0) == 1 {
                &[
                    "SAY", "EMOTE", "YELL", "GUILD", "OFFICER", "GUILD_ACHIEVEMENT", "ACHIEVEMENT",
                    "WHISPER", "PARTY", "PARTY_LEADER", "RAID", "RAID_LEADER", "RAID_WARNING",
                    "BATTLEGROUND", "BATTLEGROUND_LEADER", "SYSTEM", "CHANNEL", "MONSTER_SAY",
                    "MONSTER_EMOTE", "MONSTER_YELL", "MONSTER_WHISPER", "MONSTER_BOSS_EMOTE",
                    "MONSTER_BOSS_WHISPER", "ERRORS", "AFK", "DND", "IGNORED", "BG_HORDE",
                    "BG_ALLIANCE", "BG_NEUTRAL", "SKILL", "LOOT", "CURRENCY", "MONEY", "OPENING",
                    "TRADESKILLS", "PET_INFO", "COMBAT_FACTION_CHANGE", "COMBAT_MISC_INFO",
                    "COMBAT_XP_GAIN", "COMBAT_HONOR_GAIN",
                ]
            } else {
                &[]
            };
            let mut valeurs = Vec::with_capacity(types.len());
            for t in types {
                valeurs.push(LuaValue::String(lua.create_string(t)?));
            }
            Ok(LuaMultiValue::from_vec(valeurs))
        })?,
    )?;

    // GetChatWindowChannels : TSK-950, `api/canaux.rs` (canaux rejoints, confirmes par le serveur).

    // GetChatWindowInfo(index) -> name, fontSize, r, g, b, alpha, shown, locked, docked, uninteractable
    //
    // Reglages sauvegardes d'une fenetre de discussion. Quest3D ne les persiste
    // pas encore : on rend ceux du client par defaut, sans quoi
    // `FCFDropDown_LoadChatWindows` (`FloatingChatFrame.lua:105`) s'arrete des
    // l'`OnLoad` du menu deroulant. Seule la premiere fenetre est ancree et
    // affichee, comme a la premiere connexion.
    globals.set(
        "GetChatWindowInfo",
        lua.create_function(|_, index: Option<u32>| {
            let index = index.unwrap_or(0);
            let nom = match index {
                1 => "General",
                2 => "Combat Log",
                _ => "",
            };
            // Le fond et l'alpha sont ceux que `FloatingChatFrame.lua` nomme
            // `DEFAULT_CHATFRAME_COLOR` (noir) et `DEFAULT_CHATFRAME_ALPHA`
            // (0.25). Rendre du blanc opaque ici donnait un rectangle blanc
            // plein a l'ecran : c'est bien `FloatingChatFrame_Update` qui
            // teinte le fond, a partir de ces valeurs-la.
            Ok((
                nom.to_string(),
                14u32,
                0.0f32,
                0.0f32,
                0.0f32,
                0.25f32,
                index == 1,
                false,
                if index <= 2 { Some(index) } else { None },
                false,
            ))
        })?,
    )?;

    // TSK-706 (D) -- Dimensions et position sauvegardees d'une fenetre de
    // discussion. Rangees dans `__fenetres_de_discussion[index]` ; l'hote les
    // persiste par personnage (`disposition.rs`) quand la version change, et
    // les y repose a la connexion. `FCF_RestorePositionAndDimensions`
    // (`FloatingChatFrame.lua:1127`) les applique.
    lua.load(r#"
        __fenetres_de_discussion = __fenetres_de_discussion or {}
        __fenetres_de_discussion_version = __fenetres_de_discussion_version or 0
        local function entree(i)
            local e = __fenetres_de_discussion[i]
            if not e then e = {} __fenetres_de_discussion[i] = e end
            return e
        end
        function GetChatWindowSavedDimensions(i)
            local e = __fenetres_de_discussion[i]
            if e then return e.l, e.h end
        end
        function SetChatWindowSavedDimensions(i, l, h)
            local e = entree(i)
            e.l, e.h = l, h
            __fenetres_de_discussion_version = __fenetres_de_discussion_version + 1
        end
        function GetChatWindowSavedPosition(i)
            local e = __fenetres_de_discussion[i]
            if e and e.point then return e.point, e.x, e.y end
        end
        function SetChatWindowSavedPosition(i, point, x, y)
            local e = entree(i)
            e.point, e.x, e.y = point, x, y
            __fenetres_de_discussion_version = __fenetres_de_discussion_version + 1
        end
    "#).set_name("fenetres_de_discussion.lua").exec()?;
    // Meme raison : l'ancrage d'une fenetre n'est pas persiste.
    globals.set(
        "SetChatWindowDocked",
        lua.create_function(|_, _: LuaMultiValue| Ok(()))?,
    )?;
    globals.set(
        "SetChatWindowShown",
        lua.create_function(|_, _: LuaMultiValue| Ok(()))?,
    )?;
    globals.set(
        "SetChatWindowLocked",
        lua.create_function(|_, _: LuaMultiValue| Ok(()))?,
    )?;
    globals.set(
        "SetChatWindowUninteractable",
        lua.create_function(|_, _: LuaMultiValue| Ok(()))?,
    )?;

    // BNGetNumFriends() -> 0, 0
    //
    // Battle.net n'existe pas dans Quest3D. `FriendsMicroButton_Update`
    // (`FloatingChatFrame.xml:723`) l'appelle des l'`OnLoad` du bouton.
    globals.set(
        "BNGetNumFriends",
        lua.create_function(|_, ()| Ok((0u32, 0u32)))?,
    )?;
    // GetNumFriends() -> 0, 0 : nombre d'amis, puis nombre en ligne. Le second
    // est celui que lit `FriendsMicroButton` des son `OnLoad` (`:728`) ; rendre
    // une seule valeur laissait `numWoWOnline` nil et l'addition echouait.
    globals.set("GetNumFriends", lua.create_function(|_, ()| Ok((0u32, 0u32)))?)?;

    // GetChatTypeIndex("SAY") -> 2
    //
    // `ChatFrame.lua:2273` appelle cette fonction pour chaque entree de
    // `ChatTypeInfo`, au chargement du fichier et hors de toute protection :
    // absente, elle interrompait le fichier entier a la ligne 2273, et tout ce
    // qui suit (`ChatFrame_OnLoad`, `ChatEdit_OnLoad`,
    // `MessageFrameScrollButton_OnLoad`) n'existait simplement pas (TSK-650).
    // Un type inconnu vaut 0, comme dans le client.
    globals.set(
        "GetChatTypeIndex",
        lua.create_function(|_, nom: Option<String>| {
            let Some(nom) = nom else { return Ok(0u32) };
            Ok(TYPES_DE_DISCUSSION
                .iter()
                .position(|t| *t == nom)
                .map(|i| i as u32 + 1)
                .unwrap_or(0))
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tsk721_langues {
    use crate::LuaEngine;

    fn langues(e: &LuaEngine, race: u8, locale: &str) -> String {
        {
            let mut s = e.state.write();
            s.player.race_id = race;
            s.player.exists = true;
            s.locale = locale.into();
        }
        e.lua
            .load(
                r#"local nom, id = GetDefaultLanguage("player")
                local t = { nom .. "=" .. id }
                for i = 1, GetNumLanguages() do
                    local n, li = GetLanguageByIndex(i)
                    t[#t + 1] = n .. "=" .. li
                end
                t[#t + 1] = tostring(GetLanguageByIndex(GetNumLanguages() + 1))
                return table.concat(t, ",")"#,
            )
            .eval::<String>()
            .unwrap()
    }

    /// TSK-721 : langue par defaut de la faction, langues de la race, noms de la locale.
    #[test]
    fn la_langue_par_defaut_et_les_langues_suivent_la_race() {
        let e = LuaEngine::new().unwrap();
        assert_eq!(langues(&e, 1, "frFR"), "Commun=7,Commun=7,nil", "humain");
        assert_eq!(langues(&e, 2, "frFR"), "Orc=1,Orc=1,nil", "orc");
        assert_eq!(langues(&e, 4, "frFR"), "Commun=7,Commun=7,Darnassien=2,nil", "elfe de la nuit");
        assert_eq!(langues(&e, 5, "frFR"), "Orc=1,Orc=1,Bas-parler=33,nil", "mort-vivant");
        assert_eq!(langues(&e, 10, "enUS"), "Orcish=1,Orcish=1,Thalassian=10,nil", "elfe de sang (anglais)");
        assert_eq!(langues(&e, 11, "enUS"), "Common=7,Common=7,Draenei=35,nil");
    }

    /// TSK-721 : `ChatEdit_OnInputLanguageChanged` (`ChatFrame.lua:3883`) lit
    /// `_G["INPUT_" .. editBox:GetInputLanguage()]` : la methode existe sur une EditBox et rend la
    /// langue de saisie du clavier (« ROMAN », `INPUT_ROMAN` = « A »), pas la langue parlee.
    #[test]
    fn get_input_language_est_la_langue_du_clavier() {
        let e = LuaEngine::new().unwrap();
        let r = e
            .lua
            .load(
                r#"INPUT_ROMAN = INPUT_ROMAN or "A"
                local b = CreateFrame("EditBox", "SaisieTsk721", UIParent)
                return _G["INPUT_" .. b:GetInputLanguage()]"#,
            )
            .eval::<String>()
            .unwrap();
        assert_eq!(r, "A");
    }
}
