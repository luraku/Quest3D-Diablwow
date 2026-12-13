//! Bindings de l'API Blizzard Unit* (UnitName, UnitHealth, UnitPower, UnitClass, etc.)

use std::sync::Arc;
use parking_lot::RwLock;
use mlua::prelude::*;
use crate::state::{LuaGameState, UnitData};

/// Niveau maximum d'un personnage en 3.3.5a. `gtCombatRatings.dbc` en couvre
/// cent ; c'est le jeu qui s'arrete a quatre-vingts, et c'est ce niveau-la que
/// `GetMaxCombatRatingBonus` compare au niveau courant.
pub const NIVEAU_MAXIMUM_DU_JEU: u32 = 80;

/// Compte les conversions demandees sans table. Le journal ne porte la ligne
/// qu'une fois -- ce compteur, lui, ne s'arrete pas, et c'est par lui qu'un
/// test peut montrer que le chemin de l'absence a bien ete pris.
static ABSENCES_DE_TABLE: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// Nombre de conversions demandees alors que la table manquait.
pub fn absences_de_table_signalees() -> usize {
    ABSENCES_DE_TABLE.load(std::sync::atomic::Ordering::Relaxed)
}

/// Dit une fois, et une seule, que la table de conversion manque.
///
/// Sans elle les ponts rendent zero comme avant, mais ce zero n'est pas une
/// mesure : sans cette ligne, rien a l'ecran ni dans le journal ne
/// distinguerait une conversion absente d'une cote reellement nulle. La ligne
/// ne part qu'une fois parce que la fiche appelle ces ponts a chaque rendu.
fn avertir_table_absente() {
    ABSENCES_DE_TABLE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    static DIT: std::sync::Once = std::sync::Once::new();
    DIT.call_once(|| {
        log::warn!(
            "TSK-619 : gtCombatRatings.dbc n'a pas ete chargee -- les conversions \
             cote -> pourcentage rendent zero, et ce zero est une absence, pas une mesure"
        );
    });
}

/// Pourcentage rendu par la cote `cote` (comptee a partir de 1, comme dans le
/// FrameXML) au niveau demande.
pub fn bonus_de_cote(etat: &LuaGameState, cote: u32, niveau: u32) -> f32 {
    let Some(table) = etat.combat_rating_ratios.as_ref() else {
        avertir_table_absente();
        return 0.0;
    };
    let valeur = etat
        .player_sheet
        .combat_ratings
        .get(cote.wrapping_sub(1) as usize)
        .copied()
        .unwrap_or(0);
    // TSK-619 : multiplicateur de classe (`gtOCTClassCombatRatingScalar.dbc`), comme
    // `Player::GetRatingMultiplier` : 1 sans table.
    let scalaire = etat
        .tables_de_conversion
        .as_ref()
        .map_or(1.0, |t| t.scalaire(etat.player.class_id, cote));
    table.bonus(cote, niveau, valeur).unwrap_or(0.0) * scalaire
}

/// TSK-839 : bonus physiques du joueur pour `UnitDamage` / `UnitRangedDamage` : (positif, negatif,
/// multiplicateur) = `PLAYER_FIELD_MOD_DAMAGE_DONE_POS/NEG/PCT` de l'ecole physique. Les degats envoyes
/// par le serveur les contiennent deja ; le FrameXML s'en sert pour colorer la ligne et ecrire
/// « +12 x110% » dans l'infobulle. Un multiplicateur jamais recu (0) vaut 1.
fn bonus_physiques(f: &crate::state::PlayerSheet) -> (f32, f32, f32) {
    let pct = if f.damage_done_pct[0] > 0.0 { f.damage_done_pct[0] } else { 1.0 };
    (f.spell_damage_done[0] as f32, f.damage_done_neg[0] as f32, pct)
}

/// TSK-619 : (competence de defense, modificateur) du joueur. Le modificateur est le bonus de
/// competence plus la cote de defense convertie (`CR_DEFENSE_SKILL` = 2), comme
/// `Unit::GetDefenseSkillValue`. Sans competence recue : cinq par niveau, modificateur nul.
pub fn defense_du_joueur(etat: &LuaGameState) -> (i32, i32) {
    let niveau = etat.player.level;
    // Sans table, pas d'avertissement ici : `GetCombatRatingBonus` le donne deja, et la defense
    // garde alors sa valeur de competence seule.
    let cote = if etat.combat_rating_ratios.is_some() { bonus_de_cote(etat, 2, niveau) as i32 } else { 0 };
    match etat.player_sheet.defense {
        Some((valeur, bonus)) => (valeur as i32, bonus + cote),
        None => (niveau as i32 * 5, cote),
    }
}

/// Etat de mort d'une unite, partage avec le menu contextuel (TSK-584)
pub fn unite_est_morte(state: &LuaGameState, unit_id: &str) -> bool {
    resolve_unit(state, unit_id).map(|u| u.is_dead).unwrap_or(false) || unite_est_un_fantome(state, unit_id)
}

/// TSK-1143 : fantome (`PLAYER_FLAGS_GHOST`, 0x10) ; connu pour le joueur seulement.
pub fn unite_est_un_fantome(state: &LuaGameState, unit_id: &str) -> bool {
    unit_id.eq_ignore_ascii_case("player") && state.drapeaux_joueur & 0x10 != 0
}

/// Le groupe est un raid (bit 2 du type), et non un groupe de cinq ou un champ de bataille seul.
pub(crate) fn est_raid(s: &LuaGameState) -> bool {
    !s.groupe.is_empty() && s.type_de_groupe & 2 != 0
}

/// Rang dans le raid : 2 chef, 1 assistant, 0 membre.
fn rang_de_raid(s: &LuaGameState, guid: u64, drapeaux: u8) -> i32 {
    if guid == s.chef_du_groupe {
        2
    } else {
        i32::from(drapeaux & 1 != 0)
    }
}

/// Résout l'unité correspondant à un identifiant textuel ("player", "target", "focus", "pet", GUID)
pub(crate) fn resolve_unit<'a>(state: &'a LuaGameState, unit_id: &str) -> Option<&'a UnitData> {
    match unit_id.to_lowercase().as_str() {
        "player" => {
            if state.player.exists {
                Some(&state.player)
            } else {
                None
            }
        }
        // TSK-544 : le PNJ du dialogue ouvert ; hors dialogue, `npc` reste la
        // cible, comme le marchand ou l'entraineur l'attendent.
        "npc" | "questnpc" if state.interlocuteur.is_some() => state.interlocuteur.as_ref().filter(|u| u.exists),
        "target" | "npc" => state.target.as_ref().filter(|u| u.exists),
        "focus" => state.focus.as_ref().filter(|u| u.exists),
        // TSK-941 : le vehicule du joueur, tel que `VehicleMenuBar` l'interroge.
        "vehicle" => state.vehicule.and_then(|(g, _)| state.units_by_guid.get(&g)).filter(|u| u.exists),
        "pet" => state.pet.as_ref().filter(|u| u.exists),
        // TSK-952 : `boss1`..`boss4`, les unites de la rencontre (`SMSG_UPDATE_INSTANCE_ENCOUNTER_UNIT`).
        other if other.strip_prefix("boss").is_some_and(|n| n.parse::<usize>().is_ok()) => {
            let i: usize = other["boss".len()..].parse().unwrap_or(0);
            state.rencontre.get(i.wrapping_sub(1)).and_then(|(g, _)| state.units_by_guid.get(g)).filter(|u| u.exists)
        }
        // TSK-779 : `party1`..`party4`.
        other if other.strip_prefix("party").is_some_and(|n| n.parse::<usize>().is_ok()) => {
            let i: usize = other["party".len()..].parse().unwrap_or(0);
            state.groupe.get(i.wrapping_sub(1)).filter(|u| u.exists)
        }
        // TSK-787 : `raid1` est le joueur, `raid2`.. les membres dans l'ordre de la liste du serveur.
        other if est_raid(state) && other.strip_prefix("raid").is_some_and(|n| n.parse::<usize>().is_ok()) => {
            match other["raid".len()..].parse::<usize>().unwrap_or(0) {
                0 => None,
                1 => Some(&state.player).filter(|u| u.exists),
                i => state.groupe.get(i - 2).filter(|u| u.exists),
            }
        }
        other => {
            if let Ok(guid) = other.parse::<u64>() {
                state.units_by_guid.get(&guid).filter(|u| u.exists)
            } else {
                None
            }
        }
    }
}

/// TSK-779 : unite designee par `FollowUnit` : jeton d'unite, sinon nom (cible, focalisation,
/// groupe, familier, unites connues), sans tenir compte de la casse.
pub(crate) fn unite_a_suivre<'a>(s: &'a LuaGameState, demande: &str) -> Option<&'a UnitData> {
    if let Some(u) = resolve_unit(s, demande) {
        return Some(u);
    }
    let meme_nom = |u: &&UnitData| u.exists && u.guid != 0 && u.name.eq_ignore_ascii_case(demande);
    s.target
        .iter()
        .chain(s.focus.iter())
        .chain(s.groupe.iter())
        .chain(s.pet.iter())
        .find(meme_nom)
        .or_else(|| s.units_by_guid.values().find(meme_nom))
}

