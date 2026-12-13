//! [Réseau QN-7bis] TSK-079 -- rendu placeholder des *autres* entités
//! (joueurs, PNJ, monstres, gameobjects) à partir des `ObjectUpdate` reçus
//! sur `SMSG_UPDATE_OBJECT` (déjà parsés, TSK-031/033). `net_movement.rs`
//! draine les `WorldEvent` et met les `ObjectUpdate` de côté dans
//! `PendingObjectUpdates` plutôt que de les appliquer directement --
//! `apply_object_updates_system` les consomme ici avec un budget par frame
//! (cf. `docs/QUEST3D_NETWORK_PLAN.md` QN-8) et maintient une table
//! `guid -> Entity` (même pattern que `EntityManager::{addEntity,
//! removeEntity,getEntity}` dans wowee, `include/game/entity.hpp`).

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::collections::{HashMap, VecDeque};

use bevy::animation::graph::{AnimationGraph, AnimationGraphHandle, AnimationNodeIndex};
use bevy::animation::AnimationPlayer;
use bevy::prelude::*;

use crate::camera_follow::{Avatar, AvatarAnimState, M2_YAW_OFF};
use crate::coords::{to_scene, zup_rotation};
use quest3d_net::world::combat::CombatEvent;
use quest3d_net::world::update_object::{ObjectType, ObjectUpdate, Position, SplinePoint, UpdateFields};
use quest3d_net::world::WorldCommand;
use crate::net_shared::{PlayerWorldPos, WorldConnection};
use crate::tiles::WorldOrigin;

/// File d'attente des `ObjectUpdate` reçus mais pas encore appliqués à
/// l'ECS -- alimentée par `net_movement::world_events_system`, consommée
/// ici par petits paquets pour ne pas geler une frame si le serveur envoie
/// beaucoup d'entités d'un coup (ex. arrivée dans une ville).
#[derive(Resource, Default)]
pub struct PendingObjectUpdates(pub VecDeque<ObjectUpdate>);

impl PendingObjectUpdates {
    /// TSK-1230 (C3) : empile les mises a jour d'un evenement du monde 4.4.x (`quest3d-net-moderne`) dans la meme
    /// file que WotLK ; `apply_object_updates_system` les consomme sans distinction. Le GUID interne est
    /// `quest3d_pont_cata::pont::guid_interne` (a utiliser aussi pour `WorldStatus::InWorld`).
    #[allow(dead_code)] // la connexion 4.4.x n'est pas encore branchee a la boucle de jeu (`connection_native.rs`)
    #[cfg(feature = "cata")]
    pub fn empiler_evenement_moderne(&mut self, e: &quest3d_net_moderne::evenements::monde::EvenementMonde) {
        self.0.extend(quest3d_pont_cata::pont::mises_a_jour(e));
    }
}

/// File d'attente des `CombatEvent` (TSK-082 volet 2) -- même pattern que
/// `PendingObjectUpdates`, alimentée par `net_movement::world_events_system`,
/// consommée par `apply_combat_events_system`.
#[derive(Resource, Default)]
pub struct PendingCombatEvents(pub VecDeque<CombatEvent>);

/// TSK-365 -- codes d'erreur `SMSG_INVENTORY_CHANGE_FAILURE` (0x112) reçus, même pattern que
/// `PendingObjectUpdates` -- alimentée par `net_movement::world_events_system`, consommée par le
/// harnais de test E2E (scénario `equip_swap`) comme assertion négative.
#[derive(Resource, Default)]
pub struct PendingInventoryErrors(pub VecDeque<u8>);

/// TSK-082 (suite) -- noms lisibles résolus (`WorldEvent::PlayerName`/
/// TSK-207 -- Informations détaillées d'un objet (nom, qualité, classe, sous-classe, type d'inventaire, display_id)
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ItemInfo {
    pub name: String,
    pub quality: u8,
    pub class: u32,
    pub subclass: u32,
    pub inventory_type: u32,
    pub display_id: u32,
    /// TSK-632 -- ce que porte la suite de `SMSG_ITEM_QUERY_SINGLE_RESPONSE`.
    /// `None` veut dire « pas envoye », pas « zero » : un anneau n'a pas de
    /// durabilite, une piece cassee en a une qui vaut zero.
    pub item_level: Option<u32>,
    pub required_level: Option<u32>,
    pub stats: Vec<(u32, i32)>,
    pub armor: Option<i32>,
    pub damage: Option<(f32, f32)>,
    pub delay_ms: Option<u32>,
    pub max_durability: Option<u32>,
    /// TSK-955 -- chasses (couleurs) et `GemProperties.dbc` d'une gemme.
    pub socket_colors: [u32; 3],
    pub gem_properties: u32,
    /// TSK-544 -- vrai si la fiche vient de ce serveur
    /// (`SMSG_ITEM_QUERY_SINGLE_RESPONSE`), faux si elle vient des donnees
    /// prechargees (`item_templates.json`), tirees d'une autre base : sur
    /// AzerothCore, l'objet 50432 est « Diseased Wolf Pelt », le prechargement
    /// l'appelait « Bracers of the Inevitable Fate ».
    pub du_serveur: bool,
    /// TSK-688 -- premiere page du texte lisible (0 : l'objet ne se lit pas) et
    /// identifiant de son support (`PageTextMaterial.dbc`).
    pub page_text: u32,
    pub page_material: u32,
    /// TSK-781 -- sorts de l'objet (declencheur, recharge) tels que le serveur les decrit.
    pub spells: Vec<quest3d_net::world::name_query::ItemSpell>,
    /// TSK-750 -- liaison, unicite, classes, resistances, blocage, description.
    pub details: quest3d_net::world::name_query::DetailsDObjet,
}

impl ItemInfo {
    /// Retourne le symbole/icône visuelle et le libellé de catégorie
    pub fn icon_and_type(&self) -> (&'static str, &'static str) {
        match self.class {
            2 => match self.subclass {
                7 | 8 => ("🗡️", "Épée"),
                0 | 1 => ("🪓", "Hache"),
                4 | 5 => ("🔨", "Masse"),
                15 => ("🗡️", "Dague"),
                10 => ("🪄", "Bâton"),
                2 | 3 | 18 => ("🏹", "Arme à distance"),
                19 => ("✨", "Baguette"),
                6 => ("🔱", "Arme d'hast"),
                13 => ("🥊", "Pugilat"),
                20 => ("🎣", "Canne à pêche"),
                _ => ("⚔️", "Arme"),
            },
            4 => match self.inventory_type {
                14 => ("🛡️", "Bouclier"),
                1 => ("🪖", "Tête"),
                2 => ("📿", "Collier"),
                3 => ("🛡️", "Épaulières"),
                4 => ("👕", "Chemise"),
                5 | 20 => ("🥋", "Torse"),
                6 => ("🎗️", "Taille"),
                7 => ("👖", "Jambières"),
                8 => ("👢", "Pieds"),
                9 => ("🧤", "Poignets"),
                10 => ("🥊", "Mains"),
                11 => ("💍", "Anneau"),
                12 => ("🔮", "Bijou"),
                16 => ("🧥", "Dos"),
                19 => ("🏷️", "Tabard"),
                _ => ("🛡️", "Armure"),
            },
            0 => match self.subclass {
                1 => ("🧪", "Potion"),
                2 => ("⚗️", "Élixir"),
                3 => ("🧴", "Flacon"),
                4 => ("🍖", "Nourriture"),
                5 => ("🍖", "Nourriture"),
                7 => ("🩹", "Bandage"),
                _ => ("🧪", "Consommable"),
            },
            1 => ("🎒", "Conteneur"),
            12 => ("📜", "Quête"),
            7 => ("⛏️", "Composant"),
            9 => ("📖", "Recette"),
            15 => ("📦", "Divers"),
            _ => ("📦", "Objet"),
        }
    }

    /// Retourne le nom de fichier d'icône Blizzard officiel de secours (ex: "INV_Sword_04")
    pub fn fallback_blp_icon(&self) -> &'static str {
        match self.class {
            2 => match self.subclass {
                7 | 8 => "INV_Sword_04",
                0 | 1 => "INV_Axe_02",
                4 | 5 => "INV_Mace_01",
                15 => "INV_Weapon_ShortBlade_01",
                10 => "INV_Staff_08",
                2 | 3 | 18 => "INV_Weapon_Bow_05",
                19 => "INV_Wand_01",
                6 => "INV_Spear_02",
                13 => "INV_Gauntlets_04",
                20 => "Trade_Fishing",
                _ => "INV_Sword_04",
            },
            4 => match self.inventory_type {
                14 => "INV_Shield_04",
                1 => "INV_Helmet_08",
                2 => "INV_Jewelry_Necklace_01",
                3 => "INV_Shoulder_02",
                4 => "INV_Shirt_01",
                5 | 20 => "INV_Chest_Cloth_17",
                6 => "INV_Belt_01",
                7 => "INV_Pants_01",
                8 => "INV_Boots_01",
                9 => "INV_Bracer_01",
                10 => "INV_Gauntlets_04",
                11 => "INV_Jewelry_Ring_03",
                12 => "INV_Misc_Gem_01",
                16 => "INV_Misc_Cape_01",
                19 => "INV_Shirt_GuildTabard_01",
                _ => "INV_Chest_Cloth_17",
            },
            0 => match self.subclass {
                1 => "INV_Potion_51",
                2 => "INV_Potion_24",
                3 => "INV_Potion_08",
                5 => "INV_Misc_Food_10",
                7 => "INV_Misc_Bandage_01",
                _ => "INV_Potion_51",
            },
            1 => "INV_Misc_Bag_08",
            12 => "INV_Misc_Book_09",
            7 => "INV_Ore_Copper_01",
            9 => "INV_Scroll_03",
            15 => "INV_Box_01",
            _ => "INV_Misc_QuestionMark",
        }
    }
}


impl NameCache {
    /// TSK-781 -- le sort a l'utilisation (declencheur 0) de l'objet de cette entree : celui que
    /// `CMSG_USE_ITEM` doit annoncer. 0 tant que la fiche du serveur n'est pas arrivee.
    pub fn sort_d_utilisation(&self, entry: u32) -> u32 {
        self.items.get(&entry).and_then(|i| i.spells.iter().find(|s| s.trigger == 0)).map_or(0, |s| s.spell)
    }

    /// Meme chose a partir du GUID d'un exemplaire.
    pub fn sort_d_utilisation_du_guid(&self, guid: u64) -> u32 {
        self.item_guid_to_entry
            .get(&guid)
            .or_else(|| self.item_guid_to_entry.get(&(guid & 0xFFFF_FFFF)))
            .map_or(0, |e| self.sort_d_utilisation(*e))
    }
}

/// `CreatureName`, alimenté par `net_movement::world_events_system`). Les
/// créatures sont indexées par entrée (template), pas par GUID d'instance --
/// même nom pour toutes les instances d'un même monstre.
#[derive(Resource)]
pub struct NameCache {
    pub players: HashMap<u64, String>,
    /// TSK-779 : classe de chaque joueur (reponse de requete de nom).
    pub classes_joueurs: HashMap<u64, u8>,
    /// TSK-984 suite : (race, sexe 0 homme 1 femme) de chaque joueur, pour ses sons d'emote.
    pub identites_joueurs: HashMap<u64, (u8, u8)>,
    /// TSK-779 : messages de chat dont l'emetteur n'a pas encore de nom, avec le
    /// nombre d'appels du systeme restant avant d'y renoncer, et messages a rejouer.
    pub chat_en_attente: Vec<(quest3d_net::world::chat::ChatMessage, u32)>,
    pub chat_a_rejouer: Vec<quest3d_net::world::chat::ChatMessage>,
    pub noms_abandonnes: std::collections::HashSet<u64>,
    /// TSK-1000 : joueurs ignores (liste de contacts) : leurs chuchotements sont rejetes (`CMSG_CHAT_IGNORED`).
    pub ignores: std::collections::HashSet<u64>,
    pub creatures: HashMap<u32, String>,
    /// TSK-992 : nom de chaque familier (GUID -> nom), numero de familier par GUID et requetes
    /// `CMSG_PET_NAME_QUERY` a envoyer `(numero, guid)`.
    pub familiers: HashMap<u64, String>,
    pub familier_numero: HashMap<u64, u32>,
    pub familiers_a_demander: Vec<(u32, u64)>,
    pub items: HashMap<u32, ItemInfo>,
    pub item_guid_to_entry: HashMap<u64, u32>,
    pub item_guid_to_count: HashMap<u64, u32>,
    /// TSK-723 -- entree -> prix de vente en cuivre, tel que le serveur l'a
    /// annonce dans `SMSG_ITEM_QUERY_SINGLE_RESPONSE`.
    pub item_sell_price: HashMap<u32, u32>,
    /// TSK-547 : categorie d'outil des objets connus du serveur (entree -> `TotemCategory.dbc`).
    pub item_totem_category: HashMap<u32, u32>,
    /// TSK-661 : taille maximale d'une pile, par entree d'objet.
    pub item_stackable: HashMap<u32, u32>,
    /// TSK-837 : un maitre propose de remettre les talents a zero `(GUID du maitre, cout en cuivre)`.
    pub remise_a_zero_en_attente: Option<(u64, u32)>,
    /// TSK-632 -- GUID -> (durabilite courante, durabilite maximale). Elle
    /// appartient a l'exemplaire, pas au modele : deux epees du meme type
    /// n'ont pas la meme usure.
    pub item_guid_to_durability: HashMap<u64, (u32, Option<u32>)>,
    /// TSK-955 -- enchantements des trois chasses de chaque exemplaire (gemmes serties).
    pub item_guid_to_gemmes: HashMap<u64, [u32; 3]>,
    pub creature_entry_to_display: HashMap<u32, u32>,
    /// TSK-807 : famille (`CreatureFamily.dbc`) de chaque creature dont le template est connu.
    pub creature_families: HashMap<u32, u32>,
    /// TSK-489 -- GUID -> entry des GameObjects rencontrés (mêmes principes
    /// que `item_guid_to_entry`), nécessaire pour reconnaître un coffre de
    /// guilde (`entry` connu, ex. 144131) au moment de l'interaction --
    /// Quest3D n'a pas de `CMSG_GAMEOBJECT_QUERY`, donc `entry` doit déjà
    /// avoir été vu via `ObjectUpdate::Create`.
    pub gameobject_guid_to_entry: HashMap<u64, u32>,
    /// TSK-488 -- GUID -> type de GameObject (`GAMEOBJECT_BYTES_1`).
    pub gameobject_guid_to_type: HashMap<u64, u8>,
    /// TSK-781 -- aubergiste qui attend la confirmation de la liaison du foyer (`SMSG_BINDER_CONFIRM`).
    pub binder_en_attente: Option<u64>,
    /// TSK-531 -- GUID -> nombre de slots des conteneurs équipés
    pub container_num_slots: HashMap<u64, u32>,
    /// TSK-531 -- GUID -> liste des GUIDs des objets contenus dans le sac
    pub container_slots: HashMap<u64, Vec<Option<u64>>>,
}

/// TSK-756 : ces tables viennent de la base du serveur, pas des MPQ ; elles vivent sous
/// `assets/` et plus dans le dossier du bake.
fn load_json_data(filename: &str) -> Option<String> {
    let candidates = [
        format!("assets/{filename}"),
        format!("{}/assets/{filename}", crate::chemins::racine().display()),
    ];
    for path in &candidates {
        if let Ok(data) = quest3d_plateforme::fs::read_to_string(path) {
            return Some(data);
        }
    }
    None
}

impl Default for NameCache {
    fn default() -> Self {
        let mut entry_to_display = HashMap::new();
        if let Some(data) = load_json_data("creature_entry_to_display.json") {
            if let Ok(parsed) = serde_json::from_str::<HashMap<u32, u32>>(&data) {
                entry_to_display = parsed;
            }
        }
        let mut creatures = HashMap::new();
        if let Some(data) = load_json_data("creature_entry_to_name.json") {
            if let Ok(parsed) = serde_json::from_str::<HashMap<u32, String>>(&data) {
                creatures = parsed;
            }
        }
        let mut items = HashMap::new();
        if let Some(data) = load_json_data("item_templates.json") {
            #[derive(serde::Deserialize)]
            struct RawItem {
                #[serde(rename = "entry")]
                _entry: u32,
                class: u32,
                subclass: u32,
                name: String,
                quality: u8,
                display_id: u32,
                inventory_type: u32,
            }
            if let Ok(parsed) = serde_json::from_str::<HashMap<u32, RawItem>>(&data) {
                for (entry, raw) in parsed {
                    items.insert(
                        entry,
                        ItemInfo {
                            name: raw.name,
                            quality: raw.quality,
                            class: raw.class,
                            subclass: raw.subclass,
                            inventory_type: raw.inventory_type,
                            display_id: raw.display_id,
                            ..Default::default()
                        },
                    );
                }
            }
        }
        Self {
            players: HashMap::new(),
            classes_joueurs: HashMap::new(),
            identites_joueurs: HashMap::new(),
            chat_en_attente: Vec::new(),
            chat_a_rejouer: Vec::new(),
            noms_abandonnes: std::collections::HashSet::new(),
            ignores: std::collections::HashSet::new(),
            creatures,
            items,
            item_guid_to_entry: HashMap::new(),
            item_guid_to_count: HashMap::new(),
            item_sell_price: HashMap::new(),
            item_totem_category: HashMap::new(),
            item_stackable: HashMap::new(),
            remise_a_zero_en_attente: None,
            item_guid_to_durability: HashMap::new(),
            item_guid_to_gemmes: HashMap::new(),
            creature_entry_to_display: entry_to_display,
            creature_families: HashMap::new(),
            familiers: HashMap::new(),
            familier_numero: HashMap::new(),
            familiers_a_demander: Vec::new(),
            gameobject_guid_to_entry: HashMap::new(),
            gameobject_guid_to_type: HashMap::new(),
            binder_en_attente: None,
            container_num_slots: HashMap::new(),
            container_slots: HashMap::new(),
        }
    }
}

/// TSK-177 -- Type d'événement de combat pour coloration
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CombatLogKind {
    DamageDealt, // Vert
    DamageTaken, // Rouge
    SpellCast,   // Bleu
    Info,        // Blanc / Gris
}

/// Entrée du journal de combat avec son texte et sa catégorie de couleur
#[derive(Debug, Clone)]
pub struct CombatLogEntry {
    pub text: String,
    pub kind: CombatLogKind,
}

/// TSK-104 / TSK-177 -- journal de combat avec coloration et attribution des rôles
const COMBAT_LOG_MAX_LINES: usize = 50;

#[derive(Resource, Default)]
pub struct CombatLog {
    pub entries: VecDeque<CombatLogEntry>,
    /// TSK-566 : nombre total d'entrées ajoutées depuis le démarrage. `entries`
    /// oublie ses lignes les plus anciennes passé `COMBAT_LOG_MAX_LINES` ; sa
    /// longueur ne permet donc pas de savoir ce qui reste à reverser dans le
    /// chat, d'où ce compteur monotone.
    pub pushed: u64,
}

impl CombatLog {
    pub fn push(&mut self, text: String, kind: CombatLogKind) {
        // TSK-569 : le journal de combat ne vivait qu'à l'écran, si bien qu'une
        // ligne manquante ne pouvait s'établir qu'à la capture. La tracer ici
        // rend vérifiable, hors rendu, ce que le joueur est censé lire.
        bevy::log::debug!("journal de combat [{kind:?}] {text}");
        self.entries.push_back(CombatLogEntry { text, kind });
        self.pushed += 1;
        while self.entries.len() > COMBAT_LOG_MAX_LINES {
            self.entries.pop_front();
        }
    }
}

/// TSK-103 -- un des trois événements réseau de dialogue PNJ, en attente
/// d'être appliqués à `gossip_ui::GossipWindow` (même pattern que
/// `PendingCombatEvents`).
pub enum GossipUiEvent {
    Gossip(quest3d_net::world::gossip::GossipMessage),
    Complete,
    QuestDetails(quest3d_net::world::gossip::QuestDetails),
    OfferReward(quest3d_net::world::gossip::QuestOfferReward),
    RequestItems(quest3d_net::world::gossip::QuestRequestItems),
    /// TSK-365 -- rendu de quête refusé par le serveur (SMSG_QUESTGIVER_QUEST_INVALID), assertion
    /// négative du harnais de test E2E (scénario `quest_turnin`).
    Invalid,
}

/// TSK-155 -- titre + texte d'objectifs lisibles d'une quête, tels que
/// fournis par le serveur (pas de recomposition côté client).
#[derive(Debug, Clone, Default)]
pub struct QuestText {
    pub title: String,
    pub details: String,
    pub objectives: String,
    pub objective_texts: Vec<String>,
    pub required_items: Vec<(u32, u32)>,        // (item_entry, count)
    pub reward_items: Vec<(u32, u32)>,          // (item_entry, count)
    pub reward_choice_items: Vec<(u32, u32)>,   // (item_entry, count)
    pub reward_money: u32,
    pub reward_xp: u32,
}

/// TSK-155 / TSK-243 -- cache `quest_id -> titre/objectifs lisibles`, préchargé
/// frame-0 depuis `quest_templates.json` et enrichi en direct par les paquets gossip.
#[derive(Resource)]
pub struct QuestTitles(pub std::collections::HashMap<u32, QuestText>);

impl Default for QuestTitles {
    fn default() -> Self {
        let mut map = std::collections::HashMap::new();
        if let Some(data) = load_json_data("quest_templates.json") {
            #[derive(serde::Deserialize)]
            struct RawQuest {
                title: String,
                details: String,
                objectives: String,
                #[serde(default)]
                objective_texts: Vec<String>,
                #[serde(default)]
                required_items: Vec<(u32, u32)>,
                #[serde(default)]
                reward_items: Vec<(u32, u32)>,
                #[serde(default)]
                reward_choice_items: Vec<(u32, u32)>,
                #[serde(default)]
                reward_money: u32,
                #[serde(default)]
                reward_xp: u32,
            }
            if let Ok(parsed) = serde_json::from_str::<std::collections::HashMap<u32, RawQuest>>(&data) {
                for (id, raw) in parsed {
                    map.insert(
                        id,
                        QuestText {
                            title: raw.title,
                            details: raw.details,
                            objectives: raw.objectives,
                            objective_texts: raw.objective_texts,
                            required_items: raw.required_items,
                            reward_items: raw.reward_items,
                            reward_choice_items: raw.reward_choice_items,
                            reward_money: raw.reward_money,
                            reward_xp: raw.reward_xp,
                        },
                    );
                }
            }
        }
        Self(map)
    }
}

impl QuestTitles {
    pub fn merge(&mut self, quest_id: u32, title: &str, objectives: &str) {
        let entry = self.0.entry(quest_id).or_default();
        if !title.is_empty() {
            entry.title = title.to_string();
        }
        if !objectives.is_empty() {
            entry.objectives = objectives.to_string();
        }
    }

    pub fn merge_details(&mut self, details: &quest3d_net::world::gossip::QuestDetails) {
        let entry = self.0.entry(details.quest_id).or_default();
        if !details.title.is_empty() {
            entry.title = details.title.clone();
        }
        if !details.details.is_empty() {
            entry.details = details.details.clone();
        }
        if !details.objectives.is_empty() {
            entry.objectives = details.objectives.clone();
        }
        entry.reward_items = details.reward_items.iter().map(|i| (i.item_id, i.count)).collect();
        entry.reward_choice_items = details.reward_choice_items.iter().map(|i| (i.item_id, i.count)).collect();
        entry.reward_money = details.reward_money;
        entry.reward_xp = details.reward_xp;
    }

    pub fn merge_offer(&mut self, offer: &quest3d_net::world::gossip::QuestOfferReward) {
        let entry = self.0.entry(offer.quest_id).or_default();
        if !offer.title.is_empty() {
            entry.title = offer.title.clone();
        }
        if !offer.reward_text.is_empty() {
            entry.details = offer.reward_text.clone();
        }
        entry.reward_items = offer.reward_items.iter().map(|i| (i.item_id, i.count)).collect();
        entry.reward_choice_items = offer.reward_choice_items.iter().map(|i| (i.item_id, i.count)).collect();
        entry.reward_money = offer.reward_money;
        entry.reward_xp = offer.reward_xp;
    }
}

#[derive(Resource, Default)]
pub struct PendingGossipEvents(pub VecDeque<GossipUiEvent>);

/// TSK-123 -- dernier statut !/? connu par GUID de PNJ (SMSG_QUESTGIVER_STATUS),
/// mis à jour directement par `net_movement::world_events_system` (pas de
/// queue intermédiaire nécessaire, une simple `HashMap::insert` suffit).
/// Valeurs WotLK (`QuestGiverStatus`, WoWee `game_handler.hpp`) :
/// NONE=0, UNAVAILABLE=1, INCOMPLETE=5, REWARD_REP=6, AVAILABLE_LOW=7,
/// AVAILABLE=8, REWARD=10.
#[derive(Resource, Default)]
pub struct QuestgiverStatuses(pub HashMap<u64, u8>);

/// Table des entités Bevy représentant des objets serveur distants, par
/// GUID -- ne contient jamais le joueur local (celui-ci n'a pas de
/// représentation propre, cf. `net_movement.rs`).
#[derive(Resource, Default)]
pub struct TrackedEntities(pub HashMap<u64, Entity>);

/// TSK-607 : a la sortie du monde (deconnexion voulue, coupure, `Loading` interrompu), oublie ce qui
/// appartient a la session : files d'evenements pas encore appliques (sinon des creations de
/// l'ancienne session s'appliquaient dans la suivante, entites fantomes) et etat du personnage tenu
/// par le client. `PlayerStats::merge` ne recopie que les champs envoyes, et un bloc de creation
/// n'envoie pas les champs nuls : sans remise a zero, une case de sac ou un emplacement vide dans la
/// nouvelle session gardait l'objet de l'ancienne (objet fantome, surtout en changeant de personnage).
/// Les noms et gabarits (joueurs, creatures, objets) restent : ils ne dependent pas de la session.
/// L'arbitrage des sessions (`sessions::Possession`) repart aussi de zero.
#[allow(clippy::too_many_arguments)]
pub fn oublier_la_session_system(
    pending: Option<ResMut<PendingObjectUpdates>>,
    combats: Option<ResMut<PendingCombatEvents>>,
    gossip: Option<ResMut<PendingGossipEvents>>,
    inventaire: Option<ResMut<PendingInventoryErrors>>,
    stats: Option<ResMut<PlayerStats>>,
    quest_log: Option<ResMut<QuestLog>>,
    statuts: Option<ResMut<QuestgiverStatuses>>,
    noms: Option<ResMut<NameCache>>,
    possession: Option<ResMut<crate::sessions::Possession>>,
) {
    // Arbitrage des sessions (TSK-990) : sans remise a zero, chaque entite vue par la session
    // quittee restait « possedee » et son `Create` de la session suivante etait jete (joueur local
    // compris) : monde vide ou fige apres une reconnexion dans le meme processus.
    if let Some(mut p) = possession {
        p.0.clear();
        p.1.clear();
    }
    if let Some(mut p) = pending {
        p.0.clear();
    }
    if let Some(mut c) = combats {
        c.0.clear();
    }
    if let Some(mut g) = gossip {
        g.0.clear();
    }
    if let Some(mut i) = inventaire {
        i.0.clear();
    }
    if let Some(mut s) = stats {
        *s = PlayerStats::default();
    }
    if let Some(mut q) = quest_log {
        *q = QuestLog::default();
    }
    if let Some(mut s) = statuts {
        s.0.clear();
    }
    if let Some(mut n) = noms {
        n.oublier_la_session();
    }
}

impl NameCache {
    /// TSK-607 : oublie les exemplaires d'objets (par GUID), conteneurs et demandes en cours de la
    /// session ; garde les noms et les gabarits.
    pub fn oublier_la_session(&mut self) {
        self.item_guid_to_entry.clear();
        self.item_guid_to_count.clear();
        self.item_guid_to_durability.clear();
        self.item_guid_to_gemmes.clear();
        self.container_num_slots.clear();
        self.container_slots.clear();
        self.gameobject_guid_to_entry.clear();
        self.gameobject_guid_to_type.clear();
        self.familier_numero.clear();
        self.familiers_a_demander.clear();
        self.chat_en_attente.clear();
        self.chat_a_rejouer.clear();
        self.binder_en_attente = None;
        self.remise_a_zero_en_attente = None;
    }
}

/// TSK-1001 : point de vue a distance (`PLAYER_FARSIGHT`) : la camera suit cette entite tant qu'il
/// est pose ; `CMSG_FAR_SIGHT` part a chaque changement.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct VueDistante(pub Option<u64>);

/// TSK-760 -- GUID détruits par SMSG_DESTROY_OBJECT avec `onDeath` : l'entité
/// reste le temps de l'effet de mort (voir `detruire_apres_mort_system`).
#[derive(Resource, Default)]
pub struct MortsDetruits(pub Vec<u64>);

/// Délai avant retrait d'une entité détruite sur mort.
#[derive(Component)]
pub struct DisparitionApresMort(pub Timer);

const DELAI_DISPARITION_APRES_MORT_S: f32 = 3.0;

/// TSK-760 C01 -- passe l'entité à l'état mort (`NameplateStats::is_dead`, ce
/// qui déclenche l'animation de mort des systèmes existants), puis la retire
/// une fois le délai écoulé.
pub fn detruire_apres_mort_system(
    mut commands: Commands,
    time: Res<Time>,
    mut file: ResMut<MortsDetruits>,
    mut tracked: ResMut<TrackedEntities>,
    mut stats: Query<&mut NameplateStats>,
    mut mourants: Query<(Entity, &mut DisparitionApresMort)>,
) {
    for guid in file.0.drain(..) {
        let Some(&entity) = tracked.0.get(&guid) else { continue };
        // Entité déjà détruite par ailleurs : ne rien commander sur un identifiant périmé.
        let Ok(mut s) = stats.get_mut(entity) else {
            tracked.0.remove(&guid);
            continue;
        };
        s.is_dead = true;
        commands.entity(entity).try_insert(DisparitionApresMort(Timer::from_seconds(
            DELAI_DISPARITION_APRES_MORT_S,
            TimerMode::Once,
        )));
    }
    for (entity, mut minuteur) in &mut mourants {
        if minuteur.0.tick(time.delta()).is_finished() {
            tracked.0.retain(|_, e| *e != entity);
            commands.entity(entity).try_despawn();
        }
    }
}

