//! TSK-1283 : l'avant-jeu de l'interface 4.4 (Cata Classic). Installe en mode Cata seulement, apres le socle et
//! avant les addons : `C_Login`, `GetCharacterInfo` a 35 valeurs, fond de connexion, bouchons des services payants.
//! Les intentions passent par les memes champs `pending_*` que le GlueXML 3.3.5 (`glue.rs`, inchange) : l'hote les
//! traite sans savoir quelle interface les a posees.

use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::state::LuaGameState;

/// Nom de fichier de la race 4.4 (`ChrRaces.ClientFilestring`), par identifiant.
fn fichier_de_race(id: u8) -> &'static str {
    match id {
        1 => "Human",
        2 => "Orc",
        3 => "Dwarf",
        4 => "NightElf",
        5 => "Scourge",
        6 => "Tauren",
        7 => "Gnome",
        8 => "Troll",
        9 => "Goblin",
        10 => "BloodElf",
        11 => "Draenei",
        22 => "Worgen",
        _ => "",
    }
}

/// Nom de fichier de la classe, par identifiant `ChrClasses`.
fn fichier_de_classe(id: u8) -> &'static str {
    match id {
        1 => "WARRIOR",
        2 => "PALADIN",
        3 => "HUNTER",
        4 => "ROGUE",
        5 => "PRIEST",
        6 => "DEATHKNIGHT",
        7 => "SHAMAN",
        8 => "MAGE",
        9 => "WARLOCK",
        11 => "DRUID",
        _ => "",
    }
}

/// Ce que le moteur 4.4 publie sans que l'interface le definisse. Les valeurs `LE_AURORA_STATE_*` et
/// `LE_WOW_CONNECTION_STATE_*` sont choisies localement (le Lua ne fait que les comparer entre elles).
const AVANT_JEU: &str = r#"
LE_AURORA_STATE_NONE, LE_AURORA_STATE_CONNECTING, LE_AURORA_STATE_SELECT_ACCOUNT = 0, 1, 2
LE_AURORA_STATE_ENTER_CAPTCHA, LE_AURORA_STATE_ENTER_EXTRA_AUTH, LE_AURORA_STATE_LEGAL_AGREEMENT = 3, 4, 5
LE_WOW_CONNECTION_STATE_NONE, LE_WOW_CONNECTION_STATE_CONNECTING, LE_WOW_CONNECTION_STATE_IN_QUEUE = 0, 1, 2