/// TSK-727 : reaction (1..8) de l'unite qui n'est pas le joueur envers lui, voir `UnitReaction`.
pub(crate) fn reaction_entre_unites(s: &LuaGameState, a: &UnitData, b: &UnitData) -> u8 {
    let est_joueur = |u: &UnitData| std::ptr::eq(u, &s.player) || (u.guid != 0 && u.guid == s.player.guid);
    let autre = match (est_joueur(a), est_joueur(b)) {
        // Soi-meme : amical.
        (true, true) => return 5,
        (true, false) => b,
        (false, true) => a,
        (false, false) => b,
    };
    if autre.faction_id != 0 {
        if let Some(f) = s.factions.iter().find(|f| f.faction_id == autre.faction_id && f.has_rep && !f.is_header) {
            return if f.at_war { 2 } else { f.standing_id.clamp(1, 8) as u8 };
        }
    }
    match autre.reaction {
        1..=8 => autre.reaction,
        _ if autre.can_attack => 2,
        _ => 5,
    }
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let globals = lua.globals();

    // UnitExists(unit) -> boolean
    let st = state.clone();
    globals.set(
        "UnitExists",
        // TSK-1117 : `UnitExists(nil)` rend faux, comme le client (PetFrameDropDown_Initialize lit
        // `PetFrame.unit` avant que PetFrame_OnLoad ne le pose).
        lua.create_function(move |_, unit: Option<String>| {
            let s = st.read();
            Ok(unit.is_some_and(|u| resolve_unit(&s, &u).is_some()))
        })?,
    )?;

    // UnitName(unit) -> name, realm
    let st = state.clone();
    globals.set(
        "UnitName",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            if let Some(u) = resolve_unit(&s, &unit) {
                Ok((Some(u.name.clone()), None::<String>))
            } else {
                Ok((None, None))
            }
        })?,
    )?;

    // UnitPVPName(unit) -> nom, decore du titre choisi. TSK-542 palier C :
    // `CharacterFrame.lua` s'en sert pour le nom en haut de la fiche. Les
    // titres ne sont pas decodes (`PLAYER_CHOSEN_TITLE`), donc le nom sort
    // non decore ; c'est aussi ce que le client d'origine affiche pour un
    // personnage sans titre, mais ici c'est faute de source, pas mesure.
    let st = state.clone();
    globals.set(
        "UnitPVPName",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            Ok(resolve_unit(&s, &unit).map(|u| u.name.clone()))
        })?,
    )?;

    // Les titres. `PlayerTitleFrame_UpdateTitles` est appele sur
    // `UNIT_NAME_UPDATE` : `GetCurrentTitle` absent y levait une erreur, et le
    // reste du gestionnaire — dont le nom et le niveau de la fiche — n'etait
    // jamais atteint. Zero titre connu est la reponse d'un personnage qui n'en
    // a pas ; les champs qui les portent ne sont pas decodes.
    globals.set("GetCurrentTitle", lua.create_function(|_, ()| Ok(0i32))?)?;
    globals.set("GetNumTitles", lua.create_function(|_, ()| Ok(0i32))?)?;
    globals.set(
        "GetTitleName",
        lua.create_function({
            let st = state.clone();
            move |_, index: i32| {
                // TSK-953 : nom du titre (bit `CharTitles.dbc`) selon le sexe du joueur.
                let s = st.read();
                let feminin = s.player_sheet.gender == 3;
                Ok(s.titres.iter().find(|(bit, ..)| *bit as i32 == index).map(|(_, m, f)| if feminin { f.clone() } else { m.clone() }))
            }
        })?,
    )?;
    globals.set(
        "IsTitleKnown",
        lua.create_function({
            let st = state.clone();
            move |_, index: i32| {
                let s = st.read();
                // TSK-1038 : 1 ou 0 comme le client, pas un booleen. Le FrameXML teste
                // `IsTitleKnown(i) ~= 0` (`PaperDollFrame.lua:2605`) : `false ~= 0` est vrai, chaque
                // titre passait pour connu et `strtrim(GetTitleName(i))` recevait nil.
                let connu = index >= 0 && (index as usize) < 192 && s.titres_connus[index as usize / 32] & (1 << (index as u32 % 32)) != 0;
                Ok(connu as i32)
            }
        })?,
    )?;
    // TSK-953 : nombre de titres (bit le plus haut + 1), titre courant, choix (`CMSG_SET_TITLE`).
    globals.set(
        "GetNumTitles",
        lua.create_function({
            let st = state.clone();
            move |_, ()| Ok(st.read().titres.iter().map(|(bit, ..)| *bit).max().map_or(0, |b| b + 1))
        })?,
    )?;
    globals.set(
        "GetCurrentTitle",
        lua.create_function({
            let st = state.clone();
            move |_, ()| Ok(st.read().titre_choisi as i32)
        })?,
    )?;
    globals.set(
        "SetCurrentTitle",
        lua.create_function({
            let st = state.clone();
            move |_, index: i32| {
                st.write().intention_titre = Some(index.max(0));
                Ok(())
            }
        })?,
    )?;

    // UnitHealth(unit) -> number
    let st = state.clone();
    globals.set(
        "UnitHealth",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            Ok(resolve_unit(&s, &unit).map(|u| u.health).unwrap_or(0))
        })?,
    )?;

    // UnitHealthMax(unit) -> number
    let st = state.clone();
    globals.set(
        "UnitHealthMax",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            Ok(resolve_unit(&s, &unit).map(|u| u.max_health).unwrap_or(1))
        })?,
    )?;

    // UnitPower(unit, [powerType]) -> number
    let st = state.clone();
    globals.set(
        "UnitPower",
        lua.create_function(move |_, (unit, _power_type): (String, Option<u8>)| {
            let s = st.read();
            Ok(resolve_unit(&s, &unit).map(|u| u.power).unwrap_or(0))
        })?,
    )?;

    // UnitPowerMax(unit, [powerType]) -> number
    let st = state.clone();
    globals.set(
        "UnitPowerMax",
        lua.create_function(move |_, (unit, _power_type): (String, Option<u8>)| {
            let s = st.read();
            Ok(resolve_unit(&s, &unit).map(|u| u.max_power).unwrap_or(1))
        })?,
    )?;

    // UnitPowerType(unit) -> powerType, powerToken
    let st = state.clone();
    globals.set(
        "UnitPowerType",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            if let Some(u) = resolve_unit(&s, &unit) {
                let token = match u.power_type {
                    1 => "RAGE",
                    2 => "FOCUS",
                    3 => "ENERGY",
                    6 => "RUNIC_POWER",
                    _ => "MANA",
                };
                Ok((u.power_type, token))
            } else {
                Ok((0, "MANA"))
            }
        })?,
    )?;

    // UnitXP(unit) / UnitXPMax(unit) -> number
    //
    // TSK-586 : la barre d'experience de `MainMenuBar` les appelle des son
    // `OnLoad`. Quest3D ne lit aujourd'hui aucun champ d'experience du serveur
    // (ni `PLAYER_XP` ni `PLAYER_NEXT_LEVEL_XP`), donc ces deux reponses sont
    // des zeros faute de donnee -- la barre restera vide tant que le volet
    // reseau manquera. TSK-614 porte ce manque : ne pas le confondre avec un
    // defaut d'affichage.
    // Retour du 27/09 : alimentees par `PLAYER_XP` / `PLAYER_NEXT_LEVEL_XP`
    // (`gui_bridge::sync_lua_game_state_system`). Seul le joueur a une
    // experience lisible.
    let st = state.clone();
    globals.set("UnitXP", lua.create_function(move |_, unit: Option<String>| {
        Ok(if unit.is_none_or(|u| u.eq_ignore_ascii_case("player")) { st.read().xp } else { 0 })
    })?)?;
    let st = state.clone();
    globals.set("UnitXPMax", lua.create_function(move |_, unit: Option<String>| {
        Ok(if unit.is_none_or(|u| u.eq_ignore_ascii_case("player")) { st.read().xp_max } else { 0 })
    })?)?;
    // GetXPExhaustion() -> XP de repos restante, nil s'il n'y en a pas.
    let st = state.clone();
    globals.set("GetXPExhaustion", lua.create_function(move |_, ()| {
        let r = st.read().xp_repos;
        Ok(if r > 0 { Some(r) } else { None })
    })?)?;
    // GetRestState() -> id, nom, multiplicateur. 1 repose (reste de l'XP de
    // repos a depenser), 2 normal ; `MainMenuBar` multiplie par le troisieme.
    let st = state.clone();
    globals.set("GetRestState", lua.create_function(move |_, ()| {
        let repose = st.read().xp_repos > 0;
        Ok(if repose { (1u32, "Rested", 1.5f32) } else { (2u32, "Normal", 1.0f32) })
    })?)?;

    // IsXPUserDisabled() -> bool
    //
    // Le joueur a-t-il coupe son gain d'experience ? Le serveur le dit par
    // `PLAYER_FLAGS_NO_XP_GAIN` (0x02000000) dans `UNIT_FIELD_PLAYER_FLAGS`,
    // champ que Quest3D ne lit pas encore (meme manque que `UnitXP`, TSK-614) :
    // faute de donnee, la reponse est « non coupe », ce qui est le cas de tout
    // personnage ordinaire. Sans cette fonction, `ReputationWatchBar_Update`
    // (`ReputationFrame.lua:348` et `:399`) et `MainMenuExpBar_Update`
    // (`MainMenuBar.lua:344`) s'arretaient sur un appel a nil, et le relais
    // d'evenement `UPDATE_FACTION` avec eux.
    let st = state.clone();
    globals.set("IsXPUserDisabled", lua.create_function(move |_, ()| Ok(!st.read().gain_d_xp_actif))?)?;

    // UnitLevel(unit) -> number
    let st = state.clone();
    globals.set(
        "UnitLevel",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            Ok(resolve_unit(&s, &unit).map(|u| u.level as i32).unwrap_or(0))
        })?,
    )?;

    // UnitClass(unit) -> className, classFilename, classId
    let st = state.clone();
    globals.set(
        "UnitClass",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            if let Some(u) = resolve_unit(&s, &unit) {
                let file_name = u.class_name.replace(' ', "").to_uppercase();
                Ok((Some(u.class_name.clone()), Some(file_name), Some(u.class_id)))
            } else {
                Ok((None, None, None))
            }
        })?,
    )?;

    // UnitClassBase(unit) -> className, classFilename : meme chose que UnitClass, sans l'identifiant
    // (l'onglet Raid de Blizzard_RaidUI l'appelle).
    let st = state.clone();
    globals.set(
        "UnitClassBase",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            Ok(match resolve_unit(&s, &unit) {
                Some(u) => (Some(u.class_name.clone()), Some(u.class_name.replace(' ', "").to_uppercase())),
                None => (None, None),
            })
        })?,
    )?;

    // UnitRace(unit) -> raceName, raceFilename, raceId
    let st = state.clone();
    globals.set(
        "UnitRace",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            if let Some(u) = resolve_unit(&s, &unit) {
                let file_name = u.race_name.replace(' ', "").to_uppercase();
                Ok((Some(u.race_name.clone()), Some(file_name), Some(u.race_id)))
            } else {
                Ok((None, None, None))
            }
        })?,
    )?;

    // UnitFactionGroup(unit) -> englishFaction, localizedFaction
    //
    // TSK-578 : requis par l'`OnLoad` de `PVPMicroButton`, qui compose le chemin
    // de sa texture avec le nom de faction. La faction se déduit de la race :
    // aucun champ dédié n'existe dans l'état d'unité.
    let st = state.clone();
    globals.set(
        "UnitFactionGroup",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            let faction = resolve_unit(&s, &unit).and_then(|u| match u.race_id {
                1 | 3 | 4 | 7 | 11 => Some("Alliance"),
                2 | 5 | 6 | 8 | 10 => Some("Horde"),
                _ => None,
            });
            Ok((faction, faction))
        })?,
    )?;

    // UnitIsDead(unit) -> boolean
    let st = state.clone();
    globals.set(
        "UnitIsDead",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            Ok(resolve_unit(&s, &unit).map(|u| u.is_dead).unwrap_or(false))
        })?,
    )?;

    // TSK-584 : UnitIsCorpse(unit) -> boolean
    //
    // `TargetFrame_CheckLevel` la consulte avant d'afficher le niveau : devant
    // un cadavre, le client montre le crane a la place du chiffre. Ce client
    // ne distingue pas encore le cadavre de la mort, donc non — et le niveau
    // s'affiche.
    globals.set("UnitIsCorpse", lua.create_function(|_, _unit: String| Ok(false))?)?;

    // UnitCanAttack(unit1, unit2) -> boolean
    let st = state.clone();
    globals.set(
        "UnitCanAttack",
        lua.create_function(move |_, (_unit1, unit2): (String, String)| {
            let s = st.read();
            Ok(resolve_unit(&s, &unit2).map(|u| u.can_attack).unwrap_or(false))
        })?,
    )?;

    // TSK-727 : UnitReaction(unit1, unit2) -> 1..8, nil si une unite est inconnue
    //
    // `GameTooltip_UnitColor` la lit pour colorer le nom au survol d'un cadre
    // d'unite. 1 hai, 2 hostile, 3 inamical, 4 neutre, 5 amical, 6 honore,
    // 7 revere, 8 exalte. L'hote calcule `reaction` d'apres `FactionTemplate.dbc`
    // (2, 4 ou 5) ; si le joueur a une reputation avec la faction de l'unite,
    // elle l'emporte (en guerre : hostile), comme `Unit::GetReactionTo` du
    // serveur. La reaction est toujours celle de l'unite envers le joueur :
    // entre deux unites qui ne sont pas le joueur, c'est celle de la seconde.
    let st = state.clone();
    globals.set(
        "UnitReaction",
        lua.create_function(move |_, (unit1, unit2): (Option<String>, Option<String>)| {
            let s = st.read();
            let (Some(a), Some(b)) = (
                unit1.as_deref().and_then(|u| resolve_unit(&s, u)),
                unit2.as_deref().and_then(|u| resolve_unit(&s, u)),
            ) else {
                return Ok(None);
            };
            Ok(Some(reaction_entre_unites(&s, a, b)))
        })?,
    )?;

    // TSK-727 : UnitIsCharmed(unit) -> boolean
    //
    // `ToggleGameMenu` la consulte avant d'ouvrir le menu : sous charme, Echap
    // rend d'abord le controle. Vrai quand le serveur a pose
    // `UNIT_FIELD_CHARMEDBY` (charme, possession).
    let st = state.clone();
    globals.set(
        "UnitIsCharmed",
        lua.create_function(move |_, unit: Option<String>| {
            let s = st.read();
            Ok(unit.as_deref().and_then(|u| resolve_unit(&s, u)).is_some_and(|u| u.charme))
        })?,
    )?;

    // TSK-714 : UnitIsTapped / UnitIsTappedByPlayer / UnitIsTappedByAllThreatList (unit) -> boolean
    //
    // Bits de `UNIT_DYNAMIC_FLAGS` (AzerothCore `UnitDynFlags`) : 0x04 la creature
    // est tapee, 0x08 elle l'est par le joueur (ou son groupe), 0x80 tout le monde
    // sur la liste de menace a droit au butin. `TargetFrame_CheckFaction` grise le
    // nom d'une creature tapee par un autre.
    for (nom, bit) in [("UnitIsTapped", 0x04u32), ("UnitIsTappedByPlayer", 0x08), ("UnitIsTappedByAllThreatList", 0x80)] {
        let st = state.clone();
        globals.set(
            nom,
            lua.create_function(move |_, unit: Option<String>| {
                let s = st.read();
                Ok(unit.as_deref().and_then(|u| resolve_unit(&s, u)).is_some_and(|u| u.dynamic_flags & bit != 0))
            })?,
        )?;
    }

    // TSK-779 / TSK-789 : FollowUnit(unit ou nom)
    //
    // `/follow` (`SlashCmdList["FOLLOW"]`, `ChatFrame.lua:1506`) passe le reste de
    // la ligne : vide, c'est la cible ; sinon un jeton d'unite (`party1`) ou un nom.
    // Le client suit localement (il n'y a pas d'ordre serveur) : l'hote prend la
    // demande, rejoint l'unite et annonce `AUTOFOLLOW_BEGIN` / `AUTOFOLLOW_END`.
    // Une unite introuvable ne fait rien ; soi-meme est refuse par l'hote.
    let st = state.clone();
    globals.set(
        "FollowUnit",
        lua.create_function(move |_, unit: Option<String>| {
            let mut s = st.write();
            let demande = unit.as_deref().map(str::trim).filter(|u| !u.is_empty()).unwrap_or("target").to_string();
            if let Some(u) = unite_a_suivre(&s, &demande) {
                let choix = (u.guid, u.name.clone());
                s.suivi_demande = Some(choix);
            }
            Ok(())
        })?,
    )?;


    //
    // TSK-615 : `SecureActionButton_OnClick` l'appelle des que le bouton porte
    // une unite. Absente, elle tuait tout clic sur le PlayerFrame avant meme que
    // le type d'action soit lu. Faute de dispositions (faction, duel), ce client
    // s'en tient a la reciproque de `can_attack`.
    let st = state.clone();
    globals.set(
        "UnitCanAssist",
        lua.create_function(move |_, (_unit1, unit2): (String, String)| {
            let s = st.read();
            Ok(resolve_unit(&s, &unit2).map(|u| !u.can_attack).unwrap_or(false))
        })?,
    )?;

    // UnitIsFriend / UnitIsEnemy(unit1, unit2) -> boolean
    //
    // TSK-541 : `TargetFrame_UpdateAuras` les lit pour choisir quels
    // debuffs montrer ; absentes, la mise a jour des auras de la cible
    // s'arretait. Meme regle que `UnitCanAssist`.
    for (nom, ami) in [("UnitIsFriend", true), ("UnitIsEnemy", false)] {
        let st = state.clone();
        globals.set(
            nom,
            lua.create_function(move |_, (_unit1, unit2): (String, String)| {
                let s = st.read();
                Ok(resolve_unit(&s, &unit2).map(|u| u.can_attack != ami).unwrap_or(false))
            })?,
        )?;
    }

    // UnitPlayerControlled(unit) -> boolean
    //
    // TSK-615 : consultee par `TargetFrame_Update` au survol. Ce client ne
    // connait comme unite controlee par un joueur que le joueur local.
    globals.set(
        "UnitPlayerControlled",
        lua.create_function(|_, unit: String| Ok(unit == "player"))?,
    )?;

    // UnitGUID(unit) -> string
    let st = state.clone();
    globals.set(
        "UnitGUID",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            if let Some(u) = resolve_unit(&s, &unit) {
                Ok(Some(format!("0x{:016X}", u.guid)))
            } else {
                Ok(None)
            }
        })?,
    )?;

    // UnitCastingInfo(unit) -> name, nameSubtext, text, texture, startTime, endTime, isTradeSkill, castID, notInterruptible
    let st = state.clone();
    globals.set(
        "UnitCastingInfo",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            if let Some(u) = resolve_unit(&s, &unit) {
                if let Some(c) = &u.casting {
                    return Ok((
                        Some(c.name.clone()),
                        Some(c.name_subtext.clone()),
                        Some(c.text.clone()),
                        Some(c.texture.clone()),
                        Some(c.start_time),
                        Some(c.end_time),
                        Some(c.is_trade_skill),
                        Some(c.cast_id),
                        Some(c.not_interruptible),
                    ));
                }
            }
            Ok((None, None, None, None, None, None, None, None, None))
        })?,
    )?;

    // UnitChannelInfo(unit) -> name, nameSubtext, text, texture, startTime, endTime, isTradeSkill, notInterruptible
    let st = state.clone();
    globals.set(
        "UnitChannelInfo",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            if let Some(u) = resolve_unit(&s, &unit) {
                if let Some(c) = &u.channeling {
                    return Ok((
                        Some(c.name.clone()),
                        Some(c.name_subtext.clone()),
                        Some(c.text.clone()),
                        Some(c.texture.clone()),
                        Some(c.start_time),
                        Some(c.end_time),
                        Some(c.is_trade_skill),
                        Some(c.not_interruptible),
                    ));
                }
            }
            Ok((None, None, None, None, None, None, None, None))
        })?,
    )?;

    // TSK-583 : UnitThreatSituation(unit, [otherUnit]) -> nil | 0..3
    //
    // `UnitFrame_Update` interroge la menace pour colorer la bordure d'aggro.
    // Absente, elle interrompait l'`OnLoad` de `PlayerFrame`. `nil` est la
    // reponse du client hors combat, et ce client ne suit pas la menace.
    globals.set(
        "UnitThreatSituation",
        lua.create_function(|_, _args: LuaMultiValue| Ok(LuaValue::Nil))?,
    )?;

    // TSK-583 : temps de jeu limite (regles chinoises) et difficulte de donjon.
    //
    // `PlayerFrame_UpdatePlayTime` et le menu contextuel les appellent. Aucune
    // limite de temps ici, et pas d'instance : difficulte normale.
    globals.set("PartialPlayTime", lua.create_function(|_, ()| Ok(false))?)?;
    globals.set("NoPlayTime", lua.create_function(|_, ()| Ok(false))?)?;
    // TSK-788 : les difficultes choisies viennent du serveur (voir `api/social.rs`).
    // Seuil de butin par defaut : vert (2), comme un groupe qui n'y a pas touche.
    globals.set("GetLootThreshold", lua.create_function(|_, ()| Ok(2i32))?)?;
    // TSK-584 : le menu contextuel du portrait la consulte pour cocher « ne pas
    // recevoir de butin ». Ce client ne propose pas ce reglage, donc non.
    // TSK-997 : `SetOptOutOfLoot` part en `CMSG_OPT_OUT_OF_LOOT`.
    let st = state.clone();
    globals.set("GetOptOutOfLoot", lua.create_function(move |_, ()| Ok(st.read().refus_de_butin))?)?;
    let st = state.clone();
    globals.set("SetOptOutOfLoot", lua.create_function(move |_, refuse: Option<bool>| {
        let mut s = st.write();
        s.refus_de_butin = refuse.unwrap_or(false);
        s.refus_de_butin_a_envoyer = Some(s.refus_de_butin);
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("DestroyTotem", lua.create_function(move |_, emplacement: u32| {
        let mut s = st.write();
        if let Some(k) = emplacement.checked_sub(1).filter(|k| *k < 4) {
            s.totems_a_detruire.push(k as u8);
            s.totems[k as usize] = None;
        }
        Ok(())
    })?)?;

    // TSK-583 : vehicules et relations entre unites, dernier lot manquant a
    // l'`OnLoad` du PlayerFrame et de son menu contextuel.
    //
    // Aucun vehicule n'existe dans ce client. Les relations, elles, se
    // deduisent de l'etat deja connu : deux identifiants designent la meme
    // unite quand leurs GUID coincident, et le joueur peut cooperer avec
    // lui-meme.
    // TSK-941 : vehicules. Le joueur est le seul passager dont le client connait le vehicule
    // (`SMSG_PLAYER_VEHICLE_DATA`) ; les autres unites repondent faux.
    let est_le_joueur = |s: &LuaGameState, unit: &str| {
        matches!(unit.to_ascii_lowercase().as_str(), "player") || resolve_unit(s, unit).is_some_and(|u| u.guid == s.player.guid)
    };
    let st = state.clone();
    globals.set("UnitInVehicle", lua.create_function(move |_, unit: String| {
        let s = st.read();
        Ok(s.vehicule.is_some() && est_le_joueur(&s, &unit))
    })?)?;
    let st = state.clone();
    globals.set("UnitUsingVehicle", lua.create_function(move |_, unit: String| {
        let s = st.read();
        Ok(s.vehicule.is_some() && est_le_joueur(&s, &unit))
    })?)?;
    // Une interface de vehicule : en vehicule avec une barre d'actions (`SMSG_PET_SPELLS` du vehicule).
    let st = state.clone();
    globals.set("UnitHasVehicleUI", lua.create_function(move |_, unit: String| {
        let s = st.read();
        Ok(s.vehicule.is_some() && s.pet_barre && est_le_joueur(&s, &unit))
    })?)?;
    let st = state.clone();
    globals.set("UnitControllingVehicle", lua.create_function(move |_, unit: String| {
        let s = st.read();
        Ok(s.vehicule.is_some() && s.vehicule_pilote && est_le_joueur(&s, &unit))
    })?)?;
    let st = state.clone();
    globals.set("UnitVehicleSeatCount", lua.create_function(move |_, unit: String| {
        let s = st.read();
        let en_vehicule = s.vehicule.is_some() && (est_le_joueur(&s, &unit) || unit.eq_ignore_ascii_case("vehicle"));
        Ok(if en_vehicule { s.vehicule_sieges.len() } else { 0 })
    })?)?;
    // controlType ("Root" pilote, "Child" passager, "None" vide), occupantName, serverRaidIndex, canEject, canSwitchSeats
    let st = state.clone();
    globals.set("UnitVehicleSeatInfo", lua.create_function(move |lua, (_unit, index): (String, usize)| {
        let s = st.read();
        let Some(siege) = index.checked_sub(1).and_then(|i| s.vehicule_sieges.get(i)) else { return Ok(LuaMultiValue::new()) };
        let occupant = if siege.passager == 0 {
            None
        } else if siege.passager == s.player.guid {
            Some(s.player.name.clone())
        } else {
            s.units_by_guid.get(&siege.passager).map(|u| u.name.clone())
        };
        let genre = if occupant.is_none() {
            "None"
        } else if siege.drapeaux & crate::state::SIEGE_PILOTE != 0 {
            "Root"
        } else {
            "Child"
        };
        Ok(LuaMultiValue::from_vec(vec![
            LuaValue::String(lua.create_string(genre)?),
            match occupant {
                Some(n) => LuaValue::String(lua.create_string(&n)?),
                None => LuaValue::Nil,
            },
            LuaValue::Integer(0),
            LuaValue::Boolean(siege.passager != 0 && siege.passager != s.player.guid),
            LuaValue::Boolean(siege.drapeaux & crate::state::SIEGE_CHANGEMENT != 0),
        ]))
    })?)?;
    let st = state.clone();
    globals.set("UnitSwitchToVehicleSeat", lua.create_function(move |_, (_unit, index): (String, i64)| {
        let mut s = st.write();
        if s.vehicule.is_some() && index >= 1 {
            s.intentions_vehicule.push(crate::state::IntentionVehicule::ChangerDeSiege((index - 1) as i8));
        }
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("CanExitVehicle", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok(s.vehicule.is_some())
    })?)?;
    let st = state.clone();
    globals.set("VehicleExit", lua.create_function(move |_, ()| {
        let mut s = st.write();
        if s.vehicule.is_some() {
            s.intentions_vehicule.push(crate::state::IntentionVehicule::Sortir);
        }
        Ok(())
    })?)?;
    for (nom, intention) in [("VehicleNextSeat", crate::state::IntentionVehicule::SiegeSuivant), ("VehiclePrevSeat", crate::state::IntentionVehicule::SiegePrecedent)] {
        let st = state.clone();
        globals.set(nom, lua.create_function(move |_, ()| {
            let mut s = st.write();
            if s.vehicule.is_some() {
                s.intentions_vehicule.push(intention.clone());
            }
            Ok(())
        })?)?;
    }
    let st = state.clone();
    globals.set("CanEjectPassengerFromSeat", lua.create_function(move |_, index: usize| {
        let s = st.read();
        Ok(s.vehicule_pilote && index.checked_sub(1).and_then(|i| s.vehicule_sieges.get(i)).is_some_and(|si| si.passager != 0 && si.passager != s.player.guid))
    })?)?;
    let st = state.clone();
    globals.set("EjectPassengerFromSeat", lua.create_function(move |_, index: usize| {
        let mut s = st.write();
        if let Some(p) = index.checked_sub(1).and_then(|i| s.vehicule_sieges.get(i)).map(|si| si.passager).filter(|p| *p != 0) {
            s.intentions_vehicule.push(crate::state::IntentionVehicule::Ejecter(p));
        }
        Ok(())
    })?)?;
    // backgroundTexture, numSeatIndicators ; puis virtualSeatIndex, xPos, yPos par siege.
    let st = state.clone();
    globals.set("GetVehicleUIIndicator", lua.create_function(move |lua, id: u32| {
        let s = st.read();
        let (connu, texture, sieges) = &s.vehicule_indicateur;
        if *connu != id || id == 0 {
            return Ok(LuaMultiValue::new());
        }
        Ok(LuaMultiValue::from_vec(vec![LuaValue::String(lua.create_string(texture)?), LuaValue::Integer(sieges.len() as mlua::Integer)]))
    })?)?;
    let st = state.clone();
    globals.set("GetVehicleUIIndicatorSeat", lua.create_function(move |_, (id, index): (u32, usize)| {
        let s = st.read();
        let (connu, _, sieges) = &s.vehicule_indicateur;
        if *connu != id {
            return Ok(LuaMultiValue::new());
        }
        Ok(match index.checked_sub(1).and_then(|i| sieges.get(i)) {
            Some((v, x, y)) => LuaMultiValue::from_vec(vec![LuaValue::Integer((*v) as mlua::Integer), LuaValue::Number(f64::from(*x)), LuaValue::Number(f64::from(*y))]),
            None => LuaMultiValue::new(),
        })
    })?)?;
    globals.set("IsVehicleAuraActive", lua.create_function(|_, ()| Ok(false))?)?;
    globals.set("UnitTargetsVehicleInRaidUI", lua.create_function(|_, _unit: String| Ok(false))?)?;
    // Visee des vehicules d'artillerie : pas de canon ici, l'angle reste a zero.
    globals.set("VehicleAimGetAngle", lua.create_function(|_, ()| Ok(0.0f32))?)?;
    globals.set("VehicleAimGetNormAngle", lua.create_function(|_, ()| Ok(0.0f32))?)?;
    for nom in ["VehicleAimIncrement", "VehicleAimDecrement", "VehicleAimRequestAngle", "VehicleAimRequestNormAngle", "VehicleAimUpStart", "VehicleAimUpStop", "VehicleAimDownStart", "VehicleAimDownStop"] {
        globals.set(nom, lua.create_function(|_, _: LuaMultiValue| Ok(()))?)?;
    }

    let st = state.clone();
    globals.set(
        "UnitIsUnit",
        lua.create_function(move |_, (a, b): (String, String)| {
            let s = st.read();
            Ok(match (resolve_unit(&s, &a), resolve_unit(&s, &b)) {
                (Some(ua), Some(ub)) => ua.guid == ub.guid,
                _ => false,
            })
        })?,
    )?;

    // TSK-1205 : deux joueurs non hostiles cooperent (groupe, echange, chuchotement, suivre). Ne repondre vrai
    // que pour soi-meme cachait Chuchoter, Inviter, Echanger et Suivre du menu de tout autre joueur.
    let st = state.clone();
    globals.set(
        "UnitCanCooperate",
        lua.create_function(move |_, (a, b): (String, String)| {
            let s = st.read();
            let joueur = |u: &UnitData| (u.guid >> 48) & 0xFFFF == 0x0000;
            Ok(match (resolve_unit(&s, &a), resolve_unit(&s, &b)) {
                (Some(ua), Some(ub)) => ua.guid == ub.guid || (joueur(ua) && joueur(ub) && !ua.can_attack && !ub.can_attack),
                _ => false,
            })
        })?,
    )?;

    // TSK-583 : le JcJ et l'etat du joueur, meme raison que le groupe.
    //
    // `PlayerFrame_UpdatePvPStatus` et `PlayerFrame_UpdateStatus` les appellent
    // depuis l'`OnLoad`. Aucune n'est suivie par ce client : le joueur n'est ni
    // marque JcJ, ni en champ de bataille, ni absent.
    globals.set("UnitIsPVP", lua.create_function(|_, _unit: String| Ok(false))?)?;
    globals.set("UnitIsPVPFreeForAll", lua.create_function(|_, _unit: String| Ok(false))?)?;
    globals.set("UnitInBattleground", lua.create_function(|_, _unit: String| Ok(LuaValue::Nil))?)?;
    // TSK-1185 : absent / occupe d'apres PLAYER_FLAGS (bits 0x2 et 0x4) ; les autres joueurs : inconnus, faux.
    for (nom, bit) in [("UnitIsAFK", 0x2u32), ("UnitIsDND", 0x4)] {
        let st = state.clone();
        globals.set(nom, lua.create_function(move |_, unit: String| {
            let s = st.read();
            let moi = unit.eq_ignore_ascii_case("player") || resolve_unit(&s, &unit).is_some_and(|u| u.guid != 0 && u.guid == s.player.guid);
            Ok(moi && s.drapeaux_joueur & bit != 0)
        })?)?;
    }
    globals.set("GetPVPTimer", lua.create_function(|_, ()| Ok(301_000i32))?)?;
    globals.set("IsResting", lua.create_function(|_, ()| Ok(false))?)?;
    // TSK-936 suite : etat de deplacement du joueur (WeakAuras les lit au chargement) ; le
    // moteur Lua ne connait ni la monture ni le vol ni la nage : faux.
    // TSK-1093 : monte d'apres le serveur (`UNIT_FIELD_MOUNTDISPLAYID`).
    let st = state.clone();
    globals.set("IsMounted", lua.create_function(move |_, ()| Ok(st.read().joueur_monte))?)?;
    // TSK-1130 : d'apres les drapeaux de mouvement envoyes au serveur.
    let st = state.clone();
    globals.set("IsFlying", lua.create_function(move |_, ()| Ok(st.read().en_vol))?)?;
    let st = state.clone();
    globals.set("IsSwimming", lua.create_function(move |_, ()| Ok(st.read().a_la_nage))?)?;
    // L'OnUpdate du StaticPopup DEATH appelle `IsFalling()` puis `IsOutOfBounds()` (absents : erreur a chaque image).
    let st = state.clone();
    globals.set("IsFalling", lua.create_function(move |_, ()| Ok(st.read().en_chute))?)?;
    globals.set("IsOutOfBounds", lua.create_function(|_, ()| Ok(false))?)?;

    // TSK-583 : le groupe, vu par un joueur seul.
    //
    // `PlayerFrame_UpdatePartyLeader`, `PlayerFrame_UpdateStatus` et le menu
    // contextuel du portrait les appellent tour a tour, et chaque absence
    // interrompait l'`OnLoad` un peu plus loin. Ce client ne gere ni groupe ni
    // raid : la reponse est celle d'un joueur solo, pas un bouchon arbitraire.
    // TSK-779 : le groupe tel que `SMSG_GROUP_LIST` le decrit. Pas de raid ici
    // (TSK-787) : `GetNumRaidMembers` reste a zero.
    let st = state.clone();
    globals.set("GetNumPartyMembers", lua.create_function(move |_, ()| Ok(st.read().groupe.len() as i32))?)?;
    // TSK-787 : le raid tel que `SMSG_GROUP_LIST` le decrit ; le joueur compte parmi ses membres.
    let st = state.clone();
    for nom in ["GetNumRaidMembers", "GetRealNumRaidMembers"] {
        let st = st.clone();
        globals.set(nom, lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(if est_raid(&s) { s.groupe.len() as i32 + 1 } else { 0 })
        })?)?;
    }
    // GetRaidRosterInfo(i) -> nom, rang, sous-groupe, niveau, classe, jeton de classe, zone,
    // connecte, mort, role (MAINTANK/MAINASSIST), maitre du butin
    let st = state.clone();
    globals.set("GetRaidRosterInfo", lua.create_function(move |lua, i: usize| {
        let s = st.read();
        if !est_raid(&s) || i == 0 || i > s.groupe.len() + 1 {
            return Ok(LuaMultiValue::new());
        }
        let (u, sous, drapeaux, en_ligne) = if i == 1 {
            (&s.player, s.sous_groupe_local, s.drapeaux_locaux, true)
        } else {
            let k = i - 2;
            (
                &s.groupe[k],
                s.groupe_sous.get(k).copied().unwrap_or(0),
                s.groupe_drapeaux.get(k).copied().unwrap_or(0),
                s.groupe_en_ligne.get(k).copied().unwrap_or(true),
            )
        };
        let role = if drapeaux & 2 != 0 {
            Some("MAINTANK")
        } else if drapeaux & 4 != 0 {
            Some("MAINASSIST")
        } else {
            None
        };
        (
            u.name.clone(),
            rang_de_raid(&s, u.guid, drapeaux),
            i32::from(sous) + 1,
            u.level,
            u.class_name.clone(),
            u.class_name.to_uppercase().replace(' ', ""),
            String::new(),
            en_ligne,
            u.is_dead,
            role,
            s.methode_de_butin == 2 && u.guid == s.maitre_du_butin,
        )
            .into_lua_multi(lua)
    })?)?;
    let st = state.clone();
    globals.set(
        "GetNumGroupMembers",
        lua.create_function(move |_, ()| {
            let n = st.read().groupe.len() as i32;
            Ok(if n > 0 { n + 1 } else { 0 })
        })?,
    )?;
    // Indice du chef : 0 si c'est le joueur, sinon 1..4.
    let st = state.clone();
    globals.set(
        "GetPartyLeaderIndex",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(s.groupe.iter().position(|u| u.guid == s.chef_du_groupe).map(|i| i as i32 + 1).unwrap_or(0))
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "IsPartyLeader",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(!s.groupe.is_empty() && s.chef_du_groupe == s.player.guid)
        })?,
    )?;
    let st = state.clone();
    globals.set("IsRaidLeader", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok(est_raid(&s) && s.chef_du_groupe == s.player.guid)
    })?)?;
    let st = state.clone();
    globals.set("IsRaidOfficer", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok(est_raid(&s) && (s.chef_du_groupe == s.player.guid || s.drapeaux_locaux & 1 != 0))
    })?)?;
    let st = state.clone();
    globals.set(
        "UnitIsPartyLeader",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            Ok(!s.groupe.is_empty() && resolve_unit(&s, &unit).is_some_and(|u| u.guid == s.chef_du_groupe))
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "UnitIsGroupLeader",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            Ok(!s.groupe.is_empty() && resolve_unit(&s, &unit).is_some_and(|u| u.guid == s.chef_du_groupe))
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "GetLootMethod",
        lua.create_function(move |_, ()| {
            let s = st.read();
            let nom = match s.methode_de_butin {
                0 => "freeforall",
                1 => "roundrobin",
                2 => "master",
                4 => "needbeforegreed",
                _ => "group",
            };
            // Indice du maitre du butin : 0 le joueur, 1..4 un membre.
            let maitre = if s.methode_de_butin == 2 {
                Some(s.groupe.iter().position(|u| u.guid == s.maitre_du_butin).map(|i| i as i32 + 1).unwrap_or(0))
            } else {
                None
            };
            Ok((nom.to_string(), maitre, None::<i32>))
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "UnitInParty",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            let u = unit.to_lowercase();
            Ok(u == "player" && !s.groupe.is_empty() || u.starts_with("party") && resolve_unit(&s, &u).is_some())
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "UnitPlayerOrPetInParty",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            let u = unit.to_lowercase();
            Ok(u == "player" && !s.groupe.is_empty() || u.starts_with("party") && resolve_unit(&s, &u).is_some())
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "GetPartyMember",
        lua.create_function(move |_, i: usize| Ok(st.read().groupe.get(i.wrapping_sub(1)).is_some()))?,
    )?;
    // UnitInRaid(unit) -> indice du membre a partir de 0 (nil hors raid), comme le client.
    let st = state.clone();
    globals.set(
        "UnitInRaid",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            if !est_raid(&s) {
                return Ok(None);
            }
            let Some(u) = resolve_unit(&s, &unit) else { return Ok(None) };
            Ok(if u.guid == s.player.guid { Some(0) } else { s.groupe.iter().position(|m| m.guid == u.guid).map(|k| k as i32 + 1) })
        })?,
    )?;

    // TSK-583 / TSK-786 : IsInInstance() -> boolean, instanceType
    //
    // Le genre de la carte courante vient de `Map.dbc` (pose par l'hote) : "party" pour
    // un donjon, "raid", "pvp", "arena", sinon "none".
    let st = state.clone();
    globals.set(
        "IsInInstance",
        lua.create_function(move |_, ()| {
            let genre = type_d_instance(&st.read());
            Ok((genre != "none", genre.to_string()))
        })?,
    )?;

    // TSK-584 / TSK-786 : GetInstanceInfo() -> nom, type, difficulte (de 1), nom de difficulte,
    // joueurs max, difficulte dynamique, instance dynamique
    let st = state.clone();
    globals.set(
        "GetInstanceInfo",
        lua.create_function(move |_, ()| {
            let s = st.read();
            let genre = type_d_instance(&s);
            let nom = s.instance_courante.as_ref().map(|(n, _)| n.clone()).unwrap_or_default();
            // TSK-939 : la difficulte dite par le serveur a l'entree prime sur le reglage du joueur.
            let (diff, nom_diff, max) = match genre {
                "party" => {
                    let d = s.difficulte_instance.unwrap_or(s.difficulte_donjon);
                    (d as i32 + 1, if d == 0 { "Normal" } else { "Heroique" }, 5)
                }
                "raid" => match s.difficulte_instance.unwrap_or(s.difficulte_raid) {
                    0 => (1, "10 joueurs", 10),
                    1 => (2, "25 joueurs", 25),
                    2 => (3, "10 joueurs (heroique)", 10),
                    _ => (4, "25 joueurs (heroique)", 25),
                },
                _ => (0, "", 0),
            };
            Ok((nom, genre.to_string(), diff, nom_diff.to_string(), max, 0i32, false))
        })?,
    )?;

    // TSK-939 : GetInstanceDifficulty() -> 1 normal / 10, 2 heroique / 25, 3 et 4 raids heroiques.
    let st = state.clone();
    globals.set(
        "GetInstanceDifficulty",
        lua.create_function(move |_, ()| {
            let s = st.read();
            let d = s.difficulte_instance.unwrap_or(match type_d_instance(&s) {
                "raid" => s.difficulte_raid,
                _ => s.difficulte_donjon,
            });
            Ok(d as i32 + 1)
        })?,
    )?;

    // TSK-583 : IsThreatWarningEnabled() -> boolean
    //
    // Compagne de `UnitThreatSituation`, meme role dans `UnitFrame_Update` et
    // meme absence bloquante. Ce client ne suit pas la menace : l'avertissement
    // est desactive, comme chez un joueur qui l'a coupe dans ses options.
    globals.set(
        "IsThreatWarningEnabled",
        lua.create_function(|_, ()| Ok(false))?,
    )?;

    // TSK-583 : UnitIsConnected(unit) -> boolean
    //
    // `UnitFrame_Update` la consulte pour griser un joueur deconnecte. Absente,
    // elle arretait la mise a jour avant que la barre de vie ne prenne sa
    // valeur. Tout ce que ce client voit est connecte par construction.
    let st = state.clone();
    globals.set(
        "UnitIsConnected",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            let en_ligne = unit
                .to_lowercase()
                .strip_prefix("party")
                .and_then(|n| n.parse::<usize>().ok())
                .and_then(|i| s.groupe_en_ligne.get(i.wrapping_sub(1)).copied())
                .unwrap_or(true);
            Ok(resolve_unit(&s, &unit).is_some() && en_ligne)
        })?,
    )?;

    // TSK-584 : UnitIsPlayer(unit) -> boolean
    //
    // `TargetFrame_CheckClassification` et la couleur du nom la consultent. Le
    // type de l'unite est celui que porte son GUID, comme dans le client : les
    // personnages joueurs ont un HighGUID nul, les creatures 0xF130 / 0xF150 et
    // les objets 0xF110.
    let st = state.clone();
    globals.set(
        "UnitIsPlayer",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            Ok(resolve_unit(&s, &unit)
                .map(|u| (u.guid >> 48) & 0xFFFF == 0x0000)
                .unwrap_or(false))
        })?,
    )?;

    // TSK-583 : SetPortraitTexture(texture, unit)
    //
    // Sans elle, `PlayerFrame_OnLoad` s'interrompait des sa premiere ligne
    // utile et n'atteignait jamais `UnitFrame_Initialize` : le cadre restait
    // sans unite, donc sans vie ni niveau. Le client y met un modele 3D ; on
    // reprend ici le cercle de classe deja utilise par la feuille de
    // personnage, faute de rendu de portrait.
    //
    // TSK-1422 : pour une creature (familier, vehicule, PNJ), le portrait est un rendu 3D de sa tete, comme le
    // client : la texture pointe vers une image que l'hote rend hors ecran (`src/portrait_3d.rs`) pour ce jeton
    // d'unite, et `portraits_3d` lui dit quelle unite y montrer. Un joueur garde le cercle de classe.
    let st = state.clone();
    globals.set(
        "SetPortraitTexture",
        lua.create_function(move |_, (texture, unit): (LuaTable, String)| {
            let jeton = unit.to_lowercase();
            let (class_id, creature) = {
                let s = st.read();
                let u = resolve_unit(&s, &unit);
                (u.map(|u| u.class_id).unwrap_or(0), u.map(|u| u.guid).filter(|g| *g != 0 && (g >> 48) & 0xFFFF != 0))
            };
            if let (Some(guid), Some(chemin)) = (creature, chemin_du_portrait_3d(&jeton)) {
                st.write().portraits_3d.insert(jeton, guid);
                if let Ok(set_texture) = texture.get::<LuaFunction>("SetTexture") {
                    let _ = set_texture.call::<()>((texture.clone(), chemin));
                }
                if let Ok(set_tex_coord) = texture.get::<LuaFunction>("SetTexCoord") {
                    let _ = set_tex_coord.call::<()>((texture.clone(), 0.0, 1.0, 0.0, 1.0));
                }
                return Ok(());
            }
            st.write().portraits_3d.remove(&jeton);
            let (l, r, t, b) = class_portrait_tex_coords(class_id);
            if let Ok(set_texture) = texture.get::<LuaFunction>("SetTexture") {
                let _ = set_texture.call::<()>((
                    texture.clone(),
                    "Interface\\TargetingFrame\\UI-Classes-Circles",
                ));
            }
            if let Ok(set_tex_coord) = texture.get::<LuaFunction>("SetTexCoord") {
                let _ = set_tex_coord.call::<()>((texture.clone(), l, r, t, b));
            }
            Ok(())
        })?,
    )?;

    // TSK-542 etape 3 (palier A) -- la fiche de personnage.
    //
    // Les arites viennent de `PaperDollFrame.lua` lui-meme, pas d'une
    // reconstitution : `UnitStat` y est destructure en quatre valeurs (l.233),
    // `UnitResistance` en quatre (l.376), `UnitArmor` en cinq (l.430),
    // `UnitAttackPower` et `UnitRangedAttackPower` en trois (l.657, l.896).
    //
    // Un retour surnumeraire en fin de liste est simplement ignore par
    // l'affectation multiple ; ce qui casse, c'est un retour *manquant* (les
    // variables suivantes prennent nil) ou range dans le mauvais ordre. C'est
    // donc la position et la semantique de chaque retour qui sont testees, pas
    // seulement leur nombre.
    //
    // Les bonus positifs et negatifs valent zero : le serveur envoie la valeur
    // deja modifiee, sans sa decomposition. Zero est donc la reponse exacte,
    // pas un bouchon -- meme choix que WoWee (`lua_unit_api.cpp`).

    // GetUnitSpeed(unit) -> courant, course, vol, nage (m/s). Valeurs du serveur (`SMSG_FORCE_*_SPEED_CHANGE`,
    // `MSG_MOVE_SET_*_SPEED`) ; a defaut, les vitesses de base du jeu (course 7, nage 4,72, vol 7). Le mouvement
    // courant n'est pas suivi ici : « courant » rend la course.
    let st = state.clone();
    globals.set(
        "GetUnitSpeed",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            let v = if unit == "pet" { &s.vitesses_familier } else { &s.vitesses_joueur };
            let run = v[1].unwrap_or(7.0);
            Ok((run, run, v[6].unwrap_or(7.0), v[3].unwrap_or(4.722_222)))
        })?,
    )?;

    // UnitStat(unit, index 1..5) -> stat, effectiveStat, posBuff, negBuff
    let st = state.clone();
    globals.set(
        "UnitStat",
        lua.create_function(move |_, (unit, index): (String, i32)| {
            let s = st.read();
            let valeur = if (1..=5).contains(&index) {
                match (unit.as_str(), s.pet_feuille.as_ref()) {
                    // Le familier a ses propres valeurs ; sans elles, zero plutot que celles du joueur.
                    ("pet", f) => f.map_or(0, |f| f.caracteristiques[(index - 1) as usize] as _),
                    _ => s.player_sheet.stats[(index - 1) as usize],
                }
            } else {
                0
            };
            Ok((valeur, valeur, 0, 0))
        })?,
    )?;

    // UnitArmor(unit) -> base, effectiveArmor, armor, posBuff, negBuff
    let st = state.clone();
    globals.set(
        "UnitArmor",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            let armure = if unit == "pet" { s.pet_feuille.as_ref().map_or(0, |f| f.armure as _) } else { s.player_sheet.resistances[0] };
            Ok((armure, armure, armure, 0, 0))
        })?,
    )?;

    // UnitResistance(unit, school 0..6) -> base, resistance, positive, negative
    //
    // L'indice arrive tel que le FrameXML le tient (`frame:GetID()`, 0 pour
    // l'armure), donc sans decalage a appliquer ici.
    let st = state.clone();
    globals.set(
        "UnitResistance",
        lua.create_function(move |_, (unit, school): (String, i32)| {
            let s = st.read();
            let valeur = if !(0..=6).contains(&school) {
                0
            } else if unit == "pet" {
                if school == 0 { s.pet_feuille.as_ref().map_or(0, |f| f.armure as _) } else { 0 }
            } else {
                s.player_sheet.resistances[school as usize]
            };
            Ok((valeur, valeur, 0, 0))
        })?,
    )?;

    // UnitAttackPower(unit) -> base, posBuff, negBuff
    let st = state.clone();
    globals.set(
        "UnitAttackPower",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            Ok((if unit == "pet" { s.pet_feuille.as_ref().map_or(0, |f| f.puissance as _) } else { s.player_sheet.attack_power }, 0, 0))
        })?,
    )?;

    // UnitRangedAttackPower(unit) -> base, posBuff, negBuff
    let st = state.clone();
    globals.set(
        "UnitRangedAttackPower",
        lua.create_function(move |_, _unit: String| {
            Ok((st.read().player_sheet.ranged_attack_power, 0, 0))
        })?,
    )?;

    // UnitSex(unit) -> 1 neutre, 2 masculin, 3 feminin
    let st = state.clone();
    globals.set(
        "UnitSex",
        lua.create_function(move |_, _unit: String| Ok(st.read().player_sheet.gender))?,
    )?;

    // TSK-542 etape 3 (palier B) -- les statistiques de combat.
    //
    // Toutes viennent du serveur, aucune n'est recalculee ici : WoWee
    // (`lua_unit_api.cpp`) suit la meme regle, et le client d'origine aussi
    // pour ces champs-la. Les fonctions qui demandent une *conversion* cote ->
    // pourcent (`GetCombatRatingBonus` et sa famille) dependent des tables
    // `gtCombatRatings.dbc`, que ce client ne lit pas encore : elles rendent
    // zero, ce qui coute une ligne d'info-bulle et non un chiffre affiche.
    //
    // Les arites viennent de `PaperDollFrame.lua` : `GetExpertise` y est
    // destructure en deux (l.1026), `GetExpertisePercent` en deux (l.1038), le
    // reste en une seule valeur.
    macro_rules! pont_simple {
        ($nom:literal, $champ:ident) => {
            let st = state.clone();
            globals.set(
                $nom,
                lua.create_function(move |_, ()| Ok(st.read().player_sheet.$champ))?,
            )?;
        };
    }
    pont_simple!("GetCritChance", crit_percentage);
    pont_simple!("GetRangedCritChance", ranged_crit_percentage);
    pont_simple!("GetDodgeChance", dodge_percentage);
    // TSK-1408 : maitrise et niveau d'objet moyen (Cata ; 0 en WotLK, ou le serveur ne les envoie pas).
    pont_simple!("GetMastery", mastery);
    let st = state.clone();
    globals.set(
        "GetAverageItemLevel",
        lua.create_function(move |_, ()| {
            let [ensemble, equipe] = st.read().player_sheet.average_item_level;
            Ok((ensemble, equipe))
        })?,
    )?;
    pont_simple!("GetParryChance", parry_percentage);
    pont_simple!("GetBlockChance", block_percentage);
    pont_simple!("GetSpellBonusHealing", spell_healing_done);

    // TSK-542 -- les fonctions que `UpdatePaperdollStats` appelle sur ses deux
    // categories par defaut. Sans elles la fonction levait une erreur des la
    // premiere ligne et les deux colonnes restaient vides.

    /// Millisecondes vers secondes, avec le desarme pour defaut : zero
    /// milliseconde n'est pas une vitesse, c'est un champ jamais recu, et
    /// chaque degat par seconde de la fiche est divise par cette valeur.
    fn secondes(millisecondes: u32) -> f64 {
        if millisecondes > 0 {
            millisecondes as f64 / 1000.0
        } else {
            2.0
        }
    }

    // UnitAttackSpeed(unit) -> vitesse main, vitesse off-hand ou nil.
    // `PaperDollFrame_SetAttackSpeed` teste `if ( offhandSpeed )` : repondre un
    // nombre sans arme de main gauche ferait afficher une ligne a deux armes a
    // tout le monde.
    let st = state.clone();
    globals.set(
        "UnitAttackSpeed",
        lua.create_function(move |_, _unit: String| {
            let f = st.read().player_sheet.clone();
            let gauche = (f.has_offhand && f.base_attack_time[1] > 0)
                .then(|| secondes(f.base_attack_time[1]));
            Ok((secondes(f.base_attack_time[0]), gauche))
        })?,
    )?;

    // UnitDamage(unit) -> min, max, min off-hand, max off-hand, bonus positif,
    // bonus negatif, pourcentage. Le serveur envoie les degats deja modifies
    // (arme plus puissance d'attaque), sans decomposition : les deux bonus sont
    // donc exactement zero, et le pourcentage 1.
    let st = state.clone();
    globals.set(
        "UnitDamage",
        lua.create_function(move |_, _unit: String| {
            let f = st.read().player_sheet.clone();
            let (positif, negatif, pct) = bonus_physiques(&f);
            Ok((
                f.min_damage,
                f.max_damage,
                f.min_offhand_damage,
                f.max_offhand_damage,
                positif,
                negatif,
                pct,
            ))
        })?,
    )?;

    // UnitRangedDamage(unit) -> vitesse, min, max, positif, negatif, pourcentage.
    let st = state.clone();
    globals.set(
        "UnitRangedDamage",
        lua.create_function(move |_, _unit: String| {
            let f = st.read().player_sheet.clone();
            let (positif, negatif, pct) = bonus_physiques(&f);
            Ok((
                secondes(f.ranged_attack_time),
                f.min_ranged_damage as f64,
                f.max_ranged_damage as f64,
                positif as f64,
                negatif as f64,
                pct as f64,
            ))
        })?,
    )?;

    // GetManaRegen() -> hors combat, en incantation. Par seconde des deux
    // cotes ; le FrameXML multiplie lui-meme par cinq pour son affichage.
    let st = state.clone();
    globals.set(
        "GetManaRegen",
        lua.create_function(move |_, ()| {
            let f = st.read().player_sheet.clone();
            Ok((f.mana_regen, f.mana_regen_interrupted))
        })?,
    )?;

    // Defense et competence d'arme : le serveur n'envoie pas les competences
    // (c'est le palier C, `PlayerSkills`). La valeur de base d'un personnage
    // est cinq par niveau, et c'est celle ou il se tient en pratique ; le
    // modificateur reste a zero faute de source. Meme choix que WoWee.
    let st = state.clone();
    globals.set(
        "UnitDefense",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            if unit.eq_ignore_ascii_case("player") {
                return Ok(defense_du_joueur(&s));
            }
            let niveau = resolve_unit(&s, &unit).map(|u| u.level as i32).unwrap_or(0);
            Ok((niveau * 5, 0))
        })?,
    )?;

    // UnitAttackBothHands(unit) -> competence main, mod, competence gauche, mod.
    let st = state.clone();
    globals.set(
        "UnitAttackBothHands",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            let competence = resolve_unit(&s, &unit).map(|u| u.level as i32).unwrap_or(0) * 5;
            Ok((competence, 0, competence, 0))
        })?,
    )?;

    // UnitRangedAttack(unit) -> competence, modificateur. Meme source que
    // ci-dessus, meme reserve.
    let st = state.clone();
    globals.set(
        "UnitRangedAttack",
        lua.create_function(move |_, unit: String| {
            let s = st.read();
            let competence = resolve_unit(&s, &unit).map(|u| u.level as i32).unwrap_or(0) * 5;
            Ok((competence, 0))
        })?,
    )?;

    // Les trois suivantes n'ont aucune source dans Quest3D aujourd'hui, et la
    // reponse ci-dessous est ce que le FrameXML fait d'un champ vide, pas une
    // mesure :
    //
    // - `GetAttackPowerForStat` est une formule par classe du client d'origine
    //   (a reprendre avec les conversions de cotes, cf. sous-ticket) ; elle ne
    //   sert qu'a l'infobulle, jamais au chiffre affiche.
    // - `UnitAffectingCombat` demande `UNIT_FIELD_FLAGS`, non decode ici.
    // - `HasWandEquipped` demande la classe de l'arme equipee (palier C).
    // TSK-619 / TSK-813 C06 : la formule par classe (et par forme du druide) d'AC
    // `UpdateAttackPowerAndDamage`, voir `conversions::puissance_d_attaque_de_la_caracteristique`.
    let st = state.clone();
    globals.set(
        "GetAttackPowerForStat",
        lua.create_function(move |_, (index, valeur): (i32, f64)| {
            let s = st.read();
            Ok(crate::conversions::puissance_d_attaque_de_la_caracteristique(
                s.player.class_id,
                s.contexte_de_cout.forme,
                index,
                valeur,
            ))
        })?,
    )?;
    globals.set(
        "UnitAffectingCombat",
        lua.create_function(|_, _unit: String| Ok(false))?,
    )?;
    globals.set(
        "HasWandEquipped",
        lua.create_function(|_, ()| Ok(false))?,
    )?;

    // GetSpellCritChance(ecole) / GetSpellBonusDamage(ecole) : le FrameXML
    // compte les ecoles a partir de 1 (physique), le tableau a partir de 0.
    let st = state.clone();
    globals.set(
        "GetSpellCritChance",
        lua.create_function(move |_, ecole: i32| {
            let s = st.read();
            Ok(if (1..=7).contains(&ecole) { s.player_sheet.spell_crit_percentage[(ecole - 1) as usize] } else { 0.0 })
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "GetSpellBonusDamage",
        lua.create_function(move |_, ecole: i32| {
            let s = st.read();
            Ok(if (1..=7).contains(&ecole) { s.player_sheet.spell_damage_done[(ecole - 1) as usize] } else { 0 })
        })?,
    )?;

    // GetCombatRating(CR_*) : meme decalage, et c'est celui qui coute cher --
    // une cote lue un cran a cote afficherait la voisine sans rien signaler.
    let st = state.clone();
    globals.set(
        "GetCombatRating",
        lua.create_function(move |_, cote: i32| {
            let s = st.read();
            Ok(if (1..=25).contains(&cote) { s.player_sheet.combat_ratings[(cote - 1) as usize] } else { 0 })
        })?,
    )?;

    // GetExpertise() -> mains droite, main gauche. En points.
    let st = state.clone();
    globals.set(
        "GetExpertise",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok((s.player_sheet.expertise, s.player_sheet.offhand_expertise))
        })?,
    )?;

    // GetExpertisePercent() -> les memes en pourcent. Un point d'expertise en
    // vaut le quart : c'est une constante du jeu, pas une table par niveau.
    let st = state.clone();
    globals.set(
        "GetExpertisePercent",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok((
                s.player_sheet.expertise as f32 / 4.0,
                s.player_sheet.offhand_expertise as f32 / 4.0,
            ))
        })?,
    )?;

    // TSK-619 -- les deux conversions que `gtCombatRatings.dbc` suffit a
    // rendre. Le pourcentage vaut la cote divisee par le ratio du niveau :
    // c'est la formule du serveur (`Player::GetRatingBonusValue`), appliquee
    // ici aux memes chiffres.
    let st = state.clone();
    globals.set(
        "GetCombatRatingBonus",
        lua.create_function(move |_, cote: u32| {
            let s = st.read();
            let niveau = s.player.level;
            Ok(bonus_de_cote(&s, cote, niveau))
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "GetMaxCombatRatingBonus",
        lua.create_function(move |_, cote: u32| {
            Ok(bonus_de_cote(&st.read(), cote, NIVEAU_MAXIMUM_DU_JEU))
        })?,
    )?;

    // Les conversions que ce client ne sait toujours pas faire : elles
    // demandent d'autres tables (`gtChanceToMeleeCrit*`, conversion de la
    // competence de defense) et restent hors du perimetre de TSK-619. Elles
    // rendent zero explicitement plutot que d'etre absentes : absentes, le
    // FrameXML s'interromprait sur un appel nil et la fiche resterait a moitie
    // remplie.
    // TSK-619 : critique tire de l'agilite et de l'intelligence (`gtChanceTo*Crit*.dbc`), d'apres la
    // caracteristique totale envoyee par le serveur. Sans table : zero, et le journal le dit une fois.
    for (nom, intelligence) in [("GetCritChanceFromAgility", false), ("GetSpellCritChanceFromIntellect", true)] {
        let st = state.clone();
        globals.set(
            nom,
            lua.create_function(move |_, unit: Option<String>| {
                let s = st.read();
                if unit.as_deref().is_some_and(|u| !u.eq_ignore_ascii_case("player")) {
                    return Ok(0.0f32);
                }
                let Some(tables) = s.tables_de_conversion.as_ref() else {
                    static DIT: std::sync::Once = std::sync::Once::new();
                    DIT.call_once(|| log::warn!("TSK-619 : tables gtChanceTo*Crit* absentes -- le critique tire des caracteristiques rend zero (absence, pas mesure)"));
                    return Ok(0.0);
                };
                let (classe, niveau) = (s.player.class_id, s.player.level);
                let r = if intelligence {
                    tables.critique_de_l_intelligence(classe, niveau, s.player_sheet.stats[3] as f32)
                } else {
                    tables.critique_de_l_agilite(classe, niveau, s.player_sheet.stats[1] as f32)
                };
                Ok(r.unwrap_or(0.0))
            })?,
        )?;
    }
    // TSK-619 : penetration d'armure (cote 25 convertie, en % d'armure ignoree), valeur de blocage
    // (`PLAYER_SHIELD_BLOCK`), penetration des sorts, et la part de la defense dans esquive, parade et
    // blocage (`DODGE_PARRY_BLOCK_PERCENT_PER_DEFENSE` = 0,04 par point au-dela de cinq par niveau,
    // formule du FrameXML 3.3.5 `GetDodgeBlockParryChanceFromDefense`).
    let st = state.clone();
    globals.set(
        "GetArmorPenetration",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(bonus_de_cote(&s, 25, s.player.level))
        })?,
    )?;
    let st = state.clone();
    globals.set("GetShieldBlock", lua.create_function(move |_, ()| Ok(st.read().player_sheet.shield_block))?)?;
    let st = state.clone();
    globals.set("GetSpellPenetration", lua.create_function(move |_, ()| Ok(st.read().player_sheet.spell_penetration))?)?;
    let st = state.clone();
    globals.set(
        "GetDodgeBlockParryChanceFromDefense",
        lua.create_function(move |_, ()| {
            let s = st.read();
            let (base, modificateur) = defense_du_joueur(&s);
            Ok((0.04 * ((base + modificateur) as f64 - s.player.level as f64 * 5.0)).max(0.0))
        })?,
    )?;
    for nom in [
        "GetUnitHealthRegenRateFromSpirit",
        "GetUnitManaRegenRateFromSpirit",
        "GetUnitMaxHealthModifier",
    ] {
        globals.set(nom, lua.create_function(|_, _: mlua::MultiValue| Ok(0.0))?)?;
    }

    Ok(())
}