/// Marque une entité Bevy spawnée depuis un `ObjectUpdate::Create`. Garde la
/// couleur de base (avant tout effet de combat, TSK-082 volet 2) pour
/// pouvoir la restaurer quand l'attaque s'arrête.
#[derive(Component)]
pub struct RemoteEntity {
    pub guid: u64,
    pub base_color: Color,
    /// TSK-082 (suite) -- de quoi interroger le nom lisible de cette
    /// entité (`send_name_queries_system`) ; `None` pour les types sans
    /// nom pertinent (gameobjects, etc.).
    pub name_key: Option<NameKey>,
}

/// TSK-995 suite 2 : etats de mouvement diffuses des autres unites (`MSG_MOVE_HOVER`,
/// `FEATHER_FALL`, `WATER_WALK`) et projection (`MSG_MOVE_KNOCK_BACK`), rendus par un decalage
/// vertical sur le modele : le vol stationnaire le souleve, la projection le fait bondir.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct EtatVisuelDistant {
    pub vol_stationnaire: bool,
    pub chute_lente: bool,
    pub marche_sur_l_eau: bool,
    /// Temps restant du bond de projection (secondes), 0 au repos.
    pub projection_restante: f32,
}

/// Duree et hauteur du bond joue quand une autre unite est projetee.
const DUREE_DE_PROJECTION: f32 = 0.6;
const HAUTEUR_DE_PROJECTION: f32 = 0.8;
const HAUTEUR_DE_VOL_STATIONNAIRE_DISTANT: f32 = 0.6;

impl EtatVisuelDistant {
    /// Decalage vertical de ce pas de temps ; `dt` fait avancer le bond.
    pub fn decalage(&mut self, dt: f32) -> f32 {
        let mut y = 0.0;
        if self.vol_stationnaire {
            y += HAUTEUR_DE_VOL_STATIONNAIRE_DISTANT;
        }
        if self.projection_restante > 0.0 {
            let avancement = 1.0 - (self.projection_restante / DUREE_DE_PROJECTION).clamp(0.0, 1.0);
            y += (avancement * std::f32::consts::PI).sin() * HAUTEUR_DE_PROJECTION;
            self.projection_restante = (self.projection_restante - dt).max(0.0);
        }
        y
    }

    pub fn au_repos(&self) -> bool {
        !self.vol_stationnaire && !self.chute_lente && !self.marche_sur_l_eau && self.projection_restante <= 0.0
    }
}

/// Par GUID, l'etat visuel diffuse ; par entite, le decalage deja applique a sa transformation.
#[derive(Resource, Default)]
pub struct EtatsVisuelsDistants {
    pub par_unite: HashMap<u64, EtatVisuelDistant>,
    appliques: HashMap<Entity, f32>,
}

impl EtatsVisuelsDistants {
    pub fn poser(&mut self, guid: u64, etat: quest3d_net::world::joueur::EtatDeMouvement, actif: bool) {
        use quest3d_net::world::joueur::EtatDeMouvement as E;
        let e = self.par_unite.entry(guid).or_default();
        match etat {
            E::VolStationnaire => e.vol_stationnaire = actif,
            E::ChuteLente => e.chute_lente = actif,
            E::MarcheSurLEau => e.marche_sur_l_eau = actif,
            _ => {}
        }
        if e.au_repos() {
            self.par_unite.remove(&guid);
        }
    }

    pub fn projeter(&mut self, guid: u64) {
        self.par_unite.entry(guid).or_default().projection_restante = DUREE_DE_PROJECTION;
    }
}

/// Applique le decalage vertical des etats diffuses apres l'interpolation reseau. Une
/// transformation reecrite ce tour (`is_changed`) repart de la base ; sinon seul l'ecart avec
/// le decalage deja applique est ajoute, pour ne rien accumuler.
pub fn appliquer_les_etats_distants_system(
    time: Res<Time>,
    tracked: Res<TrackedEntities>,
    mut etats: ResMut<EtatsVisuelsDistants>,
    mut query: Query<&mut Transform, With<RemoteEntity>>,
) {
    if etats.par_unite.is_empty() && etats.appliques.is_empty() {
        return;
    }
    let dt = time.delta_secs();
    let EtatsVisuelsDistants { par_unite, appliques } = &mut *etats;
    let mut vus = std::collections::HashSet::new();
    par_unite.retain(|guid, etat| {
        let Some(&entity) = tracked.0.get(guid) else { return !etat.au_repos() };
        let Ok(mut transform) = query.get_mut(entity) else { return !etat.au_repos() };
        let nouveau = etat.decalage(dt);
        let ancien = if transform.is_changed() { 0.0 } else { appliques.get(&entity).copied().unwrap_or(0.0) };
        if (nouveau - ancien).abs() > 1e-6 {
            transform.translation.y += nouveau - ancien;
        }
        appliques.insert(entity, nouveau);
        vus.insert(entity);
        !etat.au_repos()
    });
    // Entites sorties des etats : leur decalage est retire une fois.
    let retires: Vec<Entity> = appliques.keys().filter(|e| !vus.contains(e)).copied().collect();
    for entity in retires {
        let ancien = appliques.remove(&entity).unwrap_or(0.0);
        if let Ok(mut transform) = query.get_mut(entity) {
            if !transform.is_changed() && ancien.abs() > 1e-6 {
                transform.translation.y -= ancien;
            }
        }
    }
}

#[cfg(test)]
mod tests_etats_distants {
    use super::*;
    use quest3d_net::world::joueur::EtatDeMouvement as E;

    /// TSK-995 suite 2 : le vol stationnaire souleve, la projection bondit puis retombe, et une
    /// unite revenue au repos quitte la table.
    #[test]
    fn les_etats_diffuses_donnent_un_decalage_vertical() {
        let mut etats = EtatsVisuelsDistants::default();
        etats.poser(7, E::VolStationnaire, true);
        let e = etats.par_unite.get_mut(&7).unwrap();
        assert!((e.decalage(0.016) - HAUTEUR_DE_VOL_STATIONNAIRE_DISTANT).abs() < 1e-6);
        etats.projeter(7);
        let e = etats.par_unite.get_mut(&7).unwrap();
        let _ = e.decalage(DUREE_DE_PROJECTION / 2.0);
        let milieu = e.decalage(0.0) - HAUTEUR_DE_VOL_STATIONNAIRE_DISTANT;
        assert!((milieu - HAUTEUR_DE_PROJECTION).abs() < 1e-3, "{milieu}");
        let _ = e.decalage(DUREE_DE_PROJECTION);
        assert!((e.decalage(0.0) - HAUTEUR_DE_VOL_STATIONNAIRE_DISTANT).abs() < 1e-3, "retombe");
        etats.poser(7, E::VolStationnaire, false);
        assert!(etats.par_unite.is_empty(), "au repos : retiree");
        etats.poser(8, E::Racine, true);
        assert!(etats.par_unite.is_empty(), "la racine n'a pas de rendu");
    }
}

/// TSK-082 (suite) -- les créatures partagent leur nom par entrée
/// (template), les joueurs par GUID (cf. `name_query.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameKey {
    Player(u64),
    Creature(u32),
    Item(u32),
}

/// TSK-156 -- vie/ressource secondaire/niveau d'une entité distante, tenus
/// à jour à partir des `UpdateFields` reçus (création puis
/// `ObjectUpdate::Values`), consommés par `nameplates::nameplate_ui_system`.
/// Chaque champ reste à sa dernière valeur connue quand un `Values`
/// ultérieur ne le retransmet pas (WotLK ne renvoie que les champs qui ont
/// TSK-156 / TSK-188 -- vie/ressource secondaire/niveau/état de mort d'une
/// entité distante, tenus à jour à partir des `UpdateFields` reçus.
#[derive(Component, Default, Clone, Copy)]
pub struct NameplateStats {
    pub health: Option<u32>,
    pub max_health: Option<u32>,
    pub level: Option<u32>,
    pub power: Option<u32>,
    pub max_power: Option<u32>,
    /// Ressource active, retenue pour qu'une mise à jour sans `BYTES_0` sache laquelle suivre.
    pub power_type: Option<u8>,
    pub dynamic_flags: Option<u32>,
    /// TSK-840 : drapeaux d'unite du serveur (0x02000000 = non selectionnable : creature technique, a ne pas dessiner).
    pub unit_flags: Option<u32>,
    /// TSK-807 : bonheur du familier de chasseur (ressource 4, 0..1 050 000).
    pub bonheur: Option<u32>,
    /// TSK-807 : ce que le serveur dit du familier a son proprietaire (experience, caracteristiques, armure, puissance d'attaque).
    pub pet_xp: Option<(u32, u32)>,
    pub pet_stats: Option<[u32; 5]>,
    pub pet_armure: Option<u32>,
    pub pet_puissance: Option<u32>,
    pub target_lo: Option<u32>,
    pub target_hi: Option<u32>,
    pub npc_flags: Option<u32>,
    pub faction_template: Option<u32>,
    /// TSK-727 : `UNIT_FIELD_CHARMEDBY` (bas, haut) : qui controle l'unite (`UnitIsCharmed`).
    pub charmed_by_lo: Option<u32>,
    pub charmed_by_hi: Option<u32>,
    pub is_dead: bool,
    pub is_lootable: bool,
    pub is_vendor: bool,
    pub is_trainer: bool,
    pub is_repairer: bool,
    pub is_questgiver: bool,
    /// TSK-489 -- `UNIT_NPC_FLAG_BANKER` (0x00020000).
    pub is_banker: bool,
    /// TSK-780 : entrees des 19 objets visibles d'un joueur (0 = rien), tenues a jour
    /// par les `UpdateFields` ; les armes s'en servent (slots 15, 16, 17).
    pub objets_visibles: [u32; 19],
    /// TSK-1040 : armes d'une creature (`UNIT_VIRTUAL_ITEM_SLOT_ID`) : main droite, main gauche, distance.
    pub armes_virtuelles: [u32; 3],
    /// TSK-780 : race et sexe (suffixe `_HuM` des modeles de casque et d'epaulieres).
    pub race: u8,
    pub sexe: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitReaction {
    Friendly,
    Neutral,
    Hostile,
}

/// Groupe de faction (Horde/Alliance) déduit de l'ID de race
/// (`LocalPlayerAppearance::race`, voir `player_sheet::race_name` pour la
/// même table). Utilisé par `NameplateStats::reaction` pour ne pas
/// afficher en ami des PNJ de la faction adverse.
pub fn race_is_horde(race: u8) -> bool {
    matches!(race, 2 | 5 | 6 | 8 | 10)
}

impl NameplateStats {
    /// `player_is_horde` -- camp du joueur local, utilise seulement tant que son
    /// propre gabarit de faction n'est pas arrive (TSK-729).
    pub fn reaction(&self, player_is_horde: bool) -> UnitReaction {
        // TSK-729 : source unique, `FactionTemplate.dbc` + gabarit et reputation du joueur
        // (`faction_templates`). La liste de factions ecrite a la main est supprimee.
        if let Some(r) = self.faction_template.and_then(|f| crate::faction_templates::reaction_vers_joueur(f, player_is_horde)) {
            return r;
        }
        // Secours sans table (DBC absent, gabarit inconnu) : PNJ de service amical.
        if self.is_vendor || self.is_trainer || self.is_repairer || self.is_questgiver || self.is_banker {
            return UnitReaction::Friendly;
        }
        if self.npc_flags.unwrap_or(0) != 0 {
            return UnitReaction::Friendly;
        }

        // Lapins / Critters passifs : niveau 1 avec 1 à 5 PV max
        if self.max_health.map(|hp| hp <= 5).unwrap_or(false) && self.level.map(|l| l <= 1).unwrap_or(false) {
            return UnitReaction::Neutral;
        }

        UnitReaction::Hostile
    }

    /// TSK-729 : le joueur peut attaquer l'unite : reaction non amicale et aucun drapeau
    /// `UNIT_FIELD_FLAGS` qui l'interdit (`UNIT_FLAG_NON_ATTACKABLE` 0x2,
    /// `UNIT_FLAG_IMMUNE_TO_PC` 0x100, `UNIT_FLAG_NOT_SELECTABLE` 0x0200_0000), comme
    /// `Unit::_IsValidAttackTarget` du serveur.
    pub fn attaquable(&self, player_is_horde: bool) -> bool {
        const INTERDITS: u32 = 0x2 | 0x100 | 0x0200_0000;
        self.unit_flags.unwrap_or(0) & INTERDITS == 0 && self.reaction(player_is_horde) != UnitReaction::Friendly
    }

    /// TSK-737 : GUID que l'unite cible, `None` si elle ne cible rien.
    pub fn cible_guid(&self) -> Option<u64> {
        let g = (self.target_hi? as u64) << 32 | self.target_lo? as u64;
        (g != 0).then_some(g)
    }

    /// TSK-737 : reaction tenant compte du combat. Une creature neutre (jaune)
    /// qui cible le joueur le combat : elle passe en hostile, comme le client
    /// d'origine ou son nom devient rouge des qu'elle s'en prend a vous.
    pub fn reaction_en_combat(&self, player_is_horde: bool, joueur: Option<u64>) -> UnitReaction {
        let r = self.reaction(player_is_horde);
        if r == UnitReaction::Neutral && joueur.is_some() && self.cible_guid() == joueur {
            UnitReaction::Hostile
        } else {
            r
        }
    }

    /// TSK-727 : l'unite est sous le controle d'une autre (charme, possession) : `UNIT_FIELD_CHARMEDBY` non nul.
    pub fn charmee(&self) -> bool {
        self.charmed_by_lo.unwrap_or(0) != 0 || self.charmed_by_hi.unwrap_or(0) != 0
    }

    /// TSK-737 : creature tapee par un autre joueur : `UNIT_DYNFLAG_TAPPED` (0x04) sans
    /// `UNIT_DYNFLAG_TAPPED_BY_PLAYER` (0x08), que le serveur pose pour celui qui l'a tapee
    /// (AzerothCore `Unit::BuildValuesUpdate`) ; grisee comme dans la reference (WoWee).
    pub fn tapee_par_un_autre(&self) -> bool {
        self.dynamic_flags.is_some_and(|f| f & 0x4 != 0 && f & 0x8 == 0)
    }