-- Etat de connexion, tenu par l'hote (`glue_lua`) avant chaque LOGIN_STATE_CHANGED.
__QUEST3D_LOGIN__ = { aurora = LE_AURORA_STATE_NONE, connecte = false, wow = LE_WOW_CONNECTION_STATE_NONE, erreur = nil }
local L = __QUEST3D_LOGIN__
local faux = function() return false end
local rien = function() end
local vide = function() return {} end
-- Bouchon de service : une fonction qui rend une liste (`Get...Info`, `...Distributions`...) rend une liste vide,
-- les autres rendent faux (`...Data` d'un service absent : faux, comme nil pour le Lua).
local function bouchon(_, nom)
    if type(nom) == "string" and (nom:match("Info$") or nom:match("Infos$") or nom:match("Distributions$") or nom:match("List$") or nom:match("Products$") or nom:match("Groups$")) then return vide end
    return faux
end

C_Login = {
    GetState = function() return L.aurora, L.connecte, L.wow, false, false end,
    Login = function(nom, saisie)
        -- Le Lua passe la zone de saisie du mot de passe, et la vide aussitot apres.
        local mdp = type(saisie) == "table" and saisie.GetText and saisie:GetText() or saisie
        __Quest3D_Connexion(nom or "", mdp or "")
    end,
    GetLastError = function() if L.erreur then return "WOW", 0, L.erreur, nil, "" end end,
    ClearLastError = function() L.erreur = nil end,
    DisconnectFromServer = function() DisconnectFromServer() end,
    IsLauncherLogin = faux, AttemptedLauncherLogin = faux, IsReconnectLoginPossible = faux, IsLoginReady = function() return true end,
    GetCachedCredentials = rien, GetLogonQueueInfo = faux, GetWaitQueueInfo = faux, GetExtraAuthInfo = rien,
    RequestAutoRealmJoin = rien, GetAccountSuspensionRemainingTime = function() return 0 end, CachedLoginStatus = rien,
    IsLoginBlocked = faux, GetLoginBlockInfo = rien,
}
C_Reincarnation = C_Reincarnation or { IsReincarnating = faux }
C_RealmList = C_RealmList or { GetAvailableCategories = vide, IsRealmListComplete = faux, RequestChangeRealmList = rien, ClearRealmList = rien, GetRealmInfo = rien }

function GetNumVisibleCharacters() return GetNumCharacters() end
function GetCharacterListUpdate() __QUEST3D_LISTE_DEMANDEE__ = true end
IsCharacterListUpdatePending, IsCharacterListUpdateRequested = faux, faux
function GetCharacterSelection() return __QUEST3D_PERSO_CHOISI__ or (GetNumCharacters() > 0 and 1 or 0) end
local selectionner = SelectCharacter
function SelectCharacter(i) __QUEST3D_PERSO_CHOISI__ = i ; if selectionner then selectionner(i) end end

-- 35 valeurs (CharacterSelect.lua) : les 10 du 3.3.5, completees.
local info_335 = GetCharacterInfo
function GetCharacterInfo(i)
    local nom, race, classe, niveau, zone, sexe, fantome, pcc, prc, pfc = info_335(i)
    if not nom then return nil end
    local race_id, classe_id, fichier_race, fichier_classe, guid = __Quest3D_PersoCata(i)
    return nom, race, fichier_race, classe, fichier_classe, classe_id, niveau, zone, sexe, fantome,
        pcc, prc, pfc, false, guid, nil, nil, nil, false, nil, false, false, false, false, nil, nil, nil, false,
        nil, nil, nil, nil, nil, nil, false
end
function GetCharacterRace(i) local _, race, fichier = GetCharacterInfo(i) ; return race, fichier end

function GetLoginScreenBackground(haute, basse) return haute or basse end
-- TSK-1286 : le Lua 4.4 passe la valeur telle quelle a `SetCharSelectBackground`, qui attend un chemin de scene
-- (le 3.3.5 rend un nom de race). Race du fichier de la race, scene propre au chevalier de la mort.
function GetSelectBackgroundModel(id)
    local _, _, race, _, classe = GetCharacterInfo(id)
    local n = classe == "DEATHKNIGHT" and "DeathKnight" or race
    if not n or n == "" then return "" end
    return "Interface\\Glues\\Models\\UI_" .. n .. "\\UI_" .. n .. ".m2"
end
-- Ecran courant pour l'hote (decor 3D de l'avant-jeu), tenu par GlueParent en 4.4.
function GetGlueScreen() return GlueParent_GetCurrentScreen and GlueParent_GetCurrentScreen() or "login" end
function InitializeCharacterScreenData() end
function LogAuroraClient() end
GetKioskLoginInfo = GetKioskLoginInfo or rien
ClearSavedAccountList = ClearSavedAccountList or rien
-- shortcut: pas de logo d'extension (table de l'extension non lue) ; le logo est cache, a brancher pour l'immersion.
GetExpansionDisplayInfo = GetExpansionDisplayInfo or rien
GetPhysicalScreenSize = GetPhysicalScreenSize or function() return GetScreenWidth and GetScreenWidth() or 1024, GetScreenHeight and GetScreenHeight() or 768 end
-- Ecran des personnages (CharacterSelect.lua) : fonctions du moteur sans equivalent sur le serveur de test.
local vrai = function() return true end
CanCreateCharacter, HasCheckedSystemRequirements = vrai, vrai
for _, n in ipairs({ "CanUpgradeExpansion", "EnableChangeFaction", "GetCharacterUndeleteStatus", "GetExpansionTrialInfo",
                     "GetSoMNotificationEnabled", "HideGMOnly", "IsCharacterSelfFound", "IsCharacterVASLocked",
                     "IsCompetitiveModeEnabled", "IsExpansionTrial", "IsNameReservationOnly", "IsVASEnabledOnRealm",
                     "IsVeteranTrialAccount", "IsWowTokenLimitedModeEnabled" }) do _G[n] = _G[n] or faux end
for _, n in ipairs({ "CheckCharacterUndeleteCooldown", "ClearAccountCharacters", "CopyAccountCharacterFromLive",
                     "CopyAccountDataFromLive", "EndCharacterUndelete", "KioskDeleteAllCharacters", "RequestAccountCharacters",
                     "SaveCharacterOrder", "SetCheckedSystemRequirements", "SetLastCharacterGuid", "StartCharacterUndelete",
                     "UndeleteCharacter", "GetAccountCharacterInfo", "GetLaunchETA" }) do _G[n] = _G[n] or rien end
function GetNumAccountCharacters() return 0 end
-- showPlayers, numHorde, numAlliance (CharacterSelect.lua) : rien a montrer.
function GetPlayersOnServer() return false, 0, 0 end
function GetMaximumExpansionLevel() return LE_EXPANSION_LEVEL_CURRENT end
GetMinimumExpansionLevel = GetMaximumExpansionLevel
function GetCharacterInfoByGUID(guid)
    for i = 1, GetNumCharacters() do
        if select(15, GetCharacterInfo(i)) == guid then return GetCharacterInfo(i) end
    end
end
function SetInCharacterSelect() end
IsKioskModeEnabled = IsKioskModeEnabled or faux