/// Coordonnees du cercle de classe dans `UI-Classes-Circles` (TSK-583).
/// TSK-1422 : jetons d'unite dont l'hote rend le portrait en 3D (une image hors ecran chacun).
pub const JETONS_DE_PORTRAIT_3D: [&str; 10] =
    ["target", "focus", "targettarget", "focustarget", "pet", "npc", "party1", "party2", "party3", "party4"];

/// TSK-1422 : chemin de texture de l'image du portrait 3D d'un jeton (`None` hors de `JETONS_DE_PORTRAIT_3D`).
pub fn chemin_du_portrait_3d(jeton: &str) -> Option<String> {
    JETONS_DE_PORTRAIT_3D.contains(&jeton).then(|| format!("Interface\\Quest3D\\Portrait3D\\{jeton}"))
}

pub fn class_portrait_tex_coords(class_id: u8) -> (f32, f32, f32, f32) {
    match class_id {
        1 => (0.0, 0.25, 0.0, 0.25),                      // Guerrier
        2 => (0.0, 0.25, 0.5, 0.75),                      // Paladin
        3 => (0.0, 0.25, 0.25, 0.49609375),               // Chasseur
        4 => (0.49609375, 0.7421875, 0.0, 0.25),          // Voleur
        5 => (0.49609375, 0.7421875, 0.25, 0.49609375),   // Pretre
        6 => (0.25, 0.49609375, 0.5, 0.75),               // Chevalier de la mort
        7 => (0.25, 0.49609375, 0.25, 0.49609375),        // Chaman
        8 => (0.25, 0.49609375, 0.0, 0.25),               // Mage
        9 => (0.7421875, 0.98828125, 0.25, 0.49609375),   // Demoniste
        11 => (0.7421875, 0.98828125, 0.0, 0.25),         // Druide
        _ => (0.0, 0.25, 0.0, 0.25),
    }
}

