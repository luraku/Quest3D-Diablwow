//! TSK-1280 : l'interface d'un client moderne (Cata 4.4) lue en memoire, sans fichier sur disque ni pack
//! compile : TOC par saveur, directives `AllowLoad`/`AllowLoadGameType`/`LoadFirst`, XML compile a la volee.
//! Le chemin WotLK (`addon_loader` sur disque, pack FrameXML 3.3.5) n'est pas touche.

use std::path::PathBuf;
use std::sync::Arc;

use mlua::prelude::*;

use crate::addon_loader::{AddonInfo, AddonLoader};

/// Lit un fichier du client par son chemin (`Interface\AddOns\...`, separateur indifferent).
pub type Lecteur = Arc<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

/// Suffixes de TOC essayes par un client Cata Classic, dans l'ordre.
pub const SAVEURS_CATA: &[&str] = &["_Cata", "-Cata", "_Classic", "-Classic", ""];
/// Type de jeu d'un client Cata Classic (`AllowLoadGameType`).
pub const TYPE_DE_JEU_CATA: &str = "cata";

/// `Interface/AddOns/X/../Y.lua` -> `Interface\AddOns\Y.lua`.
pub fn normaliser(chemin: &str) -> String {
    let mut parties: Vec<&str> = Vec::new();
    for p in chemin.split(['\\', '/']) {
        match p {
            "" | "." => {}
            ".." => {
                parties.pop();
            }
            _ => parties.push(p),
        }
    }
    parties.join("\\")
}

/// Une ligne de fichier de TOC : le chemin, et la condition `[AllowLoadGameType a, b]` eventuelle respectee.
fn ligne_de_fichier(ligne: &str, type_de_jeu: &str) -> Option<String> {
    let ligne = ligne.trim();
    if ligne.is_empty() || ligne.starts_with('#') {
        return None;
    }
    let Some((chemin, cond)) = ligne.split_once('[') else { return Some(ligne.to_string()) };
    let cond = cond.trim_end_matches(']').trim();
    let ok = match cond.split_once(char::is_whitespace) {
        Some((cle, valeurs)) if cle.eq_ignore_ascii_case("AllowLoadGameType") => {
            valeurs.split(',').any(|v| v.trim().eq_ignore_ascii_case(type_de_jeu) || v.trim().eq_ignore_ascii_case("classic") && type_de_jeu != "mainline")
        }
        // Variables de chemin (`[Family]`, `[Game]`...) : non gerees, la ligne est gardee telle quelle.
        _ => true,
    };
    ok.then(|| chemin.trim().to_string())
}

/// Le TOC de l'addon `nom` pour la premiere saveur presente : `AddonInfo` (dossier virtuel
/// `Interface\AddOns\<nom>`), fichiers filtres par `AllowLoadGameType`.
pub fn lire_le_toc(nom: &str, saveurs: &[&str], type_de_jeu: &str, lire: &Lecteur) -> Option<AddonInfo> {
    let dossier = format!("Interface\\AddOns\\{nom}");
    let texte = saveurs.iter().find_map(|s| lire(&format!("{dossier}\\{nom}{s}.toc")))?;
    let texte = String::from_utf8_lossy(&texte);
    let mut info = AddonLoader::parse_toc(nom, PathBuf::from(&dossier), &texte);
    info.files = texte.lines().filter(|l| !l.trim_start().starts_with('#')).filter_map(|l| ligne_de_fichier(l, type_de_jeu)).collect();
    Some(info)
}

/// L'addon se charge a cet ecran (`glue` : avant-jeu) pour ce type de jeu. `AllowLoad` absent = jeu seulement.
pub fn se_charge(info: &AddonInfo, glue: bool, type_de_jeu: &str) -> bool {
    let m = |k: &str| info.metadata.get(k).map(|v| v.trim().to_ascii_lowercase());
    let ecran = match m("allowload").as_deref() {
        Some("both") => true,
        Some("glue") => glue,
        Some("game") | None => !glue,
        Some(_) => false,
    };
    // `classic` designe toute la famille Classic (Cata compris : `Blizzard_GlueParent_Classic.toc`).
    let jeu = m("allowloadgametype").is_none_or(|v| v.split(',').any(|t| t.trim() == type_de_jeu || t.trim() == "classic" && type_de_jeu != "mainline"));
    // TSK-1301 : le client ne charge `OnlyBetaAndPTR` (rapporteur de bogues du PTR) que sur un royaume de test.
    let hors_ptr = m("onlybetaandptr").as_deref() != Some("1");
    ecran && jeu && hors_ptr && info.is_enabled
}

/// Les addons Blizzard du client (`Interface\ui-toc-list.txt`), chacun lu dans sa meilleure saveur.
pub fn decouvrir(saveurs: &[&str], type_de_jeu: &str, lire: &Lecteur) -> AddonLoader {
    let mut loader = AddonLoader::new();
    let liste = lire("Interface\\ui-toc-list.txt").map(|o| String::from_utf8_lossy(&o).into_owned()).unwrap_or_default();
    for toc in liste.lines().map(normaliser) {
        let Some(nom) = toc.strip_prefix("Interface\\AddOns\\").and_then(|r| r.split('\\').next()) else { continue };
        if loader.addons.contains_key(nom) {
            continue;
        }
        if let Some(info) = lire_le_toc(nom, saveurs, type_de_jeu, lire) {
            loader.load_order.push(nom.to_string());
            loader.addons.insert(nom.to_string(), info);
        }
    }
    loader
}

/// Les addons a charger au demarrage d'un ecran : `se_charge`, hors `LoadOnDemand`, `LoadFirst` d'abord,
/// chacun precede de ses dependances.
pub fn ordre_de_demarrage(loader: &AddonLoader, glue: bool, type_de_jeu: &str) -> Vec<String> {
    let mut retenus: Vec<&String> = loader.load_order.iter().filter(|n| loader.addons.get(*n).is_some_and(|i| se_charge(i, glue, type_de_jeu) && !i.load_on_demand)).collect();
    retenus.sort_by_key(|n| !loader.addons[*n].metadata.get("loadfirst").is_some_and(|v| v.trim() == "1"));
    let mut ordre: Vec<String> = Vec::new();
    let mut en_cours: Vec<String> = Vec::new();
    for n in retenus {
        placer(loader, n, &mut ordre, &mut en_cours, &|d| loader.addons.get(d).is_some_and(|i| se_charge(i, glue, type_de_jeu)));
    }
    ordre
}

/// TSK-1297 : les TOC 4.4 ne declarent pas tout l'ordre du client : `Blizzard_UIPanels_Game` instancie
/// `SmallMoneyFrameTemplate` sans dependre de `Blizzard_MoneyFrame`, qui venait apres (cadres d'argent sans
/// boutons, marchand vide). Un addon qui herite d'un modele virtuel defini par un autre en devient dependant
/// (optionnel), sauf si ce dernier depend deja de lui : ce serait un cycle qui deplacerait le socle.
/// shortcut: seuls les XML du TOC sont lus (pas leurs `<Include>`), a etendre si un modele manque encore.
/// Cle de `AddonInfo::metadata` : addons dont celui-ci herite des modeles, separes par des virgules.
pub const DEPENDANCES_DE_MODELES: &str = "quest3d_dependances_de_modeles";

pub fn ajouter_les_dependances_de_modeles(loader: &mut AddonLoader, lire: &Lecteur) {
    use std::collections::{HashMap, HashSet};
    let mut definis: HashMap<String, String> = HashMap::new();
    // Ordre fixe (BTreeMap) : l'evitement des cycles depend de l'ordre des ajouts.
    let mut herites: std::collections::BTreeMap<String, HashSet<String>> = Default::default();
    for nom in &loader.load_order {
        let info = &loader.addons[nom];
        let dossier = info.directory.to_string_lossy().into_owned();
        for f in info.files.iter().filter(|f| f.to_ascii_lowercase().ends_with(".xml")) {
            let Some(o) = lire(&format!("{dossier}\\{}", normaliser(f))) else { continue };
            let texte = String::from_utf8_lossy(&o);
            for balise in texte.split('<').filter_map(|b| b.split('>').next()) {
                if balise.contains("virtual=\"true\"") {
                    if let Some(n) = attribut(balise, "name") {
                        definis.entry(n.to_string()).or_insert_with(|| nom.clone());
                    }
                }
                if let Some(h) = attribut(balise, "inherits") {
                    herites.entry(nom.clone()).or_default().extend(h.split(',').map(|t| t.trim().to_string()));
                }
            }
        }
    }
    let depend_de = |loader: &AddonLoader, depuis: &str, cible: &str| -> bool {
        let mut pile = vec![depuis.to_string()];
        let mut vus = HashSet::new();
        while let Some(n) = pile.pop() {
            if n == cible {
                return true;
            }
            if vus.insert(n.clone()) {
                if let Some(i) = loader.addons.get(&n) {
                    pile.extend(i.dependencies.iter().chain(&i.optional_deps).cloned());
                    pile.extend(i.metadata.get(DEPENDANCES_DE_MODELES).into_iter().flat_map(|v| v.split(',')).map(str::to_string));
                }
            }
        }
        false
    };
    for (nom, modeles) in herites {
        let mut ajouts: Vec<String> = modeles.iter().filter_map(|m| definis.get(m)).filter(|d| **d != nom).cloned().collect();
        ajouts.sort();
        ajouts.dedup();
        for d in ajouts {
            let info = loader.addons.get(&nom).unwrap();
            if !depend_de(loader, &d, &nom) && !info.dependencies.contains(&d) && !info.optional_deps.contains(&d) {
                let v = loader.addons.get_mut(&nom).unwrap().metadata.entry(DEPENDANCES_DE_MODELES.to_string()).or_default();
                if !v.is_empty() {
                    v.push(',');
                }
                v.push_str(&d);
            }
        }
    }
}

fn attribut<'a>(balise: &'a str, nom: &str) -> Option<&'a str> {
    let motif = format!(" {nom}=\"");
    let debut = balise.find(&motif)? + motif.len();
    balise[debut..].split('"').next()
}

/// TSK-1295 : `n` apres ses dependances (obligatoires, puis optionnelles presentes). Les TOC 4.4 ont des cycles
/// (ActionBar -> UnitFrame -> CastingBar -> ActionBar) que le client tolere : un addon deja en cours est saute au
/// lieu d'ecarter tout le cycle (`plan_de_chargement`, strict, reste celui des addons WotLK). Une dependance
/// obligatoire absente du client ecarte l'addon.
fn placer(loader: &AddonLoader, n: &str, ordre: &mut Vec<String>, en_cours: &mut Vec<String>, retenu: &dyn Fn(&str) -> bool) -> bool {
    if ordre.iter().any(|o| o == n) || en_cours.iter().any(|o| o == n) {
        return true;
    }
    let Some(info) = loader.addons.get(n) else { return false };
    en_cours.push(n.to_string());
    let mut ok = info.dependencies.iter().all(|d| placer(loader, d, ordre, en_cours, retenu));
    for d in &info.optional_deps {
        if loader.addons.contains_key(d) {
            placer(loader, d, ordre, en_cours, retenu);
        }
    }
    // TSK-1297 : une dependance deduite des modeles ne tire pas un addon qui ne se charge pas sur cet ecran.
    for d in info.metadata.get(DEPENDANCES_DE_MODELES).into_iter().flat_map(|v| v.split(',')) {
        if retenu(d) {
            placer(loader, d, ordre, en_cours, retenu);
        }
    }
    en_cours.pop();
    ok &= info.is_enabled;
    if ok {
        ordre.push(n.to_string());
    }
    ok
}

/// Ce qu'a donne le chargement d'un addon.
#[derive(Debug, Default, Clone)]
pub struct Bilan {
    pub fichiers: usize,
    pub introuvables: Vec<String>,
    pub erreurs: Vec<String>,
}

fn executer_un_fichier(lua: &Lua, nom_addon: &str, chemin: &str, lire: &Lecteur, table: &LuaTable, bilan: &mut Bilan) -> LuaResult<()> {
    let chemin = normaliser(chemin);
    bilan.fichiers += 1;
    let Some(mut octets) = lire(&chemin) else {
        bilan.introuvables.push(chemin);
        return Ok(());
    };
    if octets.starts_with(&[0xEF, 0xBB, 0xBF]) {
        octets.drain(..3);
    }
    let bas = chemin.to_ascii_lowercase();
    let code = if bas.ends_with(".xml") {
        match crate::framexml::Compilateur::compiler_moderne(&String::from_utf8_lossy(&octets), &chemin.replace('\\', "/")) {
            Ok(c) => c.into_bytes(),
            Err(e) => {
                bilan.erreurs.push(format!("{chemin} : compilation : {e}"));
                return Ok(());
            }
        }
    } else if bas.ends_with(".lua") {
        octets
    } else {
        return Ok(());
    };
    // `<Script file>`/`<Include file>` compiles appellent `__WOW_LOAD_FILE__` : relatif au fichier en cours,
    // ou chemin complet `Interface\...`.
    let dossier = chemin.rsplit_once('\\').map(|(d, _)| d.to_string()).unwrap_or_default();
    let charger = {
        let (lire, table, nom) = (lire.clone(), table.clone(), nom_addon.to_string());
        lua.create_function(move |lua, f: String| {
            let cible = if f.to_ascii_lowercase().starts_with("interface") { f } else { format!("{dossier}\\{f}") };
            let mut b = Bilan::default();
            executer_un_fichier(lua, &nom, &cible, &lire, &table, &mut b)?;
            for e in b.erreurs.iter().chain(&b.introuvables) {
                log::warn!("[interface moderne] {nom} : {e}");
            }
            Ok(b.introuvables.is_empty())
        })?
    };
    let avant: LuaValue = lua.globals().get("__WOW_LOAD_FILE__")?;
    lua.globals().set("__WOW_LOAD_FILE__", charger)?;
    let r = lua.load(&code[..]).set_name(&chemin).call::<()>((nom_addon, table.clone()));
    lua.globals().set("__WOW_LOAD_FILE__", avant)?;
    if let Err(e) = r {
        let texte = crate::engine::texte_d_erreur(&e);
        crate::api::system::remettre_au_gestionnaire_d_erreur(lua, &texte);
        bilan.erreurs.push(texte);
    }
    Ok(())
}

