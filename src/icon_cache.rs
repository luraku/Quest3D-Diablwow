//! Module de chargement, décodage et mise en cache GPU des icônes BLP officielles de World of Warcraft.
//! TSK-239 : Remplacement de l'ensemble des emojis par les vraies icônes BLP (Sorts, Objets, Équipement, Barres d'action).

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bevy::prelude::*;
use quest3d_formats::dbc::DbcTable;
use quest3d_mpq::MpqSet;

/// Ressource globale de mise en cache des icônes BLP et des tables DBC associées
#[derive(Resource)]
#[allow(dead_code)]
pub struct IconCache {
    mpq_set: Option<Arc<MpqSet>>,
    spell_to_icon: HashMap<u32, String>,
    spell_to_name: HashMap<u32, String>,
    spell_to_description: HashMap<u32, String>,
    /// TSK-839 : valeurs des effets de chaque sort (table 3.3.5a), pour remplacer les jetons des descriptions.
    effets_des_sorts: HashMap<u32, crate::spell_text::EffetsDuSort>,
    /// (coût, power_type) -- champs `ManaCost`(42)/`PowerType`(41) de
    /// `Spell.dbc`, lus tels quels (0 = pas de coût flat -- cf. TSK-309 :
    /// même convention que WoWee, qui n'affiche rien dans ce cas plutôt
    /// que de deviner une valeur de repli).
    spell_to_cost: HashMap<u32, (u32, u8)>,
    /// Temps d'incantation en ms (`CastingTimeIndex` -> `SpellCastTimes.dbc`).
    spell_to_cast_time: HashMap<u32, u32>,
    /// TSK-811 : ce qui, dans `Spell.dbc` 3.3.5a, décide du coût réel d'un sort au-delà de
    /// `ManaCost` : école, famille de sorts, attributs « tout le mana » et « vitesse d'arme ».
    spell_cout_traits: HashMap<u32, CoutTraits>,
    /// Sort -> forme de métamorphose qu'il fait prendre (effet d'aura `MOD_SHAPESHIFT` 36,
    /// numéro de forme dans `EffectMiscValue`, colonnes 95..97 et 110..112). TSK-813.
    spell_to_form: HashMap<u32, u8>,
    /// Coût en pourcentage de la mana de base (`ManaCostPercentage`, colonne 204 de la
    /// table 3.3.5a, mesurée sur Boule de feu 8, Éclair 6, Soin rapide 18).
    spell_to_cost_pct: HashMap<u32, u32>,
    /// Portée (min, max) en mètres, côté hostile (`RangeIndex` -> `SpellRange.dbc`).
    spell_to_range: HashMap<u32, (f32, f32)>,
    display_to_icon: HashMap<u32, String>,
    spell_icon_id_to_path: HashMap<u32, String>,
    /// TSK-807 : `CreatureFamily.dbc` (nom, icone, regimes, arbre de talents du familier).
    familles_creature: HashMap<u32, quest3d_lua::state::FamilleCreature>,
    /// TSK-718 : sorts dont un effet applique `SPELL_AURA_MOD_STEALTH` (16) ou
    /// `SPELL_AURA_MOD_INVISIBILITY` (18) -- `EffectApplyAuraName0..2`.
    sorts_camouflants: HashSet<u32>,
    /// TSK-1344 : sorts passifs (0x40) ou masques (0x80) d'`Attributes` : leur aura n'est pas affichee.
    sorts_masques: HashSet<u32>,
    /// TSK-984 suite : `SPELL_ATTR2_AUTO_REPEAT_FLAG` (0x20 de `AttributesEx2`, colonne 6) : Tir
    /// automatique, Tir de baguette, Lancer.
    sorts_a_repetition: HashSet<u32>,
    /// TSK-730 : `SpellVisualID` (champ 131 de `Spell.dbc` 3.3.5a) par sort.
    spell_visual: HashMap<u32, u32>,
    /// TSK-984 lot C : l'inverse (premier sort portant ce visuel), pour les visuels demandes par le serveur.
    visual_to_spell: HashMap<u32, u32>,
    /// TSK-758 : `SpellFamilyName` (champ 208 de `Spell.dbc` 3.3.5a) par sort, pour deduire la
    /// classe d'un maitre depuis sa liste d'entraineur.
    spell_family: HashMap<u32, u32>,
    /// TSK-1067 : sorts `SPELL_ATTR0_NOT_SHAPESHIFTED` (0x10000 d'`Attributes`, colonne 4) -> masque
    /// `Stances` (colonne 12) : refuses en forme hors de ce masque (AC `SpellInfo::CheckShapeshift`).
    sorts_hors_forme: HashMap<u32, u32>,
    /// TSK-813 C08 : exigences de forme de chaque sort qui en a (`Stances`, `StancesNot`, attributs).
    exigences_de_forme: HashMap<u32, quest3d_lua::state::ExigenceDeForme>,
    missing_icons: HashSet<String>,
}

impl Default for IconCache {
    fn default() -> Self {
        Self::new()
    }
}

/// TSK-811 : traits d'un sort qui entrent dans la formule du coût (AC `CalcPowerCost`).
/// Colonnes de la table 3.3.5a (234) : `AttributesEx` 5, `AttributesEx4` 8, `SpellFamilyFlags`
/// 209..211, `SchoolMask` 225 — mesurées sur Imposition des mains, Puyazo, Boule de feu.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CoutTraits {
    pub ecole: u8,
    pub famille: [u32; 3],
    /// `SPELL_ATTR1_USE_ALL_MANA` (0x2 de `AttributesEx`).
    pub tout_le_mana: bool,
    /// `SPELL_ATTR4_WEAPON_SPEED_COST_SCALING` (0x400 de `AttributesEx4`).
    pub vitesse_d_arme: bool,
    /// `SpellFamilyName` (colonne 208).
    pub famille_nom: u32,
}

/// TSK-319 (portage Quest3Debug, ex-TSK-009/DEC-013) : détection du layout
/// `Spell.dbc` (vanilla/Turtle vs WotLK) à partir du seul `field_count` du
/// header WDBC -- extrait en fonction pure pour rester testable sans MPQ ni
/// variable d'environnement. Retourne `(icon_field, name_field, desc_field,
/// power_type_field, mana_cost_field)`.
fn spell_dbc_field_offsets(field_count: usize) -> (usize, usize, usize, usize, usize) {
    // Seuil arbitraire mais large : vanilla/Turtle mesuré à 173, WotLK à 239
    // -- 200 sépare proprement les deux sans risquer de confondre un futur
    // format intermédiaire (TBC ~200-ish, à revoir si rencontré).
    // TSK-678 : 234 colonnes, la table 3.3.5a (`patch-enUS-3.MPQ`, WoWee
    // `dbc_layouts.json`) ; 239, la table 3.0 servie avant la remise en ordre
    // des archives (six colonnes de des en plus avant l'icone).
    if field_count == 234 {
        (133, 136, 170, 41, 42)
    } else if field_count >= 200 {
        (139, 142, 176, 41, 42)
    } else {
        (117, 120, 138, 31, 32)
    }
}

impl IconCache {
    pub fn new() -> Self {
        let mut cache = Self {
            mpq_set: None,
            spell_to_icon: HashMap::new(),
            spell_to_name: HashMap::new(),
            spell_to_description: HashMap::new(),
            effets_des_sorts: HashMap::new(),
            spell_to_cost: HashMap::new(),
            spell_to_cast_time: HashMap::new(),
            spell_to_cost_pct: HashMap::new(),
            spell_cout_traits: HashMap::new(),
            spell_to_form: HashMap::new(),
            spell_to_range: HashMap::new(),
            display_to_icon: HashMap::new(),
            spell_icon_id_to_path: HashMap::new(),
            familles_creature: HashMap::new(),
            sorts_camouflants: HashSet::new(),
            sorts_masques: HashSet::new(),
            sorts_a_repetition: HashSet::from([75, 5019, 2764]),
            spell_visual: HashMap::new(),
            visual_to_spell: HashMap::new(),
            spell_family: HashMap::new(),
            sorts_hors_forme: HashMap::new(),
            exigences_de_forme: HashMap::new(),
            missing_icons: HashSet::new(),
        };

        cache.initialize_mpq_and_dbcs();
        cache
    }