#[cfg(test)]
mod tsk619_conversion_des_cotes {
    use super::*;
    use crate::state::CombatRatingRatios;

    const NIVEAUX: usize = CombatRatingRatios::NIVEAUX;

    // Rangs du FrameXML (`PaperDollFrame.lua`), comptes a partir de 1. Le
    // fichier DBC compte a partir de 0, d'ou le decalage dans la table temoin.
    const CR_DODGE: u32 = 3;
    const CR_CRIT_MELEE: u32 = 9;
    const CR_HASTE_MELEE: u32 = 18;

    // Ratios publies de 3.3.5a au niveau 80, ecrits ici a la main. Ils ne sont
    // jamais relus depuis notre lecteur DBC : c'est tout leur interet, et la
    // seule reference qui eprouve la valeur plutot que le decoupage.
    const RATIO_CRITIQUE_80: f32 = 45.906;
    const RATIO_ESQUIVE_80: f32 = 45.25;
    const RATIO_HATE_80: f32 = 32.79;

    /// Table temoin. Chaque ligne porte `rang * 1000 + niveau` pour qu'une
    /// erreur d'indexation se lise dans le chiffre rendu au lieu de se cacher
    /// derriere un pourcentage plausible ; les trois lignes de niveau 80
    /// portent les ratios publies.
    fn table_temoin() -> CombatRatingRatios {
        let mut valeurs = vec![0.0f32; CombatRatingRatios::COTES * NIVEAUX];
        for rang in 0..CombatRatingRatios::COTES {
            for niveau in 1..=NIVEAUX {
                valeurs[rang * NIVEAUX + niveau - 1] = (rang * 1000 + niveau) as f32;
            }
        }
        for (cote, ratio) in [
            (CR_DODGE, RATIO_ESQUIVE_80),
            (CR_CRIT_MELEE, RATIO_CRITIQUE_80),
            (CR_HASTE_MELEE, RATIO_HATE_80),
        ] {
            valeurs[(cote as usize - 1) * NIVEAUX + 79] = ratio;
        }
        CombatRatingRatios::depuis_valeurs(valeurs).expect("table temoin bien formee")
    }

