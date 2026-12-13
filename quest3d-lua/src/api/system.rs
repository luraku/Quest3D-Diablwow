//! Bindings de l'API Blizzard System* et utilitaires globaux WoW 3.3.5a
//! Conforme à DEC-028 / Lot L3 (TSK-517).

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::sync::Arc;
use parking_lot::RwLock;
use mlua::prelude::*;
use crate::state::LuaGameState;

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let globals = lua.globals();

    // print(...)
    globals.set(
        "print",
        lua.create_function(|_, args: LuaMultiValue| {
            let mut parts = Vec::new();
            for arg in args {
                parts.push(match arg {
                    LuaValue::String(s) => s.to_str().map(|v| v.to_string()).unwrap_or_default(),
                    LuaValue::Integer(i) => i.to_string(),
                    LuaValue::Number(n) => n.to_string(),
                    LuaValue::Boolean(b) => b.to_string(),
                    LuaValue::Nil => "nil".into(),
                    LuaValue::Table(t) => format!("table: {:p}", t.to_pointer()),
                    LuaValue::Function(f) => format!("function: {:p}", f.to_pointer()),
                    _ => format!("{:?}", arg),
                });
            }
            println!("{}", parts.join("\t"));
            Ok(())
        })?,
    )?;

    // 1. GetTime() -> number
    let st = state.clone();
    globals.set(
        "GetTime",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(s.current_time)
        })?,
    )?;

    // 2. GetFramerate() -> number
    let st = state.clone();
    globals.set(
        "GetFramerate",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(s.framerate)
        })?,
    )?;

    // 3. GetLocale() -> string
    let st = state.clone();
    globals.set(
        "GetLocale",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(s.locale.clone())
        })?,
    )?;

    // `GetExistingLocales()` : les langues installees. Sans elle, l'`OnLoad`
    // du panneau « Languages » des options d'interface s'arretait.
    let st = state.clone();
    globals.set(
        "GetExistingLocales",
        lua.create_function(move |_, ()| Ok(st.read().locale.clone()))?,
    )?;

    // 3 bis. GetText(cle, genre, ordinal) -> la chaine globale `cle`.
    //
    // TSK-628 : `ReputationFrame_Update` s'en sert pour le libelle du rang
    // (`FACTION_STANDING_LABEL5`). Sans cette fonction, l'erreur tombait au
    // milieu de la boucle : la premiere ligne portait deja son nom, les
    // suivantes restaient vides -- une liste tronquee, pas un ecran vide.
    //
    // Le client choisit la variante `_FEMALE` quand le genre le demande (3) ;
    // toutes les chaines n'en ont pas, et l'absence retombe sur la forme
    // neutre plutot que sur `nil`.
    globals.set(
        "GetText",
        lua.create_function(|lua, (cle, genre, _ordinal): (String, Option<u32>, LuaMultiValue)| {
            let globales = lua.globals();
            if genre == Some(3) {
                if let Ok(Some(feminin)) =
                    globales.get::<Option<LuaString>>(format!("{cle}_FEMALE").as_str())
                {
                    return Ok(Some(feminin));
                }
            }
            globales.get::<Option<LuaString>>(cle.as_str())
        })?,
    )?;

    // 4. GetMoney() -> number (en cuivre)
    let st = state.clone();
    globals.set(
        "GetMoney",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(s.money)
        })?,
    )?;

    // 5. PlaySound & PlaySoundFile
    let st = state.clone();
    globals.set(
        "PlaySound",
        lua.create_function(move |_, (sound_name, _channel): (String, Option<String>)| {
            let mut s = st.write();
            s.pending_played_sounds.push(sound_name);
            Ok(true)
        })?,
    )?;

    // TSK-1151 : le fichier est vraiment joue par l'hote (`IntentionSon`) ; rend `true, poignee`, ou
    // `false` pour un fichier d'addon absent du disque (Spoken s'en sert pour savoir si une voix existe).
    // Un fichier du jeu (MPQ) n'est pas verifie ici : l'hote le cherche.
    let st = state.clone();
    globals.set(
        "PlaySoundFile",
        lua.create_function(move |_, (sound_file, channel): (String, Option<String>)| {
            let mut s = st.write();
            let disque = chemin_d_addon_sur_disque(&s.dossiers_des_addons, &sound_file);
            if let Some(Err(())) = disque {
                return Ok((false, None));
            }
            s.prochaine_poignee_son += 1;
            let poignee = s.prochaine_poignee_son;
            s.intentions_son.push(crate::state::IntentionSon::Jouer {
                poignee,
                chemin: sound_file,
                disque: disque.and_then(Result::ok),
                canal: channel.unwrap_or_else(|| "SFX".into()),
            });
            Ok((true, Some(poignee)))
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "StopSound",
        lua.create_function(move |_, (poignee, fondu_ms): (Option<u32>, Option<f64>)| {
            if let Some(poignee) = poignee {
                let fondu_ms = fondu_ms.filter(|f| *f > 0.0).map(|f| f as u32);
                st.write().intentions_son.push(crate::state::IntentionSon::Arreter { poignee, fondu_ms });
            }
            Ok(())
        })?,
    )?;

    // 6. C_Timer.After(seconds, callback)
    let c_timer = lua.create_table()?;
    c_timer.set(
        "After",
        lua.create_function(|_, (_seconds, callback): (f32, LuaFunction)| {
            // Dans le runtime de test, exécution immédiate ou différée
            let _ = callback.call::<()>(());
            Ok(())
        })?,
    )?;
    globals.set("C_Timer", c_timer)?;

    // 7. Modifiers & Cursors
    globals.set(
        "IsModifiedClick",
        lua.create_function(|_, _action: Option<String>| Ok(false))?,
    )?;
    // `GetModifiedClick` / `SetModifiedClick` : la combinaison liee a une
    // action. Valeurs par defaut de `Interface/FrameXML/Bindings.xml` du
    // client 3.3.5a (`<ModifiedClick>`), en attendant le moteur de
    // `Bindings.xml` (TSK-694). Absentes, l'`OnLoad` du panneau « Controls »
    // s'arretait, et sa relance l'inscrivait deux fois dans la liste.
    let clics = lua.create_table()?;
    let combinaisons = clics.clone(); // pour `IsModifiedClick`, plus bas
    for (action, combinaison) in [
        ("SELFCAST", "ALT"), ("FOCUSCAST", "NONE"), ("AUTOLOOTTOGGLE", "SHIFT"),
        ("MAILAUTOLOOTTOGGLE", "SHIFT"), ("STICKYCAMERA", "CTRL"), ("CHATLINK", "SHIFT-BUTTON1"),
        ("DRESSUP", "CTRL-BUTTON1"), ("SOCKETITEM", "SHIFT-BUTTON2"), ("SPLITSTACK", "SHIFT"),
        ("PICKUPACTION", "SHIFT"), ("COMPAREITEMS", "SHIFT"), ("OPENALLBAGS", "SHIFT"),
        ("QUESTWATCHTOGGLE", "SHIFT"), ("TOKENWATCHTOGGLE", "SHIFT"),
    ] {
        clics.set(action, combinaison)?;
    }
    globals.set("__QUEST3D_MODIFIED_CLICK__", clics.clone())?;
    let lecture = clics.clone();
    globals.set(
        "GetModifiedClick",
        lua.create_function(move |_, action: Option<String>| {
            let action = action.unwrap_or_default().to_uppercase();
            Ok(lecture.get::<Option<String>>(action)?.unwrap_or_else(|| "NONE".into()))
        })?,
    )?;
    globals.set(
        "SetModifiedClick",
        lua.create_function(move |_, (action, combinaison): (String, Option<String>)| {
            clics.set(action.to_uppercase(), combinaison.unwrap_or_else(|| "NONE".into()))
        })?,
    )?;
    // TSK-750 : l'etat reel des modificateurs. Le client Bevy ecrit
    // `__QUEST3D_MODS__` (`modificateurs.rs`) quand Maj, Ctrl ou Alt change ;
    // jusqu'ici ces fonctions rendaient toujours faux, donc aucun clic
    // modifie (comparaison d'objets, fractionnement...) n'agissait.
    let mods = lua.create_table()?;
    for touche in ["shift", "ctrl", "alt"] {
        mods.set(touche, false)?;
    }
    globals.set("__QUEST3D_MODS__", mods.clone())?;
    for (nom, touche) in [("IsShiftKeyDown", "shift"), ("IsControlKeyDown", "ctrl"), ("IsAltKeyDown", "alt")] {
        let table = mods.clone();
        globals.set(nom, lua.create_function(move |_, ()| Ok(table.get::<Option<bool>>(touche)?.unwrap_or(false)))?)?;
    }
    // `IsModifiedClick(action)` : vrai quand les modificateurs de la combinaison
    // liee a l'action sont enfonces. Une combinaison qui demande un bouton de
    // souris (`SHIFT-BUTTON1`) ne se juge qu'au clic : elle reste fausse ici.
    let etat_mods = mods.clone();
    globals.set(
        "IsModifiedClick",
        lua.create_function(move |lua, action: Option<String>| {
            let action = action.unwrap_or_default().to_uppercase();
            let Some(combinaison) = combinaisons.get::<Option<String>>(action)? else { return Ok(false) };
            if combinaison == "NONE" || combinaison.is_empty() {
                return Ok(false);
            }
            for morceau in combinaison.split('-') {
                // TSK-1420 : `CTRL-BUTTON1` (essayage) : le bouton du clic en cours, pose par l'hote
                // (`__QUEST3D_BOUTON__`, `gui_bridge`) ; hors d'un clic, la combinaison reste fausse.
                if let Some(numero) = morceau.strip_prefix("BUTTON") {
                    let attendu = match numero {
                        "1" => "LeftButton",
                        "2" => "RightButton",
                        "3" => "MiddleButton",
                        "4" => "Button4",
                        "5" => "Button5",
                        _ => return Ok(false),
                    };
                    if lua.globals().get::<Option<String>>("__QUEST3D_BOUTON__")?.as_deref() != Some(attendu) {
                        return Ok(false);
                    }
                    continue;
                }
                let touche = match morceau {
                    "SHIFT" => "shift",
                    "CTRL" => "ctrl",
                    "ALT" => "alt",
                    _ => return Ok(false),
                };
                if !etat_mods.get::<Option<bool>>(touche)?.unwrap_or(false) {
                    return Ok(false);
                }
            }
            Ok(true)
        })?,
    )?;
    globals.set(
        "ResetCursor",
        lua.create_function(|_, ()| Ok(()))?,
    )?;
    let st_curseur = state.clone();
    globals.set(
        "GetCursorPosition",
        lua.create_function(move |_, ()| Ok(st_curseur.read().curseur))?,
    )?;

    // 8. hooksecurefunc([table], functionName, hookFunc)
    globals.set(
        "hooksecurefunc",
        lua.create_function(|lua, (arg1, arg2, arg3): (LuaValue, LuaValue, Option<LuaFunction>)| {
            let (tbl, fn_name, hook) = match (arg1, arg2, arg3) {
                (LuaValue::Table(t), LuaValue::String(s), Some(h)) => (t, s.to_str()?.to_string(), h),
                (LuaValue::String(s), LuaValue::Function(h), None) => (lua.globals(), s.to_str()?.to_string(), h),
                _ => return Err(LuaError::RuntimeError("Usage: hooksecurefunc([tbl], name, func)".into())),
            };

            let orig_fn: LuaFunction = tbl.get(fn_name.as_str())?;
            let hooked_fn = lua.create_function(move |_lua, args: LuaMultiValue| {
                let res = orig_fn.call::<LuaMultiValue>(args.clone())?;
                let _ = hook.call::<()>(args);
                Ok(res)
            })?;

            tbl.set(fn_name, hooked_fn)?;
            Ok(())
        })?,
    )?;

    // 9. Tables de constantes globales WoW 3.3.5a
    let class_colors = lua.create_table()?;
    let classes = [
        ("WARRIOR", 0.78, 0.61, 0.43, "ffc79c6e"),
        ("PALADIN", 0.96, 0.55, 0.73, "fff58cba"),
        ("HUNTER", 0.67, 0.83, 0.45, "ffabd473"),
        ("ROGUE", 1.00, 0.96, 0.41, "fffff569"),
        ("PRIEST", 1.00, 1.00, 1.00, "ffffffff"),
        ("DEATHKNIGHT", 0.77, 0.12, 0.23, "ffc41f3b"),
        ("SHAMAN", 0.00, 0.44, 0.87, "ff0070de"),
        ("MAGE", 0.41, 0.80, 0.94, "ff69ccf0"),
        ("WARLOCK", 0.58, 0.51, 0.79, "ff9482c9"),
        ("DRUID", 1.00, 0.49, 0.04, "ffff7d0a"),
    ];
    for (name, r, g, b, hex) in classes {
        let entry = lua.create_table()?;
        entry.set("r", r)?;
        entry.set("g", g)?;
        entry.set("b", b)?;
        entry.set("colorStr", hex)?;
        class_colors.set(name, entry)?;
    }
    globals.set("RAID_CLASS_COLORS", class_colors)?;

    let quality_colors = lua.create_table()?;
    let qualities = [
        (0, 0.62, 0.62, 0.62, "9d9d9d"), // Poor
        (1, 1.00, 1.00, 1.00, "ffffff"), // Common
        (2, 0.12, 1.00, 0.00, "1eff00"), // Uncommon
        (3, 0.00, 0.44, 0.87, "0070dd"), // Rare
        (4, 0.64, 0.21, 0.93, "a335ee"), // Epic
        (5, 1.00, 0.50, 0.00, "ff8000"), // Legendary
        (6, 0.90, 0.80, 0.50, "e6cc80"), // Artifact
        (7, 0.00, 0.80, 1.00, "00ccff"), // Heirloom
    ];
    for (q, r, g, b, hex) in qualities {
        let entry = lua.create_table()?;
        entry.set("r", r)?;
        entry.set("g", g)?;
        entry.set("b", b)?;
        entry.set("hex", hex)?;
        quality_colors.set(q, entry)?;
    }
    globals.set("ITEM_QUALITY_COLORS", quality_colors)?;

    // TSK-578 : `GetBindingKey` est appelé par l'`OnLoad` de chaque micro-bouton
    // (MainMenuBarMicroButtons.lua:12) pour composer son infobulle. Aucun système
    // de raccourcis n'existe encore : renvoyer nil est la réponse correcte pour
    // « aucune touche assignée », et laisse l'`OnLoad` aller à son terme.
    globals.set(
        "GetBindingKey",
        lua.create_function(|_, _command: String| Ok(LuaValue::Nil))?,
    )?;

    // seterrorhandler / geterrorhandler : le gestionnaire d'erreurs Lua du
    // client, pose par `GlueBasicControls.xml` au montage de l'avant-jeu (retour
    // du 27/09 : son absence interrompait le fichier). TSK-929 : l'hote le
    // rappelle avec le message (`remettre_au_gestionnaire_d_erreur`) en plus de
    // son journal.
    globals.set(
        "seterrorhandler",
        lua.create_function(|lua, f: LuaValue| lua.globals().set("__QUEST3D_ERRORHANDLER__", f))?,
    )?;
    globals.set(
        "geterrorhandler",
        lua.create_function(|lua, ()| {
            // TSK-934 : comme le client, il y a toujours un gestionnaire ; sans `seterrorhandler`,
            // le repli trace l'erreur (les bibliotheques Ace l'appellent dans leurs `pcall`).
            match lua.globals().get::<LuaValue>("__QUEST3D_ERRORHANDLER__")? {
                LuaValue::Function(f) => Ok(f),
                _ => lua.create_function(|_, message: LuaValue| {
                    let texte = message.to_string().unwrap_or_default();
                    log::error!("[lua] erreur remise au gestionnaire par defaut : {texte}");
                    println!("[FrameXML] erreur : {texte}");
                    Ok(())
                }),
            }
        })?,
    )?;
    // IsSystemSupported() : configuration materielle acceptee (AccountLogin OnShow).
    globals.set("IsSystemSupported", lua.create_function(|_, ()| Ok(true))?)?;

    // Retour du 28/09 : fonctions du client appelees au demarrage par le
    // FrameXML, sans objet ici ou sans donnee encore lue. Valeurs neutres,
    // chacune celle d'un client sans la fonctionnalite correspondante.
    let neutres = r#"
        -- Positions des membres d'un champ de bataille : aucune a demander.
        RequestBattlefieldPositions = RequestBattlefieldPositions or function() end
        -- (entrant ko/s, sortant ko/s, latence ms)
        GetNetStats = GetNetStats or function() return 0, 0, 0 end
        GetLootRollTimeLeft = GetLootRollTimeLeft or function() return 0 end
        -- Canaux de discussion : aucun selectionne.
        GetSelectedDisplayChannel = GetSelectedDisplayChannel or function() return nil end
        RegisterForSave = RegisterForSave or function() end
        -- Arenes : aucun adversaire visible hors match (UIParentManageFramePositions, TSK-735).
        GetNumArenaOpponents = GetNumArenaOpponents or function() return 0 end
        -- Tri de l'hotel des ventes : cote serveur.
        SortAuctionClearSort = SortAuctionClearSort or function() end
        SortAuctionSetSort = SortAuctionSetSort or function() end
        SortAuctionApplySort = SortAuctionApplySort or function() end
        -- Son et voix : un seul peripherique, celui du systeme.
        Sound_GameSystem_GetNumOutputDrivers = Sound_GameSystem_GetNumOutputDrivers or function() return 1 end
        Sound_GameSystem_GetOutputDriverNameByIndex = Sound_GameSystem_GetOutputDriverNameByIndex or function() return "System Default" end
        Sound_ChatSystem_GetNumInputDrivers = Sound_ChatSystem_GetNumInputDrivers or function() return 1 end
        Sound_ChatSystem_GetInputDriverNameByIndex = Sound_ChatSystem_GetInputDriverNameByIndex or function() return "System Default" end
        Sound_ChatSystem_GetNumOutputDrivers = Sound_ChatSystem_GetNumOutputDrivers or function() return 1 end
        Sound_ChatSystem_GetOutputDriverNameByIndex = Sound_ChatSystem_GetOutputDriverNameByIndex or function() return "System Default" end
        VoiceChat_IsRecordingLoopbackSound = VoiceChat_IsRecordingLoopbackSound or function() return 0 end
        VoiceChat_IsPlayingLoopbackSound = VoiceChat_IsPlayingLoopbackSound or function() return 0 end
        StopAllSFX = StopAllSFX or function() end
        -- Appeles chaque image par `UIParent_OnUpdate` ; leurs fichiers
        -- (LFRFrame.lua, BNet.lua) les redefinissent s'ils sont charges.
        LFRBrowseFrame_OnUpdateAlways = LFRBrowseFrame_OnUpdateAlways or function() end
        BNToastFrame_OnUpdate = BNToastFrame_OnUpdate or function() end
        -- Canaux vocaux et de discussion : aucun.
        GetActiveVoiceChannel = GetActiveVoiceChannel or function() return nil end
        GetChannelDisplayInfo = GetChannelDisplayInfo or function() return nil end
        GetNumDisplayChannels = GetNumDisplayChannels or function() return 0 end
        GetVoiceSessionInfo = GetVoiceSessionInfo or function() return nil end
        GetNumVoiceSessions = GetNumVoiceSessions or function() return 0 end
        UnitIsPossessed = UnitIsPossessed or function() return nil end
        -- Une unite connue est visible ; le client repond nil hors de portee.
        UnitIsVisible = UnitIsVisible or function(unit) return UnitExists(unit) end
        -- Liste de guilde : membres hors ligne masques, comme un client neuf.
        local guilde_hors_ligne = nil
        GetGuildRosterShowOffline = GetGuildRosterShowOffline or function() return guilde_hors_ligne end
        SetGuildRosterShowOffline = SetGuildRosterShowOffline or function(v) guilde_hors_ligne = (v and v ~= 0) and 1 or nil end
        -- `FriendsFrame.lua` (charge apres le JcJ qui s'en sert) : meme corps.
        WhoFrameColumn_SetWidth = WhoFrameColumn_SetWidth or function(frame, width)
            frame:SetWidth(width)
            _G[frame:GetName() .. "Middle"]:SetWidth(width - 9)
        end
        -- Rang de la creature : le serveur ne l'envoie pas dans les champs
        -- d'unite lus (TSK-541) ; « normal », valeur de la plupart.
        UnitClassification = UnitClassification or function() return "normal" end
        -- `time()`/`date()` de Lua 5.0, que le client expose.
        time = time or os.time
        date = date or os.date
    "#;
    lua.load(neutres).set_name("fonctions_neutres.lua").exec()?;

    // RegisterStaticConstants(table)
    //
    // Publie une table de constantes dans l'environnement restreint des cadres
    // sécurisés. Quest3D n'a pas d'environnement restreint : sans objet ici, mais
    // `Constants.lua` l'appelle en toute fin de fichier.
    globals.set(
        "RegisterStaticConstants",
        lua.create_function(|_, _tbl: LuaValue| Ok(()))?,
    )?;

    // message(texte)
    //
    // La boîte de dialogue d'erreur du client. Le FrameXML s'en sert pour signaler
    // ses propres incohérences — `MoneyFrame_UpdateMoney` l'appelle quand le type
    // d'un cadre d'argent n'a pas été posé. Elle manquait, si bien que le
    // diagnostic se transformait en erreur d'exécution et masquait la vraie cause.
    // Quest3D n'a pas de boîte de dialogue : on la journalise.
    globals.set(
        "message",
        lua.create_function(|_, text: String| {
            eprintln!("[FrameXML] message : {text}");
            Ok(())
        })?,
    )?;

    // TriggerTutorial(id)
    //
    // Déclenche l'une des bulles d'aide du didacticiel de WoW.
    // `MainMenuBarBackpackButton_UpdateFreeSlots` en appelle deux dès que le sac à
    // dos tombe à trois places libres, puis à zéro : sans elle, le compte de
    // places libres cesserait d'être mis à jour au moment précis où il compte.
    // Quest3D n'a pas de didacticiel.
    globals.set(
        "TriggerTutorial",
        lua.create_function(|_, _id: LuaValue| Ok(()))?,
    )?;

    // Bibliothèque `bit` (LuaBitOp)
    //
    // WoW embarque LuaBitOp et le FrameXML s'en sert sans détour : `Constants.lua`
    // compose ses masques de filtre de discussion avec `bit.bor` dès son corps
    // principal. Lua 5.4 a bien les opérateurs binaires, mais pas cette table.
    // Les entiers de WoW sont sur 32 bits non signés, d'où le masquage.
    let bit = lua.create_table()?;
    bit.set("band", lua.create_function(|_, args: LuaMultiValue| {
        let mut acc: u32 = u32::MAX;
        for v in args { acc &= v.as_integer().unwrap_or(0) as u32; }
        Ok(acc)
    })?)?;
    bit.set("bor", lua.create_function(|_, args: LuaMultiValue| {
        let mut acc: u32 = 0;
        for v in args { acc |= v.as_integer().unwrap_or(0) as u32; }
        Ok(acc)
    })?)?;
    bit.set("bxor", lua.create_function(|_, args: LuaMultiValue| {
        let mut acc: u32 = 0;
        for v in args { acc ^= v.as_integer().unwrap_or(0) as u32; }
        Ok(acc)
    })?)?;
    bit.set("bnot", lua.create_function(|_, a: i64| Ok(!(a as u32)))?)?;
    bit.set("lshift", lua.create_function(|_, (a, n): (i64, u32)| Ok((a as u32) << (n & 31)))?)?;
    bit.set("rshift", lua.create_function(|_, (a, n): (i64, u32)| Ok((a as u32) >> (n & 31)))?)?;
    bit.set("arshift", lua.create_function(|_, (a, n): (i64, u32)| Ok(((a as i32) >> (n & 31)) as u32))?)?;
    bit.set("tobit", lua.create_function(|_, a: i64| Ok(a as u32 as i32))?)?;
    globals.set("bit", bit)?;

    // FillLocalizedClassList(table, isFemale)
    //
    // Remplit une table `JETON -> nom localisé`. `Constants.lua` l'appelle dans son
    // corps principal : sans elle, tout le socle de constantes s'interrompait à la
    // ligne 87, et `BACKPACK_CONTAINER` comme `NUM_BAG_SLOTS` restaient nil.
    // Quest3D n'a pas de table de localisation : on rend les noms français de
    // WotLK, et le féminin quand il diffère.
    globals.set(
        "FillLocalizedClassList",
        lua.create_function(|_, (tbl, is_female): (LuaTable, Option<bool>)| {
            let female = is_female.unwrap_or(false);
            for (token, masculine, feminine) in [
                ("WARRIOR", "Guerrier", "Guerrière"),
                ("PALADIN", "Paladin", "Paladin"),
                ("HUNTER", "Chasseur", "Chasseresse"),
                ("ROGUE", "Voleur", "Voleuse"),
                ("PRIEST", "Prêtre", "Prêtresse"),
                ("DEATHKNIGHT", "Chevalier de la mort", "Chevalier de la mort"),
                ("SHAMAN", "Chaman", "Chaman"),
                ("MAGE", "Mage", "Mage"),
                ("WARLOCK", "Démoniste", "Démoniste"),
                ("DRUID", "Druide", "Druide"),
            ] {
                tbl.set(token, if female { feminine } else { masculine })?;
            }
            Ok(())
        })?,
    )?;

    // GetCVar / GetCVarBool / SetCVar
    //
    // Les variables de configuration du client, lues un peu partout dans le
    // FrameXML — `ActionButton_SetTooltip` s'en sert dès le premier survol d'un
    // bouton d'action. Quest3D n'a pas de fichier de configuration : on tient une
    // table en mémoire, amorcée avec les valeurs par défaut de WoW 3.3.5 dont le
    // FrameXML dépend, et `nil` pour tout le reste, comme le client le fait pour
    // une variable inconnue.
    let cvars = lua.create_table()?;
    cvars.set("UberTooltips", "1")?;
    // TSK-542 : les deux panneaux de la fiche de personnage choisissent leur
    // categorie par `GetCVar("playerStat*Dropdown")` (`UpdatePaperdollStats`).
    // Sans valeur, aucune branche ne correspond : la fonction va jusqu'au bout
    // et n'ecrit rien — deux colonnes vides, sans erreur pour le dire. WoWee
    // avait rencontre le meme symptome (`lua_system_api.cpp`, GetCVar) ; ce
    // sont les valeurs d'un compte 3.3.5 neuf.
    cvars.set("playerStatLeftDropdown", "PLAYERSTAT_BASE_STATS")?;
    cvars.set("playerStatRightDropdown", "PLAYERSTAT_MELEE_COMBAT")?;
    // TSK-675 : `Blizzard_CombatLog_AdjustCombatLogHeight` divise par
    // `tonumber(GetCVar("uiScale"))`. Sans valeur, la division echouait et le
    // journal de combat n'etait jamais descendu sous sa barre de filtres.
    // L'echelle d'interface est geree par l'hote (`ui_scale.rs`) : cote Lua,
    // 1 est la seule valeur coherente.
    cvars.set("uiScale", "1")?;
    // TSK-652 : CVars du panneau video, aux valeurs d'un client 3.3.5 neuf
    // (celles que WoWee connait en reprennent les siennes). Absents, le
    // panneau lisait nil, et la preparation de ses controles s'arretait sur
    // la premiere glissiere.
    for (nom, valeur) in [
        // TSK-692 : plaques de nom ennemies et amies ; Quest3D les montre
        // toutes par defaut (touches NAMEPLATES / FRIENDNAMEPLATES du client).
        ("nameplateShowEnemies", "1"), ("nameplateShowFriends", "1"),
        // Texte des jauges : au survol seulement, comme un client neuf.
        ("VoiceChatMode", "0"), ("EnableVoiceChat", "0"),
        ("playerStatusText", "0"), ("targetStatusText", "0"), ("partyStatusText", "0"),
        ("petStatusText", "0"), ("statusTextPercentage", "0"), ("xpBarText", "0"),
        ("gxVSync", "1"), ("gxTripleBuffer", "0"), ("gxCursor", "1"), ("gxMaximize", "0"),
        ("gxWindow", "0"), ("gxFixLag", "0"), ("desktopGamma", "0"), ("gamma", "1.0"),
        ("useUiScale", "1"), ("uiscale", "1"), ("windowResizeLock", "0"),
        ("farclip", "1000"), ("specular", "1"), ("ffxGlow", "1"), ("ffxDeath", "1"),
        ("projectedTextures", "0"), ("extShadowQuality", "2"), ("environmentDetail", "1"),
        ("groundEffectDensity", "64"), ("groundEffectDist", "140"), ("particleDensity", "1"),
        ("weatherDensity", "3"), ("textureFilteringMode", "5"), ("componentTextureLevel", "8"),
        ("BaseMip", "0"), ("gxStereoEnabled", "0"), ("gxStereoConvergence", "1"), ("gxStereoSeparation", "25"),
    ] {
        cvars.set(nom, valeur)?;
    }
    // TSK-700 (lot 1) : valeurs d'usine d'un client 3.3.5 neuf pour les CVars
    // des panneaux d'options. Sans valeur, `GetCVar` rendait nil : chaque case
    // se lisait decochee et `BlizzardOptionsPanel` ne pouvait pas revenir a un
    // etat connu. Valeurs ecrites de memoire du client d'origine, PAS relues
    // dans son `Config.wtf` : a confirmer une a une (TSK-700, matrice).
    // `questFadingDisable` volontairement absent (comportement regle en TSK-712).
    for (nom, valeur) in [
        // Texte de combat.
        ("enableCombatText", "1"), ("CombatDamage", "1"), ("CombatHealing", "1"),
        ("CombatLogPeriodicSpells", "1"), ("PetMeleeDamage", "1"),
        ("fctAuras", "0"), ("fctCombatState", "1"), ("fctComboPoints", "0"),
        ("fctDamageReduction", "0"), ("fctDodgeParryMiss", "0"), ("fctEnergyGains", "0"),
        ("fctFriendlyHealers", "0"), ("fctHonorGains", "0"), ("fctLowManaHealth", "1"),
        ("fctPeriodicEnergyGains", "0"), ("fctReactives", "1"), ("fctRepChanges", "0"),
        ("fctSpellMechanics", "0"), ("fctSpellMechanicsOther", "0"),
        // Noms d'unites et plaques.
        ("UnitNameOwn", "0"), ("UnitNameNPC", "0"), ("UnitNameNonCombatCreatureName", "0"),
        ("UnitNamePlayerGuild", "1"), ("UnitNamePlayerPVPTitle", "1"),
        ("UnitNameFriendlyPlayerName", "1"), ("UnitNameFriendlyPetName", "0"),
        ("UnitNameFriendlyGuardianName", "0"), ("UnitNameFriendlyTotemName", "0"),
        ("UnitNameEnemyPlayerName", "1"), ("UnitNameEnemyPetName", "0"),
        ("UnitNameEnemyGuardianName", "0"), ("UnitNameEnemyTotemName", "0"),
        ("ShowClassColorInNameplate", "1"), ("nameplateAllowOverlap", "0"),
        ("nameplateShowEnemyPets", "0"), ("nameplateShowEnemyGuardians", "0"),
        ("nameplateShowEnemyTotems", "0"), ("nameplateShowFriendlyPets", "0"),
        ("nameplateShowFriendlyGuardians", "0"), ("nameplateShowFriendlyTotems", "0"),
        // Combat et controles.
        ("assistAttack", "0"), ("autoRangedCombat", "1"), ("stopAutoAttackOnTargetChange", "0"),
        ("autoSelfCast", "0"), ("autoLootDefault", "0"), ("lootUnderMouse", "0"),
        ("deselectOnClick", "1"), ("autoDismountFlying", "0"), ("autoClearAFK", "1"),
        // TSK-1038 : declaree vide par le client. Absente, `GetCVar` rendait nil, et
        // `UIParent_OnEvent` (`VARIABLES_LOADED`, `UIParent.lua:471`) prenait `nil ~= ""` pour
        // une conversation avec un MJ : il chargeait la fenetre du MJ et mourait dessus.
        ("lastTalkedToGM", ""),
        ("blockTrades", "0"), ("autointeract", "0"), ("mouseInvertPitch", "0"),
        ("enableWoWMouse", "0"), ("lockActionBars", "0"), ("alwaysShowActionBars", "0"),
        ("alwaysShowActionBars", "0"), ("secureAbilityToggle", "1"),
        // Camera.
        ("cameraBobbing", "0"), ("cameraPivot", "1"), ("cameraTerrainTilt", "0"),
        ("cameraWaterCollision", "1"), ("cameraDistanceMaxFactor", "1"),
        ("cameraYawMoveSpeed", "180"), ("cameraYawSmoothSpeed", "180"), ("mouseSpeed", "1"),
        // Interface, objectifs, aides.
        ("buffDurations", "1"), ("consolidateBuffs", "1"), ("showCastableBuffs", "0"),
        ("showCastableDebuffs", "0"), ("showDispelDebuffs", "1"),
        ("displayFreeBagSlots", "1"), ("showItemLevel", "0"), ("showLootSpam", "1"),
        ("screenEdgeFlash", "1"), ("scriptErrors", "0"), ("showGameTips", "1"),
        ("showNewbieTips", "1"), ("showTutorials", "1"), ("movieSubtitle", "0"),
        ("colorblindMode", "0"), ("equipmentManager", "0"), ("previewTalents", "0"),
        ("advancedWorldMap", "0"), ("mapQuestDifficulty", "1"), ("autoQuestWatch", "1"),
        ("autoQuestProgress", "1"), ("useEnglishAudio", "0"),
        // Cadres d'unites.
        ("fullSizeFocusFrame", "0"), ("hidePartyInRaid", "0"), ("showPartyBackground", "0"),
        ("showPartyPets", "1"), ("showRaidRange", "0"), ("showTargetCastbar", "1"),
        ("showTargetOfTarget", "0"), ("showVKeyCastbar", "1"), ("targetOfTargetMode", "0"),
        ("showArenaEnemyCastbar", "1"), ("showArenaEnemyFrames", "1"), ("showArenaEnemyPets", "1"),
        ("threatPlaySounds", "1"), ("threatShowNumeric", "1"),
        // Social et discussion.
        ("profanityFilter", "1"), ("spamFilter", "1"), ("chatBubbles", "1"),
        ("chatBubblesParty", "1"), ("removeChatDelay", "0"), ("wholeChatWindowClickable", "0"),
        ("chatStyle", "classic"), ("showTimestamps", "none"), ("guildMemberNotify", "1"),
        ("guildRecruitmentChannel", "1"), ("showToastOnline", "1"), ("showToastOffline", "1"),
        ("showToastBroadcast", "1"), ("showToastFriendRequest", "1"),
        ("showToastConversation", "1"), ("showToastWindow", "1"), ("toastDuration", "5"),
        // Son.
        ("Sound_EnableAllSound", "1"), ("Sound_EnableSFX", "1"), ("Sound_EnableMusic", "1"),
        ("Sound_EnableAmbience", "1"), ("Sound_EnableErrorSpeech", "1"),
        ("Sound_EnableEmoteSounds", "1"), ("Sound_EnablePetSounds", "1"),
        ("Sound_EnableDSPEffects", "1"), ("Sound_EnableReverb", "0"),
        ("Sound_EnableSoftwareHRTF", "0"), ("Sound_EnableHardware", "0"),
        ("Sound_EnableSoundWhenGameIsInBG", "0"), ("Sound_ZoneMusicNoDelay", "0"),
        ("Sound_MasterVolume", "1"), ("Sound_SFXVolume", "0.8"), ("Sound_MusicVolume", "0.4"),
        ("Sound_AmbienceVolume", "0.6"), ("Sound_NumChannels", "32"), ("Sound_OutputQuality", "1"),
        ("Sound_OutputDriverIndex", "0"), ("Sound_VoiceChatInputDriverIndex", "0"),
        ("Sound_VoiceChatOutputDriverIndex", "0"), ("EnableMicrophone", "1"),
        ("PushToTalkSound", "1"), ("VoiceActivationSensitivity", "0.5"),
        ("ChatSoundVolume", "1"), ("ChatMusicVolume", "1"), ("ChatAmbienceVolume", "1"),
        ("InboundChatVolume", "1"), ("OutboundChatVolume", "1"),
        ("gxRefresh", "0"),
    ] {
        cvars.set(nom, valeur)?;
    }
    // TSK-544 : le suivi des quetes lit ces trois variables a
    // `VARIABLES_LOADED` et fait `bit.band` du filtre : nil l'arretait. Valeurs
    // d'un client 3.3.5 neuf (reprises de WoWee) : hauts faits et quetes
    // terminees, sans les autres zones ; tri manuel ; largeur standard.
    cvars.set("trackerFilter", "3")?;
    cvars.set("trackerSorting", "0")?;
    cvars.set("watchFrameWidth", "0")?;
    // Points d'interet de quete sur la carte, actifs dans un client neuf.
    cvars.set("questPOI", "1")?;
    // TSK-936 : lues au chargement par AceDB-3.0 (`realmList`) et ElvUI (`gxResolution`).
    cvars.set("realmList", "eu.logon.worldofwarcraft.com")?;
    cvars.set("portal", "EU")?;
    cvars.set("gxResolution", "1280x720")?;
    // Panneaux d'options d'interface (InterfaceOptionsPanels.lua, `PLAYER_ENTERING_WORLD`) :
    // valeurs d'un client 3.3.5 neuf.
    for (nom, valeur) in [
        ("cameraSmoothStyle", "0"), ("cameraSmoothTrackingStyle", "0"), ("chatStyle", "classic"),
        ("combatTextFloatMode", "1"), ("conversationMode", "inline"), ("displayWorldPVPObjectives", "1"),
        ("locale", "enUS"), ("showTimestamps", "none"), ("targetOfTargetMode", "5"), ("threatWarning", "3"),
        ("displayFreeBagSlots", "0"), ("scriptErrors", "0"), ("colorblindMode", "0"),
    ] {
        if cvars.get::<LuaValue>(nom)?.is_nil() {
            cvars.set(nom, valeur)?;
        }
    }
    cvars.set("gxWindow", "1")?;
    cvars.set("gxMaximize", "0")?;
    cvars.set("uiScale", "1")?;
    cvars.set("useUiScale", "0")?;
    globals.set("__QUEST3D_CVARS__", cvars.clone())?;

    let c = cvars.clone();
    globals.set(
        "GetCVar",
        lua.create_function(move |_, name: String| c.get::<LuaValue>(name))?,
    )?;

    let c = cvars.clone();
    globals.set(
        "GetCVarBool",
        lua.create_function(move |_, name: String| {
            Ok(matches!(c.get::<Option<String>>(name)?.as_deref(), Some("1")))
        })?,
    )?;

    let c = cvars.clone();
    globals.set(
        "SetCVar",
        // Le client garde et rend ses CVars en chaines : `SetCVar(nom, 1)` puis
        // `GetCVar(nom) == "1"` est vrai (TSK-692 : un nombre stocke tel quel
        // faisait echouer cette comparaison dans les addons). Booleens en 1/0.
        lua.create_function(move |_, (name, value): (String, LuaValue)| {
            let texte = match value {
                LuaValue::Nil => return c.set(name, LuaValue::Nil),
                LuaValue::Boolean(b) => if b { "1".to_string() } else { "0".to_string() },
                LuaValue::Integer(n) => n.to_string(),
                LuaValue::Number(n) if n.fract() == 0.0 && n.abs() < 1e15 => format!("{}", n as i64),
                LuaValue::Number(n) => n.to_string(),
                LuaValue::String(s) => s.to_str()?.to_string(),
                autre => return c.set(name, autre),
            };
            c.set(name, texte)
        })?,
    )?;

    // GetCVarMin / GetCVarMax(name) -- TSK-652 : bornes d'un CVar numerique.
    // `BlizzardOptionsPanel_GetCVarMinSafe` s'en sert quand le panneau ne
    // donne pas les siennes, et leur absence interrompait toute la
    // preparation des controles. Ce client n'en connait pas : nil, et le
    // panneau garde ses propres bornes (`minValue`/`maxValue`).
    globals.set("GetCVarMin", lua.create_function(|_, _: LuaMultiValue| Ok(LuaValue::Nil))?)?;
    globals.set("GetCVarMax", lua.create_function(|_, _: LuaMultiValue| Ok(LuaValue::Nil))?)?;

    // GetCVarDefault(name) -- TSK-593 : le panneau video compare la valeur
    // courante a la valeur d'usine pour savoir s'il doit proposer « Par
    // defaut ». Faute de fichier de configuration d'usine, la valeur courante
    // fait foi.
    let c = cvars.clone();
    globals.set(
        "GetCVarDefault",
        lua.create_function(move |_, name: String| c.get::<LuaValue>(name))?,
    )?;

    // securecall(fonction_ou_nom, ...) -- TSK-593 : dans WoW, appelle sans
    // propager la « taint » des AddOns. Quest3D n'a pas de modele de taint :
    // c'est un appel ordinaire, mais il doit exister, faute de quoi tout
    // `OnLoad` qui s'en sert s'interrompt (les menus deroulants du panneau
    // video, entre autres).
    globals.set(
        "securecall",
        lua.create_function(|lua, mut args: LuaMultiValue| {
            let Some(premier) = args.pop_front() else {
                return Ok(LuaMultiValue::new());
            };
            let f = match premier {
                LuaValue::Function(f) => f,
                LuaValue::String(nom) => lua.globals().get::<LuaFunction>(nom.to_str()?.to_string())?,
                _ => return Ok(LuaMultiValue::new()),
            };
            f.call::<LuaMultiValue>(args)
        })?,
    )?;

    // issecure() -- TSK-593 : pendant de `securecall`. Le code Blizzard s'en
    // sert pour savoir s'il tourne deja hors taint ; sans modele de taint, la
    // reponse est constamment vraie.
    globals.set("issecure", lua.create_function(|_, ()| Ok(true))?)?;

    // TSK-631 : l'infobulle rangeait ses lignes dans un champ `lines` que rien
    // ne lisait. Quand la famille charge le vrai cadre (`GameTooltip.xml`), elle
    // installe `Quest3D_InfobulleRafraichir`, qui reporte ces lignes dans les
    // chaines de police `TextLeftN` du gabarit. Absente, rien ne change : les
    // familles qui n'ont pas de cadre d'infobulle gardent la souche.
    fn rafraichir_infobulle(lua: &Lua, cible: &LuaTable) {
        if let Ok(f) = lua.globals().get::<LuaFunction>("Quest3D_InfobulleRafraichir") {
            let _ = f.call::<()>(cible.clone());
        }
    }

    // TSK-632 : les lignes d'une infobulle d'objet. Chez Blizzard c'est du C,
    // mais les libelles et les couleurs de qualite vivent dans le Lua
    // (`GlobalStrings.lua`, `ITEM_QUALITY_COLORS` construit depuis
    // `GetItemQualityColor`). On les lit la plutot que d'en recopier une
    // deuxieme version ici : deux exemplaires de la meme phrase finissent
    // toujours par diverger, et c'est le Lua qui fait foi.
    //
    // Un champ que le serveur n'a pas envoye ne produit pas de ligne. Une
    // ligne « Niveau d'objet 0 » serait un mensonge de plus, pas une
    // information de moins.
    fn ecrire_les_lignes_d_objet(
        lua: &Lua,
        infobulle: &LuaTable,
        item: &crate::state::ItemData,
        modele: Option<&crate::state::ItemTemplate>,
        porte: bool,
        duree_restante: Option<f64>,
    ) -> LuaResult<()> {
        let globals = lua.globals();
        let add: LuaFunction = infobulle.get("AddLine")?;
        let formate = |gabarit: &str, args: LuaMultiValue| -> Option<String> {
            let chaine: LuaTable = globals.get("string").ok()?;
            let format: LuaFunction = chaine.get("format").ok()?;
            let mut tous = LuaMultiValue::new();
            tous.push_back(LuaValue::String(lua.create_string(gabarit).ok()?));
            tous.extend(args);
            format.call::<String>(tous).ok()
        };
        // TSK-750 : `GetItem` et la comparaison retrouvent l'objet decrit ici.
        let ident = lua.create_table()?;
        ident.set("id", item.id)?;
        ident.set("name", item.name.clone())?;
        ident.set("quality", item.quality)?;
        ident.set("equipped", porte)?;
        infobulle.set("__item", ident)?;
        // TSK-750 : marque la derniere ligne ecrite pour que la comparaison
        // sache quelle valeur elle porte (`cmp` = nature, `val` = valeur).
        let etiquette = |cle: &str, valeur: f64| -> LuaResult<()> {
            let lignes: LuaTable = infobulle.get("lines")?;
            let n = lignes.raw_len();
            if n > 0 {
                let ligne: LuaTable = lignes.get(n)?;
                ligne.set("cmp", cle)?;
                ligne.set("val", valeur)?;
            }
            Ok(())
        };

        let (r, g, b) = globals
            .get::<LuaTable>("ITEM_QUALITY_COLORS")
            .ok()
            .and_then(|couleurs| couleurs.get::<LuaTable>(item.quality as i64).ok())
            .and_then(|c| Some((c.get("r").ok()?, c.get("g").ok()?, c.get("b").ok()?)))
            .unwrap_or((1.0f32, 1.0f32, 1.0f32));
        add.call::<()>((infobulle.clone(), item.name.clone(), r, g, b))?;
        // TSK-750 : chaine de `GlobalStrings.lua`, ecrite en blanc ou dans la couleur demandee.
        let ligne_globale = |cle: &str, (r, g, b): (f32, f32, f32)| -> LuaResult<()> {
            if let Ok(texte) = globals.get::<String>(cle) {
                add.call::<()>((infobulle.clone(), texte, r, g, b))?;
            }
            Ok(())
        };
        const BLANC: (f32, f32, f32) = (1.0, 1.0, 1.0);
        const VERT: (f32, f32, f32) = (0.0, 1.0, 0.0);
        const ROUGE: (f32, f32, f32) = (1.0, 0.125, 0.125);
        const OR: (f32, f32, f32) = (1.0, 0.82, 0.0);
        if let Some(m) = modele {
            // Heroique, liaison, unicite : sous le nom, dans l'ordre du client 3.3.5.
            if m.drapeaux & 0x8 != 0 {
                ligne_globale("ITEM_HEROIC", VERT)?;
            }
            if let Some(cle) = cle_de_liaison(m) {
                ligne_globale(cle, BLANC)?;
            }
            if m.nombre_max == Some(1) {
                ligne_globale("ITEM_UNIQUE", BLANC)?;
            }
        }

        if let (Some(niveau), Ok(gabarit)) = (item.item_level, globals.get::<String>("ITEM_LEVEL")) {
            if let Some(texte) = formate(&gabarit, LuaMultiValue::from_vec(vec![LuaValue::Integer(niveau as mlua::Integer)])) {
                add.call::<()>((infobulle.clone(), texte, 1.0f32, 1.0f32, 1.0f32))?;
            }
        }

        if let Some(m) = modele {
            // Emplacement (« Main Hand », « Chest »...) et, a droite, le type d'arme ou d'armure
            // (`ItemSubClass.dbc` : « Sword », « Plate ») ; rien a droite pour une armure « divers ».
            if let Some(cle) = cle_d_emplacement(m.inventory_type) {
                if let Ok(texte) = globals.get::<String>(cle) {
                    let droite = m
                        .nom_de_sous_classe
                        .clone()
                        .filter(|n| !n.is_empty() && (m.class == 2 || (m.class == 4 && m.subclass != 0)));
                    match droite {
                        Some(type_) => {
                            let double: LuaFunction = infobulle.get("AddDoubleLine")?;
                            double.call::<()>((infobulle.clone(), texte, type_, 1.0f32, 1.0f32, 1.0f32, 1.0f32, 1.0f32, 1.0f32))?;
                        }
                        None => add.call::<()>((infobulle.clone(), texte, 1.0f32, 1.0f32, 1.0f32))?,
                    }
                }
            }
            // Arme : degats et vitesse sur une ligne a deux colonnes, puis degats par seconde.
            if let (Some((min, max)), Some(delai)) = (m.damage, m.delay_ms.filter(|d| *d > 0)) {
                let vitesse = delai as f64 / 1000.0;
                let gabarit_degats = globals.get::<String>("DAMAGE_TEMPLATE").unwrap_or_else(|_| "%d - %d Damage".into());
                let degats = formate(
                    &gabarit_degats,
                    LuaMultiValue::from_vec(vec![LuaValue::Integer(min.round() as mlua::Integer), LuaValue::Integer(max.round() as mlua::Integer)]),
                );
                let mot = globals.get::<String>("WEAPON_SPEED").unwrap_or_else(|_| "Speed".into());
                let rythme = formate("%s %.2f", LuaMultiValue::from_vec(vec![
                    LuaValue::String(lua.create_string(&mot)?),
                    LuaValue::Number(vitesse),
                ]));
                if let (Some(degats), Some(rythme)) = (degats, rythme) {
                    let double: LuaFunction = infobulle.get("AddDoubleLine")?;
                    double.call::<()>((infobulle.clone(), degats, rythme, 1.0f32, 1.0f32, 1.0f32, 1.0f32, 1.0f32, 1.0f32))?;
                }
                let dps = ((min + max) as f64 / 2.0) / vitesse;
                if let Ok(gabarit) = globals.get::<String>("DPS_TEMPLATE") {
                    if let Some(texte) = formate(&gabarit, LuaMultiValue::from_vec(vec![LuaValue::Number(dps)])) {
                        add.call::<()>((infobulle.clone(), texte, 1.0f32, 1.0f32, 1.0f32))?;
                        etiquette("dps", dps)?;
                    }
                }
            }
            if let Some(armure) = m.armor.filter(|a| *a > 0) {
                if let Ok(gabarit) = globals.get::<String>("ARMOR_TEMPLATE") {
                    if let Some(texte) = formate(&gabarit, LuaMultiValue::from_vec(vec![LuaValue::Integer(armure as mlua::Integer)])) {
                        add.call::<()>((infobulle.clone(), texte, 1.0f32, 1.0f32, 1.0f32))?;
                        etiquette("armor", armure as f64)?;
                    }
                }
            }
            if let (Some(blocage), Ok(gabarit)) = (m.blocage.filter(|b| *b > 0), globals.get::<String>("SHIELD_BLOCK_TEMPLATE")) {
                if let Some(texte) = formate(&gabarit, LuaMultiValue::from_vec(vec![LuaValue::Integer(blocage as mlua::Integer)])) {
                    add.call::<()>((infobulle.clone(), texte, 1.0f32, 1.0f32, 1.0f32))?;
                }
            }
        }

        // Les caracteristiques, dans l'ordre ou le serveur les envoie : c'est
        // celui du modele, et le client ne le rearrange pas non plus. Blanches,
        // comme dans le client ; la comparaison les passe en vert ou en rouge.
        for (type_stat, valeur) in &item.stats {
            let Some(cle) = cle_de_caracteristique(*type_stat) else { continue };
            let Ok(gabarit) = globals.get::<String>(cle) else { continue };
            // `%c%d Agility` : le premier format est le signe, en caractere.
            let signe = if *valeur < 0 { '-' } else { '+' } as u32;
            let args = if gabarit.contains("%c") {
                vec![LuaValue::Integer(signe as mlua::Integer), LuaValue::Integer(valeur.unsigned_abs() as mlua::Integer)]
            } else {
                vec![LuaValue::Integer(*valeur as mlua::Integer)]
            };
            if let Some(texte) = formate(&gabarit, LuaMultiValue::from_vec(args)) {
                add.call::<()>((infobulle.clone(), texte, 1.0f32, 1.0f32, 1.0f32))?;
                etiquette(&format!("stat{type_stat}"), *valeur as f64)?;
            }
        }

        // TSK-750 : resistances (`+10 Fire Resistance`), ou une seule ligne quand les cinq ecoles
        // hors sacre portent la meme valeur (`+5 to All Resistances`), comme le client.
        if let Some(m) = modele {
            let r = m.resistances;
            let signe = |v: i32| LuaValue::Integer(if v < 0 { '-' } else { '+' } as mlua::Integer);
            let toutes = r[1] != 0 && r[1..].iter().all(|v| *v == r[1]);
            if toutes {
                if let Ok(gabarit) = globals.get::<String>("ITEM_RESIST_ALL") {
                    let args = vec![signe(r[1]), LuaValue::Integer(r[1].unsigned_abs() as mlua::Integer)];
                    if let Some(texte) = formate(&gabarit, LuaMultiValue::from_vec(args)) {
                        add.call::<()>((infobulle.clone(), texte, 1.0f32, 1.0f32, 1.0f32))?;
                    }
                }
            }
            if let Ok(gabarit) = globals.get::<String>("ITEM_RESIST_SINGLE") {
                for (i, v) in r.iter().enumerate() {
                    if *v == 0 || (toutes && i > 0) {
                        continue;
                    }
                    let Ok(ecole) = globals.get::<String>(format!("SPELL_SCHOOL{}_CAP", i + 1)) else { continue };
                    let args = vec![signe(*v), LuaValue::Integer(v.unsigned_abs() as mlua::Integer), LuaValue::String(lua.create_string(&ecole)?)];
                    if let Some(texte) = formate(&gabarit, LuaMultiValue::from_vec(args)) {
                        add.call::<()>((infobulle.clone(), texte, 1.0f32, 1.0f32, 1.0f32))?;
                        etiquette(&format!("res{}", i + 1), *v as f64)?;
                    }
                }
            }
        }

        if let (Some((courante, max)), Ok(gabarit)) =
            (item.durability, globals.get::<String>("DURABILITY_TEMPLATE"))
        {
            let args = vec![LuaValue::Integer(courante as mlua::Integer), LuaValue::Integer(max as mlua::Integer)];
            if let Some(texte) = formate(&gabarit, LuaMultiValue::from_vec(args)) {
                add.call::<()>((infobulle.clone(), texte, 1.0f32, 1.0f32, 1.0f32))?;
            }
        }
        if let Some(m) = modele {
            let joueur: Option<(u32, String)> = globals
                .get::<LuaFunction>("UnitLevel")
                .ok()
                .and_then(|f| f.call::<u32>("player").ok())
                .zip(globals.get::<LuaFunction>("UnitClass").ok().and_then(|f| f.call::<(Option<String>, Option<String>)>("player").ok()).and_then(|(_, j)| j));
            // Classes autorisees (rouge si la classe du joueur n'en est pas).
            if let (Some(masque), Ok(gabarit)) = (m.classes, globals.get::<String>("ITEM_CLASSES_ALLOWED")) {
                const TOUTES: u32 = 0x5FF;
                if masque & TOUTES != TOUTES && masque & TOUTES != 0 {
                    let noms_locaux: Option<LuaTable> = globals.get("LOCALIZED_CLASS_NAMES_MALE").ok();
                    let mut noms = Vec::new();
                    let mut permise = false;
                    for (bit, jeton) in JETONS_DE_CLASSE.iter().enumerate() {
                        if jeton.is_empty() || masque & (1 << bit) == 0 {
                            continue;
                        }
                        permise |= joueur.as_ref().is_some_and(|(_, j)| j == jeton);
                        let nom = noms_locaux.as_ref().and_then(|t| t.get::<String>(*jeton).ok()).unwrap_or_else(|| jeton.to_string());
                        noms.push(nom);
                    }
                    let texte = gabarit.replacen("%s", &noms.join(", "), 1);
                    let (r, g, b) = if permise || joueur.is_none() { BLANC } else { ROUGE };
                    add.call::<()>((infobulle.clone(), texte, r, g, b))?;
                }
            }
            // Niveau requis (rouge si le joueur ne l'a pas).
            if let (Some(niveau), Ok(gabarit)) = (m.required_level.filter(|n| *n > 1), globals.get::<String>("ITEM_MIN_LEVEL")) {
                if let Some(texte) = formate(&gabarit, LuaMultiValue::from_vec(vec![LuaValue::Integer(niveau as mlua::Integer)])) {
                    let (r, g, b) = if joueur.as_ref().is_some_and(|(n, _)| *n < niveau) { ROUGE } else { BLANC };
                    add.call::<()>((infobulle.clone(), texte, r, g, b))?;
                }
            }
            // Effets : « Equip: », « Use: », « Chance on hit: » suivis de la description du sort, en vert.
            for (declencheur, texte) in &m.effets {
                let cle = match declencheur {
                    0 | 5 => "ITEM_SPELL_TRIGGER_ONUSE",
                    1 => "ITEM_SPELL_TRIGGER_ONEQUIP",
                    2 => "ITEM_SPELL_TRIGGER_ONPROC",
                    _ => continue,
                };
                if texte.is_empty() {
                    continue;
                }
                let prefixe = globals.get::<String>(cle).unwrap_or_default();
                add.call::<()>((infobulle.clone(), format!("{prefixe} {texte}"), VERT.0, VERT.1, VERT.2))?;
            }
            if !m.description.is_empty() {
                add.call::<()>((infobulle.clone(), format!("\"{}\"", m.description), OR.0, OR.1, OR.2))?;
            }
        }
        // TSK-994 suite 2 : objet a duree limitee (`SMSG_ITEM_TIME_UPDATE`) : temps restant.
        if let Some(restant) = duree_restante.filter(|r| *r > 0.0) {
            let total = restant.round() as i64;
            let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
            let duree = if h > 0 { format!("{h} h {m} min") } else if m > 0 { format!("{m} min {s} s") } else { format!("{s} s") };
            let gabarit = globals.get::<String>("ITEM_DURATION").unwrap_or_else(|_| "Duration: %s".into());
            let texte = gabarit.replacen("%s", &duree, 1);
            add.call::<()>((infobulle.clone(), texte, 1.0f32, 1.0f32, 1.0f32))?;
        }
        Ok(())
    }

    /// TSK-750 : jeton de classe par bit de `AllowableClass` (bit 0 = classe 1) ; le bit 9 (classe 10)
    /// n'existe pas en 3.3.5.
    const JETONS_DE_CLASSE: [&str; 11] =
        ["WARRIOR", "PALADIN", "HUNTER", "ROGUE", "PRIEST", "DEATHKNIGHT", "SHAMAN", "MAGE", "WARLOCK", "", "DRUID"];

    /// TSK-750 : ligne de liaison du client 3.3.5 (`Bonding` du modele, et le drapeau « lie au compte »
    /// des objets d'heritage, qui l'emporte). L'etat « Soulbound » d'un exemplaire deja lie n'est pas
    /// connu ici (`ITEM_FIELD_FLAGS` non lu) : c'est la regle du modele qui s'ecrit.
    fn cle_de_liaison(m: &crate::state::ItemTemplate) -> Option<&'static str> {
        if m.drapeaux & 0x0800_0000 != 0 {
            return Some("ITEM_BIND_TO_ACCOUNT");
        }
        Some(match m.liaison? {
            1 => "ITEM_BIND_ON_PICKUP",
            2 => "ITEM_BIND_ON_EQUIP",
            3 => "ITEM_BIND_ON_USE",
            4 | 5 => "ITEM_BIND_QUEST",
            _ => return None,
        })
    }

    /// TSK-994 suite 2 : temps restant d'un objet a duree limitee, en secondes.
    fn duree_restante(s: &crate::state::LuaGameState, entree: u32) -> Option<f64> {
        s.durees_objets.get(&entree).map(|fin| fin - f64::from(s.current_time))
    }

    /// TSK-750 : `INVTYPE_*` de `GlobalStrings.lua` pour un type d'emplacement 3.3.5a.
    fn cle_d_emplacement(inventory_type: u32) -> Option<&'static str> {
        Some(match inventory_type {
            1 => "INVTYPE_HEAD", 2 => "INVTYPE_NECK", 3 => "INVTYPE_SHOULDER", 4 => "INVTYPE_BODY",
            5 | 20 => "INVTYPE_CHEST", 6 => "INVTYPE_WAIST", 7 => "INVTYPE_LEGS", 8 => "INVTYPE_FEET",
            9 => "INVTYPE_WRIST", 10 => "INVTYPE_HAND", 11 => "INVTYPE_FINGER", 12 => "INVTYPE_TRINKET",
            13 => "INVTYPE_WEAPON", 14 => "INVTYPE_SHIELD", 15 | 26 => "INVTYPE_RANGED", 16 => "INVTYPE_CLOAK",
            17 => "INVTYPE_2HWEAPON", 19 => "INVTYPE_TABARD", 21 => "INVTYPE_WEAPONMAINHAND",
            22 => "INVTYPE_WEAPONOFFHAND", 23 => "INVTYPE_HOLDABLE", 25 => "INVTYPE_THROWN",
            _ => return None,
        })
    }

    /// TSK-750 : emplacements portes (indices 0..18 de `equipment`, soit les
    /// emplacements 1..19 de `GetInventoryItemID`) qui rivalisent avec ce type.
    fn emplacements_equivalents(inventory_type: u32) -> &'static [usize] {
        match inventory_type {
            1 => &[0], 2 => &[1], 3 => &[2], 4 => &[3], 5 | 20 => &[4], 6 => &[5], 7 => &[6],
            8 => &[7], 9 => &[8], 10 => &[9], 11 => &[10, 11], 12 => &[12, 13],
            13 => &[15, 16], 14 | 22 | 23 => &[16], 15 | 25 | 26 => &[17], 16 => &[14],
            17 | 21 => &[15], 19 => &[18],
            _ => &[],
        }
    }

    /// TSK-750 : l'identifiant d'objet d'un lien `|Hitem:ID:...|h[nom]|h`.
    fn id_du_lien(lien: &str) -> Option<u32> {
        let debut = lien.find("item:")? + 5;
        let chiffres: String = lien[debut..].chars().take_while(|c| c.is_ascii_digit()).collect();
        chiffres.parse().ok()
    }

    /// TSK-750 : declenche `OnTooltipSetItem`, que le client leve apres avoir
    /// ecrit un objet ; c'est lui qui ouvre les infobulles de comparaison.
    fn objet_pose(infobulle: &LuaTable) {
        let Ok(get) = infobulle.get::<LuaFunction>("GetScript") else { return };
        let Ok(Some(f)) = get.call::<Option<LuaFunction>>((infobulle.clone(), "OnTooltipSetItem")) else { return };
        if let Err(e) = f.call::<()>(infobulle.clone()) {
            log::warn!("[infobulle] OnTooltipSetItem : {e}");
        }
    }

    /// TSK-750 : colore les lignes de l'objet survole d'apres l'objet porte :
    /// vert = meilleur, rouge = moins bon, blanc = egal.
    fn colorer_selon_l_objet_porte(
        lua: &Lua,
        survol: &LuaTable,
        porte: &crate::state::ItemData,
        modele_porte: &crate::state::ItemTemplate,
    ) -> LuaResult<()> {
        let valeur_portee = |cle: &str| -> f64 {
            if cle == "armor" {
                return modele_porte.armor.unwrap_or(0) as f64;
            }
            if cle == "dps" {
                return match (modele_porte.damage, modele_porte.delay_ms) {
                    (Some((a, b)), Some(d)) if d > 0 => ((a + b) as f64 / 2.0) / (d as f64 / 1000.0),
                    _ => 0.0,
                };
            }
            if let Some(i) = cle.strip_prefix("res").and_then(|i| i.parse::<usize>().ok()) {
                return modele_porte.resistances.get(i.wrapping_sub(1)).copied().unwrap_or(0) as f64;
            }
            cle.strip_prefix("stat")
                .and_then(|t| t.parse::<u32>().ok())
                .map(|t| porte.stats.iter().filter(|(k, _)| *k == t).map(|(_, v)| *v as f64).sum())
                .unwrap_or(0.0)
        };
        let lignes: LuaTable = survol.get("lines")?;
        for i in 1..=lignes.raw_len() {
            let ligne: LuaTable = lignes.get(i)?;
            let (Some(cle), Some(valeur)) = (ligne.get::<Option<String>>("cmp")?, ligne.get::<Option<f64>>("val")?) else { continue };
            let portee = valeur_portee(&cle);
            let (r, g, b) = if valeur > portee + 1e-6 {
                (0.0f32, 1.0f32, 0.0f32)
            } else if valeur < portee - 1e-6 {
                (1.0, 0.0, 0.0)
            } else {
                (1.0, 1.0, 1.0)
            };
            ligne.set("r", r)?;
            ligne.set("g", g)?;
            ligne.set("b", b)?;
        }
        rafraichir_infobulle(lua, survol);
        Ok(())
    }

    /// TSK-632 -- les identifiants `ITEM_MOD_*` de 3.3.5a vers la chaine de
    /// `GlobalStrings.lua` qui les nomme. Un identifiant inconnu ne produit
    /// pas de ligne : mieux vaut une caracteristique manquante qu'une
    /// caracteristique mal nommee.
    fn cle_de_caracteristique(type_stat: u32) -> Option<&'static str> {
        Some(match type_stat {
            0 => "ITEM_MOD_MANA",
            1 => "ITEM_MOD_HEALTH",
            3 => "ITEM_MOD_AGILITY",
            4 => "ITEM_MOD_STRENGTH",
            5 => "ITEM_MOD_INTELLECT",
            6 => "ITEM_MOD_SPIRIT",
            7 => "ITEM_MOD_STAMINA",
            12 => "ITEM_MOD_DEFENSE_SKILL_RATING",
            13 => "ITEM_MOD_DODGE_RATING",
            14 => "ITEM_MOD_PARRY_RATING",
            15 => "ITEM_MOD_BLOCK_RATING",
            31 => "ITEM_MOD_HIT_RATING",
            32 => "ITEM_MOD_CRIT_RATING",
            35 => "ITEM_MOD_RESILIENCE_RATING",
            36 => "ITEM_MOD_HASTE_RATING",
            37 => "ITEM_MOD_EXPERTISE_RATING",
            38 => "ITEM_MOD_ATTACK_POWER",
            43 => "ITEM_MOD_MANA_REGENERATION",
            44 => "ITEM_MOD_ARMOR_PENETRATION_RATING",
            45 => "ITEM_MOD_SPELL_POWER",
            _ => return None,
        })
    }

    // 10. Instance globale GameTooltip
    let game_tooltip = lua.create_table()?;
    game_tooltip.set("name", "GameTooltip")?;
    game_tooltip.set("__name", "GameTooltip")?;
    game_tooltip.set("lines", lua.create_table()?)?;
    // TSK-587 : le vrai `ContainerFrame_Update` demande à l'infobulle qui la
    // possède, pour ne rafraîchir que la case survolée. Sans `GetOwner`, la
    // mise à jour d'un sac s'arrêtait sur une erreur dès la première ligne.
    game_tooltip.set("SetOwner", lua.create_function(|_, (this, owner, anchor): (LuaTable, LuaValue, Option<String>)| {
        this.set("owner", owner.clone())?;
        this.set("__ancre", anchor.clone())?;
        // TSK-631 : ancrer l'infobulle a son proprietaire. Sans cela elle est
        // bien remplie et bien affichee, mais sans point : la mise en page la
        // pose en bas a gauche de l'ecran, loin de ce qu'elle decrit.
        //
        // Correspondances de l'API `GameTooltip:SetOwner` (ancrage -> point de
        // l'infobulle et point du proprietaire), documentees sur Warcraft Wiki.
        let ancre = anchor.unwrap_or_else(|| "ANCHOR_RIGHT".into());
        if ancre == "ANCHOR_PRESERVE" {
            return Ok(());
        }
        let (point, relatif) = match ancre.as_str() {
            "ANCHOR_TOPLEFT" => ("BOTTOMLEFT", "TOPLEFT"),
            "ANCHOR_TOPRIGHT" => ("BOTTOMRIGHT", "TOPRIGHT"),
            "ANCHOR_BOTTOMLEFT" => ("TOPLEFT", "BOTTOMLEFT"),
            "ANCHOR_BOTTOMRIGHT" => ("TOPRIGHT", "BOTTOMRIGHT"),
            "ANCHOR_LEFT" => ("RIGHT", "LEFT"),
            "ANCHOR_TOP" => ("BOTTOM", "TOP"),
            "ANCHOR_BOTTOM" => ("TOP", "BOTTOM"),
            // Le curseur n'est pas un cadre : on se range a cote du
            // proprietaire, ou le curseur se trouve de toute facon.
            "ANCHOR_CURSOR" => ("TOPLEFT", "BOTTOMRIGHT"),
            _ => ("LEFT", "RIGHT"),
        };
        if let Ok(vider) = this.get::<LuaFunction>("ClearAllPoints") {
            let _ = vider.call::<()>(this.clone());
        }
        // `ANCHOR_NONE` veut dire que l'appelant place l'infobulle lui-meme :
        // les ancres sont purgees, et le `SetPoint` qui suit fait foi.
        if ancre == "ANCHOR_NONE" || !matches!(owner, LuaValue::Table(_)) {
            return Ok(());
        }
        if let Ok(poser) = this.get::<LuaFunction>("SetPoint") {
            let _ = poser.call::<()>((this.clone(), point, owner, relatif, 0.0f32, 0.0f32));
        }
        Ok(())
    })?)?;
    game_tooltip.set("GetOwner", lua.create_function(|_, this: LuaTable| this.get::<LuaValue>("owner"))?)?;
    // TSK-750 : `GameTooltip_ShowCompareItem` lit le type d'ancrage de
    // l'infobulle (« ANCHOR_RIGHT »...) pour decider de quel cote poser celles
    // de comparaison, et peut le faire glisser. `SetOwner` le retient.
    game_tooltip.set("GetAnchorType", lua.create_function(|_, this: LuaTable| this.get::<LuaValue>("__ancre"))?)?;
    game_tooltip.set("SetAnchorType", lua.create_function(|_, (this, ancre, x, y): (LuaTable, Option<String>, Option<f32>, Option<f32>)| {
        this.set("__ancre", ancre)?;
        this.set("__ancre_x", x.unwrap_or(0.0))?;
        this.set("__ancre_y", y.unwrap_or(0.0))?;
        Ok(())
    })?)?;
    // TSK-542 : `GameTooltip:IsOwned(cadre)` demande si l'infobulle appartient
    // encore a ce cadre. `UIParent.lua` l'appelle dans `ShowUIPanel`, donc dans
    // l'`OnLoad` de `CharacterFrame` : absente, elle interrompait le montage de
    // la fiche de personnage.
    game_tooltip.set("IsOwned", lua.create_function(|_, (this, cadre): (LuaTable, LuaValue)| {
        Ok(match (this.get::<LuaValue>("owner")?, cadre) {
            (LuaValue::Table(proprietaire), LuaValue::Table(candidat)) => proprietaire == candidat,
            _ => false,
        })
    })?)?;
    // TSK-548 : les composantes sont prises telles que le client les prend.
    // `InboxFrameItem_OnEnter` appelle `AddLine(ENCLOSED_MONEY, "", 1, 1, 1)` :
    // la chaine vide tient la place du rouge et le client la lit comme 0 ;
    // exiger un nombre faisait echouer l'infobulle de tout courrier d'argent.
    game_tooltip.set("AddLine", lua.create_function(|lua, (this, text, r, g, b, enroule): (LuaTable, Option<String>, LuaValue, LuaValue, LuaValue, LuaValue)| {
        let composante = |v: &LuaValue| match v {
            LuaValue::Integer(i) => *i as f32,
            LuaValue::Number(n) => *n as f32,
            LuaValue::String(s) => s.to_str().ok().and_then(|t| t.trim().parse::<f32>().ok()).unwrap_or(0.0),
            _ => 1.0,
        };
        let lines: LuaTable = this.get("lines")?;
        let count = lines.raw_len();
        let line_tbl = lua.create_table()?;
        line_tbl.set("text", text.unwrap_or_default())?;
        line_tbl.set("r", composante(&r))?;
        line_tbl.set("g", composante(&g))?;
        line_tbl.set("b", composante(&b))?;
        // Le cinquieme parametre du client : la ligne passe a la ligne au lieu
        // d'elargir l'infobulle.
        line_tbl.set("wrap", matches!(enroule, LuaValue::Boolean(true)))?;
        lines.set(count + 1, line_tbl)?;
        rafraichir_infobulle(lua, &this);
        Ok(())
    })?)?;
    #[allow(clippy::type_complexity)] // TSK-1417 : arguments Lua de AddDoubleLine, type conserve
    game_tooltip.set("AddDoubleLine", lua.create_function(|lua, (this, l_text, r_text, lr, lg, lb, rr, rg, rb): (LuaTable, String, String, Option<f32>, Option<f32>, Option<f32>, Option<f32>, Option<f32>, Option<f32>)| {
        let lines: LuaTable = this.get("lines")?;
        let count = lines.raw_len();
        let line_tbl = lua.create_table()?;
        line_tbl.set("text", l_text)?;
        line_tbl.set("r", lr.unwrap_or(1.0))?;
        line_tbl.set("g", lg.unwrap_or(1.0))?;
        line_tbl.set("b", lb.unwrap_or(1.0))?;
        line_tbl.set("right_text", r_text)?;
        line_tbl.set("right_r", rr.unwrap_or(1.0))?;
        line_tbl.set("right_g", rg.unwrap_or(1.0))?;
        line_tbl.set("right_b", rb.unwrap_or(1.0))?;
        lines.set(count + 1, line_tbl)?;
        rafraichir_infobulle(lua, &this);
        Ok(())
    })?)?;
    // TSK-632 : `NumLines` est une fonction C chez Blizzard, pas du Lua. Le
    // code de la famille s'en sert pour savoir si l'infobulle a quelque chose
    // a montrer (`GameTooltip_OnUpdate`, `ContainerFrameItemButton_OnEnter`).
    // TSK-548 : largeur minimale d'une infobulle, que `SetTooltipMoney` elargit
    // pour loger un montant (courrier d'argent, prix de vente).
    game_tooltip.set("GetMinimumWidth", lua.create_function(|_, this: LuaTable| {
        Ok(this.get::<Option<f32>>("__largeurMinimale")?.unwrap_or(0.0))
    })?)?;
    game_tooltip.set("SetMinimumWidth", lua.create_function(|_, (this, l): (LuaTable, f32)| {
        this.set("__largeurMinimale", l)
    })?)?;
    game_tooltip.set("NumLines", lua.create_function(|_, this: LuaTable| {
        Ok(this.get::<LuaTable>("lines")?.raw_len())
    })?)?;
    // TSK-750 : `GetItem` rend (nom, lien) de l'objet decrit, comme le client ;
    // `GameTooltip_ShowCompareItem` s'arrete des qu'il n'y a pas de lien.
    game_tooltip.set("GetItem", lua.create_function(|lua, this: LuaTable| {
        let Some(ident) = this.get::<Option<LuaTable>>("__item")? else { return Ok(LuaMultiValue::new()) };
        let (id, nom): (u32, String) = (ident.get("id")?, ident.get("name")?);
        let lien = format!("|cffffffff|Hitem:{id}:0:0:0:0:0:0:0:0|h[{nom}]|h|r");
        Ok(LuaMultiValue::from_vec(vec![LuaValue::String(lua.create_string(&nom)?), LuaValue::String(lua.create_string(&lien)?)]))
    })?)?;
    game_tooltip.set("IsEquippedItem", lua.create_function(|_, this: LuaTable| {
        Ok(this.get::<Option<LuaTable>>("__item")?.and_then(|i| i.get::<bool>("equipped").ok()).unwrap_or(false))
    })?)?;
    // TSK-750 : `ShoppingTooltipN:SetHyperlinkCompareItem(lien, n, maj, survol)`.
    // Ecrit l'objet porte du meme emplacement (le n-ieme : deux anneaux, deux
    // bijoux, deux armes a une main) sous « Actuellement equipe » ; pour le
    // premier, colore aussi les lignes de l'objet survole (vert meilleur,
    // rouge moins bon). Rend faux quand il n'y a rien a comparer.
    let st_cmp = state.clone();
    game_tooltip.set("SetHyperlinkCompareItem", lua.create_function(move |lua, (this, lien, index, _maj, survol): (LuaTable, String, Option<usize>, LuaValue, Option<LuaTable>)| {
        let Some(id) = id_du_lien(&lien) else { return Ok(false) };
        // Un objet deja porte n'est pas compare a lui-meme.
        if let Some(survol) = survol.as_ref() {
            if survol.get::<Option<LuaTable>>("__item")?.and_then(|i| i.get::<bool>("equipped").ok()).unwrap_or(false) {
                return Ok(false);
            }
        }
        let (porte, modele_porte) = {
            let s = st_cmp.read();
            let Some(modele) = s.item_templates.get(&id) else { return Ok(false) };
            let portes: Vec<&crate::state::ItemData> = emplacements_equivalents(modele.inventory_type)
                .iter()
                .filter_map(|i| s.equipment.get(*i).and_then(|o| o.as_ref()))
                .collect();
            let Some(porte) = portes.get(index.unwrap_or(1).saturating_sub(1)).copied() else { return Ok(false) };
            let Some(modele_porte) = s.item_templates.get(&porte.id) else { return Ok(false) };
            (porte.clone(), modele_porte.clone())
        };
        let clear_fn: LuaFunction = this.get("ClearLines")?;
        let _ = clear_fn.call::<()>(this.clone());
        let show_fn: LuaFunction = this.get("Show")?;
        let _ = show_fn.call::<()>(this.clone());
        let entete = lua.globals().get::<String>("CURRENTLY_EQUIPPED").unwrap_or_else(|_| "Currently Equipped".into());
        let add: LuaFunction = this.get("AddLine")?;
        add.call::<()>((this.clone(), entete, 0.5f32, 0.5f32, 0.5f32))?;
        ecrire_les_lignes_d_objet(lua, &this, &porte, Some(&modele_porte), true, None)?;
        if index.unwrap_or(1) == 1 {
            if let Some(survol) = survol {
                colorer_selon_l_objet_porte(lua, &survol, &porte, &modele_porte)?;
            }
        }
        Ok(true)
    })?)?;
    game_tooltip.set("ClearLines", lua.create_function(|lua, this: LuaTable| {
        this.set("__item", LuaValue::Nil)?;
        this.set("lines", lua.create_table()?)?;
        rafraichir_infobulle(lua, &this);
        Ok(())
    })?)?;
    let st_tt = state.clone();
    game_tooltip.set("SetBagItem", lua.create_function(move |lua, (this, bag_id, slot_id): (LuaTable, i32, u32)| {
        // TSK-545 : la banque est le conteneur -1.
        let bag_id = crate::state::cle_de_sac(bag_id);
        let clear_fn: LuaFunction = this.get("ClearLines")?;
        let _ = clear_fn.call::<()>(this.clone());
        let s = st_tt.read();
        if let Some(slots) = s.bags.get(&bag_id) {
            let idx = (slot_id.saturating_sub(1)) as usize;
            if let Some(Some(item)) = slots.get(idx) {
                // TSK-625/631 : dans le client, `SetBagItem` est une fonction C
                // qui affiche l'infobulle elle-meme. `ContainerFrameItemButton_OnEnter`
                // ne rappelle `Show` que dans ses branches de reparation ou de
                // vente : sans cet affichage, aucun survol de sac n'en montrerait.
                //
                // TSK-636 : l'affichage vient **avant** l'ecriture.
                // `Quest3D_InfobulleRafraichir` ne reporte une ligne dans sa
                // chaine de police que si le cadre est affiche : ecrire puis
                // montrer laissait les huit chaines vides jusqu'au survol
                // suivant.
                let show_fn: LuaFunction = this.get("Show")?;
                let _ = show_fn.call::<()>(this.clone());
                ecrire_les_lignes_d_objet(lua, &this, item, s.item_templates.get(&item.id), false, duree_restante(&s, item.id))?;
                drop(s);
                objet_pose(&this);
            }
        }
        Ok(())
    })?)?;
    // TSK-546 : `MerchantItemButton_OnEnter` decrit l'article survole. Memes
    // lignes qu'un objet de sac, depuis le modele quand le serveur l'a decrit.
    let st_marchand = state.clone();
    game_tooltip.set("SetMerchantItem", lua.create_function(move |lua, (this, index): (LuaTable, usize)| {
        let clear_fn: LuaFunction = this.get("ClearLines")?;
        let _ = clear_fn.call::<()>(this.clone());
        let s = st_marchand.read();
        let Some(a) = index.checked_sub(1).and_then(|i| s.marchand.get(i)) else { return Ok(()) };
        let modele = s.item_templates.get(&a.entree);
        let item = crate::state::ItemData {
            id: a.entree,
            name: a.nom.clone(),
            icon: a.icone.clone(),
            count: a.lot,
            quality: modele.map_or(1, |m| m.quality),
            item_level: modele.and_then(|m| m.item_level),
            required_level: modele.and_then(|m| m.required_level),
            stats: modele.map(|m| m.stats.clone()).unwrap_or_default(),
            ..Default::default()
        };
        let modele_clone = modele.cloned();
        let restant = duree_restante(&s, item.id);
        drop(s);
        let show_fn: LuaFunction = this.get("Show")?;
        let _ = show_fn.call::<()>(this.clone());
        ecrire_les_lignes_d_objet(lua, &this, &item, modele_clone.as_ref(), false, restant)?;
        objet_pose(&this);
        Ok(())
    })?)?;
    // TSK-548 : la piece jointe d'un envoi, depuis sa case de sac.
    let st_envoi = state.clone();
    game_tooltip.set("SetSendMailItem", lua.create_function(move |lua, (this, n): (LuaTable, usize)| {
        let clear_fn: LuaFunction = this.get("ClearLines")?;
        let _ = clear_fn.call::<()>(this.clone());
        let s = st_envoi.read();
        let objet = n
            .checked_sub(1)
            .and_then(|i| s.courrier_pieces.get(i).copied().flatten())
            .and_then(|(sac, case)| s.bags.get(&sac)?.get(case.checked_sub(1)? as usize).cloned().flatten());
        drop(s);
        let Some(item) = objet else { return Ok(false) };
        let (modele, restant) = {
            let s = st_envoi.read();
            (s.item_templates.get(&item.id).cloned(), duree_restante(&s, item.id))
        };
        let show_fn: LuaFunction = this.get("Show")?;
        let _ = show_fn.call::<()>(this.clone());
        ecrire_les_lignes_d_objet(lua, &this, &item, modele.as_ref(), false, restant)?;
        objet_pose(&this);
        Ok(true)
    })?)?;
    // TSK-548 : `InboxFrameItem_OnEnter` decrit la premiere piece jointe.
    let st_boite = state.clone();
    game_tooltip.set("SetInboxItem", lua.create_function(move |lua, (this, index, n): (LuaTable, usize, Option<usize>)| {
        let clear_fn: LuaFunction = this.get("ClearLines")?;
        let _ = clear_fn.call::<()>(this.clone());
        let s = st_boite.read();
        let Some(o) = index.checked_sub(1).and_then(|i| s.courriers.get(i)).and_then(|l| l.objets.get(n.unwrap_or(1).checked_sub(1)?)).cloned() else {
            return Ok(false);
        };
        drop(s);
        let item = crate::state::ItemData { name: o.0, icon: o.1, count: o.2, quality: o.3, ..Default::default() };
        let show_fn: LuaFunction = this.get("Show")?;
        let _ = show_fn.call::<()>(this.clone());
        ecrire_les_lignes_d_objet(lua, &this, &item, None, false, None)?;
        Ok(true)
    })?)?;
    // TSK-577 : `ActionButton_SetTooltip` (ActionButton.lua) appelle
    // `GameTooltip:SetAction(self.action)` au survol d'un bouton d'action.
    // Sans cette méthode, l'`OnEnter` levait une erreur d'exécution Lua.
    let st_action = state.clone();
    game_tooltip.set("SetAction", lua.create_function(move |_, (this, slot): (LuaTable, u32)| {
        let clear_fn: LuaFunction = this.get("ClearLines")?;
        let _ = clear_fn.call::<()>(this.clone());
        let s = st_action.read();
        if let Some(action) = s.action_slots.get(&slot) {
            if !action.name.is_empty() {
                let add_fn: LuaFunction = this.get("AddLine")?;
                let _ = add_fn.call::<()>((this.clone(), action.name.clone(), 1.0f32, 1.0f32, 1.0f32));
            }
        }
        Ok(())
    })?)?;
    // TSK-632 : les memes lignes pour une piece portee. `PaperDollItemSlotButton_OnEnter`
    // passe par ici, et vidait l'infobulle au lieu de la remplir.
    let st_equip = state.clone();
    game_tooltip.set("SetInventoryItem", lua.create_function(move |lua, (this, unit, slot): (LuaTable, String, u32)| {
        let clear_fn: LuaFunction = this.get("ClearLines")?;
        let _ = clear_fn.call::<()>(this.clone());
        let s = st_equip.read();
        let idx = slot.saturating_sub(1) as usize;
        let item_opt = if unit != "player" && !unit.is_empty() {
            s.inspect.equipment.get(idx).and_then(|item| item.as_ref())
        } else if let Some((_, conteneur)) = crate::api::item::sac_de_l_emplacement(slot) {
            // TSK-589 : un emplacement de sac decrit le sac porte.
            s.sacs_portes.get(&conteneur)
        } else {
            s.equipment.get(idx).and_then(|item| item.as_ref())
        };
        if let Some(item) = item_opt {
            // TSK-636 : afficher avant d'ecrire, comme pour `SetBagItem`.
            let show_fn: LuaFunction = this.get("Show")?;
            let _ = show_fn.call::<()>(this.clone());
            let est_le_joueur = unit == "player" || unit.is_empty();
            ecrire_les_lignes_d_objet(lua, &this, item, s.item_templates.get(&item.id), est_le_joueur, duree_restante(&s, item.id))?;
            drop(s);
            objet_pose(&this);
            // TSK-636 : `hasItem`, que `PaperDollItemSlotButton_OnEnter` lit
            // juste apres. Sans retour, il concluait « pas d'objet » et
            // remplacait les lignes qu'on vient d'ecrire par le seul nom de
            // l'emplacement -- « Main Hand » a la place du baton. Le meme
            // reflexe existe pour les boutons de sacs de la banque.
            // (WoWee `lua_Tooltip_SetInventoryItem` rend ce booleen aussi.)
            return Ok(true);
        }
        Ok(false)
    })?)?;
    // TSK-761 (journal du joueur) : l'infobulle d'une aura, que `BuffButton_OnEnter` et `AuraButton_OnUpdate`
    // demandent a chaque survol et a chaque image. Nom, puis temps restant s'il y en a un.
    for (nom, genre) in [("SetUnitAura", ""), ("SetUnitBuff", "HELPFUL"), ("SetUnitDebuff", "HARMFUL")] {
        game_tooltip.set(nom, lua.create_function(move |lua, (this, unit, index, filtre): (LuaTable, String, LuaValue, Option<String>)| {
            let clear_fn: LuaFunction = this.get("ClearLines")?;
            let _ = clear_fn.call::<()>(this.clone());
            let filtre = filtre.unwrap_or_else(|| genre.to_string());
            let unit_aura: LuaFunction = lua.globals().get("UnitAura")?;
            let r: LuaMultiValue = unit_aura.call((unit, index, filtre))?;
            let mut v = r.into_iter();
            let Some(LuaValue::String(nom_aura)) = v.next() else { return Ok(()) };
            // Une ligne posee sur un cadre cache n'atteint pas sa chaine de police : afficher avant d'ecrire.
            let show_fn: LuaFunction = this.get("Show")?;
            let _ = show_fn.call::<()>(this.clone());
            let add_fn: LuaFunction = this.get("AddLine")?;
            let _ = add_fn.call::<()>((this.clone(), nom_aura.to_str()?.to_string(), 1.0f32, 1.0f32, 1.0f32));
            // rang, icone, charges, type, duree, fin
            let (duree, fin) = (v.nth(4), v.next());
            // Sort de l'aura : 11e retour de `UnitAura` (apres lanceur, volable, regroupement).
            let sort = v.nth(3).and_then(|s| s.as_u32());
            if let (Some(d), Some(f)) = (duree.and_then(|d| d.as_f64()), fin.and_then(|f| f.as_f64())) {
                if d > 0.0 {
                    let maintenant: f64 = lua
                        .globals()
                        .get::<LuaFunction>("GetTime")
                        .and_then(|g| g.call::<f64>(()))
                        .unwrap_or(0.0);
                    let reste = (f - maintenant).max(0.0).round() as i64;
                    let _ = add_fn.call::<()>((this.clone(), format!("{reste} sec restantes"), 1.0f32, 0.82f32, 0.0f32));
                }
            }
            // La description du sort, jetons remplaces (« augmente les degats de 3 % »).
            if let Some(d) = sort.and_then(crate::state::description_du_sort) {
                let _ = add_fn.call::<()>((this.clone(), d.to_string(), 1.0f32, 0.82f32, 0.0f32));
            }
            Ok(())
        })?)?;
    }
    game_tooltip.set("SetText", lua.create_function(|_, (this, text, r, g, b): (LuaTable, String, Option<f32>, Option<f32>, Option<f32>)| {
        let clear_fn: LuaFunction = this.get("ClearLines")?;
        let _ = clear_fn.call::<()>(this.clone());
        let add_fn: LuaFunction = this.get("AddLine")?;
        let _ = add_fn.call::<()>((this, text, r.unwrap_or(1.0), g.unwrap_or(1.0), b.unwrap_or(1.0)));
        Ok(())
    })?)?;
    // `AppendText` prolonge la dernière ligne au lieu d'en ouvrir une nouvelle.
    // `BagSlotButton_OnEnter` y accroche le raccourci clavier de l'emplacement.
    game_tooltip.set("AppendText", lua.create_function(|lua, (this, text): (LuaTable, String)| {
        let lines: LuaTable = this.get("lines")?;
        let last = lines.raw_len();
        if last > 0 {
            let line: LuaTable = lines.get(last)?;
            let current: String = line.get("text").unwrap_or_default();
            line.set("text", format!("{current}{text}"))?;
        }
        rafraichir_infobulle(lua, &this);
        Ok(())
    })?)?;
    game_tooltip.set("Show", lua.create_function(|lua, this: LuaTable| {
        this.set("isShown", true)?;
        rafraichir_infobulle(lua, &this);
        Ok(())
    })?)?;
    game_tooltip.set("Hide", lua.create_function(|lua, this: LuaTable| {
        this.set("isShown", false)?;
        let clear_fn: LuaFunction = this.get("ClearLines")?;
        let _ = clear_fn.call::<()>(this.clone());
        rafraichir_infobulle(lua, &this);
        Ok(())
    })?)?;
    // TSK-727 : `UnitFrame_OnLeave` appelle `GameTooltip:FadeOut()`. Pas
    // d'animation de fondu ici : l'infobulle se retire d'un coup, comme `Hide`.
    game_tooltip.set("FadeOut", lua.create_function(|_, this: LuaTable| {
        this.call_method::<()>("Hide", ())
    })?)?;
    game_tooltip.set("IsShown", lua.create_function(|_, this: LuaTable| this.get::<bool>("isShown").or(Ok(false)))?)?;

    // TSK-934 : scripts de l'infobulle (`OnTooltipSetUnit`, `OnTooltipSetItem`, `OnShow`...),
    // que les addons posent par `SetScript` / `HookScript` et que `SetUnit` declenche.
    game_tooltip.set("__scripts", lua.create_table()?)?;
    game_tooltip.set("frameType", "GameTooltip")?;
    game_tooltip.set("GetObjectType", lua.create_function(|_, _t: LuaTable| Ok("GameTooltip"))?)?;
    game_tooltip.set("HasScript", lua.create_function(|_, (_t, nom): (LuaTable, String)| {
        // Les scripts propres a l'infobulle et ceux de tout cadre (`OnSizeChanged`, `OnEnter`...).
        Ok(nom.starts_with("OnTooltip") || nom.starts_with("On"))
    })?)?;
    game_tooltip.set("SetScript", lua.create_function(|_, (t, nom, f): (LuaTable, String, Option<LuaFunction>)| {
        t.get::<LuaTable>("__scripts")?.set(nom, f)
    })?)?;
    game_tooltip.set("GetScript", lua.create_function(|_, (t, nom): (LuaTable, String)| {
        t.get::<LuaTable>("__scripts")?.get::<Option<LuaFunction>>(nom)
    })?)?;
    game_tooltip.set("HookScript", lua.create_function(|lua, (t, nom, hook): (LuaTable, String, LuaFunction)| {
        let scripts: LuaTable = t.get("__scripts")?;
        let nouveau = match scripts.get::<Option<LuaFunction>>(nom.as_str())? {
            Some(orig) => lua.create_function(move |_, args: LuaMultiValue| {
                orig.call::<()>(args.clone())?;
                hook.call::<()>(args)
            })?,
            None => hook,
        };
        scripts.set(nom, nouveau)
    })?)?;
    game_tooltip.set("GetUnit", lua.create_function(|_, t: LuaTable| {
        let unit: Option<String> = t.get("__unit")?;
        let nom: Option<String> = t.get("__unitName")?;
        Ok((nom, unit))
    })?)?;
    game_tooltip.set("SetUnit", lua.create_function(|lua, (t, unit): (LuaTable, String)| {
        let clear: LuaFunction = t.get("ClearLines")?;
        let _ = clear.call::<()>(t.clone());
        let nom = lua
            .globals()
            .get::<LuaFunction>("UnitName")
            .and_then(|f| f.call::<Option<String>>(unit.clone()))
            .ok()
            .flatten();
        t.set("__unit", unit.clone())?;
        t.set("__unitName", nom.clone())?;
        if let Some(n) = nom {
            let add: LuaFunction = t.get("AddLine")?;
            let _ = add.call::<()>((t.clone(), n));
        }
        t.set("isShown", true)?;
        if let Some(f) = t.get::<LuaTable>("__scripts")?.get::<Option<LuaFunction>>("OnTooltipSetUnit")? {
            if let Err(e) = f.call::<()>(t.clone()) {
                log::warn!("[infobulle] OnTooltipSetUnit : {e}");
            }
        }
        Ok(())
    })?)?;
    game_tooltip.set("SetSpell", lua.create_function(|_, (t, id, _livre): (LuaTable, LuaValue, Option<LuaValue>)| {
        t.set("__spell", id)?;
        if let Some(f) = t.get::<LuaTable>("__scripts")?.get::<Option<LuaFunction>>("OnTooltipSetSpell")? {
            let _ = f.call::<()>(t.clone());
        }
        Ok(())
    })?)?;
    game_tooltip.set("GetSpell", lua.create_function(|_, t: LuaTable| {
        let id: LuaValue = t.get("__spell")?;
        Ok((LuaValue::Nil, LuaValue::Nil, id))
    })?)?;
    game_tooltip.set("SetHyperlink", lua.create_function(|_, (t, lien): (LuaTable, String)| {
        t.set("__hyperlink", lien)?;
        if let Some(f) = t.get::<LuaTable>("__scripts")?.get::<Option<LuaFunction>>("OnTooltipSetItem")? {
            let _ = f.call::<()>(t.clone());
        }
        Ok(())
    })?)?;
    // TSK-935 : `AddFontStrings(gauche, droite)` d'une infobulle privee (DBM-PvP lit le nom
    // d'une quete par `SetHyperlink` puis `<nom>Text:GetText()`) : les deux chaines sont
    // retenues et la premiere recoit le texte des lignes posees ensuite.
    game_tooltip.set("AddFontStrings", lua.create_function(|_, (t, gauche, droite): (LuaTable, Option<LuaTable>, Option<LuaTable>)| {
        if let Some(g) = gauche {
            t.set("__texte_gauche", g)?;
        }
        if let Some(d) = droite {
            t.set("__texte_droite", d)?;
        }
        Ok(())
    })?)?;
    globals.set("__QUEST3D_INFOBULLE_MODELE__", game_tooltip.clone())?;
    globals.set("GameTooltip", game_tooltip)?;
    // TSK-929 : `ItemRefTooltip`, l'infobulle des liens cliques (`SetItemRef`, ItemRef.lua) :
    // memes methodes que `GameTooltip`, etat propre (lignes, scripts, visibilite).
    lua.load(
        r#"
        ItemRefTooltip = setmetatable({ name = "ItemRefTooltip", __name = "ItemRefTooltip", lines = {}, __scripts = {}, isShown = false, frameType = "GameTooltip" }, { __index = GameTooltip })
        "#,
    )
    .set_name("ItemRefTooltip")
    .exec()?;

    // 11. Instance globale DEFAULT_CHAT_FRAME
    let chat_frame = lua.create_table()?;
    let st = state.clone();
    chat_frame.set("name", "ChatFrame1")?;
    chat_frame.set("__name", "ChatFrame1")?;
    chat_frame.set("AddMessage", lua.create_function(move |_, (_this, msg, _r, _g, _b): (LuaTable, String, Option<f32>, Option<f32>, Option<f32>)| {
        let mut s = st.write();
        s.chat_messages.push(("SYSTEM".into(), "System".into(), msg));
        Ok(())
    })?)?;
    globals.set("DEFAULT_CHAT_FRAME", chat_frame)?;

    // 12. Utilitaires de chaînes & tables WoW
    globals.set(
        "strsplit",
        lua.create_function(|lua, (delim, s): (String, String)| {
            let parts: Vec<LuaValue> = s.split(&delim).map(|p| LuaValue::String(lua.create_string(p).unwrap())).collect();
            Ok(LuaMultiValue::from_vec(parts))
        })?,
    )?;

    globals.set(
        "strjoin",
        lua.create_function(|_, (delim, args): (String, LuaMultiValue)| {
            let mut str_parts = Vec::new();
            for arg in args {
                if let LuaValue::String(s) = arg {
                    str_parts.push(s.to_str()?.to_string());
                } else if let LuaValue::Number(n) = arg {
                    str_parts.push(n.to_string());
                } else if let LuaValue::Integer(i) = arg {
                    str_parts.push(i.to_string());
                }
            }
            Ok(str_parts.join(&delim))
        })?,
    )?;

    globals.set(
        "strtrim",
        lua.create_function(|_, s: String| Ok(s.trim().to_string()))?,
    )?;

    // TSK-578 : WoW 3.3.5 tourne sur Lua 5.1 mais expose les alias hérités de
    // Lua 5.0, que le FrameXML d'origine utilise sans détour (`strsub` dans
    // `PaperDollItemSlotButton_OnLoad`). Les aliaser sur `string.*` évite de
    // réécrire le code Blizzard.
    let string_tbl: LuaTable = globals.get("string")?;
    for (alias, method) in [
        // TSK-593 : `format` est l'alias le plus employe de tous ; le panneau
        // video s'en sert des l'`OnLoad` du menu deroulant multi-echantillon.
        ("format", "format"),
        ("strsub", "sub"),
        ("strlen", "len"),
        ("strupper", "upper"),
        ("strlower", "lower"),
        ("strfind", "find"),
        ("strrep", "rep"),
        ("strbyte", "byte"),
        ("strchar", "char"),
        ("strmatch", "match"),
        ("gmatch", "gmatch"),
        // `OptionsPanelTemplates.lua` le capture en upvalue (`local gsub = gsub`)
        // et l'appelle pour chaque case : absent, les libelles des options
        // d'interface n'etaient jamais poses.
        ("gsub", "gsub"),
    ] {
        if globals.get::<LuaValue>(alias)?.is_nil() {
            if let Ok(f) = string_tbl.get::<LuaValue>(method) {
                globals.set(alias, f)?;
            }
        }
    }

    // TSK-542 : `getn` est l'autre héritage de Lua 5.0 que le FrameXML appelle
    // encore — `UIDropDownMenu_Initialize` sur ses boutons, donc chaque menu
    // déroulant de la fiche de personnage. Elle ne survit pas dans le `table`
    // de cette version de Lua : on la redonne sous sa seule forme utile, la
    // longueur du tableau.
    globals.set("getn", lua.create_function(|_, t: LuaTable| Ok(t.raw_len()))?)?;

    // TSK-578 : `SetDesaturation(texture, desaturate)` est la forme fonctionnelle
    // utilisée par `LFDMicroButton_OnLoad`. Elle double la méthode du même nom.
    globals.set(
        "SetDesaturation",
        lua.create_function(|_, (texture, desaturate): (LuaValue, Option<bool>)| {
            if let LuaValue::Table(t) = texture {
                t.set("desaturated", desaturate.unwrap_or(false))?;
            }
            Ok(())
        })?,
    )?;

    globals.set(
        "wipe",
        lua.create_function(|_lua, tbl: LuaTable| {
            let keys: Vec<LuaValue> = tbl.clone().pairs::<LuaValue, LuaValue>().map(|p| p.unwrap().0).collect();
            for k in keys {
                tbl.set(k, LuaValue::Nil)?;
            }
            Ok(tbl)
        })?,
    )?;

    // Alias mathematiques du client : WoW expose `min`, `max`, `abs`, `ceil`,
    // `floor`, `mod` et `sqrt` comme globales, en plus de la table `math`.
    // `MainMenuBar.lua` appelle `min(currXP, nextXP)` des son `OnLoad`.
    // `sin` et `cos` ne sont pas alias ici : ceux du client travaillent en
    // degres, les aliaser sur `math` donnerait des angles faux.
    lua.load(
        r#"
        min, max, abs = math.min, math.max, math.abs
        ceil, floor, sqrt = math.ceil, math.floor, math.sqrt
        mod = math.fmod
        -- `random` : `Blizzard_Calendar.lua` le recopie en local des son chargement (TSK-668).
        random = math.random
        -- `table.wipe` est le meme `wipe` sous la table standard
        -- (`BuffFrame_Update`, TSK-541).
        table.wipe = wipe
    "#,
    )
    .set_name("WowMathAliases.lua")
    .exec()?;

    // TSK-936 : `tinsert(t, pos, v)` a trois arguments insere a `pos` (le dock des fenetres de
    // discussion s'en sert : `FCFDock_AddChatFrame`) ; a deux, ajoute en queue.
    globals.set("tinsert", lua.globals().get::<LuaTable>("table")?.get::<LuaFunction>("insert")?)?;

    globals.set(
        "tremove",
        lua.create_function(|_, (tbl, pos): (LuaTable, Option<usize>)| {
            let len = tbl.raw_len();
            let idx = pos.unwrap_or(len);
            if idx >= 1 && idx <= len {
                let val = tbl.get::<LuaValue>(idx)?;
                for i in idx..len {
                    let next = tbl.get::<LuaValue>(i + 1)?;
                    tbl.set(i, next)?;
                }
                tbl.set(len, LuaValue::Nil)?;
                Ok(val)
            } else {
                Ok(LuaValue::Nil)
            }
        })?,
    )?;

    // 14. Music & MP3 Audio APIs (TSK-522)
    let st = state.clone();
    globals.set(
        "PlayMusicFile",
        lua.create_function(move |_, path: String| {
            let mut s = st.write();
            s.pending_played_sounds.push(format!("MUSIC:{}", path));
            Ok(true)
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "StopMusic",
        lua.create_function(move |_, ()| {
            let mut s = st.write();
            s.pending_played_sounds.push("MUSIC_STOP".into());
            Ok(())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "PauseMusic",
        lua.create_function(move |_, ()| {
            let mut s = st.write();
            s.pending_played_sounds.push("MUSIC_PAUSE".into());
            Ok(())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "ResumeMusic",
        lua.create_function(move |_, ()| {
            let mut s = st.write();
            s.pending_played_sounds.push("MUSIC_RESUME".into());
            Ok(())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "SetMusicVolume",
        lua.create_function(move |_, vol: f32| {
            let mut s = st.write();
            let vol = vol.clamp(0.0, 1.0);
            s.music_volume = vol;
            s.pending_played_sounds.push(format!("SET_MUSIC_VOL:{}", vol));
            Ok(())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetMusicVolume",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(s.music_volume)
        })?,
    )?;

    // 15. Game Menu & Exit APIs (TSK-552)
    let st = state.clone();
    globals.set(
        "Quit",
        lua.create_function(move |_, ()| {
            let mut s = st.write();
            s.pending_quit = true;
            Ok(())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "ForceQuit",
        lua.create_function(move |_, ()| {
            let mut s = st.write();
            s.pending_quit = true;
            Ok(())
        })?,
    )?;

    // TSK-766 : API de la boite de mort (`StaticPopupDialogs["DEATH"]`, `UIParent.lua` PLAYER_DEAD).
    // Sans `GetReleaseTimeRemaining`, le gestionnaire de PLAYER_DEAD echouait avant d'ouvrir la boite.
    // -1 = pas de delai (le serveur n'en impose pas ici) : le texte « DEATH_RELEASE_NOTIMER ».
    globals.set("GetReleaseTimeRemaining", lua.create_function(|_, ()| Ok(-1i32))?)?;
    // TSK-995 : `AcceptLevelGrant` / `GrantLevel` / `DeclineLevelGrant`, cabrage de monture.
    let st = state.clone();
    globals.set("AcceptLevelGrant", lua.create_function(move |_, ()| {
        let mut s = st.write();
        if let Some(ami) = s.niveau_offert_par.take() {
            s.intentions_joueur.push(crate::state::IntentionJoueur::AccepterNiveau(ami));
        }
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("DeclineLevelGrant", lua.create_function(move |_, ()| {
        st.write().niveau_offert_par = None;
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("GrantLevel", lua.create_function(move |_, _unit: Option<String>| {
        st.write().intentions_joueur.push(crate::state::IntentionJoueur::OffrirNiveau);
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("DoMountSpecialAnim", lua.create_function(move |_, ()| {
        st.write().intentions_joueur.push(crate::state::IntentionJoueur::CabrerLaMonture);
        Ok(())
    })?)?;
    // TSK-1001 : `PLAYER_SELF_RES_SPELL` : le nom du sort de resurrection propre (pierre d'ame, Rebirth...).
    let st = state.clone();
    globals.set("HasSoulstone", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok((s.self_res_spell != 0).then(|| s.spells_by_id.get(&s.self_res_spell).map(|d| d.name.clone()).unwrap_or_else(|| "Soulstone Resurrection".into())))
    })?)?;
    globals.set("CannotBeResurrected", lua.create_function(|_, ()| Ok(false))?)?;
    let st = state.clone();
    globals.set("UseSoulstone", lua.create_function(move |_, ()| {
        let mut s = st.write();
        if s.self_res_spell != 0 {
            s.intentions_requete.push(crate::state::IntentionRequete::AutoResurrection);
        }
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("GetCorpseRecoveryDelay", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok((s.fin_de_recuperation_du_cadavre - s.current_time as f64).max(0.0) as i32)
    })?)?;
    // TSK-1143 : gardien des ames (UIParent `CONFIRM_XP_LOSS`, boites XP_LOSS*).
    let st_soigneur = state.clone();
    globals.set("AcceptXPLoss", lua.create_function(move |_, ()| {
        let mut s = st_soigneur.write();
        s.pending_spirit_healer = s.soigneur_a_confirmer.take();
        Ok(())
    })?)?;
    let st_soigneur = state.clone();
    // shortcut: vrai tant que la demande du gardien tient (pas de mesure de distance) ; le serveur refuse au-dela.
    globals.set("CheckSpiritHealerDist", lua.create_function(move |_, ()| Ok(st_soigneur.read().soigneur_a_confirmer.is_some()))?)?;
    let st_soigneur = state.clone();
    // Mal de resurrection (3.3.5) : aucun jusqu'au niveau 10, une minute par niveau au-dela, 10 minutes au plus.
    globals.set("GetResSicknessDuration", lua.create_function(move |lua, ()| {
        let niveau = st_soigneur.read().player.level;
        if niveau <= 10 {
            return Ok(None);
        }
        let secondes = (niveau.saturating_sub(10)).min(10) * 60;
        let texte: Option<String> = lua.load(format!("return SecondsToTime and SecondsToTime({secondes}) or nil")).eval().ok().flatten();
        Ok(Some(texte.unwrap_or_else(|| format!("{} Min", secondes / 60))))
    })?)?;
    let st_repop = state.clone();
    globals.set(
        "RepopMe",
        lua.create_function(move |_, ()| {
            st_repop.write().pending_repop = true;
            Ok(())
        })?,
    )?;

    // TSK-921 : boite `StaticPopupDialogs["RESURRECT"]` (et `RESURRECT_NO_SICKNESS`,
    // `RESURRECT_NO_TIMER`) ouverte par `UIParent.lua` sur `RESURRECT_REQUEST` : elle lit qui
    // propose, s'il y a maladie, et repond par `AcceptResurrect` / `DeclineResurrect`.
    let st_offreur = state.clone();
    globals.set(
        "ResurrectGetOfferer",
        lua.create_function(move |_, ()| Ok(st_offreur.read().resurrection_proposee.as_ref().map(|(_, nom, _)| nom.clone())))?,
    )?;
    let st_maladie = state.clone();
    globals.set(
        "ResurrectHasSickness",
        lua.create_function(move |_, ()| Ok(st_maladie.read().resurrection_proposee.as_ref().is_some_and(|(_, _, gardien)| *gardien)))?,
    )?;
    globals.set("ResurrectHasTimer", lua.create_function(|_, ()| Ok(false))?)?;
    for (fonction, accepter) in [("AcceptResurrect", true), ("DeclineResurrect", false)] {
        let st_reponse = state.clone();
        globals.set(
            fonction,
            lua.create_function(move |_, ()| {
                let mut s = st_reponse.write();
                if let Some((guid, _, _)) = s.resurrection_proposee.take() {
                    s.pending_resurrect_response = Some((guid, accepter));
                }
                Ok(())
            })?,
        )?;
    }

    // TSK-781 : `StaticPopupDialogs["CONFIRM_BINDER"]` appelle `ConfirmBinder()` a l'acceptation.
    let st_binder = state.clone();
    globals.set(
        "ConfirmBinder",
        lua.create_function(move |_, ()| {
            st_binder.write().pending_binder_confirm = true;
            Ok(())
        })?,
    )?;
    globals.set("CheckBinderDist", lua.create_function(|_, ()| Ok(true))?)?;

    let st = state.clone();
    globals.set(
        "Logout",
        lua.create_function(move |_, ()| {
            let mut s = st.write();
            s.pending_logout = true;
            Ok(())
        })?,
    )?;

    globals.set(
        "IsMacClient",
        lua.create_function(|_, ()| {
            #[cfg(target_os = "macos")]
            return Ok(true);
            #[cfg(not(target_os = "macos"))]
            return Ok(false);
        })?,
    )?;

    globals.set(
        "StaticPopup_Visible",
        lua.create_function(|_, _which: Option<String>| Ok(false))?,
    )?;

    // TSK-627 : replier une categorie de competences passe par
    //
    //     local dialog = StaticPopup_FindVisible("UNLEARN_SKILL")
    //     if ( dialog and ... ) then StaticPopup_Hide("UNLEARN_SKILL") end
    //
    // `StaticPopup.lua` n'est monte dans aucune famille : le clic sur une
    // en-tete s'interrompait donc sur un appel a `nil`, juste apres avoir plie
    // la categorie — l'etat changeait sans que la liste ne soit redessinee.
    // Aucune fenetre modale n'existe encore ; « aucune visible » est la reponse
    // exacte, et la faire suivre d'un masquage inoffensif garde la ligne du
    // FrameXML intacte.
    globals.set(
        "StaticPopup_FindVisible",
        lua.create_function(|_, _which: Option<String>| Ok(LuaValue::Nil))?,
    )?;

    globals.set(
        "StaticPopup_Hide",
        lua.create_function(|_, _args: LuaMultiValue| Ok(()))?,
    )?;

    globals.set(
        "UpdateMicroButtons",
        lua.create_function(|_, ()| Ok(()))?,
    )?;

    globals.set(
        "Disable_BagButtons",
        lua.create_function(|_, ()| Ok(()))?,
    )?;

    globals.set(
        "Enable_BagButtons",
        lua.create_function(|_, ()| Ok(()))?,
    )?;

    globals.set(
        "VoiceChat_Toggle",
        lua.create_function(|_, ()| Ok(()))?,
    )?;

    // TSK-544 : `StaticPopup_Show` refuse d'ouvrir une boite pendant une
    // cinematique. Ce client n'en joue aucune.
    globals.set("InCinematic", lua.create_function(|_, ()| Ok(false))?)?;

    globals.set(
        "HideUIPanel",
        lua.create_function(|_, frame: Option<LuaTable>| {
            if let Some(f) = frame {
                let _ = f.call_method::<()>("Hide", ());
            }
            Ok(())
        })?,
    )?;

    globals.set(
        "ShowUIPanel",
        lua.create_function(|_, frame: Option<LuaTable>| {
            if let Some(f) = frame {
                let _ = f.call_method::<()>("Show", ());
            }
            Ok(())
        })?,
    )?;

    globals.set(
        "ToggleGameMenu",
        lua.create_function(|lua, ()| {
            let globals = lua.globals();
            if let Ok(menu) = globals.get::<LuaTable>("GameMenuFrame") {
                if let Ok(is_shown) = menu.get::<bool>("isShown") {
                    if is_shown {
                        let _ = menu.call_method::<()>("Hide", ());
                    } else {
                        let _ = menu.call_method::<()>("Show", ());
                    }
                } else {
                    let _ = menu.call_method::<()>("Show", ());
                }
            }
            Ok(())
        })?,
    )?;

    // TSK-657 : les hauts faits (liste, catalogue, suivi) vivent dans `api/hauts_faits.rs`.

    // GetNumTrackingTypes / GetTrackingTexture / GetTrackingInfo / SetTracking : api/minimap.rs (TSK-759).

    globals.set(
        "MicroButtonTooltipText",
        lua.create_function(|_, (text, _action): (Option<String>, Option<String>)| {
            Ok(text.unwrap_or_default())
        })?,
    )?;

    // TSK-930 : `LoadAddOn` / `IsAddOnLoaded` et le reste de l'API des addons vivent dans
    // `api/addons.rs`, branches sur le catalogue du moteur.

    Ok(())
}

#[cfg(test)]
mod tests_tsk921_resurrection {
    use crate::LuaEngine;

    #[test]
    fn la_boite_de_resurrection_lit_l_offreur_et_sa_reponse_part_a_l_hote() {
        let engine = LuaEngine::new().unwrap();
        engine.state.write().resurrection_proposee = Some((0x42, "Aria".into(), true));
        let (nom, maladie, timer): (Option<String>, bool, bool) = engine.eval("ResurrectGetOfferer(), ResurrectHasSickness(), ResurrectHasTimer()").unwrap();
        assert_eq!((nom.as_deref(), maladie, timer), (Some("Aria"), true, false));
        engine.execute("AcceptResurrect()").unwrap();
        assert_eq!(engine.state.read().pending_resurrect_response, Some((0x42, true)));
        assert!(engine.state.read().resurrection_proposee.is_none());
        let nom: Option<String> = engine.eval("ResurrectGetOfferer()").unwrap();
        assert!(nom.is_none());
        engine.state.write().resurrection_proposee = Some((0x43, "Bo".into(), false));
        engine.execute("DeclineResurrect()").unwrap();
        assert_eq!(engine.state.read().pending_resurrect_response, Some((0x43, false)));
    }
}

#[cfg(test)]
mod tests_tsk1143_gardien_des_ames {
    use crate::LuaEngine;

    /// La boite XP_LOSS du gardien des ames : sa duree de mal de resurrection, puis `AcceptXPLoss`
    /// remet le guid du gardien a l'hote (`CMSG_SPIRIT_HEALER_ACTIVATE`).
    #[test]
    fn accepter_le_mal_de_resurrection_active_le_gardien() {
        let engine = LuaEngine::new().unwrap();
        engine.state.write().player.level = 10;
        let aucun: Option<String> = engine.eval("GetResSicknessDuration()").unwrap();
        assert!(aucun.is_none(), "aucun mal jusqu'au niveau 10");
        engine.state.write().player.level = 70;
        engine.state.write().soigneur_a_confirmer = Some(0x77);
        let (duree, pres): (Option<String>, bool) = engine.eval("GetResSicknessDuration(), CheckSpiritHealerDist()").unwrap();
        assert!(duree.is_some() && pres);
        let fantome: (bool, bool) = engine.eval("UnitIsGhost('player'), UnitIsDeadOrGhost('player')").unwrap();
        assert_eq!(fantome, (false, false));
        engine.state.write().drapeaux_joueur |= 0x10;
        let fantome: (bool, bool) = engine.eval("UnitIsGhost('player'), UnitIsDeadOrGhost('player')").unwrap();
        assert_eq!(fantome, (true, true), "PLAYER_FLAGS_GHOST");
        engine.execute("AcceptXPLoss()").unwrap();
        assert_eq!(engine.state.read().pending_spirit_healer, Some(0x77));
        assert!(engine.state.read().soigneur_a_confirmer.is_none());
    }
}

#[cfg(test)]
mod tests {
    use crate::state::{ItemData, ItemTemplate};
    use crate::LuaEngine;

    /// TSK-632 : l'infobulle d'un objet montre ce que le serveur a decrit, et
    /// rien d'autre. Les libelles viennent de `GlobalStrings.lua`, pas d'une
    /// copie en Rust : le test les pose comme la famille compilee les pose.
    #[test]
    fn set_bag_item_ecrit_niveau_stats_et_durabilite() {
        let engine = LuaEngine::new().unwrap();
        {
            let mut etat = engine.state.write();
            etat.bags.insert(0, vec![Some(ItemData {
                id: 6948,
                name: "Epee du sergent".into(),
                icon: "Interface\\Icons\\INV_Sword_04".into(),
                quality: 2,
                count: 1,
                is_locked: false,
                item_level: Some(23),
                required_level: Some(18),
                durability: Some((61, 75)),
                stats: vec![(3, 7), (7, 5)],
            })]);
        }
        engine.execute(r#"
            ITEM_LEVEL = "Item Level %d"
            DURABILITY_TEMPLATE = "Durability %d / %d"
            ITEM_MOD_AGILITY = "%c%d Agility"
            ITEM_MOD_STAMINA = "%c%d Stamina"
            GameTooltip:SetBagItem(0, 1)
        "#).unwrap();
        let lignes: Vec<String> = engine.eval(r#"
            local t = {}
            for i = 1, GameTooltip:NumLines() do t[i] = GameTooltip.lines[i].text end
            return t
        "#).unwrap();
        assert_eq!(
            lignes,
            vec![
                "Epee du sergent".to_string(),
                "Item Level 23".to_string(),
                "+7 Agility".to_string(),
                "+5 Stamina".to_string(),
                "Durability 61 / 75".to_string(),
            ]
        );
    }

    /// Un objet que le serveur n'a pas decrit n'a ni niveau ni durabilite :
    /// l'infobulle montre son nom seul. Zero serait une affirmation, et on
    /// n'affirme pas ce qu'on ignore.
    #[test]
    fn set_bag_item_n_invente_pas_les_champs_manquants() {
        let engine = LuaEngine::new().unwrap();
        engine.state.write().bags.insert(0, vec![Some(ItemData {
            id: 6948,
            name: "Item 6948".into(),
            quality: 1,
            count: 1,
            ..Default::default()
        })]);
        engine.execute(r#"
            ITEM_LEVEL = "Item Level %d"
            DURABILITY_TEMPLATE = "Durability %d / %d"
            GameTooltip:SetBagItem(0, 1)
        "#).unwrap();
        let nombre: u32 = engine.eval("return GameTooltip:NumLines()").unwrap();
        assert_eq!(nombre, 1);
    }

    /// TSK-632 : `GetItemInfo` repondait « Consumable / Potion » et un niveau
    /// de 1 pour n'importe quel identifiant. Il repond maintenant depuis le
    /// modele decrit par le serveur, et `nil` quand il n'y en a pas.
    #[test]
    fn get_item_info_repond_depuis_le_modele_du_serveur() {
        let engine = LuaEngine::new().unwrap();
        engine.state.write().item_templates.insert(6948, ItemTemplate {
            name: "Epee du sergent".into(),
            quality: 2,
            class: 2,
            subclass: 7,
            inventory_type: 21,
            icon: "Interface\\Icons\\INV_Sword_04".into(),
            item_level: Some(23),
            required_level: Some(18),
            max_durability: Some(75),
            stats: vec![(3, 7)],
            ..Default::default()
        });
        let (nom, qualite, niveau, requis, classe, sous_classe, emplacement): (
            String, u32, u32, u32, String, String, String,
        ) = engine.eval(r#"
            local nom, lien, qualite, niveau, requis, classe, sousClasse, pile, emplacement = GetItemInfo(6948)
            return nom, qualite, niveau, requis, classe, sousClasse, emplacement
        "#).unwrap();
        assert_eq!(nom, "Epee du sergent");
        assert_eq!(qualite, 2);
        assert_eq!(niveau, 23);
        assert_eq!(requis, 18);
        assert_eq!(classe, "Weapon");
        assert_eq!(sous_classe, "One-Handed Swords");
        assert_eq!(emplacement, "INVTYPE_WEAPONMAINHAND");

        let inconnu: Option<String> = engine.eval("return GetItemInfo(999999)").unwrap();
        assert_eq!(inconnu, None);
    }

    /// TSK-750 : une dague plus lente et plus lourde que celle qui est portee.
    /// L'infobulle ecrit emplacement, degats, vitesse et dps ; la comparaison
    /// ouvre l'objet porte sous « Currently Equipped » et colore l'objet
    /// survole : vert quand il est meilleur, rouge quand il l'est moins.
    #[test]
    fn tsk750_la_comparaison_colore_et_montre_l_objet_porte() {
        let engine = LuaEngine::new().unwrap();
        {
            let mut s = engine.state.write();
            // Objet survole (sac) : plus de degats, moins d'agilite, meme endurance.
            s.item_templates.insert(100, ItemTemplate {
                name: "Dague neuve".into(), quality: 2, class: 2, subclass: 15, inventory_type: 13,
                item_level: Some(20), damage: Some((10.0, 20.0)), delay_ms: Some(1500),
                stats: vec![(3, 2), (7, 5)], ..Default::default()
            });
            // Objet porte (main droite = indice 15).
            s.item_templates.insert(200, ItemTemplate {
                name: "Vieille dague".into(), quality: 1, class: 2, subclass: 15, inventory_type: 13,
                item_level: Some(10), damage: Some((5.0, 9.0)), delay_ms: Some(1500),
                stats: vec![(3, 4), (7, 5)], ..Default::default()
            });
            s.equipment[15] = Some(ItemData { id: 200, name: "Vieille dague".into(), quality: 1, stats: vec![(3, 4), (7, 5)], ..Default::default() });
            s.bags.insert(0, vec![Some(ItemData { id: 100, name: "Dague neuve".into(), quality: 2, stats: vec![(3, 2), (7, 5)], ..Default::default() })]);
        }
        let (texte, rouge, vert, blanc, comparaison, lien): (String, bool, bool, bool, String, bool) = engine.eval(r#"
            INVTYPE_WEAPON = "One-Hand"
            ITEM_MOD_AGILITY = "%c%d Agility"
            ITEM_MOD_STAMINA = "%c%d Stamina"
            DPS_TEMPLATE = "(%.1f damage per second)"
            local autre = { lines = {}, name = "Shop" }
            for k, v in pairs(GameTooltip) do if type(v) == "function" then autre[k] = v end end
            GameTooltip:SetBagItem(0, 1)
            local nom, lien = GameTooltip:GetItem()
            local avant = {}
            for i, l in ipairs(GameTooltip.lines) do avant[#avant + 1] = l.text .. (l.right_text and ("\t" .. l.right_text) or "") end
            local ok = autre:SetHyperlinkCompareItem(lien, 1, true, GameTooltip)
            local rouge, vert, blanc = false, false, false
            for _, l in ipairs(GameTooltip.lines) do
                if l.cmp == "stat3" then rouge = (l.r == 1 and l.g == 0) end   -- 2 < 4 : moins bon
                if l.cmp == "dps" then vert = (l.g == 1 and l.r == 0) end       -- meilleur
                if l.cmp == "stat7" then blanc = (l.r == 1 and l.g == 1 and l.b == 1) end -- egal
            end
            local comp = {}
            for _, l in ipairs(autre.lines) do comp[#comp + 1] = l.text end
            return table.concat(avant, "|"), rouge, vert, blanc, table.concat(comp, "|"), (ok and nom == "Dague neuve" and lien:find("item:100") ~= nil) or false
        "#).unwrap();
        assert!(texte.contains("Dague neuve"), "{texte}");
        assert!(texte.contains("One-Hand") || texte.contains("Weapon") || texte.contains("Main Hand"), "emplacement absent : {texte}");
        assert!(texte.contains("10 - 20 Damage"), "degats absents : {texte}");
        assert!(texte.contains("Speed 1.50"), "vitesse absente : {texte}");
        assert!(texte.contains("10.0 damage per second"), "dps absent : {texte}");
        assert!(rouge && vert && blanc, "couleurs : rouge={rouge} vert={vert} blanc={blanc}");
        assert!(comparaison.contains("Vieille dague") && comparaison.contains("Currently Equipped"), "{comparaison}");
        assert!(lien, "GetItem ou comparaison en echec");
    }

    /// Un objet deja porte, un emplacement vide ou un lien inconnu : rien a comparer.
    #[test]
    fn tsk750_rien_a_comparer_quand_rien_n_est_porte() {
        let engine = LuaEngine::new().unwrap();
        engine.state.write().item_templates.insert(100, ItemTemplate {
            name: "Casque".into(), inventory_type: 1, ..Default::default()
        });
        let r: (bool, bool) = engine.eval(r#"
            local autre = { lines = {}, name = "Shop" }
            for k, v in pairs(GameTooltip) do if type(v) == "function" then autre[k] = v end end
            return autre:SetHyperlinkCompareItem("|Hitem:100:0|h[Casque]|h", 1, true, GameTooltip),
                   autre:SetHyperlinkCompareItem("pas un lien", 1, true, GameTooltip)
        "#).unwrap();
        assert_eq!(r, (false, false));
    }

    /// TSK-750 : liaison, unicite, type d'arme, blocage, resistances, classes, niveau requis, effets
    /// « Equip: » / « Use: » / « Chance on hit: » et description, dans l'ordre du client 3.3.5.
    #[test]
    fn tsk750_l_infobulle_complete_d_un_objet() {
        let engine = LuaEngine::new().unwrap();
        {
            let mut s = engine.state.write();
            s.player.level = 10;
            s.item_templates.insert(300, ItemTemplate {
                name: "Bouclier".into(), class: 4, subclass: 6, inventory_type: 14,
                required_level: Some(20), armor: Some(500), blocage: Some(30),
                liaison: Some(1), nombre_max: Some(1), classes: Some(0x1 | 0x2),
                resistances: [0, 10, 0, 0, 0, 0], nom_de_sous_classe: Some("Shield".into()),
                effets: vec![(1, "Increases defense by 5.".into()), (0, "Heals you.".into()), (2, "Burns.".into()), (6, "Recette".into())],
                description: "Vieux bouclier".into(),
                ..Default::default()
            });
            s.item_templates.insert(301, ItemTemplate { name: "Heritage".into(), liaison: Some(1), drapeaux: 0x0800_0000, resistances: [0, 4, 4, 4, 4, 4], ..Default::default() });
            s.bags.insert(0, vec![
                Some(ItemData { id: 300, name: "Bouclier".into(), quality: 2, ..Default::default() }),
                Some(ItemData { id: 301, name: "Heritage".into(), quality: 7, ..Default::default() }),
            ]);
        }
        engine.execute(r#"
            ITEM_BIND_ON_PICKUP = "Binds when picked up"; ITEM_BIND_TO_ACCOUNT = "Binds to account"
            ITEM_UNIQUE = "Unique"; INVTYPE_SHIELD = "Off Hand"; ARMOR_TEMPLATE = "%d Armor"
            SHIELD_BLOCK_TEMPLATE = "%d Block"; ITEM_RESIST_SINGLE = "%c%d %s Resistance"
            ITEM_RESIST_ALL = "%c%d to All Resistances"; SPELL_SCHOOL2_CAP = "Fire"
            ITEM_CLASSES_ALLOWED = "Classes: %s"; ITEM_MIN_LEVEL = "Requires Level %d"
            ITEM_SPELL_TRIGGER_ONEQUIP = "Equip:"; ITEM_SPELL_TRIGGER_ONUSE = "Use:"
            ITEM_SPELL_TRIGGER_ONPROC = "Chance on hit:"
            LOCALIZED_CLASS_NAMES_MALE = { WARRIOR = "Warrior", PALADIN = "Paladin" }
            UnitClass = function() return "Mage", "MAGE", 8 end
        "#).unwrap();
        let lignes = |slot: u32| -> Vec<(String, String, f32)> {
            engine.execute(&format!("GameTooltip:SetBagItem(0, {slot})")).unwrap();
            engine.eval(r#"
                local t = {}
                for i = 1, GameTooltip:NumLines() do
                    local l = GameTooltip.lines[i]
                    t[i] = (l.text or "") .. "\t" .. tostring(l.g or 1)
                end
                return t
            "#).map(|t: Vec<String>| t.into_iter().map(|l| {
                let (texte, g) = l.split_once('\t').unwrap();
                (texte.to_string(), String::new(), g.parse::<f32>().unwrap())
            }).collect()).unwrap()
        };
        let textes: Vec<String> = lignes(1).into_iter().map(|(t, _, _)| t).collect();
        assert_eq!(
            textes,
            vec![
                "Bouclier", "Binds when picked up", "Unique", "Off Hand", "500 Armor", "30 Block",
                "+10 Fire Resistance", "Classes: Warrior, Paladin", "Requires Level 20",
                "Equip: Increases defense by 5.", "Use: Heals you.", "Chance on hit: Burns.", "\"Vieux bouclier\"",
            ],
            "le declencheur 6 (apprendre) n'ecrit pas de ligne d'effet"
        );
        let toutes = lignes(1);
        assert!(toutes[7].2 < 0.5 && toutes[8].2 < 0.5, "mage et niveau 10 : classes et niveau en rouge");
        assert!(toutes[9].2 > 0.9 && toutes[2].2 > 0.9, "effet en vert, unicite en blanc");
        let heritage: Vec<String> = lignes(2).into_iter().map(|(t, _, _)| t).collect();
        assert_eq!(heritage, vec!["Heritage", "Binds to account", "+4 to All Resistances"]);
    }
}

/// TSK-929 : remet un message d'erreur au gestionnaire pose par `seterrorhandler`
/// (`__QUEST3D_ERRORHANDLER__`), comme le client qui appelle `geterrorhandler()(msg)`.
/// Une erreur du gestionnaire lui-meme n'est que tracee, jamais remontee (pas de
/// boucle). Sans gestionnaire, ne fait rien.
/// TSK-1151 : `Interface\AddOns\<addon>\reste` -> fichier sur disque : `None` si ce n'est pas un
/// chemin d'addon connu, `Some(Ok(p))` s'il existe, `Some(Err(()))` s'il manque.
pub(crate) fn chemin_d_addon_sur_disque(
    dossiers: &std::collections::HashMap<String, std::path::PathBuf>,
    chemin: &str,
) -> Option<Result<std::path::PathBuf, ()>> {
    let normal = chemin.replace('/', "\\");
    let bas = normal.to_ascii_lowercase();
    let reste = bas.strip_prefix("interface\\addons\\")?;
    let (addon, _) = reste.split_once('\\')?;
    let dossier = dossiers.get(addon)?;
    let relatif = &normal["interface\\addons\\".len() + addon.len() + 1..];
    let mut p = dossier.clone();
    for morceau in relatif.split('\\') {
        p.push(morceau);
    }
    Some(if p.est_fichier() { Ok(p) } else { Err(()) })
}

pub fn remettre_au_gestionnaire_d_erreur(lua: &Lua, message: &str) {
    let Ok(Some(gestionnaire)) = lua.globals().get::<Option<LuaFunction>>("__QUEST3D_ERRORHANDLER__") else {
        return;
    };
    if let Err(e) = gestionnaire.call::<()>(message) {
        log::debug!("[lua] le gestionnaire d'erreur a lui-meme echoue : {e}");
    }
}

#[cfg(test)]
mod tests_tsk1151_son {
    use crate::state::IntentionSon;
    use crate::LuaEngine;

    /// Fichier d'addon present : poignee et intention (chemin sur disque) ; absent : `false` ; fichier du
    /// jeu : poignee sans chemin disque (l'hote le cherche dans le MPQ) ; `StopSound` avec et sans fondu.
    #[test]
    fn play_sound_file_rend_une_poignee_et_stop_sound_l_arrete() {
        let dossier = quest3d_plateforme::env::temp_dir().join(format!("quest3d_tsk1151_{}", std::process::id()));
        let _ = quest3d_plateforme::fs::remove_dir_all(&dossier);
        quest3d_plateforme::fs::create_dir_all(dossier.join("Voix/sons")).unwrap();
        quest3d_plateforme::fs::write(dossier.join("Voix/Voix.toc"), "## Title: Voix\n").unwrap();
        quest3d_plateforme::fs::write(dossier.join("Voix/sons/179-accept.ogg"), b"OggS").unwrap();
        let e = LuaEngine::new().unwrap();
        e.charger_les_addons_tiers(&dossier, &dossier.join("sv"));
        let (ok, p, absent, jeu, q): (bool, u32, bool, bool, u32) = e
            .lua
            .load(
                r#"local ok, p = PlaySoundFile([[Interface\AddOns\Voix\sons\179-accept.ogg]], "Master")
                   local absent = PlaySoundFile([[Interface\AddOns\Voix\sons\manque.ogg]], "Master")
                   local jeu, q = PlaySoundFile([[Sound\Interface\iQuestComplete.wav]])
                   StopSound(p, 500) StopSound(q)
                   return ok, p, absent, jeu, q"#,
            )
            .eval()
            .unwrap();
        assert!(ok && !absent && jeu);
        assert_ne!(p, q);
        let intentions = std::mem::take(&mut e.state.write().intentions_son);
        assert_eq!(
            intentions,
            vec![
                IntentionSon::Jouer {
                    poignee: p,
                    chemin: r"Interface\AddOns\Voix\sons\179-accept.ogg".into(),
                    disque: Some(dossier.join("Voix").join("sons").join("179-accept.ogg")),
                    canal: "Master".into()
                },
                IntentionSon::Jouer { poignee: q, chemin: r"Sound\Interface\iQuestComplete.wav".into(), disque: None, canal: "SFX".into() },
                IntentionSon::Arreter { poignee: p, fondu_ms: Some(500) },
                IntentionSon::Arreter { poignee: q, fondu_ms: None },
            ]
        );
        let _ = quest3d_plateforme::fs::remove_dir_all(&dossier);
    }
}

#[cfg(test)]
mod tests_tsk1126_coche {
    use crate::LuaEngine;

    /// Un clic (souris ou `Click`) bascule la case et demande un nouveau dessin a l'hote.
    #[test]
    fn un_clic_sur_une_case_demande_un_nouveau_dessin() {
        let engine = LuaEngine::new().unwrap();
        engine.execute("Case = CreateFrame('CheckButton', 'Case', UIParent)").unwrap();
        let generation = |e: &LuaEngine| e.eval::<Option<i64>>(&format!("return {}", crate::api::frame::GENERATION_AFFICHAGE)).unwrap().unwrap_or(0);
        let avant = generation(&engine);
        engine.fire_frame_script("Case", "OnClick", None).unwrap();
        let apres = generation(&engine);
        assert!(apres > avant, "clic souris : {avant} -> {apres}");
        engine.execute("Case:Click()").unwrap();
        assert!(generation(&engine) > apres, "Click()");
        let coche: Option<u32> = engine.eval("Case:GetChecked()").unwrap();
        assert_eq!(coche, None, "deux clics : decochee");
    }
}