    /// Tente d'ouvrir les archives MPQ depuis les répertoires standards WotLK
    fn initialize_mpq_and_dbcs(&mut self) {
        // TSK-1301 : en Cata, les sorts viennent du client 4.4 (`SpellMisc`, `SpellName`) ; l'icone est un
        // FileDataID, ecrit `fdid:N` (le lecteur de fichiers de l'interface le resout dans le CASC).
        #[cfg(feature = "cata")]
        if crate::mode_cata::actif() {
            if let Some(set) = crate::world_source::open_world_mpq_set(true) {
                for (sort, (icone, nom)) in quest3d_donnees_cata::dbc_cata::sorts_du_client(|t| set.read(&format!("DBFilesClient\\{t}.db2"))) {
                    if icone != 0 {
                        self.spell_to_icon.insert(sort, format!("fdid:{icone}"));
                    }
                    if !nom.is_empty() {
                        self.spell_to_name.insert(sort, nom);
                    }
                }
                self.sorts_masques = quest3d_donnees_cata::dbc_cata::sorts_masques(|t| set.read(&format!("DBFilesClient\\{t}.db2")));
                // TSK-1349 : icones des objets (affichage -> FileDataID), `Interface\Icons\fdid:N` pour les appelants.
                for (affichage, icone) in quest3d_donnees_cata::dbc_cata::icones_des_affichages(|t| set.read(&format!("DBFilesClient\\{t}.db2"))) {
                    self.display_to_icon.insert(affichage, format!("fdid:{icone}"));
                }
                info!("IconCache (Cata) : {} icones de sorts depuis SpellMisc, {} auras masquees", self.spell_to_icon.len(), self.sorts_masques.len());
                self.mpq_set = Some(set);
                return;
            }
        }
        // TSK-319 (portage Quest3Debug, ex-TSK-009/DEC-013) : résolution
        // centralisée (Capybara/Turtle aligné sur le bake, fallback WotLK) --
        // voir `world_source::mpq_client_candidates`.
        let Some(main_dir) = crate::world_source::resolve_mpq_client_dir() else {
            warn!("IconCache: Aucun répertoire de données MPQ trouvé. Fallback emojis actif.");
            return;
        };

        let mut extra_dirs = Vec::new();
        for loc in &["enUS", "frFR", "deDE", "esES", "ruRU"] {
            let loc_dir = main_dir.join(loc);
            if loc_dir.existe() && loc_dir.est_dossier() {
                extra_dirs.push(loc_dir);
            }
        }

        match MpqSet::open(&main_dir, &extra_dirs) {
            Ok(mpq) => {
                info!("IconCache: {} archives MPQ montées avec succès", mpq.archive_count());
                let mpq_arc = Arc::new(mpq);
                self.mpq_set = Some(mpq_arc.clone());

                // 1. Chargement de SpellIcon.dbc
                if let Some(data) = mpq_arc.read(r"DBFilesClient\SpellIcon.dbc") {
                    if let Ok(table) = DbcTable::parse(&data) {
                        for i in 0..table.record_count {
                            if let Some(row) = table.get_row_by_index(i) {
                                let id = row.get_u32(0);
                                let path = row.get_string(1);
                                if !path.is_empty() {
                                    self.spell_icon_id_to_path.insert(id, path.to_string());
                                }
                            }
                        }
                        info!("IconCache: {} entrées SpellIcon.dbc indexées", self.spell_icon_id_to_path.len());
                    }
                }

                // 1 ter. `CreatureFamily.dbc` 3.3.5a : 7 `PetFoodMask`, 8 `PetTalentType`, 10..25 nom
                // (une colonne par langue, la premiere non vide), 27 icone.
                if let Some(table) = mpq_arc.read(r"DBFilesClient\CreatureFamily.dbc").and_then(|d| DbcTable::parse(&d).ok()) {
                    for i in 0..table.record_count {
                        if let Some(row) = table.get_row_by_index(i) {
                            let nom = (10..26).map(|c| row.get_string(c)).find(|n| !n.is_empty()).unwrap_or_default();
                            self.familles_creature.insert(
                                row.get_u32(0),
                                quest3d_lua::state::FamilleCreature {
                                    nom: nom.to_string(),
                                    icone: row.get_string(27).to_string(),
                                    regime: row.get_u32(7),
                                    talent: row.get_i32(8),
                                },
                            );
                        }
                    }
                    info!("IconCache: {} familles de creature (CreatureFamily.dbc)", self.familles_creature.len());
                }

                // 1 bis. Temps d'incantation et portées, par index (TSK-791).
                // `SpellCastTimes.dbc` : id, base (ms). `SpellRange.dbc` : id,
                // min hostile, min amical, max hostile, max amical.
                let mut temps_par_index: HashMap<u32, u32> = HashMap::new();
                if let Some(table) = mpq_arc.read(r"DBFilesClient\SpellCastTimes.dbc").and_then(|d| DbcTable::parse(&d).ok()) {
                    for i in 0..table.record_count {
                        if let Some(row) = table.get_row_by_index(i) {
                            temps_par_index.insert(row.get_u32(0), row.get_u32(1));
                        }
                    }
                }
                let mut portee_par_index: HashMap<u32, (f32, f32)> = HashMap::new();
                if let Some(table) = mpq_arc.read(r"DBFilesClient\SpellRange.dbc").and_then(|d| DbcTable::parse(&d).ok()) {
                    for i in 0..table.record_count {
                        if let Some(row) = table.get_row_by_index(i) {
                            portee_par_index.insert(row.get_u32(0), (row.get_f32(1), row.get_f32(3)));
                        }
                    }
                }

                // 2. Chargement de Spell.dbc pour mapper spell_id -> icon_path
                //
                // TSK-319 (portage Quest3Debug, ex-TSK-009/DEC-013) : `Spell.dbc`
                // a une taille de record radicalement différente entre client
                // vanilla/Turtle (`field_count=173`) et client WotLK
                // (`field_count=239`) -- les décalages de champs
                // `SpellIconID`/`Name`/`Description`/`PowerType`/`ManaCost` ne
                // sont PAS les mêmes. Offsets vanilla retrouvés empiriquement
                // (sondage sur les sorts connus Charge/Fireball/Rend) :
                // `ManaCost`=32 pour Fireball rang 1 = 30 mana (valeur de
                // référence confirmée), `SpellIconID`=117, `Name`=120,
                // `Description`=138, `PowerType`=31.
                if let Some(data) = mpq_arc.read(r"DBFilesClient\Spell.dbc") {
                    if let Ok(table) = DbcTable::parse(&data) {
                        let is_wotlk_layout = table.field_count >= 200;
                        let (icon_field, name_field, desc_field, power_type_field, mana_cost_field) = spell_dbc_field_offsets(table.field_count);
                        info!(
                            "IconCache: Spell.dbc field_count={} -> layout {}",
                            table.field_count,
                            if is_wotlk_layout { "WotLK" } else { "vanilla/Turtle" }
                        );
                        for i in 0..table.record_count {
                            if let Some(row) = table.get_row_by_index(i) {
                                let spell_id = row.get_u32(0);
                                let spell_icon_id = row.get_u32(icon_field);
                                if let Some(path) = self.spell_icon_id_to_path.get(&spell_icon_id) {
                                    let icon_name = sanitize_icon_name(path);
                                    self.spell_to_icon.insert(spell_id, icon_name);
                                }
                                let name = row.get_string(name_field);
                                if !name.is_empty() {
                                    self.spell_to_name.insert(spell_id, name.to_string());
                                }
                                let description = row.get_string(desc_field);
                                if !description.is_empty() {
                                    self.spell_to_description.insert(spell_id, description.to_string());
                                    if table.field_count == 234 && description.contains('$') {
                                        use crate::spell_text::colonnes as c;
                                        let mut e = crate::spell_text::EffetsDuSort {
                                            // Un index de duree/rayon est resolu apres la lecture des deux tables.
                                            duree_ms: i64::from(row.get_u32(c::DUREE)),
                                            chance_de_declenchement: row.get_u32(c::CHANCE),
                                            charges: row.get_u32(c::CHARGES),
                                            pile_max: row.get_u32(c::PILE),
                                            ..Default::default()
                                        };
                                        for k in 0..3 {
                                            e.base[k] = row.get_u32(c::BASE + k) as i32;
                                            e.des[k] = row.get_u32(c::DES + k) as i32;
                                            e.rayon[k] = row.get_u32(c::RAYON + k) as f32;
                                            e.periode_ms[k] = row.get_u32(c::PERIODE + k);
                                            e.chaines[k] = row.get_u32(c::CHAINE + k);
                                        }
                                        self.effets_des_sorts.insert(spell_id, e);
                                    }
                                }
                                // TSK-309 -- champs "bas" du record (PowerType,
                                // ManaCost), non décalés pour WotLK contrairement
                                // à IconID/Name/Description (cf. commentaire de
                                // `spell_to_cost`) : vérifiés cohérents avec
                                // RangeIndex=46 sur des sorts connus (Fireball,
                                // Smite, Charge, Lesser Heal). Offsets vanilla
                                // distincts (voir ci-dessus) -- vérifiés aussi
                                // empiriquement (Fireball rang 1 = 30 mana).
                                // TSK-718 : colonnes d'aura connues pour la seule table
                                // 3.3.5a (WoWee `dbc_layouts.json`, 95..97).
                                if table.field_count == 234
                                    && (95..=97).any(|c| matches!(row.get_u32(c), 16 | 18))
                                {
                                    self.sorts_camouflants.insert(spell_id);
                                }
                                // TSK-730 : visuel du sort (sons de sort, mesures sur Fireball,
                                // Frostbolt, Healing Touch, Lightning Bolt, Shadow Bolt, Smite, Wrath).
                                if table.field_count == 234 {
                                    if row.get_u32(6) & 0x20 != 0 {
                                        self.sorts_a_repetition.insert(spell_id);
                                    }
                                    if row.get_u32(4) & 0xC0 != 0 {
                                        self.sorts_masques.insert(spell_id);
                                    }
                                    if row.get_u32(4) & 0x1_0000 != 0 {
                                        self.sorts_hors_forme.insert(spell_id, row.get_u32(12));
                                    }
                                    // TSK-813 C08 : `Stances` (12), `StancesNot` (14),
                                    // `SPELL_ATTR0_NOT_SHAPESHIFT`, `SPELL_ATTR2_NOT_NEED_SHAPESHIFT`.
                                    let exigence = quest3d_lua::state::ExigenceDeForme {
                                        formes: row.get_u32(12),
                                        formes_interdites: row.get_u32(14),
                                        hors_forme: row.get_u32(4) & 0x1_0000 != 0,
                                        forme_facultative: row.get_u32(6) & 0x8_0000 != 0,
                                    };
                                    if exigence.formes != 0 || exigence.formes_interdites != 0 || exigence.hors_forme {
                                        self.exigences_de_forme.insert(spell_id, exigence);
                                    }
                                    let famille = row.get_u32(208);
                                    if famille != 0 {
                                        self.spell_family.insert(spell_id, famille);
                                    }
                                    let visuel = row.get_u32(131);
                                    if visuel != 0 {
                                        self.spell_visual.insert(spell_id, visuel);
                                        self.visual_to_spell.entry(visuel).or_insert(spell_id);
                                    }
                                }
                                let power_type = row.get_u32(power_type_field) as u8;
                                let mana_cost = row.get_u32(mana_cost_field);
                                self.spell_to_cost.insert(spell_id, (mana_cost, power_type));
                                // Colonnes de la table 3.3.5a seulement (WoWee
                                // `dbc_layouts.json` : CastingTimeIndex 28, RangeIndex 46) ;
                                // la table vanilla/Turtle n'est pas sondee.
                                if table.field_count >= 200 {
                                    if table.field_count == 234 {
                                        if let Some(effet) = (0..3).find(|&e| row.get_u32(95 + e) == 36) {
                                            let forme = row.get_u32(110 + effet);
                                            if (1..=255).contains(&forme) {
                                                self.spell_to_form.insert(spell_id, forme as u8);
                                            }
                                        }
                                        self.spell_cout_traits.insert(spell_id, CoutTraits {
                                            ecole: (row.get_u32(225) & 0xFF) as u8,
                                            famille: [row.get_u32(209), row.get_u32(210), row.get_u32(211)],
                                            tout_le_mana: row.get_u32(5) & 0x2 != 0,
                                            vitesse_d_arme: row.get_u32(8) & 0x400 != 0,
                                            famille_nom: row.get_u32(208),
                                        });
                                        let pourcent = row.get_u32(204);
                                        if pourcent != 0 {
                                            self.spell_to_cost_pct.insert(spell_id, pourcent);
                                        }
                                    }
                                    if let Some(&ms) = temps_par_index.get(&row.get_u32(28)) {
                                        self.spell_to_cast_time.insert(spell_id, ms);
                                    }
                                    if let Some(&portee) = portee_par_index.get(&row.get_u32(46)) {
                                        self.spell_to_range.insert(spell_id, portee);
                                    }
                                }
                            }
                        }
                        info!("IconCache: {} sorts associés à leur icône depuis Spell.dbc", self.spell_to_icon.len());
                        info!("IconCache: {} noms de sorts indexés depuis Spell.dbc", self.spell_to_name.len());
                        info!("IconCache: {} descriptions de sorts indexées depuis Spell.dbc", self.spell_to_description.len());
                        // Durees et rayons : `Spell.dbc` ne porte que leurs index (`SpellDuration.dbc` : champ 3 = duree
                        // maximale en ms ; `SpellRadius.dbc` : champ 1 = rayon en metres).
                        let mut durees: HashMap<u32, i64> = HashMap::new();
                        if let Some(t) = mpq_arc.read(r"DBFilesClient\SpellDuration.dbc").and_then(|d| DbcTable::parse(&d).ok()) {
                            for i in 0..t.record_count {
                                if let Some(r) = t.get_row_by_index(i) {
                                    let max = r.get_i32(3);
                                    durees.insert(r.get_u32(0), if max != 0 { i64::from(max) } else { i64::from(r.get_i32(1)) });
                                }
                            }
                        }
                        let mut rayons: HashMap<u32, f32> = HashMap::new();
                        if let Some(t) = mpq_arc.read(r"DBFilesClient\SpellRadius.dbc").and_then(|d| DbcTable::parse(&d).ok()) {
                            for i in 0..t.record_count {
                                if let Some(r) = t.get_row_by_index(i) {
                                    rayons.insert(r.get_u32(0), r.get_f32(1));
                                }
                            }
                        }
                        for e in self.effets_des_sorts.values_mut() {
                            e.duree_ms = durees.get(&(e.duree_ms as u32)).copied().unwrap_or(0);
                            for r in e.rayon.iter_mut() {
                                *r = rayons.get(&(*r as u32)).copied().unwrap_or(0.0);
                            }
                        }
                        info!("IconCache: {} sorts de camouflage ou d'invisibilité (auras 16/18)", self.sorts_camouflants.len());
                    }
                }

                // 3. Chargement de ItemDisplayInfo.dbc pour mapper display_id -> icon_name
                if let Some(data) = mpq_arc.read(r"DBFilesClient\ItemDisplayInfo.dbc") {
                    if let Ok(table) = DbcTable::parse(&data) {
                        for i in 0..table.record_count {
                            if let Some(row) = table.get_row_by_index(i) {
                                let display_id = row.get_u32(0);
                                let icon_str = row.get_string(5);
                                if !icon_str.is_empty() {
                                    let icon_name = sanitize_icon_name(icon_str);
                                    self.display_to_icon.insert(display_id, icon_name);
                                }
                            }
                        }
                        info!("IconCache: {} apparences d'objets indexées depuis ItemDisplayInfo.dbc", self.display_to_icon.len());
                    }
                }
            }
            Err(e) => {
                warn!("IconCache: Échec de l'ouverture du MpqSet : {}", e);
            }
        }
    }

