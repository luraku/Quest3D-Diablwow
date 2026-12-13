//! TSK-934 -- API C du client que les addons courants appellent et que le moteur n'avait pas.
//! Chaque fonction est soit alimentee par l'etat du jeu, soit un repli honnete (valeur neutre,
//! action tracee) : rien ici ne pretend faire ce que le client ne fait pas encore.

use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::state::LuaGameState;

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let globals = lua.globals();
    let depart = web_time::Instant::now();

    // -- Securite : tout est « insecure » ici, et personne ne force rien.
    globals.set("issecurevariable", lua.create_function(|_, (_a, _b): (LuaValue, Option<LuaValue>)| Ok((false, Option::<String>::None)))?)?;
    globals.set("forceinsecure", lua.create_function(|_, ()| Ok(()))?)?;
    globals.set("securecall", lua.create_function(|lua, (f, args): (LuaValue, LuaMultiValue)| {
        let fonction = match f {
            LuaValue::Function(f) => f,
            LuaValue::String(s) => lua.globals().get::<LuaFunction>(s.to_str()?.to_string())?,
            _ => return Err(LuaError::RuntimeError("securecall : fonction ou nom attendu".into())),
        };
        fonction.call::<LuaMultiValue>(args)
    })?)?;

    // -- Secrets et appels securises (10.x+), que les bibliotheques testent par `if issecretvalue`.
    globals.set("issecretvalue", lua.create_function(|_, _v: LuaValue| Ok(false))?)?;
    globals.set("securecallfunction", lua.create_function(|_, (f, args): (LuaValue, LuaMultiValue)| match f {
        LuaValue::Function(f) => f.call::<LuaMultiValue>(args),
        _ => Ok(LuaMultiValue::new()),
    })?)?;
    // TSK-1297 : `secureexecuterange(t, f, ...)` passe `...` a chaque appel apres la cle et la valeur ; le registre de
    // rappels (`TriggerEvent`) y fait passer les arguments de l'evenement (pourcentage de defilement...), perdus avant.
    globals.set("secureexecuterange", lua.create_function(|_, (t, f, args): (LuaTable, LuaFunction, LuaMultiValue)| {
        for pair in t.pairs::<LuaValue, LuaValue>() {
            let (k, v) = pair?;
            let mut a = LuaMultiValue::new();
            a.push_back(k);
            a.push_back(v);
            a.extend(args.iter().cloned());
            f.call::<()>(a)?;
        }
        Ok(())
    })?)?;

    // -- C_Timer (WotLK n'en a pas, mais toute bibliotheque recente y passe) : file de rappels
    // en Lua, vidée par `__QUEST3D_TICK_TIMERS__()` que l'hote appelle a chaque trame.
    lua.load(
        r#"
        __QUEST3D_TIMERS__ = __QUEST3D_TIMERS__ or {}
        C_Timer = C_Timer or {}
        local function planifier(delai, rappel, iterations)
            local t = { echeance = GetTime() + (tonumber(delai) or 0), rappel = rappel, delai = tonumber(delai) or 0, restantes = iterations, annule = false }
            function t:Cancel() self.annule = true end
            function t:IsCancelled() return self.annule end
            table.insert(__QUEST3D_TIMERS__, t)
            return t
        end
        function C_Timer.After(delai, rappel) planifier(delai, rappel, 1) end
        function C_Timer.NewTimer(delai, rappel) return planifier(delai, rappel, 1) end
        function C_Timer.NewTicker(delai, rappel, iterations) return planifier(delai, rappel, iterations) end
        function __QUEST3D_TICK_TIMERS__()
            if __QUEST3D_TICK_ANIMATIONS__ then __QUEST3D_TICK_ANIMATIONS__() end
            local maintenant = GetTime()
            local i = 1
            while i <= #__QUEST3D_TIMERS__ do
                local t = __QUEST3D_TIMERS__[i]
                if t.annule then
                    table.remove(__QUEST3D_TIMERS__, i)
                elseif t.echeance <= maintenant then
                    local ok, err = pcall(t.rappel, t)
                    if not ok then geterrorhandler()(err) end
                    if t.restantes then t.restantes = t.restantes - 1 end
                    if t.annule or (t.restantes and t.restantes <= 0) then
                        table.remove(__QUEST3D_TIMERS__, i)
                    else
                        t.echeance = maintenant + t.delai
                        i = i + 1
                    end
                else
                    i = i + 1
                end
            end
        end
        "#,
    )
    .set_name("C_Timer")
    .exec()?;

    // -- Region, canaux, messages d'addon, macros : valeurs neutres (le client n'a pas encore ces
    // donnees), jamais une erreur.
    globals.set("GetCurrentRegionName", lua.create_function(|_, ()| Ok("EU"))?)?;
    globals.set("GetCurrentRegion", lua.create_function(|_, ()| Ok(3))?)?;
    globals.set("RegionalUniqueNamesEnabled", lua.create_function(|_, ()| Ok(false))?)?;
    globals.set("SendAddonMessage", lua.create_function(|_, (prefixe, _texte, _canal, _cible): (String, Option<String>, Option<String>, Option<String>)| {
        log::debug!("[addons] SendAddonMessage({prefixe}) : les messages d'addon ne partent pas encore au serveur");
        Ok(())
    })?)?;
    globals.set("RegisterAddonMessagePrefix", lua.create_function(|_, _p: String| Ok(true))?)?;
    // TSK-950 : les canaux (`GetChannelName`, `JoinChannelByName`...) sont dans `api/canaux.rs`.
    // TSK-1000 : `CancelLogout()` annule la deconnexion en cours (`CMSG_LOGOUT_CANCEL`).
    let st = state.clone();
    globals.set("CancelLogout", lua.create_function(move |_, ()| {
        st.write().intentions_requete.push(crate::state::IntentionRequete::AnnulerDeconnexion);
        Ok(())
    })?)?;
    // Battle.net (3.3.5 l'a, sans RealID actif ici) : rien de connecte, aucun ami.
    globals.set("BNFeaturesEnabled", lua.create_function(|_, ()| Ok(false))?)?;
    globals.set("BNConnected", lua.create_function(|_, ()| Ok(false))?)?;
    globals.set("BNGetNumFriends", lua.create_function(|_, ()| Ok((0, 0)))?)?;
    globals.set("BNGetFriendInfo", lua.create_function(|_, _i: LuaValue| Ok(LuaMultiValue::new()))?)?;
    globals.set("BNGetInfo", lua.create_function(|_, ()| Ok(LuaMultiValue::new()))?)?;
    globals.set("BNSendWhisper", lua.create_function(|_, _a: LuaMultiValue| Ok(()))?)?;
    globals.set("BNSendGameData", lua.create_function(|_, _a: LuaMultiValue| Ok(()))?)?;
    globals.set("BNGetNumFriendToons", lua.create_function(|_, _i: LuaValue| Ok(0))?)?;
    globals.set("PickupMacro", lua.create_function(|_, _m: LuaValue| Ok(()))?)?;
    globals.set("GetFullScreenFrame", lua.create_function(|_, ()| Ok(LuaValue::Nil))?)?;

    // -- Espaces de noms C_* des clients recents, que les bibliotheques testent avant usage.
    lua.load(
        r#"
        C_Spell = C_Spell or {}
        C_Spell.GetSpellName = C_Spell.GetSpellName or function(id) return (GetSpellInfo(id)) end
        C_Spell.GetSpellInfo = C_Spell.GetSpellInfo or function(id)
            local nom, rang, icone, cout, _, _, temps, minPortee, maxPortee = GetSpellInfo(id)
            if not nom then return nil end
            return { name = nom, iconID = icone, castTime = temps, minRange = minPortee, maxRange = maxPortee, spellID = tonumber(id) }
        end
        C_GameRules = C_GameRules or { IsGameRuleActive = function() return false end }
        C_ChatInfo = C_ChatInfo or {
            RegisterAddonMessagePrefix = function() return true end,
            SendAddonMessage = function(...) SendAddonMessage(...) return 0 end,
            SendAddonMessageLogged = function(...) SendAddonMessage(...) return 0 end,
            SendChatMessage = function(...) SendChatMessage(...) end,
            IsAddonMessagePrefixRegistered = function() return true end,
        }
        C_AddOns = C_AddOns or {
            GetAddOnMetadata = GetAddOnMetadata, GetNumAddOns = GetNumAddOns,
            -- TSK-1150 : forme moderne (nom, titre, notes, chargeable, raison, securite, mise a jour) ; la
            -- fonction 3.3.5 a `active` en 4e position, que les addons recents prennent pour `chargeable`.
            GetAddOnInfo = function(a)
                local nom, titre, notes, _, chargeable, raison, securite = GetAddOnInfo(a)
                return nom, titre, notes, chargeable, raison, securite, false
            end,
            IsAddOnLoaded = IsAddOnLoaded, LoadAddOn = LoadAddOn, EnableAddOn = EnableAddOn, DisableAddOn = DisableAddOn,
            IsAddOnLoadOnDemand = IsAddOnLoadOnDemand, GetAddOnDependencies = GetAddOnDependencies, GetAddOnEnableState = GetAddOnEnableState,
        }
        C_CVar = C_CVar or { GetCVar = GetCVar, SetCVar = SetCVar, GetCVarBool = GetCVarBool }
        Enum = Enum or {}
        NUM_CHAT_WINDOWS = NUM_CHAT_WINDOWS or 10
        -- Polices du client (Fonts.xml / FontStyles) referencees par les addons.
        STANDARD_TEXT_FONT = STANDARD_TEXT_FONT or "Fonts\\FRIZQT__.TTF"
        UNIT_NAME_FONT = UNIT_NAME_FONT or "Fonts\\FRIZQT__.TTF"
        DAMAGE_TEXT_FONT = DAMAGE_TEXT_FONT or "Fonts\\FRIZQT__.TTF"
        NAMEPLATE_FONT = NAMEPLATE_FONT or "Fonts\\FRIZQT__.TTF"
        CHAT_FONT_HEIGHTS = CHAT_FONT_HEIGHTS or { 12, 14, 16, 18 }
        -- Drapeaux du journal de combat (constantes du client).
        COMBATLOG_OBJECT_AFFILIATION_MINE, COMBATLOG_OBJECT_AFFILIATION_PARTY, COMBATLOG_OBJECT_AFFILIATION_RAID, COMBATLOG_OBJECT_AFFILIATION_OUTSIDER = 0x1, 0x2, 0x4, 0x8
        COMBATLOG_OBJECT_AFFILIATION_MASK = 0xF
        COMBATLOG_OBJECT_REACTION_FRIENDLY, COMBATLOG_OBJECT_REACTION_NEUTRAL, COMBATLOG_OBJECT_REACTION_HOSTILE, COMBATLOG_OBJECT_REACTION_MASK = 0x10, 0x20, 0x40, 0xF0
        COMBATLOG_OBJECT_CONTROL_PLAYER, COMBATLOG_OBJECT_CONTROL_NPC, COMBATLOG_OBJECT_CONTROL_MASK = 0x100, 0x200, 0x300
        COMBATLOG_OBJECT_TYPE_PLAYER, COMBATLOG_OBJECT_TYPE_NPC, COMBATLOG_OBJECT_TYPE_PET, COMBATLOG_OBJECT_TYPE_GUARDIAN, COMBATLOG_OBJECT_TYPE_OBJECT, COMBATLOG_OBJECT_TYPE_MASK = 0x400, 0x800, 0x1000, 0x2000, 0x4000, 0xFC00
        COMBATLOG_OBJECT_TARGET, COMBATLOG_OBJECT_FOCUS, COMBATLOG_OBJECT_MAINTANK, COMBATLOG_OBJECT_MAINASSIST, COMBATLOG_OBJECT_NONE, COMBATLOG_OBJECT_SPECIAL_MASK = 0x10000, 0x20000, 0x40000, 0x80000, 0x80000000, 0xFFFF0000
        -- API de zone, d'instance, de raid et de champ de bataille sans donnee ici : valeurs neutres,
        -- definies seulement si le moteur ne les a pas.
        GetDifficulty = GetDifficulty or function() return 1 end
        GetInstanceDifficulty = GetInstanceDifficulty or function() return 1 end
        GetCurrentDungeonDifficulty = GetCurrentDungeonDifficulty or function() return 1 end
        GetRaidDifficulty = GetRaidDifficulty or function() return 1 end
        GetMapInfo = GetMapInfo or function() return nil end
        GetPlayerFacing = GetPlayerFacing or function() return 0 end
        GetRaidTargetIndex = GetRaidTargetIndex or function() return nil end
        SetRaidTarget = SetRaidTarget or function() end
        IsActiveBattlefieldArena = IsActiveBattlefieldArena or function() return false end
        GetBattlefieldStatus = GetBattlefieldStatus or function() return "none" end
        GetBattlefieldWinner = GetBattlefieldWinner or function() return nil end
        GetNumBattlefieldScores = GetNumBattlefieldScores or function() return 0 end
        GetBattlefieldScore = GetBattlefieldScore or function() return nil end
        GetWorldStateUIInfo = GetWorldStateUIInfo or function() return nil end
        GetNumWorldStateUI = GetNumWorldStateUI or function() return 0 end
        PlaySoundFile = PlaySoundFile or function() end
        IsRaidOfficer = IsRaidOfficer or function() return false end
        GetTrackingTexture = GetTrackingTexture or function() return nil end
        GetNumTrackingTypes = GetNumTrackingTypes or function() return 0 end
        CombatLogGetCurrentEventInfo = CombatLogGetCurrentEventInfo or function()
            local j = rawget(_G, "__journal_de_combat")
            local d = j and rawget(j, "dernier")
            if d then return unpack(d, 1, d.n or #d) end
        end
        GetTotemInfo = GetTotemInfo or function() return false, "", 0, 0, "" end
        OffhandHasWeapon = OffhandHasWeapon or function() return false end
        -- Reste du FrameXML a `PLAYER_ENTERING_WORLD` (TSK-936) : sans donnee derriere, valeurs neutres.
        GetVideoCaps = GetVideoCaps or function() return 1, 1, 1, 1, 1, 16, 1 end
        IsPlayerResolutionAvailable = IsPlayerResolutionAvailable or function() return true end
        GetRuneType = GetRuneType or function(rune) return ({ 1, 1, 2, 2, 3, 3 })[rune] or 1 end
        GetRuneCooldown = GetRuneCooldown or function() return 0, 0, true end
        GetComboPoints = GetComboPoints or function() return 0 end
        -- TSK-679 : `GetMirrorTimerInfo` et `GetMirrorTimerProgress` viennent de `api::minuteries`.
        GetMultiCastBarOffset = GetMultiCastBarOffset or function() return 0 end
        -- `scrub(...)` du client : ne laisse passer que les valeurs simples (l'environnement
        -- restreint de `RestrictedExecution.lua` s'en sert pour filtrer les arguments).
        scrub = scrub or function(...)
            local n = select([[#]], ...)
            local t = { ... }
            for i = 1, n do
                local genre = type(t[i])
                if genre ~= "string" and genre ~= "number" and genre ~= "boolean" and genre ~= "nil" then t[i] = nil end
            end
            return unpack(t, 1, n)
        end
        -- `SecureCmdOptionParse("[combat] hide; show")` : les conditions de macro ne sont pas
        -- evaluees (pas d'etat de combat, de forme, de monture ici) : la premiere option sans
        -- condition l'emporte, sinon la derniere.
        SecureCmdOptionParse = SecureCmdOptionParse or function(texte)
            if type(texte) ~= "string" then return nil end
            local derniere
            for option in (texte .. ";"):gmatch("([^;]*);") do
                local sans = option:gsub("%b[]", "")
                sans = sans:match("^%s*(.-)%s*$")
                if not option:find("%[") then return sans end
                derniere = sans
            end
            return derniere
        end
        IsPVPTimerRunning = IsPVPTimerRunning or function() return false end
        GetPVPTimer = GetPVPTimer or function() return 0 end
        UnitPVPRank = UnitPVPRank or function() return 0 end
        GetPVPRankProgress = GetPVPRankProgress or function() return 0 end
        GetPVPLifetimeStats = GetPVPLifetimeStats or function() return 0, 0 end
        GetPVPSessionStats = GetPVPSessionStats or function() return 0, 0 end
        GetPVPYesterdayStats = GetPVPYesterdayStats or function() return 0, 0 end
        GetNumLanguages = GetNumLanguages or function() return 1 end
        GetLanguageByIndex = GetLanguageByIndex or function() return "Common" end
        CombatTextSetActiveUnit = CombatTextSetActiveUnit or function() end
        GetPVPRankInfo = GetPVPRankInfo or function() return nil, 0 end
        GetNumVoiceSessionMembersBySessionID = GetNumVoiceSessionMembersBySessionID or function() return 0 end
        GetVoiceSessionMemberInfoBySessionID = GetVoiceSessionMemberInfoBySessionID or function() return nil end
        GetNumVoiceSessions = GetNumVoiceSessions or function() return 0 end
        GetVoiceSessionInfo = GetVoiceSessionInfo or function() return nil end
        GetVoiceStatus = GetVoiceStatus or function() return false end
        IsVoiceChatEnabled = IsVoiceChatEnabled or function() return false end
        IsVoiceChatAllowed = IsVoiceChatAllowed or function() return false end
        OffhandHasShield = OffhandHasShield or function() return false end
        HasPetUI = HasPetUI or function() return false, false end
        -- Methodes de secours propres a un type de cadre : un addon teste `if cadre.SetPosition`
        -- pour distinguer son propre crochet (oUF), un modele 3D seul doit repondre.
        local modele = {
            Clear = rien, SetModelScale = rien, SetPosition = rien, SetFacing = rien, SetCamera = rien, SetLight = rien,
            SetModel = rien, SetUnit = rien, SetDisplayInfo = rien, SetCreature = rien, SetSequence = rien, ClearModel = rien,
            SetGlow = rien, SetFogColor = rien, SetFogFar = rien, SetFogNear = rien, ClearFog = rien, SetAnimation = rien,
            SetPortraitZoom = rien, GetModel = function() return "" end, GetModelScale = function() return 1 end,
            GetPosition = function() return 0, 0, 0 end, GetFacing = function() return 0 end,
        }
        __QUEST3D_METHODES_DE_SECOURS_PAR_TYPE__ = { Model = modele, PlayerModel = modele, DressUpModel = modele, TabardModel = modele }
        -- `EnumerateFrames(cadre)` : le cadre suivant dans l'ordre de creation, nil a la fin.
        EnumerateFrames = EnumerateFrames or function(cadre)
            local liste = rawget(_G, "__QUEST3D_CADRES_ORDONNES__")
            if not liste then return nil end
            return liste[(cadre and rawget(cadre, "__ordre") or 0) + 1]
        end
        GetTotemTimeLeft = GetTotemTimeLeft or function() return 0 end
        DestroyTotem = DestroyTotem or function() end
        MAX_PLAYER_LEVEL = MAX_PLAYER_LEVEL or 80
        MAX_PLAYER_LEVEL_TABLE = MAX_PLAYER_LEVEL_TABLE or { [0] = 60, [1] = 70, [2] = 80 }
        GetAccountExpansionLevel = GetAccountExpansionLevel or function() return 2 end
        GetExpansionLevel = GetExpansionLevel or function() return 2 end
        -- Methodes de chaine ajoutees par le client (`("x"):trim()`, `:split`, `:join`).
        string.trim = string.trim or strtrim
        string.split = string.split or strsplit
        string.join = string.join or strjoin
        string.trimr = string.trimr or function(s) return (s:gsub("%s+$", "")) end
        string.triml = string.triml or function(s) return (s:gsub("^%s+", "")) end
        -- Lua 5.0 (addons Vanilla) : `table.setn` ne fait plus rien, `table.getn` reste.
        table.setn = function() end
        -- Substituts de cadre de l'environnement restreint (`RestrictedFrames.lua`) : le client
        -- construit `{ [0] = cadre[0], [1] = cadre }` avec la metatable du cadre, et ses methodes
        -- passent par le userdata. Ici les methodes lisent leurs champs sur la table : le
        -- substitut renvoie donc toute lecture et toute ecriture au cadre qu'il represente.
        local setmetatable_brut = setmetatable
        setmetatable = function(t, m)
            if m ~= nil and type(t) == "table" then
                local ud, cadre = rawget(t, 0), rawget(t, 1)
                if ud ~= nil and type(cadre) == "table" and cadre ~= t and rawget(cadre, 0) == ud then
                    return setmetatable_brut(t, {
                        __index = function(_, cle) return cadre[cle] end,
                        __newindex = function(_, cle, valeur) cadre[cle] = valeur end,
                    })
                end
            end
            return setmetatable_brut(t, m)
        end
        -- `xpcall(f, gestionnaire, ...)` transmet ses arguments comme le Lua du client (Ace3
        -- moderne s'en sert dans `safecall`) ; Lua 5.1 d'origine les ignorait.
        local xpcall_51 = xpcall
        xpcall = function(f, gestionnaire, ...)
            local n = select([[#]], ...)
            if n == 0 then return xpcall_51(f, gestionnaire) end
            local args = { ... }
            return xpcall_51(function() return f(unpack(args, 1, n)) end, gestionnaire)
        end
        frexp = frexp or math.frexp
        ldexp = ldexp or math.ldexp
        atan2 = atan2 or math.atan2
        "#,
    )
    .set_name("compat_addons")
    .exec()?;

    // -- Methodes de widget des clients recents sans effet ici : posees derriere les methodes de
    // chaque type (voir `metatable_du_type`), donc jamais « attempt to call a nil value ».
    lua.load(
        r#"
        local rien = function() end
        -- TSK-1182 : un degrade (`SetGradientAlpha`, `SetGradient`) pris pour sa couleur moyenne. Sans lui, le
        -- blanc plein pose avant le degrade restait (lignes de la fenetre d'accueil de Spoken toutes blanches).
        -- shortcut: couleur moyenne, pas de degrade par sommet ; a remplacer si le rendu des aplats prend des coins.
        function __quest3d_degrade(self, r1, g1, b1, a1, r2, g2, b2, a2)
            if type(r1) ~= "number" or type(r2) ~= "number" then return end
            local r, g, b, a = (r1 + r2) / 2, ((g1 or 1) + (g2 or 1)) / 2, ((b1 or 1) + (b2 or 1)) / 2, ((a1 or 1) + (a2 or 1)) / 2
            if rawget(self, "__aplat") and self.SetTexture then
                local base = rawget(self, "colorA") or 1
                self:SetTexture(r, g, b, a * base)
            elseif self.SetVertexColor then
                self:SetVertexColor(r, g, b)
                if self.SetAlpha then self:SetAlpha(a) end
            end
        end
        local vrai = function() return true end
        local faux = function() return false end
        __QUEST3D_METHODES_DE_SECOURS__ = {
            SetFixedFrameStrata = rien, SetFixedFrameLevel = rien, SetIgnoreParentScale = rien, SetIgnoreParentAlpha = rien,
            SetPropagateKeyboardInput = rien, SetMouseClickEnabled = rien, SetMouseMotionEnabled = rien,
            IsMouseClickEnabled = vrai, IsMouseMotionEnabled = vrai, SetFlattensRenderLayers = rien, SetClipsChildren = rien,
            DoesClipChildren = faux, SetDontSavePosition = rien, SetTexelSnappingBias = rien, SetSnapToPixelGrid = rien,
            SetVertexOffset = rien, SetAtlas = rien, SetMaskTexture = rien, AddMaskTexture = rien, RemoveMaskTexture = rien,
            SetGradientAlpha = function(self, _, r1, g1, b1, a1, r2, g2, b2, a2) __quest3d_degrade(self, r1, g1, b1, a1, r2, g2, b2, a2) end,
            SetGradient = function(self, _, a, b, c, d, e, f)
                if type(a) == "table" and type(b) == "table" then
                    __quest3d_degrade(self, a.r, a.g, a.b, a.a or 1, b.r, b.g, b.b, b.a or 1)
                else
                    __quest3d_degrade(self, a, b, c, 1, d, e, f, 1)
                end
            end,
            SetDesaturation = rien, SetHorizTile = rien, SetVertTile = rien,
            SetNonBlocking = rien, SetSpacing = rien, SetWordWrap = function(self, v) rawset(self, '__sansRetour', v == false) end, SetNonSpaceWrap = rien, SetMaxLines = rien,
            SetIndentedWordWrap = rien, SetTextHeight = rien, SetObeyStepOnDrag = rien, SetStepsPerPage = rien,
            SetResizeBounds = rien, SetCountInvisibleLetters = rien, SetCursorPosition = rien, SetTextureSliceMargins = rien,
            SetTextureSliceMode = rien, EnableGamePadButton = rien, EnableGamePadStick = rien, SetWindow = rien,
            SetToplevel = rien, SetClampedToScreen = rien, SetClampRectInsets = rien, SetHyperlinksEnabled = rien,
            SetJustifyH = rien, SetJustifyV = rien, SetFontObject = rien, SetShadowOffset = rien, SetShadowColor = rien,
            SetDrawLayer = rien, SetColorTexture = function(self, r, g, b, a) if self.SetTexture then self:SetTexture(r, g, b, a) end end,
            SetShown = function(self, montre) if montre then self:Show() else self:Hide() end end,
            -- TSK-1182 : le portrait des sous-titres de Spoken en cree un ; sans lui, la ligne ne se preparait pas.
            -- shortcut: le masque n'est jamais applique (portrait carre), a brancher si un rendu masque arrive.
            CreateMaskTexture = function(self, nom, couche)
                local t = self:CreateTexture(nom, couche)
                t:Hide() t.Show = rien t.SetShown = rien
                return t
            end,
            Enable = function(self) self.enabled = true end, Disable = function(self) self.enabled = false end,
            GetSize = function(self) return self:GetWidth(), self:GetHeight() end,
            -- Regions (textures, chaines) : ancres et scripts lus comme sur un cadre.
            GetNumPoints = function(self) local p = rawget(self, "__points") return p and #p or 0 end,
            GetPoint = function(self, i)
                local p = rawget(self, "__points") p = p and p[i or 1]
                if p then return p.point, p.relativeTo, p.relativePoint, p.offsetX or 0, p.offsetY or 0 end
            end,
            HasScript = function(self, nom) return rawget(self, "__scripts") ~= nil end,
            DisableDrawLayer = rien, EnableDrawLayer = rien,
            GetOrientation = function(self) return self.orientation or "HORIZONTAL" end,
            GetStatusBarTexture = function(self)
                local t = rawget(self, "barTextureObjet")
                if not t and self.CreateTexture then t = self:CreateTexture(nil, "ARTWORK") rawset(self, "barTextureObjet", t) if self.barTexture then t:SetTexture(self.barTexture) end end
                return t
            end,
            GetMaxLines = function(self) return self.maxLines or 128 end,
            GetStatusBarColor = function(self) local c = self.barColor or { 1, 1, 1, 1 } return c[1], c[2], c[3], c[4] or 1 end,
            SetRotation = function(self, r) self.rotation = r end, GetRotation = function(self) return self.rotation or 0 end,
            SetTexCoordModifiesRect = rien, GetTexCoordModifiesRect = faux,
            SetOrientation = function(self, o) self.orientation = o end,
            -- ColorSelect (ColorPickerFrame) : couleur gardee sur le cadre, sans roue affichee.
            GetColorRGB = function(self) local c = self.__couleur or { 1, 1, 1 } return c[1], c[2], c[3] end,
            SetColorRGB = function(self, r, g, b) self.__couleur = { r or 1, g or 1, b or 1 } end,
            GetColorHSV = function(self) return 0, 0, 1 end, SetColorHSV = rien,
            GetColorValueTexture = function() return nil end, GetColorWheelTexture = function() return nil end,
            GetColorValueThumbTexture = function() return nil end, GetColorWheelThumbTexture = function() return nil end,
            SetColorValueTexture = rien, SetColorWheelTexture = rien, SetColorValueThumbTexture = rien, SetColorWheelThumbTexture = rien,
            GetRect = function(self) return self:GetLeft() or 0, self:GetBottom() or 0, self:GetWidth() or 0, self:GetHeight() or 0 end,
            GetScaledRect = function(self) return self:GetLeft() or 0, self:GetBottom() or 0, self:GetWidth() or 0, self:GetHeight() or 0 end,
            IsEnabled = function(self) return self.enabled ~= false end,
            SetEnabled = function(self, actif) if actif then if self.Enable then self:Enable() end elseif self.Disable then self:Disable() end end,
            GetDebugName = function(self) return self.GetName and self:GetName() or "<anonyme>" end,
            GetEffectiveAlpha = function(self) return self.GetAlpha and self:GetAlpha() or 1 end,
            IsForbidden = faux, IsDragging = faux, IsRectValid = vrai, IsAnchoringRestricted = faux,
            -- `protected="true"` du XML (gabarits securises) : explicitement protege, comme le client.
            IsProtected = function(self)
                local cadre = self
                if rawget(self, "__protected") == nil then
                    local ud = rawget(self, 0)
                    local par = ud and rawget(_G, "__QUEST3D_CADRE_DU_USERDATA__")
                    cadre = (par and par[ud]) or self
                end
                local p = rawget(cadre, "__protected") == true
                return p, p
            end,
            GetBoundsRect = function(self) return self:GetLeft() or 0, self:GetBottom() or 0, self:GetWidth() or 0, self:GetHeight() or 0 end,
            CanChangeAttribute = vrai, CanChangeProtectedState = vrai, IsMouseWheelEnabled = faux,
            AllowAttributeChanges = rien, SetForbidden = rien,
            SetPushedTextOffset = rien, GetPushedTextOffset = function() return 0, 0 end, SetHighlightLocked = rien,
            SetTextInsets = rien, SetAutoFocus = rien, SetBlinkSpeed = rien, SetAltArrowKeyMode = rien, SetMultiLine = rien,
            SetNumeric = rien, SetPassword = rien, SetSecureText = rien, Insert = rien, SetMaxBytes = rien, SetMaxLetters = rien,
            SetHistoryLines = rien, SetMinMaxValues = rien, SetValueStep = rien, SetOrientation = rien, SetReverseFill = rien,
            SetFillStyle = rien, SetRotatesTexture = rien, SetReverse = rien, SetDrawEdge = rien, SetDrawBling = rien,
            SetDrawSwipe = rien, SetSwipeColor = rien, SetEdgeTexture = rien, SetBlingTexture = rien, SetSwipeTexture = rien,
            SetHideCountdownNumbers = rien, SetCooldownUNIX = rien, SetCooldownDuration = rien, Pause = rien, Resume = rien,
            SetMapID = rien, SetZoom = rien, SetMinimapZoom = rien,
        }
        "#,
    )
    .set_name("methodes_de_secours")
    .exec()?;

    // -- Chaines et tables.
    globals.set("strconcat", lua.create_function(|_, args: LuaMultiValue| {
        let mut s = String::new();
        for v in args {
            s.push_str(&v.to_string()?);
        }
        Ok(s)
    })?)?;
    globals.set("tostringall", lua.create_function(|lua, args: LuaMultiValue| {
        let mut out = Vec::new();
        for v in args {
            out.push(LuaValue::String(lua.create_string(v.to_string()?)?));
        }
        Ok(LuaMultiValue::from_vec(out))
    })?)?;
    globals.set("getglobal", lua.create_function(|lua, nom: String| lua.globals().get::<LuaValue>(nom))?)?;
    globals.set("setglobal", lua.create_function(|lua, (nom, v): (String, LuaValue)| lua.globals().set(nom, v))?)?;
    // `debugstack(niveau, n_haut, n_bas)` : la pile Lua depuis `niveau` (1 = l'appelant), comme le client.
    lua.load(
        r#"
        local traceback = debug and debug.traceback
        debugstack = function(niveau, _haut, _bas)
            if not traceback then return "" end
            niveau = tonumber(niveau) or 1
            local pile = traceback("", niveau + 1) or ""
            pile = pile:gsub("^%s*stack traceback:%s*", "")
            -- TSK-936 suite : les fichiers comme le client les nomme (LibGraph-2.0 retrouve son
            -- dossier par `AddOns\...` dans la pile) : [string "Addon/f.lua"] -> Interface\AddOns\Addon\f.lua.
            pile = pile:gsub('%[string "([^"]-%.[lx][um][al])"%]', function(chemin)
                chemin = chemin:gsub("/", "\\")
                if chemin:find("^FrameXML\\") then return "Interface\\" .. chemin end
                return "Interface\\AddOns\\" .. chemin
            end)
            return pile
        end
        debuglocals = debuglocals or function() return "" end
        debug = nil
        "#,
    )
    .set_name("debugstack")
    .exec()?;

    // TSK-936 suite : groupes d'animation (`Frame:CreateAnimationGroup`, `CreateAnimation`)
    // tenus en Lua et avances par `__QUEST3D_TICK_TIMERS__`. Seule l'animation `Alpha` a un
    // effet (l'alpha du parent) ; `Translation`, `Scale`, `Rotation` et `Path` ne tiennent que
    // leurs reglages et leurs scripts (`OnPlay`, `OnUpdate`, `OnFinished`, `OnLoop`, `OnStop`).
    lua.load(
        r#"
        __QUEST3D_ANIMATIONS__ = __QUEST3D_ANIMATIONS__ or {}
        local Animation, Groupe = {}, {}
        Animation.__index, Groupe.__index = Animation, Groupe
        local function appeler(objet, script, ...)
            local f = objet.__scripts[script]
            if f then
                local ok, err = pcall(f, objet, ...)
                if not ok then geterrorhandler()(err) end
            end
        end
        local function scripts(T)
            function T:SetScript(nom, f) self.__scripts[nom] = f end
            function T:GetScript(nom) return self.__scripts[nom] end
            function T:HasScript() return true end
            function T:HookScript(nom, f)
                local avant = self.__scripts[nom]
                self.__scripts[nom] = avant and function(...) avant(...) f(...) end or f
            end
        end
        scripts(Animation) scripts(Groupe)

        function Animation:GetObjectType() return self.__type end
        function Animation:IsObjectType(t) return t == "Animation" or t == self.__type end
        function Animation:GetName() return self.__nom end
        function Animation:GetParent() return self.__groupe end
        function Animation:SetParent(g) self.__groupe = g end
        function Animation:GetRegionParent() return self.__groupe.__parent end
        function Animation:GetTarget() return self.__cible or self.__groupe.__parent end
        function Animation:SetTarget(c) self.__cible = c end
        function Animation:SetTargetKey(k) self.__cible = self.__groupe.__parent[k] end
        function Animation:SetDuration(d) self.__duree = tonumber(d) or 0 end
        function Animation:GetDuration() return self.__duree end
        function Animation:SetStartDelay(d) self.__avant = tonumber(d) or 0 end
        function Animation:GetStartDelay() return self.__avant end
        function Animation:SetEndDelay(d) self.__apres = tonumber(d) or 0 end
        function Animation:GetEndDelay() return self.__apres end
        function Animation:SetOrder(o) self.__ordre = tonumber(o) or 1 end
        function Animation:GetOrder() return self.__ordre end
        function Animation:SetSmoothing(l) self.__lissage = l end
        function Animation:GetSmoothing() return self.__lissage or "NONE" end
        function Animation:SetMaxFramerate() end
        function Animation:GetProgress() return self.__progres or 0 end
        function Animation:GetSmoothProgress() return self.__progres or 0 end
        function Animation:GetElapsed() return self.__ecoule or 0 end
        function Animation:IsPlaying() return self.__groupe.__joue and self.__actif or false end
        function Animation:IsPaused() return self.__groupe.__pause end
        function Animation:IsDone() return not self.__groupe.__joue end
        function Animation:IsStopped() return not self.__groupe.__joue end
        function Animation:IsDelaying() return false end
        function Animation:Play() self.__groupe:Play() end
        function Animation:Stop() self.__groupe:Stop() end
        function Animation:Pause() self.__groupe:Pause() end
        -- Alpha (3.3.5 : SetChange ; clients recents : SetFromAlpha / SetToAlpha).
        function Animation:SetChange(v) self.__change = tonumber(v) or 0 end
        function Animation:GetChange() return self.__change or 0 end
        function Animation:SetFromAlpha(v) self.__de = tonumber(v) end
        function Animation:SetToAlpha(v) self.__vers = tonumber(v) end
        function Animation:GetFromAlpha() return self.__de end
        function Animation:GetToAlpha() return self.__vers end
        -- Translation, Scale, Rotation, Path : reglages tenus, sans effet visuel.
        function Animation:SetOffset(x, y) self.__dx, self.__dy = x, y end
        function Animation:GetOffset() return self.__dx or 0, self.__dy or 0 end
        function Animation:SetScale(x, y) self.__sx, self.__sy = x, y end
        function Animation:GetScale() return self.__sx or 1, self.__sy or 1 end
        function Animation:SetFromScale(x, y) self.__sx0, self.__sy0 = x, y end
        function Animation:SetToScale(x, y) self.__sx, self.__sy = x, y end
        function Animation:SetScaleFrom(x, y) self.__sx0, self.__sy0 = x, y end
        function Animation:SetScaleTo(x, y) self.__sx, self.__sy = x, y end
        function Animation:SetOrigin(p, x, y) self.__origine = { p, x, y } end
        function Animation:GetOrigin() local o = self.__origine or {} return o[1] or "CENTER", o[2] or 0, o[3] or 0 end
        function Animation:SetDegrees(d) self.__degres = tonumber(d) or 0 end
        function Animation:GetDegrees() return self.__degres or 0 end
        function Animation:SetRadians(r) self.__degres = (tonumber(r) or 0) * 180 / math.pi end
        function Animation:GetRadians() return (self.__degres or 0) * math.pi / 180 end
        function Animation:SetCurve(c) self.__courbe = c end
        function Animation:GetCurve() return self.__courbe or "NONE" end
        function Animation:CreateControlPoint(nom)
            local point = { __nom = nom, SetOffset = Animation.SetOffset, GetOffset = Animation.GetOffset, SetOrder = Animation.SetOrder, GetOrder = Animation.GetOrder, GetName = Animation.GetName, __ordre = 1 }
            self.__points = self.__points or {}
            table.insert(self.__points, point)
            return point
        end
        function Animation:GetControlPoints() return unpack(self.__points or {}) end
        function Animation:GetMaxFramerate() return 0 end

        function Groupe:GetObjectType() return "AnimationGroup" end
        function Groupe:IsObjectType(t) return t == "AnimationGroup" end
        function Groupe:GetName() return self.__nom end
        function Groupe:GetParent() return self.__parent end
        function Groupe:SetParent(p) self.__parent = p end
        function Groupe:CreateAnimation(genre, nom, _gabarit)
            local a = setmetatable({ __type = genre or "Animation", __nom = nom, __groupe = self, __duree = 0, __avant = 0, __apres = 0, __ordre = 1, __scripts = {} }, Animation)
            table.insert(self.__animations, a)
            return a
        end
        function Groupe:GetAnimations() return unpack(self.__animations) end
        function Groupe:SetLooping(l) self.__boucle = l or "NONE" end
        function Groupe:GetLooping() return self.__boucle end
        function Groupe:GetLoopState()
            if not self.__joue then return "NONE" end
            return self.__sens == -1 and "REVERSE" or "FORWARD"
        end
        function Groupe:GetDuration()
            local par_ordre = {}
            for _, a in ipairs(self.__animations) do
                local o = a.__ordre or 1
                local d = (a.__avant or 0) + (a.__duree or 0) + (a.__apres or 0)
                if d > (par_ordre[o] or 0) then par_ordre[o] = d end
            end
            local total = 0
            for _, d in pairs(par_ordre) do total = total + d end
            return total
        end
        function Groupe:GetProgress()
            local d = self:GetDuration()
            if d <= 0 then return self.__joue and 0 or 1 end
            return math.min(1, (self.__ecoule or 0) / d)
        end
        function Groupe:GetElapsed() return self.__ecoule or 0 end
        function Groupe:IsPlaying() return self.__joue and not self.__pause end
        function Groupe:IsPaused() return (self.__joue and self.__pause) or false end
        function Groupe:IsDone() return not self.__joue end
        function Groupe:IsPendingFinish() return self.__finir or false end
        function Groupe:SetToFinalAlpha(b) self.__alpha_finale = b and true or false end
        function Groupe:IsSetToFinalAlpha() return self.__alpha_finale or false end
        function Groupe:SetIgnoreFramerateThrottle() end
        function Groupe:Play(inverse)
            if self.__joue and self.__pause then
                self.__pause = false
                appeler(self, "OnPlay")
                return
            end
            self.__joue, self.__pause, self.__ecoule, self.__finir = true, false, 0, false
            self.__sens = inverse and -1 or 1
            local p = self.__parent
            self.__alpha_initiale = (p and p.GetAlpha and p:GetAlpha()) or 1
            self.__derniere = GetTime()
            table.insert(__QUEST3D_ANIMATIONS__, self)
            for _, a in ipairs(self.__animations) do a.__progres, a.__ecoule = 0, 0 end
            appeler(self, "OnPlay")
            for _, a in ipairs(self.__animations) do appeler(a, "OnPlay") end
        end
        function Groupe:Pause()
            if self.__joue and not self.__pause then
                self.__pause = true
                appeler(self, "OnPause")
            end
        end
        function Groupe:Restart() self:Stop() self:Play() end
        function Groupe:__restaurer()
            local p = self.__parent
            if p and p.SetAlpha and self.__alpha_initiale and not self.__alpha_finale then p:SetAlpha(self.__alpha_initiale) end
        end
        function Groupe:Stop()
            if not self.__joue then return end
            self.__joue, self.__pause = false, false
            for _, a in ipairs(self.__animations) do a.__actif = false appeler(a, "OnStop") end
            self:__restaurer()
            appeler(self, "OnStop")
        end
        function Groupe:Finish() if self.__joue then self.__finir = true end end
        -- Avance les animations a `progres` (0..1) du groupe : alpha du parent et scripts OnUpdate.
        function Groupe:__appliquer(progres, dt)
            local duree = self:GetDuration()
            local t = progres * duree
            local ordres, tri, debut, cumul = {}, {}, {}, 0
            for _, a in ipairs(self.__animations) do ordres[a.__ordre or 1] = true end
            for o in pairs(ordres) do table.insert(tri, o) end
            table.sort(tri)
            for _, o in ipairs(tri) do
                debut[o] = cumul
                local plus_long = 0
                for _, a in ipairs(self.__animations) do
                    if (a.__ordre or 1) == o then
                        local d = (a.__avant or 0) + (a.__duree or 0) + (a.__apres or 0)
                        if d > plus_long then plus_long = d end
                    end
                end
                cumul = cumul + plus_long
            end
            local alpha = self.__alpha_initiale or 1
            for _, a in ipairs(self.__animations) do
                local d0 = (debut[a.__ordre or 1] or 0) + (a.__avant or 0)
                local pr
                if (a.__duree or 0) > 0 then pr = math.max(0, math.min(1, (t - d0) / a.__duree)) else pr = (t >= d0 or duree <= 0) and 1 or 0 end
                a.__progres = pr
                a.__ecoule = math.max(0, math.min(a.__duree or 0, t - d0))
                a.__actif = pr > 0 and pr < 1
                if a.__type == "Alpha" and pr > 0 then
                    local de = a.__de or alpha
                    local vers = a.__vers or (de + (a.__change or 0))
                    if self.__sens == -1 then de, vers = vers, de end
                    alpha = de + (vers - de) * pr
                end
                if pr > 0 then appeler(a, "OnUpdate", dt) end
            end
            local p = self.__parent
            if p and p.SetAlpha then p:SetAlpha(math.max(0, math.min(1, alpha))) end
        end
        function __QUEST3D_TICK_ANIMATIONS__()
            local maintenant = GetTime()
            local i = 1
            while i <= #__QUEST3D_ANIMATIONS__ do
                local g = __QUEST3D_ANIMATIONS__[i]
                if not g.__joue then
                    table.remove(__QUEST3D_ANIMATIONS__, i)
                elseif g.__pause then
                    g.__derniere = maintenant
                    i = i + 1
                else
                    local dt = maintenant - (g.__derniere or maintenant)
                    g.__derniere = maintenant
                    g.__ecoule = (g.__ecoule or 0) + dt
                    local duree = g:GetDuration()
                    local fini = g.__finir or g.__ecoule >= duree
                    g:__appliquer(fini and 1 or (duree > 0 and g.__ecoule / duree or 1), dt)
                    appeler(g, "OnUpdate", dt)
                    if not fini then
                        i = i + 1
                    elseif g.__boucle == "REPEAT" and not g.__finir then
                        g.__ecoule = 0
                        appeler(g, "OnLoop", "FORWARD")
                        i = i + 1
                    elseif g.__boucle == "BOUNCE" and not g.__finir then
                        g.__ecoule = 0
                        g.__sens = -g.__sens
                        appeler(g, "OnLoop", g.__sens == 1 and "FORWARD" or "REVERSE")
                        i = i + 1
                    else
                        g.__joue, g.__finir = false, false
                        for _, a in ipairs(g.__animations) do a.__actif = false appeler(a, "OnFinished") end
                        g:__restaurer()
                        appeler(g, "OnFinished")
                        table.remove(__QUEST3D_ANIMATIONS__, i)
                    end
                end
            end
        end
        function __QUEST3D_CREATE_ANIMATION_GROUP__(parent, nom)
            local g = setmetatable({ __parent = parent, __nom = nom, __animations = {}, __scripts = {}, __boucle = "NONE", __joue = false, __pause = false, __sens = 1 }, Groupe)
            if nom and nom ~= "" then
                local parent_nom = parent and parent.GetName and parent:GetName() or ""
                nom = nom:gsub("%$[Pp][Aa][Rr][Ee][Nn][Tt]", parent_nom)
                g.__nom = nom
                _G[nom] = g
            end
            return g
        end
        "#,
    )
    .set_name("animations")
    .exec()?;
    globals.set("debugprofilestop", lua.create_function(move |_, ()| Ok(depart.elapsed().as_secs_f64() * 1000.0))?)?;
    globals.set("debugprofilestart", lua.create_function(|_, ()| Ok(()))?)?;

    // -- Session.
    globals.set("IsLoggedIn", lua.create_function(|lua, ()| Ok(lua.globals().get::<Option<bool>>("__QUEST3D_LOGGED_IN__")?.unwrap_or(true)))?)?;
    let st = state.clone();
    globals.set("GetRealmName", lua.create_function(move |_, ()| {
        // Le premier royaume connu de l'ecran de connexion ; « Quest3D » sans liste.
        let nom = st.read().realms.first().map(|r| r.name.clone()).unwrap_or_default();
        Ok(if nom.is_empty() { "Quest3D".to_string() } else { nom })
    })?)?;
    globals.set("ReloadUI", lua.create_function(|_, ()| {
        log::info!("[addons] ReloadUI() demande par un addon : sans effet dans Quest3D");
        Ok(())
    })?)?;

    // -- Souris et clavier.
    globals.set("GetMouseFocus", lua.create_function(|_, ()| Ok(LuaValue::Nil))?)?;
    globals.set("GetMouseButtonClicked", lua.create_function(|_, ()| Ok("LeftButton"))?)?;
    globals.set("IsMouseButtonDown", lua.create_function(|_, _b: Option<LuaValue>| Ok(false))?)?;
    globals.set("IsModifierKeyDown", lua.create_function(|lua, ()| {
        let g = lua.globals();
        let mut bas = false;
        for f in ["IsShiftKeyDown", "IsControlKeyDown", "IsAltKeyDown"] {
            if let Ok(fun) = g.get::<LuaFunction>(f) {
                bas |= fun.call::<Option<bool>>(()).ok().flatten().unwrap_or(false);
            }
        }
        Ok(bas)
    })?)?;
    globals.set("GetCurrentKeyBoardFocus", lua.create_function(|_, ()| Ok(LuaValue::Nil))?)?;
    globals.set("SetOverrideBindingClick", lua.create_function(|_, _a: LuaMultiValue| Ok(()))?)?;
    globals.set("SetOverrideBinding", lua.create_function(|_, _a: LuaMultiValue| Ok(()))?)?;
    globals.set("ClearOverrideBindings", lua.create_function(|_, _a: LuaValue| Ok(()))?)?;

    // -- Unites et objets.
    // 10.x : `UnitNameUnmodified` (nom sans deguisement) = `UnitName` ici.
    globals.set("UnitNameUnmodified", lua.create_function(|lua, unit: String| {
        let f: LuaFunction = lua.globals().get("UnitName")?;
        f.call::<LuaMultiValue>(unit)
    })?)?;
    globals.set("GetNormalizedRealmName", lua.create_function(|lua, ()| {
        let f: LuaFunction = lua.globals().get("GetRealmName")?;
        let nom: String = f.call(())?;
        Ok(nom.chars().filter(|c| c.is_alphanumeric()).collect::<String>())
    })?)?;
    globals.set("GetUnitName", lua.create_function(|lua, (unit, _serveur): (String, Option<bool>)| {
        let f: LuaFunction = lua.globals().get("UnitName")?;
        f.call::<LuaMultiValue>(unit)
    })?)?;
    globals.set("UnitCreatureType", lua.create_function(|lua, unit: String| {
        let joueur: LuaFunction = lua.globals().get("UnitIsPlayer")?;
        Ok(if joueur.call::<Option<bool>>(unit).ok().flatten().unwrap_or(false) { Some("Humanoid".to_string()) } else { None })
    })?)?;
    globals.set("GetPlayerInfoByGUID", lua.create_function(|_, _g: LuaValue| Ok(LuaMultiValue::new()))?)?;
    globals.set("GetItemIcon", lua.create_function(|lua, objet: LuaValue| {
        let f: LuaFunction = lua.globals().get("GetItemInfo")?;
        let infos = f.call::<LuaMultiValue>(objet)?;
        Ok(infos.into_iter().nth(9).unwrap_or(LuaValue::Nil))
    })?)?;
    // TSK-1054 : GetItemCount(id | nom | lien [, banque]) -> nombre porte (sacs 0-4 et equipement),
    // banque et sacs de banque compris si `banque` est vrai, comme le client.
    let st = state.clone();
    globals.set("GetItemCount", lua.create_function(move |_, (objet, banque): (LuaValue, Option<LuaValue>)| {
        let banque = banque.is_some_and(|v| !matches!(v, LuaValue::Nil | LuaValue::Boolean(false)));
        let s = st.read();
        Ok(nombre_d_objets(&s, &objet, banque))
    })?)?;
    globals.set("GetItemSpell", lua.create_function(|_, _a: LuaValue| Ok(LuaMultiValue::new()))?)?;
    globals.set("GetContainerItemID", lua.create_function(|lua, (sac, case): (i64, i64)| {
        let f: LuaFunction = lua.globals().get("GetContainerItemLink")?;
        let lien = f.call::<Option<String>>((sac, case))?;
        Ok(lien.and_then(|l| l.split("item:").nth(1).and_then(|r| r.split(':').next()).and_then(|n| n.parse::<i64>().ok())))
    })?)?;
    globals.set("GetCoinTextureString", lua.create_function(|_, (cuivre, _taille): (i64, Option<i64>)| Ok(texte_monnaie(cuivre)))?)?;
    globals.set("GetMoneyString", lua.create_function(|_, (cuivre, _sep): (i64, Option<bool>)| Ok(texte_monnaie(cuivre)))?)?;
    // TSK-1067 : forme active (indice 1.. dans la barre des formes, 0 sans forme) et changement de
    // forme au clic (le sort de la forme, lance sur soi ; le serveur fait le reste).
    let st = state.clone();
    globals.set("GetShapeshiftForm", lua.create_function(move |_, _b: Option<bool>| {
        let s = st.read();
        let forme = s.contexte_de_cout.forme;
        Ok(s.formes_connues
            .iter()
            .position(|f| if f.forme == 0 { s.player.auras.iter().any(|a| a.spell_id == f.sort) } else { forme != 0 && f.forme == forme })
            .map_or(0, |i| i + 1))
    })?)?;
    let st = state.clone();
    globals.set("CastShapeshiftForm", lua.create_function(move |_, i: usize| {
        let mut s = st.write();
        let Some(f) = i.checked_sub(1).and_then(|k| s.formes_connues.get(k)).cloned() else { return Ok(()) };
        // TSK-1067 : la forme active, recliquee, se quitte (`CMSG_CANCEL_AURA`), comme le client.
        if f.forme != 0 && f.forme == s.contexte_de_cout.forme {
            s.auras_a_annuler.push(f.sort);
        } else {
            s.pending_casts.push((f.sort, Some("player".into())));
        }
        Ok(())
    })?)?;
    globals.set("SpellCanTargetUnit", lua.create_function(|_, _u: String| Ok(false))?)?;
    globals.set("SpellTargetUnit", lua.create_function(|_, _u: String| Ok(()))?)?;
    globals.set("AssistUnit", lua.create_function(|_, _u: Option<String>| Ok(()))?)?;
    globals.set("FocusUnit", lua.create_function(|_, _u: Option<String>| Ok(()))?)?;

    // -- Camera : le client Bevy la pilote ; les appels d'addons sont acceptes sans effet.
    for nom in ["SetView", "ResetView", "CameraZoomIn", "CameraZoomOut", "FlipCameraYaw", "MoveViewLeftStart", "MoveViewLeftStop", "MoveViewRightStart", "MoveViewRightStop", "SaveView", "CameraOrSelectOrMoveStart", "CameraOrSelectOrMoveStop"] {
        globals.set(nom, lua.create_function(|_, _a: LuaMultiValue| Ok(()))?)?;
    }
    globals.set("GetCameraZoom", lua.create_function(|_, ()| Ok(10.0))?)?;

    Ok(())
}

/// `12g 34s 56c` comme `GetCoinTextureString` sans ses icones.
fn texte_monnaie(cuivre: i64) -> String {
    let (or, reste) = (cuivre / 10_000, cuivre % 10_000);
    let (argent, cuivre) = (reste / 100, reste % 100);
    let mut s = String::new();
    if or > 0 {
        s.push_str(&format!("{or}g "));
    }
    if or > 0 || argent > 0 {
        s.push_str(&format!("{argent}s "));
    }
    s.push_str(&format!("{cuivre}c"));
    s
}

/// TSK-1054 : l'objet vise par `GetItemCount` (identifiant, lien `item:N` ou nom exact) et son
/// nombre dans les sacs portes et l'equipement, plus la banque si demandee.
pub fn nombre_d_objets(s: &LuaGameState, objet: &LuaValue, banque: bool) -> u32 {
    let (id, nom): (Option<u32>, Option<String>) = match objet {
        LuaValue::Integer(n) => (u32::try_from(*n).ok(), None),
        LuaValue::Number(n) => (Some(*n as u32), None),
        LuaValue::String(t) => {
            let t = t.to_string_lossy().to_string();
            match t.split("item:").nth(1).and_then(|r| r.split(':').next()).and_then(|n| n.parse().ok()).or_else(|| t.parse().ok()) {
                Some(n) => (Some(n), None),
                None => (None, Some(t)),
            }
        }
        _ => return 0,
    };
    let vise = |o: &crate::state::ItemData| (id == Some(o.id)) || nom.as_deref().is_some_and(|n| o.name == n);
    let sacs: Vec<u32> = if banque { (0..=11).chain([crate::state::SAC_BANQUE]).collect() } else { (0..=4).collect() };
    let dans_les_sacs: u32 = sacs.iter().filter_map(|b| s.bags.get(b)).flatten().flatten().filter(|o| vise(o)).map(|o| o.count.max(1)).sum();
    let equipe: u32 = s.equipment.iter().flatten().filter(|o| vise(o)).map(|o| o.count.max(1)).sum();
    dans_les_sacs + equipe
}

#[cfg(test)]
mod tests {
    /// TSK-1182 : `CreateMaskTexture` rend une texture jamais affichee (le masque du portrait de Spoken).
    #[test]
    fn tsk1182_create_mask_texture() {
        let e = crate::LuaEngine::new().unwrap();
        let (masque_cache, ajout_ok): (bool, bool) = e
            .lua
            .load("local f = CreateFrame('Frame') local m = f:CreateMaskTexture() m:SetAllPoints() m:Show() local t = f:CreateTexture() t:AddMaskTexture(m) return not m:IsShown(), true")
            .eval()
            .unwrap();
        assert!(masque_cache && ajout_ok);
    }

    /// TSK-1182 : un aplat blanc suivi d'un degrade prend la couleur moyenne du degrade (restait blanc).
    #[test]
    fn tsk1182_un_degrade_remplace_l_aplat_blanc() {
        let e = crate::LuaEngine::new().unwrap();
        let (r, a): (f32, f32) = e
            .lua
            .load("local f = CreateFrame('Frame') local t = f:CreateTexture() t:SetTexture(1, 1, 1, 1) t:SetGradientAlpha('HORIZONTAL', 0.8, 0.6, 0, 0.2, 0.8, 0.6, 0, 0) return t.colorR, t.colorA")
            .eval()
            .unwrap();
        assert!((r - 0.8).abs() < 1e-4 && (a - 0.1).abs() < 1e-4, "{r} {a}");
    }

    /// TSK-1150 : `C_AddOns.GetAddOnInfo` rend la forme moderne ; la fonction globale garde celle de 3.3.5.
    #[test]
    fn tsk1150_c_addons_get_addon_info_a_la_forme_moderne() {
        let dossier = quest3d_plateforme::env::temp_dir().join(format!("quest3d_tsk1150_info_{}", std::process::id()));
        let _ = quest3d_plateforme::fs::remove_dir_all(&dossier);
        quest3d_plateforme::fs::create_dir_all(dossier.join("Paquet")).unwrap();
        quest3d_plateforme::fs::write(dossier.join("Paquet/Paquet.toc"), "## Title: Paquet\n## LoadOnDemand: 1\np.lua\n").unwrap();
        quest3d_plateforme::fs::write(dossier.join("Paquet/p.lua"), "").unwrap();
        let e = crate::LuaEngine::new().unwrap();
        e.charger_les_addons_tiers(&dossier, &dossier.join("sv"));
        let (moderne, raison, ancien): (bool, Option<String>, bool) = e
            .lua
            .load("local _, _, _, chargeable, raison = C_AddOns.GetAddOnInfo('Paquet') local _, _, _, actif = GetAddOnInfo('Paquet') return chargeable, raison, actif")
            .eval()
            .unwrap();
        assert!(moderne && raison.is_none() && ancien);
        let _ = quest3d_plateforme::fs::remove_dir_all(&dossier);
    }

    /// TSK-1067 : `autoUnshift` (chat -> ours, chat -> soin) et forme active recliquee (sortie).
    #[test]
    fn tsk1067_quitter_la_forme() {
        use crate::state::FormeConnue;
        let e = crate::LuaEngine::new().unwrap();
        {
            let mut s = e.state.write();
            s.formes_connues = vec![
                FormeConnue { sort: 5487, forme: 5, ..Default::default() },
                FormeConnue { sort: 768, forme: 1, ..Default::default() },
                FormeConnue { sort: 2457, forme: 17, ..Default::default() },
            ];
            s.formes_postures.insert(17);
            // Ours et Toucher guerisseur interdits en forme ; Griffe (sans l'attribut) absente.
            s.sorts_hors_forme.insert(5487, 0);
            s.sorts_hors_forme.insert(26979, 0);
            s.sorts_hors_forme.insert(9999, 1); // autorise en chat par son masque
            s.contexte_de_cout.forme = 1;
        }
        let s = e.state.read();
        assert_eq!(s.forme_a_quitter(5487), Some(768), "chat -> ours : quitter le chat");
        assert_eq!(s.forme_a_quitter(26979), Some(768));
        assert_eq!(s.forme_a_quitter(27000), None, "Griffe se lance en chat");
        assert_eq!(s.forme_a_quitter(9999), None, "masque Stances");
        drop(s);
        e.state.write().contexte_de_cout.forme = 17;
        assert_eq!(e.state.read().forme_a_quitter(5487), None, "une posture ne se quitte pas");
        e.state.write().contexte_de_cout.forme = 1;
        e.lua.load("CastShapeshiftForm(2)").exec().unwrap();
        assert_eq!(e.state.read().auras_a_annuler, vec![768], "forme active recliquee : sortie");
        assert!(e.state.read().pending_casts.is_empty());
        e.lua.load("CastShapeshiftForm(1)").exec().unwrap();
        assert_eq!(e.state.read().pending_casts.len(), 1, "autre forme : lancee");
    }

    use crate::engine::LuaEngine;

    /// TSK-936 suite : un groupe d'animation joue, finit, boucle et restaure l'alpha du parent.
    #[test]
    fn les_groupes_d_animation_jouent_et_finissent() {
        let engine = LuaEngine::new().unwrap();
        let r: Vec<String> = engine
            .eval(
                r##"
                local out = {}
                local f = CreateFrame("Frame", "CadreAnime", UIParent)
                local g = f:CreateAnimationGroup("$parentFondu")
                local a = g:CreateAnimation("Alpha")
                a:SetChange(-1) a:SetDuration(0) a:SetOrder(1)
                local b = g:CreateAnimation("Translation")
                b:SetOffset(10, 20) b:SetDuration(0) b:SetOrder(2)
                local fini, joue = 0, 0
                g:SetScript("OnFinished", function() fini = fini + 1 end)
                g:SetScript("OnPlay", function() joue = joue + 1 end)
                g:Play()
                table.insert(out, "nom=" .. tostring(g:GetName()) .. " global=" .. tostring(CadreAnimeFondu == g))
                table.insert(out, "joue=" .. tostring(g:IsPlaying()) .. " onplay=" .. joue .. " animations=" .. select("#", g:GetAnimations()))
                __QUEST3D_TICK_TIMERS__()
                table.insert(out, "apres=" .. tostring(g:IsDone()) .. " fini=" .. fini .. " alpha=" .. f:GetAlpha())
                g:SetToFinalAlpha(true)
                g:Play()
                __QUEST3D_TICK_TIMERS__()
                table.insert(out, "finale=" .. f:GetAlpha())
                f:SetAlpha(1)
                local boucles = 0
                g:SetLooping("REPEAT")
                g:SetScript("OnLoop", function() boucles = boucles + 1 end)
                g:Play()
                __QUEST3D_TICK_TIMERS__()
                __QUEST3D_TICK_TIMERS__()
                table.insert(out, "boucles=" .. boucles .. " encore=" .. tostring(g:IsPlaying()))
                g:Stop()
                table.insert(out, "stop=" .. tostring(g:IsDone()) .. " type=" .. g:GetObjectType() .. "/" .. a:GetObjectType())
                return out
                "##,
            )
            .unwrap();
        assert_eq!(
            r,
            vec![
                "nom=CadreAnimeFondu global=true",
                "joue=true onplay=1 animations=2",
                "apres=true fini=1 alpha=1",
                "finale=0",
                "boucles=2 encore=true",
                "stop=true type=AnimationGroup/Alpha",
            ]
        );
    }

    /// TSK-936 suite : `debugstack` nomme les fichiers comme le client.
    #[test]
    fn debugstack_nomme_les_fichiers_comme_le_client() {
        let engine = LuaEngine::new().unwrap();
        engine.lua.load("function __SONDE_PILE__() local s = debugstack(1, 1, 0) return s end").set_name("MonAddon/Libs/Lib-1.0/Lib-1.0.lua").exec().unwrap();
        let pile: String = engine.eval("local p = __SONDE_PILE__() return p").unwrap();
        assert!(pile.starts_with("Interface\\AddOns\\MonAddon\\Libs\\Lib-1.0\\Lib-1.0.lua:1:"), "{pile}");
        assert!(pile.contains("AddOns\\MonAddon\\Libs\\Lib-1.0\\"), "{pile}");
    }

    /// TSK-1054 : par identifiant, lien ou nom ; banque seulement si demandee ; equipement compte.
    #[test]
    fn get_item_count_compte_sacs_equipement_et_banque() {
        use crate::state::{ItemData, SAC_BANQUE};
        let e = crate::LuaEngine::new().unwrap();
        {
            let mut s = e.state.write();
            let lin = |count| Some(ItemData { id: 2589, name: "Linen Cloth".into(), count, ..Default::default() });
            s.bags.insert(0, vec![lin(3), None, lin(2)]);
            s.bags.insert(1, vec![lin(5)]);
            s.bags.insert(SAC_BANQUE, vec![lin(20)]);
            s.bags.insert(5, vec![lin(1)]);
            s.equipment[15] = Some(ItemData { id: 2901, name: "Mining Pick".into(), count: 1, ..Default::default() });
        }
        let n = |code: &str| e.lua.load(code).eval::<u32>().unwrap();
        assert_eq!(n("return GetItemCount(2589)"), 10);
        assert_eq!(n("return GetItemCount('|cffffffff|Hitem:2589:0:0:0:0:0:0:0:0|h[Linen Cloth]|h|r')"), 10);
        assert_eq!(n("return GetItemCount('Linen Cloth')"), 10);
        assert_eq!(n("return GetItemCount(2589, true)"), 31);
        assert_eq!(n("return GetItemCount(2901)"), 1);
        assert_eq!(n("return GetItemCount(12345)"), 0);
    }
}
