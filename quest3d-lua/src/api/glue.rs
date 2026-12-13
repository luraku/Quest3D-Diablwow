//! Bindings de l'API Blizzard Glue (AccountLogin, RealmList, CharacterSelect, CharacterCreate)
//! Conforme à DEC-028 / Lot L5 (TSK-519).

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::sync::Arc;
use parking_lot::RwLock;
use mlua::prelude::*;
use crate::state::LuaGameState;

/// TSK-773 : races du client 3.3.5a, dans l'ordre des boutons de l'ecran de creation (Alliance puis
/// Horde) : (identifiant `ChrRaces`, nom, nom de fichier, faction). `GetSelectedRace` rend la
/// position (base 1) dans cette liste, pas l'identifiant ; `CreateCharacter` convertit.
pub const RACES_CREATION: [(u8, &str, &str, &str); 10] = [
    (1, "Human", "Human", "Alliance"),
    (3, "Dwarf", "Dwarf", "Alliance"),
    (4, "Night Elf", "NightElf", "Alliance"),
    (7, "Gnome", "Gnome", "Alliance"),
    (11, "Draenei", "Draenei", "Alliance"),
    (2, "Orc", "Orc", "Horde"),
    (5, "Undead", "Scourge", "Horde"),
    (6, "Tauren", "Tauren", "Horde"),
    (8, "Troll", "Troll", "Horde"),
    (10, "Blood Elf", "BloodElf", "Horde"),
];

/// TSK-1031 : nom de la scene d'avant-jeu (`Interface\\Glues\\Models\\UI_<nom>`) d'une race ; le
/// chevalier de la mort (classe 6) a la sienne. Vide pour une race inconnue.
pub fn nom_de_scene(race_id: u8, class_id: u8) -> &'static str {
    if class_id == 6 {
        return "DeathKnight";
    }
    RACES_CREATION.iter().find(|r| r.0 == race_id).map_or("", |r| r.2)
}

/// Classes du client 3.3.5a, par identifiant croissant : (identifiant `ChrClasses`, nom, nom de fichier).
pub const CLASSES_CREATION: [(u8, &str, &str); 10] = [
    (1, "Warrior", "WARRIOR"),
    (2, "Paladin", "PALADIN"),
    (3, "Hunter", "HUNTER"),
    (4, "Rogue", "ROGUE"),
    (5, "Priest", "PRIEST"),
    (6, "Death Knight", "DEATHKNIGHT"),
    (7, "Shaman", "SHAMAN"),
    (8, "Mage", "MAGE"),
    (9, "Warlock", "WARLOCK"),
    (11, "Druid", "DRUID"),
];

/// Classes jouables par race (identifiants `ChrClasses`) : copie de `playercreateinfo` du serveur de test
/// (AzerothCore, `acore_world`, releve du 2026-10-06 ; les 62 combinaisons ont ete creees puis supprimees
/// par `quest3d-net/examples/tsk773_creation_exhaustive.rs`). Le serveur reste l'autorite : il coupe la
/// connexion sur une combinaison absente de cette table.
fn classes_de_la_race(race_id: u8) -> &'static [u8] {
    match race_id {
        1 => &[1, 2, 4, 5, 6, 8, 9],
        2 => &[1, 3, 4, 6, 7, 9],
        3 => &[1, 2, 3, 4, 5, 6],
        4 => &[1, 3, 4, 5, 6, 11],
        5 => &[1, 4, 5, 6, 8, 9],
        6 => &[1, 3, 6, 7, 11],
        7 => &[1, 4, 6, 8, 9],
        8 => &[1, 3, 4, 5, 6, 7, 8],
        10 => &[2, 3, 4, 5, 6, 8, 9],
        11 => &[1, 2, 3, 5, 6, 7, 8],
        _ => &[],
    }
}

/// Positions (base 1) dans les listes ci-dessus : la race et la classe forment-elles une combinaison valide ?
pub fn race_classe_valide(race_pos: u8, classe_pos: u8) -> bool {
    let race = RACES_CREATION.get(usize::from(race_pos).wrapping_sub(1));
    let classe = CLASSES_CREATION.get(usize::from(classe_pos).wrapping_sub(1));
    match (race, classe) {
        (Some(r), Some(c)) => classes_de_la_race(r.0).contains(&c.0),
        _ => false,
    }
}

/// Choisit une race (position base 1). Comme le client, la classe est remplacee par la premiere
/// classe valide quand l'ancienne n'existe pas pour cette race.
fn choisir_race(c: &mut crate::state::CharacterCreateState, pos: u8) {
    c.selected_race = pos;
    if !race_classe_valide(pos, c.selected_class.max(1)) {
        c.selected_class = (1..=CLASSES_CREATION.len() as u8).find(|&k| race_classe_valide(pos, k)).unwrap_or(1);
    }
}

/// TSK-1432 : valeurs offertes pour l'option d'apparence `option` de l'ecran de creation (1 peau, 2 visage,
/// 3 coiffure, 4 couleur des cheveux, 5 pilosite : ordre de `CHAR_CUSTOMIZATION<n>_DESC`), pour la race, le sexe et
/// la classe choisis : le visage depend de la peau, la couleur de la coiffure. Triees, sans doublon.
pub fn valeurs_d_apparence(s: &LuaGameState, option: u8) -> Vec<u8> {
    let c = &s.char_create_state;
    let race = RACES_CREATION.get(usize::from(c.selected_race.max(1)) - 1).map_or(0, |r| r.0);
    let classe = CLASSES_CREATION.get(usize::from(c.selected_class.max(1)) - 1).map_or(0, |k| k.0);
    let Some(entrees) = s.apparences_creation.get(&(race, u8::from(c.selected_sex == 3))) else { return Vec::new() };
    let offertes = entrees.iter().filter(|e| !e.3 || classe == 6);
    let mut v: Vec<u8> = match option {
        1 => offertes.filter(|e| e.0 == 0).map(|e| e.2).collect(),
        2 => offertes.filter(|e| e.0 == 1 && e.2 == c.skin_color).map(|e| e.1).collect(),
        3 => offertes.filter(|e| e.0 == 3).map(|e| e.1).collect(),
        4 => offertes.filter(|e| e.0 == 3 && e.1 == c.hair_style).map(|e| e.2).collect(),
        5 => offertes.filter(|e| e.0 == 2).map(|e| e.1).collect(),
        _ => Vec::new(),
    };
    v.sort_unstable();
    v.dedup();
    v
}

fn valeur_d_apparence(c: &mut crate::state::CharacterCreateState, option: u8) -> &mut u8 {
    match option {
        1 => &mut c.skin_color,
        2 => &mut c.face_type,
        3 => &mut c.hair_style,
        4 => &mut c.hair_color,
        _ => &mut c.facial_hair,
    }
}

/// Ramene chaque option hors de ses valeurs offertes a la premiere (apres un changement de race, de sexe, de classe,
/// de peau ou de coiffure), dans l'ordre des dependances.
fn normaliser_apparence(s: &mut LuaGameState) {
    for option in 1..=5 {
        let v = valeurs_d_apparence(s, option);
        let courante = valeur_d_apparence(&mut s.char_create_state, option);
        if !v.is_empty() && !v.contains(courante) {
            *courante = v[0];
        }
    }
}