    /// TSK-758 : `SpellFamilyName` d'un sort (3.3.5a uniquement), `None` si absent ou 0.
    pub fn famille_du_sort(&self, spell_id: u32) -> Option<u32> {
        self.spell_family.get(&spell_id).copied()
    }

    /// Récupère le nom réel d'un sort depuis Spell.dbc (ex: "Boule de feu")
    /// TSK-718 : le sort rend-il son porteur camouflé ou invisible ?
    /// `SpellVisualID` d'un sort (table 3.3.5a seulement).
    pub fn visuel_du_sort(&self, spell_id: u32) -> Option<u32> {
        self.spell_visual.get(&spell_id).copied()
    }

    /// Un sort portant ce visuel (`SMSG_PLAY_SPELL_VISUAL` ne nomme que le kit).
    pub fn sort_du_visuel(&self, visuel: u32) -> Option<u32> {
        self.visual_to_spell.get(&visuel).copied()
    }

    pub fn sort_camouflant(&self, spell_id: u32) -> bool {
        self.sorts_camouflants.contains(&spell_id)
    }

    /// Sort a repetition (tir automatique, baguette, lancer) : le serveur le rejoue jusqu'a l'arret.
    /// TSK-1344 : aura que le client n'affiche pas (sort passif ou `DO_NOT_DISPLAY`).
    pub fn aura_masquee(&self, spell_id: u32) -> bool {
        self.sorts_masques.contains(&spell_id)
    }