-- TSK-1291 : creation de personnage 4.4. Races et classes de Cataclysm (identifiants `ChrRaces`, `ChrClasses`),
-- combinaisons du jeu 4.x ; la selection vit ici, la creation part par `__Quest3D_CreerCata` (identifiants bruts).
-- shortcut: apparence par defaut (pas de personnalisation ni d'apercu 3D propres), a brancher sur ChrCustomization*.
-- Ordre des boutons de `CharacterCreate.xml` : 1 a 5 et 12 a gauche (Alliance, worgen en bas), 6 a 9, 11 puis 10 a
-- droite (Horde) : la 11e race (gobelin) s'affiche au-dessus de la 10e (elfe de sang).
local RACES = {
    { 1, "Humain", "Human", "Alliance" }, { 3, "Nain", "Dwarf", "Alliance" }, { 4, "Elfe de la nuit", "NightElf", "Alliance" },
    { 7, "Gnome", "Gnome", "Alliance" }, { 11, "Draenei", "Draenei", "Alliance" },
    { 2, "Orc", "Orc", "Horde" }, { 5, "Mort-vivant", "Scourge", "Horde" }, { 6, "Tauren", "Tauren", "Horde" },
    { 8, "Troll", "Troll", "Horde" }, { 10, "Elfe de sang", "BloodElf", "Horde" },
    { 9, "Gobelin", "Goblin", "Horde" }, { 22, "Worgen", "Worgen", "Alliance" },
}
local CLASSES = {
    { 1, "Guerrier", "WARRIOR" }, { 2, "Paladin", "PALADIN" }, { 3, "Chasseur", "HUNTER" }, { 4, "Voleur", "ROGUE" },
    { 5, "Pretre", "PRIEST" }, { 6, "Chevalier de la mort", "DEATHKNIGHT" }, { 7, "Chaman", "SHAMAN" },
    { 8, "Mage", "MAGE" }, { 9, "Demoniste", "WARLOCK" }, { 11, "Druide", "DRUID" },
}
local COMBINAISONS = {
    [1] = { 1, 2, 3, 4, 5, 6, 8, 9 }, [3] = { 1, 2, 3, 4, 5, 6, 7, 8, 9 }, [4] = { 1, 3, 4, 5, 6, 8, 11 },
    [7] = { 1, 4, 5, 6, 8, 9 }, [11] = { 1, 2, 3, 5, 6, 7, 8 }, [22] = { 1, 3, 4, 5, 6, 8, 9, 11 },
    [2] = { 1, 3, 4, 6, 7, 8, 9 }, [5] = { 1, 3, 4, 5, 6, 8, 9 }, [6] = { 1, 2, 3, 5, 6, 7, 11 },
    [8] = { 1, 3, 4, 5, 6, 7, 8, 9, 11 }, [10] = { 1, 2, 3, 4, 5, 6, 8, 9 }, [9] = { 1, 3, 4, 5, 6, 7, 8, 9 },
}
local function race(id) for _, r in ipairs(RACES) do if r[1] == id then return r end end end
local function classe(id) for _, c in ipairs(CLASSES) do if c[1] == id then return c end end end
local function valide(r, c) for _, x in ipairs(COMBINAISONS[r] or {}) do if x == c then return true end end return false end
local selection = { race = 1, classe = 1, sexe = 0 }
local function donnees_de_classe(c) return c and { classID = c[1], name = c[2], fileName = c[3], enabled = valide(selection.race, c[1]) } end
C_CharacterCreation = setmetatable({
    GetNumCharacterTemplates = function() return 0 end,
    GetAvailableRaces = function()
        local t = {}
        for _, r in ipairs(RACES) do t[#t + 1] = { raceID = r[1], name = r[2], fileName = r[3], enabled = true, factionInternalName = r[4] } end
        return t
    end,
    GetAvailableClasses = function()
        local t = {}
        for _, c in ipairs(CLASSES) do t[#t + 1] = donnees_de_classe(c) end
        return t
    end,
    IsRaceClassValid = valide,
    GetSelectedRace = function() return selection.race end,
    SetSelectedRace = function(id)
        if not race(id) then return end
        selection.race = id
        if not valide(id, selection.classe) then selection.classe = COMBINAISONS[id][1] end
    end,
    GetSelectedClass = function() return donnees_de_classe(classe(selection.classe)) end,
    SetSelectedClass = function(id) if valide(selection.race, id) then selection.classe = id end end,
    GetSelectedSex = function() return selection.sexe end,
    SetSelectedSex = function(s) selection.sexe = (s == 1) and 1 or 0 end,
    GetNameForRace = function(id) local r = race(id or selection.race) if r then return r[2], r[3] end end,
    GetFactionForRace = function(id) local r = race(id or selection.race) if r then return r[4], r[4] end end,
    GetRaceIDFromName = function(nom) for _, r in ipairs(RACES) do if r[3] == nom then return r[1] end end end,
    GetRaceDataByID = function(id) local r = race(id) return r and { raceID = r[1], name = r[2], fileName = r[3], enabled = true, factionInternalName = r[4] } end,
    -- Libelles des cinq personnalisations (peau, visage, cheveux, couleur, pilosite) ; "" masque la ligne.
    GetCustomizationDetails = function(i) return ({ [0] = "Peau", "Visage", "Coiffure", "Couleur des cheveux", "Pilosite faciale" })[i] or "" end,
    CycleCharCustomization = rien, RandomizeCharCustomization = rien, ResetCharCustomize = rien,
    SetCharCustomizeFrame = rien, UpdateCustomizationScene = rien, ClearCharacterTemplate = rien,
    GetCharacterCreateFacing = function() return 0 end, SetCharacterCreateFacing = rien,
    GetCharacterCreateType = function() return 0 end, SetCharacterCreateType = rien,
    IsCharacterNameValid = function(n) return type(n) == "string" and #n >= 2 end,
    RequestRandomName = rien,
    CreateCharacter = function(nom) __Quest3D_CreerCata(nom, selection.race, selection.classe, selection.sexe) end,
}, { __index = bouchon })
function SetInCharacterCreate() end
Enum = Enum or {}
Enum.CharCustomizationTypeMeta = Enum.CharCustomizationTypeMeta or { MinValue = 0, MaxValue = 4, NumValues = 5 }
"#;

/// Installe l'avant-jeu 4.4 dans `lua` (deja muni de `glue::register`, dont il reprend les intentions).
pub fn installer(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let g = lua.globals();
    let st = state.clone();
    g.set(
        "__Quest3D_Connexion",
        lua.create_function(move |_, (compte, mdp): (String, String)| {
            st.write().pending_login = Some((compte, mdp));
            Ok(())
        })?,
    )?;
    let st = state.clone();
    g.set(
        "__Quest3D_CreerCata",
        lua.create_function(move |_, (nom, race, classe, sexe): (String, u8, u8, u8)| {
            st.write().pending_char_create_cata = Some((nom, race, classe, sexe));
            Ok(())
        })?,
    )?;
    let st = state;
    g.set(
        "__Quest3D_PersoCata",
        lua.create_function(move |_, i: usize| {
            let s = st.read();
            Ok(s.characters.get(i.saturating_sub(1)).map(|c| (c.race_id, c.class_id, fichier_de_race(c.race_id), fichier_de_classe(c.class_id), format!("Player-0-{:016X}", c.guid))).unwrap_or_default())
        })?,
    )?;
    lua.load(AVANT_JEU).set_name("glue_cata").exec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::CharacterSelectData;

    #[test]
    fn tsk1283_c_login_et_liste_des_personnages_4_4() {
        let moteur = crate::LuaEngine::new().unwrap();
        moteur.state.write().characters = vec![CharacterSelectData { name: "Lulu".into(), race: "Humain".into(), class: "Mage".into(), race_id: 1, class_id: 8, level: 10, guid: 0x2A, ..Default::default() }];
        installer(&moteur.lua, moteur.state.clone()).unwrap();
        // La zone de saisie est lue avant d'etre videe par le Lua.
        moteur.lua.load(r##"local zone = { texte = "secret", GetText = function(s) return s.texte end } ; C_Login.Login("qatest", zone) ; zone.texte = """##).exec().unwrap();
        assert_eq!(moteur.state.read().pending_login, Some(("qatest".into(), "secret".into())));
        let (n, nom, fichier, classe_id, niveau, guid, dernier, ecran): (u32, String, String, u8, u32, String, bool, bool) = moteur
            .lua
            .load(r##"local t = { GetCharacterInfo(1) } ; local a, c, w = C_Login.GetState() ; return select("#", GetCharacterInfo(1)), t[1], t[3], t[6], t[7], t[15], t[35], c"##)
            .eval()
            .unwrap();
        assert_eq!((n, nom.as_str(), fichier.as_str(), classe_id, niveau, guid.as_str(), dernier, ecran), (35, "Lulu", "Human", 8, 10, "Player-0-000000000000002A", false, false));
        let fond: String = moteur.lua.load("return GetSelectBackgroundModel(1)").eval().unwrap();
        assert_eq!(fond, r"Interface\Glues\Models\UI_Human\UI_Human.m2");
        let (montre, horde, alliance): (bool, i64, i64) = moteur.lua.load("return GetPlayersOnServer()").eval().unwrap();
        assert!(!montre && horde == 0 && alliance == 0);
        moteur.lua.load("SelectCharacter(1) ; EnterWorld()").exec().unwrap();
        assert!(moteur.state.read().pending_enter_world && moteur.state.read().pending_char_select == Some(1));
    }
}