/// TSK-1282 : ce que l'appelant lit dans le client (DB2, `.build.info`) pour le socle ; `quest3d-lua` ne lit pas le CASC.
#[derive(Debug, Default, Clone)]
pub struct Socle {
    /// `GlobalStrings` : (BaseTag, TagText).
    pub chaines: Vec<(String, String)>,
    /// `GlobalColor` : (BaseTag, couleur ARGB).
    pub couleurs: Vec<(String, u32)>,
    /// Version du client (`4.4.2.60895`).
    pub version: String,
    /// Avant-jeu (`C_Glue.IsOnGlueScreen`).
    pub ecran_glue: bool,
}

/// Ce que le socle a installe.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SocleInstalle {
    pub enums: usize,
    pub constantes: usize,
    pub chaines: usize,
    pub couleurs: usize,
}

/// Addon de la documentation d'API embarquee : source des `Enum` et `Constants`.
pub const DOC_API: &str = "Blizzard_APIDocumentationGenerated";

/// `Enum`, `Enum.<X>Meta` et `Constants` depuis les fichiers de la doc d'API (sources Lua). Plusieurs passes : un
/// fichier peut citer l'Enum d'un autre ; une derniere passe tolerante garde ce qui reste (valeur nil).
const GENERATEUR: &str = r#"
local sources = ...
Enum = Enum or {} ; Constants = Constants or {}
local function integrer(t)
    for _, tb in ipairs(t.Tables or {}) do
        if tb.Type == "Enumeration" then
            local e = {} ; for _, f in ipairs(tb.Fields or {}) do e[f.Name] = f.EnumValue end
            Enum[tb.Name] = e ; Enum[tb.Name .. "Meta"] = { MinValue = tb.MinValue, MaxValue = tb.MaxValue, NumValues = tb.NumValues }
        elseif tb.Type == "Constants" then
            local c = {} ; for _, v in ipairs(tb.Values or {}) do c[v.Name] = v.Value end ; Constants[tb.Name] = c
        end
    end