    pub fn sort_a_repetition(&self, spell_id: u32) -> bool {
        self.sorts_a_repetition.contains(&spell_id)
    }

    pub fn familles_creature(&self) -> &HashMap<u32, quest3d_lua::state::FamilleCreature> {
        &self.familles_creature
    }

    pub fn get_spell_name(&self, spell_id: u32) -> Option<&str> {
        self.spell_to_name.get(&spell_id).map(|s| s.as_str())
    }

    /// Récupère la description réelle d'un sort depuis Spell.dbc (contient
    /// des tokens `$s1`/`$d`/etc. non interpolés -- affichés tels quels).
    /// Toutes les descriptions, jetons remplaces : publiees une fois pour les infobulles du Lua.
    pub fn descriptions_interpolees(&self) -> HashMap<u32, String> {
        self.spell_to_description
            .iter()
            .map(|(id, d)| (*id, crate::spell_text::interpoler(d, *id, &self.effets_des_sorts)))
            .collect()
    }

    /// TSK-513 : description avec les modificateurs de talents du joueur (`modif(op)` -> plat, %).
    pub fn get_spell_description_modifiee(&self, spell_id: u32, modif: impl Fn(u8) -> (i32, i32)) -> Option<String> {
        let texte = self.spell_to_description.get(&spell_id)?;
        let effets = self.effets_des_sorts.get(&spell_id).map(|e| e.avec_modificateurs(modif));
        Some(crate::spell_text::interpoler_avec(texte, effets.as_ref(), &self.effets_des_sorts))
    }

    pub fn get_spell_description(&self, spell_id: u32) -> Option<String> {
        self.spell_to_description
            .get(&spell_id)
            .map(|d| crate::spell_text::interpoler(d, spell_id, &self.effets_des_sorts))
    }

    /// Coût réel (`ManaCost`) et type de ressource (`PowerType`) d'un sort
    /// depuis Spell.dbc. Retourne `None` si le sort est absent de la table
    /// ou si son coût flat est nul (sorts à coût en % de la ressource max,
    /// non géré -- même limite que WoWee, cf. TSK-309) : dans ce cas
    /// l'appelant doit simplement ne rien afficher, pas deviner une valeur.
    pub fn get_spell_cost(&self, spell_id: u32) -> Option<(u32, &'static str)> {
        let &(cost, power_type) = self.spell_to_cost.get(&spell_id)?;
        if cost == 0 {
            return None;
        }
        Some((cost, power_type_name(power_type)))
    }

    /// Temps d'incantation en ms (0 = instantané), `None` si la table ne le donne pas.
    pub fn get_spell_cast_time_ms(&self, spell_id: u32) -> Option<u32> {
        self.spell_to_cast_time.get(&spell_id).copied()
    }

    /// Portée (min, max) en mètres côté hostile, `None` si la table ne la donne pas.
    pub fn get_spell_range(&self, spell_id: u32) -> Option<(f32, f32)> {
        self.spell_to_range.get(&spell_id).copied()
    }

    /// Coût flat et `PowerType` de `Spell.dbc`, dans l'unité que le client affiche :
    /// la rage et la puissance runique sont stockées ×10 dans la table. 0 = coût en
    /// pourcentage (voir [`Self::get_spell_cost_pct`]) ou nul.
    pub fn get_spell_cost_raw(&self, spell_id: u32) -> Option<(u32, u8)> {
        let &(cout, ressource) = self.spell_to_cost.get(&spell_id)?;
        let cout = if matches!(ressource, 1 | 6) { cout / 10 } else { cout };
        Some((cout, ressource))
    }

    /// Vitesse d'attaque imposée par chaque forme de métamorphose, en ms (colonne 22 de
    /// `SpellShapeshiftForm.dbc` 3.3.5a, AC `DBCStructure.h:1827`) : chat 1000, ours 2500, les
    /// autres formes 0. TSK-812.
    pub fn shapeshift_attack_speeds(&self) -> HashMap<u8, u32> {
        let mut vitesses = HashMap::new();
        let Some(table) = self
            .mpq_set
            .as_ref()
            .and_then(|m| m.read(r"DBFilesClient\SpellShapeshiftForm.dbc"))
            .and_then(|d| DbcTable::parse(&d).ok())
        else {
            return vitesses;
        };
        if table.field_count != 35 {
            return vitesses; // autre disposition : rien n'est deviné
        }
        for i in 0..table.record_count {
            if let Some(row) = table.get_row_by_index(i) {
                vitesses.insert(row.get_u32(0) as u8, row.get_u32(22));
            }
        }
        vitesses
    }

    /// TSK-1069 : page de barre d'action de chaque forme (`BonusActionBar`, colonne 1 de
    /// `SpellShapeshiftForm.dbc` 3.3.5a, comme WoWee `getBonusActionBarOffset`) : chat 1, ours 3...
    pub fn shapeshift_bonus_bars(&self) -> HashMap<u8, u32> {
        // TSK-1301 : en Cata, la DB2 du client 4.4.
        #[cfg(feature = "cata")]
        if crate::mode_cata::actif() {
            if let Some(set) = &self.mpq_set {
                return quest3d_donnees_cata::dbc_cata::barres_des_formes(|t| set.read(&format!("DBFilesClient\\{t}.db2")));
            }
        }
        let mut barres = HashMap::new();
        let Some(table) = self
            .mpq_set
            .as_ref()
            .and_then(|m| m.read(r"DBFilesClient\SpellShapeshiftForm.dbc"))
            .and_then(|d| DbcTable::parse(&d).ok())
        else {
            return barres;
        };
        barres.extend(barres_de_forme(&table));
        barres
    }

    /// TSK-813 C08 : exigences de forme d'un sort, `None` s'il n'en a aucune.
    pub fn exigence_de_forme(&self, spell_id: u32) -> Option<quest3d_lua::state::ExigenceDeForme> {
        self.exigences_de_forme.get(&spell_id).copied()
    }

    /// TSK-1067 : masque `Stances` d'un sort refuse en forme (`NOT_SHAPESHIFTED`), `None` sinon.
    pub fn sort_hors_forme(&self, spell_id: u32) -> Option<u32> {
        self.sorts_hors_forme.get(&spell_id).copied()
    }

    /// TSK-1067 : formes qui sont des postures (`SHAPESHIFT_FLAG_STANCE`, bit 1 de `Flags`, colonne 19 de
    /// `SpellShapeshiftForm.dbc` 3.3.5a) : le serveur y traite les sorts comme hors forme.
    pub fn formes_postures(&self) -> HashSet<u8> {
        self.mpq_set
            .as_ref()
            .and_then(|m| m.read(r"DBFilesClient\SpellShapeshiftForm.dbc"))
            .and_then(|d| DbcTable::parse(&d).ok())
            .map(|t| postures_de_forme(&t))
            .unwrap_or_default()
    }

    /// Forme de métamorphose qu'un sort fait prendre, `None` si ce n'est pas un sort de forme.
    pub fn get_spell_shapeshift_form(&self, spell_id: u32) -> Option<u8> {
        self.spell_to_form.get(&spell_id).copied()
    }