    /// C02 -- la valeur. Au niveau 80, les cotes que la documentation publiee
    /// donne pour 1 % en rendent bien un, et vingt fois plus en rendent vingt.
    #[test]
    fn au_niveau_80_les_cotes_publiees_rendent_les_pourcentages_publies() {
        let table = table_temoin();
        for (libelle, cote, pour_vingt_pourcent) in [
            // La cote est un entier : arrondie, pas tronquee, sans quoi on
            // teste le rabotage du cast et non la conversion.
            ("critique melee", CR_CRIT_MELEE, (RATIO_CRITIQUE_80 * 20.0).round() as u32),
            ("esquive", CR_DODGE, (RATIO_ESQUIVE_80 * 20.0).round() as u32),
            ("hate melee", CR_HASTE_MELEE, (RATIO_HATE_80 * 20.0).round() as u32),
        ] {
            let bonus = table.bonus(cote, 80, pour_vingt_pourcent).expect("cote en table");
            assert!(
                (bonus - 20.0).abs() < 0.02,
                "{libelle} : {pour_vingt_pourcent} de cote rendent {bonus} %, 20 % attendus",
            );
        }
    }

    /// C02 -- l'indexation par niveau. La cote a depenser change a chaque
    /// niveau ; lire la ligne du voisin donnerait un pourcentage credible.
    #[test]
    fn le_niveau_choisit_la_ligne_et_les_niveaux_hors_table_sont_rabattus() {
        let table = table_temoin();
        // Rang 8 dans le fichier pour `CR_CRIT_MELEE = 9` : la ligne vaut
        // 8000 + niveau, donc autant de cote rend exactement 1 %.
        for niveau in [1u32, 60, 70, 80] {
            let ligne = 8000 + niveau;
            let bonus = table.bonus(CR_CRIT_MELEE, niveau, ligne).expect("niveau en table");
            let attendu = if niveau == 80 { ligne as f32 / RATIO_CRITIQUE_80 } else { 1.0 };
            assert!(
                (bonus - attendu).abs() < 0.001,
                "niveau {niveau} : {bonus} %, {attendu} % attendus",
            );
        }
        // Le fichier s'arrete a cent niveaux ; au-dela, c'est la derniere
        // ligne qui vaut, comme cote serveur.
        assert_eq!(table.ratio(CR_CRIT_MELEE, 100), table.ratio(CR_CRIT_MELEE, 140));
    }