    pub fn merge(&mut self, fields: &UpdateFields) {
        if let Some(r) = fields.race {
            self.race = r;
        }
        if let Some(g) = fields.gender {
            self.sexe = g;
        }
        for (case, v) in self.objets_visibles.iter_mut().zip(fields.visible_item_entries) {
            if let Some(v) = v {
                *case = v;
            }
        }
        for (case, v) in self.armes_virtuelles.iter_mut().zip(fields.virtual_items) {
            if let Some(v) = v {
                *case = v;
            }
        }
        if fields.health.is_some() {
            self.health = fields.health;
        }
        if fields.max_health.is_some() {
            self.max_health = fields.max_health;
        }
        if fields.level.is_some() {
            self.level = fields.level;
        }
        if fields.power.is_some() {
            self.power = fields.power;
        }
        suivre_la_ressource(&mut self.power_type, &mut self.power, &mut self.max_power, fields);
        if fields.max_power.is_some() {
            self.max_power = fields.max_power;
        }
        if fields.powers[4].is_some() {
            self.bonheur = fields.powers[4];
        }
        if fields.unit_flags.is_some() {
            self.unit_flags = fields.unit_flags;
        }
        if let Some(xp) = fields.pet_xp {
            self.pet_xp = Some((xp, self.pet_xp.map_or(0, |(_, m)| m)));
        }
        if let Some(max) = fields.pet_xp_max {
            self.pet_xp = Some((self.pet_xp.map_or(0, |(x, _)| x), max));
        }
        if fields.stats.iter().any(Option::is_some) {
            let mut s = self.pet_stats.unwrap_or_default();
            for (i, v) in fields.stats.iter().enumerate() {
                if let Some(v) = v {
                    s[i] = *v;
                }
            }
            self.pet_stats = Some(s);
        }
        if let Some(a) = fields.resistances[0] {
            self.pet_armure = Some(a);
        }
        if let Some(p) = fields.attack_power {
            self.pet_puissance = Some(p);
        }
        if fields.target_lo.is_some() {
            self.target_lo = fields.target_lo;
        }
        if fields.target_hi.is_some() {
            self.target_hi = fields.target_hi;
        }
        if fields.dynamic_flags.is_some() {
            self.dynamic_flags = fields.dynamic_flags;
        }
        if fields.npc_flags.is_some() {
            self.npc_flags = fields.npc_flags;
        }
        if fields.faction_template.is_some() {
            self.faction_template = fields.faction_template;
        }
        if fields.charmed_by_lo.is_some() {
            self.charmed_by_lo = fields.charmed_by_lo;
        }
        if fields.charmed_by_hi.is_some() {
            self.charmed_by_hi = fields.charmed_by_hi;
        }

        if let Some(flags) = self.npc_flags {
            self.is_trainer = (flags & 0x0000_0010) != 0;
            self.is_vendor = (flags & 0x0000_0080) != 0;
            self.is_repairer = (flags & 0x0000_1000) != 0;
            self.is_questgiver = (flags & 0x0000_0002) != 0;
            self.is_banker = (flags & 0x0002_0000) != 0;
        }

        let dyn_dead = self.dynamic_flags.map(|df| df & 0x00000020 != 0).unwrap_or(false);
        let dyn_lootable = self.dynamic_flags.map(|df| df & 0x00000001 != 0).unwrap_or(false);
        let hp_dead = self.health == Some(0);

        if dyn_dead || hp_dead {
            self.is_dead = true;
            self.health = Some(0);
        }
        self.is_lootable = dyn_lootable;
    }
}

/// La ressource active suit les mises à jour de valeurs et `SMSG_POWER_UPDATE`, qui ne portent
/// pas `BYTES_0` : le type retenu à la création dit quelle case lire.
fn suivre_la_ressource(
    type_actif: &mut Option<u8>,
    power: &mut Option<u32>,
    max_power: &mut Option<u32>,
    fields: &UpdateFields,
) {
    if fields.power_type.is_some() {
        *type_actif = fields.power_type;
    }
    let Some(t) = type_actif.map(usize::from).filter(|&t| t < 7) else { return };
    if let Some(v) = fields.powers[t] {
        *power = Some(v);
    }
    if let Some(v) = fields.max_powers[t] {
        *max_power = Some(v);
    }
}

impl From<&UpdateFields> for NameplateStats {
    fn from(fields: &UpdateFields) -> Self {
        let mut stats = NameplateStats::default();
        stats.merge(fields);
        stats
    }
}

/// TSK-157 -- stats du joueur local, déjà agrégées bonus d'équipement
/// inclus côté serveur (cf. WoWee `game_handler.hpp:371`, ticket TSK-157) --
/// pas de recalcul client-side. `RemoteEntity`/`NameplateStats` ne couvrent
/// pas le joueur local (celui-ci n'a pas d'entité distante, cf.
/// `apply_object_updates_system`'s filtre `local_player_guid`), d'où une
/// `Resource` séparée plutôt qu'un composant.
#[derive(Resource, Default)]
pub struct PlayerStats {
    /// Ressource active (`UNIT_FIELD_BYTES_0`, octet 3), pour suivre ses changements (TSK-811 C08).
    pub power_type: Option<u8>,
    /// TSK-730 : apparence de la monture donnee par le serveur (0 = a pied).
    pub mount_display_id: Option<u32>,
    pub health: Option<u32>,
    pub max_health: Option<u32>,
    pub level: Option<u32>,
    pub power: Option<u32>,
    pub max_power: Option<u32>,
    /// Mana de base (TSK-791), pour le coût des sorts en pourcentage.
    pub base_mana: Option<u32>,
    /// Vie de base (TSK-811), pour les sorts à coût de vie en pourcentage.
    pub base_health: Option<u32>,
    /// Forme de métamorphose du serveur (TSK-812), 0 = aucune.
    pub forme: Option<u8>,
    /// Apparence courante et apparence d'origine du joueur : elles diffèrent en forme (TSK-813).
    pub display_id: Option<u32>,
    pub display_natif: Option<u32>,
    /// TSK-1188 : armes virtuelles du joueur (main droite, main gauche, distance), portees sous un deguisement.
    pub armes_virtuelles: [u32; 3],
    /// Ce qui change le coût des sorts : champs privés du joueur et modificateurs de
    /// talents (TSK-811).
    pub couts: quest3d_lua::state::ContexteDeCout,
    pub stats: [Option<u32>; 5],
    pub resistances: [Option<u32>; 7],
    pub attack_power: Option<u32>,
    pub ranged_attack_power: Option<u32>,
    /// TSK-542 palier B -- statistiques de combat servies par le serveur.
    /// `None` veut dire « le serveur ne l'a pas envoyé », et cette distinction
    /// est gardée jusqu'au pont Lua : la confondre avec zéro afficherait un
    /// chiffre faux avec l'aplomb d'un vrai.
    pub crit_percentage: Option<f32>,
    pub ranged_crit_percentage: Option<f32>,
    pub spell_crit_percentage: [Option<f32>; 7],
    pub dodge_percentage: Option<f32>,
    pub parry_percentage: Option<f32>,
    pub block_percentage: Option<f32>,
    pub expertise: Option<u32>,
    pub offhand_expertise: Option<u32>,
    /// Indexées à partir de 0 ; les `CR_*` du FrameXML comptent à partir de 1.
    pub combat_ratings: [Option<u32>; 25],
    /// Vitesse et degats d'arme (TSK-542). Millisecondes pour les temps.
    pub base_attack_time: [Option<u32>; 2],
    pub ranged_attack_time: Option<u32>,
    pub min_damage: Option<f32>,
    pub max_damage: Option<f32>,
    pub min_offhand_damage: Option<f32>,
    pub max_offhand_damage: Option<f32>,
    pub min_ranged_damage: Option<f32>,
    pub max_ranged_damage: Option<f32>,
    pub mana_regen: Option<f32>,
    pub mana_regen_interrupted: Option<f32>,
    /// TSK-802 : `UNIT_MOD_CAST_SPEED` du joueur (hate d'incantation, 1,0 sans hate).
    pub mod_cast_speed: Option<f32>,
    pub spell_damage_done: [Option<u32>; 7],
    /// TSK-839 / TSK-619 : malus et multiplicateur de degats, blocage, penetration des sorts.
    pub damage_done_neg: [Option<i32>; 7],
    pub damage_done_pct: [Option<f32>; 7],
    pub shield_block: Option<u32>,
    pub mod_target_resistance: Option<i32>,
    pub spell_healing_done: Option<u32>,
    /// TSK-1408 : maitrise et niveau d'objet moyen `[ensemble, equipe]` (Cata).
    pub mastery: Option<f32>,
    pub average_item_level: [Option<f32>; 2],
    /// GUID (item) équipé par slot -- identité seulement, cf.
    /// `UpdateFields::equipped_items`.
    pub equipped_items: [Option<u64>; 19],
    /// TSK-207 -- Identifiants directs des pièces d'équipement visibles (slots 0..18)
    pub visible_item_entries: [Option<u32>; 19],
    /// TSK-1410 : `PLAYER_BYTES` / `PLAYER_BYTES_2` du joueur (apparence ; en Cata, apres un passage chez le barbier).
    pub player_bytes: Option<u32>,
    pub player_bytes_2: Option<u32>,
    pub bag_items: [Option<u64>; 4],
    pub backpack_items: [Option<u64>; 16],
    /// TSK-489 -- 28 emplacements de la banque personnelle.
    pub bank_items: [Option<u64>; 28],
    /// TSK-723 -- 12 emplacements de rachat, dans l'ordre de l'anneau serveur.
    pub buyback_items: [Option<u64>; 12],
    /// TSK-489 -- 7 emplacements de sacs de banque équipés.
    pub bank_bag_items: [Option<u64>; 7],
    pub xp: Option<u32>,
    /// TSK-953 : titre choisi et masque des titres connus (six mots).
    pub titre_choisi: Option<u32>,
    pub titres_connus: [u32; 6],
    /// TSK-954 : trois equipes d'arene (2c2, 3c3, 5c5), 7 mots chacune ; id 0 : aucune.
    pub equipes_d_arene: [u32; 21],
    /// TSK-955 : `PLAYER_FLAGS` (JcJ, heaume et cape caches).
    pub player_flags: Option<u32>,
    /// TSK-659 : guilde du joueur local (0 : aucune), tel que le serveur l'a annonce.
    pub guild_id: Option<u32>,
    /// TSK-761 -- zones explorees (128 mots, un bit par `AreaBit`).
    pub zones_explorees: Vec<u32>,
    pub next_level_xp: Option<u32>,
    pub rested_xp: Option<u32>,
    pub coinage: Option<u32>,
    /// TSK-807 -- `UNIT_FIELD_SUMMON` du joueur local : GUID de son familier (0 : aucun).
    pub summon_lo: Option<u32>,
    pub summon_hi: Option<u32>,
    /// TSK-1001 : mascotte (`UNIT_FIELD_CRITTER`), point de vue (`PLAYER_FARSIGHT`), sort de resurrection propre.
    pub critter_lo: Option<u32>,
    pub critter_hi: Option<u32>,
    pub farsight_lo: Option<u32>,
    pub farsight_hi: Option<u32>,
    pub self_res_spell: Option<u32>,
    /// TSK-727 : `UNIT_FIELD_CHARMEDBY` du joueur local (charme ou possession subis).
    pub charmed_by_lo: Option<u32>,
    pub charmed_by_hi: Option<u32>,
    /// TSK-545 -- sacs de banque achetes (0..7).
    pub bank_bag_slots_purchased: Option<u8>,
    /// TSK-382 -- Point d'attache d'auberge lié (Hearthstone bind point)
    pub bind_point: Option<BindPoint>,
}

/// TSK-382 -- Coordonnées du point d'auberge lié du joueur (SMSG_BINDPOINTUPDATE)
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BindPoint {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub map_id: u32,
    pub zone_id: u32,
}

/// TSK-155 -- une quête active du quest log serveur (`PLAYER_QUEST_LOG_*`),
/// décodée depuis les 5 dwords bruts d'un slot -- cf. `QuestLog::merge`.
/// Titre/texte d'objectif pas résolus (nécessite `CMSG_QUEST_QUERY` /
/// `SMSG_QUEST_QUERY_RESPONSE`, hors scope V1, cf. TSK-155.md).
#[derive(Debug, Clone, Copy, Default)]
pub struct QuestLogEntry {
    pub quest_id: u32,
    pub complete: bool,
    /// TSK-544 : etat « echouee » du serveur (bit 1 de l'etat d'emplacement).
    pub failed: bool,
    /// 4 compteurs d'objectifs kill/GO (0 si non applicable à cet
    /// objectif), dans l'ordre des objectifs de la quête.
    pub counts: [u16; 4],
}

/// Un emplacement du journal de quêtes, `[quête, état, compteurs (2 mots), temps]` (`UpdateFields::quest_log`) ;
/// `None` si l'emplacement est vide (quête 0).
///
/// Provenance (TSK-1451) : AzerothCore `Player.h` : `GetQuestSlotCounter` lit le compteur n comme les 16 bits de
/// rang n du mot de 64 bits `QUEST_COUNTS_OFFSET` ; l'état porte `QUEST_STATE_COMPLETE` (1) et `QUEST_STATE_FAIL` (2).
fn decode_quest_slot(raw: &[u32; 5]) -> Option<QuestLogEntry> {
    const QUEST_STATE_COMPLETE: u32 = 0x1;
    const QUEST_STATE_FAIL: u32 = 0x2;
    let [quest_id, etat, bas, haut, _] = *raw;
    if quest_id == 0 {
        return None;
    }
    let compteurs = u64::from(bas) | u64::from(haut) << 32;
    Some(QuestLogEntry {
        quest_id,
        complete: etat & QUEST_STATE_COMPLETE != 0,
        failed: etat & QUEST_STATE_FAIL != 0,
        counts: std::array::from_fn(|n| (compteurs >> (16 * n)) as u16),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuestLogChange {
    Added { quest_id: u32 },
    ObjectiveUpdated { quest_id: u32, counts: [u16; 4] },
    Completed { quest_id: u32 },
}

/// TSK-155 -- quest log serveur du joueur local (25 slots), tenu à jour
/// comme `PlayerStats` (resource plutôt que composant -- un seul joueur
/// local, cf. son commentaire). Garde les dwords bruts par slot pour
/// pouvoir redécoder l'entrée quand seul un sous-ensemble (ex. juste les
/// compteurs après un `SMSG_QUESTUPDATE_ADD_KILL`-like VALUES) est
/// retransmis -- WotLK ne renvoie que les champs modifiés.
#[derive(Resource, Default)]
pub struct QuestLog {
    raw: [[u32; 5]; 25],
    pub entries: [Option<QuestLogEntry>; 25],
}

impl QuestLog {
    pub fn merge(&mut self, fields: &UpdateFields) -> Vec<QuestLogChange> {
        let mut changes = Vec::new();
        for slot in 0..25 {
            let mut changed = false;
            for i in 0..5 {
                if let Some(value) = fields.quest_log[slot][i] {
                    self.raw[slot][i] = value;
                    changed = true;
                }
            }
            if changed {
                let old_entry = self.entries[slot];
                let new_entry = decode_quest_slot(&self.raw[slot]);
                self.entries[slot] = new_entry;
                if let Some(entry) = &self.entries[slot] {
                    info!("QuestLog: slot {slot} mis à jour -- quest_id={} complete={}", entry.quest_id, entry.complete);
                    crate::smsg_log::log_smsg(&format!("QUEST_LOG slot={slot} quest_id={} complete={}", entry.quest_id, entry.complete));
                }
                match (old_entry, new_entry) {
                    (None, Some(new)) => {
                        changes.push(QuestLogChange::Added { quest_id: new.quest_id });
                    }
                    (Some(old), Some(new)) if old.quest_id == new.quest_id => {
                        if !old.complete && new.complete {
                            changes.push(QuestLogChange::Completed { quest_id: new.quest_id });
                        } else if old.counts != new.counts {
                            changes.push(QuestLogChange::ObjectiveUpdated {
                                quest_id: new.quest_id,
                                counts: new.counts,
                            });
                        }
                    }
                    (Some(_), Some(new)) => {
                        changes.push(QuestLogChange::Added { quest_id: new.quest_id });
                    }
                    _ => {}
                }
            }
        }
        changes
    }

    /// TSK-369 -- retire immédiatement une quête à réception de
    /// `SMSG_QUESTGIVER_QUEST_COMPLETE` (0x191), sans attendre un éventuel `UPDATE_OBJECT`
    /// qui retransmettrait le slot à zéro.
    pub fn remove_by_quest_id(&mut self, quest_id: u32) {
        for slot in 0..25 {
            if self.entries[slot].map(|e| e.quest_id) == Some(quest_id) {
                self.raw[slot] = [0; 5];
                self.entries[slot] = None;
                info!("QuestLog: quête {quest_id} retirée du journal (slot {slot}, SMSG_QUESTGIVER_QUEST_COMPLETE)");
            }
        }
    }
}

impl PlayerStats {
    pub(crate) fn merge(&mut self, fields: &UpdateFields) {
        if fields.health.is_some() {
            self.health = fields.health;
        }
        if fields.max_health.is_some() {
            self.max_health = fields.max_health;
        }
        if fields.level.is_some() {
            self.level = fields.level;
        }
        if fields.power.is_some() {
            self.power = fields.power;
        }
        suivre_la_ressource(&mut self.power_type, &mut self.power, &mut self.max_power, fields);
        if fields.base_mana.is_some() {
            self.base_mana = fields.base_mana;
        }
        if fields.base_health.is_some() {
            self.base_health = fields.base_health;
        }
        if fields.shapeshift_form.is_some() {
            self.forme = fields.shapeshift_form;
        }
        if fields.display_id.is_some() {
            self.display_id = fields.display_id;
        }
        if fields.native_display_id.is_some() {
            self.display_natif = fields.native_display_id;
        }
        for (case, v) in self.armes_virtuelles.iter_mut().zip(fields.virtual_items) {
            if let Some(v) = v {
                *case = v;
            }
        }
        for (i, v) in fields.power_cost_modifier.iter().enumerate() {
            if let Some(v) = v {
                self.couts.plat_par_ecole[i] = *v;
            }
        }
        for (i, v) in fields.power_cost_multiplier.iter().enumerate() {
            if let Some(v) = v {
                self.couts.pct_par_ecole[i] = *v;
            }
        }
        if fields.max_power.is_some() {
            self.max_power = fields.max_power;
        }
        for (slot, value) in self.stats.iter_mut().zip(fields.stats) {
            if value.is_some() {
                *slot = value;
            }
        }
        for (slot, value) in self.resistances.iter_mut().zip(fields.resistances) {
            if value.is_some() {
                *slot = value;
            }
        }
        if fields.attack_power.is_some() {
            self.attack_power = fields.attack_power;
        }
        if fields.ranged_attack_power.is_some() {
            self.ranged_attack_power = fields.ranged_attack_power;
        }
        // TSK-542 palier B -- même règle que partout ici : un champ absent de
        // ce lot laisse la valeur précédente en place, il ne l'efface pas.
        for (cible, valeur) in [
            (&mut self.crit_percentage, fields.crit_percentage),
            (&mut self.ranged_crit_percentage, fields.ranged_crit_percentage),
            (&mut self.dodge_percentage, fields.dodge_percentage),
            (&mut self.parry_percentage, fields.parry_percentage),
            (&mut self.block_percentage, fields.block_percentage),
        ] {
            if valeur.is_some() {
                *cible = valeur;
            }
        }
        for (cible, valeur) in [
            (&mut self.min_damage, fields.min_damage),
            (&mut self.max_damage, fields.max_damage),
            (&mut self.min_offhand_damage, fields.min_offhand_damage),
            (&mut self.max_offhand_damage, fields.max_offhand_damage),
            (&mut self.min_ranged_damage, fields.min_ranged_damage),
            (&mut self.max_ranged_damage, fields.max_ranged_damage),
            (&mut self.mana_regen, fields.mana_regen),
            (&mut self.mana_regen_interrupted, fields.mana_regen_interrupted),
            (&mut self.mod_cast_speed, fields.mod_cast_speed),
        ] {
            if valeur.is_some() {
                *cible = valeur;
            }
        }
        for (slot, value) in self.base_attack_time.iter_mut().zip(fields.base_attack_time) {
            if value.is_some() {
                *slot = value;
            }
        }
        if fields.ranged_attack_time.is_some() {
            self.ranged_attack_time = fields.ranged_attack_time;
        }
        for (cible, valeur) in [
            (&mut self.expertise, fields.expertise),
            (&mut self.offhand_expertise, fields.offhand_expertise),
            (&mut self.spell_healing_done, fields.spell_healing_done),
        ] {
            if valeur.is_some() {
                *cible = valeur;
            }
        }
        if fields.mastery.is_some() {
            self.mastery = fields.mastery;
        }
        for (slot, value) in self.average_item_level.iter_mut().zip(fields.average_item_level) {
            if value.is_some() {
                *slot = value;
            }
        }
        for (slot, value) in self.spell_crit_percentage.iter_mut().zip(fields.spell_crit_percentage) {
            if value.is_some() {
                *slot = value;
            }
        }
        for (slot, value) in self.combat_ratings.iter_mut().zip(fields.combat_ratings) {
            if value.is_some() {
                *slot = value;
            }
        }
        for (slot, value) in self.spell_damage_done.iter_mut().zip(fields.spell_damage_done) {
            if value.is_some() {
                *slot = value;
            }
        }
        // TSK-839 / TSK-619.
        for (slot, value) in self.damage_done_neg.iter_mut().zip(fields.damage_done_neg) {
            if value.is_some() {
                *slot = value;
            }
        }
        for (slot, value) in self.damage_done_pct.iter_mut().zip(fields.damage_done_pct) {
            if value.is_some() {
                *slot = value;
            }
        }
        if fields.shield_block.is_some() {
            self.shield_block = fields.shield_block;
        }
        if fields.mod_target_resistance.is_some() {
            self.mod_target_resistance = fields.mod_target_resistance;
        }
        // TSK-542 palier B -- les ponts Lua rendent 0 pour un champ jamais
        // reçu, ce qui le rend indiscernable d'un vrai zéro. Cette ligne
        // tranche : elle ne parle que de ce que le serveur a envoyé.
        let recus_palier_b = fields.crit_percentage.is_some()
            || fields.dodge_percentage.is_some()
            || fields.expertise.is_some()
            || fields.combat_ratings.iter().any(Option::is_some)
            || fields.spell_crit_percentage.iter().any(Option::is_some)
            || fields.spell_damage_done.iter().any(Option::is_some)
            || fields.spell_healing_done.is_some();
        if recus_palier_b {
            info!(
                "[T542-B] recus : crit={:?} crit_dist={:?} esquive={:?} parade={:?} blocage={:?} \
                 expertise={:?}/{:?} soins={:?} cotes={}/25 crit_sorts={}/7 degats_sorts={}/7",
                fields.crit_percentage,
                fields.ranged_crit_percentage,
                fields.dodge_percentage,
                fields.parry_percentage,
                fields.block_percentage,
                fields.expertise,
                fields.offhand_expertise,
                fields.spell_healing_done,
                fields.combat_ratings.iter().filter(|c| c.is_some()).count(),
                fields.spell_crit_percentage.iter().filter(|c| c.is_some()).count(),
                fields.spell_damage_done.iter().filter(|c| c.is_some()).count(),
            );
        }
        for (slot, value) in self.equipped_items.iter_mut().zip(fields.equipped_items) {
            if value.is_some() {
                *slot = value;
            }
        }
        for (slot, value) in self.visible_item_entries.iter_mut().zip(fields.visible_item_entries) {
            if value.is_some() {
                *slot = value;
            }
        }
        self.player_bytes = fields.player_bytes.or(self.player_bytes);
        self.player_bytes_2 = fields.player_bytes_2.or(self.player_bytes_2);
        for (slot, value) in self.bag_items.iter_mut().zip(fields.bag_items) {
            if value.is_some() {
                *slot = value;
            }
        }
        for (slot, value) in self.backpack_items.iter_mut().zip(fields.backpack_items) {
            if value.is_some() {
                *slot = value;
            }
        }
        for (slot, value) in self.bank_items.iter_mut().zip(fields.bank_items) {
            if value.is_some() {
                *slot = value;
            }
        }
        for (slot, value) in self.buyback_items.iter_mut().zip(fields.buyback_items) {
            if value.is_some() {
                *slot = value;
            }
        }
        if fields.mount_display_id.is_some() {
            if fields.mount_display_id != self.mount_display_id {
                info!("[pas] UNIT_FIELD_MOUNTDISPLAYID du joueur -> {:?}", fields.mount_display_id);
            }
            self.mount_display_id = fields.mount_display_id;
        }
        for (slot, value) in self.bank_bag_items.iter_mut().zip(fields.bank_bag_items) {
            if value.is_some() {
                *slot = value;
            }
        }
        if fields.xp.is_some() {
            self.xp = fields.xp;
        }
        if fields.titre_choisi.is_some() {
            self.titre_choisi = fields.titre_choisi;
        }
        for (i, v) in fields.titres_connus.iter().enumerate() {
            if let Some(v) = v {
                self.titres_connus[i] = *v;
            }
        }
        for (i, v) in fields.equipes_d_arene.iter().enumerate() {
            if let Some(v) = v {
                self.equipes_d_arene[i] = *v;
            }
        }
        if fields.guild_id.is_some() {
            self.guild_id = fields.guild_id;
        }
        if fields.player_flags.is_some() {
            self.player_flags = fields.player_flags;
        }
        if !fields.explored_zones.is_empty() {
            if self.zones_explorees.len() < 128 {
                self.zones_explorees.resize(128, 0);
            }
            for (i, v) in &fields.explored_zones {
                if let Some(m) = self.zones_explorees.get_mut(*i as usize) {
                    *m = *v;
                }
            }
        }
        if fields.next_level_xp.is_some() {
            self.next_level_xp = fields.next_level_xp;
        }
        if fields.rested_xp.is_some() {
            self.rested_xp = fields.rested_xp;
        }
        if fields.bank_bag_slots_purchased.is_some() {
            self.bank_bag_slots_purchased = fields.bank_bag_slots_purchased;
        }
        if fields.coinage.is_some() {
            self.coinage = fields.coinage;
        }
        // TSK-1001 : mascotte, point de vue, resurrection propre.
        for (champ, valeur) in [(&mut self.critter_lo, fields.critter_lo), (&mut self.critter_hi, fields.critter_hi), (&mut self.farsight_lo, fields.farsight_lo), (&mut self.farsight_hi, fields.farsight_hi), (&mut self.self_res_spell, fields.self_res_spell), (&mut self.charmed_by_lo, fields.charmed_by_lo), (&mut self.charmed_by_hi, fields.charmed_by_hi)] {
            if valeur.is_some() {
                *champ = valeur;
            }
        }
        if fields.summon_lo.is_some() {
            self.summon_lo = fields.summon_lo;
        }
        if fields.summon_hi.is_some() {
            self.summon_hi = fields.summon_hi;
        }
        // TSK-1147 : vie > maximum vue en jeu (7656 / 3412) ; cause non reproduite, on trace la mise a jour fautive.
        if let (Some(h), Some(m)) = (self.health, self.max_health) {
            if h > m {
                warn!("TSK-1147 : vie {h} > max {m} apres la mise a jour (vie recue {:?}, max recu {:?})", fields.health, fields.max_health);
            }
        }
    }

    /// TSK-807 : GUID du familier du joueur, `None` s'il n'en a pas.
    pub fn familier_guid(&self) -> Option<u64> {
        let g = (self.summon_hi? as u64) << 32 | self.summon_lo? as u64;
        (g != 0).then_some(g)
    }
}

/// TSK-094/TSK-095 : per-entity animation graph for a remote entity's baked
/// idle/walk/run clips (`build_creature_model.py`/`build_character_model.py`
/// TSK-093, indices 0/1/2 matching `_ANIM_CLIPS`) -- generalizes the avatar's
/// singleton `AvatarAnimations` `Resource` (`camera_follow.rs`) to a
/// `Component` since there are many remote entities at once, each with its
/// own glb and thus its own graph/nodes. Attached on the outer entity (the
/// one carrying `RemoteEntity`/`MovementInterpolation`), same placement
/// `attach_remote_animation_player_system` walks back up to from whichever
/// descendant `AnimationPlayer` bevy_gltf ends up spawning.
/// TSK-1351 : palier d'animation d'une unite distante (`AnimTier` : 3 vol). En vol, l'arret, la marche et la course
/// jouent leurs variantes de vol (`FlyIdle`, `FlyWalk`, `FlyRun`).
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PalierAnimation(pub u8);

/// TSK-1351 : l'etat d'animation au sol remplace par sa variante de vol quand l'unite est au palier 3.
pub fn etat_au_palier(etat: AvatarAnimState, palier: u8) -> AvatarAnimState {
    if palier != 3 {
        return etat;
    }
    match etat {
        AvatarAnimState::Idle => AvatarAnimState::FlyIdle,
        AvatarAnimState::Walk => AvatarAnimState::FlyWalk,
        AvatarAnimState::Run => AvatarAnimState::FlyRun,
        autre => autre,
    }
}

#[derive(Component)]
pub struct RemoteAnimations {
    pub graph: Handle<AnimationGraph>,
    pub nodes: Vec<AnimationNodeIndex>,
    pub player_entities: Vec<Entity>,
    pub current: AvatarAnimState,
    pub action_timer: Option<Timer>,
    /// TSK-910 : trop loin de l'avatar, les `AnimationPlayer` sont en pause (pose figee).
    pub en_pause: bool,
}

/// TSK-910 : distance (yards de scene) au-dela de laquelle l'animation d'une creature est mise en
/// pause ; reprise a 90 % de cette distance. `QUEST3D_ANIM_DISTANCE`, 100 par defaut.
fn distance_de_pause_des_animations() -> f32 {
    static CACHE: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *CACHE.get_or_init(|| {
        quest3d_plateforme::env::var("QUEST3D_ANIM_DISTANCE")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(100.0)
    })
}

impl RemoteAnimations {
    pub fn trigger_attack(&mut self, duration_secs: f32) {
        self.action_timer = Some(Timer::from_seconds(duration_secs, TimerMode::Once));
        self.current = AvatarAnimState::Attack;
    }

    pub fn trigger_wound(&mut self, duration_secs: f32) {
        self.action_timer = Some(Timer::from_seconds(duration_secs, TimerMode::Once));
        self.current = AvatarAnimState::Wound;
    }

    pub fn trigger_spellcast(&mut self, duration_secs: f32) {
        self.action_timer = Some(Timer::from_seconds(duration_secs.max(0.01), TimerMode::Once));
        self.current = AvatarAnimState::Spellcast;
    }

    pub fn node_for_state(&self, state: AvatarAnimState) -> AnimationNodeIndex {
        if self.nodes.is_empty() {
            return AnimationNodeIndex::new(0);
        }
        let count = self.nodes.len();
        let idx = state as usize;
        if idx < count {
            self.nodes[idx]
        } else {
            let fallback_idx = match state {
                AvatarAnimState::Idle | AvatarAnimState::Sit | AvatarAnimState::Sleep | AvatarAnimState::Kneel => 0,
                AvatarAnimState::Walk => 1.min(count - 1),
                AvatarAnimState::Run | AvatarAnimState::Swim => 2.min(count - 1),
                AvatarAnimState::JumpStart | AvatarAnimState::JumpLoop | AvatarAnimState::JumpLand => 2.min(count - 1),
                AvatarAnimState::CombatReady => if count > 3 { 3 } else { 0 },
                AvatarAnimState::Attack | AvatarAnimState::Attack2H | AvatarAnimState::AttackBow => if count > 4 { 4 } else { 0 },
                AvatarAnimState::Spellcast | AvatarAnimState::SpellcastOmni => if count > 5 { 5 } else { 0 },
                AvatarAnimState::Wound | AvatarAnimState::Parry | AvatarAnimState::Dodge => if count > 6 { 6 } else { 0 },
                AvatarAnimState::Death | AvatarAnimState::Dead if count > 6 => 6,
                _ => 0,
            };
            self.nodes[fallback_idx.min(count - 1)]
        }
    }
}

/// TSK-089 : durée par défaut d'un segment de lissage pour
/// `ObjectUpdate::Movement` (mouvement point-à-point d'un autre joueur,
/// TSK-087) -- ce paquet ne porte pas de durée contrairement à
/// `ObjectUpdate::Spline` (mob, TSK-088) ; proche de l'intervalle d'envoi
/// réel (`net_movement::MOVE_SEND_INTERVAL_SECS`, 500ms), pris un peu plus
/// court pour rester réactif sans à-coup visible.
const REMOTE_MOVEMENT_SMOOTH_SECS: f32 = 0.3;

/// TSK-089 : lissage du déplacement d'une `RemoteEntity` -- remplace le
/// snap instantané précédent de `apply_object_updates_system`. File de
/// segments (point cible en espace scène, durée en secondes) consommée un
/// par un par `interpolate_remote_movement_system`, alimentée soit par un
/// seul segment (`ObjectUpdate::Movement`), soit par toute la trajectoire
/// d'une spline (`ObjectUpdate::Spline`, TSK-088).
#[derive(Component)]
pub struct MovementInterpolation {
    from: Vec3,
    to: Vec3,
    elapsed: f32,
    duration: f32,
    queue: VecDeque<(Vec3, f32)>,
}

impl MovementInterpolation {
    fn new(from: Vec3, mut queue: VecDeque<(Vec3, f32)>) -> Self {
        let (to, duration) = queue.pop_front().unwrap_or((from, 0.001));
        Self { from, to, elapsed: 0.0, duration: duration.max(0.001), queue }
    }
}

/// Avance chaque `RemoteEntity` en cours de déplacement le long de son
/// segment courant selon le temps écoulé, passe au segment suivant en fin
/// de parcours (plusieurs par frame si des segments très courts -- ex. un
/// `Stop`, TSK-088 -- s'enchaînent), et oriente l'entité vers sa direction
/// de déplacement (`atan2` sur le delta horizontal + `M2_YAW_OFF`, même
/// convention que `camera_follow.rs::follow_camera_system` pour l'avatar
/// local -- le modèle M2 baké n'a pas son "avant" aligné sur l'axe que
/// l'`atan2` naïf suppose, cf. le commentaire de `M2_YAW_OFF`). Une fois la
/// file vide, l'entité reste sur sa dernière position connue jusqu'au
/// prochain `Movement`/`Spline` reçu.
pub fn interpolate_remote_movement_system(
    time: Res<Time>,
    mut query: Query<(&mut Transform, &mut MovementInterpolation, Option<&NameplateStats>)>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("interpolate_remote_movement_system");
    let dt = time.delta_secs();
    for (mut transform, mut interp, stats) in &mut query {
        if stats.map(|s| s.is_dead).unwrap_or(false) {
            continue;
        }
        interp.elapsed += dt;
        while interp.elapsed >= interp.duration {
            interp.elapsed -= interp.duration;
            match interp.queue.pop_front() {
                Some((next, dur)) => {
                    interp.from = interp.to;
                    interp.to = next;
                    interp.duration = dur.max(0.001);
                }
                None => {
                    interp.elapsed = interp.duration; // reste sur `to`
                    break;
                }
            }
        }
        let t = (interp.elapsed / interp.duration).clamp(0.0, 1.0);
        let delta = interp.to - interp.from;
        if delta.length_squared() > 1e-6 {
            transform.rotation =
                Quat::from_rotation_y((-delta.x).atan2(-delta.z) + M2_YAW_OFF);
        }
        transform.translation = interp.from.lerp(interp.to, t);
    }
}



/// Nombre max d'`ObjectUpdate` traités par frame -- évite qu'une salve de
/// spawns (ex. entrée en zone peuplée) ne bloque une frame entière.
const UPDATES_PER_FRAME: usize = 32;
/// TSK-767 : les mises a jour hors creation (mouvement, valeurs, splines) coutent quelques µs ; les compter dans les
/// 32 par trame laissait la file grossir sans fin dans une ville chargee (Dalaran : 1 300 a 3 000 en attente). Seules
/// les creations comptent dans `UPDATES_PER_FRAME` ; ce plafond-ci borne une trame pathologique.
const MISES_A_JOUR_PAR_TRAME_MAX: usize = 4096;

/// TSK-767 : le plafond de 32 ne bornait pas le temps (un `Create` d'unité coûte de quelques
/// dizaines de µs à plusieurs ms). Budget partagé avec les placements de tuiles ; au moins une
/// mise à jour par trame, donc la file avance toujours.
fn budget_epuise(traitees: usize, ecoule: quest3d_plateforme::time::Duration, budget: quest3d_plateforme::time::Duration) -> bool {
    traitees > 0 && ecoule >= budget
}

/// TSK-1183 : position annoncee d'une entite dont la creation attend encore son tour (hors transport).
fn position_en_attente(file: &VecDeque<ObjectUpdate>, guid: u64) -> Option<quest3d_net::world::update_object::Position> {
    file.iter().rev().find_map(|u| match u {
        ObjectUpdate::Create { guid: g, position: Some(p), .. } if *g == guid && p.transport.is_none() => Some(*p),
        _ => None,
    })
}

/// TSK-1142 : a l'arrivee dans une ville (868 creations a Dalaran, une ou deux par trame), les PNJ proches
/// attendaient derriere ceux du bout de la ville. Les `Create` passent en tete, du plus proche au plus loin ;
/// un `Create` precede dans la file par une autre mise a jour du meme guid (disparition puis retour), ou pose
/// sur un transport (son transport doit exister avant lui), garde sa place. Le reste garde son ordre.
fn prioriser_les_creations(file: &mut VecDeque<ObjectUpdate>, joueur: Vec3) {
    if file.iter().filter(|u| matches!(u, ObjectUpdate::Create { .. })).count() < 2 {
        return;
    }
    fn guids(u: &ObjectUpdate) -> &[u64] {
        match u {
            ObjectUpdate::Create { guid, .. }
            | ObjectUpdate::Movement { guid, .. }
            | ObjectUpdate::Values { guid, .. }
            | ObjectUpdate::Spline { guid, .. }
            | ObjectUpdate::SplineSurTransport { guid, .. }
            | ObjectUpdate::TransportProgress { guid, .. } => std::slice::from_ref(guid),
            ObjectUpdate::OutOfRange(g) => g,
        }
    }
    let mut vus = std::collections::HashSet::new();
    let mut avancees: Vec<(f32, ObjectUpdate)> = Vec::new();
    let mut reste = VecDeque::with_capacity(file.len());
    for u in file.drain(..) {
        let distance = match &u {
            ObjectUpdate::Create { guid, position, .. } if !vus.contains(guid) => match position {
                None => Some(0.0),
                Some(p) if p.transport.is_none() => Some(Vec3::new(p.x, p.y, p.z).distance_squared(joueur)),
                Some(_) => None,
            },
            _ => None,
        };
        vus.extend(guids(&u).iter().copied());
        match distance {
            Some(d) => avancees.push((d, u)),
            None => reste.push_back(u),
        }
    }
    avancees.sort_by(|a, b| a.0.total_cmp(&b.0));
    file.extend(avancees.into_iter().map(|(_, u)| u));
    file.extend(reste);
}

/// TSK-084/TSK-085 : jusqu'ici, un seul modèle de mob baké (Lapin/Rabbit,
/// display id 328) appliqué à *tout* `ObjectType::Unit` quel que soit son
/// display id réel, le temps de valider que le rendu M2 par entité
/// fonctionne. TSK-091 remplace ce hardcode par une vraie résolution par
/// display_id (`entity_visual`), maintenant que
/// `build_creature_model.py` sait baker un batch d'ids (TSK-090).
///
/// Visuel à donner à une entité distante nouvellement créée -- soit un vrai
/// Visuel à donner à une entité distante nouvellement créée -- soit un modèle M2 natif MPQ (TSK-247/TSK-258),
/// soit un vrai modèle glTF (TSK-084), soit le placeholder géométrique existant (TSK-079).
enum EntityVisual {
    AnimatedM2 {
        loaded: crate::m2_loader::LoadedM2Model,
        joints: Vec<crate::m2_anim_loader::M2JointNode>,
        m2_model: quest3d_formats::m2::M2Model,
        m2_raw: Vec<u8>,
        m2_display_id: u32,
    },
    NativeM2 {
        loaded: crate::m2_loader::LoadedM2Model,
    },
    /// TSK-989 : objet de jeu M2 avec squelette (porte, coffre, levier : sequences d'ouverture).
    GameobjectAnime {
        loaded: crate::m2_loader::LoadedM2Model,
        joints: Vec<crate::m2_anim_loader::M2JointNode>,
        m2_model: quest3d_formats::m2::M2Model,
        m2_raw: Vec<u8>,
    },
    /// TSK-756 C03 : objet de jeu dont le modele est un WMO des MPQ (bateaux et zeppelins).
    Wmo {
        model: std::sync::Arc<crate::wmo_loader::LoadedWmoModel>,
    },
    Placeholder { mesh: Handle<Mesh>, material: Handle<StandardMaterial>, base_color: Color },
}

/// Résolution de secours pour les templates de créatures de Totems Chaman (TSK-411)
fn resolve_shaman_totem_display(entry: u32) -> Option<u32> {
    match entry {
        // Totems Terre (Earth) -> 4587
        3906 | 2630 | 3527 | 5879 | 5913 | 15352 => Some(4587),
        // Totems Feu (Fire) -> 4588
        2523 | 1535 | 5929 | 5926 | 5950 | 15430 | 17539 => Some(4588),
        // Totems Eau (Water) -> 4589
        3925 | 3973 | 5923 | 5924 | 5927 => Some(4589),
        // Totems Air (Air) -> 4590
        6112 | 5925 | 5928 | 7486 | 15447 | 6495 | 25908 => Some(4590),
        _ => None,
    }
}

/// Décide du visuel d'une entité à la création : un modèle M2 natif MPQ (TSK-247),
/// sinon (TSK-1029 : plus de repli `.glb`) le placeholder existant (`placeholder_mesh`).
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
fn entity_visual(
    object_type: ObjectType,
    fields: &UpdateFields,
    name_cache: &NameCache,
    mut m2_cache: Option<&mut crate::m2_loader::M2ModelCache>,
    wmo_cache: Option<&mut crate::wmo_loader::WmoModelCache>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Option<EntityVisual> {
    match object_type {
        ObjectType::Player => {
            // TSK-286/TSK-290/TSK-291 : le chargement M2 natif des JOUEURS
            // DISTANTS avait été DÉSACTIVÉ (mesh invisible, même cause que
            // l'avatar local -- voir le commentaire détaillé dans
            // `main.rs::setup`, TSK-367/368). Réactivé en exposant désormais
            // `loaded.parts` (au lieu de le forcer à `Vec::new()`), qui force
            // l'AlphaMode Opaque par batch et corrige l'invisibilité.
            let race = fields.race.unwrap_or(1);
            let gender = fields.gender.unwrap_or(0);
            // TSK-367 : pas d'apparence détaillée (skin/face/cheveux) disponible pour un joueur
            // distant ici -- un extra_info par défaut (variation 0) suffit pour résoudre au
            // moins une peau/visage/cheveux de base via CharSections plutôt que rien du tout.
            let extra_info = extra_info_du_joueur(fields, name_cache);
            if let Some(ref mut cache) = m2_cache {
                if let Some((mut loaded, joints, m2_model, m2_raw)) = cache.load_animated_character(race, gender, Some(&extra_info), meshes, materials, images) {
                    loaded.collider = None;
                    return Some(EntityVisual::AnimatedM2 {
                        loaded,
                        joints,
                        m2_model,
                        m2_raw,
                        m2_display_id: 0,
                    });
                }
            }
            // TSK-1029 : plus de repli `.glb` ; un echec du M2 laisse le placeholder.
            warn!("entity_visual: joueur race={race} genre={gender} sans modele M2 -- placeholder");
            placeholder_mesh(object_type, fields, meshes, materials)
                .map(|(mesh, material, base_color)| EntityVisual::Placeholder { mesh, material, base_color })
        }
        ObjectType::Unit => {
            // TSK-224 / TSK-247 / TSK-411 : Résolution prioritaire du display_id officiel (explicite ou déduit depuis l'entry de template ou fallback totems)
            let resolved_display_id = fields.display_id.or_else(|| {
                fields.entry.and_then(|e| {
                    name_cache.creature_entry_to_display.get(&e).copied()
                        .or_else(|| resolve_shaman_totem_display(e))
                })
            });

            if let Some(display_id) = resolved_display_id {
                // 1. TSK-258/TSK-349/TSK-356 : Chargement M2 natif direct MPQ, avec squelette
                // + joints pour l'animation (`AnimatedM2`) -- même pipeline que le joueur
                // local, pas de chemin "statique" séparé pour les PNJ/mobs (cf. WoWee,
                // `docs/ANIMATION_SYSTEM.md` : un seul animateur pour tous les personnages).
                // Un mob sans bones (M2 sans squelette, ex. doodad classé Unit) retombe sur
                // `NativeM2` (statique) via `load_creature_model`.
                if let Some(ref mut cache) = m2_cache {
                    if let Some((loaded, joints, m2_model, m2_raw)) = cache.load_animated_creature(display_id, meshes, materials, images) {
                        // TSK-258/TSK-356/TSK-360 : Rendu squeletté animé (AnimatedM2) pour tous les modèles M2 avec bones,
                        // mono-mesh comme multi-parties (grâce au mapping bone_lookup_table et build_m2_skeleton_multi).
                        if !joints.is_empty() {
                            return Some(EntityVisual::AnimatedM2 {
                                loaded,
                                joints,
                                m2_model,
                                m2_raw,
                                m2_display_id: display_id,
                            });
                        }
                        return Some(EntityVisual::NativeM2 { loaded });
                    }
                }

                info!(
                    "entity_visual: display_id={display_id} (entry={:?}) sans modèle M2 -- placeholder",
                    fields.entry
                );
            }
            placeholder_mesh(object_type, fields, meshes, materials)
                .map(|(mesh, material, base_color)| EntityVisual::Placeholder { mesh, material, base_color })
        }
        ObjectType::GameObject => {
            if let Some(display_id) = fields.display_id {
                // 0. TSK-756 C03 : modele WMO (transports) depuis les MPQ ; un echec laisse le placeholder
                // prendre le relais.
                if let (Some(m2), Some(wmo)) = (m2_cache.as_deref(), wmo_cache) {
                    if let Some(chemin) = m2.gameobject_wmo_path(display_id) {
                        if let Some(model) = wmo.get_or_load_wmo(chemin, meshes, materials, images) {
                            return Some(EntityVisual::Wmo { model });
                        }
                    }
                }

                // TSK-989 : portes, coffres, leviers et batiments avec leur squelette.
                if let Some(ref mut cache) = m2_cache {
                    if let Some((loaded, joints, m2_model, m2_raw)) = cache.load_animated_gameobject(display_id, meshes, materials, images) {
                        return Some(EntityVisual::GameobjectAnime { loaded, joints, m2_model, m2_raw });
                    }
                }

                // 1. TSK-258 / TSK-349 : Chargement M2 natif direct MPQ prioritaire
                if let Some(ref mut cache) = m2_cache {
                    if let Some(loaded) = cache.load_gameobject_model(display_id, meshes, materials, images) {
                        return Some(EntityVisual::NativeM2 { loaded });
                    }
                }

                info!(
                    "entity_visual: gameobject display_id={display_id} sans modèle M2 -- placeholder",
                );
            }
            placeholder_mesh(object_type, fields, meshes, materials)
                .map(|(mesh, material, base_color)| EntityVisual::Placeholder { mesh, material, base_color })
        }
        _ => placeholder_mesh(object_type, fields, meshes, materials)
            .map(|(mesh, material, base_color)| EntityVisual::Placeholder { mesh, material, base_color }),
    }
}

/// TSK-770 : equipement des joueurs distants. Les objets visibles d'un joueur (`PLAYER_VISIBLE_ITEM_*`)
/// ne portent que l'entree ; l'affichage (`display_id`) vient de la requete d'objet. On interroge le
/// serveur pour les entrees inconnues et on retient brievement la creation du modele (`ATTENTE_EQUIPEMENT`)
/// pour qu'il naisse deja habille.
#[derive(Resource, Default)]
pub struct EquipementDistant {
    /// Entrees d'objet a demander au serveur (vide par `send_name_queries_system`).
    pub a_demander: std::collections::HashSet<u32>,
    /// GUID de joueur -> instant de la premiere attente.
    pub attente: HashMap<u64, quest3d_plateforme::time::Instant>,
    /// TSK-1429 : bloc de creation de chaque joueur distant, pour le recreer quand son armure change
    /// (sous-maillages et atlas se choisissent a la creation).
    pub creations: HashMap<u64, UpdateFields>,
}

/// TSK-1429 : emplacements dont l'objet choisit des sous-maillages ou l'atlas du corps (chemise, torse,
/// ceinture, jambes, pieds, poignets, mains, cape, tabard). Casque, epaules et armes suivent sans
/// recreation (`armes_distantes`).
const EMPLACEMENTS_DU_CORPS: [usize; 9] = [3, 4, 5, 6, 7, 8, 9, 14, 18];

fn armure_du_corps_changee(avant: &[u32; 19], apres: &[u32; 19]) -> bool {
    EMPLACEMENTS_DU_CORPS.iter().any(|&e| avant[e] != apres[e])
}

/// TSK-1429 : le bloc de creation d'un joueur distant, mis a jour de ce que ses `Values` ont change
/// depuis (objets visibles, vie, niveau, drapeaux, cible), pour une recreation qui ne revienne pas en arriere.
fn creation_a_jour(creation: &UpdateFields, s: &NameplateStats) -> UpdateFields {
    let mut f = creation.clone();
    for (case, &entree) in f.visible_item_entries.iter_mut().zip(&s.objets_visibles) {
        *case = Some(entree);
    }
    f.health = s.health.or(f.health);
    f.max_health = s.max_health.or(f.max_health);
    f.level = s.level.or(f.level);
    f.dynamic_flags = s.dynamic_flags.or(f.dynamic_flags);
    f.unit_flags = s.unit_flags.or(f.unit_flags);
    f.target_lo = s.target_lo.or(f.target_lo);
    f.target_hi = s.target_hi.or(f.target_hi);
    f.faction_template = s.faction_template.or(f.faction_template);
    if let Some(t) = s.power_type.map(usize::from).filter(|&t| t < 7) {
        f.powers[t] = s.power.or(f.powers[t]);
        f.max_powers[t] = s.max_power.or(f.max_powers[t]);
    }
    f
}

/// TSK-1429 : position monde d'une entite d'apres sa scene (inverse de `to_scene`, lacet sans `M2_YAW_OFF`).
fn position_de_la_scene(t: &Transform, origine_x: f32, origine_y: f32) -> Position {
    let (x, y) = crate::coords::to_world(t.translation.x, t.translation.z, origine_x, origine_y);
    let lacet = t.rotation.to_euler(EulerRot::YXZ).0 - M2_YAW_OFF;
    Position { x, y, z: t.translation.y, orientation: lacet, transport: None }
}

const ATTENTE_EQUIPEMENT: quest3d_plateforme::time::Duration = quest3d_plateforme::time::Duration::from_secs(3);

/// `display_id` de chaque emplacement visible d'un joueur, et les entrees encore inconnues.
/// Apparence d'un joueur distant pour l'atlas de corps : equipement visible connu, puis
/// TSK-780 : peau, visage, coiffure et couleur sont les quatre octets de `PLAYER_BYTES`, la
/// pilosite faciale l'octet bas de `PLAYER_BYTES_2` (WoWee `entity_controller.cpp`). Absents, on
/// retombe sur la variante 0.
fn extra_info_du_joueur(fields: &UpdateFields, name_cache: &NameCache) -> crate::m2_loader::HumanoidExtraInfo {
    let (equipped_display_ids, _) = equipement_visible(fields, name_cache);
    let octet = |v: Option<u32>, rang: u32| ((v.unwrap_or(0) >> (rang * 8)) & 0xFF) as u8;
    crate::m2_loader::HumanoidExtraInfo {
        race_id: fields.race.unwrap_or(1),
        sex_id: fields.gender.unwrap_or(0),
        skin_id: octet(fields.player_bytes, 0),
        face_id: octet(fields.player_bytes, 1),
        hair_style_id: octet(fields.player_bytes, 2),
        hair_color_id: octet(fields.player_bytes, 3),
        facial_hair_id: octet(fields.player_bytes_2, 0),
        equipped_display_ids,
        ..Default::default()
    }
}

fn equipement_visible(fields: &UpdateFields, name_cache: &NameCache) -> ([Option<u32>; 19], Vec<u32>) {
    let mut affichages = [None; 19];
    let mut inconnues = Vec::new();
    for (slot, entree) in fields.visible_item_entries.iter().enumerate() {
        let Some(entree) = entree.filter(|e| *e > 0) else { continue };
        match name_cache.items.get(&entree) {
            Some(info) if info.display_id > 0 => affichages[slot] = Some(info.display_id),
            Some(_) => {}
            None => inconnues.push(entree),
        }
    }
    (affichages, inconnues)
}

#[derive(bevy::ecs::system::SystemParam)]
pub struct ObjectUpdateAssets<'w> {
    pub meshes: ResMut<'w, Assets<Mesh>>,
    pub materials: ResMut<'w, Assets<StandardMaterial>>,
    pub images: ResMut<'w, Assets<Image>>,
    pub animation_graphs: ResMut<'w, Assets<AnimationGraph>>,
    pub animation_clips: ResMut<'w, Assets<AnimationClip>>,
    pub inverse_bindposes: ResMut<'w, Assets<bevy::render::mesh::skinning::SkinnedMeshInverseBindposes>>,
    pub m2_cache: Option<ResMut<'w, crate::m2_loader::M2ModelCache>>,
    pub wmo_cache: Option<ResMut<'w, crate::wmo_loader::WmoModelCache>>,
    pub equipement_distant: ResMut<'w, EquipementDistant>,
    pub poses_transport: Option<Res<'w, crate::transports::PosesDeTransport>>,
    pub prechauffe: ResMut<'w, crate::tiles::PrechauffeModeles>,
    /// TSK-937 : `UNIT_DIED` pousse au journal de combat quand une unite suivie meurt.
    pub combat_pending: ResMut<'w, PendingCombatEvents>,
    /// TSK-941 : spline du joueur lui-meme sur un vehicule ; TSK-944 : trajectoire imposee.
    pub avatar_vehicule: ResMut<'w, crate::vehicules::AvatarSurVehicule>,
    pub trajectoire: ResMut<'w, crate::trajectoire_imposee::TrajectoireImposee>,
    pub attentes_prechauffe: ResMut<'w, AttentesDePrechauffe>,
    pub graphes_partages: ResMut<'w, GraphesPartages>,
    /// TSK-984 lot A : apparence de chaque unite vue, pour ses voix.
    pub apparences: ResMut<'w, crate::ambiance_sonore::ApparencesDesUnites>,
    /// TSK-989 : etats de gameobjects recus et blocs de creation des batiments destructibles.
    pub etats_de_gameobjects: ResMut<'w, crate::gameobjects_animes::EtatsRecus>,
    pub batiments: ResMut<'w, crate::gameobjects_animes::CreationsDeBatiments>,
}

/// TSK-1061 : graphes d'animation des creatures et joueurs distants, par modele d'affichage.
#[derive(Resource, Default)]
pub struct GraphesPartages(pub HashMap<String, (Handle<AnimationGraph>, Vec<AnimationNodeIndex>)>);

/// GUID -> instant du premier `Create` remis en file parce que son modele se preparait hors du
/// thread principal (`PrechauffeModeles`) ; au-dela d'`ATTENTE_PRECHAUFFE`, creation quoi qu'il arrive.
#[derive(Resource, Default)]
pub struct AttentesDePrechauffe(pub HashMap<u64, quest3d_plateforme::time::Instant>);

const ATTENTE_PRECHAUFFE: quest3d_plateforme::time::Duration = quest3d_plateforme::time::Duration::from_secs(2);

/// Modeles MPQ que `entity_visual` chargera pour cet objet, dans le meme ordre de resolution :
/// de quoi les preparer hors du thread principal avant la creation de l'entite.
fn cles_du_visuel(
    object_type: ObjectType,
    fields: &UpdateFields,
    name_cache: &NameCache,
    m2_cache: &crate::m2_loader::M2ModelCache,
) -> Vec<crate::placements::CleModele> {
    use crate::placements::CleModele;
    match object_type {
        ObjectType::Player => {
            let chemin = crate::m2_loader::character_m2_path(fields.race.unwrap_or(1), fields.gender.unwrap_or(0));
            let extra = extra_info_du_joueur(fields, name_cache);
            let mut cles = vec![CleModele::M2(chemin.clone(), None)];
            // TSK-916 : l'atlas de corps, le plus cher a composer, part aussi hors trame.
            cles.extend(m2_cache.params_atlas(&chemin, Some(&extra)).map(|p| CleModele::Atlas(Box::new(p))));
            cles
        }
        ObjectType::Unit => {
            let Some((chemin, texture)) = fields.display_id.and_then(|id| m2_cache.resolve_creature_display(id)) else {
                return Vec::new();
            };
            let (chemin, texture) = (chemin.to_string(), texture.map(str::to_string));
            let extra = fields
                .display_id
                .and_then(|id| m2_cache.display_id_to_extra_id.get(&id))
                .and_then(|e| m2_cache.humanoid_extra_info.get(e));
            let mut cles = vec![CleModele::M2(chemin.clone(), texture)];
            cles.extend(m2_cache.params_atlas(&chemin, extra).map(|p| CleModele::Atlas(Box::new(p))));
            cles
        }
        ObjectType::GameObject => fields
            .display_id
            .and_then(|id| {
                m2_cache
                    .gameobject_wmo_path(id)
                    .map(|w| CleModele::Wmo(w.to_string()))
                    .or_else(|| m2_cache.gameobject_display_to_model.get(&id).map(|p| CleModele::M2(p.clone(), None)))
            })
            .into_iter()
            .collect(),
        _ => Vec::new(),
    }
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn apply_object_updates_system(
    mut commands: Commands,
    mut pending: ResMut<PendingObjectUpdates>,
    mut tracked: ResMut<TrackedEntities>,
    origin: Res<WorldOrigin>,
    mut assets: ObjectUpdateAssets,
    transforms: Query<&Transform, With<RemoteEntity>>,
    mut nameplate_stats: Query<&mut NameplateStats>,
    mut player_stats: ResMut<PlayerStats>,
    mut quest_log: ResMut<QuestLog>,
    quest_titles: Res<QuestTitles>,
    mut sound_events: MessageWriter<crate::sound_system::SoundEvent>,
    mut player_skills: ResMut<crate::skills::PlayerSkills>,
    mut combat_log: ResMut<CombatLog>,
    mut name_cache: ResMut<NameCache>,
    player_pos: Res<PlayerWorldPos>,
    status: Res<crate::net_shared::WorldStatusRes>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("apply_object_updates_system");
    assets.prechauffe.recolter(assets.m2_cache.as_deref_mut(), assets.wmo_cache.as_deref_mut());
    let local_player_guid = match status.0 {
        crate::net_shared::WorldStatus::InWorld { player_guid, .. } => Some(player_guid),
        _ => None,
    };
    if let Some(joueur) = player_pos.0 {
        prioriser_les_creations(&mut pending.0, joueur);
    }
    let budget = crate::tiles::budget_de_spawn();
    let debut = quest3d_plateforme::time::Instant::now();
    // TSK-767 : budget ou plafond atteint, les creations (couteuses) et ce qui vise une entite dont la creation attend
    // sont mis de cote, dans l'ordre ; le reste (mouvements, splines, valeurs) passe. Une creation de 7 a 31 ms en tete
    // de file consommait sinon tout le budget, et les splines de Dalaran s'accumulaient sans fin.
    let mut creations = 0usize;
    let mut reportees = Reportees::default();
    for traitees in 0..MISES_A_JOUR_PAR_TRAME_MAX {
        let Some(update) = pending.0.pop_front() else {
            break;
        };
        let plein = creations >= UPDATES_PER_FRAME || budget_epuise(traitees, debut.elapsed(), budget);
        let Some(update) = reportees.filtrer(update, plein) else { continue };
        if matches!(update, ObjectUpdate::Create { .. }) {
            creations += 1;
        }
        match update {
            ObjectUpdate::Create { guid, object_type, position, fields } => {
                // TSK-984 lot A : l'apparence de l'unite, pour ses cris et sa voix.
                if object_type == ObjectType::Unit {
                    if let Some(d) = fields.display_id.or_else(|| fields.entry.and_then(|e| name_cache.creature_entry_to_display.get(&e).copied())) {
                        assets.apparences.guids.insert(guid, d);
                    }
                    // TSK-992 : un familier porte un numero ; son nom se demande par `CMSG_PET_NAME_QUERY`.
                    if let Some(numero) = fields.pet_number.filter(|&n| n != 0) {
                        name_cache.familier_numero.insert(guid, numero);
                        if !name_cache.familiers.contains_key(&guid) {
                            name_cache.familiers_a_demander.push((numero, guid));
                        }
                    }
                }
                // TSK-197 / TSK-531 : capture des templates, compteurs et contenu de conteneurs
                if object_type == ObjectType::Item || object_type == ObjectType::Container {
                    if let Some(entry) = fields.entry {
                        name_cache.item_guid_to_entry.insert(guid, entry);
                        name_cache.item_guid_to_entry.insert(guid & 0xFFFF_FFFF, entry);
                    }
                    if let Some(count) = fields.stack_count {
                        name_cache.item_guid_to_count.insert(guid, count);
                        name_cache.item_guid_to_count.insert(guid & 0xFFFF_FFFF, count);
                    }
                    // TSK-632 : la durabilite courante n'existe que sur
                    // l'exemplaire. Un objet qui n'en a pas (un anneau)
                    // n'envoie pas le champ, et rien ne s'inscrit ici.
                    if let Some(durabilite) = fields.durability {
                        let paire = (durabilite, fields.max_durability);
                        name_cache.item_guid_to_durability.insert(guid, paire);
                        name_cache.item_guid_to_durability.insert(guid & 0xFFFF_FFFF, paire);
                    }
                    // TSK-955 : gemmes serties (chasses 2..=4 des enchantements).
                    if fields.gemmes.iter().any(|g| g.is_some()) {
                        let actuelles = name_cache.item_guid_to_gemmes.get(&guid).copied().unwrap_or([0; 3]);
                        let mut gemmes = actuelles;
                        for (i, g) in fields.gemmes.iter().enumerate() {
                            if let Some(g) = g {
                                gemmes[i] = *g;
                            }
                        }
                        name_cache.item_guid_to_gemmes.insert(guid, gemmes);
                    }
                    if let Some(num_slots) = fields.container_num_slots {
                        name_cache.container_num_slots.insert(guid, num_slots);
                        name_cache.container_num_slots.insert(guid & 0xFFFF_FFFF, num_slots);
                    }
                    if object_type == ObjectType::Container {
                        let slots_vec: Vec<Option<u64>> = fields.container_slots.to_vec();
                        name_cache.container_slots.insert(guid, slots_vec.clone());
                        name_cache.container_slots.insert(guid & 0xFFFF_FFFF, slots_vec);
                    }
                    continue;
                }

                // Le serveur renvoie aussi un `Create` pour notre propre
                // joueur (même guid que `WorldEvent::Connected`)
                if Some(guid) == local_player_guid {
                    // TSK-729 : gabarit de faction du joueur local, pour la reaction des unites.
                    if let Some(f) = fields.faction_template {
                        crate::faction_templates::poser_modele_joueur(f);
                    }
                    player_stats.merge(&fields);
                    quest_log.merge(&fields);
                    for (skill_name, new_val) in player_skills.merge(&fields) {
                        combat_log.push(
                            format!("✨ Votre compétence en {skill_name} passe à {new_val} !"),
                            CombatLogKind::Info,
                        );
                    }

                    // TSK-197 / TSK-207 : liaison des visible_item_entries aux GUIDs équipés
                    for (slot, entry_opt) in fields.visible_item_entries.iter().enumerate() {
                        if let Some(entry) = entry_opt {
                            if *entry > 0 {
                                player_stats.visible_item_entries[slot] = Some(*entry);
                                if let Some(item_guid) = fields.equipped_items[slot].or(player_stats.equipped_items[slot]) {
                                    name_cache.item_guid_to_entry.insert(item_guid, *entry);
                                    name_cache.item_guid_to_entry.insert(item_guid & 0xFFFF_FFFF, *entry);
                                }
                            }
                        }
                    }
                    continue;
                }
                // Recréation (ex. re-Create sans OutOfRange intermédiaire) --
                // repart d'une entité propre plutôt que d'en accumuler deux.
                if let Some(entity) = tracked.0.remove(&guid) {
                    // `try_despawn` : une tuile dechargee a pu emporter l'entite (TSK-734).
                    commands.entity(entity).try_despawn();
                }
                // TSK-489 -- capture GUID -> entry pour les GameObjects (pas de
                // CMSG_GAMEOBJECT_QUERY côté Quest3D, cf. `gameobject_guid_to_entry`) :
                // nécessaire pour reconnaître un coffre de guilde (entry connu, ex.
                // 144131) au moment de l'interaction. Fait avant le `let Some(pos)`
                // suivant pour rester valide même sans bloc de mouvement.
                if object_type == ObjectType::GameObject {
                    if let Some(entry) = fields.entry {
                        name_cache.gameobject_guid_to_entry.insert(guid, entry);
                    }
                    // TSK-488 : le type dit si c'est une boite aux lettres.
                    if let Some(genre) = fields.gameobject_type {
                        name_cache.gameobject_guid_to_type.insert(guid, genre);
                    }
                }
                let Some(pos) = position else {
                    // Pas de bloc de mouvement -- rien à placer dans la
                    // scène pour l'instant (rare, cf. commentaire de
                    // `ObjectUpdate::Create`).
                    continue;
                };
                // Debug utilisateur (2026-08-16) : `info!` (pas `debug!`,
                // filtré par défaut par bevy's LogPlugin) pour voir en direct
                // dans la console quels PNJ/mobs sont réellement spawnés --
                // sert à vérifier que des `Create` arrivent bien (zéro log en
                // zone censée être peuplée = rien ne spawn côté client, pas
                // un problème de rendu) et quel display_id est en jeu.
                // TSK-085 (diagnostic) : distance au joueur, calculée à partir
                // de la position monde envoyée au serveur par
                // `net_movement::send_movement_system` (`PlayerWorldPos`) --
                // permet de vérifier si les entités "invisibles" spawnent
                // vraiment à proximité (et donc que le bug est bien un
                // problème de rendu) ou beaucoup plus loin qu'il n'y paraît
                // (auquel cas c'est juste hors du champ de vision/streaming).
                let dist = player_pos.0.map(|p| {
                    let dx = pos.x - p.x;
                    let dy = pos.y - p.y;
                    let dz = pos.z - p.z;
                    (dx * dx + dy * dy + dz * dz).sqrt()
                });
                info!(
                    "spawn guid=0x{guid:X} type={object_type:?} entry={:?} display_id={:?} \
                     hp={:?}/{:?} pos=({:.1},{:.1},{:.1}) dist_to_player={:?}",
                    fields.entry, fields.display_id, fields.health, fields.max_health,
                    pos.x, pos.y, pos.z, dist
                );
                crate::smsg_log::log_smsg(&format!(
                    "CREATE guid=0x{guid:X} type={object_type:?} entry={:?} display_id={:?} hp={:?}/{:?} pos=({:.1},{:.1},{:.1}) dist_to_player={:?}",
                    fields.entry, fields.display_id, fields.health, fields.max_health,
                    pos.x, pos.y, pos.z, dist
                ));
                let name_key = match object_type {
                    ObjectType::Player => Some(NameKey::Player(guid)),
                    ObjectType::Unit => fields.entry.map(NameKey::Creature),
                    _ => None,
                };
                // TSK-770 : un joueur distant naît habillé. Entrées inconnues : on les demande et on remet la
                // création en file (au plus `ATTENTE_EQUIPEMENT`), puis on crée avec ce qui est connu.
                if object_type == ObjectType::Player {
                    let (_, inconnues) = equipement_visible(&fields, &name_cache);
                    info!("TSK-770: joueur distant 0x{guid:X} objets visibles={:?} inconnus={:?}", fields.visible_item_entries, inconnues);
                    if !inconnues.is_empty() {
                        let depuis = *assets.equipement_distant.attente.entry(guid).or_insert_with(quest3d_plateforme::time::Instant::now);
                        if depuis.elapsed() < ATTENTE_EQUIPEMENT {
                            assets.equipement_distant.a_demander.extend(inconnues);
                            pending.0.push_back(ObjectUpdate::Create { guid, object_type, position, fields });
                            continue;
                        }
                    }
                    assets.equipement_distant.attente.remove(&guid);
                }
                // TSK-908 : le modele se prepare hors du thread principal ; le `Create` repasse en fin
                // de file tant qu'il est en vol (au plus `ATTENTE_PRECHAUFFE`), comme pour l'equipement.
                if let Some(m2) = assets.m2_cache.as_deref() {
                    let cles = cles_du_visuel(object_type, &fields, &name_cache, m2);
                    if !cles.is_empty() {
                        if let Some(mpq) = m2.mpq_set.clone() {
                            assets.prechauffe.lancer(&mpq, cles.iter(), Some(m2), assets.wmo_cache.as_deref());
                        }
                        if cles.iter().any(|c| assets.prechauffe.en_vol(c)) {
                            let depuis = *assets.attentes_prechauffe.0.entry(guid).or_insert_with(quest3d_plateforme::time::Instant::now);
                            if depuis.elapsed() < ATTENTE_PRECHAUFFE {
                                pending.0.push_back(ObjectUpdate::Create { guid, object_type, position, fields });
                                continue;
                            }
                        }
                        assets.attentes_prechauffe.0.remove(&guid);
                    }
                }
                // TSK-1061 : cout d'une creation par type (pics de 300 a 600 ms mesures sur le PC).
                let debut_visuel = quest3d_plateforme::time::Instant::now();
                let visuel = {
                    let _c = crate::profil_systemes::Chrono::demarrer_nomme("creer:", &format!("{object_type:?}"));
                    entity_visual(
                        object_type,
                        &fields,
                        &name_cache,
                        assets.m2_cache.as_deref_mut(),
                        assets.wmo_cache.as_deref_mut(),
                        &mut assets.meshes,
                        &mut assets.materials,
                        &mut assets.images,
                    )
                };
                let duree_visuel = debut_visuel.elapsed();
                if duree_visuel.as_millis() >= 20 {
                    warn!(
                        "[creation-lente] 0x{guid:X} {object_type:?} entry={:?} display={:?} : {} ms",
                        fields.entry,
                        fields.display_id,
                        duree_visuel.as_millis()
                    );
                }
                let Some(visual) = visuel
                else {
                    // Types sans représentation utile pour l'instant (item,
                    // corpse, dynamic object...) -- pas assez pertinent à
                    // afficher en placeholder, cf. TSK-079.
                    continue;
                };
                let translation = to_scene(pos.x, pos.y, pos.z, origin.x, origin.y);
                // TSK-308 : `pos.orientation` (angle serveur, direction (cos o,
                // sin o) en coordonnées monde) n'était jusqu'ici jamais
                // appliqué au spawn -- l'entité restait en rotation identité
                // (`Transform::from_translation` seul), ce qui faisait
                // apparaître *tous* les PNJ immobiles tournés dans une
                // direction fixe arbitraire (dos au joueur) au lieu de leur
                // orientation réelle. Même formule que
                // `interpolate_remote_movement_system` (delta de mouvement ->
                // yaw + `M2_YAW_OFF`), simplifiée : pour un vecteur monde
                // (dx,dy), `to_scene` donne delta.x=-dy, delta.z=-dx, donc
                // `(-delta.x).atan2(-delta.z) == atan2(dy,dx)` == l'angle
                // `orientation` du serveur directement.
                // Portails de mage (type 22) et rituels (type 18) : un quad dont la normale est l'axe du modele,
                // vu de profil avec le decalage des creatures (mesure TSK-828, captures portail-vue).
                let decalage_lacet = if object_type == ObjectType::GameObject
                    && matches!(fields.gameobject_type, Some(18 | 22))
                { 0.0 } else { M2_YAW_OFF };
                let spawn_rotation = Quat::from_rotation_y(pos.orientation + decalage_lacet);
                let entity = match visual {
                    // TSK-258/TSK-286/TSK-290/TSK-353 : Modèle M2 natif animé (SkinnedMesh multi-parties + joints + RemoteAnimations)
                    EntityVisual::AnimatedM2 { loaded, joints, m2_model, m2_raw, m2_display_id } => {
                        // TSK-730 : instants de pas du modele (evenements `$FSD`) et de
                        // quoi retrouver son `CreatureFootstepID`.
                        let modele_de_pas = crate::footsteps::ModeleDePas {
                            instants: quest3d_formats::m2::instants_de_pas(&m2_raw),
                            source: if m2_display_id != 0 {
                                crate::footsteps::SourceDePas::Affichage(m2_display_id)
                            } else {
                                crate::footsteps::SourceDePas::Chemin(crate::m2_loader::character_m2_path(
                                    fields.race.unwrap_or(1),
                                    fields.gender.unwrap_or(0),
                                ))
                            },
                        };
                        // TSK-1061 : un graphe d'animation par modele d'affichage, partage par ses
                        // instances (chacune garde son `AnimationPlayer`) ; il etait reconstruit a
                        // chaque creature (21 etats, tous les os).
                        let cle_graphe = if m2_display_id != 0 {
                            format!("d{m2_display_id}")
                        } else {
                            format!("c{}-{}", fields.race.unwrap_or(1), fields.gender.unwrap_or(0))
                        };
                        let (graph_handle, nodes_vec) = match assets.graphes_partages.0.get(&cle_graphe) {
                            Some(g) => g.clone(),
                            None => {
                                let g = crate::m2_anim_loader::build_avatar_animation_graph(
                                    &m2_model,
                                    &m2_raw,
                                    &joints,
                                    &mut assets.animation_clips,
                                    &mut assets.animation_graphs,
                                );
                                assets.graphes_partages.0.insert(cle_graphe, g.clone());
                                g
                            }
                        };

                        let mut entity_cmds = commands.spawn((
                            Transform::from_translation(translation).with_rotation(spawn_rotation),
                            Visibility::default(),
                            RemoteEntity { guid, base_color: Color::WHITE, name_key },
                            NameplateStats::from(&fields),
                        ));
                        if let Some(col) = loaded.collider {
                            entity_cmds.insert((avian3d::prelude::RigidBody::Static, col));
                        }

                        if let Some(palier) = fields.anim_tier.filter(|p| *p != 0) {
                            info!("[palier] guid=0x{guid:X} entree {:?} : palier d'animation {palier}", fields.entry);
                        }
                        entity_cmds.insert(PalierAnimation(fields.anim_tier.unwrap_or(0)));
                        entity_cmds.insert(RemoteAnimations {
                            graph: graph_handle,
                            nodes: nodes_vec,
                            player_entities: Vec::new(),
                            current: AvatarAnimState::Idle,
                            action_timer: None,
                            en_pause: false,
                        });
                        entity_cmds.insert(modele_de_pas);

                        let root_entity = entity_cmds.id();

                        if loaded.parts.is_empty() {
                            let has_skin = assets.meshes.get(&loaded.mesh).is_some_and(|m| m.attribute(Mesh::ATTRIBUTE_JOINT_INDEX).is_some());
                            let has_vertices = assets.meshes.get(&loaded.mesh).is_some_and(|m| m.count_vertices() > 0);
                            if has_vertices {
                                let mesh_entity = commands
                                    .spawn((
                                        Mesh3d(loaded.mesh),
                                        MeshMaterial3d(loaded.material),
                                        Transform::from_rotation(zup_rotation()),
                                    ))
                                    .id();
                                commands.entity(root_entity).add_child(mesh_entity);
                                if has_skin {
                                    crate::m2_anim_loader::build_m2_skeleton_with_attachments(
                                        &mut commands,
                                        root_entity,
                                        &[mesh_entity],
                                        &joints,
                                        &m2_model.attachments,
                                        &m2_model.bones,
                                        &mut assets.inverse_bindposes,
                                    );
                                }
                            }
                        } else {
                            let mut part_entities = Vec::with_capacity(loaded.parts.len());
                            let mut skinned_part_entities = Vec::with_capacity(loaded.parts.len());
                            for (part_mesh, part_material) in &loaded.parts {
                                let has_skin = assets.meshes.get(part_mesh).is_some_and(|m| m.attribute(Mesh::ATTRIBUTE_JOINT_INDEX).is_some());
                                let has_vertices = assets.meshes.get(part_mesh).is_some_and(|m| m.count_vertices() > 0);
                                if has_vertices {
                                    let part_entity = commands
                                        .spawn((
                                            Mesh3d(part_mesh.clone()),
                                            MeshMaterial3d(part_material.clone()),
                                            Transform::from_rotation(zup_rotation()),
                                        ))
                                        .id();
                                    commands.entity(root_entity).add_child(part_entity);
                                    part_entities.push(part_entity);
                                    if has_skin {
                                        skinned_part_entities.push(part_entity);
                                    }
                                }
                            }
                            if !skinned_part_entities.is_empty() {
                                crate::m2_anim_loader::build_m2_skeleton_with_attachments(
                                    &mut commands,
                                    root_entity,
                                    &skinned_part_entities,
                                    &joints,
                                    &m2_model.attachments,
                                    &m2_model.bones,
                                    &mut assets.inverse_bindposes,
                                );
                            }
                        }
                        root_entity
                    }
                    // TSK-989 : objet de jeu anime (squelette + graphe des sequences d'etat).
                    EntityVisual::GameobjectAnime { loaded, joints, m2_model, m2_raw } => {
                        let (graph, noeuds, _) = crate::m2_anim_loader::build_animation_graph(
                            &m2_model,
                            &m2_raw,
                            &joints,
                            &mut assets.animation_clips,
                            &mut assets.animation_graphs,
                            &crate::gameobjects_animes::sequences_du_graphe(),
                        );
                        let durees = m2_model.animations.iter().map(|a| (a.id, a.duration as f32 / 1000.0)).collect();
                        let mut entity_cmds = commands.spawn((
                            Transform::from_translation(translation).with_rotation(spawn_rotation),
                            Visibility::default(),
                            RemoteEntity { guid, base_color: Color::WHITE, name_key },
                            NameplateStats::from(&fields),
                            crate::gameobjects_animes::SequencesDeGameobject { graph, noeuds, durees, joueurs: Vec::new(), tenue: None, transition: None },
                        ));
                        if let Some(col) = loaded.collider {
                            entity_cmds.insert((avian3d::prelude::RigidBody::Static, col));
                        }
                        let root_entity = entity_cmds.id();
                        let maillages: Vec<(Handle<Mesh>, Handle<StandardMaterial>)> =
                            if loaded.parts.is_empty() { vec![(loaded.mesh.clone(), loaded.material.clone())] } else { loaded.parts.clone() };
                        let mut avec_os = Vec::new();
                        for (maillage, materiau) in maillages {
                            let Some(m) = assets.meshes.get(&maillage) else { continue };
                            if m.count_vertices() == 0 {
                                continue;
                            }
                            // Le maillage squelette (pas la variante statique) : le squelette le pilote.
                            let a_des_os = m.attribute(Mesh::ATTRIBUTE_JOINT_INDEX).is_some();
                            let enfant = commands
                                .spawn((Mesh3d(maillage.clone()), MeshMaterial3d(materiau), Transform::from_rotation(zup_rotation())))
                                .id();
                            commands.entity(root_entity).add_child(enfant);
                            if a_des_os {
                                avec_os.push(enfant);
                            }
                        }
                        if !avec_os.is_empty() {
                            crate::m2_anim_loader::build_m2_skeleton_multi(&mut commands, root_entity, &avec_os, &joints, &mut assets.inverse_bindposes);
                        }
                        root_entity
                    }
                    // TSK-247/TSK-349 : Modèle M2 natif instancié depuis les archives MPQ
                    EntityVisual::NativeM2 { loaded } => {
                        let mut entity_cmds = commands.spawn((
                            Transform::from_translation(translation).with_rotation(spawn_rotation),
                            Visibility::default(),
                            RemoteEntity { guid, base_color: Color::WHITE, name_key },
                            NameplateStats::from(&fields),
                        ));
                        if let Some(col) = loaded.collider {
                            entity_cmds.insert((avian3d::prelude::RigidBody::Static, col));
                        }
                        let root_entity = entity_cmds.id();

                        let mesh_for_display = if let Some(ref mut cache) = assets.m2_cache {
                            cache.static_variant_of(&loaded.mesh, &mut assets.meshes)
                        } else if let Some(m) = assets.meshes.get(&loaded.mesh) {
                            if m.attribute(Mesh::ATTRIBUTE_JOINT_INDEX).is_some() {
                                let mut s = m.clone();
                                s.remove_attribute(Mesh::ATTRIBUTE_JOINT_INDEX);
                                s.remove_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT);
                                assets.meshes.add(s)
                            } else {
                                loaded.mesh.clone()
                            }
                        } else {
                            loaded.mesh.clone()
                        };

                        if loaded.parts.is_empty() {
                            let has_vertices = assets.meshes.get(&mesh_for_display).is_some_and(|m| m.count_vertices() > 0);
                            if object_type == ObjectType::GameObject {
                                info!("GameObject guid=0x{guid:X} : modele natif sans partie, maillage entier ({} sommets), rotation={:?}", assets.meshes.get(&mesh_for_display).map_or(0, |m| m.count_vertices()), spawn_rotation);
                            }
                            if has_vertices {
                                let mesh_entity = commands
                                    .spawn((
                                        Mesh3d(mesh_for_display),
                                        MeshMaterial3d(loaded.material.clone()),
                                        Transform::from_rotation(zup_rotation()),
                                    ))
                                    .id();
                                commands.entity(root_entity).add_child(mesh_entity);
                            }
                        } else {
                            for (part_mesh, part_material) in &loaded.parts {
                                let part_display = if let Some(ref mut cache) = assets.m2_cache {
                                    cache.static_variant_of(part_mesh, &mut assets.meshes)
                                } else if let Some(m) = assets.meshes.get(part_mesh) {
                                    if m.attribute(Mesh::ATTRIBUTE_JOINT_INDEX).is_some() {
                                        let mut s = m.clone();
                                        s.remove_attribute(Mesh::ATTRIBUTE_JOINT_INDEX);
                                        s.remove_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT);
                                        assets.meshes.add(s)
                                    } else {
                                        part_mesh.clone()
                                    }
                                } else {
                                    part_mesh.clone()
                                };
                                let has_vertices = assets.meshes.get(&part_display).is_some_and(|m| m.count_vertices() > 0);
                                if has_vertices {
                                    let part_entity = commands
                                        .spawn((
                                            Mesh3d(part_display),
                                            MeshMaterial3d(part_material.clone()),
                                            Transform::from_rotation(zup_rotation()),
                                        ))
                                        .id();
                                    commands.entity(root_entity).add_child(part_entity);
                                }
                            }
                        }

                        root_entity
                    }
                    // TSK-756 C03 : WMO de transport. Racine tournee comme les autres entites
                    // (lacet serveur + `M2_YAW_OFF`, meme decalage que `placement_rotation` pour
                    // un WMO place), groupes sous un noeud `zup_rotation` comme les parties M2.
                    // TSK-1186 : avec les collisions de ses groupes, comme un WMO pose (on traversait le
                    // navire de Rut'theran pour tomber a l'eau). Etre porte par un transport en marche
                    // reste TSK-819.
                    EntityVisual::Wmo { model } => {
                        let root_entity = commands
                            .spawn((
                                Transform::from_translation(translation).with_rotation(spawn_rotation),
                                Visibility::default(),
                                RemoteEntity { guid, base_color: Color::WHITE, name_key },
                                NameplateStats::from(&fields),
                            ))
                            .id();
                        let corps = commands
                            .spawn((Transform::from_rotation(zup_rotation()), Visibility::default()))
                            .id();
                        commands.entity(root_entity).add_child(corps);
                        crate::wmo_loader::attacher_groupes_wmo(
                            &mut commands,
                            &model,
                            corps,
                            &bevy::camera::visibility::RenderLayers::default(),
                            true,
                            0,
                        );
                        root_entity
                    }
                    EntityVisual::Placeholder { mesh, material, base_color } => commands
                        .spawn((
                            Mesh3d(mesh),
                            MeshMaterial3d(material),
                            Transform::from_translation(translation).with_rotation(spawn_rotation),
                            RemoteEntity { guid, base_color, name_key },
                            NameplateStats::from(&fields),
                        ))
                        .id(),
                };
                tracked.0.insert(guid, entity);
                if object_type == ObjectType::Player {
                    assets.equipement_distant.creations.insert(guid, fields.clone());
                }
                // TSK-989 : etat et drapeaux de l'objet de jeu ; les batiments gardent leur bloc
                // de creation pour changer de modele.
                if object_type == ObjectType::GameObject {
                    let genre = fields.gameobject_type.unwrap_or(0);
                    commands.entity(entity).insert(crate::gameobjects_animes::EtatDeGameobject {
                        etat: fields.gameobject_state.unwrap_or(crate::gameobjects_animes::ETAT_PRET),
                        drapeaux: fields.gameobject_flags.unwrap_or(0),
                        genre,
                        initial: true,
                    });
                    if genre == crate::gameobjects_animes::TYPE_BATIMENT_DESTRUCTIBLE {
                        assets.batiments.0.insert(guid, (position, fields.clone()));
                    }
                }
            }
            ObjectUpdate::TransportProgress { guid, progress_ms, position } => {
                crate::smsg_log::log_smsg(&format!("TRANSPORT guid=0x{guid:X} progression={progress_ms} ms pos={position:?}"));
                if let (Some(entity), Some(p)) = (tracked.0.get(&guid), position) {
                    if let Ok(mut cmd) = commands.get_entity(*entity) {
                        cmd.insert(crate::transports::ProgressionTransport {
                            ms: progress_ms,
                            recu: quest3d_plateforme::time::Instant::now(),
                            depart: Vec3::new(p.x, p.y, p.z),
                            orientation: p.orientation,
                        });
                    }
                }
            }
            ObjectUpdate::Movement { guid, position } => {
                crate::smsg_log::log_smsg(&format!("MOVEMENT guid=0x{guid:X} pos=({:.1},{:.1},{:.1})", position.x, position.y, position.z));
                if let Some(entity) = tracked.0.get(&guid) {
                    if let Ok(transform) = transforms.get(*entity) {
                        let from = transform.translation;
                        // TSK-819 : sur un transport, le monde se recompose depuis la pose locale (comme WoWee).
                        let monde = position
                            .transport
                            .and_then(|a| assets.poses_transport.as_ref().and_then(|p| p.position_monde(&a)))
                            .unwrap_or(Vec3::new(position.x, position.y, position.z));
                        let target = to_scene(monde.x, monde.y, monde.z, origin.x, origin.y);
                        if let Ok(mut cmd) = commands.get_entity(*entity) {
                            cmd.insert(MovementInterpolation::new(
                                from,
                                VecDeque::from([(target, REMOTE_MOVEMENT_SMOOTH_SECS)]),
                            ));
                        }
                    }
                }
            }
            ObjectUpdate::SplineSurTransport { guid, transport, points, duration_ms } => {
                crate::smsg_log::log_smsg(&format!("SPLINE_TRANSPORT guid=0x{guid:X} transport=0x{transport:X} points={} duration_ms={duration_ms}", points.len()));
                // TSK-941 : le joueur lui-meme, passager d'un vehicule : l'avatar suivra le vehicule.
                if Some(guid) == local_player_guid {
                    if let Some(p) = points.last() {
                        assets.avatar_vehicule.0 = Some((transport, Vec3::new(p.x, p.y, p.z), 0.0));
                    }
                    continue;
                }
                // Points locaux -> monde d'apres la pose courante du transport. Transport inconnu : on ne bouge
                // pas le passager (un point local pris pour un point monde le jetterait a l'origine).
                let Some(poses) = assets.poses_transport.as_ref() else { continue };
                let monde: Option<Vec<SplinePoint>> = points
                    .iter()
                    .map(|p| {
                        let a = quest3d_net::world::update_object::Ancrage { guid: transport, x: p.x, y: p.y, z: p.z, orientation: 0.0 };
                        poses.position_monde(&a).map(|w| SplinePoint { x: w.x, y: w.y, z: w.z })
                    })
                    .collect();
                if let (Some(entity), Some(monde)) = (tracked.0.get(&guid), monde) {
                    if let Ok(transform) = transforms.get(*entity) {
                        let from = transform.translation;
                        if let Ok(mut cmd) = commands.get_entity(*entity) {
                            cmd.insert(spline_to_interpolation(from, &monde, duration_ms, &origin));
                        }
                    }
                }
            }
            ObjectUpdate::Spline { guid, points, duration_ms } => {
                crate::smsg_log::log_smsg(&format!("SPLINE guid=0x{guid:X} points={} duration_ms={duration_ms}", points.len()));
                // TSK-941 / TSK-944 : le joueur lui-meme (vol en taxi, descente d'un vehicule, charge) :
                // l'avatar parcourt la trajectoire (`trajectoire_imposee`).
                if Some(guid) == local_player_guid {
                    assets.avatar_vehicule.0 = None;
                    let scene: Vec<Vec3> = points.iter().map(|p| to_scene(p.x, p.y, p.z, origin.x, origin.y)).collect();
                    if !scene.is_empty() {
                        assets.trajectoire.poser(scene, duration_ms);
                    }
                    continue;
                }
                if let Some(entity) = tracked.0.get(&guid) {
                    if let Ok(transform) = transforms.get(*entity) {
                        let from = transform.translation;
                        if let Ok(mut cmd) = commands.get_entity(*entity) {
                            cmd.insert(spline_to_interpolation(from, &points, duration_ms, &origin));
                        }
                    }
                }
            }
            ObjectUpdate::Values { guid, fields } => {
                // TSK-1351 : changement de palier d'animation (decollage, atterrissage).
                if let (Some(palier), Some(entity)) = (fields.anim_tier, tracked.0.get(&guid)) {
                    if let Ok(mut cmd) = commands.get_entity(*entity) {
                        cmd.insert(PalierAnimation(palier));
                    }
                }
                // TSK-989 : etat et drapeaux d'un objet de jeu (portes, coffres, batiments).
                if fields.gameobject_state.is_some() || fields.gameobject_flags.is_some() {
                    assets.etats_de_gameobjects.0.push((guid, fields.gameobject_state, fields.gameobject_flags));
                }
                // TSK-082 volet 1 : le display id n'est pas ré-appliqué
                // après le spawn initial (pas de swap de modèle à chaud,
                // hors scope). TSK-156 : vie/niveau/ressource, en
                // revanche, sont tenus à jour (`NameplateStats`) --
                // c'est justement ce que les nameplates doivent suivre.
                if fields.health.is_some() || fields.display_id.is_some() {
                    debug!("update fields guid=0x{guid:X} -- {fields:?}");
                    crate::smsg_log::log_smsg(&format!("VALUES guid=0x{guid:X} -- {fields:?}"));
                }
                if Some(guid) == local_player_guid {
                    // TSK-729 : gabarit de faction du joueur local.
                    if let Some(f) = fields.faction_template {
                        crate::faction_templates::poser_modele_joueur(f);
                    }
                    let old_xp = player_stats.xp;
                    let old_level = player_stats.level;
                    player_stats.merge(&fields);
                    for change in quest_log.merge(&fields) {
                        match change {
                            QuestLogChange::Added { quest_id } => {
                                let title = quest_titles
                                    .0
                                    .get(&quest_id)
                                    .map(|t| t.title.as_str())
                                    .unwrap_or("");
                                let name = if title.is_empty() {
                                    format!("Quête #{quest_id}")
                                } else {
                                    title.to_string()
                                };
                                combat_log.push(format!("📜 Quête acceptée : {name}"), CombatLogKind::Info);
                            }
                            QuestLogChange::ObjectiveUpdated { quest_id, .. } => {
                                let title = quest_titles
                                    .0
                                    .get(&quest_id)
                                    .map(|t| t.title.as_str())
                                    .unwrap_or("");
                                let name = if title.is_empty() {
                                    format!("Quête #{quest_id}")
                                } else {
                                    title.to_string()
                                };
                                combat_log.push(format!("📜 Objectif mis à jour : {name}"), CombatLogKind::Info);
                            }
                            QuestLogChange::Completed { quest_id } => {
                                let title = quest_titles
                                    .0
                                    .get(&quest_id)
                                    .map(|t| t.title.as_str())
                                    .unwrap_or("");
                                let name = if title.is_empty() {
                                    format!("Quête #{quest_id}")
                                } else {
                                    title.to_string()
                                };
                                combat_log.push(format!("✨ Quête terminée : {name} !"), CombatLogKind::SpellCast);
                                sound_events.write(crate::sound_system::SoundEvent::QuestComplete);
                            }
                        }
                    }
                    for (skill_name, new_val) in player_skills.merge(&fields) {
                        combat_log.push(
                            format!("✨ Votre compétence en {skill_name} passe à {new_val} !"),
                            CombatLogKind::Info,
                        );
                    }
                    // TSK-197 / TSK-207 : liaison des visible_item_entries aux GUIDs équipés
                    for (slot, entry_opt) in fields.visible_item_entries.iter().enumerate() {
                        if let Some(entry) = entry_opt {
                            if *entry > 0 {
                                player_stats.visible_item_entries[slot] = Some(*entry);
                                if let Some(item_guid) = fields.equipped_items[slot].or(player_stats.equipped_items[slot]) {
                                    name_cache.item_guid_to_entry.insert(item_guid, *entry);
                                    name_cache.item_guid_to_entry.insert(item_guid & 0xFFFF_FFFF, *entry);
                                }
                            }
                        }
                    }

                    if let (Some(old), Some(new)) = (old_xp, player_stats.xp) {
                        if new > old {
                            let gain = new - old;
                            combat_log.push(format!("✨ Vous gagnez {gain} points d'expérience !"), CombatLogKind::SpellCast);
                        }
                    }
                    if let (Some(old), Some(new)) = (old_level, player_stats.level) {
                        if new > old {
                            combat_log.push(format!("🎉 Félicitations ! Vous passez niveau {new} !"), CombatLogKind::SpellCast);
                            // TSK-730 : le son de niveau du client (`LEVELUPSOUND`).
                            sound_events.write(crate::sound_system::SoundEvent::LevelUp);
                        }
                    }
                } else if let Some(entity) = tracked.0.get(&guid) {
                    if let Ok(mut stats) = nameplate_stats.get_mut(*entity) {
                        let etait_morte = stats.is_dead;
                        let armure_avant = stats.objets_visibles;
                        stats.merge(&fields);
                        // TSK-1429 : un joueur distant qui change d'armure est recree (sous-maillages, atlas).
                        if armure_du_corps_changee(&armure_avant, &stats.objets_visibles) {
                            if let (Some(creation), Ok(t)) = (assets.equipement_distant.creations.get(&guid), transforms.get(*entity)) {
                                let fields = creation_a_jour(creation, &stats);
                                let position = Some(position_de_la_scene(t, origin.x, origin.y));
                                info!("TSK-1429: joueur distant 0x{guid:X} change d'armure, recree ({:?})", stats.objets_visibles);
                                pending.0.push_back(ObjectUpdate::Create { guid, object_type: ObjectType::Player, position, fields });
                            }
                        }
                        // TSK-937 : `UNIT_DIED` au journal de combat (DBM y lit la fin d'un boss).
                        if stats.is_dead && !etait_morte {
                            assets.combat_pending.0.push_back(CombatEvent::UniteMorte { guid });
                            if let Some(&d) = assets.apparences.guids.get(&guid) {
                                sound_events.write(crate::sound_system::SoundEvent::Voix { display_id: d, voix: crate::ambiance_sonore::VoixDeCreature::Mort });
                            }
                        }
                    }
                } else {
                    // Item ou entité non suivie (ex. objet d'inventaire ou conteneur mis à jour)
                    if let Some(entry) = fields.entry {
                        name_cache.item_guid_to_entry.insert(guid, entry);
                        name_cache.item_guid_to_entry.insert(guid & 0xFFFF_FFFF, entry);
                    }
                    if let Some(count) = fields.stack_count {
                        name_cache.item_guid_to_count.insert(guid, count);
                        name_cache.item_guid_to_count.insert(guid & 0xFFFF_FFFF, count);
                    }
                    // TSK-632 : la durabilite courante n'existe que sur
                    // l'exemplaire. Un objet qui n'en a pas (un anneau)
                    // n'envoie pas le champ, et rien ne s'inscrit ici.
                    if let Some(durabilite) = fields.durability {
                        let paire = (durabilite, fields.max_durability);
                        name_cache.item_guid_to_durability.insert(guid, paire);
                        name_cache.item_guid_to_durability.insert(guid & 0xFFFF_FFFF, paire);
                    }
                    if let Some(num_slots) = fields.container_num_slots {
                        name_cache.container_num_slots.insert(guid, num_slots);
                        name_cache.container_num_slots.insert(guid & 0xFFFF_FFFF, num_slots);
                    }
                    if fields.container_slots.iter().any(|s| s.is_some()) {
                        let num_slots = fields
                            .container_num_slots
                            .or_else(|| name_cache.container_num_slots.get(&guid).copied())
                            .or_else(|| name_cache.container_num_slots.get(&(guid & 0xFFFF_FFFF)).copied())
                            .unwrap_or(36) as usize;
                        let mut slots_vec = name_cache
                            .container_slots
                            .get(&guid)
                            .or_else(|| name_cache.container_slots.get(&(guid & 0xFFFF_FFFF)))
                            .cloned()
                            .unwrap_or_else(|| vec![None; num_slots]);
                        if slots_vec.len() < num_slots {
                            slots_vec.resize(num_slots, None);
                        }
                        for (idx, slot_opt) in fields.container_slots.iter().enumerate() {
                            if let Some(val) = *slot_opt {
                                if idx >= slots_vec.len() {
                                    slots_vec.resize(idx + 1, None);
                                }
                                slots_vec[idx] = if val != 0 { Some(val) } else { None };
                            }
                        }
                        name_cache.container_slots.insert(guid, slots_vec.clone());
                        name_cache.container_slots.insert(guid & 0xFFFF_FFFF, slots_vec);
                    }
                }
            }
            ObjectUpdate::OutOfRange(guids) => {
                crate::smsg_log::log_smsg(&format!("OUT_OF_RANGE guids={guids:?}"));
                for guid in guids {
                    assets.equipement_distant.creations.remove(&guid);
                    if let Some(entity) = tracked.0.remove(&guid) {
                        commands.entity(entity).try_despawn();
                    }
                }
            }
        }
    }
    reportees.remettre(&mut pending.0);
}

/// TSK-767 : mises a jour mises de cote pendant une trame (voir `apply_object_updates_system`).
#[derive(Default)]
struct Reportees {
    bloques: std::collections::HashSet<u64>,
    file: Vec<ObjectUpdate>,
}

impl Reportees {
    fn guids(u: &ObjectUpdate) -> &[u64] {
        match u {
            ObjectUpdate::Create { guid, .. }
            | ObjectUpdate::Movement { guid, .. }
            | ObjectUpdate::Values { guid, .. }
            | ObjectUpdate::Spline { guid, .. }
            | ObjectUpdate::SplineSurTransport { guid, .. }
            | ObjectUpdate::TransportProgress { guid, .. } => std::slice::from_ref(guid),
            ObjectUpdate::OutOfRange(g) => g,
        }
    }

    /// `Some` : a traiter maintenant ; `None` : mise de cote (creation quand `plein`, ou entite en attente).
    fn filtrer(&mut self, u: ObjectUpdate, plein: bool) -> Option<ObjectUpdate> {
        let bloque = Self::guids(&u).iter().any(|g| self.bloques.contains(g));
        if bloque || (plein && matches!(u, ObjectUpdate::Create { .. })) {
            self.bloques.extend(Self::guids(&u).iter().copied());
            self.file.push(u);
            return None;
        }
        Some(u)
    }

    /// Remet en tete de file, dans leur ordre, les mises a jour mises de cote.
    fn remettre(self, file: &mut VecDeque<ObjectUpdate>) {
        for u in self.file.into_iter().rev() {
            file.push_front(u);
        }
    }
}

/// Construit le `MovementInterpolation` d'une trajectoire de spline
/// (TSK-088) : convertit chaque point serveur en espace scène, puis
/// répartit la durée totale du paquet proportionnellement à la longueur de
/// chaque segment (approxime le rythme réel de la spline -- le protocole ne
/// donne qu'une durée globale, pas par segment). Un seul point (cas `Stop`,
/// `duration_ms == 0`) donne un segment de durée quasi nulle -- recale
/// l'entité sans à-coup visible.
fn spline_to_interpolation(
    from: Vec3,
    points: &[SplinePoint],
    duration_ms: u32,
    origin: &WorldOrigin,
) -> MovementInterpolation {
    let scene_points: Vec<Vec3> =
        points.iter().map(|p| to_scene(p.x, p.y, p.z, origin.x, origin.y)).collect();

    let mut lengths = Vec::with_capacity(scene_points.len());
    let mut prev = from;
    let mut total_len = 0.0f32;
    for p in &scene_points {
        let len = prev.distance(*p).max(0.001);
        lengths.push(len);
        total_len += len;
        prev = *p;
    }

    let total_duration = (duration_ms as f32 / 1000.0).max(0.001);
    let mut queue = VecDeque::with_capacity(scene_points.len());
    for (p, len) in scene_points.iter().zip(lengths.iter()) {
        queue.push_back((*p, total_duration * (len / total_len)));
    }

    MovementInterpolation::new(from, queue)
}

/// Mesh/matériau placeholder selon le type d'objet -- pas de vrai modèle M2
/// à ce stade (hors scope, cf. TSK-079), juste de quoi voir où sont les
/// entités. `None` pour les types pas assez utiles à distinguer visuellement
/// pour l'instant (items, corpses, dynamic objects...).
fn placeholder_mesh(
    object_type: ObjectType,
    fields: &UpdateFields,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) -> Option<(Handle<Mesh>, Handle<StandardMaterial>, Color)> {
    // TSK-082 volet 1 : assombrit la teinte de base selon le ratio de vie
    // (quand connu à la création -- juste une confirmation visuelle que
    // les update fields sont bien parsés, pas un vrai indicateur de santé
    // qui suivrait les mises à jour ultérieures).
    let health_ratio = match (fields.health, fields.max_health) {
        (Some(h), Some(m)) if m > 0 => (h as f32 / m as f32).clamp(0.0, 1.0),
        _ => 1.0,
    };
    let shade = |c: Color| {
        let srgba = c.to_srgba();
        let k = 0.35 + 0.65 * health_ratio;
        Color::srgb(srgba.red * k, srgba.green * k, srgba.blue * k)
    };
    match object_type {
        ObjectType::Player => {
            let color = shade(Color::srgb(0.2, 0.4, 1.0));
            Some((meshes.add(Capsule3d::new(0.4, 1.4)), materials.add(color), color))
        }
        ObjectType::Unit => {
            let color = shade(Color::srgb(1.0, 0.2, 0.2));
            Some((meshes.add(Capsule3d::new(0.4, 1.4)), materials.add(color), color))
        }
        ObjectType::GameObject => {
            let color = Color::srgb(1.0, 0.85, 0.2);
            Some((meshes.add(Cuboid::new(0.6, 0.6, 0.6)), materials.add(color), color))
        }
        ObjectType::Object
        | ObjectType::Item
        | ObjectType::Container
        | ObjectType::DynamicObject
        | ObjectType::Corpse
        | ObjectType::Unknown(_) => None,
    }
}

/// Couleur de flash appliquée pendant qu'une entité suivie est en auto-attack
/// (attaquant ou victime) -- juste un indice visuel simple, cf. TSK-082
/// volet 2 (pas de vrai système de combat/dégâts affichés).
const COMBAT_FLASH_COLOR: Color = Color::srgb(1.0, 0.35, 0.0);

/// Couleur de teinte appliquée à un lanceur pendant l'incantation
/// (TSK-104, entre SMSG_SPELL_START et SMSG_SPELL_GO) -- distincte du flash
/// de mêlée pour rester lisible si les deux se chevauchent.
const CASTING_TINT_COLOR: Color = Color::srgb(0.2, 0.6, 1.0);

/// TSK-186 : demande la résolution des noms encore absents du cache, pour que
/// le journal de combat cite des noms et non des GUID.
///
/// TSK-568 : extrait du bras `CombatEvent::Damage`, les dégâts de sort ayant
/// exactement le même besoin.
fn request_unknown_names(
    guids: [u64; 2],
    world_conn: &crate::net_shared::WorldConnection,
    names: &NameCache,
    local_guid: u64,
) {
    let Ok(guard) = world_conn.handle.lock() else { return };
    let Some(handle) = guard.as_ref() else { return };
    for guid in guids {
        let high = (guid >> 48) & 0xFFFF;
        if high == 0xF130 || high == 0xF150 || high == 0xF110 {
            let entry = ((guid >> 24) & 0x00FFFFFF) as u32;
            if !names.creatures.contains_key(&entry) {
                let _ = handle.commands_tx.send(WorldCommand::QueryCreatureName { entry, guid });
            }
        } else if high == 0x0000 && guid != 0 && guid != local_guid
            && !names.players.contains_key(&guid) {
                let _ = handle.commands_tx.send(WorldCommand::QueryPlayerName(guid));
            }
    }
}

/// Nom lisible d'une entité suivie pour le journal de combat -- résolu via
/// `NameCache` quand disponible (TSK-082 suite / TSK-186), replié sur le template
/// d'entrée ("Créature #<entry>") ou GUID hexadécimal.
fn display_name(
    guid: u64,
    tracked: &TrackedEntities,
    query: &Query<(&RemoteEntity, &MeshMaterial3d<StandardMaterial>)>,
    names: &NameCache,
) -> String {
    // 0. TSK-992 : un familier porte son propre nom.
    if let Some(nom) = names.familiers.get(&guid) {
        return nom.clone();
    }
    // 1. Recherche via l'entité suivie et sa clé de nom
    if let Some(entity) = tracked.0.get(&guid) {
        if let Ok((remote, _)) = query.get(*entity) {
            match remote.name_key {
                Some(NameKey::Player(player_guid)) => {
                    if let Some(name) = names.players.get(&player_guid) {
                        return name.clone();
                    }
                }
                Some(NameKey::Creature(entry)) => {
                    if let Some(name) = names.creatures.get(&entry) {
                        return name.clone();
                    }
                    return format!("Créature #{entry}");
                }
                Some(NameKey::Item(entry)) => {
                    if let Some(info) = names.items.get(&entry) {
                        return info.name.clone();
                    }
                    return format!("Objet #{entry}");
                }
                None => {}
            }
        }
    }

    // 2. Extraction directe de l'entry depuis le GUID WotLK (HighGUID 0xF130 / 0xF150 / 0xF110)
    let high = (guid >> 48) & 0xFFFF;
    if high == 0xF130 || high == 0xF150 || high == 0xF110 {
        let entry = ((guid >> 24) & 0x00FFFFFF) as u32;
        if let Some(name) = names.creatures.get(&entry) {
            return name.clone();
        }
        return format!("Créature #{entry}");
    }

    if let Some(name) = names.players.get(&guid) {
        return name.clone();
    }

    format!("0x{guid:X}")
}

/// Consomme les `CombatEvent` en attente (TSK-082 volet 2 + TSK-104) et
/// teinte les entités suivies concernées : orange tant qu'un ATTACKSTART
/// est actif (restaurée à sa couleur de base sur ATTACKSTOP), bleu pendant
/// une incantation (SPELL_START -> SPELL_GO). Les dégâts de mêlée et les
/// incantations alimentent aussi `CombatLog` (TSK-104, affiché par
/// `combat_log.rs`). Types sans matériau (gameobjects décoratifs sans
/// TSK-177 / TSK-252 / TSK-273 : Contexte de ressources pour le traitement des événements de combat
#[derive(bevy::ecs::system::SystemParam)]
pub struct CombatEventContext<'w, 's> {
    pub origin: Res<'w, WorldOrigin>,
    pub commands: Commands<'w, 's>,
    pub pending: ResMut<'w, PendingCombatEvents>,
    pub log: ResMut<'w, CombatLog>,
    /// TSK-675 : la meme chose que `log`, mais structuree pour le journal de
    /// combat du FrameXML.
    pub journal: ResMut<'w, crate::journal_de_combat::JournalDeCombatStructure>,
    /// TSK-547 : sorts du joueur arrives a terme (`SMSG_SPELL_GO`), pour
    /// enchainer les fabrications repetees.
    pub sorts_aboutis: ResMut<'w, crate::metiers::SortsAboutis>,
    /// TSK-547 : sorts du joueur refuses ou interrompus, pour arreter une fabrication repetee.
    pub sorts_echoues: ResMut<'w, crate::metiers::SortsEchoues>,
    pub names: Res<'w, NameCache>,
    pub tracked: Res<'w, TrackedEntities>,
    /// TSK-973 : incantations en cours des autres unites, pour les plaques de nom.
    pub incantations: ResMut<'w, IncantationsDesUnites>,
    pub local_guid: Res<'w, crate::net_shared::LocalPlayerGuid>,
    pub world_conn: Res<'w, WorldConnection>,
    pub materials: ResMut<'w, Assets<StandardMaterial>>,
    pub meshes: ResMut<'w, Assets<Mesh>>,
    pub fct: ResMut<'w, quest3d_vfx::FloatingTextManager>,
    pub avatar_anims: Option<ResMut<'w, crate::camera_follow::AvatarAnimations>>,
    /// TSK-453 / DEC-025 : catalogue GPU réel (TSK-449/450/451), source de
    /// vérité VFX préférée sur l'ancien `ParticleEffectKind` procédural.
    pub vfx_catalog: Res<'w, quest3d_vfx::SpellVfxCatalog>,
    pub hanabi_assets: Res<'w, quest3d_vfx::HanabiVfxAssets>,
    /// TSK-340 : câblage des sons de combat (incantation/impact/mêlée),
    /// jamais émis jusqu'ici malgré la lecture audio réelle de TSK-315.
    pub sound_events: MessageWriter<'w, crate::sound_system::SoundEvent>,
    /// TSK-502 (fix) : nécessaire pour annuler proprement la barre
    /// d'incantation locale sur `CombatEvent::CastFailed` (cf. audit VFX
    /// Éclat lunaire -- un sort refusé serveur laissait sinon la barre
    /// tourner jusqu'à son terme sans jamais rien produire).
    pub player_casting: Option<ResMut<'w, crate::spell_mechanics::PlayerCastingState>>,
    /// TSK-781 : recharges locales (lues dans `Spell.dbc`) lancees a la fin d'un sort du joueur.
    pub recharges: Option<ResMut<'w, crate::spell_mechanics::SpellCooldowns>>,
    pub recharges_du_client: Option<Res<'w, crate::spell_mechanics::RechargesDuClient>>,
    /// TSK-1188 : munitions des tirs a repetition a faire voler.
    pub tirs_de_munition: Option<ResMut<'w, crate::tirs_de_munition::TirsDeMunition>>,
    /// TSK-503 : durée réelle de canalisation (au lieu d'une constante locale) pour les
    /// zones au sol nées d'un sort canalisé, cf. `ActiveChannels::remaining_secs`.
    pub active_channels: Res<'w, crate::spell_mechanics::ActiveChannels>,
    /// Nom des sorts absents de la table locale (portails, etc.) : celui de `Spell.dbc`.
    pub icones: Option<Res<'w, crate::icon_cache::IconCache>>,
    /// Texte rouge central (UIErrorsFrame) : refus de sort du serveur.
    pub erreurs_ui: Option<ResMut<'w, crate::echecs_de_sort::ErreursUi>>,
    /// TSK-547 : de quoi nommer le composant, le lieu ou l'outil d'un refus.
    pub tables_metiers: Option<Res<'w, crate::metiers::TablesDesMetiers>>,
    pub stats: Res<'w, PlayerStats>,
    /// TSK-984 lot C : cible retiree par le serveur, visuels de sort demandes par lui, totems.
    pub cible: Option<ResMut<'w, crate::combat_target::CurrentTarget>>,
    pub sons_des_sorts: Option<Res<'w, crate::spell_sounds::SonsDesSorts>>,
    pub totems_du_serveur: Option<ResMut<'w, TotemsDuServeur>>,
    /// TSK-984 lot A : apparences des unites, pour leurs cris.
    pub apparences: Option<Res<'w, crate::ambiance_sonore::ApparencesDesUnites>>,
    /// TSK-984 suite : tir automatique du joueur.
    pub tir_auto: Option<ResMut<'w, crate::spell_mechanics::TirAutomatique>>,
    /// TSK-1183 : creations pas encore appliquees, pour viser une cible annoncee mais pas encore creee.
    pub creations_en_attente: Option<Res<'w, PendingObjectUpdates>>,
}

/// TSK-984 lot C : un totem annonce par `SMSG_TOTEM_CREATED`, nom et icone resolus pour la barre Lua.
#[derive(Debug, Clone)]
pub struct TotemServeur {
    pub guid: u64,
    pub spell_id: u32,
    pub nom: String,
    pub icone: String,
    pub pose: quest3d_plateforme::time::Instant,
    pub duree_ms: u32,
}

/// Les quatre emplacements de totems du joueur ; `a_annoncer` : emplacements (de 0) a passer a Lua.
#[derive(Resource, Default)]
pub struct TotemsDuServeur {
    pub emplacements: [Option<TotemServeur>; 4],
    pub a_annoncer: Vec<u8>,
}

/// TSK-973 : incantation en cours d'une unite distante : sort, debut et fin (secondes `Time::elapsed`).
#[derive(Resource, Default)]
pub struct IncantationsDesUnites(pub HashMap<u64, (u32, f64, f64)>);

/// TSK-177 -- applique les animations, FX et logs pour les événements de combat
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn apply_combat_events_system(
    mut ctx: CombatEventContext,
    mut remote_anims_q: Query<&mut RemoteAnimations>,
    query: Query<(&RemoteEntity, &MeshMaterial3d<StandardMaterial>)>,
    transforms: Query<&Transform>,
    avatar_tf_q: Query<(Entity, &Transform), With<crate::camera_follow::Avatar>>,
    mut remote_precasts: Local<HashMap<u64, (u32, Entity)>>,
    mut seen_releases: Local<VecDeque<(u64, u8, u32, u32)>>,
    mut cris_recents: Local<HashMap<u64, quest3d_plateforme::time::Instant>>,
    mut refus_en_attente: Local<Vec<(String, u8, u32, [u32; 2], u32)>>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("apply_combat_events_system");
    // TSK-1091 : un composant manquant encore sans nom (« Item 22148 ») est demande au serveur ;
    // son refus s'affiche des que le nom arrive, ou au bout d'une seconde environ.
    refus_en_attente.retain_mut(|(nom, result, spell_id, args, images)| {
        *images += 1;
        if !ctx.names.items.contains_key(&args[0]) && *images < 60 {
            return true;
        }
        if let Some(erreurs) = ctx.erreurs_ui.as_mut() {
            let argument = crate::metiers::argument_d_echec(*result, *spell_id, *args, ctx.tables_metiers.as_deref(), &ctx.names, &ctx.stats);
            erreurs.0.push(match argument {
                Some(a) => format!("{nom}{}{a}", crate::echecs_de_sort::SEPARATEUR_ARGUMENT),
                None => nom.clone(),
            });
        }
        false
    });
    let evenements: Vec<CombatEvent> = ctx.pending.0.drain(..).collect();
    for event in evenements {
        if let CombatEvent::SpellGo { caster_guid, spell_id, .. } = &event {
            if *caster_guid != ctx.local_guid.0 {
                // TSK-1190 C04 : sorts des autres lanceurs (boss de la survie), pour les verifications.
                debug!("[sort] SPELL_GO 0x{caster_guid:X} #{spell_id}");
            }
            if *caster_guid == ctx.local_guid.0 {
                ctx.sorts_aboutis.0.push(*spell_id);
                crate::harnais_etapes::compter_le_sort(*spell_id);
                // TSK-1071 : la campagne de nuit lit les sorts aboutis du joueur dans le journal.
                info!("[sort] SPELL_GO joueur #{spell_id}");
                // TSK-1188 : un sort annonce par le serveur sans incantation ni lancer local (la survie
                // lance les sorts du heros) n'animait pas l'avatar : technique physique -> coup,
                // sinon geste de sort. Une animation deja en cours (incantation, lancer local) est gardee.
                if let Some(ref mut anims) = ctx.avatar_anims {
                    if anims.action_timer.as_ref().is_none_or(|t| t.is_finished()) {
                        if animation_de_sort_abouti(*spell_id) {
                            anims.trigger_attack(0.65);
                        } else {
                            anims.trigger_spellcast(0.6);
                        }
                    }
                }
            }
        }
        // `display_name` ne connait que les entites distantes : sans le nom
        // tenu par le journal, le joueur s'y appelait « 0x12 ».
        let nom_du_joueur = ctx.journal.nom_du_joueur.clone();
        let structures = crate::journal_de_combat::tous(&event, ctx.local_guid.0, &|guid| {
            if guid == ctx.local_guid.0 && !nom_du_joueur.is_empty() {
                nom_du_joueur.clone()
            } else {
                display_name(guid, &ctx.tracked, &query, &ctx.names)
            }
        });
        ctx.journal.a_emettre.extend(structures);
        match event {
            CombatEvent::AttackStart { attacker_guid, victim_guid } => {
                if attacker_guid == ctx.local_guid.0 {
                    if let Some(ref mut anims) = ctx.avatar_anims {
                        anims.trigger_attack(0.65);
                    }
                } else if let Some(&entity) = ctx.tracked.0.get(&attacker_guid) {
                    if let Ok(mut mob_anims) = remote_anims_q.get_mut(entity) {
                        mob_anims.trigger_attack(0.65);
                    }
                }
                for guid in [attacker_guid, victim_guid] {
                    tint_entity(guid, COMBAT_FLASH_COLOR, &ctx.tracked, &query, &mut ctx.materials);
                }
            }
            CombatEvent::AttackStop { attacker_guid, victim_guid } => {
                for guid in [attacker_guid, victim_guid] {
                    let Some(entity) = ctx.tracked.0.get(&guid) else { continue };
                    let Ok((remote, _)) = query.get(*entity) else { continue };
                    tint_entity(guid, remote.base_color, &ctx.tracked, &query, &mut ctx.materials);
                }
            }
            CombatEvent::Damage { attacker_guid, victim_guid, total_damage, crit, miss } => {
                // TSK-186 : demande immédiate de résolution de nom si pas encore en cache
                request_unknown_names([attacker_guid, victim_guid], &ctx.world_conn, &ctx.names, ctx.local_guid.0);

                let is_player_victim = victim_guid == ctx.local_guid.0;
                let is_player_attacker = attacker_guid == ctx.local_guid.0;

                // TSK-189 : déclenchement de l'animation d'attaque ou de coup reçu
                if is_player_attacker {
                    if let Some(ref mut anims) = ctx.avatar_anims {
                        anims.trigger_attack(0.65);
                    }
                } else if let Some(&entity) = ctx.tracked.0.get(&attacker_guid) {
                    if let Ok(mut mob_anims) = remote_anims_q.get_mut(entity) {
                        mob_anims.trigger_attack(0.65);
                    }
                }

                if is_player_victim {
                    if let Some(ref mut anims) = ctx.avatar_anims {
                        anims.trigger_wound(0.35);
                    }
                } else if let Some(&entity) = ctx.tracked.0.get(&victim_guid) {
                    if let Ok(mut mob_anims) = remote_anims_q.get_mut(entity) {
                        mob_anims.trigger_wound(0.35);
                    }
                }

                // TSK-252 : Floating Combat Text au-dessus de la victime
                let victim_pos = if is_player_victim {
                    avatar_tf_q.single().ok().map(|(_, t)| t.translation)
                } else {
                    ctx.tracked.0.get(&victim_guid).and_then(|&e| transforms.get(e).ok().map(|t| t.translation))
                };

                if let Some(pos) = victim_pos {
                    if miss {
                        ctx.fct.spawn_miss(pos, "Raté");
                    } else {
                        let school = quest3d_combat::SpellSchool::Physical;
                        ctx.fct.spawn_damage(pos, total_damage, crit, school, is_player_victim);
                    }
                }

                // TSK-340 / TSK-730 : son de melee (swing toujours, impact si le coup a porte).
                ctx.sound_events.write(crate::sound_system::SoundEvent::Melee { joueur: is_player_attacker, coup_porte: !miss, crit });
                // TSK-984 lot A : cri de blessure de la creature touchee, au plus un par seconde et demie.
                if !miss && !is_player_victim && total_damage > 0 {
                    let maintenant = quest3d_plateforme::time::Instant::now();
                    let recent = cris_recents.get(&victim_guid).is_some_and(|t| maintenant.duration_since(*t).as_secs_f32() < 1.5);
                    if !recent {
                        cris_recents.insert(victim_guid, maintenant);
                        if let Some(d) = ctx.apparences.as_ref().and_then(|a| a.guids.get(&victim_guid).copied()) {
                            ctx.sound_events.write(crate::sound_system::SoundEvent::Voix { display_id: d, voix: crate::ambiance_sonore::VoixDeCreature::Blessure });
                        }
                    }
                }

                let attacker = if is_player_attacker {
                    "Vous".to_string()
                } else {
                    display_name(attacker_guid, &ctx.tracked, &query, &ctx.names)
                };
                let victim = if is_player_victim {
                    "vous".to_string()
                } else {
                    display_name(victim_guid, &ctx.tracked, &query, &ctx.names)
                };

                let suffix = if crit { " (critique !)" } else { "" };
                if miss {
                    let text = format!("{attacker} rate son attaque sur {victim}");
                    ctx.log.push(text, CombatLogKind::Info);
                } else if is_player_victim {
                    let text = format!("[Reçu] {attacker} vous inflige {total_damage} dégâts !{suffix}");
                    ctx.log.push(text, CombatLogKind::DamageTaken);
                } else if is_player_attacker {
                    let text = format!("[Infligé] Vous infligez {total_damage} dégâts à {victim} !{suffix}");
                    ctx.log.push(text, CombatLogKind::DamageDealt);
                } else {
                    let text = format!("{attacker} inflige {total_damage} dégâts à {victim}{suffix}");
                    ctx.log.push(text, CombatLogKind::Info);
                }
            }
            // TSK-568 : dégâts d'un sort. Les sorts ne passent jamais par
            // `Damage`, réservé à la mêlée : sans ce bras, la cible perdait de
            // la vie sans qu'aucune ligne ne le dise.
            CombatEvent::SpellDamage {
                attacker_guid, victim_guid, spell_id, damage, absorbed, resisted, school_mask, crit,
            } => {
                request_unknown_names([attacker_guid, victim_guid], &ctx.world_conn, &ctx.names, ctx.local_guid.0);

                let is_player_victim = victim_guid == ctx.local_guid.0;
                let is_player_attacker = attacker_guid == ctx.local_guid.0;

                if is_player_victim {
                    if let Some(ref mut anims) = ctx.avatar_anims {
                        anims.trigger_wound(0.35);
                    }
                } else if let Some(&entity) = ctx.tracked.0.get(&victim_guid) {
                    if let Ok(mut mob_anims) = remote_anims_q.get_mut(entity) {
                        mob_anims.trigger_wound(0.35);
                    }
                }

                let school = quest3d_combat::SpellSchool::from_mask(school_mask);
                let victim_pos = if is_player_victim {
                    avatar_tf_q.single().ok().map(|(_, t)| t.translation)
                } else {
                    ctx.tracked.0.get(&victim_guid).and_then(|&e| transforms.get(e).ok().map(|t| t.translation))
                };
                if let Some(pos) = victim_pos {
                    ctx.fct.spawn_damage(pos, damage as i32, crit, school, is_player_victim);
                }

                let (spell_name, _, _, _) = crate::spell_ui::spell_info(spell_id);
                let attacker = if is_player_attacker {
                    "Vous".to_string()
                } else {
                    display_name(attacker_guid, &ctx.tracked, &query, &ctx.names)
                };
                let victim = if is_player_victim {
                    "vous".to_string()
                } else {
                    display_name(victim_guid, &ctx.tracked, &query, &ctx.names)
                };

                let mut suffix = String::new();
                if crit {
                    suffix.push_str(" (critique !)");
                }
                // Absorption et résistance ne sont citées que si elles ont joué :
                // les afficher à zéro alourdirait chaque ligne pour rien.
                if absorbed > 0 {
                    suffix.push_str(&format!(" ({absorbed} absorbés)"));
                }
                if resisted > 0 {
                    suffix.push_str(&format!(" ({resisted} résistés)"));
                }

                let text = if is_player_victim {
                    format!("[Reçu] {attacker} vous inflige {damage} dégâts avec [{spell_name}] !{suffix}")
                } else if is_player_attacker {
                    format!("[Infligé] [{spell_name}] inflige {damage} dégâts à {victim} !{suffix}")
                } else {
                    format!("{attacker} inflige {damage} dégâts à {victim} avec [{spell_name}]{suffix}")
                };
                let kind = if is_player_victim {
                    CombatLogKind::DamageTaken
                } else if is_player_attacker {
                    CombatLogKind::DamageDealt
                } else {
                    CombatLogKind::Info
                };
                ctx.log.push(text, kind);
            }
            // TSK-569 : ticks d'un effet sur la durée. Ils n'empruntent ni
            // `Damage` ni `SpellDamage` : sans ces deux bras, la seconde
            // moitié d'un sort comme l'Éclat lunaire agissait en silence.
            CombatEvent::PeriodicDamage {
                caster_guid, victim_guid, spell_id, damage, absorbed, resisted, school_mask, crit,
            } => {
                request_unknown_names([caster_guid, victim_guid], &ctx.world_conn, &ctx.names, ctx.local_guid.0);

                let is_player_victim = victim_guid == ctx.local_guid.0;
                let is_player_caster = caster_guid == ctx.local_guid.0;

                let school = quest3d_combat::SpellSchool::from_mask(school_mask);
                let victim_pos = if is_player_victim {
                    avatar_tf_q.single().ok().map(|(_, t)| t.translation)
                } else {
                    ctx.tracked.0.get(&victim_guid).and_then(|&e| transforms.get(e).ok().map(|t| t.translation))
                };
                if let Some(pos) = victim_pos {
                    ctx.fct.spawn_damage(pos, damage as i32, crit, school, is_player_victim);
                }

                let (spell_name, _, _, _) = crate::spell_ui::spell_info(spell_id);
                let caster = if is_player_caster {
                    "Vous".to_string()
                } else {
                    display_name(caster_guid, &ctx.tracked, &query, &ctx.names)
                };
                let victim = if is_player_victim {
                    "vous".to_string()
                } else {
                    display_name(victim_guid, &ctx.tracked, &query, &ctx.names)
                };

                // Le marqueur n'est pas décoratif : sans lui, un tick et l'impact
                // du même sort produisent deux lignes identiques, et rien ne
                // permet plus de rattacher une perte de vie à l'un ou l'autre.
                let mut suffix = String::from(" (périodique)");
                if crit {
                    suffix.push_str(" (critique !)");
                }
                if absorbed > 0 {
                    suffix.push_str(&format!(" ({absorbed} absorbés)"));
                }
                if resisted > 0 {
                    suffix.push_str(&format!(" ({resisted} résistés)"));
                }

                let text = if is_player_victim {
                    format!("[Reçu] [{spell_name}] de {caster} vous inflige {damage} dégâts !{suffix}")
                } else if is_player_caster {
                    format!("[Infligé] [{spell_name}] inflige {damage} dégâts à {victim} !{suffix}")
                } else {
                    format!("[{spell_name}] de {caster} inflige {damage} dégâts à {victim}{suffix}")
                };
                let kind = if is_player_victim {
                    CombatLogKind::DamageTaken
                } else if is_player_caster {
                    CombatLogKind::DamageDealt
                } else {
                    CombatLogKind::Info
                };
                ctx.log.push(text, kind);
            }
            // TSK-746 : chute, noyade, lave, vase, feu. Le serveur retire la vie
            // lui-même ; sans ce bras, le joueur perdait des points sans qu'aucune
            // ligne ni aucun chiffre ne l'explique.
            // TSK-746 : chute, noyade, lave, vase, feu. Le serveur retire la vie
            // lui-même ; sans ce bras, le joueur perdait des points sans qu'aucune
            // ligne ne l'explique. Journal de combat seulement : décision de
            // l'utilisateur, pas de chiffre flottant sur le HUD.
            CombatEvent::EnvironmentalDamage { victim_guid, kind, damage, absorbed, resisted } => {
                let is_player_victim = victim_guid == ctx.local_guid.0;
                let mut suffix = String::new();
                if absorbed > 0 {
                    suffix.push_str(&format!(" ({absorbed} absorbés)"));
                }
                if resisted > 0 {
                    suffix.push_str(&format!(" ({resisted} résistés)"));
                }
                let cause = kind.libelle();
                let (text, log_kind) = if is_player_victim {
                    (format!("[Reçu] Vous subissez {damage} dégâts à cause de {cause} !{suffix}"), CombatLogKind::DamageTaken)
                } else {
                    let victim = display_name(victim_guid, &ctx.tracked, &query, &ctx.names);
                    (format!("{victim} subit {damage} dégâts à cause de {cause}{suffix}"), CombatLogKind::Info)
                };
                ctx.log.push(text, log_kind);
            }
            // TSK-921 : soin direct, meme presentation que le periodique (surplus en plus).
            CombatEvent::SpellHeal { caster_guid, victim_guid, spell_id, heal, overheal, absorbed, crit } => {
                request_unknown_names([caster_guid, victim_guid], &ctx.world_conn, &ctx.names, ctx.local_guid.0);
                let is_player_victim = victim_guid == ctx.local_guid.0;
                let is_player_caster = caster_guid == ctx.local_guid.0;
                let victim_pos = if is_player_victim {
                    avatar_tf_q.single().ok().map(|(_, t)| t.translation)
                } else {
                    ctx.tracked.0.get(&victim_guid).and_then(|&e| transforms.get(e).ok().map(|t| t.translation))
                };
                if let Some(pos) = victim_pos {
                    ctx.fct.spawn_heal(pos, heal as i32);
                }
                let (spell_name, _, _, _) = crate::spell_ui::spell_info(spell_id);
                let caster = if is_player_caster { "Vous".to_string() } else { display_name(caster_guid, &ctx.tracked, &query, &ctx.names) };
                let victim = if is_player_victim { "vous".to_string() } else { display_name(victim_guid, &ctx.tracked, &query, &ctx.names) };
                let mut suffix = String::new();
                if crit {
                    suffix.push_str(" (critique !)");
                }
                if overheal > 0 {
                    suffix.push_str(&format!(" ({overheal} en surplus)"));
                }
                if absorbed > 0 {
                    suffix.push_str(&format!(" ({absorbed} absorbés)"));
                }
                let text = if is_player_victim {
                    format!("[Soin] [{spell_name}] de {caster} vous rend {heal} points de vie{suffix}")
                } else if is_player_caster {
                    format!("[Soin] [{spell_name}] rend {heal} points de vie à {victim}{suffix}")
                } else {
                    format!("[Soin] [{spell_name}] de {caster} rend {heal} points de vie à {victim}{suffix}")
                };
                ctx.log.push(text, CombatLogKind::SpellCast);
            }
            CombatEvent::PeriodicHeal { caster_guid, victim_guid, spell_id, heal, absorbed, crit } => {
                request_unknown_names([caster_guid, victim_guid], &ctx.world_conn, &ctx.names, ctx.local_guid.0);

                let is_player_victim = victim_guid == ctx.local_guid.0;
                let is_player_caster = caster_guid == ctx.local_guid.0;

                let victim_pos = if is_player_victim {
                    avatar_tf_q.single().ok().map(|(_, t)| t.translation)
                } else {
                    ctx.tracked.0.get(&victim_guid).and_then(|&e| transforms.get(e).ok().map(|t| t.translation))
                };
                if let Some(pos) = victim_pos {
                    ctx.fct.spawn_heal(pos, heal as i32);
                }

                let (spell_name, _, _, _) = crate::spell_ui::spell_info(spell_id);
                let caster = if is_player_caster {
                    "Vous".to_string()
                } else {
                    display_name(caster_guid, &ctx.tracked, &query, &ctx.names)
                };
                let victim = if is_player_victim {
                    "vous".to_string()
                } else {
                    display_name(victim_guid, &ctx.tracked, &query, &ctx.names)
                };

                let mut suffix = String::from(" (périodique)");
                if crit {
                    suffix.push_str(" (critique !)");
                }
                if absorbed > 0 {
                    suffix.push_str(&format!(" ({absorbed} absorbés)"));
                }

                let text = if is_player_victim {
                    format!("[Soin] [{spell_name}] de {caster} vous rend {heal} points de vie{suffix}")
                } else if is_player_caster {
                    format!("[Soin] [{spell_name}] rend {heal} points de vie à {victim}{suffix}")
                } else {
                    format!("[{spell_name}] de {caster} rend {heal} points de vie à {victim}{suffix}")
                };
                ctx.log.push(text, CombatLogKind::Info);
            }
            CombatEvent::SpellStart { caster_guid, spell_id, cast_time, .. } => {
                let is_player_caster = caster_guid == ctx.local_guid.0;
                if is_player_caster {
                    if let Some(ref mut anims) = ctx.avatar_anims {
                        anims.trigger_spellcast((cast_time as f32 / 1000.0).max(0.05));
                    }
                } else if let Some(&entity) = ctx.tracked.0.get(&caster_guid) {
                    if let Ok(mut mob_anims) = remote_anims_q.get_mut(entity) {
                        mob_anims.trigger_spellcast((cast_time as f32 / 1000.0).max(0.05));
                    }
                }
                if !is_player_caster {
                    if let Some((_, root)) = remote_precasts.remove(&caster_guid) {
                        ctx.commands.entity(root).try_despawn();
                    }
                    // TSK-973 : la plaque de nom montre l'incantation.
                    if cast_time > 0 {
                        let debut = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
                        ctx.incantations.0.insert(caster_guid, (spell_id, debut, debut + f64::from(cast_time) / 1000.0));
                    }
                    if cast_time > 0 {
                        if let Some(&entity) = ctx.tracked.0.get(&caster_guid) {
                            if let Ok(tf) = transforms.get(entity) {
                                let root = quest3d_vfx::spawn_spell_precast(&mut ctx.commands,
                                    &ctx.vfx_catalog, &ctx.hanabi_assets, spell_id, entity,
                                    tf.translation, cast_time as f32 / 1000.0 + 0.25, Some(caster_guid));
                                remote_precasts.insert(caster_guid, (spell_id, root));
                            }
                        }
                    }
                } else if let Some(ref mut casting) = ctx.player_casting {
                    if casting.is_casting && casting.spell_id == spell_id {
                        casting.cast_time = cast_time as f32 / 1000.0;
                    } else if cast_time > 0 {
                        // TSK-585 : dans le client, la barre d'incantation du
                        // joueur nait de `SMSG_SPELL_START` — l'annonce du
                        // serveur, pas une prediction locale. Ici elle ne
                        // s'allumait que si le lancement etait passe par
                        // `spell_mechanics` : un sort lance depuis le Lua
                        // (`UseAction`) partait bien au serveur, le serveur
                        // annoncait bien l'incantation, et aucune barre ne
                        // s'affichait. Mesure : `UnitCastingInfo('player')`
                        // restait nil pendant toute l'incantation.
                        info!("TSK-781: SMSG_SPELL_START du joueur : sort #{spell_id}, {cast_time} ms, avatar trouve = {}", avatar_tf_q.single().is_ok());
                        let (nom, _, _, _) = crate::spell_ui::spell_info(spell_id);
                        let nom = ctx.icones.as_ref().and_then(|i| i.get_spell_name(spell_id)).unwrap_or(nom);
                        casting.is_casting = true;
                        casting.spell_id = spell_id;
                        casting.spell_name = nom.to_string();
                        casting.cast_time = cast_time as f32 / 1000.0;
                        casting.elapsed = 0.0;
                        casting.interruptible_on_move = true;
                        // La position de depart sert a detecter l'interruption
                        // au mouvement : sans la vraie, la barre se couperait
                        // aussitot.
                        casting.start_pos = avatar_tf_q
                            .single()
                            .map(|(_, tf)| tf.translation)
                            .unwrap_or(Vec3::ZERO);
                        casting.is_hearthstone = false;
                        casting.is_group_portal = false;
                    }
                }
                if is_player_caster {
                    // Recharge globale locale des le debut du lancement (TSK-802 : duree du sort
                    // dans `Spell.dbc`, reduite par la hate ; aucune si `StartRecoveryTime` = 0).
                    if let Some(ref mut r) = ctx.recharges {
                        crate::spell_mechanics::declencher_recharge_globale(r, ctx.recharges_du_client.as_deref(), spell_id, ctx.stats.mod_cast_speed);
                    }
                }
                tint_entity(caster_guid, CASTING_TINT_COLOR, &ctx.tracked, &query, &mut ctx.materials);
                let caster = if is_player_caster {
                    "Vous commencez".to_string()
                } else {
                    display_name(caster_guid, &ctx.tracked, &query, &ctx.names)
                };
                let (spell_name, _, _, _) = crate::spell_ui::spell_info(spell_id);
                ctx.log.push(format!("{caster} à incanter [{spell_name}]"), CombatLogKind::SpellCast);
                ctx.sound_events.write(crate::sound_system::SoundEvent::SpellCast { spell_id });
            }
            CombatEvent::SpellGo { caster_guid, spell_id, cast_count, timestamp, targets, hits, misses } => {
                let release_key = (caster_guid, cast_count, spell_id, timestamp);
                if seen_releases.contains(&release_key) { continue; }
                if caster_guid == ctx.local_guid.0 {
                    // TSK-984 suite : un sort a repetition confirme par le serveur reste actif jusqu'a l'arret.
                    if ctx.icones.as_ref().is_some_and(|i| i.sort_a_repetition(spell_id)) {
                        if let Some(t) = ctx.tir_auto.as_mut() {
                            t.sort = Some(spell_id);
                        }
                    }
                    if let Some(ref mut r) = ctx.recharges {
                        if r.gcd <= 0.05 {
                            crate::spell_mechanics::declencher_recharge_globale(r, ctx.recharges_du_client.as_deref(), spell_id, ctx.stats.mod_cast_speed);
                        }
                    }
                    // TSK-781 : le serveur annonce la fin du lancement ; sans cela la barre restait
                    // jusqu'a ce que la teleportation d'arrivee passe pour une interruption.
                    if let Some(ref mut casting) = ctx.player_casting {
                        if casting.is_casting && casting.spell_id == spell_id {
                            casting.is_casting = false;
                        }
                    }
                    // Le jeu d'origine lance la recharge a l'annonce de fin (`Spell.dbc` ; l'objet peut
                    // en annoncer une autre dans sa fiche, qui prime si elle est positive).
                    let de_l_objet = ctx.names.items.values().flat_map(|i| i.spells.iter())
                        .find(|s| s.spell == spell_id && s.trigger == 0 && s.cooldown_ms > 0)
                        .map(|s| s.cooldown_ms as f32 / 1000.0);
                    let secondes = de_l_objet.unwrap_or_else(|| ctx.recharges_du_client.as_ref().map_or(0.0, |t| t.secondes(spell_id)));
                    if secondes > 0.05 {
                        if let Some(ref mut r) = ctx.recharges {
                            r.trigger_cooldown(spell_id, secondes, false);
                        }
                    }
                }
                ctx.sound_events.write(crate::sound_system::SoundEvent::SpellGo { spell_id });
                seen_releases.push_back(release_key);
                if seen_releases.len() > 256 { seen_releases.pop_front(); }
                if let Some((_, root)) = remote_precasts.remove(&caster_guid) {
                    ctx.commands.entity(root).try_despawn();
                }
                ctx.incantations.0.remove(&caster_guid);
                if let Some(&entity) = ctx.tracked.0.get(&caster_guid) {
                    if let Ok((remote, _)) = query.get(entity) {
                        tint_entity(caster_guid, remote.base_color, &ctx.tracked, &query, &mut ctx.materials);
                    }
                }
                let avatar = avatar_tf_q.single().ok();
                let resolve = |guid: u64| -> Option<(Entity, Vec3)> {
                    if guid == ctx.local_guid.0 { return avatar.map(|(e, t)| (e, t.translation)); }
                    let e = *ctx.tracked.0.get(&guid)?;
                    transforms.get(e).ok().map(|t| (e, t.translation))
                };
                let caster = resolve(caster_guid);
                let mut destinations: Vec<(Option<Entity>, Vec3)> = Vec::new();
                for guid in cibles_du_sort(&hits, &misses) {
                    if let Some((e, pos)) = resolve(guid) { destinations.push((Some(e), pos)); }
                    else if let Some(p) = ctx.creations_en_attente.as_deref().and_then(|f| position_en_attente(&f.0, guid)) {
                        // TSK-1183 : cible annoncee dans le meme pas que le tir, pas encore creee (budget de TSK-767).
                        destinations.push((None, to_scene(p.x, p.y, p.z, ctx.origin.x, ctx.origin.y)));
                    }
                    else { warn!("VFX #{spell_id}: target {guid:X} is not in the scene"); }
                }
                // A zero mask represents an intentional self cast. Never substitute the current selection.
                if hits.is_empty() && misses.is_empty() && targets.flags == 0 {
                    if let Some((e, pos)) = caster { destinations.push((Some(e), pos)); }
                }
                // TSK-1188 : tir automatique, baguette, lancer : la munition vole de la main a la cible.
                if matches!(spell_id, 75 | 5019 | 2764) {
                    if let (Some((_, depart)), Some(tirs)) = (caster, ctx.tirs_de_munition.as_mut()) {
                        for (_, arrivee) in destinations.iter().filter(|(e, _)| *e != caster.map(|c| c.0)) {
                            tirs.0.push((spell_id, depart + Vec3::Y * 1.3, *arrivee + Vec3::Y * 1.0));
                        }
                    }
                }
                let ground = targets.destination.filter(|d| d.transport == 0).map(|d|
                    to_scene(d.position[0], d.position[1], d.position[2], ctx.origin.x, ctx.origin.y));
                if targets.destination.is_some_and(|d| d.transport != 0) {
                    warn!("VFX #{spell_id}: transport-relative destination needs a scene transform");
                }
                let Some((caster_entity, caster_pos)) = caster else {
                    warn!("VFX #{spell_id}: caster {caster_guid:X} is not in the scene"); continue;
                };
                // TSK-503 : si ce lanceur canalise ce sort, la couche "Cast" doit durer aussi
                // longtemps que la canalisation réelle (pas un flash fixe de 0.4s) et
                // disparaître avec elle -- `ChannelLinkedVfx` généralise ce qui n'existait
                // jusqu'ici que pour les zones au sol (`GroundAoeAreaFx::channel_linked`).
                const DEFAULT_CAST_VFX_SECS: f32 = 0.4;
                let (cast_vfx_secs, cast_channel_linked) = ctx.active_channels
                    .remaining_secs(caster_guid, spell_id)
                    .map(|secs| (secs, true))
                    .unwrap_or((DEFAULT_CAST_VFX_SECS, false));
                if let Some(cast_vfx_root) = quest3d_vfx::spawn_spell_vfx_instance(&mut ctx.commands, &ctx.vfx_catalog,
                    &ctx.hanabi_assets, spell_id, caster_pos + Vec3::Y * 1.1,
                    quest3d_vfx::VfxPhase::Cast, Some(caster_entity), Vec3::Y * 1.1, cast_vfx_secs, Some(caster_guid)) {
                    if cast_channel_linked {
                        ctx.commands.entity(cast_vfx_root).insert(
                            quest3d_vfx::ChannelLinkedVfx { caster_guid, spell_id });
                    }
                }
                if let Some(center) = ground {
                    if let quest3d_combat::SpellVisualArchetype::GroundAreaOfEffect { radius, school, .. } =
                        quest3d_combat::classify_spell_archetype(spell_id) {
                        // TSK-503 : durée réelle de la canalisation quand le serveur en a
                        // signalé une pour ce lanceur+sort (MSG_CHANNEL_START), sinon repli
                        // sur l'ancienne constante fixe (sorts de zone non canalisés, ex.
                        // Consécration -- instantané avec une simple durée d'effet).
                        const DEFAULT_GROUND_AOE_SECS: f32 = 8.0;
                        let (duration_secs, channel_linked) = ctx.active_channels
                            .remaining_secs(caster_guid, spell_id)
                            .map(|secs| (secs, true))
                            .unwrap_or((DEFAULT_GROUND_AOE_SECS, false));
                        quest3d_vfx::spawn_ground_aoe_effect(&mut ctx.commands, &ctx.vfx_catalog,
                            &ctx.hanabi_assets, &mut ctx.meshes, &mut ctx.materials, center, radius, spell_id, school,
                            caster_guid, duration_secs, channel_linked);
                        continue;
                    }
                    if destinations.is_empty() { destinations.push((None, center)); }
                }
                for (target, pos) in destinations {
                    quest3d_vfx::play_spell_release(&mut ctx.commands, &ctx.vfx_catalog,
                        &ctx.hanabi_assets, &mut ctx.meshes, &mut ctx.materials,
                        caster_pos, pos, target, spell_id, Some(caster_guid));
                }
                debug!("VFX release #{spell_id}: cast={cast_count}, hits={}, misses={}", hits.len(), misses.len());
            }
            CombatEvent::CastFailed { spell_id, result, args } => {
                // TSK-984 suite : le tir automatique refuse (plus de munitions, cible morte) s'arrete.
                if let Some(t) = ctx.tir_auto.as_mut().filter(|t| t.sort == Some(spell_id)) {
                    t.sort = None;
                }
                // TSK-502 (fix) : jusqu'ici totalement ignoré -- un sort refusé
                // par le serveur (GCD encore actif, hors de portée, cible
                // invalide, etc.) ne remettait jamais à zéro la barre
                // d'incantation locale et ne donnait aucun retour au joueur
                // (cf. audit VFX Éclat lunaire : c'était la cause principale
                // des sorts qui "ne faisaient rien").
                info!("CombatEvent::CastFailed reçu : spell=#{spell_id} result={result}");
                ctx.sorts_echoues.0.push(spell_id);
                if let Some(ref mut casting) = ctx.player_casting {
                    // TSK-613 : arrete la barre et relaie `UNIT_SPELLCAST_FAILED` au Lua.
                    let icones = ctx.icones.as_deref();
                    casting.echec_serveur(spell_id, result, || nom_du_sort(icones, spell_id));
                }
                // Mêmes codes que le vrai client WoW (cf. WoWee
                // `isRoutineCastRejection`) : rejets "routiniers" qui arrivent
                // en rafale sur un spam de la barre d'action (GCD, hors de
                // portée, en mouvement, pas assez de ressource...) -- le vrai
                // client ne les affiche que via le liseré rouge à l'écran, pas
                // dans le journal de combat, pour éviter de le noyer.
                // Le vrai client affiche TOUS les refus en rouge au centre de l'ecran (UIErrorsFrame).
                if result == 100 && args[0] != 0 && !ctx.names.items.contains_key(&args[0]) {
                    ctx.world_conn.send(quest3d_net::world::WorldCommand::QueryItem { entry: args[0], guid: 0 });
                    if let Some(nom) = crate::echecs_de_sort::texte_affiche(result, args, ctx.icones.as_ref().and_then(|i| i.get_spell_cost_raw(spell_id)).map(|(_, r)| r)) {
                        refus_en_attente.push((nom, result, spell_id, args, 0));
                    }
                } else if let (Some(erreurs), Some(nom)) = (ctx.erreurs_ui.as_mut(), crate::echecs_de_sort::texte_affiche(result, args, ctx.icones.as_ref().and_then(|i| i.get_spell_cost_raw(spell_id)).map(|(_, r)| r))) {
                    // TSK-547 : « Missing reagent: %s », « Requires %s » : le nom du composant, du
                    // lieu ou de l'outil complete la chaine du client.
                    let argument = crate::metiers::argument_d_echec(result, spell_id, args, ctx.tables_metiers.as_deref(), &ctx.names, &ctx.stats);
                    erreurs.0.push(match argument {
                        Some(a) => format!("{nom}{}{a}", crate::echecs_de_sort::SEPARATEUR_ARGUMENT),
                        None => nom,
                    });
                }
                let is_routine = matches!(result, 45 | 51 | 57 | 67 | 85 | 97 | 105 | 128 | 132 | 134);
                if !is_routine {
                    let (spell_name, _, _, _) = crate::spell_ui::spell_info(spell_id);
                    let reason = match result {
                        12 => "cible invalide",
                        23 => "vous êtes mort",
                        47 => "pas de ligne de vue avec la cible",
                        63 => "sort inconnu",
                        100 => "composants manquants",
                        109 => "la cible est déjà morte",
                        _ => "échec",
                    };
                    ctx.log.push(format!("[{spell_name}] a échoué : {reason} (code {result})"), CombatLogKind::Info);
                }
            }
            // TSK-984 lot C.
            CombatEvent::SpellFailure { caster_guid, spell_id, autres, .. } => {
                if caster_guid == ctx.local_guid.0 {
                    // TSK-607 : la copie `SMSG_SPELL_FAILED_OTHER` de sa propre interruption ne compte pas.
                    if !autres {
                        ctx.sorts_echoues.0.push(spell_id);
                    }
                    if let Some(ref mut casting) = ctx.player_casting {
                        // TSK-613 : `UNIT_SPELLCAST_INTERRUPTED` pour le Lua.
                        let icones = ctx.icones.as_deref();
                        // TSK-802 : un sort interrompu pendant son incantation rend la recharge
                        // globale (`Spell::cancel` -> `CancelGlobalCooldown` du serveur).
                        if casting.fin_annoncee_par_le_serveur(spell_id, autres, || nom_du_sort(icones, spell_id)) == Some(true) {
                            if let Some(ref mut r) = ctx.recharges {
                                r.gcd = 0.0;
                            }
                        }
                    }
                } else {
                    // L'incantation d'un autre s'arrete : plaque de nom, effet de precast.
                    if let Some((_, root)) = remote_precasts.remove(&caster_guid) {
                        ctx.commands.entity(root).try_despawn();
                    }
                    if ctx.incantations.0.remove(&caster_guid).is_some() && !autres {
                        let (spell_name, _, _, _) = crate::spell_ui::spell_info(spell_id);
                        let qui = display_name(caster_guid, &ctx.tracked, &query, &ctx.names);
                        ctx.log.push(format!("[{spell_name}] de {qui} interrompu"), CombatLogKind::Info);
                    }
                }
            }
            CombatEvent::SpellDelayed { caster_guid, delai_ms } => {
                let delai = f64::from(delai_ms) / 1000.0;
                if caster_guid == ctx.local_guid.0 {
                    if let Some(ref mut casting) = ctx.player_casting {
                        if casting.is_casting {
                            casting.cast_time += delai as f32;
                        }
                    }
                } else if let Some(i) = ctx.incantations.0.get_mut(&caster_guid) {
                    i.2 += delai;
                }
            }
            CombatEvent::AutoRepeatAnnule { guid } => {
                if guid == ctx.local_guid.0 {
                    if let Some(t) = ctx.tir_auto.as_mut().filter(|t| t.sort.is_some()) {
                        t.sort = None;
                        ctx.log.push("Tir automatique interrompu.".to_string(), CombatLogKind::Info);
                    }
                }
            }
            CombatEvent::TotemCreated { emplacement, guid, duree_ms, spell_id } => {
                if let Some(totems) = ctx.totems_du_serveur.as_mut() {
                    if let Some(case) = totems.emplacements.get_mut(emplacement as usize) {
                        let nom = ctx.icones.as_ref().and_then(|i| i.get_spell_name(spell_id).map(str::to_string)).unwrap_or_else(|| crate::spell_ui::spell_info(spell_id).0.to_string());
                        let icone = ctx.icones.as_ref().and_then(|i| i.get_spell_icon_name(spell_id)).map_or_else(String::new, |n| if n.contains('\\') { n.to_string() } else { format!("Interface\\Icons\\{n}") });
                        *case = Some(TotemServeur { guid, spell_id, nom, icone, pose: quest3d_plateforme::time::Instant::now(), duree_ms });
                        totems.a_annoncer.push(emplacement);
                    }
                }
            }
            CombatEvent::VisuelDeSort { guid, kit, impact } => {
                // Kit -> visuel -> un sort du catalogue, joue sur l'unite (TSK-984 lot C, ex-C2).
                let sort = ctx.sons_des_sorts.as_ref().and_then(|s| s.visuel_du_kit(kit)).and_then(|(visuel, phase)| ctx.icones.as_ref()?.sort_du_visuel(visuel).map(|s| (s, phase)));
                let Some((spell_id, phase)) = sort else {
                    debug!("VFX serveur : kit {kit} sans sort connu (unite 0x{guid:X})");
                    continue;
                };
                let unite = if guid == ctx.local_guid.0 {
                    avatar_tf_q.iter().next().map(|(e, tf)| (e, tf.translation))
                } else {
                    ctx.tracked.0.get(&guid).and_then(|&e| transforms.get(e).ok().map(|tf| (e, tf.translation)))
                };
                let Some((entity, position)) = unite else { continue };
                let phase_vfx = match (phase, impact) {
                    (_, true) | (2, _) => quest3d_vfx::VfxPhase::Impact,
                    (0, _) => quest3d_vfx::VfxPhase::Precast,
                    _ => quest3d_vfx::VfxPhase::Cast,
                };
                quest3d_vfx::spawn_spell_vfx_instance(&mut ctx.commands, &ctx.vfx_catalog, &ctx.hanabi_assets, spell_id, position + Vec3::Y * 1.1, phase_vfx, Some(entity), Vec3::Y * 1.1, 1.0, None);
                ctx.sound_events.write(if impact { crate::sound_system::SoundEvent::SpellImpact { spell_id } } else { crate::sound_system::SoundEvent::SpellGo { spell_id } });
            }
            CombatEvent::AiReaction { guid, reaction } => {
                if reaction == 2 {
                    let qui = display_name(guid, &ctx.tracked, &query, &ctx.names);
                    ctx.log.push(format!("{qui} vous attaque !"), CombatLogKind::DamageTaken);
                    tint_entity(guid, COMBAT_FLASH_COLOR, &ctx.tracked, &query, &mut ctx.materials);
                    // TSK-984 lot A : cri d'agression de la creature.
                    if let Some(d) = ctx.apparences.as_ref().and_then(|a| a.guids.get(&guid).copied()) {
                        ctx.sound_events.write(crate::sound_system::SoundEvent::Voix { display_id: d, voix: crate::ambiance_sonore::VoixDeCreature::Agression });
                    }
                }
            }
            CombatEvent::CibleRompue { guid, effacee } => {
                if let Some(cible) = ctx.cible.as_mut() {
                    if effacee || guid == ctx.local_guid.0 || cible.0 == Some(guid) {
                        cible.0 = None;
                    }
                }
            }
            CombatEvent::ErreurDeFrappe(erreur) => {
                if let Some(erreurs) = ctx.erreurs_ui.as_mut() {
                    erreurs.0.push(erreur.chaine_du_client().to_string());
                }
            }
            CombatEvent::Immune { victim_guid, spell_id, .. } => {
                let (spell_name, _, _, _) = crate::spell_ui::spell_info(spell_id);
                let qui = display_name(victim_guid, &ctx.tracked, &query, &ctx.names);
                ctx.log.push(format!("{qui} est immunise contre [{spell_name}]"), CombatLogKind::Info);
            }
            CombatEvent::Resiste { victim_guid, spell_id, .. } => {
                let (spell_name, _, _, _) = crate::spell_ui::spell_info(spell_id);
                let qui = display_name(victim_guid, &ctx.tracked, &query, &ctx.names);
                ctx.log.push(format!("{qui} resiste a [{spell_name}]"), CombatLogKind::Info);
            }
            // TSK-937 : ces evenements ne servent que le journal de combat (`tous()` ci-dessus).
            CombatEvent::AuraRompue { .. }
            | CombatEvent::PartyKill { .. }
            | CombatEvent::DispelFailed { .. }
            | CombatEvent::SpellMissLog { .. }
            | CombatEvent::Energize { .. }
            | CombatEvent::Dispel { .. }
            | CombatEvent::Instakill { .. }
            | CombatEvent::DamageShield { .. }
            | CombatEvent::LogExecute { .. }
            | CombatEvent::AuraChangee { .. }
            | CombatEvent::UniteMorte { .. } => {}
        }
    }
}

/// TSK-082 (suite) -- envoie périodiquement une requête de résolution de
/// nom pour chaque entité suivie pas encore dans `NameCache` (même pattern
/// que `questgiver_status::send_questgiver_status_queries_system`).
#[derive(Resource)]
pub struct NameQueryTimer(pub Timer);

impl Default for NameQueryTimer {
    fn default() -> Self {
        Self(Timer::from_seconds(1.0, TimerMode::Repeating))
    }
}

pub fn send_name_queries_system(
    time: Res<Time>,
    mut timer: ResMut<NameQueryTimer>,
    world_conn: Res<WorldConnection>,
    mut names: ResMut<NameCache>,
    player_stats: Res<PlayerStats>,
    remote_q: Query<&RemoteEntity>,
    mut equipement: ResMut<EquipementDistant>,
) {
    if !timer.0.tick(time.delta()).just_finished() {
        return;
    }
    let equipement = &mut *equipement;
    let Ok(guard) = world_conn.handle.lock() else {
        return;
    };
    let Some(handle) = guard.as_ref() else {
        return;
    };
    // 1. Joueurs et Créatures distantes
    for remote in &remote_q {
        match remote.name_key {
            Some(NameKey::Player(guid)) if !names.players.contains_key(&guid) => {
                let _ = handle.commands_tx.send(WorldCommand::QueryPlayerName(guid));
            }
            Some(NameKey::Creature(entry)) if !names.creatures.contains_key(&entry) => {
                let _ = handle
                    .commands_tx
                    .send(WorldCommand::QueryCreatureName { entry, guid: remote.guid });
            }
            _ => {}
        }
    }
    // 1 ter. TSK-992 : noms des familiers apparus.
    for (numero, guid) in names.familiers_a_demander.drain(..) {
        let _ = handle.commands_tx.send(WorldCommand::QueryPetName { numero, guid });
    }
    // 1 bis. TSK-770 : objets visibles des joueurs distants dont le modèle attend l'équipement
    for &entry in &equipement.a_demander {
        if !names.items.contains_key(&entry) {
            let _ = handle.commands_tx.send(WorldCommand::QueryItem { entry, guid: 0 });
        }
    }
    // 2. TSK-197 : Objets équipés et inventaire du joueur local
    for &guid_opt in player_stats.equipped_items.iter()
        .chain(player_stats.backpack_items.iter())
        .chain(player_stats.bag_items.iter())
        .chain(player_stats.bank_items.iter())
        .chain(player_stats.bank_bag_items.iter())
        .chain(player_stats.buyback_items.iter())
    {
        if let Some(guid) = guid_opt {
            if guid != 0 {
                let entry_opt = names.item_guid_to_entry.get(&guid).or_else(|| names.item_guid_to_entry.get(&(guid & 0xFFFF_FFFF))).copied();
                if let Some(entry) = entry_opt {
                    // TSK-781 : une fiche prechargee (autre base) n'a pas les sorts du serveur ; on la redemande.
                    if names.items.get(&entry).is_none_or(|i| !i.du_serveur) {
                        let _ = handle.commands_tx.send(WorldCommand::QueryItem { entry, guid });
                    }
                }
            }
        }
    }
}

/// Applique `color` au matériau de l'entité suivie sous `guid`, si elle
/// existe encore (silencieux sinon -- l'entité peut avoir despawn entre
/// l'attaque et l'événement, ex. mort/out-of-range).
fn tint_entity(
    guid: u64,
    color: Color,
    tracked: &TrackedEntities,
    query: &Query<(&RemoteEntity, &MeshMaterial3d<StandardMaterial>)>,
    materials: &mut Assets<StandardMaterial>,
) {
    let Some(entity) = tracked.0.get(&guid) else { return };
    let Ok((_, mat_handle)) = query.get(*entity) else { return };
    let Some(mut mat) = materials.get_mut(&mat_handle.0) else { return };
    mat.base_color = color;
}

/// TSK-094 : attaches a remote entity's animation graph to its
/// `AnimationPlayer` as soon as bevy_gltf spawns one somewhere in the
/// entity's glTF scene subtree (async, so this can't happen at spawn time
/// -- same reason `attach_avatar_animation_player`, `camera_follow.rs`,
/// exists). Walks parents up from each newly-added `AnimationPlayer` to
/// find the ancestor carrying `RemoteAnimations`; entities without a
/// `RemoteAnimations` ancestor (placeholders, world doodads/WMOs which also
/// spawn via `SceneRoot`) are simply skipped.
pub fn attach_remote_animation_player_system(
    mut commands: Commands,
    mut players: Query<(Entity, &mut AnimationPlayer), Added<AnimationPlayer>>,
    parents: Query<&ChildOf>,
    mut remote_anims: Query<&mut RemoteAnimations>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("attach_remote_animation_player_system");
    for (entity, mut player) in &mut players {
        let mut cur = entity;
        let mut owner = None;
        while let Ok(parent) = parents.get(cur) {
            cur = parent.parent();
            if remote_anims.contains(cur) {
                owner = Some(cur);
                break;
            }
        }
        let Some(owner) = owner else { continue };
        let mut anims = remote_anims.get_mut(owner).unwrap();
        // `try_insert` : l'entite (decor d'une tuile dechargee, creature) peut etre
        // detruite avant l'application de la commande (TSK-734, TSK-745).
        commands.entity(entity).try_insert(AnimationGraphHandle(anims.graph.clone()));
        if let Some(&first_node) = anims.nodes.first() {
            player.play(first_node).repeat();
        }
        anims.player_entities.push(entity);
    }
}

/// TSK-095 : drives each remote entity's idle/walk/run state from its
/// current `MovementInterpolation` segment speed -- same walk/run
/// thresholds as the local avatar's own WASD movement
/// (`camera_follow.rs::AVATAR_WALK_SPEED`/`AVATAR_RUN_SPEED`), classified
/// at the midpoint between the two since a remote segment's speed is a
/// continuous value (server movement) rather than a fixed walk-or-run
/// input. Only calls `.play()` on an actual state change, matching
/// `follow_camera_system`'s own guard against replaying the current clip
/// every frame.
/// TSK-775 : vitesse (yd/s) du segment de spline en cours (`SMSG_MONSTER_MOVE`), 0 a l'arrivee. C'est elle
/// qui choisit marche ou course pour une creature distante.
fn vitesse_de_deplacement(interp: &MovementInterpolation) -> f32 {
    let at_rest = interp.queue.is_empty() && interp.elapsed >= interp.duration;
    if at_rest { 0.0 } else { (interp.to - interp.from).length() / interp.duration.max(1e-3) }
}

/// TSK-1070 : etat d'animation d'une creature distante. Une creature qui se deplace marche ou court,
/// meme pendant une action (attaque, coup recu) ; immobile, l'action en cours continue.
fn etat_d_animation_distant(action_en_cours: bool, courant: AvatarAnimState, vitesse: f32, seuil_de_course: f32) -> AvatarAnimState {
    if vitesse >= 1e-3 {
        if vitesse < seuil_de_course { AvatarAnimState::Walk } else { AvatarAnimState::Run }
    } else if action_en_cours {
        courant
    } else {
        AvatarAnimState::Idle
    }
}

#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn drive_remote_animation_state_system(
    time: Res<Time>,
    vitesses: Option<Res<crate::settings::PlayerMovementSpeed>>,
    avatar_q: Query<&Transform, With<Avatar>>,
    mut query: Query<(&Transform, Option<&MovementInterpolation>, &mut RemoteAnimations, Option<&NameplateStats>, Option<&PalierAnimation>), Without<Avatar>>,
    mut anim_players: Query<&mut AnimationPlayer>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("drive_remote_animation_state_system");
    // TSK-922 : le seuil marche/course est la moyenne des vitesses reelles (2,5 et 7 yd/s par
    // defaut, `PlayerMovementSpeed`), soit 4,75 yd/s. Les constantes `AVATAR_*_SPEED` (12 et 40)
    // donnaient 26 yd/s : un PNJ qui court a 7 yd/s, ou un joueur monte a 14, jouait `Walk`.
    let run_threshold = vitesses
        .as_deref()
        .map(|v| (v.walk_speed + v.run_speed) / 2.0)
        .unwrap_or((2.5 + 7.0) / 2.0);
    let avatar_pos = avatar_q.single().ok().map(|t| t.translation);
    let distance_pause = distance_de_pause_des_animations();

    for (transform, interp_opt, mut anims, stats, palier) in &mut query {
        // TSK-910 : loin de l'avatar, la pose est figee (hysteresis : pause au-dela de la distance,
        // reprise sous 90 %) ; une creature en pause ne change pas d'etat tant qu'elle ne revient pas.
        if let Some(avatar_pos) = avatar_pos {
            let d = transform.translation.distance(avatar_pos);
            // TSK-1351 : une unite en vol (palier 3) reste animee au-dela : on la voit de loin dans le ciel (Tarecgosa
            // au-dessus de Hurlevent, a ~150 m, figee ailes ouvertes) et elles sont peu nombreuses.
            let en_vol = palier.is_some_and(|p| p.0 == 3);
            let doit_etre_en_pause = !en_vol && if anims.en_pause { d > distance_pause * 0.9 } else { d > distance_pause };
            if doit_etre_en_pause != anims.en_pause {
                anims.en_pause = doit_etre_en_pause;
                for &player_entity in &anims.player_entities {
                    if let Ok(mut player) = anim_players.get_mut(player_entity) {
                        if doit_etre_en_pause {
                            player.pause_all();
                        } else {
                            player.resume_all();
                        }
                    }
                }
            }
            if anims.en_pause {
                continue;
            }
        }
        if stats.map(|s| s.is_dead).unwrap_or(false) {
            if anims.current != AvatarAnimState::Death && anims.current != AvatarAnimState::Dead {
                anims.current = AvatarAnimState::Death;
                anims.action_timer = None;
                let node = anims.node_for_state(AvatarAnimState::Death);
                for &player_entity in &anims.player_entities {
                    if let Ok(mut player) = anim_players.get_mut(player_entity) {
                        player.stop_all();
                        player.play(node);
                    }
                }
            }
            continue;
        }

        if let Some(ref mut timer) = anims.action_timer {
            timer.tick(time.delta());
            if timer.is_finished() {
                anims.action_timer = None;
            }
        }

        let speed = interp_opt.map_or(0.0, vitesse_de_deplacement);
        let desired = etat_d_animation_distant(anims.action_timer.is_some(), anims.current, speed, run_threshold);
        let desired = etat_au_palier(desired, palier.map_or(0, |p| p.0));
        if desired != anims.current && anims.action_timer.is_some() {
            // TSK-1070 : le deplacement interrompt l'action (attaque, coup recu) : sinon la creature
            // qui poursuit en combat glissait dans la pose d'attaque, rearmee a chaque coup.
            anims.action_timer = None;
        }

        if desired == anims.current && anims.action_timer.is_none() {
            continue;
        }
        anims.current = desired;
        let node = anims.node_for_state(desired);
        for &player_entity in &anims.player_entities {
            if let Ok(mut player) = anim_players.get_mut(player_entity) {
                if anims.action_timer.is_some() {
                    if !player.is_playing_animation(node) {
                        player.stop_all();
                        player.play(node);
                    }
                } else if !player.is_playing_animation(node) {
                    player.stop_all();
                    player.play(node).repeat();
                }
            }
        }
    }
}

/// Marque qu'une entité a déjà reçu la pose de cadavre (`DeathPoseApplied`),
/// pour rendre l'opération idempotente et réversible.
#[derive(Component, Default)]
pub struct DeathPoseApplied(pub bool);

/// TSK-188 / TSK-417 -- si une entité est morte (UNIT_DYNFLAG_DEAD ou PV=0) :
/// Joue son animation de mort squelettique M2 si disponible.
/// Pour les modèles statiques sans squelette animé, applique une rotation de flanc (roll) au niveau du sol.
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn apply_remote_death_pose_system(
    mut commands: Commands,
    mut query: Query<
        (Entity, &NameplateStats, &mut Transform, Option<&mut RemoteAnimations>, Option<&mut DeathPoseApplied>),
        Changed<NameplateStats>,
    >,
    mut anim_players: Query<&mut AnimationPlayer>,
) {
    for (entity, stats, mut transform, mut anims, applied) in &mut query {
        let already_applied = applied.as_ref().map(|a| a.0).unwrap_or(false);
        let has_animated_skeleton = anims.as_ref().map(|a| !a.player_entities.is_empty()).unwrap_or(false);

        if stats.is_dead {
            if already_applied {
                continue;
            }
            if let Some(ref mut anims) = anims {
                anims.current = AvatarAnimState::Death;
                anims.action_timer = None;
                let node = anims.node_for_state(AvatarAnimState::Death);
                for &player_entity in &anims.player_entities {
                    if let Ok(mut player) = anim_players.get_mut(player_entity) {
                        player.stop_all();
                        player.play(node);
                    }
                }
            }
            // Si pas d'animation squelettique (modèle statique / fallback), basculer sur le flanc (roll autour de l'axe X)
            if !has_animated_skeleton {
                transform.rotation *= Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
                transform.translation.y -= 0.15;
            }
            match applied {
                Some(mut a) => a.0 = true,
                None => {
                    commands.entity(entity).insert(DeathPoseApplied(true));
                }
            }
        } else if already_applied {
            // Revenu à la vie (ou flag mort obsolète corrigé) -- annule la pose.
            if !has_animated_skeleton {
                transform.rotation *= Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
                transform.translation.y += 0.15;
            }
            if let Some(mut a) = applied {
                a.0 = false;
            }
        }
    }
}

/// TSK-613 : nom affiche d'un sort (Spell.dbc par le cache d'icones, sinon la table locale).
fn nom_du_sort(icones: Option<&crate::icon_cache::IconCache>, spell_id: u32) -> String {
    icones.and_then(|i| i.get_spell_name(spell_id)).map(str::to_string)
        .unwrap_or_else(|| crate::spell_ui::spell_info(spell_id).0.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-1070 : un ogre qui poursuit en combat (attaque rearmee) court, il ne glisse plus dans sa
    /// pose d'attaque ; a l'arret, l'attaque continue.
    #[test]
    fn une_creature_qui_se_deplace_court_meme_pendant_une_attaque() {
        assert_eq!(etat_d_animation_distant(true, AvatarAnimState::Attack, 7.0, 4.75), AvatarAnimState::Run);
        assert_eq!(etat_d_animation_distant(true, AvatarAnimState::Wound, 2.0, 4.75), AvatarAnimState::Walk);
        assert_eq!(etat_d_animation_distant(true, AvatarAnimState::Attack, 0.0, 4.75), AvatarAnimState::Attack);
        assert_eq!(etat_d_animation_distant(false, AvatarAnimState::Run, 0.0, 4.75), AvatarAnimState::Idle);
    }

    /// TSK-775 : un garde qui patrouille (`SMSG_MONSTER_MOVE` a 2,5 yd/s, puis a 7 yd/s) marche puis court ; arrive,
    /// il s'arrete. La vitesse vient de la spline du paquet (points et duree), pas d'un champ a part.
    #[test]
    fn tsk775_un_pnj_qui_se_deplace_marche_ou_court_selon_sa_spline() {
        let origine = crate::tiles::WorldOrigin { x: 0.0, y: 0.0 };
        let depart = to_scene(100.0, 200.0, 10.0, 0.0, 0.0);
        // 10 yd en deux segments de 5 yd, en 4 s : 2,5 yd/s.
        let points = [SplinePoint { x: 105.0, y: 200.0, z: 10.0 }, SplinePoint { x: 110.0, y: 200.0, z: 10.0 }];
        let mut marche = spline_to_interpolation(depart, &points, 4000, &origine);
        let v = vitesse_de_deplacement(&marche);
        assert!((v - 2.5).abs() < 0.05, "vitesse {v}");
        assert_eq!(etat_d_animation_distant(false, AvatarAnimState::Idle, v, 4.75), AvatarAnimState::Walk);
        let course = spline_to_interpolation(depart, &points, 1429, &origine);
        let v = vitesse_de_deplacement(&course);
        assert!((v - 7.0).abs() < 0.1, "vitesse {v}");
        assert_eq!(etat_d_animation_distant(false, AvatarAnimState::Walk, v, 4.75), AvatarAnimState::Run);
        // Second segment : toujours en marche ; arrive au bout : a l'arret.
        marche.elapsed = marche.duration;
        let (suivant, duree) = marche.queue.pop_front().unwrap();
        marche.from = marche.to;
        marche.to = suivant;
        marche.duration = duree;
        marche.elapsed = 0.0;
        assert_eq!(etat_d_animation_distant(false, AvatarAnimState::Walk, vitesse_de_deplacement(&marche), 4.75), AvatarAnimState::Walk);
        marche.elapsed = marche.duration;
        assert_eq!(vitesse_de_deplacement(&marche), 0.0);
        assert_eq!(etat_d_animation_distant(false, AvatarAnimState::Walk, 0.0, 4.75), AvatarAnimState::Idle);
    }

    #[test]
    fn tsk760_destruction_sur_mort_garde_l_entite_morte_puis_la_retire() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<MortsDetruits>()
            .init_resource::<TrackedEntities>()
            .add_systems(Update, detruire_apres_mort_system);
        let entity = app.world_mut().spawn(NameplateStats::default()).id();
        app.world_mut().resource_mut::<TrackedEntities>().0.insert(42, entity);
        app.world_mut().resource_mut::<MortsDetruits>().0.push(42);

        app.update();
        let vivant = app.world().get_entity(entity).is_ok();
        let mort = app.world().get::<NameplateStats>(entity).is_some_and(|s| s.is_dead);
        assert!(vivant && mort, "l'entité reste, marquée morte (effet de mort)");

        app.world_mut().get_mut::<DisparitionApresMort>(entity).unwrap().0.tick(quest3d_plateforme::time::Duration::from_secs(4));
        app.update();
        assert!(app.world().get_entity(entity).is_err(), "retirée après le délai");
        assert!(!app.world().resource::<TrackedEntities>().0.contains_key(&42));
    }

    #[test]
    fn test_quest_log_merge_lifecycle() {
        let mut qlog = QuestLog::default();
        let mut fields = UpdateFields::default();

        // 1. Quête acceptée (slot 0: id 4641)
        fields.quest_log[0][0] = Some(4641);
        fields.quest_log[0][1] = Some(0);
        fields.quest_log[0][2] = Some(0);
        fields.quest_log[0][3] = Some(0);
        fields.quest_log[0][4] = Some(0);

        let changes = qlog.merge(&fields);
        assert_eq!(changes, vec![QuestLogChange::Added { quest_id: 4641 }]);
        assert_eq!(qlog.entries[0].as_ref().map(|e| e.quest_id), Some(4641));
        assert_eq!(qlog.entries[0].as_ref().map(|e| e.complete), Some(false));

        // 2. Progression d'objectif (tuer 3/10 monstres)
        let mut update_fields = UpdateFields::default();
        update_fields.quest_log[0][2] = Some(3); // counts_lo = 3
        let changes2 = qlog.merge(&update_fields);
        assert_eq!(
            changes2,
            vec![QuestLogChange::ObjectiveUpdated {
                quest_id: 4641,
                counts: [3, 0, 0, 0]
            }]
        );
        assert_eq!(qlog.entries[0].as_ref().unwrap().counts[0], 3);

        // 3. Quête terminée (state bit 0 = 1)
        let mut complete_fields = UpdateFields::default();
        complete_fields.quest_log[0][1] = Some(1);
        let changes3 = qlog.merge(&complete_fields);
        assert_eq!(changes3, vec![QuestLogChange::Completed { quest_id: 4641 }]);
        assert!(qlog.entries[0].as_ref().unwrap().complete);

        // 4. Retrait de la quête après rendu
        qlog.remove_by_quest_id(4641);
        assert!(qlog.entries[0].is_none());
    }
}

/// Cibles visuelles d'un `SMSG_SPELL_GO`, sans doublon, dans l'ordre : les
/// touchees puis les ratees. Retour E du 27/09 (mesure run231 : 1 ratee,
/// 0 destination) : une cible ratee (esquive, resistance, immunite) recoit
/// quand meme le projectile, comme dans le client ; ignorees, elles
/// laissaient un sort rate sans aucun visuel.
fn cibles_du_sort(hits: &[u64], misses: &[quest3d_net::world::combat::SpellMiss]) -> Vec<u64> {
    let mut vues = std::collections::HashSet::new();
    hits.iter().copied().chain(misses.iter().map(|m| m.target)).filter(|g| vues.insert(*g)).collect()
}

#[cfg(test)]
mod tests_cibles_du_sort {
    use super::cibles_du_sort;
    use quest3d_net::world::combat::SpellMiss;

    #[test]
    fn une_cible_ratee_recoit_le_projectile() {
        let rate = |g| SpellMiss { target: g, reason: 2, reflect_result: None };
        assert_eq!(cibles_du_sort(&[], &[rate(7)]), vec![7]);
        assert_eq!(cibles_du_sort(&[5, 5], &[rate(5), rate(9)]), vec![5, 9]);
    }
}

#[cfg(test)]
mod tests_tsk737 {
    use super::*;

    #[test]
    fn la_cible_se_recompose_et_zero_veut_dire_aucune() {
        let mut s = NameplateStats::default();
        assert_eq!(s.cible_guid(), None, "jamais recue");
        s.target_lo = Some(0x1234);
        s.target_hi = Some(0xF130);
        assert_eq!(s.cible_guid(), Some(0xF130_0000_1234));
        s.target_lo = Some(0);
        s.target_hi = Some(0);
        assert_eq!(s.cible_guid(), None, "cible effacee");
    }

    #[test]
    fn le_familier_se_lit_de_unit_field_summon() {
        // TSK-807 : champs 8/9 du joueur ; zero = pas de familier.
        let mut s = PlayerStats::default();
        assert_eq!(s.familier_guid(), None);
        let mut champs = quest3d_net::world::update_object::UpdateFields {
            summon_lo: Some(0x1234),
            summon_hi: Some(0xF140),
            ..Default::default()
        };
        s.merge(&champs);
        assert_eq!(s.familier_guid(), Some(0xF140_0000_1234));
        champs.summon_lo = Some(0);
        champs.summon_hi = Some(0);
        s.merge(&champs);
        assert_eq!(s.familier_guid(), None, "familier renvoye");
    }

    #[test]
    fn tapee_par_un_autre_exclut_la_liste_de_menace_commune() {
        let mut s = NameplateStats::default();
        assert!(!s.tapee_par_un_autre());
        s.dynamic_flags = Some(0x4);
        assert!(s.tapee_par_un_autre());
        s.dynamic_flags = Some(0x4 | 0x8);
        assert!(!s.tapee_par_un_autre(), "TAPPED_BY_PLAYER (tapee par le joueur lui-meme) : pas grise");
    }

    #[test]
    fn tsk727_le_charmeur_se_lit_de_unit_field_charmedby() {
        let mut s = NameplateStats::default();
        assert!(!s.charmee());
        let mut champs = quest3d_net::world::update_object::UpdateFields {
            charmed_by_lo: Some(0x99),
            charmed_by_hi: Some(0),
            ..Default::default()
        };
        s.merge(&champs);
        assert!(s.charmee());
        // Une mise a jour sans le champ ne l'efface pas ; un GUID nul le leve.
        s.merge(&quest3d_net::world::update_object::UpdateFields::default());
        assert!(s.charmee());
        champs.charmed_by_lo = Some(0);
        s.merge(&champs);
        assert!(!s.charmee(), "liberee");
        let mut p = PlayerStats::default();
        champs.charmed_by_lo = Some(7);
        p.merge(&champs);
        assert_eq!(p.charmed_by_lo, Some(7));
    }

    #[test]
    fn une_creature_neutre_qui_cible_le_joueur_devient_hostile() {
        // Faction 7 hors table chargee : repli de secours (bestiole niveau 1, 5 PV : neutre).
        let mut s = NameplateStats { faction_template: Some(7), max_health: Some(5), level: Some(1), ..Default::default() };
        let joueur = 0x1234u64;
        assert_eq!(s.reaction_en_combat(false, Some(joueur)), UnitReaction::Neutral, "ne cible personne");
        s.target_lo = Some(joueur as u32);
        s.target_hi = Some((joueur >> 32) as u32);
        assert_eq!(s.reaction_en_combat(false, Some(joueur)), UnitReaction::Hostile, "cible le joueur");
        assert_eq!(s.reaction_en_combat(false, Some(0x99)), UnitReaction::Neutral, "cible un autre");
        assert_eq!(s.reaction_en_combat(false, None), UnitReaction::Neutral, "joueur inconnu");
    }
}

#[cfg(test)]
mod tests_tables_hors_bake {
    use super::*;

    /// TSK-756 : `entry -> display_id` est lu sous `assets/`, sans le dossier du bake.
    #[test]
    fn la_table_entry_display_est_dans_assets() {
        if !std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/creature_entry_to_display.json")).existe() {
            eprintln!("assets/creature_entry_to_display.json absent : test ignore");
            return;
        }
        let data = quest3d_plateforme::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/creature_entry_to_display.json"))
            .expect("assets/creature_entry_to_display.json");
        let table: HashMap<u32, u32> = serde_json::from_str(&data).unwrap();
        assert!(table.len() > 10_000, "table amputee : {}", table.len());
    }
}

#[cfg(test)]
mod tests_budget_mises_a_jour {
    use super::budget_epuise;
    use quest3d_plateforme::time::Duration;

