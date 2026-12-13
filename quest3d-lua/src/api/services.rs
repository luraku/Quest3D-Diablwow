//! TSK-955 -- services du personnage : macros (`Blizzard_MacroUI`), gestionnaire d'equipement
//! (`PaperDollFrame` / `EquipmentManager.lua`), sertissage (`Blizzard_ItemSocketingUI`), barbier
//! (`Blizzard_BarberShopUI`), avis de courrier (minicarte), posture, heaume, cape, fourreau,
//! reparation et drapeau JcJ. Les ordres partent par `intentions_service` ; l'hote les traduit.

use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::state::{GemmePosee, IntentionService, JeuDEquipementLua, LuaGameState, MacroLua, SertissageLua};

/// Macros de compte 1..=36, de personnage 37..=54 (`MAX_ACCOUNT_MACROS`, `MAX_CHARACTER_MACROS`).
pub const MAX_MACROS_DE_COMPTE: usize = 36;
pub const MAX_MACROS_DE_PERSONNAGE: usize = 18;

/// Icones proposees par `GetMacroIconInfo` : une selection du client (le vrai en a plus de 700).
const ICONES_DE_MACRO: &[&str] = &[
    "INV_Misc_QuestionMark", "Ability_Warrior_Charge", "Ability_Rogue_Sprint", "Spell_Holy_HolyBolt", "Spell_Fire_FlameBolt",
    "Spell_Frost_FrostBolt02", "Spell_Nature_Lightning", "Spell_Shadow_ShadowBolt", "Ability_Hunter_AimedShot", "Ability_Druid_CatForm",
    "INV_Sword_27", "INV_Shield_04", "INV_Potion_54", "INV_Misc_Food_15", "INV_Drink_07", "INV_Misc_Bag_08", "INV_Misc_Gem_01",
    "INV_Misc_Key_03", "INV_Misc_Map_01", "INV_Misc_Note_01", "INV_Misc_Coin_01", "INV_Misc_Bone_01", "Ability_Mount_Dreadsteed",
    "Spell_Nature_Swiftness", "Spell_Holy_Renew", "Spell_Shadow_DeathCoil", "Ability_Warrior_BattleShout", "Ability_Rogue_Ambush",
    "Spell_Magic_PolymorphChicken", "Spell_Nature_Regenerate", "INV_Misc_Head_Dragon_01", "Trade_Engineering", "Trade_Alchemy",
    "Trade_BlackSmithing", "Trade_Tailoring", "Trade_Mining", "Trade_Herbalism", "Trade_Fishing", "INV_Misc_Toy_10", "INV_Hammer_20",
];

/// Couleur d'une chasse, telle que `GetSocketTypes` la nomme.
fn nom_de_chasse(couleur: u32) -> &'static str {
    match couleur {
        1 => "Meta",
        2 => "Red",
        4 => "Yellow",
        8 => "Blue",
        14 => "Prismatic",
        _ => "",
    }
}

fn chemin_d_icone(nom: &str) -> String {
    if nom.contains('\\') || nom.contains('/') {
        nom.to_string()
    } else {
        format!("Interface\\Icons\\{nom}")
    }
}

/// Indice Lua d'une macro (1..=54) -> (liste de compte ?, indice 0-based).
fn place_de_macro(index: usize) -> (bool, usize) {
    if index > MAX_MACROS_DE_COMPTE {
        (false, index - MAX_MACROS_DE_COMPTE - 1)
    } else {
        (true, index.saturating_sub(1))
    }
}

fn macro_a(s: &LuaGameState, index: usize) -> Option<&MacroLua> {
    let (compte, i) = place_de_macro(index);
    if compte { s.macros_de_compte.get(i) } else { s.macros_de_personnage.get(i) }
}

fn indice_de_macro(s: &LuaGameState, nom: &str) -> Option<usize> {
    s.macros_de_compte
        .iter()
        .position(|m| m.nom.eq_ignore_ascii_case(nom))
        .map(|i| i + 1)
        .or_else(|| s.macros_de_personnage.iter().position(|m| m.nom.eq_ignore_ascii_case(nom)).map(|i| i + MAX_MACROS_DE_COMPTE + 1))
}

/// Le texte « macros-cache.txt » du client : `MACRO <n> "<nom>" <icone>`, le corps, `END`.
pub fn texte_des_macros(macros: &[MacroLua]) -> String {
    let mut t = String::new();
    for (i, m) in macros.iter().enumerate() {
        t.push_str(&format!("MACRO {} \"{}\" {}\n{}\nEND\n", i + 1, m.nom.replace('"', "'"), m.icone, m.corps.trim_end()));
    }
    t
}

pub fn macros_du_texte(texte: &str) -> Vec<MacroLua> {
    let mut macros = Vec::new();
    let mut courante: Option<MacroLua> = None;
    for ligne in texte.lines() {
        if let Some(reste) = ligne.strip_prefix("MACRO ") {
            let mut m = MacroLua::default();
            if let (Some(debut), Some(fin)) = (reste.find('"'), reste.rfind('"')) {
                if fin > debut {
                    m.nom = reste[debut + 1..fin].to_string();
                    m.icone = reste[fin + 1..].trim().to_string();
                }
            }
            if m.icone.is_empty() {
                m.icone = "INV_Misc_QuestionMark".to_string();
            }
            courante = Some(m);
        } else if ligne == "END" {
            if let Some(m) = courante.take() {
                macros.push(m);
            }
        } else if let Some(m) = courante.as_mut() {
            if !m.corps.is_empty() {
                m.corps.push('\n');
            }
            m.corps.push_str(ligne);
        }
    }
    macros
}