    /// C03 -- l'absence et le zero ne se disent pas pareil. Hors table, la
    /// conversion n'a pas de reponse ; en table, une cote nulle en a une, et
    /// elle vaut zero.
    #[test]
    fn hors_table_et_zero_reel_ne_se_disent_pas_pareil() {
        let table = table_temoin();
        assert_eq!(table.bonus(0, 80, 500), None, "la cote 0 n'existe pas");
        assert_eq!(table.bonus(33, 80, 500), None, "la table s'arrete a 32 cotes");
        assert_eq!(table.bonus(CR_CRIT_MELEE, 0, 500), None, "le niveau 0 n'existe pas");
        assert_eq!(
            table.bonus(CR_CRIT_MELEE, 80, 0),
            Some(0.0),
            "sans cote, zero pour cent est une mesure",
        );
        assert!(
            CombatRatingRatios::depuis_valeurs(vec![0.0; 10]).is_err(),
            "une table mal decoupee doit etre refusee, pas lue de travers",
        );
    }

    /// C03 au pont. La fiche recoit zero dans les deux cas -- elle attend un
    /// nombre --, mais le chemin de l'absence est compte et journalise.
    #[test]
    fn sans_table_le_pont_rend_zero_mais_le_dit() {
        let mut etat = LuaGameState::default();
        etat.player.level = 80;
        etat.player_sheet.combat_ratings[CR_CRIT_MELEE as usize - 1] =
            (RATIO_CRITIQUE_80 * 20.0).round() as u32;

        let avant = absences_de_table_signalees();
        assert_eq!(bonus_de_cote(&etat, CR_CRIT_MELEE, 80), 0.0);
        assert_eq!(
            absences_de_table_signalees(),
            avant + 1,
            "l'absence de table doit etre signalee, pas peinte en zero",
        );

        etat.combat_rating_ratios = Some(Arc::new(table_temoin()));
        let bonus = bonus_de_cote(&etat, CR_CRIT_MELEE, 80);
        assert!((bonus - 20.0).abs() < 0.02, "avec la table : {bonus} %, 20 % attendus");
        assert_eq!(
            absences_de_table_signalees(),
            avant + 1,
            "la table posee, plus rien ne doit etre signale absent",
        );
    }
}