    #[test]
    fn au_moins_une_mise_a_jour_meme_budget_depasse() {
        assert!(!budget_epuise(0, Duration::from_secs(5), Duration::from_millis(4)));
    }

    #[test]
    fn s_arrete_une_fois_le_budget_atteint() {
        let budget = Duration::from_millis(4);
        assert!(!budget_epuise(3, Duration::from_millis(3), budget));
        assert!(budget_epuise(3, Duration::from_millis(4), budget));
    }
}

#[cfg(test)]
mod tests_tsk1142 {
    use super::*;
    use quest3d_net::world::update_object::{Ancrage, Position};

    fn creation(guid: u64, x: f32, transport: Option<Ancrage>) -> ObjectUpdate {
        let position = Some(Position { x, y: 0.0, z: 0.0, orientation: 0.0, transport });
        ObjectUpdate::Create { guid, object_type: ObjectType::Unit, position, fields: UpdateFields::default() }
    }

    /// TSK-1183 : une cible annoncee mais pas encore creee se vise a sa position annoncee.
    #[test]
    fn une_cible_en_file_donne_sa_position() {
        let ancre = Ancrage { guid: 9, x: 0.0, y: 0.0, z: 0.0, orientation: 0.0 };
        let file = VecDeque::from(vec![creation(7, 12.0, None), creation(8, 5.0, Some(ancre))]);
        assert_eq!(super::position_en_attente(&file, 7).map(|p| p.x), Some(12.0));
        assert!(super::position_en_attente(&file, 8).is_none(), "sur un transport : pas de position monde");
        assert!(super::position_en_attente(&file, 3).is_none());
    }