fn jeu_par_nom<'a>(s: &'a LuaGameState, nom: &str) -> Option<&'a JeuDEquipementLua> {
    s.jeux_d_equipement.iter().find(|j| j.nom.eq_ignore_ascii_case(nom))
}

/// name, icon, lessIndex, numItems, numEquipped, numInventory, numMissing, numIgnored.
fn infos_de_jeu(lua: &Lua, s: &LuaGameState, jeu: &JeuDEquipementLua, avec_nom: bool) -> LuaResult<LuaMultiValue> {
    let mut v = Vec::new();
    if avec_nom {
        v.push(LuaValue::String(lua.create_string(&jeu.nom)?));
    }
    v.push(LuaValue::String(lua.create_string(chemin_d_icone(&jeu.icone))?));
    let objets = jeu.objets.iter().filter(|g| **g > 1).count();
    let equipes = jeu.objets.iter().enumerate().filter(|(i, g)| **g > 1 && s.guids_equipes[*i] == **g).count();
    let en_sac = jeu.objets.iter().filter(|g| **g > 1 && s.guids_de_sac.values().any(|v| v == *g)).count();
    let ignores = jeu.objets.iter().filter(|g| **g == 1).count();
    for n in [jeu.index as mlua::Integer, objets as mlua::Integer, equipes as mlua::Integer, en_sac as mlua::Integer, (objets - equipes - en_sac) as mlua::Integer, ignores as mlua::Integer] {
        v.push(LuaValue::Integer(n));
    }
    Ok(LuaMultiValue::from_vec(v))
}

/// Les gemmes d'un objet : (nom, icone) par chasse, d'apres ses enchantements et les tables de gemmes.
fn gemmes_de(s: &LuaGameState, guid: u64) -> [Option<(String, String)>; 3] {
    let mut r: [Option<(String, String)>; 3] = Default::default();
    let Some(enchants) = s.gemmes_par_guid.get(&guid) else { return r };
    for (i, e) in enchants.iter().enumerate() {
        if *e == 0 {
            continue;
        }
        if let Some((gemme, nom)) = s.enchantements_de_gemme.get(e) {
            let icone = s.item_templates.get(gemme).map(|t| t.icon.clone()).unwrap_or_else(|| chemin_d_icone("INV_Misc_Gem_01"));
            r[i] = Some((nom.clone(), icone));
        } else {
            r[i] = Some((format!("Enchantment {e}"), chemin_d_icone("INV_Misc_Gem_01")));
        }
    }
    r
}

fn ouvrir_le_sertissage(s: &mut LuaGameState, sac: u32, case: u32, guid: u64, objet: &crate::state::ItemData) -> bool {
    let Some(modele) = s.item_templates.get(&objet.id) else { return false };
    if modele.socket_colors.iter().all(|c| *c == 0) {
        return false;
    }
    s.sertissage = Some(SertissageLua {
        sac,
        case,
        guid,
        entree: objet.id,
        nom: objet.name.clone(),
        icone: objet.icon.clone(),
        qualite: objet.quality,
        chasses: modele.socket_colors,
        gemmes_actuelles: gemmes_de(s, guid),
        nouvelles_gemmes: Default::default(),
    });
    true
}

/// Cout du barbier : base du niveau x somme des couts relatifs des styles changes (AzerothCore `GetBarberShopCost`).
fn cout_du_barbier(s: &LuaGameState) -> u32 {
    let b = &s.barbier;
    let mut facteur = 0.0f32;
    for (genre, i) in [(0u32, 0usize), (2, 2), (3, 3)] {
        if b.choix[i] != b.actuel[i] {
            let cout = s.styles_de_barbier.iter().find(|st| st.genre == genre && st.donnee == b.choix[i]).map(|st| st.cout).unwrap_or(1.0);
            facteur += cout;
        }
    }
    if b.choix[1] != b.actuel[1] && b.choix[0] == b.actuel[0] {
        facteur += 0.5;
    }
    (b.cout_de_base as f32 * facteur) as u32
}