#[cfg(test)]
mod tsk544_interlocuteur {
    use super::*;

    fn unite(nom: &str) -> UnitData {
        UnitData { name: nom.into(), exists: true, ..Default::default() }
    }

    /// `QuestFrame` lit le PNJ sous `questnpc` : sans dialogue ouvert l'unite
    /// n'existe pas, pendant le dialogue elle designe son PNJ, et `npc` le
    /// designe aussi plutot que la cible.
    #[test]
    fn npc_et_questnpc_designent_le_pnj_du_dialogue() {
        let mut s = LuaGameState {
            target: Some(unite("Cible")),
            ..Default::default()
        };
        assert!(resolve_unit(&s, "questnpc").is_none());
        assert_eq!(resolve_unit(&s, "npc").map(|u| u.name.as_str()), Some("Cible"));

        s.interlocuteur = Some(unite("Marshal McBride"));
        assert_eq!(resolve_unit(&s, "questnpc").map(|u| u.name.as_str()), Some("Marshal McBride"));
        assert_eq!(resolve_unit(&s, "NPC").map(|u| u.name.as_str()), Some("Marshal McBride"));
        assert_eq!(resolve_unit(&s, "target").map(|u| u.name.as_str()), Some("Cible"));
    }
}

#[cfg(test)]
mod tsk787_raid {
    use crate::state::{IntentionSociale as I, UnitData};
    use crate::LuaEngine;

    fn membre(guid: u64, nom: &str, classe: &str) -> UnitData {
        UnitData { guid, name: nom.into(), class_name: classe.into(), exists: true, level: 80, ..Default::default() }
    }

    /// Un raid de trois : le joueur (assistant, sous-groupe 2), le chef Toile (sous-groupe 1), Lutop (tank principal, sous-groupe 8).
    fn raid() -> LuaEngine {
        let e = LuaEngine::new().unwrap();
        {
            let mut s = e.state.write();
            s.player = membre(1, "Moi", "Mage");
            s.groupe = vec![membre(97, "Toile", "Death Knight"), membre(98, "Lutop", "Warrior")];
            s.groupe_en_ligne = vec![true, false];
            s.chef_du_groupe = 97;
            s.type_de_groupe = 2;
            s.groupe_sous = vec![0, 7];
            s.groupe_drapeaux = vec![0, 2];
            s.sous_groupe_local = 1;
            s.drapeaux_locaux = 1;
        }
        e
    }

    /// TSK-1038 : la boucle de `PlayerTitleFrame_UpdateTitles` ne doit lire que les titres connus.
    #[test]
    fn tsk1038_is_title_known_rend_1_ou_0_comme_le_client() {
        let e = LuaEngine::new().unwrap();
        {
            let mut s = e.state.write();
            s.titres = vec![(1, "Private %s".into(), "Private %s".into()), (5, "Knight %s".into(), "Knight %s".into())];
            s.titres_connus[0] = 1 << 5;
        }
        let noms: Vec<String> = e.lua.load(
            "local t = {} for i = 1, GetNumTitles() do if IsTitleKnown(i) ~= 0 then t[#t + 1] = strtrim(GetTitleName(i)) end end return t",
        ).eval().unwrap();
        assert_eq!(noms, vec!["Knight %s".to_string()]);
        let (oui, non): (i32, i32) = e.lua.load("return IsTitleKnown(5), IsTitleKnown(1)").eval().unwrap();
        assert_eq!((oui, non), (1, 0));
    }

    #[test]
    fn unit_class_base_rend_le_nom_et_le_jeton_de_classe() {
        let e = raid();
        let (n, f): (String, String) = e.lua.load("return UnitClassBase('raid2')").eval().unwrap();
        assert_eq!((n.as_str(), f.as_str()), ("Death Knight", "DEATHKNIGHT"));
    }

    #[test]
    fn les_marques_de_raid_se_posent_se_lisent_et_se_retirent() {
        use crate::state::IntentionSociale as I;
        let e = raid();
        assert!(e.lua.load("return GetRaidTargetIndex('raid2')").eval::<mlua::Value>().unwrap().is_nil());
        e.lua.load("SetRaidTarget('raid2', 8) SetRaidTarget('raid2', 0) SetRaidTarget('raid2', 9)").exec().unwrap();
        assert_eq!(
            std::mem::take(&mut e.state.write().intentions_sociales),
            vec![I::MarqueDeRaid { symbole: 7, guid: 97 }],
            "8 pose le symbole 7 ; 0 sans marque et 9 ne partent pas"
        );
        e.state.write().marques_de_raid.insert(97, 8);
        assert_eq!(e.lua.load("return GetRaidTargetIndex('raid2')").eval::<i32>().unwrap(), 8);
        e.lua.load("SetRaidTarget('raid2', 0)").exec().unwrap();
        assert_eq!(
            std::mem::take(&mut e.state.write().intentions_sociales),
            vec![I::MarqueDeRaid { symbole: 7, guid: 0 }]
        );
    }

    #[test]
    fn le_roster_donne_le_rang_le_sous_groupe_et_le_role_de_chaque_membre() {
        let e = raid();
        assert_eq!(e.lua.load("return GetNumRaidMembers()").eval::<i32>().unwrap(), 3);
        let l = |i: u32| -> String {
            e.lua
                .load(format!("local n, r, g, lv, c, f, _, on, _, role = GetRaidRosterInfo({i}); return table.concat({{n, r, g, lv, c, f, tostring(on), tostring(role)}}, '|')"))
                .eval()
                .unwrap()
        };
        assert_eq!(l(1), "Moi|1|2|80|Mage|MAGE|true|nil");
        assert_eq!(l(2), "Toile|2|1|80|Death Knight|DEATHKNIGHT|true|nil");
        assert_eq!(l(3), "Lutop|0|8|80|Warrior|WARRIOR|false|MAINTANK");
        assert!(e.lua.load("return GetRaidRosterInfo(4)").eval::<mlua::Value>().unwrap().is_nil(), "hors roster : rien");
        assert!(e.lua.load("return IsRaidOfficer()").eval::<bool>().unwrap());
        assert!(!e.lua.load("return IsRaidLeader()").eval::<bool>().unwrap());
    }

    #[test]
    fn un_groupe_de_cinq_n_est_pas_un_raid() {
        let e = raid();
        e.state.write().type_de_groupe = 0;
        assert_eq!(e.lua.load("return GetNumRaidMembers()").eval::<i32>().unwrap(), 0);
        assert!(e.lua.load("return GetRaidRosterInfo(1)").eval::<mlua::Value>().unwrap().is_nil());
        assert!(!e.lua.load("return IsRaidOfficer()").eval::<bool>().unwrap());
        assert!(e.lua.load("return UnitInRaid('player')").eval::<mlua::Value>().unwrap().is_nil());
        assert_eq!(e.lua.load("return GetNumPartyMembers()").eval::<i32>().unwrap(), 2);
    }

    #[test]
    fn les_jetons_raid_et_unit_in_raid_s_accordent() {
        let e = raid();
        assert_eq!(e.lua.load("return UnitName('raid1')").eval::<String>().unwrap(), "Moi");
        assert_eq!(e.lua.load("return UnitName('raid3')").eval::<String>().unwrap(), "Lutop");
        assert!(!e.lua.load("return UnitExists('raid4')").eval::<bool>().unwrap());
        assert!(!e.lua.load("return UnitExists(nil)").eval::<bool>().unwrap(), "TSK-1117 : nil rend faux");
        assert_eq!(e.lua.load("return UnitInRaid('player')").eval::<i32>().unwrap(), 0);
        assert_eq!(e.lua.load("return UnitInRaid('raid3')").eval::<i32>().unwrap(), 2);
    }

    /// TSK-938 : `PromoteToLeader('raid2')` designe le membre par son jeton (le nom partait tel quel :
    /// « raid2 » introuvable, le chef ne changeait pas).
    #[test]
    fn promouvoir_un_jeton_de_raid_vise_son_nom() {
        let e = raid();
        e.lua.load("PromoteToLeader('raid2') PromoteToLeader('Lutop')").exec().unwrap();
        assert_eq!(e.state.read().intentions_sociales, vec![I::ChefDeGroupe("Toile".into()), I::ChefDeGroupe("Lutop".into())]);
    }

    /// TSK-1185 : `UnitIsAFK('player')` suit le drapeau du serveur (bouchon a faux auparavant).
    #[test]
    fn absent_et_occupe_suivent_les_drapeaux_du_joueur() {
        let e = raid();
        assert!(!e.lua.load("return UnitIsAFK('player')").eval::<bool>().unwrap());
        e.state.write().drapeaux_joueur = 0x2;
        assert!(e.lua.load("return UnitIsAFK('player') and not UnitIsDND('player')").eval::<bool>().unwrap());
        e.state.write().drapeaux_joueur = 0x4;
        assert!(e.lua.load("return UnitIsDND('player') and not UnitIsAFK('player')").eval::<bool>().unwrap());
    }

    #[test]
    fn les_gestes_de_raid_notent_une_intention_et_refusent_les_bornes() {
        let e = raid();
        e.lua
            .load("ConvertToRaid() SetRaidSubgroup(3, 2) SetRaidSubgroup(3, 9) SetRaidSubgroup(3, 0) SetRaidSubgroup(7, 1) PromoteToAssistant('raid2') DemoteAssistant('Lutop')")
            .exec()
            .unwrap();
        assert_eq!(
            e.state.read().intentions_sociales,
            vec![
                I::ConvertirEnRaid,
                I::SousGroupe { nom: "Lutop".into(), groupe: 1 },
                I::Assistant { nom: "Toile".into(), actif: true },
                I::Assistant { nom: "Lutop".into(), actif: false },
            ]
        );
        // Hors raid, les gestes de sous-groupe et d'assistant ne partent pas.
        e.state.write().intentions_sociales.clear();
        e.state.write().type_de_groupe = 0;
        e.lua.load("SetRaidSubgroup(3, 2) PromoteToAssistant('Toile')").exec().unwrap();
        assert!(e.state.read().intentions_sociales.is_empty());
    }
}

/// Genre d'instance de la carte courante, au vocabulaire de `IsInInstance`.
fn type_d_instance(s: &crate::state::LuaGameState) -> &'static str {
    match s.instance_courante.as_ref().map(|(_, g)| *g) {
        Some(1) => "party",
        Some(2) => "raid",
        Some(3) => "pvp",
        Some(4) => "arena",
        _ => "none",
    }
}

#[cfg(test)]
mod tsk786_instance_courante {
    use crate::LuaEngine;

    #[test]
    fn le_monde_ouvert_puis_un_donjon_puis_un_raid() {
        let e = LuaEngine::new().unwrap();
        let (dedans, genre): (bool, String) = e.lua.load("return IsInInstance()").eval().unwrap();
        assert!(!dedans && genre == "none");
        e.state.write().instance_courante = Some(("Les Mortemines".into(), 1));
        e.state.write().difficulte_donjon = 1;
        let (nom, genre, diff, nom_diff, max): (String, String, i32, String, i32) =
            e.lua.load("local a,b,c,d,e = GetInstanceInfo() return a,b,c,d,e").eval().unwrap();
        assert_eq!((nom.as_str(), genre.as_str(), diff, nom_diff.as_str(), max), ("Les Mortemines", "party", 2, "Heroique", 5));
        e.state.write().instance_courante = Some(("Naxxramas".into(), 2));
        e.state.write().difficulte_raid = 3;
        let (genre, diff, max): (String, i32, i32) = e.lua.load("local _,b,c,_,e = GetInstanceInfo() return b,c,e").eval().unwrap();
        assert_eq!((genre.as_str(), diff, max), ("raid", 4, 25));
    }
}

#[cfg(test)]
mod popup_de_mort {
    use crate::LuaEngine;

    /// L'OnUpdate du StaticPopup DEATH appelle `IsFalling()` puis `IsOutOfBounds()` a chaque image.
    #[test]
    fn is_falling_suit_l_etat_et_is_out_of_bounds_existe() {
        let e = LuaEngine::new().unwrap();
        let (chute, hors): (bool, bool) = e.lua.load("return IsFalling(), IsOutOfBounds()").eval().unwrap();
        assert!(!chute && !hors);
        e.state.write().en_chute = true;
        assert!(e.lua.load("return IsFalling()").eval::<bool>().unwrap());
    }
}