    fn ordre(file: &VecDeque<ObjectUpdate>) -> Vec<(char, u64)> {
        file.iter()
            .map(|u| match u {
                ObjectUpdate::Create { guid, .. } => ('C', *guid),
                ObjectUpdate::Values { guid, .. } => ('V', *guid),
                ObjectUpdate::OutOfRange(g) => ('O', g[0]),
                _ => ('?', 0),
            })
            .collect()
    }

    #[test]
    fn les_creations_proches_passent_en_tete_sans_inverser_un_meme_guid() {
        let ancre = Ancrage { guid: 9, x: 0.0, y: 0.0, z: 0.0, orientation: 0.0 };
        let mut file = VecDeque::from(vec![
            creation(1, 500.0, None),
            ObjectUpdate::Values { guid: 1, fields: UpdateFields::default() },
            ObjectUpdate::OutOfRange(vec![2]),
            creation(2, 1.0, None),
            creation(3, 50.0, None),
            creation(4, 2.0, Some(ancre)),
            creation(5, 10.0, None),
        ]);
        prioriser_les_creations(&mut file, Vec3::ZERO);
        // 2 (sorti puis revenu) et 4 (sur un transport) gardent leur place relative ; 1 reste avant sa mise a jour.
        assert_eq!(
            ordre(&file),
            vec![('C', 5), ('C', 3), ('C', 1), ('V', 1), ('O', 2), ('C', 2), ('C', 4)]
        );
    }
}

#[cfg(test)]
mod tests_tsk770 {
    use super::*;