/// `CycleCharCustomization(option, sens)` : valeur suivante (sens > 0) ou precedente, en boucle.
fn parcourir_apparence(s: &mut LuaGameState, option: u8, sens: i32) {
    let v = valeurs_d_apparence(s, option);
    if v.is_empty() {
        return;
    }
    let courante = valeur_d_apparence(&mut s.char_create_state, option);
    let i = v.iter().position(|x| x == courante).unwrap_or(0) as i32;
    *courante = v[(i + sens.signum()).rem_euclid(v.len() as i32) as usize];
    normaliser_apparence(s);
}

/// `RandomizeCharCustomization` : chaque option tiree parmi ses valeurs offertes, peau et coiffure d'abord (le visage
/// et la couleur en dependent). `tirage(n)` rend un indice dans `0..n`.
fn tirer_apparence(s: &mut LuaGameState, mut tirage: impl FnMut(usize) -> usize) {
    for option in 1..=5 {
        let v = valeurs_d_apparence(s, option);
        if !v.is_empty() {
            *valeur_d_apparence(&mut s.char_create_state, option) = v[tirage(v.len()).min(v.len() - 1)];
        }
    }
}

/// TSK-1432 : `GetHairCustomization` / `GetFacialHairCustomization` (libelles `HAIR_<x>_STYLE`, `FACIAL_HAIR_<x>`) :
/// champs `HairCustomization` et `FacialHairCustomization[homme, femme]` de `ChrRaces.dbc` 3.3.5a.
fn personnalisation_de_la_race(race: u8) -> (&'static str, [&'static str; 2]) {
    match race {
        1..=3 => ("NORMAL", ["NORMAL", "PIERCINGS"]),
        4 => ("NORMAL", ["NORMAL", "MARKINGS"]),
        5 => ("NORMAL", ["FEATURES", "FEATURES"]),
        6 => ("HORNS", ["NORMAL", "HAIR"]),
        7 | 10 => ("NORMAL", ["NORMAL", "EARRINGS"]),
        8 => ("NORMAL", ["TUSKS", "TUSKS"]),
        9 => ("NORMAL", ["NORMAL", "NONE"]),
        11 => ("NORMAL", ["NORMAL", "HORNS"]),
        _ => ("NORMAL", ["NORMAL", "NORMAL"]),
    }
}

/// Version du client emulee. `GetClientVersion` et `GetBuildInfo` la rendent
/// toutes deux : une seule verite, sinon l'ecran de connexion et le reste de
/// l'interface afficheraient des versions differentes.
const VERSION: &str = "3.3.5";
const VERSION_INTERNE: &str = "12340";
const DATE_DE_BUILD: &str = "Jun 24 2010";