end
local tolerant = { __index = function() return setmetatable({}, { __index = function() return nil end }) end }
local function passe(liste)
    local echecs = {}
    for _, src in ipairs(liste) do
        local docs = {}
        APIDocumentation = { AddDocumentationTable = function(_, t) docs[#docs + 1] = t end }
        local f = loadstring(src)
        if f and pcall(f) then for _, t in ipairs(docs) do integrer(t) end else echecs[#echecs + 1] = src end
    end
    return echecs
end
setmetatable(Enum, tolerant) ; setmetatable(Constants, tolerant) ; passe(sources)
setmetatable(Enum, nil) ; setmetatable(Constants, nil)
local restants = sources
repeat local avant = #restants ; restants = passe(restants) until #restants == 0 or #restants == avant
setmetatable(Enum, tolerant) ; setmetatable(Constants, tolerant) ; passe(restants)
setmetatable(Enum, nil) ; setmetatable(Constants, nil)
APIDocumentation = nil
local ne, nc = 0, 0
for k in pairs(Enum) do if not k:match("Meta$") then ne = ne + 1 end end
for _ in pairs(Constants) do nc = nc + 1 end
return ne, nc
"#;

/// Ce que le moteur du client definit lui-meme (ni dans l'interface ni dans la doc), au minimum de l'avant-jeu.
/// Les fonctions deja presentes (hote) ne sont pas remplacees.
/// TSK-1295 : services absents du serveur de test (boutique, jeton, comptes, services de personnage) et espaces `C_*`
/// que l'hote ne fournit pas : bouchons notes (`__QUEST3D_ESPACES_ABSENTS__`), communs a l'avant-jeu et au jeu.
const SERVICES_ABSENTS: &str = r#"
local faux = function() return false end
local rien = function() end
local vide = function() return {} end
-- TSK-1295 : fonctions du moteur 4.4 sans equivalent 3.3.5 dans l'hote (relevees au montage de l'interface de jeu).
-- Le moteur memorise le bouton de chaque action ; ici, une table pour les ponts a venir (lot 1).
__QUEST3D_BOUTONS_D_ACTION__ = __QUEST3D_BOUTONS_D_ACTION__ or {}
SetActionUIButton = SetActionUIButton or function(bouton, action) if action then __QUEST3D_BOUTONS_D_ACTION__[action] = bouton end end
LE_REALM_RELATION_SAME, LE_REALM_RELATION_COALESCED, LE_REALM_RELATION_VIRTUAL = 1, 2, 3
-- Un seul royaume : toute unite est du meme royaume.
UnitRealmRelationship = UnitRealmRelationship or function(u) return UnitExists and UnitExists(u) and LE_REALM_RELATION_SAME or nil end
-- Barre des totems (chaman) : page 12, actions 133 a 144 comme en 3.3.5 (0 donnait des actions negatives).
GetMultiCastBarIndex = GetMultiCastBarIndex or function() return 12 end
IsItemAction = IsItemAction or function(a) return GetActionInfo and GetActionInfo(a) == "item" or false end
IsInGroup = IsInGroup or function() return (GetNumPartyMembers and GetNumPartyMembers() or 0) > 0 or IsInRaid and IsInRaid() or false end
IsInRaid = IsInRaid or function() return (GetNumRaidMembers and GetNumRaidMembers() or 0) > 0 end
ShowBossFrameWhenUninteractable = ShowBossFrameWhenUninteractable or faux
UnitHasVehiclePlayerFrameUI = UnitHasVehiclePlayerFrameUI or function(u) return UnitHasVehicleUI and UnitHasVehicleUI(u) or false end
SetChatWindowName = SetChatWindowName or rien
-- Libelle d'une touche : la chaine localisee `KEY_<touche>` si elle existe, sinon la touche.
GetBindingText = GetBindingText or function(touche) if not touche then return "" end local g = _G["KEY_" .. touche] return type(g) == "string" and g or touche end
GetAlternativeDefaultLanguage = GetAlternativeDefaultLanguage or rien
UnitGetAvailableRoles = UnitGetAvailableRoles or function() return true, true, true end
GetClassicExpansionLevel = GetClassicExpansionLevel or function() return LE_EXPANSION_CATACLYSM or 3 end
ClassicExpansionAtLeast = ClassicExpansionAtLeast or function(x) return GetClassicExpansionLevel() >= (x or 0) end
IsPublicBuild = IsPublicBuild or function() return true end
IsVeteranTrialAccount = IsVeteranTrialAccount or faux
-- TSK-1296 : fonctions du moteur 4.4 appelees par les barres d'action, cadres d'unite, incantation, butin et mort.
-- Valeurs par defaut neutres, ou repli sur la fonction 3.3.5 de l'hote quand elle existe.
local zero = function() return 0 end
GetActionCharges = GetActionCharges or function() return 0, 0, 0, 0, 1 end
SpellCanTargetItemID = SpellCanTargetItemID or faux
SpellIsSelfBuff = SpellIsSelfBuff or faux
SpellIsTargeting = SpellIsTargeting or faux
IsSpellOverlayed = IsSpellOverlayed or faux
IsSpellKnownOrOverridesKnown = IsSpellKnownOrOverridesKnown or function(id, pet) return IsSpellKnown and IsSpellKnown(id, pet) or false end
IsConsumableSpell = IsConsumableSpell or faux
IsPlayerAttacking = IsPlayerAttacking or function(u) return IsCurrentSpell and IsCurrentSpell(6603) or false end
IsPlayerMoving = IsPlayerMoving or faux
IsDualWielding = IsDualWielding or faux
CastingInfo = CastingInfo or function() return UnitCastingInfo and UnitCastingInfo("player") end
UnitIsTapDenied = UnitIsTapDenied or function(u) return UnitIsTapped and UnitIsTapped(u) and not (UnitIsTappedByPlayer and UnitIsTappedByPlayer(u)) or false end
UnitIsUnconscious = UnitIsUnconscious or faux
UnitIsFeignDeath = UnitIsFeignDeath or faux
UnitIsCivilian = UnitIsCivilian or faux
UnitIsGameObject = UnitIsGameObject or faux
UnitIsOtherPlayersPet = UnitIsOtherPlayersPet or faux
UnitIsGroupAssistant = UnitIsGroupAssistant or function(u) return UnitIsRaidOfficer and UnitIsRaidOfficer(u) or false end
UnitIsOwnerOrControllerOfUnit = UnitIsOwnerOrControllerOfUnit or faux
UnitEffectiveLevel = UnitEffectiveLevel or function(u) return UnitLevel and UnitLevel(u) or 0 end
UnitGetIncomingHeals = UnitGetIncomingHeals or zero
UnitGetTotalAbsorbs = UnitGetTotalAbsorbs or zero
UnitGetTotalHealAbsorbs = UnitGetTotalHealAbsorbs or zero
UnitHasIncomingResurrection = UnitHasIncomingResurrection or faux
UnitInRange = UnitInRange or function(u) return UnitExists and UnitExists(u) or false, false end
UnitInPhase = UnitInPhase or function(u) return true end
UnitInAnyGroup = UnitInAnyGroup or function(u) return UnitInParty and UnitInParty(u) or UnitInRaid and UnitInRaid(u) ~= nil or false end
UnitInSubgroup = UnitInSubgroup or function(u) return UnitInParty and UnitInParty(u) or false end
UnitInOtherParty = UnitInOtherParty or faux
UnitInPartyIsAI = UnitInPartyIsAI or faux
UnitInVehicleHidesPetFrame = UnitInVehicleHidesPetFrame or faux
UnitLeadsAnyGroup = UnitLeadsAnyGroup or function(u) return UnitIsPartyLeader and UnitIsPartyLeader(u) or false end
UnitShouldDisplayName = UnitShouldDisplayName or function() return true end
UnitSpellHaste = UnitSpellHaste or zero
UnitPowerBarID = UnitPowerBarID or zero
UnitPosition = UnitPosition or rien
UnitDistanceSquared = UnitDistanceSquared or function() return 0, false end
UnitIgnoresVehicleComboPoints = UnitIgnoresVehicleComboPoints or faux
UnitIsControlling = UnitIsControlling or faux
UnitVehicleSkinType = UnitVehicleSkinType or rien
UnitThreatPercentageOfLead = UnitThreatPercentageOfLead or zero
UnitTokenFromGUID = UnitTokenFromGUID or function(g)
    for _, u in ipairs({ "player", "target", "focus", "pet", "mouseover" }) do if UnitGUID and UnitGUID(u) == g then return u end end
end
GetUnitPowerBarInfo = GetUnitPowerBarInfo or rien
GetUnitPowerBarStrings = GetUnitPowerBarStrings or rien
GetUnitHealthModifier = GetUnitHealthModifier or function() return 1 end
GetUnitPowerModifier = GetUnitPowerModifier or function() return 1 end
GetUnitTotalModifiedMaxHealthPercent = GetUnitTotalModifiedMaxHealthPercent or zero
-- Barres d'action speciales : sans vehicule ni barre de remplacement, les pages 3.3.5 (vehicule 11, bonus 7).
-- Page de la barre de forme (pages 7 a 10 = decalages 1 a 4) : `ActionBarController` la pose en `actionpage`.
GetBonusBarIndex = GetBonusBarIndex or function() local o = GetBonusBarOffset and GetBonusBarOffset() or 0 return o > 0 and 6 + o or 0 end
GetVehicleBarIndex = GetVehicleBarIndex or function() return 11 end
GetOverrideBarIndex = GetOverrideBarIndex or function() return 14 end
GetTempShapeshiftBarIndex = GetTempShapeshiftBarIndex or function() return 13 end
GetExtraBarIndex = GetExtraBarIndex or function() return 15 end
HasBonusActionBar = HasBonusActionBar or function() return (GetBonusBarOffset and GetBonusBarOffset() or 0) > 0 end
HasVehicleActionBar = HasVehicleActionBar or function() return UnitHasVehicleUI and UnitHasVehicleUI("player") or false end
HasOverrideActionBar = HasOverrideActionBar or faux
HasTempShapeshiftActionBar = HasTempShapeshiftActionBar or faux
HasExtraActionBar = HasExtraActionBar or faux
HasZoneAbility = HasZoneAbility or faux
HasNoReleaseAura = HasNoReleaseAura or faux
IsEncounterSuppressingRelease = IsEncounterSuppressingRelease or faux
IsEncounterLimitingResurrections = IsEncounterLimitingResurrections or faux
IsCemeterySelectionAvailable = IsCemeterySelectionAvailable or faux
GetMultiCastTotemSpells = GetMultiCastTotemSpells or rien
GetFlyoutInfo = GetFlyoutInfo or rien
GetShapeshiftFormID = GetShapeshiftFormID or rien
GetSpecialization = GetSpecialization or rien
GetNumSpecializations = GetNumSpecializations or zero
GetPrimaryTalentTree = GetPrimaryTalentTree or rien
GetMastery = GetMastery or zero
GetMaxPlayerLevel = GetMaxPlayerLevel or function() return 85 end
GetMaxLevelForPlayerExpansion = GetMaxLevelForPlayerExpansion or GetMaxPlayerLevel
GetNumSubgroupMembers = GetNumSubgroupMembers or function() return GetNumPartyMembers and GetNumPartyMembers() or 0 end
GetNumGroupMembers = GetNumGroupMembers or function()
    local r = GetNumRaidMembers and GetNumRaidMembers() or 0
    if r > 0 then return r end
    local p = GetNumPartyMembers and GetNumPartyMembers() or 0
    return p > 0 and p + 1 or 0
end
GetLootSlotType = GetLootSlotType or function(i)
    if LootSlotIsCoin and LootSlotIsCoin(i) then return 2 end
    if LootSlotIsItem and LootSlotIsItem(i) then return 1 end
    return 0
end
LootSlotHasItem = LootSlotHasItem or function(i) return GetLootSlotType(i) ~= 0 end
GetActiveLootRollIDs = GetActiveLootRollIDs or vide
GetTimePreciseSec = GetTimePreciseSec or GetTime
GetTickTime = GetTickTime or zero
GetSessionTime = GetSessionTime or function() return GetTime and math.floor(GetTime()) or 0 end
TargetNearestEnemy = TargetNearestEnemy or rien
TargetNearestFriend = TargetNearestFriend or rien
TargetLastTarget = TargetLastTarget or rien
TargetLastEnemy = TargetLastEnemy or rien
CancelSpellByName = CancelSpellByName or rien
SpellCancelQueuedSpell = SpellCancelQueuedSpell or rien
-- TSK-1297 : fonctions du moteur 4.4 des fenetres de progression (panneaux, marchand, quetes, talents).
CanAutoSetGamePadCursorControl = CanAutoSetGamePadCursorControl or faux
IsGamePadEnabled = IsGamePadEnabled or faux
-- Le marchand 4.4 grise ce que le joueur ne peut pas payer ; ici, l'argent seul (sans monnaies etendues).
CanAffordMerchantItem = CanAffordMerchantItem or function(i)
    local _, _, prix = GetMerchantItemInfo(i)
    return (GetMoney and GetMoney() or 0) >= (prix or 0)
end
GetMerchantItemID = GetMerchantItemID or function(i)
    local lien = GetMerchantItemLink and GetMerchantItemLink(i)
    return lien and tonumber(lien:match("item:(%d+)")) or nil
end
GetQuestLogPortraitGiver = GetQuestLogPortraitGiver or rien
GetQuestPortraitGiver = GetQuestPortraitGiver or rien
GetQuestPortraitTurnIn = GetQuestPortraitTurnIn or rien
GetNumQuestLogRewardCurrencies = GetNumQuestLogRewardCurrencies or zero
GetNumRewardCurrencies = GetNumRewardCurrencies or zero
GetQuestLogRewardSkillPoints = GetQuestLogRewardSkillPoints or rien
GetRewardTalentPoints = GetRewardTalentPoints or zero
GetQuestFactionGroup = GetQuestFactionGroup or rien
GetQuestLogIsAutoComplete = GetQuestLogIsAutoComplete or faux
GetNumAutoQuestPopUps = GetNumAutoQuestPopUps or zero
GetQuestLogCriteriaSpell = GetQuestLogCriteriaSpell or rien
GetCriteriaSpell = GetCriteriaSpell or rien
IsQuestItemHidden = IsQuestItemHidden or faux
-- Index du journal d'une quete : la ligne dont `GetQuestLogTitle` rend cet identifiant (8e valeur en 3.3.5 et 4.x).
GetQuestLogIndexByID = GetQuestLogIndexByID or function(id)
    for i = 1, (GetNumQuestLogEntries and GetNumQuestLogEntries() or 0) do
        if select(9, GetQuestLogTitle(i)) == id then return i end
    end
end
GetQuestLogSelectedID = GetQuestLogSelectedID or function()
    local i = GetQuestLogSelection and GetQuestLogSelection() or 0
    return i > 0 and select(9, GetQuestLogTitle(i)) or nil
end
GetAverageItemLevel = GetAverageItemLevel or function() return 0, 0 end
GetInventoryItemEquippedUnusable = GetInventoryItemEquippedUnusable or faux
IsInventoryItemProfessionBag = IsInventoryItemProfessionBag or faux
GetItemButtonCount = GetItemButtonCount or rien
GetFirstBagBankSlotIndex = GetFirstBagBankSlotIndex or function() return (NUM_BAG_SLOTS or 4) + 1 end
GetTalentTreeMasterySpells = GetTalentTreeMasterySpells or rien
GetNextTalentLevel = GetNextTalentLevel or rien
GetFriendshipReputation = GetFriendshipReputation or rien
-- Groupes de trois chiffres separes par `LARGE_NUMBER_SEPARATOR` (« , » par defaut), comme le moteur 4.4.
BreakUpLargeNumbers = BreakUpLargeNumbers or function(n)
    local s = tostring(math.floor(tonumber(n) or 0))
    local signe, chiffres = s:match("^(-?)(%d+)$")
    if not chiffres then return s end
    local sep = LARGE_NUMBER_SEPARATOR or ","
    chiffres = chiffres:reverse():gsub("(%d%d%d)", "%1" .. sep):reverse()
    if chiffres:sub(1, #sep) == sep then chiffres = chiffres:sub(#sep + 1) end
    return signe .. chiffres
end
-- Evenements d'ouverture 3.3.5 envoyes par l'hote -> type d'interaction 4.4 (`Enum.PlayerInteractionType`),
-- relayes en `PLAYER_INTERACTION_MANAGER_FRAME_SHOW/HIDE` par `LuaEngine::fire_event_with_values`.
__QUEST3D_INTERACTIONS__ = {
    MERCHANT_SHOW = { 5, true }, MERCHANT_CLOSED = { 5, false },
    TRAINER_SHOW = { 7, true }, TRAINER_CLOSED = { 7, false },
    BANKFRAME_OPENED = { 8, true }, BANKFRAME_CLOSED = { 8, false },
    GUILDBANKFRAME_OPENED = { 10, true }, GUILDBANKFRAME_CLOSED = { 10, false },
    MAIL_SHOW = { 17, true }, MAIL_CLOSED = { 17, false },
    AUCTION_HOUSE_SHOW = { 21, true }, AUCTION_HOUSE_CLOSED = { 21, false },
    TAXIMAP_OPENED = { 6, true }, TAXIMAP_CLOSED = { 6, false },
    PET_STABLE_SHOW = { 22, true }, PET_STABLE_CLOSED = { 22, false },
    CONFIRM_BINDER = { 20, true },
    TRANSMOGRIFY_OPEN = { 24, true }, TRANSMOGRIFY_CLOSE = { 24, false },
    VOID_STORAGE_OPEN = { 26, true }, VOID_STORAGE_CLOSE = { 26, false },
}
-- TSK-1301 : `GetWeaponEnchantInfo` 4.4 rend 4 valeurs par arme et 3 armes (BuffFrame : `RETURNS_PER_ITEM = 4`) ;
-- les 6 valeurs 3.3.5 de l'hote faisaient montrer trois enchantements vides (carres violets) puis une erreur.
if GetWeaponEnchantInfo and not __QUEST3D_ENCHANTS_44__ then
    __QUEST3D_ENCHANTS_44__ = true
    local hote = GetWeaponEnchantInfo
    GetWeaponEnchantInfo = function()
        local d, dm, de, g, gm, ge = hote()
        return d, dm, de, 0, g, gm, ge, 0, false, nil, nil, 0
    end
end
-- TSK-1301 (journal de l'utilisateur, 2026-11-20) : fonctions du moteur 4.4 appelees a l'entree en jeu.
IsKeyRingEnabled = IsKeyRingEnabled or faux
HasLoadedCUFProfiles = HasLoadedCUFProfiles or function() return true end
GetGuildLogoInfo = GetGuildLogoInfo or rien
UnitPowerBarTimerInfo = UnitPowerBarTimerInfo or rien
IsRestrictedAccount = IsRestrictedAccount or faux
GetPVPThisWeekStats = GetPVPThisWeekStats or function() return 0, 0 end
GetPVPLastWeekStats = GetPVPLastWeekStats or function() return 0, 0 end
GetCurrentArenaSeasonUsesTeams = GetCurrentArenaSeasonUsesTeams or faux
CanBeRaidTarget = CanBeRaidTarget or faux
NUM_LE_LFG_CATEGORYS = NUM_LE_LFG_CATEGORYS or 6
GetLFGMode = GetLFGMode or rien
-- Nom d'un joueur sans royaume quand il est du sien (un seul royaume ici) ; la discussion 4.4 l'applique a chaque message.
Ambiguate = Ambiguate or function(nom) if type(nom) ~= "string" then return nom end return (nom:match("^([^%-]+)") or nom) end
-- Fonctions C_* de la discussion 4.4 (relevees par le test `tsk1301_la_discussion_a_ses_fonctions`).
C_ChatInfo = C_ChatInfo or {}
C_ChatInfo.IsChatLineCensored = C_ChatInfo.IsChatLineCensored or faux
C_ChatInfo.GetNumActiveChannels = C_ChatInfo.GetNumActiveChannels or function() return 0 end
C_ChatInfo.ReportServerLag = C_ChatInfo.ReportServerLag or rien
-- Constantes d'inventaire absentes de la doc d'API (Constants.lua en tire NUM_BAG_SLOTS...) : valeurs de Cataclysm.
Constants.InventoryConstants = Constants.InventoryConstants or {}
for k, v in pairs({ NumBagSlots = 4, NumGenericBankSlots = 28, NumBankBagSlots = 7, NumReagentBagSlots = 0, MaxNumEquippedBags = 4 }) do
    if Constants.InventoryConstants[k] == nil then Constants.InventoryConstants[k] = v end
end
-- TSK-1297 : fiche du personnage, grimoire, quetes.
C_CVar.GetCVarBitfield = C_CVar.GetCVarBitfield or function(nom, i)
    local v = tonumber(GetCVar and GetCVar(nom) or 0) or 0
    return math.floor(v / 2 ^ (i - 1)) % 2 == 1
end
C_CVar.SetCVarBitfield = C_CVar.SetCVarBitfield or function(nom, i, oui)
    local v = tonumber(GetCVar and GetCVar(nom) or 0) or 0
    local bit = 2 ^ (i - 1)
    local a = math.floor(v / bit) % 2 == 1
    if oui and not a then v = v + bit elseif not oui and a then v = v - bit end
    if SetCVar then SetCVar(nom, tostring(v)) end
end
C_CVar.GetCVarBool = C_CVar.GetCVarBool or function(nom) local v = GetCVar and GetCVar(nom) return v ~= nil and v ~= "0" and v ~= "" end
C_Spell = C_Spell or {}
C_Spell.TargetSpellReplacesBonusTree = C_Spell.TargetSpellReplacesBonusTree or faux
GetProfessions = GetProfessions or rien
GetQuestTagInfo = GetQuestTagInfo or rien
-- Constantes LE_* du moteur 4.4 (aucun fichier Lua ne les pose).
LE_UNIT_STAT_STRENGTH, LE_UNIT_STAT_AGILITY, LE_UNIT_STAT_STAMINA, LE_UNIT_STAT_INTELLECT, LE_UNIT_STAT_SPIRIT = 1, 2, 3, 4, 5
-- `GetNetStats` 4.4 : entrant, sortant, latence du royaume, latence du monde (3.3.5 : trois valeurs).
if GetNetStats and not __QUEST3D_GETNETSTATS_335__ then
    __QUEST3D_GETNETSTATS_335__ = GetNetStats
    GetNetStats = function() local e, s, l, m = __QUEST3D_GETNETSTATS_335__() l = l or 0 return e or 0, s or 0, l, m or l end
end
GetMaxBattlefieldID = GetMaxBattlefieldID or function() return MAX_BATTLEFIELD_QUEUES or 3 end
GetPartyLFGID = GetPartyLFGID or rien
RequestGuildPartyState = RequestGuildPartyState or rien
RaidProfileExists = RaidProfileExists or faux
-- Valeurs dont l'affichage depend (avant les bouchons generiques).
GetUnitMaxHealthModifier = GetUnitMaxHealthModifier or function() return 1 end
-- Part des degats d'une ecole resistee (Cataclysm : resistance / (resistance + 400 + 85 x niveau au-dela de 80,
-- 5 x niveau en deca), en pourcentage). shortcut: formule du joueur contre une cible de son niveau.
ResistancePercent = ResistancePercent or function(resistance, niveau)
    resistance, niveau = tonumber(resistance) or 0, tonumber(niveau) or 1
    local k = niveau > 80 and (400 + 85 * (niveau - 80)) or (5 * niveau)
    return resistance / (resistance + k) * 100
end
GetUnitHealthModifier = GetUnitHealthModifier or function() return 1 end
if GetBattlefieldPortExpiration and not __QUEST3D_PORT_335__ then
    __QUEST3D_PORT_335__ = GetBattlefieldPortExpiration
    GetBattlefieldPortExpiration = function(i) return __QUEST3D_PORT_335__(i) or 0 end
end
-- Noms d'emplacements en capitales (`SHOULDERSLOT`, `TRANSMOG_SLOTS`) : l'hote 3.3.5 ne connait que `ShoulderSlot`.
if GetInventorySlotInfo and not __QUEST3D_SLOTS_335__ then
    __QUEST3D_SLOTS_335__ = GetInventorySlotInfo
    local noms = {}
    for _, n in ipairs({ "AmmoSlot", "HeadSlot", "NeckSlot", "ShoulderSlot", "ShirtSlot", "ChestSlot", "WaistSlot", "LegsSlot", "FeetSlot", "WristSlot", "HandsSlot", "Finger0Slot", "Finger1Slot", "Trinket0Slot", "Trinket1Slot", "BackSlot", "MainHandSlot", "SecondaryHandSlot", "RangedSlot", "TabardSlot", "Bag0Slot", "Bag1Slot", "Bag2Slot", "Bag3Slot" }) do noms[n:upper()] = n end
    GetInventorySlotInfo = function(nom, ...)
        local a, b, c = __QUEST3D_SLOTS_335__(nom, ...)
        if a == nil and type(nom) == "string" and noms[nom:upper()] then return __QUEST3D_SLOTS_335__(noms[nom:upper()], ...) end
        return a, b, c
    end
end
-- `StaticPopupDialogs` sert avant `Blizzard_StaticPopup` (discussion, reglages) ; celui-ci repart d'une table vide :
-- les fenetres deja declarees sont remises a la fin du montage (`hud_cata::FIN_DU_CHARGEMENT`).
__QUEST3D_POPUPS_PRECOCES__ = __QUEST3D_POPUPS_PRECOCES__ or {}
StaticPopupDialogs = StaticPopupDialogs or __QUEST3D_POPUPS_PRECOCES__
UnitHPPerStamina = UnitHPPerStamina or function() return 10 end
GetBattlefieldPortExpiration = GetBattlefieldPortExpiration or zero_
-- Difficulte d'instance : nom, type, est-heroique, est-defi, affiche-heroique, affiche-mythique, groupe-minimum.
GetDifficultyInfo = GetDifficultyInfo or function(id)
    local n = ({ [1] = "Normal", [2] = "Heroique", [3] = "10 joueurs", [4] = "25 joueurs", [5] = "10 joueurs (heroique)", [6] = "25 joueurs (heroique)" })[id]
    if not n then return nil end
    return n, (id <= 2) and "party" or "raid", id == 2 or id == 5 or id == 6, false, false, false, nil
end
-- TSK-1300 : autres tables de constantes absentes de la doc d'API. Monnaies aux identifiants de Cataclysm
-- (le serveur envoie 395 pour la Justice) : honneur 392, conquete 390, plafonds de conquete arene 483 et champ 484.
local function constantes(nom, t)
    Constants[nom] = Constants[nom] or {}
    for k, v in pairs(t) do if Constants[nom][k] == nil then Constants[nom][k] = v end end
end
constantes("CurrencyConsts", { CLASSIC_HONOR_CURRENCY_ID = 392, CLASSIC_ARENA_POINTS_CURRENCY_ID = 1900, CONQUEST_POINTS_CURRENCY_ID = 390, CONQUEST_ARENA_META_CURRENCY_ID = 483, CONQUEST_BG_META_CURRENCY_ID = 484 })
constantes("QuestWatchConsts", { MAX_QUEST_WATCHES = 25 })
constantes("MoneyFormattingConstants", { GOLD_REWARD_THRESHOLD_TO_HIDE_COPPER = 10 })
constantes("AuctionConstants", { DEFAULT_AUCTION_PRICE_MULTIPLIER = 1.5 })
constantes("CharCustomizationConstants", { NUM_CUSTOM_DISPLAY = 3, CHAR_CUSTOMIZE_CUSTOM_DISPLAY_OPTION_FIRST = 0 })
-- TSK-1296 : l'API 4.4 n'a plus `nameSubtext` (2e retour de UnitCastingInfo/UnitChannelInfo) ni `rank` (2e retour de
-- UnitAura/UnitBuff/UnitDebuff) ; l'hote rend l'ordre 3.3.5. Sans cela, startTime recevait une chaine et duration nil.
local function sans_le_deuxieme(f) return function(...) local function sauter(a, _, ...) return a, ... end return sauter(f(...)) end end
-- Aura 4.4 : nom, icone, piles, type, duree, expiration, lanceur, volable, (3.3.5 : consolidable), sort, puis
-- peutAppliquer, chefDeRencontre, parLeJoueur, plaquesPourTous, timeMod (1 : le BuffFrame divise par lui).
local function aura_4_4(f)
    return function(...)
        local nom, _, icone, piles, genre, duree, expiration, lanceur, volable, conso, sort = f(...)
        if not nom then return nil end
        return nom, icone, piles, genre, duree, expiration, lanceur, volable, conso, sort, false, false, lanceur == "player", false, 1
    end
end
for _, nom in ipairs({ "UnitCastingInfo", "UnitChannelInfo", "UnitAura", "UnitBuff", "UnitDebuff" }) do
    if rawget(_G, nom) and not rawget(_G, "__QUEST3D_335_" .. nom) then
        rawset(_G, "__QUEST3D_335_" .. nom, _G[nom])
        _G[nom] = nom:find("^UnitC") and sans_le_deuxieme(_G[nom]) or aura_4_4(_G[nom])
    end
end
-- TSK-1300 : `Enum.CharCustomizationType` (retouche, creation) absent de la doc d'API 4.4 ; valeurs du client recent.
Enum.CharCustomizationType = Enum.CharCustomizationType or { Skin = 0, Face = 1, FacialHair = 2, Hair = 3, HairColor = 4, CustomOptionTattoo = 5, CustomOptionHorn = 6, CustomOptionFacewear = 7, CustomOptionTattooColor = 8 }
Enum.CharCustomizationTypeMeta = Enum.CharCustomizationTypeMeta or { MinValue = 0, MaxValue = 8, NumValues = 9 }
-- TSK-1296 (journal en jeu) : heure du calendrier, cote d'arene sans equipe, profils de raid.
C_DateAndTime = C_DateAndTime or {}
C_DateAndTime.GetCurrentCalendarTime = function()
    local d = date("*t")
    return { year = d.year, month = d.month, monthDay = d.day, weekday = d.wday, hour = d.hour, minute = d.min }
end
-- Cote personnelle 4.4 (12 valeurs) : rien de joue, rang 0.
GetPersonalRatedInfo = function() return 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0 end
GetNumRaidProfiles = GetNumRaidProfiles or function() return 1 end
GetRaidProfileName = GetRaidProfileName or function(i) if i == 1 then return DEFAULT_CUF_PROFILE_NAME or "Primary" end end
CreateNewRaidProfile = CreateNewRaidProfile or rien
SaveRaidProfileCopy = SaveRaidProfileCopy or rien
RaidProfileHasUnsavedChanges = RaidProfileHasUnsavedChanges or faux
DeleteRaidProfile = DeleteRaidProfile or rien
GetRaidProfileOption = GetRaidProfileOption or faux
GetRaidProfileFlattenedOptions = GetRaidProfileFlattenedOptions or function() return {} end
-- Position automatique (premier retour vrai) : le cadre de raid se place seul.
GetRaidProfileSavedPosition = GetRaidProfileSavedPosition or function() return true end
-- Echelle de rendu (options graphiques 4.4).
GetMinRenderScale = GetMinRenderScale or function() return 0.33 end
GetMaxRenderScale = GetMaxRenderScale or function() return 2 end
RaidProfileExists = function(n) return n == (DEFAULT_CUF_PROFILE_NAME or "Primary") end
GetActiveRaidProfile = GetActiveRaidProfile or function() return DEFAULT_CUF_PROFILE_NAME or "Primary" end
-- TSK-1284 : `Classic\InterfaceOverrides.lua` manque dans le client 4.4 (le XML le reference) : la table qu'il
-- definit, sans reglages propres a Classic (chaque fonction ne fait rien ; `RunSettingsCallback` appelle le rappel).
InterfaceOverrides = InterfaceOverrides or setmetatable({ RunSettingsCallback = function(f) if f then f() end end }, { __index = function() return rien end })
-- TSK-1296 (journal en jeu) : metatable des boutons (cadres proteges), taille physique de l'ecran (PixelUtil).
GetButtonMetatable = GetButtonMetatable or function() return getmetatable(CreateFrame("Button")) end
GetFrameMetatable = GetFrameMetatable or function() return getmetatable(CreateFrame("Frame")) end
GetPhysicalScreenSize = GetPhysicalScreenSize or function() return UIParent:GetWidth(), UIParent:GetHeight() end
-- Recompenses d'un champ de bataille aleatoire (honneur, XP, objet, monnaies) : rien de connu ici.
C_PvP = C_PvP or {}
C_PvP.GetRandomBGRewards = function() return 0, 0, 0, {} end
C_PvP.GetRandomBGLossRewards = function() return 0, 0, 0, {} end
-- Synthese vocale (reglages de la discussion) : debit 0, volume 100.
C_TTSSettings = C_TTSSettings or {}
C_TTSSettings.GetSpeechRate = function() return 0 end
C_TTSSettings.GetSpeechVolume = function() return 100 end
-- Avant l'entree en jeu, les OnUpdate de WorldFrame et UIParent tournent avant les addons qui posent ces noms.
STATICPOPUP_NUMDIALOGS = STATICPOPUP_NUMDIALOGS or 4
FCF_OnUpdate = FCF_OnUpdate or rien
MIRRORTIMER_NUMTIMERS = MIRRORTIMER_NUMTIMERS or 3
PVPTimerFrame_OnUpdate = PVPTimerFrame_OnUpdate or rien
HelpOpenWebTicketButton_OnUpdate = HelpOpenWebTicketButton_OnUpdate or rien
-- `Localization.lua` (dernier fichier de l'addon des hauts faits) les pose apres un OnLoad qui s'en sert deja.
AchievementFrameSummary_LocalizeButton = AchievementFrameSummary_LocalizeButton or rien
AchievementButton_LocalizeMiniAchievement = AchievementButton_LocalizeMiniAchievement or rien
AchievementButton_LocalizeProgressBar = AchievementButton_LocalizeProgressBar or rien
AchievementButton_LocalizeMetaAchievement = AchievementButton_LocalizeMetaAchievement or rien
AchievementFrame_LocalizeCriteria = AchievementFrame_LocalizeCriteria or rien
AchievementCategoryButton_Localize = AchievementCategoryButton_Localize or rien
-- `ItemTextFrame` (addon a la demande) est lu par l'OnUpdate de WorldFrame avant d'exister.
ItemTextFrame = ItemTextFrame or CreateFrame("Frame", "ItemTextFrame", nil)
ItemTextFrame:Hide()
-- TSK-1297 : grimoire 4.4 (`GetSpellBookItem*`) sur celui de l'hote (`GetSpellName`, `GetSpellTexture`,
-- `GetSpellLink`, memes emplacements). Type « SPELL » ; l'identifiant est lu dans le lien du sort.
GetSpellBookItemName = GetSpellBookItemName or function(i, livre) return GetSpellName(i, livre) end
GetSpellBookItemTexture = GetSpellBookItemTexture or function(i, livre) return GetSpellTexture(i, livre) end
GetSpellBookItemInfo = GetSpellBookItemInfo or function(i, livre)
    local lien = GetSpellLink and GetSpellLink(i, livre)
    local id = lien and tonumber(lien:match("spell:(%d+)"))
    if not id then return nil end
    return (livre == "pet" or livre == BOOKTYPE_PET) and "PETACTION" or "SPELL", id
end
-- TSK-1300 : `GetCurrencyListInfo` 4.4 : nom, en-tete, deplie, inutilise, suivi, quantite, icone, maximum,
-- plafond hebdomadaire, quantite de la semaine, (inconnu), objet. Le 3.3.5 a `extraCurrencyType` avant l'icone.
if GetCurrencyListInfo and not __QUEST3D_335_GetCurrencyListInfo then
    __QUEST3D_335_GetCurrencyListInfo = GetCurrencyListInfo
    GetCurrencyListInfo = function(i)
        local nom, entete, deplie, inutilise, suivi, quantite, _, icone, objet = __QUEST3D_335_GetCurrencyListInfo(i)
        if not nom then return nil end
        return nom, entete, deplie, inutilise, suivi, quantite, icone, 0, false, 0, nil, objet
    end
end
-- TSK-1298 : `C_FriendList` 4.4 sur l'API sociale de l'hote (memes noms en global ; amis et « Qui » en tables 4.4).
C_FriendList = C_FriendList or {}
do
    local F = C_FriendList
    local function ami(nom, niveau, classe, zone, connecte, statut, note)
        if not nom then return nil end
        return { name = nom, level = niveau, className = classe, area = zone, connected = connecte and true or false,
            afk = statut == "<AFK>", dnd = statut == "<DND>", notes = note, guid = nil, mobile = false }
    end
    F.GetFriendInfo = function(n) return ami(GetFriendInfo(n)) end
    F.GetFriendInfoByIndex = F.GetFriendInfo
    F.GetNumOnlineFriends = function() local n, e = 0, 0 for i = 1, (GetNumFriends and GetNumFriends() or 0) do n = n + 1 if select(5, GetFriendInfo(i)) then e = e + 1 end end return e end
    F.GetNumFriends = function() return GetNumFriends and GetNumFriends() or 0 end
    F.GetWhoInfo = function(i)
        local nom, guilde, niveau, race, classe, zone, fichier = GetWhoInfo(i)
        if not nom then return nil end
        return { fullName = nom, fullGuildName = guilde, level = niveau, raceStr = race, classStr = classe, area = zone, filename = fichier, gender = 2 }
    end
    F.IsFriend = function(guid) return false end
    F.IsOnIgnoredList = function(guid) return false end
    F.AddOrRemoveFriend = function(nom) if F.GetFriendInfo(nom) then RemoveFriend(nom) else AddFriend(nom) end end
    F.AddOrDelIgnore = function(nom) for i = 1, GetNumIgnores() do if GetIgnoreName(i) == nom then return DelIgnore(nom) end end AddIgnore(nom) end
    F.DelIgnoreByIndex = function(i) DelIgnore(i) end
    F.RemoveFriendByIndex = function(i) RemoveFriend(i) end
    F.SetWhoToUi = function(v) if SetWhoToUI then SetWhoToUI(v) end end
    -- Le reste porte le nom de la fonction 3.3.5 (`GetNumWhoResults`, `SendWho`, `GetIgnoreName`...).
end
-- TSK-1299 : coordonnees d'une icone de `Interface\Minimap\POIIcons` (16 icones de 16 px par ligne de 256 px),
-- comme `WorldMap_GetPOITextureCoords` du 3.3.5.
C_Minimap = C_Minimap or {}
C_Minimap.GetPOITextureCoords = function(i)
    i = tonumber(i) or 0
    local x, y = (i % 16) / 16, math.floor(i / 16) / 16
    return x, x + 1 / 16, y, y + 1 / 16
end
-- TSK-1299 : classes par identifiant (menu des classes du journal des rencontres, butins, objets d'heritage).
local FICHIERS_DE_CLASSE = { "WARRIOR", "PALADIN", "HUNTER", "ROGUE", "PRIEST", "DEATHKNIGHT", "SHAMAN", "MAGE", "WARLOCK", nil, "DRUID" }
C_CreatureInfo = C_CreatureInfo or {}
C_CreatureInfo.GetClassInfo = function(id)
    local fichier = FICHIERS_DE_CLASSE[id]
    if not fichier then return nil end
    local nom = (LOCALIZED_CLASS_NAMES_MALE and LOCALIZED_CLASS_NAMES_MALE[fichier]) or fichier
    return { className = nom, classFile = fichier, classID = id }
end
-- `UnitClass` 4.4 rend aussi l'identifiant de classe (3e valeur) ; l'hote 3.3.5 s'arrete au fichier.
if UnitClass and not __QUEST3D_335_UnitClass then
    __QUEST3D_335_UnitClass = UnitClass
    local par_fichier = {}
    for i, f in pairs(FICHIERS_DE_CLASSE) do par_fichier[f] = i end
    UnitClass = function(u) local nom, fichier, id = __QUEST3D_335_UnitClass(u) return nom, fichier, id or (fichier and par_fichier[fichier]) end
end
-- Filtre de butin du journal des rencontres : 0, 0 = toutes les classes (le serveur n'a pas de filtre).
EJ_GetLootFilter = EJ_GetLootFilter or function() return 0, 0 end
GetClassInfo = GetClassInfo or function(id) local c = C_CreatureInfo.GetClassInfo(id) if c then return c.className, c.classFile, c.classID end end
-- Compte protege (authentificateur) : pas de case de sac « securisez votre compte ».
IsAccountSecured = IsAccountSecured or function() return true end
-- TSK-1301 : les sacs 4.4 (`ToggleAllBags`, `ContainerFrame`) lisent l'API 3.3.5 de l'hote par `C_Container`.
C_Container = C_Container or {}
function C_Container.GetContainerNumSlots(sac) return GetContainerNumSlots and GetContainerNumSlots(sac) or 0 end
function C_Container.GetContainerNumFreeSlots(sac) if GetContainerNumFreeSlots then return GetContainerNumFreeSlots(sac) end return 0, 0 end
function C_Container.GetContainerItemID(sac, case) return GetContainerItemID and GetContainerItemID(sac, case) end
function C_Container.GetContainerItemLink(sac, case) return GetContainerItemLink and GetContainerItemLink(sac, case) end
function C_Container.GetContainerItemInfo(sac, case)
    if not GetContainerItemInfo then return nil end
    local icone, nombre, verrou, qualite, lisible, pillable, lien = GetContainerItemInfo(sac, case)
    if not icone then return nil end
    return { iconFileID = icone, stackCount = nombre or 1, isLocked = verrou and true or false, quality = qualite, isReadable = lisible, hasLoot = pillable, hyperlink = lien, itemID = GetContainerItemID and GetContainerItemID(sac, case), hasNoValue = false, isFiltered = false, isBound = false }
end
function C_Container.UseContainerItem(...) if UseContainerItem then UseContainerItem(...) end end
function C_Container.PickupContainerItem(...) if PickupContainerItem then PickupContainerItem(...) end end
function C_Container.GetContainerItemCooldown(sac, case) if GetContainerItemCooldown then return GetContainerItemCooldown(sac, case) end return 0, 0, 1 end
function C_Container.GetBagName(sac) return GetBagName and GetBagName(sac) end
function C_Container.GetContainerItemQuestInfo(sac, case)
    local quete, id, active
    if GetContainerItemQuestInfo then quete, id, active = GetContainerItemQuestInfo(sac, case) end
    return { isQuestItem = quete and true or false, questID = id, isActive = active and true or false }
end
-- Le reste de `C_Container` porte le nom de la fonction 3.3.5 (`SetBagPortraitTexture`, `ContainerIDToInventoryID`...).
setmetatable(C_Container, { __index = function(t, k) local g = rawget(_G, k) if type(g) == "function" then return g end return bouchon(t, k) end })
C_GameRules = C_GameRules or {}
C_GameRules.IsHardcoreActive = C_GameRules.IsHardcoreActive or faux
C_AddOns = C_AddOns or {}
C_AddOns.DisableAllAddOns = C_AddOns.DisableAllAddOns or rien
C_AddOns.EnableAllAddOns = C_AddOns.EnableAllAddOns or rien
C_AddOns.GetScriptsDisallowedForBeta = C_AddOns.GetScriptsDisallowedForBeta or faux
C_Item = C_Item or {}
for _, n in ipairs({ "GetItemInfo", "GetItemSpell", "IsEquippableItem", "IsEquippedItem", "EquipItemByName", "UseItemByName" }) do
    C_Item[n] = C_Item[n] or _G[n] or rien
end
C_Spell = C_Spell or {}
C_Spell.GetSpellSubtext = C_Spell.GetSpellSubtext or GetSpellSubtext or rien
C_Texture = C_Texture or {}
C_Texture.GetTitleIconTexture = C_Texture.GetTitleIconTexture or rien
-- Valeurs par defaut 4.4 des variables que l'hote 3.3.5 ne connait pas (sinon `GetCVar` rend nil).
__QUEST3D_CVARS_44__ = { gxMonitor = "0", NamePlateVerticalScale = "1", NamePlateHorizontalScale = "1", nameplateMotion = "0", nameplateShowAll = "0" }
if GetCVar and not __QUEST3D_GETCVAR_44__ then
    __QUEST3D_GETCVAR_44__ = GetCVar
    -- Une CVar inconnue de l'hote rend nil ou "" (TSK-1296, plaques de nom en jeu) : valeur par defaut 4.4.
    GetCVar = function(nom) local v = __QUEST3D_GETCVAR_44__(nom) if v == nil or v == "" then v = __QUEST3D_CVARS_44__[nom] or v end return v end
end
C_CVar = C_CVar or {}
-- Toujours la version avec defauts 4.4 : `CvarUtil` (4.4) fait passer `GetCVar` par `C_CVar.GetCVar`.
C_CVar.GetCVar = GetCVar
-- Une variable que ni l'hote ni la table ne connaissent vaut "0" par defaut (options graphiques 4.4 : calculs sur le
-- defaut). shortcut: valeur neutre, pas celle du client ; a completer dans `__QUEST3D_CVARS_44__` si une option l'exige.
C_CVar.GetCVarDefault = function(nom) return __QUEST3D_CVARS_44__[nom] or (GetCVar and GetCVar(nom)) or "0" end
-- Environnement securise : sans objet ici.
StoreSecureReference = StoreSecureReference or rien
GetFrameMetatable = GetFrameMetatable or function() return getmetatable(CreateFrame("Frame")) end
-- Bouchon de service : une fonction qui rend une liste (`Get...Info`, `...Distributions`...) rend une liste vide,
-- les autres rendent faux (`...Data` d'un service absent : faux, comme nil pour le Lua).
local zero_ = function() return 0 end
local recharge_ = function() return 0, 0, 1 end
local function bouchon(_, nom)
    -- Un predicat d'abord : `HasActiveEntryInfo` est un booleen, pas une table d'infos (file d'attente toujours « active »).
    if type(nom) == "string" and (nom:match("^Is%u") or nom:match("^Has%u") or nom:match("^Can%u") or nom:match("^Are%u") or nom:match("^Should%u") or nom:match("^Does%u")) then return faux end
    -- Un compteur d'abord : `GetMaxNumQuests` est un nombre, pas une liste de quetes.
    if type(nom) == "string" and nom:match("^Get%a*Num") then return zero_ end
    -- TSK-1300 : un total ou un nombre (`GetCategoryTotal`, `GetCategoryCollectedCount`) rend 0.
    if type(nom) == "string" and nom:match("^Get") and (nom:match("Total$") or nom:match("Count$") or nom:match("TimeLeft$") or nom:match("Remaining$")) then return zero_ end
    -- TSK-1298 : un temps de recharge (`GetSummonFriendCooldown`) rend debut, duree, actif : rien en cours.
    if type(nom) == "string" and nom:match("Cooldown$") then return recharge_ end
    -- TSK-1299 : une liste par carte (`GetAreaPOIsForMap`, `GetVignettes`, `GetGossipPoisForUiMapID`) : table vide.
    -- Un seul identifiant (`GetInvasionForUiMapID`, `GetPoiForUiMapID`) : rien.
    if type(nom) == "string" and nom:match("^Get") and (nom:match("%a+sFor") or nom == "GetAreaPOIForMap" or (nom:match("s$") and not nom:match("[su]s$"))) then return vide end
    if type(nom) == "string" and nom:match("^Get%a+For%a*Map") then return rien end
    if type(nom) == "string" and (nom:match("Info$") or nom:match("Infos$") or nom:match("Distributions$") or nom:match("List$") or nom:match("Products$") or nom:match("Groups$") or nom:match("Choices$") or nom:match("Options$") or nom:match("Quests$") or nom:match("Layers$") or nom:match("IDs$")) then return vide end
    -- TSK-1301 : un compteur (`GetNumPendingInvites`, `GetNumMountsNeedingFanfare`) rend 0, pas faux (compare au nombre).
    if type(nom) == "string" and nom:match("^Get%a*Num") then return zero_ end
    return faux
end
C_AuthChallenge = C_AuthChallenge or setmetatable({}, { __index = bouchon })
-- TSK-1299 : `C_Calendar` 4.4 sur le calendrier 3.3.5 de l'hote (`Calendar*`) ; les retours en plusieurs valeurs
-- deviennent les tables 4.4 pour le mois, les dates bornes et l'evenement choisi.
C_Calendar = C_Calendar or {}
do
    local C = C_Calendar
    local function date_(semaine, mois, jour, annee) if mois then return { weekday = semaine, month = mois, monthDay = jour, year = annee } end end
    C.GetMonthInfo = function(decalage)
        local mois, annee, jours, premier = CalendarGetMonth(decalage or 0)
        return { month = mois, year = annee, numDays = jours, firstWeekday = premier }
    end
    C.GetMinDate = function() return date_(CalendarGetMinDate()) end
    C.GetMaxCreateDate = function() return date_(CalendarGetMaxCreateDate()) end
    C.GetDate = function() return date_(CalendarGetDate()) end
    C.GetEventIndex = function()
        local decalage, jour, index = CalendarGetEventIndex()
        if index and index > 0 then return { offsetMonths = decalage, monthDay = jour, eventIndex = index } end
    end
    -- 3.3.5 : 0 sans invitation ; 4.4 : nil (0 est vrai en Lua : toutes les cases montraient l'invitation).
    C.GetFirstPendingInvite = function(decalage, jour) local i = CalendarGetFirstPendingInvite(decalage, jour) if i and i > 0 then return i end end
    C.GetDefaultGuildFilter = function() local mn, mx, rang = CalendarDefaultGuildFilter() return { minLevel = mn, maxLevel = mx, rank = rang } end
    -- Demande les donnees au serveur (date du jour, evenements) : sans elle, le mois affiche restait janvier 2026.
    C.OpenCalendar = function() if OpenCalendar then OpenCalendar() end end
    -- Liste des types pour le menu de creation (le bouchon rendait false : `ipairs` en echec au chargement).
    C.EventGetTypesDisplayOrdered = function()
        local E = Enum.CalendarEventType
        return { { eventType = E.Raid, displayString = "CALENDAR_TYPE_RAID" }, { eventType = E.Dungeon, displayString = "CALENDAR_TYPE_DUNGEON" },
                 { eventType = E.PvP, displayString = "CALENDAR_TYPE_PVP" }, { eventType = E.Meeting, displayString = "CALENDAR_TYPE_MEETING" },
                 { eventType = E.Other, displayString = "CALENDAR_TYPE_OTHER" } }
    end
    C.ContextMenuGetEventIndex = function()
        local decalage, jour, index = CalendarContextGetEventIndex()
        if index and index > 0 then return { offsetMonths = decalage, monthDay = jour, eventIndex = index } end
    end
    -- Le reste porte le nom 3.3.5 prefixe de `Calendar` (`ContextMenu*` -> `CalendarContext*`).
    setmetatable(C, { __index = function(t, k)
        local g = rawget(_G, "Calendar" .. k:gsub("^ContextMenu", "Context"))
        if type(g) == "function" then return g end
        return bouchon(t, k)
    end })
end
setmetatable(C_FriendList, { __index = function(t, k) local g = rawget(_G, k) if type(g) == "function" then return g end return bouchon(t, k) end })
-- Cadres interdits au Lua d'addons (boutique) : de simples cadres ici.
CreateForbiddenFrame = CreateForbiddenFrame or CreateFrame
-- Un espace C_* que l'hote ne fournit pas : bouchon dont chaque fonction rend faux, nom note pour le rapport
-- (`__QUEST3D_ESPACES_ABSENTS__`) au lieu d'arreter le Lua sur un index de nil.
__QUEST3D_ESPACES_ABSENTS__ = {}
do
    local mt = getmetatable(_G) or {}
    local avant = mt.__index
    mt.__index = function(t, k)
        local v
        if type(avant) == "table" then v = avant[k] elseif type(avant) == "function" then v = avant(t, k) end
        if v ~= nil or type(k) ~= "string" or k:sub(1, 2) ~= "C_" then return v end
        __QUEST3D_ESPACES_ABSENTS__[k] = true
        local ns = setmetatable({}, { __index = bouchon })
        rawset(t, k, ns)
        return ns
    end
    setmetatable(_G, mt)
end
-- Services payants, boutique, jeton, contrat social : absents du serveur de test.
C_CharacterServices = setmetatable({}, { __index = bouchon })
-- Pas de service : pas de donnees (nil), sinon le Lua ouvre le parcours d'amelioration.
C_CharacterServices.GetCharacterServiceDisplayData = rien
C_CharacterServices.GetCharacterServiceDisplayInfo = vide
C_SharedCharacterServices = setmetatable({}, { __index = bouchon })
C_StoreSecure = setmetatable({}, { __index = bouchon })
C_StoreGlue = setmetatable({}, { __index = bouchon })
C_WowTokenPublic = setmetatable({}, { __index = bouchon })
C_WowTokenSecure = setmetatable({}, { __index = bouchon })
C_SocialContractGlue = setmetatable({}, { __index = bouchon })
C_ConfigurationWarnings = { GetConfigurationWarnings = vide, SetConfigurationWarningSeen = rien }
C_AccountServices = setmetatable({}, { __index = bouchon })
-- TSK-1297 : un espace C_* pose par l'hote ou ci-dessus sans toutes les fonctions du client 4.4 : celles qui
-- manquent prennent le bouchon (faux, table vide ou 0 selon le nom), comme un espace entierement absent.
for nom, espace in pairs(_G) do
    if type(nom) == "string" and nom:sub(1, 2) == "C_" and type(espace) == "table" then
        local mt = getmetatable(espace)
        if mt == nil then setmetatable(espace, { __index = bouchon }) elseif mt.__index == nil then mt.__index = bouchon end
    end
end
"#;

const CONSTANTES_DU_MOTEUR: &str = r#"
local version, build = ...
for i, n in ipairs({ "CLASSIC", "BURNING_CRUSADE", "WRATH_OF_THE_LICH_KING", "CATACLYSM", "MISTS_OF_PANDARIA", "WARLORDS_OF_DRAENOR",
                     "LEGION", "BATTLE_FOR_AZEROTH", "SHADOWLANDS", "DRAGONFLIGHT", "WAR_WITHIN" }) do
    _G["LE_EXPANSION_" .. n] = i - 1
end
LE_EXPANSION_LEVEL_CURRENT = LE_EXPANSION_CATACLYSM
local qualites = { "POOR", "COMMON", "UNCOMMON", "RARE", "EPIC", "LEGENDARY", "ARTIFACT", "HEIRLOOM", "WOW_TOKEN" }
for i, n in ipairs(qualites) do _G["LE_ITEM_QUALITY_" .. n] = i - 1 end
NUM_LE_ITEM_QUALITYS = Enum.ItemQualityMeta and Enum.ItemQualityMeta.NumValues or #qualites
-- shortcut: valeurs choisies localement (le moteur ne les publie pas) ; seul leur ordre sert a l'avant-jeu.
for i, n in ipairs({ "OTHER", "INTERACTED", "IN_GROUP", "GUILD", "FRIEND", "ACCOUNT_CHARACTER", "ACCOUNT_CHARACTER_SAME_REALM" }) do
    _G["LE_AUTOCOMPLETE_PRIORITY_" .. n] = i
end
for i, n in ipairs({ "LFD", "LFR", "RF", "SCENARIO", "FLEXRAID", "WORLDPVP", "BATTLEFIELD" }) do _G["LE_LFG_CATEGORY_" .. n] = i end
for i, n in ipairs({ "COMMON", "RARE", "EPIC" }) do _G["LE_WORLD_QUEST_QUALITY_" .. n] = i end
if Enum.QuestTagType then
    for n, e in pairs({ DUNGEON = "Dungeon", INVASION = "Invasion", PET_BATTLE = "PetBattle", PROFESSION = "Profession", PVP = "PvP", RAID = "Raid" }) do
        _G["LE_QUEST_TAG_TYPE_" .. n] = Enum.QuestTagType[e]
    end
end
-- shortcut: valeurs choisies localement (non publiees) ; le Lua ne s'en sert que comme cles.
LE_RELEASE_TYPE_ORIGINAL, LE_RELEASE_TYPE_CLASSIC = 0, 1
-- Enum securises de la boutique, retires de la doc : numerotes a la demande.
local function a_la_demande() local n = 0 ; return setmetatable({}, { __index = function(t, k) n = n + 1 ; rawset(t, k, n) ; return n end }) end
for _, e in ipairs({ "VasServiceType", "VasError", "StoreError", "VasPurchaseProgress", "VasQueueStatus", "PurchaseEligibility",
                     "ValueAddedServiceType", "BattlepayDisplayFlag", "BattlepayGroupDisplayType", "BattlepayProductDecorator",
                     "BattlepayProductGroupFlag", "CharacterCreateType", "CharacterCreateRaceMode", "PreviewGearType" }) do
    Enum[e] = Enum[e] or a_la_demande()
end
local maj, mineur, rev = (version or ""):match("^(%d+)%.(%d+)%.(%d+)")
local toc = maj and (tonumber(maj) * 10000 + tonumber(mineur) * 100 + tonumber(rev)) or 0
local court = maj and (maj .. "." .. mineur .. "." .. rev) or (version or "")
-- TSK-1286 : 5e valeur = version localisee (vide, comme le client), sinon la version s'affichait deux fois.
function GetBuildInfo() return court, build or "", "", toc, "", "Release", toc end
function GetClientDisplayExpansionLevel() return LE_EXPANSION_LEVEL_CURRENT end
GetExpansionLevel = GetExpansionLevel or GetClientDisplayExpansionLevel
function WasScreenFirstDisplayed() return true end
function SetWorldFrameStrata() end
function IsGMClient() return false end
Kiosk = Kiosk or { IsEnabled = function() return false end }
C_Glue = C_Glue or {}
C_Glue.IsOnGlueScreen = C_Glue.IsOnGlueScreen or function() return __QUEST3D_ECRAN_GLUE__ == true end
C_Glue.IsFirstLoadThisSession = C_Glue.IsFirstLoadThisSession or function() return true end
C_Texture = C_Texture or {}
-- shortcut: pas encore d'atlas (tables UiTextureAtlas*) : nil, comme un atlas inconnu du client.
C_Texture.GetAtlasInfo = C_Texture.GetAtlasInfo or function() return nil end
C_EventUtils = C_EventUtils or { IsEventValid = function() return true end, NotifySettingsLoaded = function() end }
C_ScriptedAnimations = C_ScriptedAnimations or { GetAllScriptedAnimationEffects = function() return {} end }
C_BattleNet = C_BattleNet or { AreHighResTexturesInstalled = function() return true end, GetFriendAccountInfo = function() return nil end, InstallHighResTextures = function() end }
C_XMLUtil = C_XMLUtil or {}
-- TSK-1354 : un gabarit sans `<Size>` a la taille de ceux dont il herite, comme chez le client. Sans cela,
-- `LFDFrameDungeonChoiceTemplate` (taille de `LFGSpecificChoiceTemplate`) donnait des lignes de hauteur 0 et
-- `ScrollBoxListView` bouclait jusqu'a sortir de la liste (erreur ligne 631, liste « Donjons specifiques » vide).
do
    local function taille_heritee(nom, vus)
        local infos = __WOW_TEMPLATE_INFOS__
        local i = infos and infos[nom]
        if not i or vus[nom] then return 0, 0 end
        vus[nom] = true
        local l, h = i.width or 0, i.height or 0
        for base in string.gmatch(i.inherits or "", "[^,%s]+") do
            if l > 0 and h > 0 then break end
            local bl, bh = taille_heritee(base, vus)
            if l <= 0 then l = bl end
            if h <= 0 then h = bh end
        end
        return l, h
    end
    C_XMLUtil.GetTemplateInfo = C_XMLUtil.GetTemplateInfo or function(nom)
        local i = __WOW_TEMPLATE_INFOS__ and __WOW_TEMPLATE_INFOS__[nom]
        if i and ((i.width or 0) <= 0 or (i.height or 0) <= 0) then i.width, i.height = taille_heritee(nom, {}) end
        return i
    end
end
-- Couleurs d'objet par qualite : globales de `Color.lua` (DB2 GlobalColor).
local couleur_de_qualite = { [0] = "ITEM_POOR_COLOR", "ITEM_STANDARD_COLOR", "ITEM_GOOD_COLOR", "ITEM_SUPERIOR_COLOR", "ITEM_EPIC_COLOR",
                             "ITEM_LEGENDARY_COLOR", "ITEM_ARTIFACT_COLOR", "ITEM_WOW_TOKEN_COLOR", "ITEM_WOW_TOKEN_COLOR" }
C_Item = C_Item or {}
C_Item.GetItemQualityColor = C_Item.GetItemQualityColor or function(q)
    local c = _G[couleur_de_qualite[q] or ""]
    if type(c) == "table" and c.GetRGB then local r, g, b = c:GetRGB() ; return r, g, b, c.GenerateHexColor and c:GenerateHexColor() or "ffffffff" end
    return 1, 1, 1, "ffffffff"
end
"#;

/// TSK-1301 : `GlobalStrings` garde les echappements Lua (`\n`, `\32` pour une espace : « %s dit :\32%s »).
fn sans_echappements(texte: &str) -> String {
    let mut sortie = String::with_capacity(texte.len());
    let mut it = texte.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\\' {
            sortie.push(c);
            continue;
        }
        match it.peek().copied() {
            Some('n') => { it.next(); sortie.push('\n'); }
            Some('t') => { it.next(); sortie.push('\t'); }
            Some(e @ ('\\' | '"' | '\'')) => { it.next(); sortie.push(e); }
            Some(d) if d.is_ascii_digit() => {
                let mut n = 0u32;
                for _ in 0..3 {
                    match it.peek().and_then(|c| c.to_digit(10)) {
                        Some(v) => { n = n * 10 + v; it.next(); }
                        None => break,
                    }
                }
                sortie.push(char::from_u32(n).unwrap_or('?'));
            }
            _ => sortie.push('\\'),
        }
    }
    sortie
}

/// TSK-1282 : le socle de l'interface moderne, avant ses addons : chaines globales, `C_UIColor` (couleurs du client),
/// `Enum`/`Constants` generes depuis la doc d'API du client (lue par `lire`), constantes et fonctions du moteur.
pub fn installer_le_socle(lua: &Lua, lire: &Lecteur, socle: &Socle) -> LuaResult<SocleInstalle> {
    let g = lua.globals();
    for (cle, texte) in &socle.chaines {
        g.set(cle.as_str(), sans_echappements(texte))?;
    }
    let couleurs = lua.create_table()?;
    for (i, (tag, argb)) in socle.couleurs.iter().enumerate() {
        let c = lua.create_table()?;
        for (nom, decalage) in [("r", 16), ("g", 8), ("b", 0), ("a", 24)] {
            c.set(nom, ((argb >> decalage) & 0xFF) as f64 / 255.0)?;
        }
        let e = lua.create_table()?;
        e.set("baseTag", tag.as_str())?;
        e.set("color", c)?;
        couleurs.set(i + 1, e)?;
    }
    g.set("__QUEST3D_COULEURS__", couleurs)?;
    g.set("__QUEST3D_ECRAN_GLUE__", socle.ecran_glue)?;
    lua.load("C_UIColor = C_UIColor or {} ; C_UIColor.GetColors = function() return __QUEST3D_COULEURS__ end").exec()?;
    let sources = lua.create_table()?;
    if let Some(info) = lire_le_toc(DOC_API, SAVEURS_CATA, TYPE_DE_JEU_CATA, lire) {
        let dossier = info.directory.to_string_lossy().into_owned();
        for f in &info.files {
            if let Some(o) = lire(&format!("{dossier}\\{f}")) {
                sources.push(lua.create_string(&o)?)?;
            }
        }
    }
    let (enums, constantes): (usize, usize) = lua.load(GENERATEUR).set_name("socle_enum").call(sources)?;
    let build = socle.version.rsplit('.').next().unwrap_or("").to_string();
    lua.load(CONSTANTES_DU_MOTEUR).set_name("socle_moteur").call::<()>((socle.version.as_str(), build))?;
    lua.load(SERVICES_ABSENTS).set_name("socle_services").exec()?;
    for ligne in CONSTANTES_DU_MOTEUR_4_4.lines().filter(|l| !l.starts_with('#')) {
        if let Some((nom, v)) = ligne.split_once('=') {
            if lua.globals().raw_get::<LuaValue>(nom)?.is_nil() {
                lua.globals().raw_set(nom, v.trim().parse::<i64>().unwrap_or(0))?;
            }
        }
    }
    lua.load(BOUCHONS_DU_MOTEUR).set_name("socle_bouchons").call::<()>(FONCTIONS_DU_MOTEUR_4_4)?;
    Ok(SocleInstalle { enums, constantes, chaines: socle.chaines.len(), couleurs: socle.couleurs.len() })
}

/// TSK-1297 : fonctions globales du moteur 4.4 que l'interface appelle et que l'hote n'a pas (liste relevee).
const FONCTIONS_DU_MOTEUR_4_4: &str = include_str!("fonctions_moteur_4_4.txt");
/// Constantes `LE_*` du moteur 4.4 (`NOM=valeur`), posees seulement si absentes.
const CONSTANTES_DU_MOTEUR_4_4: &str = include_str!("constantes_moteur_4_4.txt");

/// Bouchon de chaque fonction de la liste encore absente, type par son nom : un compteur rend 0, un predicat
/// (`Is`, `Has`, `Can`...) rend faux, le reste rien. Sans lui, un seul appel arretait tout le script d'une
/// fenetre (fiche du personnage, journal des rencontres...). Les noms poses sont notes dans
/// `__QUEST3D_FONCTIONS_BOUCHEES__` pour le rapport. shortcut: une fonction dont l'affichage depend de sa
/// valeur doit recevoir une vraie implementation (au-dessus, dans `SERVICES_ABSENTS`, ou dans l'hote).
const BOUCHONS_DU_MOTEUR: &str = r##"
local liste = ...
__QUEST3D_FONCTIONS_BOUCHEES__ = {}
local function zero() return 0 end
local function faux() return false end
local function rien() end
for global in liste:gmatch("[^\n]+") do
    local nom = global
    if nom:sub(1, 1) ~= "#" and rawget(_G, nom) == nil then
        local f = rien
        -- `EJ_GetNumLoot` se classe comme `GetNumLoot`.
        local nom = nom:gsub("^%u+_", "")
        local valeur = nom:match("^GetNum") or nom:match("Num%a*s$")
        for _, m in ipairs({ "Count", "Total", "Modifier", "Power", "Chance", "Percent", "Bonus", "Rating", "Expiration", "Cost", "Rate", "Level", "Duration", "Time", "Speed", "Regen", "Mastery", "Haste", "Crit", "Penetration", "Damage", "Points", "Rank", "Value" }) do
            if nom:match("^Get") and nom:find(m) then valeur = true end
        end
        if nom:match("Cooldown$") then f = function() return 0, 0, 1 end
        -- Une liste (`GetSpellConfirmationPromptsInfo`) : table vide.
        elseif nom:match("sInfo$") then f = function() return {} end
        elseif valeur then f = zero
        elseif nom:match("^Is%u") or nom:match("^Has%u") or nom:match("^Can%u") or nom:match("^Are%u") or nom:match("^Should%u") or nom:match("^Does%u") then f = faux end
        rawset(_G, global, f)
        __QUEST3D_FONCTIONS_BOUCHEES__[#__QUEST3D_FONCTIONS_BOUCHEES__ + 1] = global
    end
end
"##;

/// TSK-1281 : a appeler une fois avant l'interface moderne.
/// * Un cadre nu par type : le prototype d'un type prend les methodes du premier cadre cree (TSK-936) ; sans
///   cela, le premier Button a mixin les donnerait a tous les Button.
/// * `CreateFrame` du Lua accepte un type intrinseque (`CreateFrame("DropdownButton")`).
pub fn preparer(lua: &Lua) -> LuaResult<()> {
    lua.load(
        r#"
        -- TSK-1283 : une methode de reglage de l'API moderne absente de l'hote (`SetMotionScriptsWhileDisabled`...)
        -- ne fait rien, comme un reglage sans effet visible ici ; son nom est note pour le rapport. Les lectures
        -- (Get*, Is*...) restent absentes : les inventer changerait la logique du Lua.
        __QUEST3D_METHODES_ABSENTES__ = {}
        -- TSK-1297 : et une action du moteur sans retour (`Minimap:UpdateBlips`, `HelpBrowser:NavigateHome`).
local prefixes = { "Set", "Enable", "Disable", "Register", "Unregister", "Clear", "Lock", "Unlock", "Update", "Navigate", "Refresh", "Stop", "Start", "Play", "Draw", "Add", "Finalize" }
        function reglages_absents(index)
            local mt = getmetatable(index) or {}
            if mt.__quest3d_reglages then return end
            local avant = mt.__index
            mt.__quest3d_reglages = true
            mt.__index = function(t, k)
                local v
                if type(avant) == "table" then v = avant[k] elseif type(avant) == "function" then v = avant(t, k) end
                if v ~= nil or type(k) ~= "string" then return v end
                for _, p in ipairs(prefixes) do
                    if k:sub(1, #p) == p then
                        __QUEST3D_METHODES_ABSENTES__[k] = true
                        return function() end
                    end
                end
            end
            setmetatable(index, mt)
        end
        for _, t in ipairs({ "Frame", "Button", "CheckButton", "EditBox", "ScrollFrame", "Slider", "StatusBar", "Model",
                             "PlayerModel", "DressUpModel", "Cooldown", "MessageFrame", "ScrollingMessageFrame", "GameTooltip",
                             "SimpleHTML", "ColorSelect", "MovieFrame", "Minimap", "Browser", "ModelScene", "UnitPositionFrame", "QuestPOIFrame",
    "FogOfWarFrame", "ArchaeologyDigSiteFrame", "TabardModel", "CinematicModel", "Checkout", "EventFrame" }) do
            local ok, cadre = pcall(CreateFrame, t)
            -- TSK-1282 : methodes de cadre de l'API moderne absentes de l'hote 3.3.5 (prototype du type).
            local index = ok and getmetatable(cadre) and getmetatable(cadre).__index
            if type(index) == "table" then
                index.RegisterForMouse = index.RegisterForMouse or function() end
                index.SetHideIfUnscrollable = index.SetHideIfUnscrollable or function(self, v) self.hideIfUnscrollable = v end
                index.SetTextToFit = index.SetTextToFit or function(self, texte) if self.SetText then self:SetText(texte) end end
                index.SetHideTrackIfThumbExceedsTrack = index.SetHideTrackIfThumbExceedsTrack or function(self, v) self.hideTrack = v end
                -- Ordre de tabulation des zones de saisie : sans effet ici.
                index.AddToTabCategory = index.AddToTabCategory or function() end
                -- `RegisterUnitEvent(evenement, unite1, unite2)` (4.x) : abonnement simple ; shortcut: le filtre par unite
                -- n'est pas applique (le cadre recoit l'evenement de toutes les unites), a faire si un cadre s'en trouble.
                index.RegisterUnitEvent = index.RegisterUnitEvent or function(self, e) return self:RegisterEvent(e) end
                -- shortcut: pas de lecteur des films 4.4 ; `MovieFrame_PlayMovie` referme alors l'ecran du film, a brancher
                -- sur movie_player si la cinematique d'introduction est voulue.
                index.StartMovie = index.StartMovie or function() return false end
                index.StopMovie = index.StopMovie or function() end
                -- TSK-1299 (carte du monde) : survol des unites sur la carte, focus de la souris, chargement des
                -- textures (toujours charge ici : la texture se lit a l'affichage).
                index.GetMouseOverUnits = index.GetMouseOverUnits or function() end
                index.IsObjectLoaded = index.IsObjectLoaded or function() return true end
                -- TSK-1300 : apparence portee par un emplacement du mannequin (transmogrification) : aucune ici.
                index.GetItemModifiedAppearanceID = index.GetItemModifiedAppearanceID or function() return nil end
                reglages_absents(index)
            end
        end
        -- Le prototype des chaines de police (regions, hors CreateFrame).
        local ok, texte = pcall(function() return CreateFrame("Frame"):CreateFontString() end)
        local index = ok and getmetatable(texte) and getmetatable(texte).__index
        if type(index) == "table" then
            reglages_absents(index)
            index.SetTextToFit = index.SetTextToFit or function(self, t) self:SetText(t) end
            -- shortcut: pas de mesure de troncature ; le texte est dit entier.
            index.IsTruncated = index.IsTruncated or function() return false end
        end
        -- TSK-1283 : comme le client, un gabarit se retrouve a la casse pres (`WoWClassicScrollBar` demande par le
        -- Lua, `WowClassicScrollBar` declare par le XML).
        _G.__WOW_TEMPLATES__ = _G.__WOW_TEMPLATES__ or {}
        setmetatable(_G.__WOW_TEMPLATES__, { __index = function(t, k)
            if type(k) ~= "string" then return nil end
            local bas = k:lower()
            for nom, f in pairs(t) do
                if type(nom) == "string" and nom:lower() == bas then rawset(t, k, f) ; return f end
            end
        end })
        -- TSK-1296 : methodes de cadre de l'API 4.4 absentes de l'hote 3.3.5, posees par `CreateFrame` sur chaque cadre.
        __QUEST3D_METHODES_MODERNES__ = {
            -- shortcut: le filtre par unite n'est pas applique (le cadre recoit l'evenement de toutes les unites).
            RegisterUnitEvent = function(self, e) return self:RegisterEvent(e) end,
            AddToTabCategory = function() end,
            SetHideIfUnscrollable = function(self, v) self.hideIfUnscrollable = v end,
            SetHideTrackIfThumbExceedsTrack = function(self, v) self.hideTrack = v end,
            SetTextToFit = function(self, t) if self.SetText then self:SetText(t) end end,
            IsTruncated = function() return false end,
            StartMovie = function() return false end,
            StopMovie = function() end,
            -- Appeles par l'`OnLoad` de gabarits (menu deroulant, repere de groupe sur la carte), avant le prototype du type.
            RegisterForMouse = function() end,
            SetPlayerPingTexture = function() end,
        }
        _G.__WOW_INTRINSIQUES__ = _G.__WOW_INTRINSIQUES__ or {}
        -- TSK-1283 : l'hote retrouve le champ qui a le focus par son nom dans `_G` ; les champs 4.4 sont anonymes
        -- (`AnonymousFrame_0x...`). Ils sont donc retrouvables par ce nom (table faible, sans entree dans `_G`).
        local anonymes = setmetatable({}, { __mode = "v" })
        do
            local mt = getmetatable(_G) or {}
            local avant = mt.__index
            mt.__index = function(t, k)
                local v
                if type(avant) == "table" then v = avant[k] elseif type(avant) == "function" then v = avant(t, k) end
                if v == nil and type(k) == "string" and k:sub(1, 15) == "AnonymousFrame_" then return anonymes[k] end
                return v
            end
            setmetatable(_G, mt)
        end
        local creer = CreateFrame
        function CreateFrame(t, nom, parent, gabarits, ...)
            local base = _G.__WOW_INTRINSIQUES__[t]
            -- TSK-1299 : le type se donne sans casse (`"DROPDOWNBUTTON"` pour `DropdownButton`, carte du monde).
            if not base and type(t) == "string" then
                for k, b in pairs(_G.__WOW_INTRINSIQUES__) do
                    if k:lower() == t:lower() then t, base = k, b break end
                end
            end
            if base then
                gabarits = gabarits and (t .. ", " .. gabarits) or t
                t = base
            end
            local cadre = creer(t, nom, parent, gabarits, ...)
            if not nom and type(cadre) == "table" and cadre.name then anonymes[cadre.name] = cadre end
            return cadre
        end
        "#,
    )
    .set_name("interface_moderne_preparer")
    .exec()
}

/// Execute les fichiers de l'addon dans l'ordre du TOC ; comme le client, une erreur n'arrete pas la suite.
pub fn executer_l_addon(lua: &Lua, info: &AddonInfo, lire: &Lecteur) -> LuaResult<Bilan> {
    let table = lua.create_table()?;
    let mut bilan = Bilan::default();
    let dossier = info.directory.to_string_lossy().into_owned();
    for f in &info.files {
        executer_un_fichier(lua, &info.name, &format!("{dossier}\\{f}"), lire, &table, &mut bilan)?;
    }
    Ok(bilan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn lecteur(fichiers: &[(&str, &str)]) -> Lecteur {
        let m: HashMap<String, Vec<u8>> = fichiers.iter().map(|(n, c)| (normaliser(n).to_ascii_lowercase(), c.as_bytes().to_vec())).collect();
        Arc::new(move |n: &str| m.get(&normaliser(n).to_ascii_lowercase()).cloned())
    }

    /// TSK-1354 : `C_XMLUtil.GetTemplateInfo` d'un gabarit sans `<Size>` rend la taille de celui dont il herite
    /// (`LFDFrameDungeonChoiceTemplate` < `LFGSpecificChoiceTemplate`, 295 x 16).
    #[test]
    fn tsk1354_la_taille_d_un_gabarit_vient_de_ses_bases() {
        let e = crate::LuaEngine::new().unwrap();
        let lua = crate::framexml::Compilateur::compiler_moderne(r#"<Ui><Frame name="BaseLigne" virtual="true"><Size x="295" y="16"/></Frame><Frame name="AutreBase" virtual="true"><Size y="40"/></Frame><Frame name="Ligne" inherits="BaseLigne" virtual="true"/><Frame name="Mixte" inherits="AutreBase, BaseLigne" virtual="true"><Size x="10"/></Frame></Ui>"#, "l.xml").unwrap();
        e.lua.load(&lua).exec().unwrap();
        e.lua.load(CONSTANTES_DU_MOTEUR).call::<()>(("4.4.2", 60895)).unwrap();
        let (l, h, ml, mh): (f32, f32, f32, f32) = e.lua.load("local a, b = C_XMLUtil.GetTemplateInfo('Ligne'), C_XMLUtil.GetTemplateInfo('Mixte') return a.width, a.height, b.width, b.height").eval().unwrap();
        assert_eq!((l, h, ml, mh), (295.0, 16.0, 10.0, 40.0));
    }

    /// TSK-1301 : un addon `OnlyBetaAndPTR` ne se charge pas (royaume normal).
    #[test]
    fn tsk1301_les_addons_du_ptr_ne_se_chargent_pas() {
        let mut info = AddonInfo { is_enabled: true, ..Default::default() };
        assert!(se_charge(&info, false, TYPE_DE_JEU_CATA));
        info.metadata.insert("onlybetaandptr".into(), "1".into());
        assert!(!se_charge(&info, false, TYPE_DE_JEU_CATA));
    }

    /// TSK-1297 : un addon qui herite d'un modele d'un autre addon passe apres lui ; pas de cycle ajoute.
    #[test]
    fn tsk1297_un_modele_herite_ordonne_les_addons() {
        let fichiers: std::collections::HashMap<String, &str> = [
            ("Interface\\AddOns\\Base\\Base.toc", "## Title: Base\nBase.xml\n"),
            ("Interface\\AddOns\\Base\\Base.xml", "<Ui><Frame name=\"BaseTpl\" virtual=\"true\"/><Frame name=\"X\" inherits=\"ArgentTpl\"/></Ui>"),
            ("Interface\\AddOns\\Panneaux\\Panneaux.toc", "## Title: Panneaux\nPanneaux.xml\n"),
            ("Interface\\AddOns\\Panneaux\\Panneaux.xml", "<Ui><Frame name=\"P\" inherits=\"ArgentTpl, BaseTpl\"/></Ui>"),
            ("Interface\\AddOns\\Zargent\\Zargent.toc", "## Title: Zargent\n## Dependencies: Base\nZargent.xml\n"),
            ("Interface\\AddOns\\Zargent\\Zargent.xml", "<Ui><Frame name=\"ArgentTpl\" virtual=\"true\"/></Ui>"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
        let lire: Lecteur = std::sync::Arc::new(move |n: &str| fichiers.get(n).map(|v| v.as_bytes().to_vec()));
        let mut loader = AddonLoader::new();
        for n in ["Base", "Panneaux", "Zargent"] {
            let info = lire_le_toc(n, SAVEURS_CATA, TYPE_DE_JEU_CATA, &lire).unwrap();
            loader.load_order.push(n.to_string());
            loader.addons.insert(n.to_string(), info);
        }
        ajouter_les_dependances_de_modeles(&mut loader, &lire);
        // Panneaux apres Zargent ; Base ne depend pas de Zargent (Zargent depend de Base).
        assert_eq!(ordre_de_demarrage(&loader, false, TYPE_DE_JEU_CATA), vec!["Base", "Zargent", "Panneaux"]);
    }

    #[test]
    fn tsk1280_saveur_directives_et_ordre_de_demarrage() {
        assert_eq!(normaliser("Interface/AddOns/A/../B/x.lua"), "Interface\\AddOns\\B\\x.lua");
        let lire = lecteur(&[
            ("Interface\\ui-toc-list.txt", "Interface\\AddOns\\Base\\Base.toc\nInterface\\AddOns\\Glue\\Glue_Cata.toc\nInterface\\AddOns\\Glue\\Glue_Vanilla.toc\nInterface\\AddOns\\Jeu\\Jeu.toc\nInterface\\AddOns\\Retail\\Retail.toc\n"),
            ("Interface\\AddOns\\Base\\Base.toc", "## AllowLoad: Both\n## LoadFirst: 1\nbase.lua\n"),
            ("Interface\\AddOns\\Glue\\Glue_Cata.toc", "## AllowLoad: Glue\n## Dependencies: Base\nglue.xml\nseulement_retail.lua [AllowLoadGameType mainline]\ncata.lua [AllowLoadGameType cata, wrath]\n"),
            ("Interface\\AddOns\\Glue\\Glue_Vanilla.toc", "## AllowLoad: Glue\nvanilla.lua\n"),
            ("Interface\\AddOns\\Jeu\\Jeu.toc", "jeu.lua\n"),
            ("Interface\\AddOns\\Retail\\Retail.toc", "## AllowLoad: Glue\n## AllowLoadGameType: mainline\nr.lua\n"),
            ("Interface\\AddOns\\Base\\base.lua", "ORDRE = { 'base' } ; local nom, ns = ... ; NS_BASE = ns"),
            ("Interface\\AddOns\\Glue\\glue.xml", "<Ui><Script file=\"glue.lua\"/></Ui>"),
            ("Interface\\AddOns\\Glue\\glue.lua", "table.insert(ORDRE, 'glue')"),
            ("Interface\\AddOns\\Glue\\cata.lua", "table.insert(ORDRE, 'cata') ; error('boum')"),
        ]);
        let loader = decouvrir(SAVEURS_CATA, TYPE_DE_JEU_CATA, &lire);
        assert_eq!(loader.addons["Glue"].files, vec!["glue.xml", "cata.lua"], "TOC _Cata, ligne mainline ecartee");
        assert_eq!(ordre_de_demarrage(&loader, true, TYPE_DE_JEU_CATA), vec!["Base", "Glue"]);
        assert_eq!(ordre_de_demarrage(&loader, false, TYPE_DE_JEU_CATA), vec!["Base", "Jeu"]);
        // TSK-1295 : un cycle de dependances (comme ActionBar <-> UnitFrame en 4.4) ne fait rien ecarter ; une
        // dependance absente, si.
        let lire_cycle = lecteur(&[
            ("Interface\\ui-toc-list.txt", "Interface\\AddOns\\A\\A.toc\nInterface\\AddOns\\B\\B.toc\nInterface\\AddOns\\C\\C.toc\n"),
            ("Interface\\AddOns\\A\\A.toc", "## Dependencies: B\na.lua\n"),
            ("Interface\\AddOns\\B\\B.toc", "## Dependencies: A\nb.lua\n"),
            ("Interface\\AddOns\\C\\C.toc", "## Dependencies: Absent\nc.lua\n"),
        ]);
        let cycle = decouvrir(SAVEURS_CATA, TYPE_DE_JEU_CATA, &lire_cycle);
        assert_eq!(ordre_de_demarrage(&cycle, false, TYPE_DE_JEU_CATA), vec!["B", "A"]);

        let lua = Lua::new();
        let mut bilans = Vec::new();
        for n in ordre_de_demarrage(&loader, true, TYPE_DE_JEU_CATA) {
            bilans.push(executer_l_addon(&lua, &loader.addons[&n], &lire).unwrap());
        }
        let ordre: Vec<String> = lua.globals().get("ORDRE").unwrap();
        assert_eq!(ordre, vec!["base", "glue", "cata"], "le XML inclut son script en memoire, l'erreur n'arrete pas la suite");
        assert_eq!(bilans[1].erreurs.len(), 1, "{:?}", bilans[1]);
        assert!(bilans.iter().all(|b| b.introuvables.is_empty()));
    }

    /// TSK-1282 : socle depuis une doc d'API synthetique (deux fichiers, le premier cite l'Enum du second), des
    /// chaines et couleurs donnees ; un moteur neuf (WotLK) n'a rien de tout cela.
    #[test]
    fn tsk1282_socle_enum_constantes_chaines_couleurs() {
        let neuf = crate::LuaEngine::new().unwrap();
        let avant: bool = neuf.lua.load("return Enum ~= nil and Enum.Couleur ~= nil or C_UIColor ~= nil or C_Glue ~= nil or C_XMLUtil ~= nil or Kiosk ~= nil").eval().unwrap();
        assert!(!avant, "le moteur WotLK n'a ni Enum moderne ni C_UIColor, C_Glue, C_XMLUtil, Kiosk");
        let lire = lecteur(&[
            ("Interface\\AddOns\\Blizzard_APIDocumentationGenerated\\Blizzard_APIDocumentationGenerated.toc", "## AllowLoad: Both\nA.lua\nB.lua\n"),
            ("Interface\\AddOns\\Blizzard_APIDocumentationGenerated\\A.lua", "APIDocumentation:AddDocumentationTable({ Tables = { { Name = 'Taille', Type = 'Constants', Values = { { Name = 'MAX', Value = Enum.CouleurMeta.NumValues } } } } })"),
            ("Interface\\AddOns\\Blizzard_APIDocumentationGenerated\\B.lua", "APIDocumentation:AddDocumentationTable({ Tables = { { Name = 'Couleur', Type = 'Enumeration', NumValues = 2, MinValue = 0, MaxValue = 1, Fields = { { Name = 'Rouge', EnumValue = 0 }, { Name = 'Vert', EnumValue = 1 } } } } })"),
        ]);
        assert_eq!(sans_echappements("%s dit :\\32%s"), "%s dit : %s");
        assert_eq!(sans_echappements("a\\\\b\\9"), "a\\b\t");
        let socle = Socle { chaines: vec![("OKAY".into(), "D'accord\\nsuite".into())], couleurs: vec![("ROUGE_COLOR".into(), 0x80FF0000)], version: "4.4.2.60895".into(), ecran_glue: true };
        let lua = crate::LuaEngine::new().unwrap();
        preparer(&lua.lua).unwrap();
        let installe = installer_le_socle(&lua.lua, &lire, &socle).unwrap();
        assert_eq!(installe, SocleInstalle { enums: 1, constantes: 1, chaines: 1, couleurs: 1 });
        let (vert, max, okay, r, a, glue, version, toc): (i64, i64, String, f64, f64, bool, String, i64) = lua
            .lua
            .load("local c = C_UIColor.GetColors()[1] ; local v, _, _, t = GetBuildInfo() ; return Enum.Couleur.Vert, Constants.Taille.MAX, OKAY, c.color.r, c.color.a, C_Glue.IsOnGlueScreen(), v, t")
            .eval()
            .unwrap();
        assert_eq!((vert, max, okay.as_str(), glue, version.as_str(), toc), (1, 2, "D'accord\nsuite", true, "4.4.2", 40402));
        assert!((r - 1.0).abs() < 1e-9 && (a - 128.0 / 255.0).abs() < 1e-9);
        // Gabarit retrouve a la casse pres.
        let trouve: bool = lua.lua.load(r#"__WOW_TEMPLATES__["MonGabarit"] = function(f) f.vu = true end ; return CreateFrame("Frame", nil, nil, "monGABARIT").vu == true"#).eval().unwrap();
        assert!(trouve);
    }
}