    fn objet(display_id: u32) -> ItemInfo {
        ItemInfo { display_id, ..Default::default() }
    }

    /// Un joueur distant annonce l'entree de ses objets ; l'affichage vient du cache d'objets, et une
    /// entree encore inconnue est signalee pour etre demandee au serveur.
    #[test]
    fn l_equipement_visible_resout_les_affichages_et_signale_les_inconnues() {
        let mut fields = UpdateFields::default();
        fields.visible_item_entries[4] = Some(4_000_000_100); // torse, connu
        fields.visible_item_entries[7] = Some(4_000_000_200); // pieds, inconnu
        fields.visible_item_entries[15] = Some(0); // main droite videe
        let mut cache = NameCache::default();
        cache.items.insert(4_000_000_100, objet(555));
        let (affichages, inconnues) = equipement_visible(&fields, &cache);
        assert_eq!(affichages[4], Some(555));
        assert_eq!(affichages[7], None);
        assert_eq!(affichages[15], None);
        assert_eq!(inconnues, vec![4_000_000_200]);
    }
}

#[cfg(test)]
mod tests_tsk781 {
    use super::*;
    use quest3d_net::world::name_query::ItemSpell;

    /// `CMSG_USE_ITEM` doit annoncer le sort a l'utilisation de l'objet (declencheur 0), pas 0 : le
    /// serveur ignore en silence une demande dont le sort est inconnu.
    #[test]
    fn le_sort_d_utilisation_est_celui_du_declencheur_zero() {
        let mut cache = NameCache::default();
        let info = ItemInfo {
            spells: vec![
                ItemSpell { spell: 111, trigger: 1, cooldown_ms: 0, category: 0 }, // a l'equipement
                ItemSpell { spell: 8690, trigger: 0, cooldown_ms: 900_000, category: 1176 },
            ],
            ..Default::default()
        };
        cache.items.insert(6948, info);
        cache.item_guid_to_entry.insert(0x4000_0000_0000_00AE, 6948);
        assert_eq!(cache.sort_d_utilisation(6948), 8690);
        assert_eq!(cache.sort_d_utilisation_du_guid(0x4000_0000_0000_00AE), 8690);
        assert_eq!(cache.sort_d_utilisation(1), 0, "objet inconnu : 0");
    }