/// L'avant-jeu du client 3.3.5a a son propre `GetBuildInfo`, a cinq retours (`AccountLogin_OnLoad` :
/// `versionType, buildType, version, internalVersion, date`, affiches par `VERSION_TEMPLATE`
/// « Version 3.3.5 (12340) (Release) »). Celui du jeu (TSK-934, quatre retours) est pose par `register`
/// pour les addons ; le moteur de l'avant-jeu, distinct, le remplace par celui-ci (TSK-1184).
pub fn get_build_info_de_l_avant_jeu(lua: &Lua) -> LuaResult<()> {
    lua.globals().set(
        "GetBuildInfo",
        lua.create_function(|_, ()| Ok(("Version", "Release", VERSION, VERSION_INTERNE, DATE_DE_BUILD)))?,
    )
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let globals = lua.globals();

    // 1. Table globale GlueParent (si non existante)
    if globals.get::<Option<LuaTable>>("GlueParent")?.is_none() {
        let glue_parent = lua.create_table()?;
        glue_parent.set("GetName", lua.create_function(|_, this: LuaTable| {
            Ok(crate::api::frame::nom_de_widget(&this))
        })?)?;
        glue_parent.set("name", "GlueParent")?;
        glue_parent.set("__name", "GlueParent")?;
        glue_parent.set("isShown", true)?;
        glue_parent.set("width", 1024.0f32)?;
        glue_parent.set("height", 768.0f32)?;
        glue_parent.set("scale", 1.0f32)?;
        glue_parent.set("IsShown", lua.create_function(|_, this: LuaTable| this.get::<bool>("isShown"))?)?;
        glue_parent.set("GetWidth", lua.create_function(|_, this: LuaTable| this.get::<f32>("width"))?)?;
        glue_parent.set("GetHeight", lua.create_function(|_, this: LuaTable| this.get::<f32>("height"))?)?;
        glue_parent.set("GetScale", lua.create_function(|_, this: LuaTable| this.get::<f32>("scale"))?)?;
        glue_parent.set("GetCenter", lua.create_function(|_, this: LuaTable| {
            let w = this.get::<f32>("width").unwrap_or(1024.0);
            let h = this.get::<f32>("height").unwrap_or(768.0);
            Ok((w / 2.0, h / 2.0))
        })?)?;
        let glue_children = lua.create_table()?;
        glue_parent.set("__children", glue_children)?;
        let glue_regions = lua.create_table()?;
        glue_parent.set("__regions", glue_regions)?;
        globals.set("GlueParent", glue_parent)?;
    }

    // 2. Fonctions d'authentification et connexion (AccountLogin)
    let st = state.clone();
    globals.set(
        "DefaultServerLogin",
        lua.create_function(move |_, (account, password): (String, String)| {
            let mut s = st.write();
            s.pending_login = Some((account.clone(), password));
            s.saved_account_name = account;
            Ok(())
        })?,
    )?;

    // 2 ter. TSK-519 : les trois reglages propres a Quest3D — serveur, port et
    // provenance des assets. Ils n'existent pas dans l'API Blizzard : le prefixe
    // `Quest3D_` le dit, pour qu'on ne les confonde jamais avec une fonction du
    // client d'origine, et pour qu'ils sautent aux yeux le jour ou l'on compare
    // notre ecran de connexion au sien.
    let st = state.clone();
    globals.set(
        "Quest3D_GetServer",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok((s.server_host.clone(), s.server_port.clone()))
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "Quest3D_SetServer",
        lua.create_function(move |_, (hote, port): (String, String)| {
            let mut s = st.write();
            s.server_host = hote;
            s.server_port = port;
            Ok(())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "Quest3D_GetPipeline",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(s.pipeline_mode.clone())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "Quest3D_SetPipeline",
        lua.create_function(move |_, mode: String| {
            let mut s = st.write();
            s.pipeline_mode = mode;
            Ok(())
        })?,
    )?;

    // L'ordre de cette liste est celui du bouton de l'ecran de connexion : le
    // premier element est le defaut, `mpq` (lecture directe du client), cf.
    // `ConnectionParams::default`.
    globals.set(
        "Quest3D_GetPipelineChoices",
        lua.create_function(|lua, ()| {
            let tbl = lua.create_table()?;
            for (i, mode) in ["mpq", "bake", "auto", "dual", "cdn"].iter().enumerate() {
                tbl.set(i + 1, *mode)?;
            }
            Ok(tbl)
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetSavedAccountName",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(s.saved_account_name.clone())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "SetSavedAccountName",
        lua.create_function(move |_, name: String| {
            let mut s = st.write();
            s.saved_account_name = name;
            Ok(())
        })?,
    )?;

    globals.set(
        "GetSavedAccountList",
        // TSK-550 : une chaine (`!compte1|compte2`, le `!` marquant le choisi),
        // que `AccountLogin_SetupAccountListDDL` compare a "" : c'est la liste
        // des comptes de jeu d'un compte Battle.net. Quest3D n'en a pas ; une
        // table, jamais egale a "", faisait sortir la liste et descendre le
        // champ du mot de passe.
        lua.create_function(|_, ()| Ok(String::new()))?,
    )?;

    globals.set(
        "SetSavedAccountList",
        lua.create_function(|_, _list: LuaMultiValue| Ok(()))?,
    )?;

    // TSK-550 : le bouton « Annuler » de la boite d'etat (`StatusDialogClick`)
    // et `CancelLogin` abandonnent la connexion en cours ; l'hote coupe.
    for nom in ["CancelLogin", "StatusDialogClick"] {
        let st = state.clone();
        globals.set(
            nom,
            lua.create_function(move |_, ()| {
                st.write().pending_cancel_login = true;
                Ok(())
            })?,
        )?;
    }

    // TSK-550 : `CharacterSelect_Exit` quitte le royaume puis revient a
    // l'ecran de connexion.
    let st = state.clone();
    globals.set(
        "DisconnectFromServer",
        lua.create_function(move |_, ()| {
            st.write().pending_disconnect = true;
            Ok(())
        })?,
    )?;

    globals.set(
        "AccountLogin_Exit",
        lua.create_function(|_, ()| Ok(()))?,
    )?;

    globals.set(
        "QuitGame",
        lua.create_function(|_, ()| Ok(()))?,
    )?;

    globals.set(
        "QuitGameAndServer",
        lua.create_function(|_, ()| Ok(()))?,
    )?;

    globals.set(
        "GetClientVersion",
        lua.create_function(|_, ()| {
            Ok((VERSION, VERSION_INTERNE, DATE_DE_BUILD, 30300))
        })?,
    )?;

    // L'`OnLoad` d'`AccountLogin` commence par cet appel, pour remplir
    // `AccountLoginVersion` via `VERSION_TEMPLATE` ("%s %s (%s) (%s)\n%s").
    // L'ordre des retours est celui qu'attend `AccountLogin.lua` :
    // `versionType, buildType, version, internalVersion, date`.
    globals.set(
        "GetBuildInfo",
        // TSK-934 : la signature du client 3.3.5a, que les addons lisent
        // (`select(4, GetBuildInfo())` pour la version d'interface) : version,
        // build, date, tocversion.
        lua.create_function(|_, ()| Ok((VERSION, VERSION_INTERNE, DATE_DE_BUILD, 30300)))?,
    )?;

    // `CinematicsFrame_OnLoad` en tire son nombre de films d'introduction, un
    // par extension : 2 = Wrath of the Lich King.
    globals.set(
        "GetClientExpansionLevel",
        lua.create_function(|_, ()| Ok(2u32))?,
    )?;

    // Le Lua declare ici quel cadre porte le modele 3D du personnage. Le nom
    // est retenu pour que l'apercu puisse s'y accrocher ; le rendu lui-meme
    // n'est pas encore branche.
    let st = state.clone();
    globals.set(
        "SetCharSelectModelFrame",
        lua.create_function(move |_, nom: String| {
            st.write().char_select_model_frame = Some(nom);
            Ok(())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "SetCharCustomizeFrame",
        lua.create_function(move |_, nom: String| {
            st.write().char_customize_frame = Some(nom);
            Ok(())
        })?,
    )?;

    // 2 bis. Le reste de l'API que les `OnLoad`/`OnShow` des quatre ecrans
    // appellent. Mesure du 22/09/2026 : 77 globales du Lua Glue manquent a
    // l'hote, mais seules ces 18 sont sur le chemin nominal (connexion,
    // royaumes, selection, creation) ; les autres servent aux ecrans de
    // paiement, de CLUF ou de message de compte, qu'on ne traverse pas.
    // Les valeurs rendues decrivent un compte ordinaire, sans essai gratuit
    // ni jeton d'authentification.
    globals.set("IsStreamingTrial", lua.create_function(|_, ()| Ok(false))?)?;
    globals.set("IsTrialAccount", lua.create_function(|_, ()| Ok(false))?)?;
    globals.set("GetUsesToken", lua.create_function(|_, ()| Ok(false))?)?;
    // Le Lua remet le jeton a zero quand on decoche « retenir le compte » :
    // rien a retenir ici, mais l'appel doit exister sinon la connexion coupe.
    globals.set("SetUsesToken", lua.create_function(|_, _: LuaMultiValue| Ok(()))?)?;
    globals.set("ReadyForAccountDataTimes", lua.create_function(|_, ()| Ok(()))?)?;
    globals.set("RequestRealmSplitInfo", lua.create_function(|_, ()| Ok(()))?)?;
    globals.set("GetCharacterListUpdate", lua.create_function(|_, ()| Ok(()))?)?;
    // `GetBillingPlan` rend `paymentPlan, hasFallBackBillingMethod, isGameRoom` ;
    // 0 = abonnement ordinaire, donc `CharacterSelect` n'affiche aucun bandeau.
    globals.set("GetBillingPlan", lua.create_function(|_, ()| Ok((0u32, false, false)))?)?;
    globals.set("GetBillingTimeRemaining", lua.create_function(|_, ()| Ok(0u32))?)?;
    globals.set("GetChangedOptionWarnings", lua.create_function(|_, ()| Ok(""))?)?;
    globals.set("ShowChangedOptionWarnings", lua.create_function(|_, _: LuaMultiValue| Ok(()))?)?;
    // `RealmList.refreshTime` en secondes : cadence a laquelle l'ecran des
    // royaumes redemande la liste.
    globals.set("RealmListUpdateRate", lua.create_function(|_, ()| Ok(10u32))?)?;
    globals.set("GetSelectedCategory", lua.create_function(|_, ()| Ok(1u32))?)?;
    // Creation de personnage : races et classes viendront des DBC
    // (`ChrRaces`, `ChrClasses`). En attendant, l'ecran s'ouvre vide plutot
    // que de s'interrompre — `CharacterCreateEnumerateRaces` compte
    // `select("#", ...) / 3`, donc zero valeur = zero race.
    // TSK-773 : le client rend, pour chaque race (puis chaque classe), le triplet
    // (nom, nom de fichier, 1 = offerte). L'interface compte `select("#", ...) / 3`.
    globals.set("GetAvailableRaces", lua.create_function(|lua, ()| {
        let mut v = Vec::new();
        for (_, nom, fichier, _) in RACES_CREATION {
            v.push(LuaValue::String(lua.create_string(nom)?));
            v.push(LuaValue::String(lua.create_string(fichier)?));
            v.push(LuaValue::Integer(1));
        }
        Ok(LuaMultiValue::from_vec(v))
    })?)?;
    globals.set("GetAvailableClasses", lua.create_function(|lua, ()| {
        let mut v = Vec::new();
        for (_, nom, fichier) in CLASSES_CREATION {
            v.push(LuaValue::String(lua.create_string(nom)?));
            v.push(LuaValue::String(lua.create_string(fichier)?));
            v.push(LuaValue::Integer(1));
        }
        Ok(LuaMultiValue::from_vec(v))
    })?)?;
    globals.set("IsRaceClassValid", lua.create_function(|_, (race, classe): (u8, u8)| Ok(race_classe_valide(race, classe)))?)?;
    // Apercu 3D et variantes d'apparence : pas encore branches (le personnage est cree avec
    // l'apparence par defaut, comme l'ancien ecran natif).
    // TSK-773 : libelles des boutons de coiffure (`HAIR_<type>_STYLE`, `FACIAL_HAIR_<type>`) : le type
    // vient du modele 3D de la race ; sans apercu branche, on rend le type neutre.
    // TSK-1432 : le type vient de la race (`ChrRaces.dbc`), comme dans le client.
    let race_choisie = |s: &LuaGameState| RACES_CREATION.get(usize::from(s.char_create_state.selected_race.max(1)) - 1).map_or(1, |r| r.0);
    let st = state.clone();
    globals.set("GetHairCustomization", lua.create_function(move |_, ()| Ok(personnalisation_de_la_race(race_choisie(&st.read())).0))?)?;
    let st = state.clone();
    globals.set("GetFacialHairCustomization", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok(personnalisation_de_la_race(race_choisie(&s)).1[usize::from(s.char_create_state.selected_sex == 3)])
    })?)?;
    globals.set("UpdateCustomizationScene", lua.create_function(|_, ()| Ok(()))?)?;
    // TSK-1432 : fleches de chaque option ; l'apercu suit `char_create_state`.
    let st = state.clone();
    globals.set("CycleCharCustomization", lua.create_function(move |_, (option, sens): (u8, i32)| {
        parcourir_apparence(&mut st.write(), option, sens);
        Ok(())
    })?)?;
    // TSK-998 : services payants : `CustomizeExistingCharacter(index)` met l'ecran de creation en
    // mode payant ; `PaidChange_*` decrivent le personnage ; `CreateCharacter(nom)` envoie alors
    // la personnalisation, le changement de faction ou de race selon le service disponible.
    let st = state.clone();
    globals.set("CustomizeExistingCharacter", lua.create_function(move |_, index: usize| {
        st.write().paid_change = Some(index);
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("PaidChange_GetName", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok(s.paid_change.and_then(|i| s.characters.get(i.saturating_sub(1))).map(|c| c.name.clone()).unwrap_or_default())
    })?)?;
    let st = state.clone();
    globals.set("PaidChange_GetCurrentRaceIndex", lua.create_function(move |_, ()| {
        let s = st.read();
        let race = s.paid_change.and_then(|i| s.characters.get(i.saturating_sub(1))).map(|c| c.race.clone()).unwrap_or_default();
        Ok(RACES_CREATION.iter().position(|r| r.1.eq_ignore_ascii_case(&race) || r.2.eq_ignore_ascii_case(&race)).map_or(1, |p| p as u32 + 1))
    })?)?;
    let st = state.clone();
    globals.set("PaidChange_GetCurrentClassIndex", lua.create_function(move |_, ()| {
        let s = st.read();
        let classe = s.paid_change.and_then(|i| s.characters.get(i.saturating_sub(1))).map(|c| c.class.clone()).unwrap_or_default();
        Ok(CLASSES_CREATION.iter().position(|c| c.1.eq_ignore_ascii_case(&classe) || c.2.eq_ignore_ascii_case(&classe)).map_or(1, |p| p as u32 + 1))
    })?)?;
    let st = state.clone();
    globals.set("PaidChange_GetCurrentSex", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok(s.paid_change.and_then(|i| s.characters.get(i.saturating_sub(1))).map_or(2, |c| if c.sex == 1 { 3 } else { 2 }))
    })?)?;

    // Les quatre avis juridiques du client. `AccountLogin_OnShow` bascule vers
    // l'ecran d'acceptation des qu'un seul n'est pas accepte, et l'interface de
    // connexion se cache : ici ils le sont tous, et aucun avis ne s'affiche.
    for accepte in ["EULAAccepted", "TOSAccepted", "ScanningAccepted", "ContestAccepted",
                    "TerminationWithoutNoticeAccepted"] {
        globals.set(accepte, lua.create_function(|_, ()| Ok(true))?)?;
    }
    for avis in ["ShowEULANotice", "ShowTOSNotice", "ShowScanningNotice", "ShowContestNotice",
                 "ShowTerminationWithoutNoticeNotice"] {
        globals.set(avis, lua.create_function(|_, ()| Ok(false))?)?;
    }
    // TSK-739 : les boutons Accepter/Refuser des avis appellent ces fonctions.
    // Les avis sont deja tous « acceptes » ci-dessus : accepter ne memorise rien
    // de plus, refuser ne ferme pas le client (pas de politique d'acceptation
    // propre a Quest3D).
    for f in ["AcceptEULA", "AcceptTOS", "AcceptTerminationWithoutNotice", "AcceptScanning", "AcceptContest",
              "DeclineEULA", "DeclineTOS", "DeclineTerminationWithoutNotice", "DeclineScanning", "DeclineContest"] {
        globals.set(f, lua.create_function(|_, _: LuaMultiValue| Ok(()))?)?;
    }
    // `LaunchURL` est statique : le client ouvrait le navigateur, Quest3D se
    // contente de journaliser l'adresse demandee (decision utilisateur,
    // TSK-739).
    globals.set("LaunchURL", lua.create_function(|_, url: LuaValue| {
        log::info!("[glue] LaunchURL (non ouvert, statique) : {url:?}");
        Ok(())
    })?)?;
    // `CharacterSelect_OnShow` commence par compter les extensions installees.
    globals.set("GetNumAddOns", lua.create_function(|_, ()| Ok(0u32))?)?;
    // Le client verifie la fin de son scan antitriche avant d'activer le
    // bouton de connexion.
    globals.set("IsScanDLLFinished", lua.create_function(|_, ()| Ok(true))?)?;
    // Decor 3D de l'ecran de selection : le Lua demande le modele lie au
    // personnage choisi, puis le pose par `SetBackgroundModel`. Sans catalogue
    // de decors, on rend une chaine vide — le cadre reste noir, le parcours
    // continue.
    // TSK-1031 : le nom de fichier de la race (`UI_<nom>.m2`), comme le client ; le chevalier de la
    // mort a sa scene propre. `GlueParent.lua:SetBackgroundModel` en fait le chemin et le passe a
    // `SetCharSelectBackground` / `SetCharCustomizeBackground`, que l'hote rend (`decor_avant_jeu`).
    let st = state.clone();
    globals.set("GetSelectBackgroundModel", lua.create_function(move |_, id: Option<usize>| {
        let s = st.read();
        let Some(c) = id.and_then(|i| s.characters.get(i.saturating_sub(1))) else { return Ok(String::new()) };
        Ok(nom_de_scene(c.race_id, c.class_id).to_string())
    })?)?;
    let st = state.clone();
    globals.set("GetCreateBackgroundModel", lua.create_function(move |_, _: LuaMultiValue| {
        let s = st.read();
        let pos = usize::from(s.char_create_state.selected_race.max(1));
        let race = RACES_CREATION.get(pos - 1).map_or(1, |r| r.0);
        let classe = CLASSES_CREATION.get(usize::from(s.char_create_state.selected_class.max(1)) - 1).map_or(0, |c| c.0);
        Ok(nom_de_scene(race, classe).to_string())
    })?)?;
    let st = state.clone();
    globals.set("SetCharSelectBackground", lua.create_function(move |_, chemin: Option<String>| {
        st.write().fond_selection = chemin.filter(|c| !c.contains("UI_\\UI_."));
        Ok(())
    })?)?;
    // TSK-773 : `SetBackgroundModel` appelle l'un ou l'autre selon l'ecran (selection ou creation) ;
    // l'absence de celui de la creation interrompait `SetCharacterRace`.
    let st = state.clone();
    globals.set("SetCharCustomizeBackground", lua.create_function(move |_, chemin: Option<String>| {
        st.write().fond_creation = chemin.filter(|c| !c.contains("UI_\\UI_."));
        Ok(())
    })?)?;
    globals.set("UpdateSelectionCustomizationScene", lua.create_function(|_, ()| Ok(()))?)?;
    globals.set("GetRandomName", lua.create_function(|_, ()| Ok(""))?)?;
    // Faction et nom de race, vides tant que les DBC ne sont pas branchees
    // (voir `GetAvailableRaces` ci-dessus).
    // TSK-773 : `GetFactionForRace(position)` -> (nom de faction, cle de `FACTION_BACKDROP_COLOR_TABLE`) ;
    // `GetNameForRace()` -> (nom, nom de fichier) de la race selectionnee.
    globals.set("GetFactionForRace", lua.create_function(|_, race: Option<usize>| {
        let f = race.and_then(|p| RACES_CREATION.get(p.wrapping_sub(1))).map(|r| r.3).unwrap_or("Alliance");
        Ok((f, f))
    })?)?;
    let st = state.clone();
    globals.set("GetNameForRace", lua.create_function(move |_, ()| {
        let pos = usize::from(st.read().char_create_state.selected_race.max(1));
        let r = RACES_CREATION.get(pos - 1).unwrap_or(&RACES_CREATION[0]);
        Ok((r.1, r.2))
    })?)?;

    // Royaume courant. `GetServerName` rend `serverName, isPVP, isRP, isDown`,
    // lus par `CharacterSelect` et `RealmList` pour leur en-tete. Les types
    // sont ceux du client : 4 = PvP, 6 = JdR, 8 = JdR-PvP.
    let st = state.clone();
    globals.set(
        "GetServerName",
        lua.create_function(move |_, ()| {
            let s = st.read();
            match s.realms.first() {
                Some(r) => Ok((
                    r.name.clone(),
                    r.realm_type == 4 || r.realm_type == 8,
                    r.realm_type == 6 || r.realm_type == 8,
                    r.locked,
                )),
                None => Ok((String::new(), false, false, false)),
            }
        })?,
    )?;

    // Un royaume connu vaut connexion etablie : c'est le pont reseau qui
    // remplit `realms`, jamais le Lua.
    let st = state.clone();
    globals.set(
        "IsConnectedToServer",
        lua.create_function(move |_, ()| Ok(!st.read().realms.is_empty()))?,
    )?;

    // 3. Fonctions de la liste des Royaumes (RealmList)
    let _st = state.clone();
    globals.set(
        "RequestRealmList",
        lua.create_function(move |_, _cat: Option<u32>| {
            Ok(())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetNumRealms",
        lua.create_function(move |_, _cat: Option<u32>| {
            let s = st.read();
            Ok(s.realms.len() as u32)
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetRealmInfo",
        lua.create_function(move |_, (_cat, index): (Option<u32>, usize)| {
            let s = st.read();
            let idx = index.saturating_sub(1);
            if let Some(r) = s.realms.get(idx) {
                Ok((
                    Some(r.name.clone()),
                    Some(r.num_characters),
                    Some(r.invalid),
                    Some(r.realm_type),
                    Some(r.load),
                    Some(r.locked),
                    Some(r.major),
                    Some(r.minor),
                    Some(r.revision),
                    Some(r.build),
                ))
            } else {
                Ok((None, None, None, None, None, None, None, None, None, None))
            }
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "ChangeRealm",
        lua.create_function(move |_, (_cat, index): (Option<u32>, usize)| {
            let mut s = st.write();
            s.pending_realm_change = Some(index);
            Ok(())
        })?,
    )?;

    globals.set(
        "GetRealmCategories",
        lua.create_function(|lua, ()| {
            let tbl = lua.create_table()?;
            tbl.set(1, "Development")?;
            tbl.set(2, "PvE")?;
            tbl.set(3, "PvP")?;
            tbl.set(4, "RP")?;
            Ok(tbl)
        })?,
    )?;

    globals.set(
        "SetPreferredInfo",
        lua.create_function(|_, (_cat, _idx): (u32, usize)| Ok(()))?,
    )?;

    // 4. Fonctions de sélection de personnage (CharacterSelect)
    let st = state.clone();
    globals.set(
        "GetNumCharacters",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(s.characters.len() as u32)
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetCharacterInfo",
        lua.create_function(move |_, index: usize| {
            let s = st.read();
            let idx = index.saturating_sub(1);
            // TSK-998 : les dix valeurs du client 3.3.5 : nom, race, classe, niveau, zone, sexe,
            // fantome, puis les trois services payants disponibles (PCC, PRC, PFC).
            if let Some(c) = s.characters.get(idx) {
                Ok((
                    Some(c.name.clone()),
                    Some(c.race.clone()),
                    Some(c.class.clone()),
                    Some(c.level),
                    Some(c.zone.clone()),
                    Some(c.sex),
                    Some(c.ghost),
                    Some(c.pcc),
                    Some(c.prc),
                    Some(c.pfc),
                ))
            } else {
                Ok((None, None, None, None, None, None, None, None, None, None))
            }
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "SelectCharacter",
        lua.create_function(move |_, index: usize| {
            let mut s = st.write();
            s.selected_character_index = index;
            s.pending_char_select = Some(index);
            Ok(())
        })?,
    )?;

    globals.set(
        "GetCharacterSelectFacing",
        lua.create_function(|_, ()| Ok(0.0f32))?,
    )?;

    globals.set(
        "SetCharacterSelectFacing",
        lua.create_function(|_, _facing: f32| Ok(()))?,
    )?;

    let st = state.clone();
    globals.set(
        "EnterWorld",
        lua.create_function(move |_, ()| {
            let mut s = st.write();
            s.pending_enter_world = true;
            Ok(())
        })?,
    )?;

    globals.set(
        "CharacterSelect_Exit",
        lua.create_function(|_, ()| Ok(()))?,
    )?;

    let st = state.clone();
    globals.set(
        "DeleteCharacter",
        lua.create_function(move |_, index: usize| {
            let mut s = st.write();
            s.pending_char_delete = Some(index);
            Ok(())
        })?,
    )?;

    // TSK-998 : `RenameCharacter(index, nom)` (dialogue de renommage force).
    let st = state.clone();
    globals.set(
        "RenameCharacter",
        lua.create_function(move |_, (index, name): (usize, String)| {
            st.write().pending_char_rename = Some((index, name));
            Ok(())
        })?,
    )?;
    for nom in ["CustomiseCharacter", "RaceChangeCharacter"] {
        let st = state.clone();
        globals.set(nom, lua.create_function(move |_, index: usize| {
            st.write().paid_change = Some(index);
            Ok(())
        })?)?;
    }

    // 5. Fonctions de création de personnage (CharacterCreate)
    globals.set(
        "GetNumRaces",
        lua.create_function(|_, ()| Ok(10u32))?,
    )?;

    globals.set(
        "GetRaceInfo",
        lua.create_function(|_, index: usize| {
            let races = [
                ("Humain", "Human", 1),
                ("Orc", "Orc", 2),
                ("Nain", "Dwarf", 3),
                ("Elfe de la nuit", "NightElf", 4),
                ("Mort-vivant", "Scourge", 5),
                ("Tauren", "Tauren", 6),
                ("Gnome", "Gnome", 7),
                ("Troll", "Troll", 8),
                ("Elfe de sang", "BloodElf", 9),
                ("Draeneï", "Draenei", 10),
            ];
            let idx = index.saturating_sub(1);
            if idx < races.len() {
                let (name, file_str, id) = races[idx];
                Ok((Some(name.to_string()), Some(file_str.to_string()), Some(id)))
            } else {
                Ok((None, None, None))
            }
        })?,
    )?;

    globals.set(
        "GetNumClasses",
        lua.create_function(|_, ()| Ok(10u32))?,
    )?;

    globals.set(
        "GetClassInfo",
        lua.create_function(|_, index: usize| {
            let classes = [
                ("Guerrier", "WARRIOR", 1),
                ("Paladin", "PALADIN", 2),
                ("Chasseur", "HUNTER", 3),
                ("Voleur", "ROGUE", 4),
                ("Prêtre", "PRIEST", 5),
                ("Chevalier de la mort", "DEATHKNIGHT", 6),
                ("Chaman", "SHAMAN", 7),
                ("Mage", "MAGE", 8),
                ("Démoniste", "WARLOCK", 9),
                ("Druide", "DRUID", 11),
            ];
            let idx = index.saturating_sub(1);
            if idx < classes.len() {
                let (name, file_str, id) = classes[idx];
                Ok((Some(name.to_string()), Some(file_str.to_string()), Some(id)))
            } else {
                Ok((None, None, None))
            }
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "SelectRace",
        lua.create_function(move |_, index: u8| {
            let mut s = st.write();
            choisir_race(&mut s.char_create_state, index);
            normaliser_apparence(&mut s);
            Ok(())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "SetSelectedRace",
        lua.create_function(move |_, index: u8| {
            let mut s = st.write();
            choisir_race(&mut s.char_create_state, index);
            normaliser_apparence(&mut s);
            Ok(())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetSelectedRace",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(s.char_create_state.selected_race.max(1))
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "SelectClass",
        lua.create_function(move |_, index: u8| {
            let mut s = st.write();
            s.char_create_state.selected_class = index;
            normaliser_apparence(&mut s);
            Ok(())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "SetSelectedClass",
        lua.create_function(move |_, index: u8| {
            let mut s = st.write();
            s.char_create_state.selected_class = index;
            normaliser_apparence(&mut s);
            Ok(())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetSelectedClass",
        lua.create_function(move |_, ()| {
            // TSK-773 : (nom, nom de fichier, position base 1), comme le client.
            let pos = usize::from(st.read().char_create_state.selected_class.max(1));
            let c = CLASSES_CREATION.get(pos - 1).unwrap_or(&CLASSES_CREATION[0]);
            Ok((c.1, c.2, pos))
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "SelectGender",
        lua.create_function(move |_, sex: u8| {
            let mut s = st.write();
            s.char_create_state.selected_sex = sex;
            normaliser_apparence(&mut s);
            Ok(())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "SetSelectedSex",
        lua.create_function(move |_, sex: u8| {
            let mut s = st.write();
            s.char_create_state.selected_sex = sex;
            normaliser_apparence(&mut s);
            Ok(())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetSelectedSex",
        lua.create_function(move |_, ()| {
            // TSK-773 : le Lua compare a SEX_MALE (2) / SEX_FEMALE (3) ; 0 = pas encore choisi = homme.
            let s = st.read();
            Ok(if s.char_create_state.selected_sex == 3 { 3u8 } else { 2u8 })
        })?,
    )?;

    globals.set(
        "GetCharacterCreateFacing",
        lua.create_function(|_, ()| Ok(0.0f32))?,
    )?;

    globals.set(
        "SetCharacterCreateFacing",
        lua.create_function(|_, _facing: f32| Ok(()))?,
    )?;

    globals.set(
        "ResetCharCustomize",
        lua.create_function(|_, ()| Ok(()))?,
    )?;

    // TSK-1432 : le de tire chaque option parmi ses valeurs offertes (generateur de `math.random`).
    let st = state.clone();
    globals.set(
        "RandomizeCharCustomization",
        lua.create_function(move |lua, ()| {
            let hasard: LuaFunction = lua.globals().get::<LuaTable>("math")?.get("random")?;
            tirer_apparence(&mut st.write(), |n| hasard.call::<usize>(n).map_or(0, |k| k.saturating_sub(1)));
            Ok(())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "CreateCharacter",
        lua.create_function(move |_, name: String| {
            let mut s = st.write();
            let race = s.char_create_state.selected_race;
            let class = s.char_create_state.selected_class;
            let sex = s.char_create_state.selected_sex;
            // TSK-998 : en mode payant, c'est un service sur un personnage existant.
            if let Some(index) = s.paid_change.take() {
                s.pending_paid_change = Some((index, name, race, sex));
            } else {
                s.pending_char_create = Some((name, race, class, sex));
            }
            Ok(())
        })?,
    )?;

    globals.set(
        "GetNumFeatureVariations",
        lua.create_function(|_, ()| Ok(5u32))?,
    )?;

    globals.set(
        "SetSkinColor",
        lua.create_function(|_, _idx: u32| Ok(()))?,
    )?;

    globals.set(
        "SetFaceType",
        lua.create_function(|_, _idx: u32| Ok(()))?,
    )?;

    globals.set(
        "SetHairStyle",
        lua.create_function(|_, _idx: u32| Ok(()))?,
    )?;

    globals.set(
        "SetHairColor",
        lua.create_function(|_, _idx: u32| Ok(()))?,
    )?;

    globals.set(
        "SetFacialHair",
        lua.create_function(|_, _idx: u32| Ok(()))?,
    )?;

    // 6. Navigation et écrans Glue (SetGlueScreen, SetCurrentScreen, GlueDialog)
    let st = state.clone();
    globals.set(
        "SetCurrentScreen",
        lua.create_function(move |_, screen: String| {
            let mut s = st.write();
            s.current_glue_screen = screen;
            Ok(())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetCurrentScreen",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(s.current_glue_screen.clone())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "SetGlueScreen",
        lua.create_function(move |_, screen: String| {
            let mut s = st.write();
            s.current_glue_screen = screen;
            Ok(())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetGlueScreen",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(s.current_glue_screen.clone())
        })?,
    )?;

    globals.set(
        "PlayGlueMusic",
        lua.create_function(|_, _music: Option<String>| Ok(()))?,
    )?;
    globals.set(
        "PlayCreditsMusic",
        lua.create_function(|_, _music: Option<String>| Ok(()))?,
    )?;
    globals.set(
        "PlayGlueAmbience",
        lua.create_function(|_, (_track, _vol): (Option<String>, Option<f32>)| Ok(()))?,
    )?;
    // TSK-740 : appelees par `MovieFrame`. Le film est choisi en haute
    // resolution (1024) ; la musique d'ecran est deja muette ici, et le curseur
    // reste celui du systeme.
    globals.set("GetMovieResolution", lua.create_function(|_, ()| Ok(1024u32))?)?;
    for f in ["StopGlueMusic", "HideCursor", "ShowCursor"] {
        globals.set(f, lua.create_function(|_, _: LuaMultiValue| Ok(()))?)?;
    }
    globals.set(
        "StopGlueAmbience",
        lua.create_function(|_, ()| Ok(()))?,
    )?;
    globals.set(
        "GetScreenWidth",
        lua.create_function(|_, ()| Ok(1024.0f32))?,
    )?;
    globals.set(
        "GetScreenHeight",
        lua.create_function(|_, ()| Ok(768.0f32))?,
    )?;

    globals.set(
        "GlueDialog_Show",
        lua.create_function(|_, (_dialog, _text): (String, Option<String>)| Ok(()))?,
    )?;

    globals.set(
        "GlueDialog_Hide",
        lua.create_function(|_, _dialog: String| Ok(()))?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests_tsk773 {
    use super::*;
    use crate::LuaEngine;

    #[test]
    fn le_decor_de_creation_ne_interrompt_pas_la_selection_de_race() {
        let moteur = LuaEngine::new().expect("moteur");
        moteur.execute("SetCharCustomizeBackground('x'); UpdateSelectionCustomizationScene(); NOM = GetRandomName()").expect("script");
        assert_eq!(moteur.eval::<String>("NOM").unwrap(), "");
    }

    #[test]
    fn la_table_est_identique_a_playercreateinfo_du_serveur() {
        // `SELECT race, GROUP_CONCAT(class) FROM playercreateinfo GROUP BY race` (acore_world, 2026-10-06).
        let serveur: [(u8, &[u8]); 10] = [
            (1, &[1, 2, 4, 5, 6, 8, 9]), (2, &[1, 3, 4, 6, 7, 9]), (3, &[1, 2, 3, 4, 5, 6]),
            (4, &[1, 3, 4, 5, 6, 11]), (5, &[1, 4, 5, 6, 8, 9]), (6, &[1, 3, 6, 7, 11]),
            (7, &[1, 4, 6, 8, 9]), (8, &[1, 3, 4, 5, 6, 7, 8]), (10, &[2, 3, 4, 5, 6, 8, 9]),
            (11, &[1, 2, 3, 5, 6, 7, 8]),
        ];
        for (id, classes) in serveur {
            let pos = RACES_CREATION.iter().position(|r| r.0 == id).expect("race connue") as u8 + 1;
            for (k, c) in CLASSES_CREATION.iter().enumerate() {
                assert_eq!(race_classe_valide(pos, k as u8 + 1), classes.contains(&c.0), "race {id} classe {}", c.0);
            }
        }
    }

    #[test]
    fn la_coiffure_et_la_boite_de_mort_ont_leur_api() {
        let moteur = LuaEngine::new().expect("moteur");
        moteur.execute("H = GetHairCustomization(); F = GetFacialHairCustomization(); T = GetReleaseTimeRemaining(); RepopMe()").expect("script");
        assert_eq!(moteur.eval::<String>("H").unwrap(), "NORMAL");
        assert_eq!(moteur.eval::<String>("F").unwrap(), "NORMAL");
        assert_eq!(moteur.eval::<i32>("T").unwrap(), -1);
        assert!(moteur.state.read().pending_repop, "RepopMe() note l'intention de liberer l'esprit");
    }

    #[test]
    fn chaque_race_a_au_moins_cinq_classes_et_le_chevalier_de_la_mort() {
        for (i, (id, nom, _, _)) in RACES_CREATION.iter().enumerate() {
            let valides = (1..=CLASSES_CREATION.len() as u8).filter(|&k| race_classe_valide(i as u8 + 1, k)).count();
            assert!(valides >= 5, "{nom} (id {id}) n'a que {valides} classes");
            assert!(race_classe_valide(i as u8 + 1, 6), "{nom} sans chevalier de la mort");
        }
    }

    #[test]
    fn combinaisons_connues_du_client_3_3_5a() {
        // positions : races Human=1 Dwarf=2 NightElf=3 Gnome=4 Draenei=5 Orc=6 Undead=7 Tauren=8 Troll=9 BloodElf=10
        // classes : Warrior=1 Paladin=2 Hunter=3 Rogue=4 Priest=5 DK=6 Shaman=7 Mage=8 Warlock=9 Druid=10
        assert!(race_classe_valide(1, 1), "humain guerrier");
        assert!(!race_classe_valide(1, 3), "pas de chasseur humain en 3.3.5a");
        assert!(!race_classe_valide(10, 1), "pas de guerrier elfe de sang en 3.3.5a");
        assert!(race_classe_valide(8, 10), "druide tauren");
        assert!(!race_classe_valide(6, 2), "pas de paladin orc");
        assert!(!race_classe_valide(7, 3), "pas de chasseur mort-vivant (playercreateinfo)");
        assert!(race_classe_valide(7, 1), "guerrier mort-vivant");
        assert!(!race_classe_valide(0, 1) && !race_classe_valide(1, 0) && !race_classe_valide(11, 1));
    }

    #[test]
    fn changer_de_race_remplace_une_classe_interdite() {
        let mut c = crate::state::CharacterCreateState { selected_race: 1, selected_class: 1, ..Default::default() };
        choisir_race(&mut c, 10); // elfe de sang : pas de guerrier
        assert!(race_classe_valide(10, c.selected_class));
        assert_eq!(c.selected_race, 10);
        let mut d = crate::state::CharacterCreateState { selected_race: 1, selected_class: 1, ..Default::default() };
        choisir_race(&mut d, 2);
        assert_eq!(d.selected_class, 1, "une classe valide est gardee");
    }

    #[test]
    fn l_ecran_de_creation_recoit_les_dix_races_et_les_dix_classes() {
        let moteur = LuaEngine::new().expect("moteur");
        moteur
            .execute(
                r#"
                local r = {GetAvailableRaces()}
                NB_RACES = #r / 3
                RACE1, FICHIER1, OFFERTE1 = r[1], r[2], r[3]
                local c = {GetAvailableClasses()}
                NB_CLASSES = #c / 3
                NOM_RACE, FICHIER_RACE = GetNameForRace()
                FACTION_NOM, FACTION_CLE = GetFactionForRace(6)
                CLASSE_NOM, CLASSE_FICHIER, CLASSE_POS = GetSelectedClass()
                SEXE = GetSelectedSex()
                RACE_POS = GetSelectedRace()
                "#,
            )
            .expect("script");
        assert_eq!(moteur.eval::<u32>("NB_RACES").unwrap(), 10);
        assert_eq!(moteur.eval::<u32>("NB_CLASSES").unwrap(), 10);
        assert_eq!(moteur.eval::<String>("RACE1").unwrap(), "Human");
        assert_eq!(moteur.eval::<String>("FICHIER1").unwrap(), "Human");
        assert_eq!(moteur.eval::<u32>("OFFERTE1").unwrap(), 1);
        // Etat initial : premiere race, premiere classe, homme (SEX_MALE = 2).
        assert_eq!(moteur.eval::<String>("NOM_RACE").unwrap(), "Human");
        assert_eq!(moteur.eval::<String>("FICHIER_RACE").unwrap(), "Human");
        assert_eq!(moteur.eval::<String>("CLASSE_NOM").unwrap(), "Warrior");
        assert_eq!(moteur.eval::<String>("CLASSE_FICHIER").unwrap(), "WARRIOR");
        assert_eq!(moteur.eval::<u32>("CLASSE_POS").unwrap(), 1);
        assert_eq!(moteur.eval::<u32>("SEXE").unwrap(), 2);
        assert_eq!(moteur.eval::<u32>("RACE_POS").unwrap(), 1);
        // La faction de la 6e race (Orc) est la Horde : cle de FACTION_BACKDROP_COLOR_TABLE.
        assert_eq!(moteur.eval::<String>("FACTION_CLE").unwrap(), "Horde");
    }

    #[test]
    fn les_noms_de_fichier_ont_une_icone_dans_le_glue_xml() {
        // `RACE_ICON_TCOORDS[fichier_MAJ.."_"..sexe]` : une cle absente donnait « coords nil ».
        let chemin = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/ui/compiled_lua/wotlk-stock/Interface/GlueXML/CharacterCreate.lua");
        if !chemin.existe() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let lua = quest3d_plateforme::fs::read_to_string(chemin).expect("CharacterCreate.lua");
        for (_, nom, fichier, _) in RACES_CREATION {
            for sexe in ["MALE", "FEMALE"] {
                let cle = format!("[\"{}_{}\"]", fichier.to_uppercase(), sexe);
                assert!(lua.contains(&cle), "{nom} : {cle} absent de RACE_ICON_TCOORDS");
            }
        }
        for (_, nom, fichier) in CLASSES_CREATION {
            assert!(lua.contains(&format!("[\"{fichier}\"]")), "{nom} : {fichier} absent de CLASS_ICON_TCOORDS");
        }
    }
}

#[cfg(test)]
mod tests_tsk1432 {
    use super::*;
    use crate::LuaEngine;

    /// Nain (race 3), homme : 9 peaux + 3 de chevalier de la mort ; 10 visages par peau (2 de chevalier de la mort
    /// sur les peaux ordinaires) ; 11 coiffures de 10 couleurs ; 11 pilosites (releve de `CharSections.dbc` 3.3.5a).
    fn table_du_nain() -> Vec<(u8, u8, u8, bool)> {
        let mut t: Vec<(u8, u8, u8, bool)> = (0..9).map(|p| (0, 0, p, false)).chain((19..22).map(|p| (0, 0, p, true))).collect();
        for p in 0..9 {
            t.extend((0..10).map(|v| (1, v, p, false)));
            t.extend((10..12).map(|v| (1, v, p, true)));
        }
        for p in 19..22 {
            t.extend([0, 1, 9].map(|v| (1, v, p, true)));
        }
        for c in 0..11 {
            t.extend((0..10).map(|k| (3, c, k, false)));
        }
        t.extend((0..11).map(|v| (2, v, 0, false)));
        t
    }

    fn etat(classe_pos: u8) -> LuaGameState {
        let mut s = LuaGameState::default();
        s.apparences_creation.insert((3, 0), table_du_nain());
        s.char_create_state = crate::state::CharacterCreateState { selected_race: 2, selected_class: classe_pos, selected_sex: 2, ..Default::default() };
        s
    }

    #[test]
    fn les_plages_suivent_la_race_la_classe_et_la_peau() {
        let mut s = etat(2);
        assert_eq!(valeurs_d_apparence(&s, 1), (0..9).collect::<Vec<u8>>(), "pas de peau de chevalier de la mort pour un paladin");
        assert_eq!(valeurs_d_apparence(&s, 2).len(), 10);
        assert_eq!((valeurs_d_apparence(&s, 3).len(), valeurs_d_apparence(&s, 4).len(), valeurs_d_apparence(&s, 5).len()), (11, 10, 11));
        s.char_create_state.selected_class = 6;
        assert_eq!(valeurs_d_apparence(&s, 1).len(), 12, "chevalier de la mort : ses trois peaux en plus");
        s.char_create_state.skin_color = 20;
        assert_eq!(valeurs_d_apparence(&s, 2), vec![0, 1, 9], "visages de la peau choisie");
        // Retour au paladin : la peau de chevalier de la mort n'est plus offerte, elle revient a la premiere.
        s.char_create_state.selected_class = 2;
        normaliser_apparence(&mut s);
        assert_eq!(s.char_create_state.skin_color, 0);
        // Sans table (client absent) : rien n'est offert, rien ne bouge.
        s.apparences_creation.clear();
        assert!(valeurs_d_apparence(&s, 1).is_empty());
        parcourir_apparence(&mut s, 1, 1);
        assert_eq!(s.char_create_state.skin_color, 0);
    }

    #[test]
    fn les_fleches_bouclent() {
        let mut s = etat(1);
        parcourir_apparence(&mut s, 1, -1);
        assert_eq!(s.char_create_state.skin_color, 8, "avant la premiere : la derniere");
        parcourir_apparence(&mut s, 1, 1);
        assert_eq!(s.char_create_state.skin_color, 0, "apres la derniere : la premiere");
        for _ in 0..11 {
            parcourir_apparence(&mut s, 3, 1);
        }
        assert_eq!(s.char_create_state.hair_style, 0, "onze crans : un tour complet des coiffures");
        parcourir_apparence(&mut s, 5, -1);
        assert_eq!(s.char_create_state.facial_hair, 10);
    }

    #[test]
    fn le_de_tire_dans_les_plages() {
        let mut s = etat(2);
        tirer_apparence(&mut s, |n| n - 1);
        let c = &s.char_create_state;
        assert_eq!((c.skin_color, c.face_type, c.hair_style, c.hair_color, c.facial_hair), (8, 9, 10, 9, 10));
        // Par l'API Lua : chaque tirage reste dans sa plage, et l'apparence change au moins une fois.
        let moteur = LuaEngine::new().unwrap();
        *moteur.state.write() = etat(2);
        let mut vues = std::collections::HashSet::new();
        for _ in 0..20 {
            moteur.execute("RandomizeCharCustomization()").unwrap();
            let s = moteur.state.read();
            let c = &s.char_create_state;
            for option in 1..=5u8 {
                let v = [c.skin_color, c.face_type, c.hair_style, c.hair_color, c.facial_hair][usize::from(option) - 1];
                assert!(valeurs_d_apparence(&s, option).contains(&v), "option {option} hors plage : {v}");
            }
            vues.insert((c.skin_color, c.face_type, c.hair_style, c.hair_color, c.facial_hair));
        }
        assert!(vues.len() > 1, "le de ne change rien");
        moteur.execute("CycleCharCustomization(4, 1)").unwrap();
        assert_eq!(moteur.eval::<String>("return GetHairCustomization() .. GetFacialHairCustomization()").unwrap(), "NORMALNORMAL");
        moteur.execute("SetSelectedSex(3) SetSelectedRace(8)").unwrap();
        assert_eq!(moteur.eval::<String>("return GetHairCustomization() .. GetFacialHairCustomization()").unwrap(), "HORNSHAIR", "taurene");
    }
}