#[cfg(test)]
mod tsk714_727_reaction_et_drapeaux {
    use crate::state::{FactionData, UnitData};
    use crate::LuaEngine;

    fn cible(e: &LuaEngine, u: UnitData) {
        let mut s = e.state.write();
        s.player = UnitData { guid: 1, name: "Moi".into(), exists: true, ..Default::default() };
        s.target = Some(UnitData { guid: 0xF130_0000_0000_0042, exists: true, ..u });
    }

    fn eval(e: &LuaEngine, code: &str) -> String {
        e.lua.load(code).eval::<String>().unwrap()
    }

    /// TSK-714 : les trois fonctions lisent chacune leur bit des drapeaux dynamiques.
    #[test]
    fn unit_is_tapped_lit_les_drapeaux_dynamiques() {
        let e = LuaEngine::new().unwrap();
        let lire = "return tostring(UnitIsTapped('target')) .. tostring(UnitIsTappedByPlayer('target')) .. tostring(UnitIsTappedByAllThreatList('target'))";
        cible(&e, UnitData::default());
        assert_eq!(eval(&e, lire), "falsefalsefalse");
        cible(&e, UnitData { dynamic_flags: 0x04, ..Default::default() });
        assert_eq!(eval(&e, lire), "truefalsefalse", "tapee par un autre");
        cible(&e, UnitData { dynamic_flags: 0x04 | 0x08, ..Default::default() });
        assert_eq!(eval(&e, lire), "truetruefalse", "tapee par le joueur");
        cible(&e, UnitData { dynamic_flags: 0x04 | 0x80, ..Default::default() });
        assert_eq!(eval(&e, lire), "truefalsetrue");
        assert_eq!(eval(&e, "return tostring(UnitIsTapped('focus')) .. tostring(UnitIsTapped(nil))"), "falsefalse");
        // Le test du cadre de cible (`TargetFrame_CheckFaction`) : tapee par un autre et pas par la liste.
        cible(&e, UnitData { dynamic_flags: 0x04, ..Default::default() });
        assert_eq!(
            eval(&e, "return tostring(UnitIsTapped('target') and not UnitIsTappedByPlayer('target') and not UnitIsTappedByAllThreatList('target'))"),
            "true"
        );
    }

    /// TSK-727 : reaction du gabarit (2/4/5), reputation du joueur (rang, guerre), repli sur `can_attack`.
    #[test]
    fn unit_reaction_rend_la_vraie_reaction() {
        let e = LuaEngine::new().unwrap();
        let lire = "return tostring(UnitReaction('player', 'target')) .. '|' .. tostring(UnitReaction('target', 'player'))";
        cible(&e, UnitData { reaction: 4, ..Default::default() });
        assert_eq!(eval(&e, lire), "4|4", "neutre");
        cible(&e, UnitData { reaction: 2, can_attack: true, ..Default::default() });
        assert_eq!(eval(&e, lire), "2|2", "hostile");
        cible(&e, UnitData { reaction: 0, can_attack: true, ..Default::default() });
        assert_eq!(eval(&e, lire), "2|2", "sans reaction connue : repli sur can_attack");
        cible(&e, UnitData { reaction: 0, ..Default::default() });
        assert_eq!(eval(&e, lire), "5|5");
        // Reputation : Hurlevent (72) revere -> 7 ; en guerre -> 2.
        cible(&e, UnitData { reaction: 5, faction_id: 72, ..Default::default() });
        e.state.write().factions = vec![FactionData { faction_id: 72, standing_id: 7, has_rep: true, ..Default::default() }];
        assert_eq!(eval(&e, lire), "7|7", "rang de reputation");
        e.state.write().factions[0].at_war = true;
        assert_eq!(eval(&e, lire), "2|2", "en guerre");
        assert_eq!(eval(&e, "return tostring(UnitReaction('player', 'player'))"), "5");
        assert_eq!(eval(&e, "return tostring(UnitReaction('player', 'focus'))"), "nil");
    }

    /// TSK-779 / TSK-789 : `FollowUnit` depose la demande (GUID, nom) pour l'hote : cible par defaut
    /// (`/follow` sans argument), jeton d'unite, nom d'un membre du groupe ; rien pour l'inconnu.
    #[test]
    fn follow_unit_depose_la_demande_de_suivi() {
        let e = LuaEngine::new().unwrap();
        cible(&e, UnitData { name: "Loup".into(), ..Default::default() });
        e.state.write().groupe = vec![UnitData { guid: 7, name: "Bob".into(), exists: true, ..Default::default() }];
        let prendre = |code: &str| {
            e.lua.load(code).exec().unwrap();
            e.state.write().suivi_demande.take()
        };
        assert_eq!(prendre("FollowUnit('')"), Some((0xF130_0000_0000_0042, "Loup".into())), "vide : la cible");
        assert_eq!(prendre("FollowUnit()"), Some((0xF130_0000_0000_0042, "Loup".into())));
        assert_eq!(prendre("FollowUnit('party1')"), Some((7, "Bob".into())));
        assert_eq!(prendre("FollowUnit('bob')"), Some((7, "Bob".into())), "par le nom");
        assert_eq!(prendre("FollowUnit('Personne')"), None);
        // Le chemin du FrameXML : `SlashCmdList["FOLLOW"]` appelle `FollowUnit(msg)`.
        assert_eq!(prendre("local f = function(msg) FollowUnit(msg) end f(' Bob ')"), Some((7, "Bob".into())));
    }

    /// TSK-727 : `UnitIsCharmed` suit `UNIT_FIELD_CHARMEDBY` (champ `charme` pose par l'hote).
    #[test]
    fn unit_is_charmed_suit_le_serveur() {
        let e = LuaEngine::new().unwrap();
        cible(&e, UnitData::default());
        assert_eq!(eval(&e, "return tostring(UnitIsCharmed('target')) .. tostring(UnitIsCharmed('player'))"), "falsefalse");
        cible(&e, UnitData { charme: true, ..Default::default() });
        e.state.write().player.charme = true;
        assert_eq!(eval(&e, "return tostring(UnitIsCharmed('target')) .. tostring(UnitIsCharmed('player'))"), "truetrue");
    }
}

#[cfg(test)]
mod tsk619_les_six_conversions {
    use crate::conversions::{TablesDeConversion, CLASSES, NIVEAUX};
    use crate::state::CombatRatingRatios;
    use crate::LuaEngine;
    use std::sync::Arc;

    fn eval(e: &LuaEngine, code: &str) -> f64 {
        e.lua.load(code).eval::<f64>().unwrap()
    }

    /// Un voleur de niveau 80 : 100 d'agilite, 200 d'intelligence, cotes de defense et de penetration.
    fn moteur() -> LuaEngine {
        let e = LuaEngine::new().unwrap();
        {
            let mut s = e.state.write();
            s.player.class_id = 4;
            s.player.level = 80;
            s.player_sheet.stats = [50, 100, 80, 200, 40];
            // Ratios temoins : 10 pour toutes les cotes a tous les niveaux.
            s.combat_rating_ratios = Some(Arc::new(
                CombatRatingRatios::depuis_valeurs(vec![10.0; CombatRatingRatios::COTES * CombatRatingRatios::NIVEAUX]).unwrap(),
            ));
            s.player_sheet.combat_ratings[1] = 50; // defense : 5 points
            s.player_sheet.combat_ratings[24] = 70; // penetration d'armure : 7 %
            s.player_sheet.defense = Some((400, 3));
            s.player_sheet.shield_block = 321;
            s.player_sheet.spell_penetration = 35;
            let mut t = TablesDeConversion {
                crit_melee: vec![0.0001; CLASSES * NIVEAUX],
                crit_melee_base: vec![0.02; CLASSES],
                crit_sort: vec![0.00005; CLASSES * NIVEAUX],
                crit_sort_base: vec![0.01; CLASSES],
                ..Default::default()
            };
            // Voleur, penetration d'armure (cote 25) : multiplicateur 1,5.
            t.scalaires.insert(3 * 32 + 25, 1.5);
            s.tables_de_conversion = Some(Arc::new(t));
        }
        e
    }

    #[test]
    fn critique_de_l_agilite_et_de_l_intelligence() {
        let e = moteur();
        // (0,02 + 100 x 0,0001) x 100 = 3 % ; (0,01 + 200 x 0,00005) x 100 = 2 %.
        assert!((eval(&e, "return GetCritChanceFromAgility('player')") - 3.0).abs() < 1e-4);
        assert!((eval(&e, "return GetSpellCritChanceFromIntellect('player')") - 2.0).abs() < 1e-4);
        assert_eq!(eval(&e, "return GetCritChanceFromAgility('pet')"), 0.0);
        e.state.write().tables_de_conversion = None;
        assert_eq!(eval(&e, "return GetCritChanceFromAgility('player')"), 0.0, "sans table : zero, pas un chiffre invente");
    }

    #[test]
    fn defense_penetration_blocage_et_puissance() {
        let e = moteur();
        // Defense : 400 + (3 + 50 / 10) = 408 ; 408 - 400 = 8 points au-dela, x 0,04 = 0,32 %.
        assert_eq!(e.lua.load("local b, m = UnitDefense('player') return b * 1000 + m").eval::<i64>().unwrap(), 400_008);
        assert!((eval(&e, "return GetDodgeBlockParryChanceFromDefense()") - 0.32).abs() < 1e-6);
        // 70 / 10 x 1,5 (multiplicateur de classe).
        assert!((eval(&e, "return GetArmorPenetration()") - 10.5).abs() < 1e-4);
        assert!((eval(&e, "return GetCombatRatingBonus(25)") - 10.5).abs() < 1e-4);
        assert_eq!(eval(&e, "return GetShieldBlock()"), 321.0);
        assert_eq!(eval(&e, "return GetSpellPenetration()"), 35.0);
        // Voleur : (100 - 10) x 1 d'agilite.
        assert_eq!(eval(&e, "return GetAttackPowerForStat(2, 100)"), 90.0);
        // Druide en felin : l'agilite compte entiere ; hors forme, rien.
        e.state.write().player.class_id = 11;
        assert_eq!(eval(&e, "return GetAttackPowerForStat(2, 100)"), 0.0);
        e.state.write().contexte_de_cout.forme = 1;
        assert_eq!(eval(&e, "return GetAttackPowerForStat(2, 100)"), 100.0);
    }

    /// TSK-839 : `UnitDamage` rend les bonus physiques et le multiplicateur du serveur.
    #[test]
    fn tsk839_unit_damage_rend_bonus_et_multiplicateur() {
        let e = moteur();
        let lire = |e: &LuaEngine| e.lua.load("local _,_,_,_,p,n,pct = UnitDamage('player') return {p, n, pct}").eval::<Vec<f64>>().unwrap();
        assert_eq!(lire(&e), vec![0.0, 0.0, 1.0], "rien recu : multiplicateur 1");
        {
            let mut s = e.state.write();
            s.player_sheet.spell_damage_done[0] = 12;
            s.player_sheet.damage_done_neg[0] = -4;
            s.player_sheet.damage_done_pct[0] = 1.1;
        }
        let v = lire(&e);
        assert_eq!((v[0], v[1]), (12.0, -4.0));
        assert!((v[2] - 1.1).abs() < 1e-6);
        let pct: f64 = e.lua.load("local _,_,_,_,_,pct = UnitRangedDamage('player') return pct").eval().unwrap();
        assert!((pct - 1.1).abs() < 1e-6);
    }
}

#[cfg(test)]
mod tsk1422_portrait_3d {
    use crate::state::UnitData;
    use crate::LuaEngine;

    /// Une creature ciblee : la texture du portrait pointe vers l'image 3D du jeton, plein cadre, et l'hote sait
    /// quelle unite y rendre. Un joueur cible : cercle de classe, et plus de rendu 3D pour ce jeton.
    #[test]
    fn une_creature_recoit_un_portrait_3d_un_joueur_le_cercle_de_classe() {
        let e = LuaEngine::new().unwrap();
        let loup = 0xF130_0000_0000_0123u64;
        e.state.write().target = Some(UnitData { guid: loup, exists: true, class_id: 1, ..Default::default() });
        e.lua.load("P = UIParent:CreateTexture('Portrait') SetPortraitTexture(P, 'target')").exec().unwrap();
        let (chemin, l, r, t, b): (String, f32, f32, f32, f32) =
            e.lua.load("local l, r, t, b = 0, 1, 0, 1 if P.GetTexCoord then l, r, t, b = P:GetTexCoord() end return P:GetTexture(), l, r, t, b").eval().unwrap();
        assert_eq!(chemin, "Interface\\Quest3D\\Portrait3D\\target");
        assert_eq!((l, r, t, b), (0.0, 1.0, 0.0, 1.0), "plein cadre, pas une case de l'atlas des classes");
        assert_eq!(e.state.read().portraits_3d.get("target"), Some(&loup));

        e.state.write().target = Some(UnitData { guid: 0x0000_0000_0000_0042, exists: true, class_id: 8, ..Default::default() });
        e.lua.load("SetPortraitTexture(P, 'target')").exec().unwrap();
        let chemin: String = e.lua.load("return P:GetTexture()").eval().unwrap();
        assert_eq!(chemin, "Interface\\TargetingFrame\\UI-Classes-Circles");
        assert!(!e.state.read().portraits_3d.contains_key("target"));
    }
}