    /// TSK-1429 : une armure du corps changee recree le joueur ; casque, epaules et armes non. Le bloc
    /// recree garde les nouveaux objets et la vie du moment ; la position revient de la scene.
    #[test]
    fn tsk1429_un_joueur_distant_qui_change_d_armure_est_recree_a_jour() {
        let mut avant = [0u32; 19];
        avant[4] = 100;
        let mut apres = avant;
        apres[0] = 7;
        apres[15] = 8;
        assert!(!armure_du_corps_changee(&avant, &apres), "casque et arme suivent sans recreation");
        for e in EMPLACEMENTS_DU_CORPS {
            let mut apres = avant;
            apres[e] += 1;
            assert!(armure_du_corps_changee(&avant, &apres), "emplacement {e}");
        }

        let mut creation = UpdateFields { race: Some(1), health: Some(50), max_health: Some(100), ..Default::default() };
        creation.visible_item_entries[4] = Some(100);
        let mut stats = NameplateStats::from(&creation);
        let mut values = UpdateFields { health: Some(80), ..Default::default() };
        values.visible_item_entries[4] = Some(0);
        values.visible_item_entries[7] = Some(200);
        stats.merge(&values);
        let recree = creation_a_jour(&creation, &stats);
        assert_eq!((recree.visible_item_entries[4], recree.visible_item_entries[7]), (Some(0), Some(200)), "torse retire, bottes mises");
        assert_eq!((recree.health, recree.max_health, recree.race), (Some(80), Some(100), Some(1)));

        let (ox, oy) = (1000.0, 2000.0);
        let t = Transform::from_translation(to_scene(1010.0, 1990.0, 55.0, ox, oy)).with_rotation(Quat::from_rotation_y(1.2 + M2_YAW_OFF));
        let p = position_de_la_scene(&t, ox, oy);
        assert!((p.x - 1010.0).abs() < 1e-3 && (p.y - 1990.0).abs() < 1e-3 && (p.z - 55.0).abs() < 1e-3, "{p:?}");
        assert!((p.orientation - 1.2).abs() < 1e-4, "lacet {}", p.orientation);
    }