    /// Traits de coût du sort (école, famille, attributs), `None` hors table 3.3.5a. TSK-811.
    pub fn get_spell_cout_traits(&self, spell_id: u32) -> Option<CoutTraits> {
        self.spell_cout_traits.get(&spell_id).copied()
    }

    /// Coût en pourcentage de la mana de base, `None` pour un coût fixe ou nul.
    pub fn get_spell_cost_pct(&self, spell_id: u32) -> Option<u32> {
        self.spell_to_cost_pct.get(&spell_id).copied()
    }

    /// TSK-645 : icône désignée par son identifiant `SpellIcon.dbc`, et non
    /// par un sort. C'est ainsi que `TalentTab.dbc` nomme l'icône de chaque
    /// onglet d'arbre, qui n'a pas de sort à elle.
    pub fn get_icon_path_by_icon_id(&self, icon_id: u32) -> Option<&str> {
        self.spell_icon_id_to_path.get(&icon_id).map(|s| s.as_str())
    }

    /// TSK-645 : les archives déjà montées ici. `Talent.dbc` et `TalentTab.dbc`
    /// vivent dans les mêmes MPQ que `SpellIcon.dbc` ; les rouvrir pour eux
    /// seuls monterait une seconde fois tout le client.
    pub fn mpq(&self) -> Option<&Arc<MpqSet>> {
        self.mpq_set.as_ref()
    }

    /// Récupère le nom d'icône pour un sort (ex: "Ability_Warrior_Charge")
    pub fn get_spell_icon_name(&self, spell_id: u32) -> Option<&str> {
        if let Some(name) = self.spell_to_icon.get(&spell_id) {
            return Some(name.as_str());
        }
        // Fallback sorts connus
        match spell_id {
            6603 => Some("Ability_MeleeDamage"),
            78 | 284 | 285 | 1608 => Some("Ability_Rogue_Ambush"),
            100 | 6178 | 11578 => Some("Ability_Warrior_Charge"),
            772 | 6546 | 6547 => Some("Ability_Gouge"),
            6673 | 5242 | 6192 => Some("Ability_Warrior_BattleShout"),
            2565 => Some("Ability_Defend"),
            676 => Some("Ability_Warrior_Disarm"),
            7384 | 7887 => Some("Ability_MeleeDamage"),
            1715 | 7372 | 7373 => Some("Ability_ShockWave"),
            7386 | 7405 | 8380 => Some("Ability_Warrior_Sunder"),
            355 => Some("Spell_Nature_Reincarnation"),
            1161 | 6190 => Some("Ability_BullRush"),
            6552 => Some("Ability_Warrior_PunishingBlow"),
            2457 => Some("Ability_Warrior_OffensiveStance"),
            71 => Some("Ability_Warrior_DefensiveStance"),
            2458 => Some("Ability_Racial_Avatar"),
            6572 | 6574 => Some("Ability_Warrior_Revenge"),
            845 | 7369 => Some("Ability_Warrior_Cleave"),
            1680 => Some("Ability_Whirlwind"),
            23881 => Some("Spell_Shadow_BloodBoil"),
            12294 => Some("Ability_Warrior_SavageBlow"),
            12328 => Some("Ability_Warrior_SweepingBliss"),
            871 => Some("Ability_Warrior_ShieldWall"),
            12975 => Some("Spell_Nature_StoneClawTotem"),
            18499 => Some("Spell_Nature_AncestralGuardian"),
            2687 => Some("Ability_Racial_BloodRage"),
            5308 | 20658 | 20662 => Some("INV_Sword_48"),
            34428 => Some("Spell_Holy_BlessingOfStrength"),
            469 => Some("Ability_GolemThunderClap"),
            12809 => Some("Ability_Warrior_ShieldBash"),
            23920 => Some("Spell_Nature_ReflectShield"),
            20252 => Some("Ability_Rogue_Sprint"),
            3411 => Some("Ability_Warrior_Intervene"),
            46968 => Some("Ability_Warrior_Shockwave"),
            46924 => Some("Ability_Warrior_Bladestorm"),
            // Paladin
            635 | 639 | 647 => Some("Spell_Holy_HolyBolt"),
            19750 => Some("Spell_Holy_FlashHeal"),
            20271 => Some("Spell_Holy_RighteousFury"),
            20154 | 20287 => Some("Spell_Holy_SealOfWisdom"),
            20164 => Some("Spell_Holy_SealOfWrath"),
            20165 => Some("Spell_Holy_SealOfMight"),
            19740 => Some("Spell_Holy_FistOfJustice"),
            19742 => Some("Spell_Holy_SealOfWisdom"),
            20217 => Some("Spell_Magic_MageArmor"),
            853 | 5588 => Some("Spell_Holy_SealOfMight"),
            633 => Some("Spell_Holy_LayOnHands"),
            498 => Some("Spell_Holy_Restoration"),
            // Chasseur
            75 => Some("Ability_Marksmanship"),
            1978 | 13549 | 13550 => Some("Spell_Nature_Drowsy"),
            3044 | 14281 | 14282 => Some("Ability_Hunter_AimedShot"),
            1494 | 14298 | 14299 => Some("Ability_Hunter_TrackBeasts"),
            2643 | 14294 | 14295 => Some("Ability_Hunter_MultiShot"),
            19801 => Some("Spell_Nature_NullifyPoison"),
            5116 => Some("Spell_Frost_Stun"),
            13809 => Some("Spell_Frost_FreezingBreath"),
            1499 => Some("Spell_Fire_Immolation"),
            781 => Some("Ability_Rogue_Feint"),
            5384 => Some("Ability_Rogue_FeignDeath"),
            // Voleur
            1752 | 1757 | 1758 => Some("Ability_Gouge"),
            2098 | 6715 | 6716 => Some("Ability_Rogue_Eviscerate"),
            1784 => Some("Ability_Stealth"),
            1776 => Some("Ability_Gouge"),
            2983 => Some("Ability_Rogue_Sprint"),
            1766 => Some("Ability_Kick"),
            1856 => Some("Ability_Vanish"),
            5277 => Some("Spell_Shadow_ShadowWard"),
            8676 => Some("Ability_Rogue_Ambush"),
            53 => Some("Ability_BackStab"),
            703 => Some("Ability_Rogue_Garrote"),
            6770 => Some("Ability_Sap"),
            13877 => Some("Ability_Warrior_PunishingBlow"),
            51722 => Some("Ability_Rogue_ShadowDance"),
            51690 => Some("Ability_Rogue_MurderousIntent"),
            // Prêtre
            585 | 591 | 598 => Some("Spell_Holy_HolySmite"),
            2050 | 2054 | 2055 => Some("Spell_Holy_LesserHeal"),
            2060 | 2061 => Some("Spell_Holy_FlashHeal"),
            589 | 594 => Some("Spell_Shadow_ShadowWordPain"),
            17 | 592 => Some("Spell_Holy_PowerWordShield"),
            1243 | 1244 => Some("Spell_Holy_WordFortitude"),
            8092 => Some("Spell_Shadow_UnholyFrenzy"),
            15407 => Some("Spell_Shadow_SiphonMana"),
            34433 => Some("Spell_Shadow_Shadowfiend"),
            47540 => Some("Spell_Holy_Penance"),
            // Mage
            133 | 143 | 145 => Some("Spell_Fire_Fireball02"),
            116 | 205 | 837 => Some("Spell_Frost_FrostBolt02"),
            1459 | 1460 => Some("Spell_Holy_MagicalSentry"),
            2136 => Some("Spell_Fire_Fireball"),
            122 | 865 => Some("Spell_Frost_FrostNova"),
            1953 => Some("Spell_Arcane_Blink"),
            5504 | 5505 => Some("INV_Drink_07"),
            587 | 597 => Some("INV_Misc_Food_10"),
            118 => Some("Spell_Nature_Polymorph"),
            120 => Some("Spell_Frost_Glacier"),
            2120 => Some("Spell_Fire_SelfDestruct"),
            44425 => Some("Ability_Mage_ArcaneBarrage"),
            // Démoniste
            686 | 695 => Some("Spell_Shadow_ShadowBolt"),
            172 | 6222 => Some("Spell_Shadow_AbominationExplosion"),
            687 | 696 => Some("Spell_Shadow_RagingScream"),
            688 => Some("Spell_Shadow_Imp"),
            697 => Some("Spell_Shadow_SummonVoidWalker"),
            712 => Some("Spell_Shadow_SummonSuccubus"),
            691 => Some("Spell_Shadow_SummonFelHunter"),
            6215 => Some("Spell_Shadow_Fear"),
            1454 => Some("Spell_Shadow_LifeDrain02"),
            5697 => Some("Spell_Shadow_LifeDrain"),
            5782 => Some("Spell_Shadow_Possession"),
            // Druide
            5176..=5178 => Some("Spell_Nature_Lightning"),
            774 | 1058 | 1430 => Some("Spell_Nature_ResistNature"),
            8936 | 8938 | 8939 => Some("Spell_Nature_HealingTouch"),
            5487 => Some("Ability_Racial_BearForm"),
            768 => Some("Ability_Druid_CatForm"),
            1066 => Some("Ability_Druid_AquaticForm"),
            783 => Some("Ability_Druid_TravelForm"),
            33891 => Some("Ability_Druid_TreeofLife"),
            24858 => Some("Spell_Nature_StarFall"),
            // Chaman
            403 | 529 | 548 => Some("Spell_Nature_Lightning"),
            331 | 332 | 547 => Some("Spell_Nature_MagicImmunity"),
            8017..=8019 => Some("Spell_Nature_RockBiter"),
            8042 | 8044 | 8045 => Some("Spell_Nature_EarthShock"),
            8024 | 8027 => Some("Spell_Fire_FlameShock"),
            8033 | 8038 => Some("Spell_Frost_FrostShock"),
            3599 => Some("Spell_Fire_SearingTotem"),
            5394 => Some("Spell_Frost_SummonWaterElemental"),
            // Chevalier de la Mort
            49892 | 49903 | 49904 => Some("Spell_DeathKnight_DeathCoil"),
            45462 => Some("Spell_DeathKnight_PlagueStrike"),
            45477 => Some("Spell_DeathKnight_IcyTouch"),
            49998 => Some("Spell_DeathKnight_DeathStrike"),
            47541 => Some("Spell_DeathKnight_DeathCoil"),
            46584 => Some("Spell_Shadow_RaiseDead"),
            49576 => Some("Spell_DeathKnight_DeathGrip"),
            48707 => Some("Spell_Shadow_AntiMagicShell"),
            48792 => Some("Spell_DeathKnight_IceBoundFortitude"),
            49206 => Some("Spell_DeathKnight_SummonGargoyle"),
            _ => None,
        }
    }