/// Les valeurs possibles d'un selecteur (1 coiffure, 2 couleur, 3 pilosite, 4 peau) pour la race et le sexe du joueur.
fn valeurs_du_selecteur(s: &LuaGameState, id: u32) -> Vec<(u32, String)> {
    let race = u32::from(s.player.race_id);
    let sexe = u32::from(s.player_sheet.gender == 3);
    let genre = match id {
        1 => 0,
        3 => 2,
        4 => 3,
        _ => return (0..10).map(|c| (c, String::new())).collect(),
    };
    let mut v: Vec<(u32, String)> = s
        .styles_de_barbier
        .iter()
        .filter(|st| st.genre == genre && st.race == race && st.sexe == sexe)
        .map(|st| (st.donnee, st.nom.clone()))
        .collect();
    v.sort_by_key(|(d, _)| *d);
    v.dedup_by_key(|(d, _)| *d);
    if v.is_empty() {
        v = (0..10).map(|c| (c, String::new())).collect();
    }
    v
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let globals = lua.globals();

    // ------------------------------------------------------------------ macros
    let st = state.clone();
    globals.set("GetNumMacros", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok((s.macros_de_compte.len(), s.macros_de_personnage.len()))
    })?)?;
    let st = state.clone();
    globals.set("GetMacroInfo", lua.create_function(move |lua, index: LuaValue| {
        let s = st.read();
        let i = match &index {
            LuaValue::Integer(n) => *n as usize,
            LuaValue::Number(n) => *n as usize,
            LuaValue::String(nom) => indice_de_macro(&s, &nom.to_string_lossy()).unwrap_or(0),
            _ => 0,
        };
        match macro_a(&s, i) {
            Some(m) => Ok(LuaMultiValue::from_vec(vec![
                LuaValue::String(lua.create_string(&m.nom)?),
                LuaValue::String(lua.create_string(chemin_d_icone(&m.icone))?),
                LuaValue::String(lua.create_string(&m.corps)?),
                LuaValue::Boolean(!place_de_macro(i).0),
            ])),
            None => Ok(LuaMultiValue::new()),
        }
    })?)?;
    let st = state.clone();
    globals.set("GetMacroBody", lua.create_function(move |_, index: usize| Ok(macro_a(&st.read(), index).map(|m| m.corps.clone())))?)?;
    let st = state.clone();
    globals.set("GetMacroIndexByName", lua.create_function(move |_, nom: String| Ok(indice_de_macro(&st.read(), &nom).unwrap_or(0)))?)?;
    globals.set("GetNumMacroIcons", lua.create_function(|_, ()| Ok(ICONES_DE_MACRO.len()))?)?;
    globals.set("GetMacroIconInfo", lua.create_function(|_, index: usize| Ok(index.checked_sub(1).and_then(|i| ICONES_DE_MACRO.get(i)).map(|n| chemin_d_icone(n))))?)?;
    globals.set("GetNumMacroItemIcons", lua.create_function(|_, ()| Ok(0))?)?;
    globals.set("GetMacroItemIconInfo", lua.create_function(|_, _: usize| Ok(LuaValue::Nil))?)?;
    // CreateMacro(name, iconIndex ou texture, body, perCharacter) -> index
    let st = state.clone();
    globals.set("CreateMacro", lua.create_function(move |_, (nom, icone, corps, perso): (String, LuaValue, Option<String>, Option<LuaValue>)| {
        let mut s = st.write();
        let perso = matches!(perso, Some(LuaValue::Boolean(true)) | Some(LuaValue::Integer(1)));
        let m = MacroLua { nom, icone: icone_de(&icone), corps: corps.unwrap_or_default() };
        let index = if perso {
            if s.macros_de_personnage.len() >= MAX_MACROS_DE_PERSONNAGE {
                return Ok(0);
            }
            s.macros_de_personnage.push(m);
            MAX_MACROS_DE_COMPTE + s.macros_de_personnage.len()
        } else {
            if s.macros_de_compte.len() >= MAX_MACROS_DE_COMPTE {
                return Ok(0);
            }
            s.macros_de_compte.push(m);
            s.macros_de_compte.len()
        };
        s.intentions_service.push(IntentionService::EnregistrerMacros);
        Ok(index)
    })?)?;
    // EditMacro(index, name, iconIndex ou texture, body) -> index ; nil garde la valeur.
    let st = state.clone();
    globals.set("EditMacro", lua.create_function(move |_, (index, nom, icone, corps): (LuaValue, Option<String>, Option<LuaValue>, Option<String>)| {
        let mut s = st.write();
        let i = match &index {
            LuaValue::String(n) => indice_de_macro(&s, &n.to_string_lossy()).unwrap_or(0),
            LuaValue::Integer(n) => *n as usize,
            LuaValue::Number(n) => *n as usize,
            _ => 0,
        };
        let (compte, k) = place_de_macro(i);
        let liste = if compte { &mut s.macros_de_compte } else { &mut s.macros_de_personnage };
        let Some(m) = liste.get_mut(k) else { return Ok(0) };
        if let Some(n) = nom.filter(|n| !n.is_empty()) {
            m.nom = n;
        }
        if let Some(ic) = icone.filter(|v| !matches!(v, LuaValue::Nil)) {
            m.icone = icone_de(&ic);
        }
        if let Some(c) = corps {
            m.corps = c;
        }
        s.intentions_service.push(IntentionService::EnregistrerMacros);
        Ok(i)
    })?)?;
    let st = state.clone();
    globals.set("DeleteMacro", lua.create_function(move |_, index: LuaValue| {
        let mut s = st.write();
        let i = match &index {
            LuaValue::String(n) => indice_de_macro(&s, &n.to_string_lossy()).unwrap_or(0),
            LuaValue::Integer(n) => *n as usize,
            LuaValue::Number(n) => *n as usize,
            _ => 0,
        };
        let (compte, k) = place_de_macro(i);
        let liste = if compte { &mut s.macros_de_compte } else { &mut s.macros_de_personnage };
        if k < liste.len() {
            liste.remove(k);
            s.intentions_service.push(IntentionService::EnregistrerMacros);
        }
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("SaveMacros", lua.create_function(move |_, ()| {
        st.write().intentions_service.push(IntentionService::EnregistrerMacros);
        Ok(())
    })?)?;
    // RunMacroText(texte) : chaque ligne passe par la boite de discussion (`ChatEdit_SendText`,
    // qui comprend les commandes « / ») ; RunMacro(index) joue le corps de la macro.
    globals.set("RunMacroText", lua.create_function(|lua, texte: String| {
        for ligne in texte.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let code = format!(
                "local eb = DEFAULT_CHAT_FRAME and DEFAULT_CHAT_FRAME.editBox if eb and ChatEdit_SendText then eb:SetText({}) ChatEdit_SendText(eb, 0) end",
                crate::framexml::chaine_lua(ligne)
            );
            if let Err(e) = lua.load(&code).exec() {
                log::warn!("[macros] ligne {ligne:?} : {e}");
            }
        }
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("RunMacro", lua.create_function(move |lua, index: LuaValue| {
        let corps = {
            let s = st.read();
            let i = match &index {
                LuaValue::String(n) => indice_de_macro(&s, &n.to_string_lossy()).unwrap_or(0),
                LuaValue::Integer(n) => *n as usize,
                LuaValue::Number(n) => *n as usize,
                _ => 0,
            };
            macro_a(&s, i).map(|m| m.corps.clone())
        };
        if let Some(corps) = corps {
            lua.globals().get::<LuaFunction>("RunMacroText")?.call::<()>(corps)?;
        }
        Ok(())
    })?)?;

    // ------------------------------------------------------- jeux d'equipement
    globals.set("CanUseEquipmentSets", lua.create_function(|_, ()| Ok(true))?)?;
    let st = state.clone();
    globals.set("GetNumEquipmentSets", lua.create_function(move |_, ()| Ok(st.read().jeux_d_equipement.len()))?)?;
    let st = state.clone();
    globals.set("GetEquipmentSetInfo", lua.create_function(move |lua, index: usize| {
        let s = st.read();
        match index.checked_sub(1).and_then(|i| s.jeux_d_equipement.get(i)) {
            Some(j) => infos_de_jeu(lua, &s, j, true),
            None => Ok(LuaMultiValue::new()),
        }
    })?)?;
    let st = state.clone();
    globals.set("GetEquipmentSetInfoByName", lua.create_function(move |lua, nom: String| {
        let s = st.read();
        match jeu_par_nom(&s, &nom) {
            Some(j) => infos_de_jeu(lua, &s, j, false),
            None => Ok(LuaMultiValue::new()),
        }
    })?)?;
    // GetEquipmentSetItemIDs(name) -> { [slot] = itemID } (0 vide, 1 ignore).
    let st = state.clone();
    globals.set("GetEquipmentSetItemIDs", lua.create_function(move |lua, nom: String| {
        let s = st.read();
        let Some(j) = jeu_par_nom(&s, &nom) else { return Ok(LuaValue::Nil) };
        let t = lua.create_table()?;
        for i in 0..19 {
            let v = match j.objets[i] {
                0 => 0,
                1 => 1,
                _ => j.entrees[i].max(1),
            };
            t.set(i + 1, v)?;
        }
        Ok(LuaValue::Table(t))
    })?)?;
    // GetEquipmentSetLocations(name) -> { [slot] = location } : 0 vide, 1 ignore, sinon un
    // encodage « equipe » (0x00100000 + emplacement) ou « en sac » (0x00200000 + sac*256 + case).
    let st = state.clone();
    globals.set("GetEquipmentSetLocations", lua.create_function(move |lua, nom: String| {
        let s = st.read();
        let Some(j) = jeu_par_nom(&s, &nom) else { return Ok(LuaValue::Nil) };
        let t = lua.create_table()?;
        for i in 0..19 {
            let guid = j.objets[i];
            let v: u32 = if guid <= 1 {
                guid as u32
            } else if s.guids_equipes[i] == guid {
                0x0010_0000 | (i as u32 + 1)
            } else if let Some(((sac, case), _)) = s.guids_de_sac.iter().find(|(_, g)| **g == guid) {
                0x0020_0000 | (sac << 8) | case
            } else {
                0
            };
            t.set(i + 1, v)?;
        }
        Ok(LuaValue::Table(t))
    })?)?;
    // SaveEquipmentSet(name, icon) : l'equipement porte, emplacements ignores a 1.
    let st = state.clone();
    globals.set("SaveEquipmentSet", lua.create_function(move |_, (nom, icone): (String, Option<LuaValue>)| {
        let mut s = st.write();
        let existant = jeu_par_nom(&s, &nom).cloned();
        let mut objets = [0u64; 19];
        for i in 0..19 {
            objets[i] = if s.emplacements_ignores[i] { 1 } else { s.guids_equipes[i] };
        }
        let index = existant.as_ref().map(|j| j.index).unwrap_or_else(|| (0..10).find(|i| !s.jeux_d_equipement.iter().any(|j| j.index == *i)).unwrap_or(0));
        let jeu = JeuDEquipementLua {
            guid: existant.as_ref().map(|j| j.guid).unwrap_or(0),
            index,
            nom,
            icone: icone.as_ref().map(icone_de).filter(|i| !i.is_empty()).or_else(|| existant.as_ref().map(|j| j.icone.clone())).unwrap_or_else(|| "INV_Misc_QuestionMark".to_string()),
            objets,
            entrees: [0; 19],
        };
        s.intentions_service.push(IntentionService::EnregistrerJeu(jeu));
        s.emplacements_ignores = [false; 19];
        Ok(())
    })?)?;
    // ModifyEquipmentSet(oldName, newName, icon) / RenameEquipmentSet : memes objets, autre nom ou icone.
    for (nom_lua, avec_icone) in [("ModifyEquipmentSet", true), ("RenameEquipmentSet", false)] {
        let st = state.clone();
        globals.set(nom_lua, lua.create_function(move |_, (ancien, nouveau, icone): (String, String, Option<LuaValue>)| {
            let mut s = st.write();
            let Some(mut jeu) = jeu_par_nom(&s, &ancien).cloned() else { return Ok(()) };
            jeu.nom = nouveau;
            if avec_icone {
                if let Some(i) = icone.as_ref().map(icone_de).filter(|i| !i.is_empty()) {
                    jeu.icone = i;
                }
            }
            s.intentions_service.push(IntentionService::EnregistrerJeu(jeu));
            Ok(())
        })?)?;
    }
    let st = state.clone();
    globals.set("DeleteEquipmentSet", lua.create_function(move |_, nom: String| {
        let mut s = st.write();
        if let Some(guid) = jeu_par_nom(&s, &nom).map(|j| j.guid) {
            s.intentions_service.push(IntentionService::SupprimerJeu(guid));
        }
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("UseEquipmentSet", lua.create_function(move |_, nom: String| {
        let mut s = st.write();
        if let Some(jeu) = jeu_par_nom(&s, &nom).cloned() {
            s.intentions_service.push(IntentionService::UtiliserJeu(jeu));
        }
        Ok(())
    })?)?;
    globals.set("EquipmentSetContainsLockedItems", lua.create_function(|_, _: String| Ok(false))?)?;
    globals.set("PickupEquipmentSet", lua.create_function(|_, _: LuaMultiValue| Ok(()))?)?;
    let st = state.clone();
    globals.set("EquipmentManagerIgnoreSlotForSave", lua.create_function(move |_, slot: usize| {
        if let Some(i) = slot.checked_sub(1).filter(|i| *i < 19) {
            st.write().emplacements_ignores[i] = true;
        }
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("EquipmentManagerUnignoreSlotForSave", lua.create_function(move |_, slot: usize| {
        if let Some(i) = slot.checked_sub(1).filter(|i| *i < 19) {
            st.write().emplacements_ignores[i] = false;
        }
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("EquipmentManagerClearIgnoredSlotsForSave", lua.create_function(move |_, ()| {
        st.write().emplacements_ignores = [false; 19];
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("EquipmentManagerIsSlotIgnoredForSave", lua.create_function(move |_, slot: usize| {
        Ok(slot.checked_sub(1).filter(|i| *i < 19).is_some_and(|i| st.read().emplacements_ignores[i]))
    })?)?;

    // ------------------------------------------------------------- sertissage
    let st = state.clone();
    globals.set("SocketInventoryItem", lua.create_function(move |_, slot: usize| {
        let mut s = st.write();
        let Some(i) = slot.checked_sub(1).filter(|i| *i < 19) else { return Ok(false) };
        let Some(objet) = s.equipment[i].clone() else { return Ok(false) };
        let guid = s.guids_equipes[i];
        Ok(ouvrir_le_sertissage(&mut s, 0, slot as u32, guid, &objet))
    })?)?;
    let st = state.clone();
    globals.set("SocketContainerItem", lua.create_function(move |_, (sac, case): (i32, usize)| {
        let mut s = st.write();
        let cle = crate::state::cle_de_sac(sac);
        let Some(objet) = s.bags.get(&cle).and_then(|b| case.checked_sub(1).and_then(|i| b.get(i))).cloned().flatten() else { return Ok(false) };
        let guid = s.guids_de_sac.get(&(cle, case as u32)).copied().unwrap_or(0);
        Ok(ouvrir_le_sertissage(&mut s, cle, case as u32, guid, &objet))
    })?)?;
    let st = state.clone();
    globals.set("GetSocketItemInfo", lua.create_function(move |lua, ()| {
        let s = st.read();
        match s.sertissage.as_ref() {
            Some(o) => Ok(LuaMultiValue::from_vec(vec![
                LuaValue::String(lua.create_string(&o.nom)?),
                LuaValue::String(lua.create_string(&o.icone)?),
                LuaValue::Integer((o.qualite) as mlua::Integer),
            ])),
            None => Ok(LuaMultiValue::new()),
        }
    })?)?;
    let st = state.clone();
    globals.set("GetNumSockets", lua.create_function(move |_, ()| Ok(st.read().sertissage.as_ref().map(|o| o.chasses.iter().filter(|c| **c != 0).count()).unwrap_or(0)))?)?;
    let st = state.clone();
    globals.set("GetSocketTypes", lua.create_function(move |_, i: usize| {
        Ok(st.read().sertissage.as_ref().and_then(|o| i.checked_sub(1).and_then(|k| o.chasses.get(k)).copied()).map(nom_de_chasse).filter(|n| !n.is_empty()))
    })?)?;
    let st = state.clone();
    globals.set("GetExistingSocketInfo", lua.create_function(move |lua, i: usize| {
        let s = st.read();
        let Some(o) = s.sertissage.as_ref() else { return Ok(LuaMultiValue::new()) };
        match i.checked_sub(1).and_then(|k| o.gemmes_actuelles.get(k)).and_then(|g| g.as_ref()) {
            Some((nom, icone)) => Ok(LuaMultiValue::from_vec(vec![
                LuaValue::String(lua.create_string(nom)?),
                LuaValue::String(lua.create_string(icone)?),
                LuaValue::Boolean(true),
            ])),
            None => Ok(LuaMultiValue::new()),
        }
    })?)?;
    let st = state.clone();
    globals.set("GetNewSocketInfo", lua.create_function(move |lua, i: usize| {
        let s = st.read();
        let Some(o) = s.sertissage.as_ref() else { return Ok(LuaMultiValue::new()) };
        let Some(k) = i.checked_sub(1).filter(|k| *k < 3) else { return Ok(LuaMultiValue::new()) };
        match o.nouvelles_gemmes[k].as_ref() {
            Some(g) => Ok(LuaMultiValue::from_vec(vec![
                LuaValue::String(lua.create_string(&g.nom)?),
                LuaValue::String(lua.create_string(&g.icone)?),
                LuaValue::Boolean(o.chasses[k] == 0 || o.chasses[k] == 14 || g.couleurs & o.chasses[k] != 0),
            ])),
            None => Ok(LuaMultiValue::new()),
        }
    })?)?;
    // ClickSocketButton(i) : pose la gemme du curseur, ou retire celle posee.
    let st = state.clone();
    globals.set("ClickSocketButton", lua.create_function(move |_, i: usize| {
        let mut s = st.write();
        let Some(k) = i.checked_sub(1).filter(|k| *k < 3) else { return Ok(()) };
        let gemme = s.cursor_item.clone().filter(|c| s.item_templates.get(&c.id).is_some_and(|t| t.class == 3));
        let Some(gemme) = gemme else {
            if let Some(o) = s.sertissage.as_mut() {
                o.nouvelles_gemmes[k] = None;
            }
            return Ok(());
        };
        let guid = s.cursor_bag_slot.and_then(|(sac, case)| s.guids_de_sac.get(&(sac, case)).copied()).unwrap_or(0);
        let proprietes = s.item_templates.get(&gemme.id).map(|t| t.gem_properties).unwrap_or(0);
        let couleurs = s.proprietes_de_gemme.get(&proprietes).map(|(_, c)| *c).unwrap_or(0);
        if let Some(o) = s.sertissage.as_mut() {
            o.nouvelles_gemmes[k] = Some(GemmePosee { guid, entree: gemme.id, nom: gemme.name.clone(), icone: gemme.icon.clone(), couleurs });
        }
        s.cursor_item = None;
        s.cursor_bag_slot = None;
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("AcceptSockets", lua.create_function(move |_, ()| {
        let mut s = st.write();
        let Some(o) = s.sertissage.clone() else { return Ok(()) };
        let gemmes = [0, 1, 2].map(|k| o.nouvelles_gemmes[k].as_ref().map(|g| g.guid).unwrap_or(0));
        if gemmes.iter().any(|g| *g != 0) {
            s.intentions_service.push(IntentionService::SertirGemmes { objet: o.guid, gemmes });
        }
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("CloseSocketInfo", lua.create_function(move |_, ()| {
        st.write().sertissage = None;
        Ok(())
    })?)?;
    globals.set("GetSocketItemRefundable", lua.create_function(|_, ()| Ok(false))?)?;
    globals.set("GetSocketItemBoundTradeable", lua.create_function(|_, ()| Ok(false))?)?;

    // ---------------------------------------------------------------- barbier
    let st = state.clone();
    globals.set("BarberShopReset", lua.create_function(move |_, ()| {
        let mut s = st.write();
        s.barbier.choix = s.barbier.actuel;
        Ok(())
    })?)?;
    // GetBarberShopStyleInfo(id) -> name, unused, cost, isCurrent
    let st = state.clone();
    globals.set("GetBarberShopStyleInfo", lua.create_function(move |lua, id: usize| {
        let s = st.read();
        let Some(i) = id.checked_sub(1).filter(|i| *i < 4) else { return Ok(LuaMultiValue::new()) };
        let valeurs = valeurs_du_selecteur(&s, id as u32);
        let choix = s.barbier.choix[i];
        let nom = valeurs.iter().find(|(d, _)| *d == choix).map(|(_, n)| n.clone()).unwrap_or_default();
        Ok(LuaMultiValue::from_vec(vec![
            LuaValue::String(lua.create_string(&nom)?),
            LuaValue::Nil,
            LuaValue::Integer((cout_du_barbier(&s)) as mlua::Integer),
            LuaValue::Boolean(choix == s.barbier.actuel[i]),
        ]))
    })?)?;
    for (nom_lua, sens) in [("SetNextBarberShopStyle", 1i32), ("SetPrevBarberShopStyle", -1)] {
        let st = state.clone();
        globals.set(nom_lua, lua.create_function(move |_, id: usize| {
            let mut s = st.write();
            let Some(i) = id.checked_sub(1).filter(|i| *i < 4) else { return Ok(()) };
            let valeurs = valeurs_du_selecteur(&s, id as u32);
            if valeurs.is_empty() {
                return Ok(());
            }
            let pos = valeurs.iter().position(|(d, _)| *d == s.barbier.choix[i]).unwrap_or(0) as i32;
            let n = valeurs.len() as i32;
            s.barbier.choix[i] = valeurs[((pos + sens) % n + n) as usize % valeurs.len()].0;
            Ok(())
        })?)?;
    }
    let st = state.clone();
    globals.set("GetBarberShopTotalCost", lua.create_function(move |_, ()| Ok(cout_du_barbier(&st.read())))?)?;
    let st = state.clone();
    globals.set("ApplyBarberShopStyle", lua.create_function(move |_, ()| {
        let mut s = st.write();
        let [coiffure, couleur, pilosite, peau] = s.barbier.choix;
        s.intentions_service.push(IntentionService::Coiffer { coiffure, couleur, pilosite, peau });
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("CancelBarberShop", lua.create_function(move |_, ()| {
        let mut s = st.write();
        s.barbier.ouvert = false;
        s.barbier.choix = s.barbier.actuel;
        // Se lever quitte la chaise (le serveur ferme alors la seance).
        s.intentions_service.push(IntentionService::Posture(0));
        Ok(())
    })?)?;

    // --------------------------------------------------------------- courrier
    let st = state.clone();
    globals.set("HasNewMail", lua.create_function(move |_, ()| Ok(!st.read().courriers_en_attente.is_empty()))?)?;
    let st = state.clone();
    globals.set("GetLatestThreeSenders", lua.create_function(move |lua, ()| {
        let s = st.read();
        Ok(LuaMultiValue::from_vec(s.courriers_en_attente.iter().take(3).map(|n| lua.create_string(n).map(LuaValue::String)).collect::<LuaResult<Vec<_>>>()?))
    })?)?;

    // ---------------------------------------------------- posture et apparence
    let st = state.clone();
    globals.set("SitStandOrDescendStart", lua.create_function(move |_, ()| {
        let mut s = st.write();
        let etat = if s.posture == 0 { 1 } else { 0 };
        s.intentions_service.push(IntentionService::Posture(etat));
        Ok(())
    })?)?;
    globals.set("DescendStop", lua.create_function(|_, ()| Ok(()))?)?;
    for (nom_lua, bit, intention) in [("ShowHelm", 0x400u32, IntentionService::BasculerHeaume), ("ShowCloak", 0x800, IntentionService::BasculerCape)] {
        let st = state.clone();
        globals.set(nom_lua, lua.create_function(move |_, montrer: Option<LuaValue>| {
            let mut s = st.write();
            let voulu = !matches!(montrer, Some(LuaValue::Boolean(false)) | Some(LuaValue::Integer(0)) | Some(LuaValue::Nil) | None);
            let visible = s.drapeaux_joueur & bit == 0;
            if voulu != visible {
                s.drapeaux_joueur ^= bit;
                s.intentions_service.push(intention.clone());
            }
            Ok(())
        })?)?;
    }
    let st = state.clone();
    globals.set("ShowingHelm", lua.create_function(move |_, ()| Ok(st.read().drapeaux_joueur & 0x400 == 0))?)?;
    let st = state.clone();
    globals.set("ShowingCloak", lua.create_function(move |_, ()| Ok(st.read().drapeaux_joueur & 0x800 == 0))?)?;
    let st = state.clone();
    globals.set("ToggleSheath", lua.create_function(move |_, ()| {
        let mut s = st.write();
        s.fourreau = if s.fourreau == 0 { 1 } else { 0 };
        let f = s.fourreau;
        s.intentions_service.push(IntentionService::Fourreau(f));
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("GetSheathState", lua.create_function(move |_, ()| Ok(st.read().fourreau))?)?;
    let st = state.clone();
    globals.set("TogglePVP", lua.create_function(move |_, ()| {
        st.write().intentions_service.push(IntentionService::BasculerJcJ(None));
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("SetPVP", lua.create_function(move |_, actif: Option<LuaValue>| {
        let voulu = matches!(actif, Some(LuaValue::Boolean(true)) | Some(LuaValue::Integer(1)));
        st.write().intentions_service.push(IntentionService::BasculerJcJ(Some(voulu)));
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("GetPVPDesired", lua.create_function(move |_, ()| Ok(st.read().drapeaux_joueur & 0x200 != 0))?)?;

    // ------------------------------------------------------------- reparation
    let st = state.clone();
    globals.set("CanMerchantRepair", lua.create_function(move |_, ()| Ok(st.read().marchand_ouvert))?)?;
    // GetRepairAllCost() -> cout, possible. Le serveur ne dit pas le prix d'avance : une
    // estimation (10 cuivres par point de durabilite perdu) tant que le marchand est ouvert.
    let st = state.clone();
    globals.set("GetRepairAllCost", lua.create_function(move |_, ()| {
        let s = st.read();
        let perdu: u32 = s.equipment.iter().flatten().filter_map(|o| o.durability).map(|(cur, max)| max.saturating_sub(cur)).sum();
        Ok((perdu * 10, perdu > 0 && s.marchand_ouvert))
    })?)?;
    let st = state.clone();
    globals.set("RepairAllItems", lua.create_function(move |_, banque: Option<LuaValue>| {
        let banque_de_guilde = matches!(banque, Some(LuaValue::Boolean(true)) | Some(LuaValue::Integer(1)));
        st.write().intentions_service.push(IntentionService::Reparer { objet: 0, banque_de_guilde });
        Ok(())
    })?)?;
    Ok(())
}

/// Une icone de macro ou de jeu d'equipement : indice dans la liste, ou nom / chemin de texture.
fn icone_de(v: &LuaValue) -> String {
    match v {
        LuaValue::Integer(n) => ICONES_DE_MACRO.get((*n as usize).saturating_sub(1)).unwrap_or(&"INV_Misc_QuestionMark").to_string(),
        LuaValue::Number(n) => ICONES_DE_MACRO.get((*n as usize).saturating_sub(1)).unwrap_or(&"INV_Misc_QuestionMark").to_string(),
        LuaValue::String(s) => s.to_string_lossy().rsplit(['\\', '/']).next().unwrap_or_default().to_string(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests_tsk955 {
    use super::*;

    #[test]
    fn macros_aller_retour_et_api() {
        let engine = crate::LuaEngine::new().unwrap();
        let (i, j): (usize, usize) = engine
            .eval("local a = CreateMacro('Salut', 1, '/say bonjour', nil) local b = CreateMacro('Perso', 'Interface\\\\Icons\\\\INV_Sword_27', '/wave', 1) return a, b")
            .unwrap();
        assert_eq!((i, j), (1, 37));
        assert_eq!(engine.eval::<(usize, usize)>("return GetNumMacros()").unwrap(), (1, 1));
        let (nom, texture, corps): (String, String, String) = engine.eval("return GetMacroInfo(37)").unwrap();
        assert_eq!((nom.as_str(), texture.as_str(), corps.as_str()), ("Perso", "Interface\\Icons\\INV_Sword_27", "/wave"));
        engine.lua.load("EditMacro(1, nil, nil, '/dance')").exec().unwrap();
        assert_eq!(engine.eval::<String>("return GetMacroBody(1)").unwrap(), "/dance");
        let texte = texte_des_macros(&engine.state.read().macros_de_compte);
        assert_eq!(texte, "MACRO 1 \"Salut\" INV_Misc_QuestionMark\n/dance\nEND\n");
        assert_eq!(macros_du_texte(&texte), engine.state.read().macros_de_compte);
        engine.lua.load("DeleteMacro('Salut')").exec().unwrap();
        assert_eq!(engine.eval::<usize>("return GetMacroIndexByName('Salut')").unwrap(), 0);
        assert!(engine.state.read().intentions_service.iter().all(|i| *i == IntentionService::EnregistrerMacros));
    }

    #[test]
    fn jeux_d_equipement_et_sertissage() {
        let engine = crate::LuaEngine::new().unwrap();
        {
            let mut s = engine.state.write();
            s.guids_equipes[0] = 100;
            s.guids_equipes[4] = 101;
            s.jeux_d_equipement.push(JeuDEquipementLua { guid: 9, index: 0, nom: "Tank".into(), icone: "INV_Shield_04".into(), objets: [100, 1, 0, 0, 102, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], entrees: [25, 0, 0, 0, 26, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0] });
            s.guids_de_sac.insert((0, 3), 102);
        }
        let (nom, icone, _, n, equipes, en_sac): (String, String, i64, i64, i64, i64) = engine.eval("return GetEquipmentSetInfo(1)").unwrap();
        assert_eq!((nom.as_str(), icone.as_str(), n, equipes, en_sac), ("Tank", "Interface\\Icons\\INV_Shield_04", 2, 1, 1));
        let ids: Vec<i64> = engine.eval("local t = GetEquipmentSetItemIDs('Tank') return {t[1], t[2], t[3], t[5]}").unwrap();
        assert_eq!(ids, vec![25, 1, 0, 26]);
        engine.lua.load("EquipmentManagerIgnoreSlotForSave(5) SaveEquipmentSet('Tank', 2) UseEquipmentSet('Tank')").exec().unwrap();
        let s = engine.state.read();
        let [a, b] = [&s.intentions_service[0], &s.intentions_service[1]];
        let IntentionService::EnregistrerJeu(j) = a else { panic!() };
        assert_eq!((j.guid, j.index, j.objets[0], j.objets[4], j.icone.as_str()), (9, 0, 100, 1, "Ability_Warrior_Charge"));
        assert!(matches!(b, IntentionService::UtiliserJeu(j) if j.nom == "Tank"));
        drop(s);

        {
            let mut s = engine.state.write();
            s.item_templates.insert(30, crate::state::ItemTemplate { name: "Casque".into(), socket_colors: [2, 8, 0], ..Default::default() });
            s.item_templates.insert(31, crate::state::ItemTemplate { name: "Rubis".into(), class: 3, gem_properties: 50, ..Default::default() });
            s.proprietes_de_gemme.insert(50, (3521, 2));
            s.enchantements_de_gemme.insert(3521, (31, "+16 Strength".into()));
            s.equipment[0] = Some(crate::state::ItemData { id: 30, name: "Casque".into(), ..Default::default() });
            s.gemmes_par_guid.insert(100, [0, 3521, 0]);
            s.bags.insert(0, vec![Some(crate::state::ItemData { id: 31, name: "Rubis".into(), ..Default::default() })]);
            s.guids_de_sac.insert((0, 1), 200);
        }
        assert!(engine.eval::<bool>("return SocketInventoryItem(1)").unwrap());
        assert_eq!(engine.eval::<(usize, String, String)>("return GetNumSockets(), GetSocketTypes(1), GetSocketTypes(2)").unwrap(), (2, "Red".into(), "Blue".into()));
        assert_eq!(engine.eval::<String>("return (GetExistingSocketInfo(2))").unwrap(), "+16 Strength");
        engine.lua.load("PickupContainerItem(0, 1) ClickSocketButton(1) AcceptSockets()").exec().unwrap();
        let s = engine.state.read();
        let (nom, ok) = { let o = s.sertissage.as_ref().unwrap(); (o.nouvelles_gemmes[0].as_ref().unwrap().nom.clone(), o.nouvelles_gemmes[0].as_ref().unwrap().couleurs & o.chasses[0] != 0) };
        assert_eq!((nom.as_str(), ok), ("Rubis", true));
        assert!(matches!(s.intentions_service.last(), Some(IntentionService::SertirGemmes { objet: 100, gemmes: [200, 0, 0] })));
    }
}