    /// TSK-811 C08 : une mise à jour sans `BYTES_0` suit la ressource retenue à la création.
    #[test]
    fn la_ressource_active_suit_les_mises_a_jour_sans_bytes_0() {
        let mut stats = PlayerStats::default();
        let mut creation = UpdateFields {
            power_type: Some(0),
            ..Default::default()
        };
        creation.powers[0] = Some(3738);
        creation.max_powers[0] = Some(3738);
        stats.merge(&creation);
        assert_eq!((stats.power, stats.max_power), (Some(3738), Some(3738)));
        let mut lancement = UpdateFields::default();
        lancement.powers[0] = Some(3447);
        stats.merge(&lancement);
        assert_eq!(stats.power, Some(3447));
        let mut autre = UpdateFields::default();
        autre.powers[3] = Some(100);
        stats.merge(&autre);
        assert_eq!(stats.power, Some(3447), "une autre ressource ne touche pas la ressource active");
    }
}

/// TSK-1188 : animation du joueur pour un sort abouti sans incantation : vrai pour un coup d'arme
/// (ecole physique : Frappe heroique, Pourfendre, Attaque pernicieuse), faux pour un geste de sort.
fn animation_de_sort_abouti(spell_id: u32) -> bool {
    quest3d_combat::deduce_spell_school(spell_id) == quest3d_combat::SpellSchool::Physical
}

#[cfg(test)]
mod tests_tsk1188 {
    #[test]
    fn les_techniques_du_guerrier_frappent_et_les_sorts_se_lancent() {
        for s in [78, 772, 6343, 845, 1752] {
            assert!(super::animation_de_sort_abouti(s), "{s} : coup attendu");
        }
        for s in [133, 5176, 403, 585] {
            assert!(!super::animation_de_sort_abouti(s), "{s} : geste de sort attendu");
        }
    }
}

#[cfg(test)]
mod tests_tsk767_reportees {
    use super::*;

    fn creer(guid: u64) -> ObjectUpdate {
        ObjectUpdate::Create { guid, object_type: ObjectType::Unit, position: None, fields: Default::default() }
    }
    fn spline(guid: u64) -> ObjectUpdate {
        ObjectUpdate::Spline { guid, points: vec![], duration_ms: 1 }
    }

    /// Budget atteint : la creation et la spline de la meme entite attendent, dans l'ordre ; la spline d'une autre
    /// entite passe.
    #[test]
    fn les_mises_a_jour_bon_marche_passent_quand_le_budget_est_atteint() {
        let mut r = Reportees::default();
        assert!(r.filtrer(creer(1), true).is_none());
        assert!(r.filtrer(spline(1), false).is_none());
        assert!(r.filtrer(spline(2), true).is_some());
        assert!(r.filtrer(creer(3), false).is_some());
        let mut file: VecDeque<ObjectUpdate> = VecDeque::from(vec![spline(9)]);
        r.remettre(&mut file);
        assert!(matches!(file[0], ObjectUpdate::Create { guid: 1, .. }));
        assert!(matches!(file[1], ObjectUpdate::Spline { guid: 1, .. }));
        assert!(matches!(file[2], ObjectUpdate::Spline { guid: 9, .. }));
    }
}

#[cfg(test)]
mod tests_tsk1351 {
    use super::{etat_au_palier, AvatarAnimState as E};

    /// Au palier 3 (vol), l'arret, la marche et la course passent a leurs variantes de vol ; les autres etats
    /// (attaque, mort) et les autres paliers sont inchanges.
    #[test]
    fn tsk1351_en_vol_les_etats_au_sol_deviennent_des_etats_de_vol() {
        assert_eq!(etat_au_palier(E::Idle, 3), E::FlyIdle);
        assert_eq!(etat_au_palier(E::Walk, 3), E::FlyWalk);
        assert_eq!(etat_au_palier(E::Run, 3), E::FlyRun);
        assert_eq!(etat_au_palier(E::Attack, 3), E::Attack);
        assert_eq!(etat_au_palier(E::Idle, 0), E::Idle);
        assert_eq!(etat_au_palier(E::Idle, 2), E::Idle);
    }
}

#[cfg(test)]
mod tests_emplacement_de_quete {
    /// TSK-1451 : compteurs = quatre tranches de 16 bits des deux mots (poids faible d'abord), etat sur deux bits.
    #[test]
    fn un_emplacement_de_quete_se_decode() {
        assert!(super::decode_quest_slot(&[0, 1, 2, 3, 4]).is_none());
        let e = super::decode_quest_slot(&[42, 3, 0x0003_0002, 0x0005_0004, 0]).unwrap();
        assert_eq!((e.quest_id, e.complete, e.failed, e.counts), (42, true, true, [2, 3, 4, 5]));
        let e = super::decode_quest_slot(&[7, 0, 0xFFFF_0000, 0x0000_FFFF, 9]).unwrap();
        assert_eq!((e.complete, e.failed, e.counts), (false, false, [0, 0xFFFF, 0xFFFF, 0]));
    }
}