    /// Récupère le nom d'icône pour un display_id d'objet (ex: "INV_Sword_04")
    pub fn get_item_icon_name(&self, display_id: u32) -> Option<&str> {
        self.display_to_icon.get(&display_id).map(|s| s.as_str())
    }
}


/// Nom de la ressource dépensée par un sort, depuis le champ `PowerType`
/// de Spell.dbc (même mapping que WoWee -- `src/ui/spellbook_screen.cpp`).
fn power_type_name(power_type: u8) -> &'static str {
    match power_type {
        1 => "Rage",
        3 => "Énergie",
        4 => "Concentration",
        _ => "Mana",
    }
}

/// Normalise un chemin ou identifiant d'icône pour l'extraction
fn sanitize_icon_name(raw: &str) -> String {
    let s = raw.trim();
    let s = s.strip_prefix(r"Interface\Icons\").unwrap_or(s);
    let s = s.strip_prefix(r"INTERFACE\ICONS\").unwrap_or(s);
    let s = s.strip_prefix(r"Interface/Icons/").unwrap_or(s);
    let s = s.strip_prefix(r"interface/icons/").unwrap_or(s);
    let s = s.strip_suffix(".blp").unwrap_or(s);
    let s = s.strip_suffix(".BLP").unwrap_or(s);
    s.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net_entities::ItemInfo;

    #[test]
    fn test_sanitize_icon_name() {
        assert_eq!(sanitize_icon_name(r"Interface\Icons\Ability_Warrior_Charge.blp"), "Ability_Warrior_Charge");
        assert_eq!(sanitize_icon_name(r"INTERFACE\ICONS\INV_SWORD_04.BLP"), "INV_SWORD_04");
        assert_eq!(sanitize_icon_name("Spell_Fire_Fireball02"), "Spell_Fire_Fireball02");
        assert_eq!(sanitize_icon_name("Interface/Icons/INV_Boots_01.blp"), "INV_Boots_01");
    }

    /// TSK-791 : temps d'incantation et portée lus dans `Spell.dbc` 3.3.5a,
    /// sur des sorts dont le client d'origine donne les valeurs.
    #[test]
    fn tsk791_temps_d_incantation_et_portee_des_sorts_connus() {
        let cache = IconCache::new();
        if cache.mpq_set.is_none() || cache.spell_to_cast_time.is_empty() {
            return; // pas de client 3.3.5a monté sur cette machine
        }
        // Pierre de foyer : 10 s d'incantation.
        assert_eq!(cache.get_spell_cast_time_ms(8690), Some(10_000));
        // Attaque automatique : instantanée.
        assert_eq!(cache.get_spell_cast_time_ms(6603), Some(0));
        // Boule de feu : 35 m.
        assert_eq!(cache.get_spell_range(133).map(|(_, max)| max), Some(35.0));
        // Charge : de 8 à 25 m.
        assert_eq!(cache.get_spell_range(100), Some((8.0, 25.0)));
        // Coûts mesurés sur Spell.dbc 3.3.5a : Frappe héroïque 15 rage (stocké 150),
        // Attaque sournoise 60 énergie, Boule de feu 8 % de la mana de base (pas de coût fixe).
        assert_eq!(cache.get_spell_cost_raw(78), Some((15, 1)));
        assert_eq!(cache.get_spell_cost_raw(53), Some((60, 3)));
        assert_eq!(cache.get_spell_cost_raw(133), Some((0, 0)));
        assert_eq!(cache.get_spell_cost_pct(133), Some(8));
        assert_eq!(cache.get_spell_cost_pct(78), None);
        // TSK-812 : Boule de feu est de la famille mage (3), Puyazo voleur (8).
        assert_eq!(cache.get_spell_cout_traits(133).map(|t| t.famille_nom), Some(3));
        assert_eq!(cache.get_spell_cout_traits(5938).map(|t| t.famille_nom), Some(8));
        // Vitesse imposée par la forme : chat 1000 ms, ours 2500 ms, voyage 0.
        let formes = cache.shapeshift_attack_speeds();
        assert_eq!(formes.get(&1), Some(&1000));
        assert_eq!(formes.get(&5), Some(&2500));
        assert_eq!(formes.get(&3), Some(&0));
        // TSK-813 : les sorts de forme du druide donnent les vrais numéros du serveur.
        for (sort, forme) in [(768u32, 1u8), (783, 3), (1066, 4), (5487, 5), (9634, 8), (33943, 29), (40120, 27), (24858, 31), (33891, 2)] {
            assert_eq!(cache.get_spell_shapeshift_form(sort), Some(forme), "sort {sort}");
        }
        // Un sort ordinaire n'est pas une forme.
        assert_eq!(cache.get_spell_shapeshift_form(133), None);
    }

    /// TSK-811 : traits de coût lus dans `Spell.dbc` 3.3.5a, sur des sorts dont on connaît la
    /// nature (mesurés sur le client réel).
    #[test]
    fn tsk811_traits_de_cout_des_sorts_connus() {
        let cache = IconCache::new();
        if cache.mpq_set.is_none() || cache.spell_cout_traits.is_empty() {
            return; // pas de client 3.3.5a monté sur cette machine
        }
        // Imposition des mains : draine toute la mana, école sacré (2).
        let imposition = cache.get_spell_cout_traits(17233).expect("17233");
        assert!(imposition.tout_le_mana && !imposition.vitesse_d_arme);
        assert_eq!(imposition.ecole, 2);
        // Puyazo : le coût grandit avec la vitesse d'arme, école physique, 20 d'énergie fixes.
        let puyazo = cache.get_spell_cout_traits(5938).expect("5938");
        assert!(puyazo.vitesse_d_arme && !puyazo.tout_le_mana);
        assert_eq!(puyazo.ecole, 1);
        assert_eq!(cache.get_spell_cost_raw(5938), Some((20, 3)));
        // Boule de feu : famille mage, bit 0 et bit asymétrique du troisième mot, feu (4).
        let boule = cache.get_spell_cout_traits(133).expect("133");
        assert_eq!(boule.ecole, 4);
        assert_eq!(boule.famille, [1, 0, 8]);
        // Cauce de salud (755) coûte de la vie : le type de ressource -2 devient 254.
        assert_eq!(cache.get_spell_cost_raw(755), Some((11, 254)));
        // Ira sangrienta (2687) : aucun coût fixe, 16 % de la vie de base.
        assert_eq!(cache.get_spell_cost_raw(2687), Some((0, 254)));
        assert_eq!(cache.get_spell_cost_pct(2687), Some(16));
    }

    #[test]
    fn test_icon_cache_dbc_and_spell_mappings() {
        let cache = IconCache::new();

        // Vérifie les sorts majeurs de WoW
        let charge_icon = cache.get_spell_icon_name(100);
        assert!(charge_icon.is_some(), "Le sort Charge (100) doit avoir une icône");
        assert!(charge_icon.unwrap().to_lowercase().contains("charge"));

        let fireball_icon = cache.get_spell_icon_name(133);
        println!("Fireball 133 icon: {:?}", fireball_icon);
        assert!(fireball_icon.is_some(), "La Boule de feu (133) doit avoir une icône");

        let rend_icon = cache.get_spell_icon_name(772);
        assert!(rend_icon.is_some(), "Pourfendre (772) doit avoir une icône");

        // Si les MPQ WotLK sont présents sur la machine, tester l'indexation DBC
        if cache.mpq_set.is_some() {
            println!("SpellIcon entrées DBC: {}", cache.spell_icon_id_to_path.len());
            println!("Spell.dbc sorts mappés: {}", cache.spell_to_icon.len());
            println!("ItemDisplayInfo.dbc apparences: {}", cache.display_to_icon.len());

            assert!(cache.spell_to_icon.len() > 1000);
            assert!(cache.display_to_icon.len() > 1000);

            // Display ID 222 -> INV_Boots_01
            let boots_icon = cache.get_item_icon_name(222);
            assert_eq!(boots_icon, Some("INV_Boots_01"));
        }
    }

    /// TSK-319 (portage Quest3Debug, ex-TSK-009/DEC-013) : régression sur le
    /// double format `Spell.dbc` (vanilla/Turtle `field_count=173` vs WotLK
    /// `field_count=239` -- offsets IconID/Name/Description/PowerType/
    /// ManaCost différents). Fonction pure (pas de MPQ, pas de variable
    /// d'environnement globale -- évite toute race avec les autres tests qui
    /// appellent `IconCache::new()` en parallèle).
    #[test]
    fn test_spell_dbc_field_offsets_vanilla_vs_wotlk() {
        assert_eq!(spell_dbc_field_offsets(173), (117, 120, 138, 31, 32), "layout vanilla/Turtle");
        assert_eq!(spell_dbc_field_offsets(239), (139, 142, 176, 41, 42), "layout WotLK");
    }

    /// Vérifie en plus, sur les vrais fichiers `Spell.dbc` des deux clients
    /// présents sur ce poste (ignoré si absent), que les offsets choisis
    /// résolvent bien le NOM du sort 133 ("Fireball") -- vérification sûre
    /// pour les DEUX formats (contrairement au coût en mana : WotLK 3.0+ a
    /// supprimé le déclassement de sorts ("downranking"), les vieux rangs
    /// bas comme Fireball rang 1 ont souvent leur coût neutralisé/zéroé dans
    /// la DBC WotLK -- différence de JEU légitime, pas un bug de détection
    /// d'offset, donc pas assertée ici). Le coût en mana vanilla (30, valeur
    /// de référence connue et stable) reste vérifié côté vanilla uniquement.
    #[test]
    fn test_spell_dbc_name_and_cost_vanilla_and_wotlk() {
        let clients: [(&str, &str, Option<u32>); 2] = [
            ("vanilla/Turtle", &quest3d_mpq::wow("clients/Capybara WoW v1181 HD v3 2/Game/Data"), Some(30)),
            ("WotLK", quest3d_mpq::chemin_du_client_de_test(), None),
        ];
        for (label, dir, expected_mana_cost) in clients {
            if !std::path::Path::new(dir).existe() {
                eprintln!("Client {label} absent de ce poste, sondage ignoré");
                continue;
            }
            let mpq = MpqSet::open(dir, &[] as &[&str]).unwrap_or_else(|e| panic!("ouverture MpqSet {label} : {e}"));
            let data = mpq.read(r"DBFilesClient\Spell.dbc").unwrap_or_else(|| panic!("lecture Spell.dbc {label}"));
            let table = DbcTable::parse(&data).unwrap_or_else(|e| panic!("parse Spell.dbc {label} : {e}"));
            let (_icon, name_field, _desc, _power_type_field, mana_cost_field) = spell_dbc_field_offsets(table.field_count);
            let row = table.get_row(133).unwrap_or_else(|| panic!("spell 133 (Fireball) absent pour {label}"));
            assert_eq!(
                row.get_string(name_field),
                "Fireball",
                "nom du sort 133 incorrect pour {label} (field_count={}) -- offsets Spell.dbc probablement mal détectés",
                table.field_count
            );
            if let Some(expected) = expected_mana_cost {
                assert_eq!(
                    row.get_u32(mana_cost_field),
                    expected,
                    "coût en mana de Fireball rang 1 incorrect pour {label}"
                );
            }
        }
    }

    #[test]
    fn test_item_info_fallback_icons() {
        let sword = ItemInfo {
            name: "Épée rouillée".to_string(),
            quality: 1,
            class: 2,
            subclass: 7,
            inventory_type: 0,
            display_id: 0,
            ..Default::default()
        };
        assert_eq!(sword.fallback_blp_icon(), "INV_Sword_04");

        let potion = ItemInfo {
            name: "Potion de soins".to_string(),
            quality: 1,
            class: 0,
            subclass: 1,
            inventory_type: 0,
            display_id: 0,
            ..Default::default()
        };
        assert_eq!(potion.fallback_blp_icon(), "INV_Potion_51");

        let bag = ItemInfo {
            name: "Petit sac".to_string(),
            quality: 1,
            class: 1,
            subclass: 0,
            inventory_type: 0,
            display_id: 0,
            ..Default::default()
        };
        assert_eq!(bag.fallback_blp_icon(), "INV_Misc_Bag_08");
    }

    #[test]
    fn test_wow_ui_textures_in_mpq() {
        let cache = IconCache::new();
        if let Some(ref mpq) = cache.mpq_set {
            let textures_to_check = [
                r"Interface\PaperDollInfoFrame\UI-Character-General-TopLeft.blp",
                r"Interface\PaperDollInfoFrame\UI-Character-General-TopRight.blp",
                r"Interface\PaperDollInfoFrame\UI-Character-General-BottomLeft.blp",
                r"Interface\PaperDollInfoFrame\UI-Character-General-BotLeft.blp",
                r"Interface\PaperDollInfoFrame\UI-Character-General-BottomRight.blp",
                r"Interface\PaperDollInfoFrame\UI-Character-General-BotRight.blp",
                r"Interface\PaperDollInfoFrame\UI-Character-StatBackground.blp",
                r"Interface\PaperDollInfoFrame\UI-Character-CharacterTab-TopLeft.blp",
                r"Interface\PaperDollInfoFrame\UI-Character-CharacterTab-BottomLeft.blp",
                r"Interface\PaperDollInfoFrame\UI-Character-CharacterTab-BotLeft.blp",
                r"Interface\PaperDoll\UI-PaperDoll-Slot-Head.blp",
                r"Interface\Buttons\UI-MicroButtonCharacter-Up.blp",
                r"Interface\Buttons\UI-MicroButton-Char-Up.blp",
                r"Interface\Buttons\UI-MicroButton-Character-Up.blp",
            ];
            for path in textures_to_check {
                let found = mpq.read(path).is_some();
                println!("CHECK {path} => {found}");
            }
        }
    }
}

#[cfg(test)]
mod tests_teleports_de_mage {
    use super::*;

    /// TSK-829 : le client connait-il, dans ses tables, les sorts de teleportation et de portail du mage ?
    /// Releve (pas une assertion de conformite) : un trou ici expliquerait « pas cable ».
    #[test]
    fn les_sorts_de_teleportation_du_mage_existent_dans_les_tables_du_client() {
        let cache = IconCache::new();
        if cache.mpq_set.is_none() || cache.spell_to_cast_time.is_empty() {
            return;
        }
        let ids: [(u32, &str); 24] = [
            (3561, "tp Hurlevent"), (3562, "tp Forgefer"), (3563, "tp Fossoyeuse"), (3565, "tp Darnassus"),
            (3566, "tp Thunder Bluff"), (3567, "tp Orgrimmar"), (32271, "tp Exodar"), (32272, "tp Lune-d'argent"),
            (33690, "tp Shattrath A"), (35715, "tp Shattrath H"), (49358, "tp Stonard"), (49359, "tp Theramore"),
            (53140, "tp Dalaran"), (10059, "portail Hurlevent"), (11416, "portail Forgefer"), (11417, "portail Orgrimmar"),
            (11418, "portail Fossoyeuse"), (11419, "portail Darnassus"), (11420, "portail Thunder Bluff"), (32266, "portail Exodar"),
            (32267, "portail Lune-d'argent"), (33691, "portail Shattrath A"), (35717, "portail Shattrath H"), (53142, "portail Dalaran"),
        ];
        for (id, nom) in ids {
            println!(
                "[tp-spells] {id} {nom} : nom={:?} icone={:?} incantation_ms={:?}",
                cache.get_spell_name(id), cache.get_spell_icon_name(id), cache.get_spell_cast_time_ms(id)
            );
        }
    }
}

/// TSK-1069 : forme -> page de barre d'action (`SpellShapeshiftForm.dbc` 3.3.5a, 35 colonnes).
pub fn barres_de_forme(table: &DbcTable) -> HashMap<u8, u32> {
    if table.field_count != 35 {
        return HashMap::new();
    }
    (0..table.record_count).filter_map(|i| table.get_row_by_index(i)).map(|r| (r.get_u32(0) as u8, r.get_u32(1))).collect()
}

/// TSK-1067 : formes portant `SHAPESHIFT_FLAG_STANCE` (table 3.3.5a, 35 colonnes).
pub fn postures_de_forme(table: &DbcTable) -> HashSet<u8> {
    if table.field_count != 35 {
        return HashSet::new();
    }
    (0..table.record_count).filter_map(|i| table.get_row_by_index(i)).filter(|r| r.get_u32(19) & 1 != 0).map(|r| r.get_u32(0) as u8).collect()
}

#[cfg(test)]
mod tests_tsk1069 {
    /// Table du client reel : chat (1) -> page 1, ours (5) et ours redoutable (8) -> page 3,
    /// moonkin (31) -> page 4 ; posture de combat du guerrier (17) -> page 1.
    #[test]
    fn la_page_de_barre_de_chaque_forme_se_lit_dans_la_table() {
        let Ok(dir) = quest3d_plateforme::env::var("QUEST3D_MPQ_CLIENT") else { return };
        let principal = std::path::Path::new(&dir);
        let enus = principal.join("enUS");
        let extra: Vec<&std::path::Path> = if enus.is_dir() { vec![enus.as_path()] } else { vec![] };
        let Ok(mpq) = quest3d_mpq::MpqSet::open(principal, &extra) else { return };
        let t = quest3d_formats::dbc::DbcTable::parse(&mpq.read(r"DBFilesClient\SpellShapeshiftForm.dbc").unwrap()).unwrap();
        let b = super::barres_de_forme(&t);
        println!("{:?}", { let mut v: Vec<_> = b.iter().filter(|(_, p)| **p != 0).collect(); v.sort(); v });
        assert_eq!((b.get(&1), b.get(&5), b.get(&8), b.get(&31), b.get(&17)), (Some(&1), Some(&3), Some(&3), Some(&4), Some(&1)));
        // TSK-1067 : mesure : postures du guerrier (17-19), et aussi arbre de vie (2) et moonkin (31), que le
        // serveur traite comme hors forme ; chat (1), ours (5), ours redoutable (8), voyage (3) n'en sont pas.
        let p = super::postures_de_forme(&t);
        assert!([17, 18, 19, 2, 31].iter().all(|f| p.contains(f)), "postures : {p:?}");
        assert!([1, 3, 5, 8].iter().all(|f| !p.contains(f)), "formes : {p:?}");
    }
}

#[cfg(test)]
mod tests_tsk813_formes_et_sorts {
    use super::*;

    /// C08 : exigences de forme lues du vrai `Spell.dbc` ; C06 : releve des effets d'aura de chaque
    /// forme et de son sort passif (aura, valeur, misc), imprime pour l'audit. Muet sans client.
    #[test]
    fn exigences_de_forme_et_effets_des_formes_du_client() {
        let cache = IconCache::new();
        let Some(mpq) = cache.mpq_set.clone() else { return };
        if cache.spell_to_cast_time.is_empty() {
            return;
        }
        let maul = cache.exigence_de_forme(6807).expect("Mutiler exige une forme");
        assert_eq!(maul.formes & ((1 << 4) | (1 << 7)), (1 << 4) | (1 << 7), "Mutiler : ours et ours redoutable, {maul:?}");
        let griffe = cache.exigence_de_forme(1082).expect("Griffe exige une forme");
        assert_eq!(griffe.formes & 1, 1, "Griffe : felin, {griffe:?}");
        let toucher = cache.exigence_de_forme(5185).expect("Toucher guerisseur");
        assert!(toucher.hors_forme, "Toucher guerisseur : NOT_SHAPESHIFT, {toucher:?}");
        use quest3d_lua::state::RefusDeForme;
        assert_eq!(maul.verifier(0, false), Some(RefusDeForme::FormeRequise));
        assert_eq!(maul.verifier(5, false), None);
        assert_eq!(griffe.verifier(5, false), Some(RefusDeForme::FormeRequise), "Griffe en ours");

        let Some(table) = mpq.read(r"DBFilesClient\Spell.dbc").and_then(|d| DbcTable::parse(&d).ok()) else { return };
        if table.field_count != 234 {
            return;
        }
        let ligne = |id: u32| (0..table.record_count).filter_map(|i| table.get_row_by_index(i)).find(|r| r.get_u32(0) == id);
        let mut formes_vues = Vec::new();
        for (id, nom) in [
            (768, "Felin"), (3025, "Felin passif"), (5487, "Ours"), (1178, "Ours passif"), (9634, "Ours redoutable"),
            (9635, "Ours redoutable passif"), (783, "Voyage"), (5419, "Voyage passif"), (1066, "Aquatique"),
            (5421, "Aquatique passif"), (24858, "Selenien"), (24905, "Selenien passif"), (33891, "Arbre de vie"),
            (33943, "Vol"), (40120, "Vol rapide"),
        ] {
            let Some(r) = ligne(id) else {
                println!("[TSK-813 C06] {id} {nom} : absent de Spell.dbc");
                continue;
            };
            let effets: Vec<String> = (0..3)
                .filter(|i| r.get_u32(71 + i) != 0)
                .map(|i| format!("effet {} aura {} valeur {} misc {}", r.get_u32(71 + i), r.get_u32(95 + i), r.get_u32(80 + i) as i32 + 1, r.get_u32(110 + i)))
                .collect();
            println!("[TSK-813 C06] {id} {nom} : {}", effets.join(" | "));
            for i in 0..3 {
                if r.get_u32(95 + i) == 36 {
                    formes_vues.push((id, r.get_u32(110 + i)));
                }
            }
        }
        // SPELL_AURA_MOD_SHAPESHIFT (36) porte le numero de forme en misc.
        assert!(formes_vues.contains(&(768, 1)), "{formes_vues:?}");
        assert!(formes_vues.contains(&(5487, 5)), "{formes_vues:?}");
        assert!(formes_vues.contains(&(9634, 8)), "{formes_vues:?}");
    }
}
