// QN-8 -- parsing SMSG_UPDATE_OBJECT (+ variante compressée) et application
// aux entités Bevy, avec budget de temps par frame.
//
// Les positions (blocs CREATE_OBJECT/MOVEMENT) et les « update fields »
// (display id, vie, puissance, niveau, faction, equipement...) sont decodes et
// remontes par `UpdateObjectEvent` ; le masque sert aussi a avancer la lecture
// des champs ignores (sinon tout paquet suivant desynchronise). TSK-920 :
// le type d'objet est memorise par GUID pour les blocs VALUES. TSK-1451 : enveloppe, mouvement et masque
// decodes d'apres AzerothCore (`UpdateData::BuildPacket`, `Object::BuildMovementUpdate`,
// `Unit::BuildMovementPacket`, `Object::BuildValuesUpdate`) ; trajectoire, vehicule et rotation sont sautes.

use crate::packet::Packet;

use super::socket::zlib_decompress;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectType {
    Object,
    Item,
    Container,
    Unit,
    Player,
    GameObject,
    DynamicObject,
    Corpse,
    Unknown(u8),
}

impl From<u8> for ObjectType {
    fn from(value: u8) -> Self {
        match value {
            0 => ObjectType::Object,
            1 => ObjectType::Item,
            2 => ObjectType::Container,
            3 => ObjectType::Unit,
            4 => ObjectType::Player,
            5 => ObjectType::GameObject,
            6 => ObjectType::DynamicObject,
            7 => ObjectType::Corpse,
            other => ObjectType::Unknown(other),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Position {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub orientation: f32,
    /// TSK-819 : present quand l'objet est pose sur un transport (`MOVEMENTFLAG_ONTRANSPORT`). WoWee ignore alors
    /// `x/y/z` et recompose le monde depuis cette pose locale et la position courante du transport.
    pub transport: Option<Ancrage>,
}

/// TSK-819 -- pose d'un passager dans le repere de son transport (coordonnees serveur).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ancrage {
    pub guid: u64,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub orientation: f32,
}

/// Point 3D "brut" (coordonnées serveur), sans orientation -- distinct de
/// `Position` : un waypoint de spline (TSK-088) n'a pas d'orientation
/// propre, elle est recalculée côté consommateur depuis le delta du segment
/// parcouru (cf. `net_entities::interpolate_remote_movement_system`,
/// tickets/TSK-089.md).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SplinePoint {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

#[derive(Debug, Clone)]
pub enum ObjectUpdate {
    /// Nouvelle entité visible -- `position` est `None` si le bloc de
    /// mouvement n'était pas présent (objet statique sans UPDATEFLAG_LIVING
    /// ni UPDATEFLAG_STATIONARY_POSITION -- rare, ex. certains conteneurs).
    Create { guid: u64, object_type: ObjectType, position: Option<Position>, fields: UpdateFields },
    /// Mise à jour de position d'une entité déjà connue (bloc MOVEMENT).
    Movement { guid: u64, position: Position },
    /// Mise à jour de champs (vie, display id...) -- voir `UpdateFields`.
    Values { guid: u64, fields: UpdateFields },
    /// Entités qui sortent de la zone de vue -- à despawn côté ECS.
    OutOfRange(Vec<u64>),
    /// TSK-088 -- trajectoire (spline) d'un mob piloté par l'IA serveur,
    /// `SMSG_MONSTER_MOVE` : `points` est le chemin à parcourir dans l'ordre
    /// (waypoints intermédiaires puis destination finale, position de
    /// départ exclue), à répartir sur `duration_ms` -- consommé par
    /// `net_entities::apply_object_updates_system` (TSK-089) plutôt que
    /// `Movement` (snap instantané, pas de notion de durée/trajectoire).
    Spline { guid: u64, points: Vec<SplinePoint>, duration_ms: u32 },
    /// TSK-819 -- `SMSG_MONSTER_MOVE_TRANSPORT` : meme trajectoire qu'un `Spline`, mais les points sont dans le
    /// repere du transport `transport` (coordonnees serveur locales), pas dans le monde.
    SplineSurTransport { guid: u64, transport: u64, points: Vec<SplinePoint>, duration_ms: u32 },
    /// TSK-819 -- progression (ms) d'un transport (navire, zeppelin, ascenseur) lue du bloc de creation
    /// (`UPDATEFLAG_TRANSPORT`). Le serveur n'envoie pas la position d'un transport en mouvement : le client la
    /// calcule depuis cette progression. Emise juste apres le `Create` du meme objet.
    TransportProgress { guid: u64, progress_ms: u32, position: Option<Position> },
}

/// Sous-ensemble des "update fields" qu'on sait interpréter (TSK-082,
/// QN-7ter) -- les autres sont lus (pour avancer correctement dans le
/// paquet) mais leur valeur est jetée. Indices de wire tirés de wowee
/// `Data/expansions/wotlk/update_fields.json` (client WotLK build 12340,
/// cf. `net/world/opcodes.rs`).
#[derive(Debug, Clone)]
pub struct UpdateFields {
    /// `OBJECT_FIELD_ENTRY` -- entrée creature_template/gameobject_template
    /// (pas encore résolue en nom/modèle côté client, cf. TSK-082 volet 1).
    pub entry: Option<u32>,
    /// `UNIT_FIELD_DISPLAYID` -- id de modèle, pas encore exploité pour le
    /// rendu (placeholders génériques par `ObjectType`, cf. TSK-079).
    pub display_id: Option<u32>,
    /// `UNIT_FIELD_NATIVEDISPLAYID` du joueur : son apparence hors forme (TSK-813).
    pub native_display_id: Option<u32>,
    /// TSK-730 : `UNIT_FIELD_MOUNTDISPLAYID` (0 = pas de monture).
    pub mount_display_id: Option<u32>,
    /// TSK-1351 : palier d'animation de l'unite (`AnimTier` 4.4 : 0 sol, 1 nage, 2 survol, 3 vol). Le client joue la
    /// variante de son palier (`AnimationData.BehaviorTier`) : un dragon en vol stationnaire bat des ailes.
    pub anim_tier: Option<u8>,
    /// TSK-488 -- type d'un GameObject (`GAMEOBJECT_BYTES_1`, octet 1) :
    /// 19 boite aux lettres, 34 coffre de guilde...
    pub gameobject_type: Option<u8>,
    /// TSK-989 -- etat d'un GameObject (`GAMEOBJECT_BYTES_1`, octet 0) : 0 actif (porte ouverte),
    /// 1 pret (fermee), 2 actif alternatif.
    pub gameobject_state: Option<u8>,
    /// TSK-989 -- `GAMEOBJECT_FLAGS` (0x200 endommage, 0x400 detruit pour un batiment).
    pub gameobject_flags: Option<u32>,
    pub health: Option<u32>,
    pub max_health: Option<u32>,
    /// `UNIT_FIELD_LEVEL` -- TSK-156, coloration des nameplates (delta au
    /// niveau du joueur).
    pub level: Option<u32>,
    /// Ressource secondaire (mana/rage/énergie/...) -- `power`/`max_power`
    /// sont déjà résolus vers l'emplacement actif via le type de ressource
    /// (octet haut de `UNIT_FIELD_BYTES_0`, cf. WoWee
    /// `EntityController::onUpdateFieldChanged`, `(val >> 24) & 0xFF`),
    /// pas les 7 emplacements `POWER1..7`/`MAXPOWER1..7` bruts -- TSK-156
    /// n'affiche que la ressource active.
    pub power: Option<u32>,
    pub max_power: Option<u32>,
    /// Type de ressource active (octet 3 de `UNIT_FIELD_BYTES_0`), quand il est annoncé.
    pub power_type: Option<u8>,
    /// Les sept ressources, dans l'unité affichée (rage et puissance runique ÷ 10). Une mise à
    /// jour de valeurs ne porte pas `BYTES_0` : sans ces tableaux, la ressource ne bougeait
    /// plus après l'entrée en jeu (TSK-811 C08).
    pub powers: [Option<u32>; 7],
    pub max_powers: [Option<u32>; 7],
    /// `UNIT_FIELD_BASE_MANA` -- mana de base, sur laquelle les sorts « X % de la
    /// mana de base » prennent leur coût (AC `SpellInfo.cpp:2890`). TSK-791.
    pub base_mana: Option<u32>,
    /// `UNIT_FIELD_BASE_HEALTH` -- vie de base, pour les sorts qui coûtent un pourcentage
    /// de vie (AC `SpellInfo.cpp:2886`). Privé : seul le joueur la reçoit. TSK-811.
    pub base_health: Option<u32>,
    /// Forme de métamorphose (`UNIT_FIELD_BYTES_2`, octet 3 ; AC `Unit.h:2010`). TSK-812.
    pub shapeshift_form: Option<u8>,
    /// `UNIT_FIELD_POWER_COST_MODIFIER[0..7]` -- coût plat ajouté, par école (privé). TSK-811.
    pub power_cost_modifier: [Option<i32>; 7],
    /// `UNIT_FIELD_POWER_COST_MULTIPLIER[0..7]` -- le coût est multiplié par `1 + valeur`,
    /// par école (privé). TSK-811.
    pub power_cost_multiplier: [Option<f32>; 7],
    /// TSK-157 -- `UNIT_FIELD_STAT0..4` (STR/AGI/STA/INT/SPI), déjà
    /// agrégées bonus d'équipement inclus côté serveur (cf. WoWee
    /// `game_handler.hpp:371`) -- rien à recalculer côté client.
    pub stats: [Option<u32>; 5],
    /// `UNIT_FIELD_RESISTANCES[0..7]` -- index 0 = armure, 1..6 = résistances
    /// élémentaires, même remarque "déjà agrégé" que `stats`.
    pub resistances: [Option<u32>; 7],
    pub attack_power: Option<u32>,
    /// TSK-807 : experience du familier et seuil du niveau suivant (`UNIT_FIELD_PETEXPERIENCE`, `_PETNEXTLEVELEXP`).
    pub pet_xp: Option<u32>,
    pub pet_xp_max: Option<u32>,
    pub ranged_attack_power: Option<u32>,
    /// TSK-542 palier B. Millisecondes ; `[main, off-hand]`.
    pub base_attack_time: [Option<u32>; 2],
    pub ranged_attack_time: Option<u32>,
    pub min_damage: Option<f32>,
    pub max_damage: Option<f32>,
    pub min_offhand_damage: Option<f32>,
    pub max_offhand_damage: Option<f32>,
    pub min_ranged_damage: Option<f32>,
    pub max_ranged_damage: Option<f32>,
    /// Regeneration de mana hors combat et en incantation (rang 0 des sept).
    pub mana_regen: Option<f32>,
    pub mana_regen_interrupted: Option<f32>,
    /// TSK-802 -- `UNIT_MOD_CAST_SPEED` (champ 80, flottant) : facteur d'incantation de la hate
    /// (1,0 sans hate, 0,8 a 25 %), qui reduit aussi la recharge globale des sorts.
    pub mod_cast_speed: Option<f32>,
    /// TSK-542 palier B -- statistiques de combat du joueur, servies telles
    /// quelles par le serveur. Le client d'origine ne les recalcule pas : il
    /// les affiche. Les pourcentages arrivent en flottants (bits d'un `f32`),
    /// les cotes et l'expertise en entiers. `ObjectType::Player` uniquement,
    /// et seulement pour son propre personnage (champs PRIVATE).
    pub crit_percentage: Option<f32>,
    pub ranged_crit_percentage: Option<f32>,
    /// `PLAYER_SPELL_CRIT_PERCENTAGE1` et les six écoles qui suivent.
    pub spell_crit_percentage: [Option<f32>; 7],
    pub dodge_percentage: Option<f32>,
    pub parry_percentage: Option<f32>,
    pub block_percentage: Option<f32>,
    /// En *points* d'expertise, pas en pourcent -- la fiche affiche les points
    /// et en déduit le quart de pourcent par point.
    pub expertise: Option<u32>,
    pub offhand_expertise: Option<u32>,
    /// Les 25 cotes de combat (`PLAYER_FIELD_COMBAT_RATING_1`). Indexées ici
    /// à partir de 0, alors que les constantes `CR_*` du FrameXML comptent à
    /// partir de 1 : la conversion se fait au pont Lua, une seule fois.
    pub combat_ratings: [Option<u32>; 25],
    /// Puissance des sorts par école (`PLAYER_FIELD_MOD_DAMAGE_DONE_POS`) et
    /// bonus de soins.
    pub spell_damage_done: [Option<u32>; 7],
    /// TSK-839 : malus de degats par ecole (`PLAYER_FIELD_MOD_DAMAGE_DONE_NEG`, entiers signes, negatifs)
    /// et multiplicateur de degats (`PLAYER_FIELD_MOD_DAMAGE_DONE_PCT`, flottants, 1,0 sans modificateur).
    pub damage_done_neg: [Option<i32>; 7],
    pub damage_done_pct: [Option<f32>; 7],
    /// TSK-619 : valeur de blocage du bouclier (`PLAYER_SHIELD_BLOCK`) et penetration des sorts
    /// (`PLAYER_FIELD_MOD_TARGET_RESISTANCE`, negative : -10 = 10 points de penetration).
    pub shield_block: Option<u32>,
    pub mod_target_resistance: Option<i32>,
    pub spell_healing_done: Option<u32>,
    /// TSK-1408 : maitrise (pourcentage, Cata seulement) et niveau d'objet moyen `[ensemble, equipe]` (Cata).
    pub mastery: Option<f32>,
    pub average_item_level: [Option<f32>; 2],
    /// TSK-157 -- GUID (item) équipé par slot, `PLAYER_FIELD_INV_SLOT_HEAD`
    /// (19 emplacements équipement, chacun low+high dword) -- identité
    /// seulement (affichage), pas les stats de l'objet lui-même (déjà
    /// comptées dans `stats`/`resistances`/`attack_power` côté serveur).
    /// `ObjectType::Player` uniquement.
    pub equipped_items: [Option<u64>; 19],
    /// TSK-197 : Entrées d'objets visibles équipés (`PLAYER_VISIBLE_ITEM_1_ENTRYID` 283..321).
    pub visible_item_entries: [Option<u32>; 19],
    /// TSK-1040 : armes d'une creature, `UNIT_VIRTUAL_ITEM_SLOT_ID` 56..58 (main droite, main gauche,
    /// distance). Des entrees d'objet (AzerothCore `Creature::SetVirtualItem`), 0 = main vide.
    pub virtual_items: [Option<u32>; 3],
    /// TSK-170 -- 4 emplacements de sacs équipés (slots 19..22).
    pub bag_items: [Option<u64>; 4],
    /// TSK-170 -- 16 emplacements du sac à dos principal (backpack).
    pub backpack_items: [Option<u64>; 16],
    /// TSK-489 -- 28 emplacements de la banque personnelle
    /// (`PLAYER_FIELD_BANK_SLOT_1`). `ObjectType::Player` uniquement.
    pub bank_items: [Option<u64>; 28],
    /// TSK-723 -- 12 emplacements de rachat (`PLAYER_FIELD_VENDORBUYBACK_SLOT_1`),
    /// dans l'ordre de l'anneau : l'indice + 74 est le creneau de
    /// `CMSG_BUYBACK_ITEM`. `ObjectType::Player` uniquement.
    pub buyback_items: [Option<u64>; 12],
    /// TSK-489 -- 7 emplacements de sacs de banque équipés
    /// (`PLAYER_FIELD_BANKBAG_SLOT_1`). `ObjectType::Player` uniquement.
    pub bank_bag_items: [Option<u64>; 7],
    /// TSK-169 -- XP courante et XP niveau suivant.
    pub xp: Option<u32>,
    /// TSK-953 -- `PLAYER_CHOSEN_TITLE` et les six mots de `PLAYER__FIELD_KNOWN_TITLES`.
    pub titre_choisi: Option<u32>,
    pub titres_connus: [Option<u32>; 6],
    /// TSK-954 -- `PLAYER_FIELD_ARENA_TEAM_INFO_1_1` : 3 emplacements x 7 mots
    /// (id, type, membre, parties semaine, parties saison, victoires saison, cote personnelle).
    pub equipes_d_arene: [Option<u32>; 21],
    /// TSK-955 -- `PLAYER_FLAGS` (150) : 0x200 JcJ, 0x400 heaume cache, 0x800 cape cachee.
    pub player_flags: Option<u32>,
    /// TSK-955 -- gemmes serties : identifiants d'enchantement des chasses 2..=4
    /// (`ITEM_FIELD_ENCHANTMENT_3_1`, `_4_1`, `_5_1`). `Item` seulement.
    pub gemmes: [Option<u32>; 3],
    /// TSK-659 -- `PLAYER_GUILDID` (0 : sans guilde). `ObjectType::Player` uniquement.
    pub guild_id: Option<u32>,
    /// TSK-761 -- `PLAYER_EXPLORED_ZONES_1..128` modifies : (indice du mot, valeur). `Player` seulement.
    pub explored_zones: Vec<(u32, u32)>,
    pub next_level_xp: Option<u32>,
    /// XP de repos restante (`PLAYER_REST_STATE_EXPERIENCE`).
    pub rested_xp: Option<u32>,
    /// TSK-170 -- Monnaie du joueur (total cuivre).
    pub coinage: Option<u32>,
    /// TSK-545 -- emplacements de sacs de banque achetes (`PLAYER_BYTES_2`,
    /// octet 2, comme WoWee `entity_controller.cpp`).
    pub bank_bag_slots_purchased: Option<u8>,
    /// TSK-780 -- `PLAYER_BYTES` (peau, visage, coiffure, couleur de cheveux) et
    /// `PLAYER_BYTES_2` (pilosite faciale), un octet chacun, du plus bas au plus haut.
    pub player_bytes: Option<u32>,
    pub player_bytes_2: Option<u32>,
    /// TSK-188 -- `UNIT_DYNAMIC_FLAGS` (champ 79) : bit 0x20 = DEAD, bit 0x01 = LOOTABLE.
    pub dynamic_flags: Option<u32>,
    /// TSK-840 : `UNIT_FIELD_FLAGS` (bit 0x02000000 : non selectionnable, cas des creatures techniques « World Trigger »).
    pub unit_flags: Option<u32>,
    /// TSK-737 -- `UNIT_FIELD_TARGET` (champs 18/19), GUID 64 bits en deux moities.
    pub target_lo: Option<u32>,
    pub target_hi: Option<u32>,
    /// TSK-807 -- `UNIT_FIELD_SUMMON` (champs 8/9) : GUID du familier de l'unite.
    pub summon_lo: Option<u32>,
    /// TSK-1001 : mascotte (`UNIT_FIELD_CRITTER`, bas et haut), point de vue (`PLAYER_FARSIGHT`, bas et haut), sort de resurrection propre.
    pub critter_lo: Option<u32>,
    pub critter_hi: Option<u32>,
    pub farsight_lo: Option<u32>,
    pub farsight_hi: Option<u32>,
    pub self_res_spell: Option<u32>,
    pub summon_hi: Option<u32>,
    /// TSK-992 -- `UNIT_FIELD_PETNUMBER` (75) et `UNIT_FIELD_SUMMONEDBY` (14/15) : identite du familier.
    pub pet_number: Option<u32>,
    pub summoned_by_lo: Option<u32>,
    pub summoned_by_hi: Option<u32>,
    /// TSK-727 -- `UNIT_FIELD_CHARMEDBY` (12/13) : GUID de qui controle l'unite (charme, possession) ; 0 sinon.
    pub charmed_by_lo: Option<u32>,
    pub charmed_by_hi: Option<u32>,
    /// TSK-210 -- `UNIT_NPC_FLAGS` (champ 82) : 0x10=Trainer, 0x80=Vendor, 0x1000=Repairer, 0x02=QuestGiver.
    pub npc_flags: Option<u32>,
    /// TSK-155 -- `PLAYER_QUEST_LOG_START`, 25 slots x 5 dwords (stride
    /// WotLK, cf. WoWee `quest_progress.hpp::decodeQuestObjectiveCounts`
    /// stride>=5 case) : par slot, `[quest_id, state, counts_lo, counts_hi,
    /// time]`. `counts_lo`/`counts_hi` empaquettent 2 compteurs u16 chacun
    /// (4 objectifs kill/GO au total) -- décodage fait côté
    /// `Quest3D::net_entities::QuestLog`, pas ici (même séparation
    /// wire-parsing / état applicatif que le reste de ce module).
    /// `ObjectType::Player` uniquement.
    pub quest_log: [[Option<u32>; 5]; 25],
    /// TSK-219 -- `UNIT_FIELD_FACTIONTEMPLATE` (champ 55) : réaction & faction du PNJ/mob.
    pub faction_template: Option<u32>,
    /// TSK-196 / TSK-197 -- `ITEM_FIELD_STACK_COUNT` (champ 14 d'un objet).
    pub stack_count: Option<u32>,
    /// TSK-632 -- `ITEM_FIELD_DURABILITY` (60) et `ITEM_FIELD_MAXDURABILITY`
    /// (61). La durabilite courante n'est pas dans le modele d'objet : elle
    /// appartient a l'exemplaire, et n'arrive que par ces mises a jour.
    pub durability: Option<u32>,
    pub max_durability: Option<u32>,
    /// TSK-286 -- Race et Genre du joueur/humanoïde issus de `UNIT_FIELD_BYTES_0`.
    pub race: Option<u8>,
    pub gender: Option<u8>,
    /// TSK-303 -- `PLAYER_SKILL_INFO_1_1` (champ 636), 128 emplacements x 3
    /// dwords bruts `[id_step, current_max, bonus]` (stride WotLK, cf.
    /// `Data/expansions/wotlk/update_fields.json::PLAYER_SKILL_INFO_START`) --
    /// décodage fait côté `Quest3D::skills::PlayerSkills`, pas ici (même
    /// séparation wire-parsing / état applicatif que `quest_log`).
    /// Remplace l'ancien opcode `SMSG_SET_SKILL_LOG` (0x345) qui n'existe
    /// pas dans le vrai protocole 3.3.5a (0x345 = `SMSG_INVALIDATE_PLAYER`) --
    /// les compétences ne sont transmises que via ces update fields.
    /// `ObjectType::Player` uniquement.
    pub skill_info: [[Option<u32>; 3]; SKILL_INFO_SLOTS as usize],
    /// TSK-531 : Nombre de slots d'un conteneur (`CONTAINER_FIELD_NUM_SLOTS` = 64). `ObjectType::Container` uniquement.
    pub container_num_slots: Option<u32>,
    /// TSK-531 : Slots d'un conteneur (`CONTAINER_FIELD_SLOT_1` = 66, jusqu'à 36 slots). `ObjectType::Container` uniquement.
    pub container_slots: [Option<u64>; 36],
}

impl Default for UpdateFields {
    // Implémentation manuelle : `#[derive(Default)]` ne fonctionne pas pour
    // `skill_info` ([[Option<u32>; 3]; 128]) -- pas d'impl `Default`
    // générique au-delà de 32 éléments pour les tableaux imbriqués.
    fn default() -> Self {
        Self {
            entry: None,
            display_id: None,
            native_display_id: None,
            mount_display_id: None,
            anim_tier: None,
            gameobject_type: None,
            gameobject_state: None,
            gameobject_flags: None,
            health: None,
            max_health: None,
            level: None,
            power: None,
            max_power: None,
            power_type: None,
            powers: [None; 7],
            max_powers: [None; 7],
            base_mana: None,
            base_health: None,
            shapeshift_form: None,
            power_cost_modifier: [None; 7],
            power_cost_multiplier: [None; 7],
            stats: [None; 5],
            resistances: [None; 7],
            attack_power: None,
            pet_xp: None,
            pet_xp_max: None,
            ranged_attack_power: None,
            base_attack_time: [None; 2],
            ranged_attack_time: None,
            min_damage: None,
            max_damage: None,
            min_offhand_damage: None,
            max_offhand_damage: None,
            min_ranged_damage: None,
            max_ranged_damage: None,
            mana_regen: None,
            mana_regen_interrupted: None,
            mod_cast_speed: None,
            crit_percentage: None,
            ranged_crit_percentage: None,
            spell_crit_percentage: [None; 7],
            dodge_percentage: None,
            parry_percentage: None,
            block_percentage: None,
            expertise: None,
            offhand_expertise: None,
            combat_ratings: [None; 25],
            spell_damage_done: [None; 7],
            damage_done_neg: [None; 7],
            damage_done_pct: [None; 7],
            shield_block: None,
            mod_target_resistance: None,
            spell_healing_done: None,
            mastery: None,
            average_item_level: [None; 2],
            equipped_items: [None; 19],
            visible_item_entries: [None; 19],
            virtual_items: [None; 3],
            bag_items: [None; 4],
            backpack_items: [None; 16],
            bank_items: [None; 28],
            buyback_items: [None; 12],
            bank_bag_items: [None; 7],
            xp: None,
            titre_choisi: None,
            titres_connus: [None; 6],
            equipes_d_arene: [None; 21],
            player_flags: None,
            gemmes: [None; 3],
            guild_id: None,
            explored_zones: Vec::new(),
            next_level_xp: None,
            rested_xp: None,
            coinage: None,
            bank_bag_slots_purchased: None,
            player_bytes: None,
            player_bytes_2: None,
            dynamic_flags: None,
            unit_flags: None,
            target_lo: None,
            target_hi: None,
            summon_lo: None,
            critter_lo: None,
            critter_hi: None,
            farsight_lo: None,
            farsight_hi: None,
            self_res_spell: None,
            summon_hi: None,
            pet_number: None,
            summoned_by_lo: None,
            summoned_by_hi: None,
            charmed_by_lo: None,
            charmed_by_hi: None,
            npc_flags: None,
            quest_log: [[None; 5]; 25],
            faction_template: None,
            stack_count: None,
            durability: None,
            max_durability: None,
            race: None,
            gender: None,
            skill_info: [[None; 3]; SKILL_INFO_SLOTS as usize],
            container_num_slots: None,
            container_slots: [None; 36],
        }
    }
}

const UF_OBJECT_FIELD_ENTRY: u32 = 3;
const UF_ITEM_FIELD_STACK_COUNT: u32 = 14;
const UF_ITEM_FIELD_DURABILITY: u32 = 60;
const UF_ITEM_FIELD_MAXDURABILITY: u32 = 61;
const UF_UNIT_FIELD_BYTES_0: u32 = 23;
const UF_UNIT_FIELD_HEALTH: u32 = 24;
// UNIT_FIELD_POWER1..7 (25..31) / UNIT_FIELD_MAXPOWER1..7 (33..39) --
// indices de wire WotLK build 12340 (WoWee
// `Data/expansions/wotlk/update_fields.json`), contigus derrière
// HEALTH/MAXHEALTH ; l'emplacement actif est sélectionné par le type de
// ressource dans `UNIT_FIELD_BYTES_0` (cf. commentaire sur `power` ci-dessus).
const UF_UNIT_FIELD_POWER1: u32 = 25;
// UNIT_FIELD_BASE_MANA : OBJECT_END (6) + 0x72 (AC `UpdateFields.h:159`), publique.
const UF_UNIT_FIELD_BASE_MANA: u32 = 120;
// OBJECT_END (6) + 0x73 / 0x7D / 0x84 (AC `UpdateFields.h:160,170,171`), privés (joueur seul).
const UF_UNIT_FIELD_BASE_HEALTH: u32 = 121;
// OBJECT_END (6) + 0x74 (AC `UpdateFields.h:161`), publique.
const UF_UNIT_FIELD_BYTES_2: u32 = 122;
const UF_UNIT_FIELD_POWER_COST_MODIFIER: u32 = 131;
const UF_UNIT_FIELD_POWER_COST_MULTIPLIER: u32 = 138;
const UF_UNIT_FIELD_MAXHEALTH: u32 = 32;
const UF_UNIT_FIELD_MAXPOWER1: u32 = 33;
const UF_UNIT_FIELD_LEVEL: u32 = 54;
const UF_UNIT_FIELD_FACTIONTEMPLATE: u32 = 55;
/// TSK-1040 : `UNIT_VIRTUAL_ITEM_SLOT_ID` (OBJECT_END + 0x32, 3 champs ; WoWee `entity_spawner.cpp`).
const UF_UNIT_VIRTUAL_ITEM_SLOT_ID: u32 = 56;
// TSK-157 -- STAT0..4 (84..88), RESISTANCES (99..105, 7 slots), ATTACK_POWER
// (123)/RANGED_ATTACK_POWER (126) : indices WotLK build 12340 confirmés dans
// WoWee `Data/expansions/wotlk/update_fields.json` (même méthode que les
// blocs POWER1..7 ci-dessus).
const UF_UNIT_FIELD_STAT0: u32 = 84;
const UF_UNIT_FIELD_RESISTANCES: u32 = 99;
// TSK-542 palier B -- vitesse et degats d'arme, tels que le serveur les
// calcule. Index releves dans `UpdateFields.h` d'AzerothCore (OBJECT_END = 6,
// donc BASEATTACKTIME = 6 + 0x38), et recoupes avec la table de WoWee sur les
// trois rangs qu'elle partage (70, 71, 123). Les degats sont des flottants,
// les temps d'attaque des entiers en millisecondes.
const UF_UNIT_FIELD_BASEATTACKTIME: u32 = 62; // 62 = main, 63 = off-hand
const UF_UNIT_FIELD_RANGEDATTACKTIME: u32 = 64;
const UF_UNIT_FIELD_MINDAMAGE: u32 = 70;
const UF_UNIT_FIELD_MAXDAMAGE: u32 = 71;
const UF_UNIT_FIELD_MINOFFHANDDAMAGE: u32 = 72;
const UF_UNIT_FIELD_MAXOFFHANDDAMAGE: u32 = 73;
const UF_UNIT_FIELD_MINRANGEDDAMAGE: u32 = 129;
const UF_UNIT_FIELD_MAXRANGEDDAMAGE: u32 = 130;
/// Sept valeurs, une par type de ressource ; la 0 est le mana.
const UF_UNIT_FIELD_POWER_REGEN_FLAT_MODIFIER: u32 = 40;
const UF_UNIT_FIELD_POWER_REGEN_INTERRUPTED_FLAT_MODIFIER: u32 = 47;
const UF_UNIT_FIELD_ATTACK_POWER: u32 = 123;
/// TSK-802 : `UNIT_MOD_CAST_SPEED` (OBJECT_END + 0x4A, `UpdateFields.h` 3.3.5a).
const UF_UNIT_MOD_CAST_SPEED: u32 = 80;
const UF_UNIT_FIELD_PETEXPERIENCE: u32 = 77;
const UF_UNIT_FIELD_PETNEXTLEVELEXP: u32 = 78;
const UF_UNIT_FIELD_RANGED_ATTACK_POWER: u32 = 126;
// TSK-542 palier B -- mêmes sources et même méthode que le bloc ci-dessus :
// les indices viennent de `Data/expansions/wotlk/update_fields.json` de WoWee,
// dont les trois valeurs déjà connues ici (84, 99, 123) coïncident exactement
// avec les nôtres. Les pourcentages sont des flottants, d'où `f32::from_bits`
// au décodage ; les cotes et l'expertise sont des entiers.
const UF_PLAYER_BLOCK_PERCENTAGE: u32 = 1024;
const UF_PLAYER_DODGE_PERCENTAGE: u32 = 1025;
const UF_PLAYER_PARRY_PERCENTAGE: u32 = 1026;
const UF_PLAYER_EXPERTISE: u32 = 1027;
const UF_PLAYER_OFFHAND_EXPERTISE: u32 = 1028;
const UF_PLAYER_CRIT_PERCENTAGE: u32 = 1029;
const UF_PLAYER_RANGED_CRIT_PERCENTAGE: u32 = 1030;
const UF_PLAYER_SPELL_CRIT_PERCENTAGE1: u32 = 1032;
const UF_PLAYER_FIELD_MOD_DAMAGE_DONE_POS: u32 = 1171;
const UF_PLAYER_FIELD_MOD_HEALING_DONE_POS: u32 = 1192;
// TSK-839 / TSK-619 : indices 3.3.5a (AzerothCore `UpdateFields.h` : 0x49A, 0x4A1, 0x40F, 0x4AB).
const UF_PLAYER_FIELD_MOD_DAMAGE_DONE_NEG: u32 = 1178;
const UF_PLAYER_FIELD_MOD_DAMAGE_DONE_PCT: u32 = 1185;
const UF_PLAYER_SHIELD_BLOCK: u32 = 1039;
const UF_PLAYER_FIELD_MOD_TARGET_RESISTANCE: u32 = 1195;
const UF_PLAYER_FIELD_COMBAT_RATING_1: u32 = 1231;

// Indices 3.3.5a (`UNIT_NPC_FLAGS` = 82, `UNIT_DYNAMIC_FLAGS` = 79, WoWee
// `update_fields.json`) : 135 et 147 ne désignaient aucun de ces champs, les
// drapeaux de PNJ (marchand, maître...) n'étaient donc jamais lus.
const UF_UNIT_NPC_FLAGS: u32 = 82;
const UF_UNIT_DYNAMIC_FLAGS: u32 = 79;
const UF_UNIT_FIELD_FLAGS: u32 = 59;
const UF_UNIT_FIELD_TARGET: u32 = 18;
const UF_UNIT_FIELD_SUMMON: u32 = 8;
/// TSK-1001 : `UNIT_FIELD_CRITTER` (mascotte), `PLAYER_FARSIGHT` (point de vue), `PLAYER_SELF_RES_SPELL`.
const UF_UNIT_FIELD_CRITTER: u32 = 10;
const UF_PLAYER_FARSIGHT: u32 = 624;
const UF_PLAYER_SELF_RES_SPELL: u32 = 1199;
const UF_UNIT_FIELD_SUMMONEDBY: u32 = 14;
/// TSK-727 : `UNIT_FIELD_CHARMEDBY` (OBJECT_END + 0x06, `UpdateFields.h` d'AzerothCore).
const UF_UNIT_FIELD_CHARMEDBY: u32 = 12;
const UF_UNIT_FIELD_PETNUMBER: u32 = 75;
// TSK-197 -- `PLAYER_VISIBLE_ITEM_1_ENTRYID` (19 items visibles x 2 dwords : entry, enchant)
// TSK-770 : 283 (UNIT_END 148 + 0x87, `UpdateFields.h` d'AzerothCore ; WoWee idem). 286 faisait lire
// le champ d'enchantement de l'emplacement suivant a la place de l'entree.
const UF_PLAYER_VISIBLE_ITEM_1_ENTRYID: u32 = 283;
// `PLAYER_FIELD_INV_SLOT_HEAD` -- 19 emplacements d'équipement, GUID (item)
// low+high dword chacun -- champ `ObjectType::Player` uniquement.
const UF_PLAYER_FIELD_INV_SLOT_HEAD: u32 = 324;
const UF_PLAYER_FIELD_INV_SLOT_BAG1: u32 = 362;
const UF_PLAYER_FIELD_PACK_SLOT_1: u32 = 370;
// TSK-489 -- `PLAYER_FIELD_BANK_SLOT_1` (28 slots) / `PLAYER_FIELD_BANKBAG_SLOT_1`
// (7 slots), indices WotLK build 12340 confirmés dans WoWee
// `Data/expansions/wotlk/update_fields.json`.
const UF_PLAYER_FIELD_BANK_SLOT_1: u32 = 402;
const UF_PLAYER_FIELD_BANKBAG_SLOT_1: u32 = 458;
// TSK-723 -- 12 emplacements de rachat (GUID 64-bit), juste apres les sacs de
// banque (458 + 7 x 2). Le serveur est proprietaire de cet anneau.
const UF_PLAYER_FIELD_VENDORBUYBACK_SLOT_1: u32 = 472;
// TSK-531 -- `CONTAINER_FIELD_NUM_SLOTS` (64) / `CONTAINER_FIELD_SLOT_1` (66)
// indices WotLK build 12340 confirmés dans WoWee `Data/expansions/wotlk/update_fields.json`.
const UF_CONTAINER_FIELD_NUM_SLOTS: u32 = 64;
const UF_CONTAINER_FIELD_SLOT_1: u32 = 66;
const UF_PLAYER_XP: u32 = 634;
/// TSK-953 : `PLAYER_CHOSEN_TITLE` (UNIT_END + 0xAD) et `PLAYER__FIELD_KNOWN_TITLES` (+0x1DE, six mots).
const UF_PLAYER_CHOSEN_TITLE: u32 = 321;
const UF_PLAYER_KNOWN_TITLES: u32 = 626;
/// TSK-954 : `PLAYER_FIELD_ARENA_TEAM_INFO_1_1` (UNIT_END + 0x454), 21 mots.
const UF_PLAYER_ARENA_TEAM_INFO: u32 = 1256;
/// TSK-955 : `PLAYER_FLAGS` (UNIT_END + 2) et `ITEM_FIELD_ENCHANTMENT_1_1` (OBJECT_END + 0x0F), 3 mots par enchantement.
const UF_PLAYER_FLAGS: u32 = 150;
const UF_ITEM_FIELD_ENCHANTMENT_1_1: u32 = 21;
/// `PLAYER_GUILDID` = `UNIT_END` (148) + 3 dans `UpdateFields.h` d'AzerothCore.
const UF_PLAYER_GUILDID: u32 = 151;
/// `PLAYER_EXPLORED_ZONES_1` (WoWee `update_fields.json`) : 128 mots, un bit par `AreaTable.AreaBit`.
const UF_PLAYER_EXPLORED_ZONES: u32 = 1041;
const NB_MOTS_ZONES_EXPLOREES: u32 = 128;
/// 3.3.5a (WoWee `Data/expansions/wotlk/update_fields.json`).
const UF_PLAYER_REST_STATE_EXPERIENCE: u32 = 1169;
const UF_PLAYER_NEXT_LEVEL_XP: u32 = 635;
const UF_PLAYER_FIELD_COINAGE: u32 = 1170;
// TSK-545 -- `PLAYER_BYTES_2`, indice WotLK build 12340 (WoWee
// `Data/expansions/wotlk/update_fields.json`).
const UF_PLAYER_BYTES: u32 = 153;
const UF_PLAYER_BYTES_2: u32 = 154;
// TSK-155 -- `PLAYER_QUEST_LOG_START`, indice WotLK build 12340 confirmé
// dans WoWee `Data/expansions/wotlk/update_fields.json`. Stride figé à 5
// (WotLK uniquement, même convention que le reste de ce module).
const UF_PLAYER_QUEST_LOG_START: u32 = 158;
const QUEST_LOG_STRIDE: u32 = 5;
const QUEST_LOG_SLOTS: u32 = 25;
// TSK-303 -- `PLAYER_SKILL_INFO_1_1`, indice WotLK build 12340 confirmé
// dans WoWee `Data/expansions/wotlk/update_fields.json`
// (`PLAYER_SKILL_INFO_START: 636`). 128 emplacements x 3 dwords bruts
// (id+step, current+max, bonus) -- même convention que `QUEST_LOG_*`.
const UF_PLAYER_SKILL_INFO_START: u32 = 636;
const SKILL_INFO_STRIDE: u32 = 3;
const SKILL_INFO_SLOTS: u32 = 128;
const UF_UNIT_FIELD_DISPLAYID: u32 = 67;
const UF_UNIT_FIELD_NATIVEDISPLAYID: u32 = 68;
/// TSK-730 : apparence de la monture ; 0 quand l'unite n'est pas montee.
const UF_UNIT_FIELD_MOUNTDISPLAYID: u32 = 69;
// GAMEOBJECT_DISPLAYID -- collision d'index avec UNIT_FIELD_SUMMON (aussi 8)
// dans la table WotLK -- desambigue via ObjectType (cf. WoWee,
// Data/expansions/wotlk/update_fields.json) plutot que de supposer un sens
// unique global par field_index.
const UF_GAMEOBJECT_DISPLAYID: u32 = 8;
const UF_GAMEOBJECT_BYTES_1: u32 = 17;
const UF_GAMEOBJECT_FLAGS: u32 = 9;

const UPDATEFLAG_HAS_TARGET: u16 = 0x0004;
const UPDATEFLAG_TRANSPORT: u16 = 0x0002;
const UPDATEFLAG_LOWGUID: u16 = 0x0008;
const UPDATEFLAG_HIGHGUID: u16 = 0x0010;
const UPDATEFLAG_LIVING: u16 = 0x0020;
const UPDATEFLAG_STATIONARY_POSITION: u16 = 0x0040;
const UPDATEFLAG_VEHICLE: u16 = 0x0080;
const UPDATEFLAG_POSITION: u16 = 0x0100;
const UPDATEFLAG_ROTATION: u16 = 0x0200;

const MOVEMENTFLAG_ONTRANSPORT: u32 = 0x0000_0200;
const MOVEMENTFLAG_FALLING: u32 = 0x0000_1000;
const MOVEMENTFLAG_SWIMMING: u32 = 0x0020_0000;
const MOVEMENTFLAG_FLYING: u32 = 0x0200_0000;
const MOVEMENTFLAG_SPLINE_ELEVATION: u32 = 0x0400_0000;
const MOVEMENTFLAG_SPLINE_ENABLED: u32 = 0x0800_0000;
const MOVEMENTFLAG2_INTERPOLATED_MOVEMENT: u16 = 0x0400;
const MOVEMENTFLAG2_ALWAYS_ALLOW_PITCHING: u16 = 0x0020;


/// Décompresse un SMSG_COMPRESSED_UPDATE_OBJECT (uint32 decompressedSize +
/// flux zlib) puis parse le payload obtenu comme un SMSG_UPDATE_OBJECT
/// normal.
pub fn parse_compressed_update_object(mut packet: Packet) -> Option<Vec<ObjectUpdate>> {
    if !packet.has_remaining(4) {
        return None;
    }
    let decompressed_size = packet.read_u32() as usize;
    let compressed = packet.read_bytes(packet.remaining());
    let decompressed = zlib_decompress(&compressed, decompressed_size)?;
    Some(parse_update_object(Packet::with_data(0, decompressed)))
}

/// TSK-920 : types d'objets recus au CREATE, par GUID. Un bloc VALUES ne transporte pas le type ;
/// il etait devine depuis les bits hauts du GUID, et tout ce qui n'etait ni joueur, ni GameObject,
/// ni objet passait pour un Unit (cadavres, DynamicObject compris). Vide par OUT_OF_RANGE et par
/// `oublier_les_types_d_objets` (nouvelle session).
static TYPES_CONNUS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<u64, ObjectType>>> = std::sync::OnceLock::new();

fn memoriser_le_type(guid: u64, object_type: ObjectType) {
    if let Ok(mut t) = TYPES_CONNUS.get_or_init(Default::default).lock() {
        t.insert(guid, object_type);
    }
}

fn oublier_les_types(guids: &[u64]) {
    if let Ok(mut t) = TYPES_CONNUS.get_or_init(Default::default).lock() {
        for g in guids {
            t.remove(g);
        }
    }
}

/// A appeler a l'entree dans le monde : les GUID d'une session precedente ne valent plus rien.
pub fn oublier_les_types_d_objets() {
    if let Ok(mut t) = TYPES_CONNUS.get_or_init(Default::default).lock() {
        t.clear();
    }
}

/// Type a utiliser pour un bloc VALUES : celui du CREATE si on l'a vu, sinon la deduction
/// historique depuis le GUID (TSK-166, TSK-592).
fn type_pour_values(guid: u64) -> ObjectType {
    if let Some(t) = TYPES_CONNUS.get_or_init(Default::default).lock().ok().and_then(|t| t.get(&guid).copied()) {
        return t;
    }
    let high_guid = (guid >> 48) as u16;
    if high_guid == 0 {
        ObjectType::Player
    } else if high_guid == 0xF110 {
        ObjectType::GameObject
    } else if high_guid == 0x4000 {
        // TSK-592 : Item et Container partagent HIGHGUID 0x4000. Le schema Container prolonge
        // Item (ITEM_END = 64) : un objet simple n'envoie pas ces champs supplementaires.
        ObjectType::Container
    } else {
        ObjectType::Unit
    }
}

#[cfg(test)]
mod tests_types_connus {
    use super::*;

    #[test]
    fn un_values_prend_le_type_du_create_puis_retombe_sur_le_guid() {
        let guid = 0xF150_0000_0000_0042u64;
        oublier_les_types_d_objets();
        assert_eq!(type_pour_values(guid), ObjectType::Unit);
        memoriser_le_type(guid, ObjectType::Corpse);
        assert_eq!(type_pour_values(guid), ObjectType::Corpse);
        oublier_les_types(&[guid]);
        assert_eq!(type_pour_values(guid), ObjectType::Unit);
        memoriser_le_type(guid, ObjectType::DynamicObject);
        oublier_les_types_d_objets();
        assert_eq!(type_pour_values(guid), ObjectType::Unit);
    }
}

/// Décode un `SMSG_UPDATE_OBJECT`.
///
/// Provenance (TSK-1451) : AzerothCore `UpdateData::BuildPacket` écrit `u32` nombre de blocs, puis, s'il y a des
/// objets sortis de vue, un bloc `UPDATETYPE_OUT_OF_RANGE_OBJECTS` (4 : `u32` nombre et GUID packés) en premier,
/// compté parmi les blocs ; puis les blocs de `Object::BuildCreateUpdateBlockForPlayer` (2 ou 3 : GUID packé, type,
/// `BuildMovementUpdate`, `BuildValuesUpdate`), `BuildValuesUpdateBlockForPlayer` (0 : GUID packé et valeurs) et
/// les blocs de mouvement (1 : GUID packé et `BuildMovementUpdate`). Un bloc illisible arrête la lecture : la suite
/// serait lue à un mauvais décalage.
pub fn parse_update_object(mut packet: Packet) -> Vec<ObjectUpdate> {
    const HORS_DE_VUE: u8 = 4;
    let mut updates = Vec::new();
    if !packet.has_remaining(4) {
        return updates;
    }
    let mut blocs = packet.read_u32();
    if packet.data.get(packet.read_pos) == Some(&HORS_DE_VUE) {
        packet.read_u8();
        blocs = blocs.saturating_sub(1);
        let nombre = packet.read_u32();
        // TSK-920 : capacite bornee, le nombre vient du reseau.
        let mut guids = Vec::with_capacity((nombre as usize).min(4096));
        for _ in 0..nombre {
            guids.push(packet.read_packed_guid());
        }
        oublier_les_types(&guids);
        updates.push(ObjectUpdate::OutOfRange(guids));
    }
    for rang in 0..blocs {
        let Some((bloc, progression)) = lire_un_bloc(&mut packet) else {
            // TSK-099 : nombre de blocs perdus, pour distinguer un bloc tronque en fin de paquet d'une desynchronisation.
            tracing::warn!("SMSG_UPDATE_OBJECT désync : bloc {}/{blocs} illisible, {} bloc(s) suivant(s) perdu(s)", rang + 1, blocs - rang - 1);
            break;
        };
        updates.push(bloc);
        updates.extend(progression);
    }
    updates
}

/// Un bloc de `SMSG_UPDATE_OBJECT`, et la progression d'un transport (TSK-819) qui suit son `Create`.
fn lire_un_bloc(packet: &mut Packet) -> Option<(ObjectUpdate, Option<ObjectUpdate>)> {
    if !packet.has_data() {
        return None;
    }
    match packet.read_u8() {
        0 => {
            let guid = packet.read_packed_guid();
            // TSK-920 : le type recu a la creation fait foi, la deduction depuis le GUID (TSK-166) n'est qu'un repli.
            let fields = parse_update_fields(packet, type_pour_values(guid))?;
            Some((ObjectUpdate::Values { guid, fields }, None))
        }
        1 => {
            let guid = packet.read_packed_guid();
            let (position, _) = lire_le_mouvement_d_objet(packet)?;
            Some((ObjectUpdate::Movement { guid, position: position? }, None))
        }
        2 | 3 => {
            let guid = packet.read_packed_guid();
            let object_type = ObjectType::from(packet.read_u8());
            let (position, progression) = lire_le_mouvement_d_objet(packet)?;
            let fields = parse_update_fields(packet, object_type)?;
            memoriser_le_type(guid, object_type);
            let suite = progression.map(|progress_ms| ObjectUpdate::TransportProgress { guid, progress_ms, position });
            Some((ObjectUpdate::Create { guid, object_type, position, fields }, suite))
        }
        _ => None,
    }
}

/// Saute la trajectoire embarquée dans un bloc de mouvement quand `MOVEMENTFLAG_SPLINE_ENABLED` est posé, pour
/// que la lecture reprenne exactement au champ suivant (TSK-099 : sans cela, une créature qui patrouille dès sa
/// création faisait perdre le reste du paquet). Le client n'interpole pas cette trajectoire : la position lue juste
/// avant reste celle affichée.
///
/// Provenance (TSK-1451) : écrit d'après AzerothCore `Movement::PacketBuilder::WriteCreate`
/// (`src/server/game/Movement/Spline/MovementPacketBuilder.cpp`), appelé par `Object::BuildMovementUpdate`.
/// Le serveur n'écrit qu'une mise en page, dans cet ordre :
/// - `u32` drapeaux de spline (`MoveSplineFlag::raw()`) ;
/// - l'orientation finale, selon le premier drapeau posé dans l'ordre angle (`f32`), cible (`u64`), point (3 `f32`) ;
/// - `u32` temps écoulé, `u32` durée, `u32` identifiant ;
/// - deux `f32` de facteur de durée, `f32` accélération verticale, `u32` début d'effet ;
/// - `u32` nombre de nœuds puis autant de points non compressés (3 `f32`) ;
/// - `u8` mode de la spline, puis la destination finale (3 `f32`, zéro si la trajectoire boucle).
///
/// `None` si le paquet est trop court ou si le nombre de nœuds ne tient pas dans ce qui reste.
fn sauter_la_trajectoire_de_creation(packet: &mut Packet) -> Option<()> {
    const ANGLE_FINAL: u32 = 0x0002_0000;
    const CIBLE_FINALE: u32 = 0x0001_0000;
    const POINT_FINAL: u32 = 0x0000_8000;

    if !packet.has_remaining(4) {
        return None;
    }
    let drapeaux = packet.read_u32();
    let orientation_finale = match drapeaux {
        d if d & ANGLE_FINAL != 0 => 4,
        d if d & CIBLE_FINALE != 0 => 8,
        d if d & POINT_FINAL != 0 => 12,
        _ => 0,
    };
    // orientation finale ; temps écoulé, durée, identifiant, deux facteurs de durée, accélération, début d'effet
    let entete = orientation_finale + 7 * 4;
    if !packet.has_remaining(entete + 4) {
        return None;
    }
    packet.read_bytes(entete);
    let noeuds = packet.read_u32() as usize;
    // nœuds (3 f32 chacun), mode (u8), destination finale (3 f32)
    let reste = noeuds.checked_mul(12)?.checked_add(1 + 12)?;
    if !packet.has_remaining(reste) {
        return None;
    }
    packet.read_bytes(reste);
    Some(())
}

/// Lectures bornées : chaque lecture vérifie la place restante et rend `None` quand elle manque.
struct Lecteur<'a>(&'a mut Packet);

impl Lecteur<'_> {
    fn u8(&mut self) -> Option<u8> {
        self.0.has_remaining(1).then(|| self.0.read_u8())
    }
    fn u16(&mut self) -> Option<u16> {
        self.0.has_remaining(2).then(|| self.0.read_u16())
    }
    fn u32(&mut self) -> Option<u32> {
        self.0.has_remaining(4).then(|| self.0.read_u32())
    }
    fn f32(&mut self) -> Option<f32> {
        self.0.has_remaining(4).then(|| self.0.read_f32())
    }
    fn guid_packe(&mut self) -> Option<u64> {
        self.0.has_remaining(1).then(|| self.0.read_packed_guid())
    }
    fn sauter(&mut self, octets: usize) -> Option<()> {
        self.0.has_remaining(octets).then(|| self.0.set_read_pos(self.0.read_pos + octets))
    }
}

/// Le `MovementInfo` d'une unité, sans GUID, et ses drapeaux de mouvement.
///
/// Provenance (TSK-1451) : AzerothCore `Unit::BuildMovementPacket` (`Unit.cpp`), le même corps que relaient les
/// `MSG_MOVE_*` : `u32` drapeaux, `u16` drapeaux 2, `u32` temps, position et orientation (4 `f32`) ; si
/// `ONTRANSPORT` : GUID packé du transport, pose locale (4 `f32`), `u32` temps, `u8` siège, et un second temps si
/// `MOVEMENTFLAG2_INTERPOLATED_MOVEMENT` ; tangage (`f32`) en nage, en vol ou avec `ALWAYS_ALLOW_PITCHING` ; `u32`
/// durée de chute ; si `FALLING`, le saut (4 `f32`) ; si `SPLINE_ELEVATION`, un `f32`.
fn lire_les_infos_de_mouvement(l: &mut Lecteur) -> Option<(Position, u32)> {
    let drapeaux = l.u32()?;
    let drapeaux2 = l.u16()?;
    l.u32()?; // temps
    let (x, y, z, orientation) = (l.f32()?, l.f32()?, l.f32()?, l.f32()?);
    let mut transport = None;
    if drapeaux & MOVEMENTFLAG_ONTRANSPORT != 0 {
        let guid = l.guid_packe()?;
        let ancrage = Ancrage { guid, x: l.f32()?, y: l.f32()?, z: l.f32()?, orientation: l.f32()? };
        l.u32()?; // temps sur le transport
        l.u8()?; // siege
        if drapeaux2 & MOVEMENTFLAG2_INTERPOLATED_MOVEMENT != 0 {
            l.u32()?;
        }
        transport = Some(ancrage);
    }
    if drapeaux & (MOVEMENTFLAG_SWIMMING | MOVEMENTFLAG_FLYING) != 0 || drapeaux2 & MOVEMENTFLAG2_ALWAYS_ALLOW_PITCHING != 0 {
        l.f32()?; // tangage
    }
    l.u32()?; // duree de chute
    if drapeaux & MOVEMENTFLAG_FALLING != 0 {
        l.sauter(16)?; // vitesse verticale, sinus, cosinus, vitesse horizontale
    }
    if drapeaux & MOVEMENTFLAG_SPLINE_ELEVATION != 0 {
        l.f32()?;
    }
    Some((Position { x, y, z, orientation, transport }, drapeaux))
}

/// Le mouvement d'un bloc de création ou de mouvement : position (absente pour un objet sans position) et
/// progression d'un transport (`UPDATEFLAG_TRANSPORT`) ; `None` si le bloc est illisible.
///
/// Provenance (TSK-1451) : AzerothCore `Object::BuildMovementUpdate` (`Object.cpp`) écrit `u16` drapeaux puis, dans
/// cet ordre : pour une unité (`LIVING`), `BuildMovementPacket`, neuf vitesses et la trajectoire en cours ; sinon
/// `POSITION` (GUID packé du transport, position, position sur le transport, orientation, orientation du cadavre)
/// ou `STATIONARY_POSITION` (position et orientation) ; puis deux `u32` (drapeaux 0x8 et 0x10), la cible (GUID
/// packé), la progression du transport (`u32`), le véhicule (`u32` et `f32`) et la rotation (`u64`).
fn lire_le_mouvement_d_objet(packet: &mut Packet) -> Option<(Option<Position>, Option<u32>)> {
    let mut l = Lecteur(packet);
    let drapeaux = l.u16()?;
    let position = if drapeaux & UPDATEFLAG_LIVING != 0 {
        let (position, mouvement) = lire_les_infos_de_mouvement(&mut l)?;
        l.sauter(9 * 4)?; // marche, course, recul, nage, nage arriere, vol, vol arriere, rotation, tangage
        if mouvement & MOVEMENTFLAG_SPLINE_ENABLED != 0 && sauter_la_trajectoire_de_creation(l.0).is_none() {
            tracing::warn!("trajectoire de creation illisible (move_flags=0x{mouvement:08X})");
            return None;
        }
        Some(position)
    } else if drapeaux & UPDATEFLAG_POSITION != 0 {
        let guid = l.guid_packe()?;
        let (x, y, z) = (l.f32()?, l.f32()?, l.f32()?);
        let (tx, ty, tz) = (l.f32()?, l.f32()?, l.f32()?);
        let orientation = l.f32()?;
        l.f32()?; // orientation du cadavre
        let transport = (guid != 0).then_some(Ancrage { guid, x: tx, y: ty, z: tz, orientation });
        Some(Position { x, y, z, orientation, transport })
    } else if drapeaux & UPDATEFLAG_STATIONARY_POSITION != 0 {
        Some(Position { x: l.f32()?, y: l.f32()?, z: l.f32()?, orientation: l.f32()?, transport: None })
    } else {
        None
    };
    // TSK-819 : ces deux u32 precedent la cible et le transport (lu apres, le premier valait le GUID bas).
    for drapeau in [UPDATEFLAG_LOWGUID, UPDATEFLAG_HIGHGUID] {
        if drapeaux & drapeau != 0 {
            l.u32()?;
        }
    }
    if drapeaux & UPDATEFLAG_HAS_TARGET != 0 {
        l.guid_packe()?;
    }
    let progression = if drapeaux & UPDATEFLAG_TRANSPORT != 0 { Some(l.u32()?) } else { None };
    if drapeaux & UPDATEFLAG_VEHICLE != 0 {
        l.sauter(8)?;
    }
    if drapeaux & UPDATEFLAG_ROTATION != 0 {
        l.sauter(8)?;
    }
    Some((position, progression))
}

/// TSK-087 : un `MSG_MOVE_*` entrant (mouvement d'un autre joueur relayé par le serveur) : GUID packé puis le
/// corps de `lire_les_infos_de_mouvement`. Une trajectoire (`SPLINE_ENABLED`) relève de `SMSG_MONSTER_MOVE`
/// (TSK-088) : le paquet est alors laissé de côté.
pub fn parse_incoming_movement(packet: &mut Packet) -> Option<(u64, Position)> {
    let mut l = Lecteur(packet);
    let guid = l.guid_packe()?;
    let (position, drapeaux) = lire_les_infos_de_mouvement(&mut l)?;
    (drapeaux & MOVEMENTFLAG_SPLINE_ENABLED == 0).then_some((guid, position))
}

/// Lit les valeurs d'un bloc et en garde le sous-ensemble connu (`UpdateFields`).
///
/// Provenance (TSK-1451) : AzerothCore `Object::BuildValuesUpdate` et `UpdateMask::AppendToPacket` : `u8` nombre de
/// mots du masque, les mots (`u32`), puis un `u32` par bit posé, par indice croissant. Les champs inconnus sont lus
/// et oubliés, pour que le bloc suivant commence au bon octet.
fn parse_update_fields(packet: &mut Packet, object_type: ObjectType) -> Option<UpdateFields> {
    let mut fields = UpdateFields::default();
    if !packet.has_data() {
        return None;
    }
    let mask_block_count = packet.read_u8();
    if mask_block_count == 0 {
        return Some(fields);
    }
    if !packet.has_remaining(mask_block_count as usize * 4) {
        return None;
    }
    let masks: Vec<u32> = (0..mask_block_count).map(|_| packet.read_u32()).collect();
    let set_bits: u32 = masks.iter().map(|m| m.count_ones()).sum();
    if !packet.has_remaining(set_bits as usize * 4) {
        return None;
    }
    // `bytes_0`/`powers`/`max_powers` -- l'index d'emplacement actif
    // (`UNIT_FIELD_BYTES_0`, octet haut) peut arriver dans le même bloc
    // avant ou après les POWER1..7 selon l'ordre des bits, donc résolus
    // seulement une fois tout le bloc lu (voir en bas de fonction).
    let mut bytes_0: Option<u32> = None;
    let mut powers = [None; 7];
    let mut max_powers = [None; 7];
    for (block, mask) in masks.iter().enumerate() {
        for bit in 0..32u32 {
            if mask & (1 << bit) == 0 {
                continue;
            }
            let field_index = block as u32 * 32 + bit;
            let value = packet.read_u32();
            match field_index {
                // TSK-592 : les indices Container 64..137 recouvrent ceux
                // des Unit. Décoder d'abord ce schéma explicitement typé,
                // avant les champs Unit historiques non gardés ci-dessous.
                // TSK-531 -- Nombre de slots du conteneur (ObjectType::Container)
                UF_CONTAINER_FIELD_NUM_SLOTS if object_type == ObjectType::Container => {
                    fields.container_num_slots = Some(value);
                }
                // TSK-531 -- Slots du conteneur (ObjectType::Container, jusqu'à 36 slots x 2 dwords)
                idx if object_type == ObjectType::Container
                    && (UF_CONTAINER_FIELD_SLOT_1..UF_CONTAINER_FIELD_SLOT_1 + 36 * 2).contains(&idx) =>
                {
                    let rel = (idx - UF_CONTAINER_FIELD_SLOT_1) as usize;
                    let slot = rel / 2;
                    let is_high = rel % 2 == 1;
                    let cur = fields.container_slots[slot].unwrap_or(0);
                    fields.container_slots[slot] = Some(if is_high {
                        (cur & 0x0000_0000_FFFF_FFFF) | ((value as u64) << 32)
                    } else {
                        (cur & 0xFFFF_FFFF_0000_0000) | (value as u64)
                    });
                }
                UF_OBJECT_FIELD_ENTRY => fields.entry = Some(value),
                UF_UNIT_FIELD_PETEXPERIENCE if object_type == ObjectType::Unit => fields.pet_xp = Some(value),
                UF_UNIT_FIELD_PETNEXTLEVELEXP if object_type == ObjectType::Unit => fields.pet_xp_max = Some(value),
                UF_ITEM_FIELD_STACK_COUNT if object_type == ObjectType::Item || object_type == ObjectType::Container => {
                    fields.stack_count = Some(value)
                }
                UF_ITEM_FIELD_DURABILITY if object_type == ObjectType::Item || object_type == ObjectType::Container => {
                    fields.durability = Some(value)
                }
                UF_ITEM_FIELD_MAXDURABILITY if object_type == ObjectType::Item || object_type == ObjectType::Container => {
                    fields.max_durability = Some(value)
                }
                UF_UNIT_FIELD_BYTES_0 => bytes_0 = Some(value),
                UF_UNIT_FIELD_HEALTH => fields.health = Some(value),
                UF_UNIT_FIELD_MAXHEALTH => fields.max_health = Some(value),
                UF_UNIT_FIELD_LEVEL => fields.level = Some(value),
                UF_UNIT_FIELD_BASE_MANA => fields.base_mana = Some(value),
                UF_UNIT_FIELD_BASE_HEALTH => fields.base_health = Some(value),
                UF_UNIT_FIELD_BYTES_2 => fields.shapeshift_form = Some(((value >> 24) & 0xFF) as u8),
                idx if (UF_UNIT_FIELD_POWER_COST_MODIFIER..UF_UNIT_FIELD_POWER_COST_MODIFIER + 7).contains(&idx) => {
                    fields.power_cost_modifier[(idx - UF_UNIT_FIELD_POWER_COST_MODIFIER) as usize] = Some(value as i32)
                }
                idx if (UF_UNIT_FIELD_POWER_COST_MULTIPLIER..UF_UNIT_FIELD_POWER_COST_MULTIPLIER + 7).contains(&idx) => {
                    fields.power_cost_multiplier[(idx - UF_UNIT_FIELD_POWER_COST_MULTIPLIER) as usize] =
                        Some(f32::from_bits(value))
                }
                UF_UNIT_FIELD_FACTIONTEMPLATE => fields.faction_template = Some(value),
                // TSK-1188 : un joueur deguise (survie) recoit aussi les armes du modele.
                idx if matches!(object_type, ObjectType::Unit | ObjectType::Player)
                    && (UF_UNIT_VIRTUAL_ITEM_SLOT_ID..UF_UNIT_VIRTUAL_ITEM_SLOT_ID + 3).contains(&idx) =>
                {
                    // 0 propage : la creature a range ou perdu son arme.
                    fields.virtual_items[(idx - UF_UNIT_VIRTUAL_ITEM_SLOT_ID) as usize] = Some(value);
                }
                UF_UNIT_FIELD_MOUNTDISPLAYID if object_type == ObjectType::Player => {
                    fields.mount_display_id = Some(value)
                }
                UF_UNIT_FIELD_DISPLAYID if matches!(object_type, ObjectType::Unit | ObjectType::Player) => {
                    fields.display_id = Some(value)
                }
                UF_UNIT_FIELD_NATIVEDISPLAYID if object_type == ObjectType::Player => {
                    fields.native_display_id = Some(value)
                }
                UF_GAMEOBJECT_DISPLAYID if object_type == ObjectType::GameObject => {
                    fields.display_id = Some(value)
                }
                UF_GAMEOBJECT_BYTES_1 if object_type == ObjectType::GameObject => {
                    fields.gameobject_type = Some(((value >> 8) & 0xFF) as u8);
                    fields.gameobject_state = Some((value & 0xFF) as u8);
                }
                UF_GAMEOBJECT_FLAGS if object_type == ObjectType::GameObject => fields.gameobject_flags = Some(value),
                idx if (UF_UNIT_FIELD_POWER1..UF_UNIT_FIELD_POWER1 + 7).contains(&idx) => {
                    powers[(idx - UF_UNIT_FIELD_POWER1) as usize] = Some(value)
                }
                idx if (UF_UNIT_FIELD_MAXPOWER1..UF_UNIT_FIELD_MAXPOWER1 + 7).contains(&idx) => {
                    max_powers[(idx - UF_UNIT_FIELD_MAXPOWER1) as usize] = Some(value)
                }
                idx if (UF_UNIT_FIELD_STAT0..UF_UNIT_FIELD_STAT0 + 5).contains(&idx) => {
                    fields.stats[(idx - UF_UNIT_FIELD_STAT0) as usize] = Some(value)
                }
                idx if (UF_UNIT_FIELD_RESISTANCES..UF_UNIT_FIELD_RESISTANCES + 7).contains(&idx) => {
                    fields.resistances[(idx - UF_UNIT_FIELD_RESISTANCES) as usize] = Some(value)
                }
                idx if idx == UF_UNIT_FIELD_BASEATTACKTIME
                    || idx == UF_UNIT_FIELD_BASEATTACKTIME + 1 =>
                {
                    fields.base_attack_time[(idx - UF_UNIT_FIELD_BASEATTACKTIME) as usize] =
                        Some(value)
                }
                UF_UNIT_FIELD_RANGEDATTACKTIME => fields.ranged_attack_time = Some(value),
                UF_UNIT_FIELD_MINDAMAGE => fields.min_damage = Some(f32::from_bits(value)),
                UF_UNIT_FIELD_MAXDAMAGE => fields.max_damage = Some(f32::from_bits(value)),
                UF_UNIT_FIELD_MINOFFHANDDAMAGE => {
                    fields.min_offhand_damage = Some(f32::from_bits(value))
                }
                UF_UNIT_FIELD_MAXOFFHANDDAMAGE => {
                    fields.max_offhand_damage = Some(f32::from_bits(value))
                }
                UF_UNIT_FIELD_MINRANGEDDAMAGE => {
                    fields.min_ranged_damage = Some(f32::from_bits(value))
                }
                UF_UNIT_FIELD_MAXRANGEDDAMAGE => {
                    fields.max_ranged_damage = Some(f32::from_bits(value))
                }
                UF_UNIT_FIELD_POWER_REGEN_FLAT_MODIFIER => {
                    fields.mana_regen = Some(f32::from_bits(value))
                }
                UF_UNIT_FIELD_POWER_REGEN_INTERRUPTED_FLAT_MODIFIER => {
                    fields.mana_regen_interrupted = Some(f32::from_bits(value))
                }
                UF_UNIT_MOD_CAST_SPEED if matches!(object_type, ObjectType::Unit | ObjectType::Player) => {
                    fields.mod_cast_speed = Some(f32::from_bits(value))
                }
                UF_UNIT_FIELD_ATTACK_POWER => fields.attack_power = Some(value),
                UF_UNIT_FIELD_RANGED_ATTACK_POWER => fields.ranged_attack_power = Some(value),
                // TSK-542 palier B -- champs PRIVATE du joueur : ils n'arrivent
                // que pour son propre personnage, jamais pour les autres.
                UF_PLAYER_CRIT_PERCENTAGE if object_type == ObjectType::Player => {
                    fields.crit_percentage = Some(f32::from_bits(value))
                }
                UF_PLAYER_RANGED_CRIT_PERCENTAGE if object_type == ObjectType::Player => {
                    fields.ranged_crit_percentage = Some(f32::from_bits(value))
                }
                idx if object_type == ObjectType::Player
                    && (UF_PLAYER_SPELL_CRIT_PERCENTAGE1..UF_PLAYER_SPELL_CRIT_PERCENTAGE1 + 7).contains(&idx) =>
                {
                    let ecole = (idx - UF_PLAYER_SPELL_CRIT_PERCENTAGE1) as usize;
                    fields.spell_crit_percentage[ecole] = Some(f32::from_bits(value));
                }
                UF_PLAYER_DODGE_PERCENTAGE if object_type == ObjectType::Player => {
                    fields.dodge_percentage = Some(f32::from_bits(value))
                }
                UF_PLAYER_PARRY_PERCENTAGE if object_type == ObjectType::Player => {
                    fields.parry_percentage = Some(f32::from_bits(value))
                }
                UF_PLAYER_BLOCK_PERCENTAGE if object_type == ObjectType::Player => {
                    fields.block_percentage = Some(f32::from_bits(value))
                }
                UF_PLAYER_EXPERTISE if object_type == ObjectType::Player => {
                    fields.expertise = Some(value)
                }
                UF_PLAYER_OFFHAND_EXPERTISE if object_type == ObjectType::Player => {
                    fields.offhand_expertise = Some(value)
                }
                idx if object_type == ObjectType::Player
                    && (UF_PLAYER_FIELD_COMBAT_RATING_1..UF_PLAYER_FIELD_COMBAT_RATING_1 + 25).contains(&idx) =>
                {
                    let cote = (idx - UF_PLAYER_FIELD_COMBAT_RATING_1) as usize;
                    fields.combat_ratings[cote] = Some(value);
                }
                idx if object_type == ObjectType::Player
                    && (UF_PLAYER_FIELD_MOD_DAMAGE_DONE_POS..UF_PLAYER_FIELD_MOD_DAMAGE_DONE_POS + 7).contains(&idx) =>
                {
                    let ecole = (idx - UF_PLAYER_FIELD_MOD_DAMAGE_DONE_POS) as usize;
                    fields.spell_damage_done[ecole] = Some(value);
                }
                UF_PLAYER_FIELD_MOD_HEALING_DONE_POS if object_type == ObjectType::Player => {
                    fields.spell_healing_done = Some(value)
                }
                idx if object_type == ObjectType::Player
                    && (UF_PLAYER_FIELD_MOD_DAMAGE_DONE_NEG..UF_PLAYER_FIELD_MOD_DAMAGE_DONE_NEG + 7).contains(&idx) =>
                {
                    fields.damage_done_neg[(idx - UF_PLAYER_FIELD_MOD_DAMAGE_DONE_NEG) as usize] = Some(value as i32);
                }
                idx if object_type == ObjectType::Player
                    && (UF_PLAYER_FIELD_MOD_DAMAGE_DONE_PCT..UF_PLAYER_FIELD_MOD_DAMAGE_DONE_PCT + 7).contains(&idx) =>
                {
                    fields.damage_done_pct[(idx - UF_PLAYER_FIELD_MOD_DAMAGE_DONE_PCT) as usize] = Some(f32::from_bits(value));
                }
                UF_PLAYER_SHIELD_BLOCK if object_type == ObjectType::Player => fields.shield_block = Some(value),
                UF_PLAYER_FIELD_MOD_TARGET_RESISTANCE if object_type == ObjectType::Player => {
                    fields.mod_target_resistance = Some(value as i32)
                }
                UF_UNIT_NPC_FLAGS => fields.npc_flags = Some(value),
                UF_UNIT_DYNAMIC_FLAGS => fields.dynamic_flags = Some(value),
                UF_UNIT_FIELD_FLAGS if object_type == ObjectType::Unit => fields.unit_flags = Some(value),
                UF_UNIT_FIELD_SUMMON => fields.summon_lo = Some(value),
                UF_UNIT_FIELD_CRITTER => fields.critter_lo = Some(value),
                v if v == UF_UNIT_FIELD_CRITTER + 1 => fields.critter_hi = Some(value),
                UF_PLAYER_FARSIGHT if object_type == ObjectType::Player => fields.farsight_lo = Some(value),
                v if v == UF_PLAYER_FARSIGHT + 1 && object_type == ObjectType::Player => fields.farsight_hi = Some(value),
                UF_PLAYER_SELF_RES_SPELL if object_type == ObjectType::Player => fields.self_res_spell = Some(value),
                idx if idx == UF_UNIT_FIELD_SUMMON + 1 => fields.summon_hi = Some(value),
                UF_UNIT_FIELD_SUMMONEDBY if object_type == ObjectType::Unit => fields.summoned_by_lo = Some(value),
                idx if idx == UF_UNIT_FIELD_SUMMONEDBY + 1 && object_type == ObjectType::Unit => fields.summoned_by_hi = Some(value),
                UF_UNIT_FIELD_CHARMEDBY if matches!(object_type, ObjectType::Unit | ObjectType::Player) => fields.charmed_by_lo = Some(value),
                idx if idx == UF_UNIT_FIELD_CHARMEDBY + 1 && matches!(object_type, ObjectType::Unit | ObjectType::Player) => fields.charmed_by_hi = Some(value),
                UF_UNIT_FIELD_PETNUMBER if object_type == ObjectType::Unit => fields.pet_number = Some(value),
                UF_UNIT_FIELD_TARGET => fields.target_lo = Some(value),
                idx if idx == UF_UNIT_FIELD_TARGET + 1 => fields.target_hi = Some(value),
                UF_PLAYER_XP if object_type == ObjectType::Player => fields.xp = Some(value),
                UF_PLAYER_CHOSEN_TITLE if object_type == ObjectType::Player => fields.titre_choisi = Some(value),
                idx if object_type == ObjectType::Player && (UF_PLAYER_KNOWN_TITLES..UF_PLAYER_KNOWN_TITLES + 6).contains(&idx) => {
                    fields.titres_connus[(idx - UF_PLAYER_KNOWN_TITLES) as usize] = Some(value)
                }
                idx if object_type == ObjectType::Player && (UF_PLAYER_ARENA_TEAM_INFO..UF_PLAYER_ARENA_TEAM_INFO + 21).contains(&idx) => {
                    fields.equipes_d_arene[(idx - UF_PLAYER_ARENA_TEAM_INFO) as usize] = Some(value)
                }
                UF_PLAYER_GUILDID if object_type == ObjectType::Player => fields.guild_id = Some(value),
                UF_PLAYER_FLAGS if object_type == ObjectType::Player => fields.player_flags = Some(value),
                idx if object_type == ObjectType::Item && (UF_ITEM_FIELD_ENCHANTMENT_1_1 + 6..UF_ITEM_FIELD_ENCHANTMENT_1_1 + 15).step_by(3).any(|i| i == idx) => {
                    fields.gemmes[((idx - UF_ITEM_FIELD_ENCHANTMENT_1_1 - 6) / 3) as usize] = Some(value)
                }
                idx if object_type == ObjectType::Player
                    && (UF_PLAYER_EXPLORED_ZONES..UF_PLAYER_EXPLORED_ZONES + NB_MOTS_ZONES_EXPLOREES).contains(&idx) =>
                {
                    fields.explored_zones.push((idx - UF_PLAYER_EXPLORED_ZONES, value));
                }
                UF_PLAYER_REST_STATE_EXPERIENCE if object_type == ObjectType::Player => fields.rested_xp = Some(value),
                UF_PLAYER_NEXT_LEVEL_XP if object_type == ObjectType::Player => fields.next_level_xp = Some(value),
                UF_PLAYER_FIELD_COINAGE if object_type == ObjectType::Player => fields.coinage = Some(value),
                UF_PLAYER_BYTES if object_type == ObjectType::Player => fields.player_bytes = Some(value),
                UF_PLAYER_BYTES_2 if object_type == ObjectType::Player => {
                    fields.bank_bag_slots_purchased = Some(((value >> 16) & 0xFF) as u8);
                    fields.player_bytes_2 = Some(value);
                }
                // TSK-197 : 19 slots objets visibles (entry_id direct, 2 dwords par slot)
                idx if (object_type == ObjectType::Player || object_type == ObjectType::Unit)
                    && (UF_PLAYER_VISIBLE_ITEM_1_ENTRYID..UF_PLAYER_VISIBLE_ITEM_1_ENTRYID + 19 * 2).contains(&idx)
                    && (idx - UF_PLAYER_VISIBLE_ITEM_1_ENTRYID).is_multiple_of(2) =>
                {
                    let slot = ((idx - UF_PLAYER_VISIBLE_ITEM_1_ENTRYID) / 2) as usize;
                    // TSK-359 : value=0 signifie "emplacement vidé" (déséquipement) et doit
                    // être propagé pour effacer l'ancienne entrée, pas ignoré.
                    fields.visible_item_entries[slot] = Some(value);
                }
                // 19 slots x 2 dwords (low/high du GUID 64-bit complet)
                idx if (object_type == ObjectType::Player || object_type == ObjectType::Unit)
                    && (UF_PLAYER_FIELD_INV_SLOT_HEAD..UF_PLAYER_FIELD_INV_SLOT_HEAD + 19 * 2).contains(&idx) =>
                {
                    let rel = (idx - UF_PLAYER_FIELD_INV_SLOT_HEAD) as usize;
                    let slot = rel / 2;
                    let is_high = rel % 2 == 1;
                    let cur = fields.equipped_items[slot].unwrap_or(0);
                    fields.equipped_items[slot] = Some(if is_high {
                        (cur & 0x0000_0000_FFFF_FFFF) | ((value as u64) << 32)
                    } else {
                        (cur & 0xFFFF_FFFF_0000_0000) | (value as u64)
                    });
                }
                // TSK-170 -- 4 slots sacs équipés (slots 19..22) (GUID 64-bit complet)
                idx if (object_type == ObjectType::Player || object_type == ObjectType::Unit)
                    && (UF_PLAYER_FIELD_INV_SLOT_BAG1..UF_PLAYER_FIELD_INV_SLOT_BAG1 + 4 * 2).contains(&idx) =>
                {
                    let rel = (idx - UF_PLAYER_FIELD_INV_SLOT_BAG1) as usize;
                    let slot = rel / 2;
                    let is_high = rel % 2 == 1;
                    let cur = fields.bag_items[slot].unwrap_or(0);
                    fields.bag_items[slot] = Some(if is_high {
                        (cur & 0x0000_0000_FFFF_FFFF) | ((value as u64) << 32)
                    } else {
                        (cur & 0xFFFF_FFFF_0000_0000) | (value as u64)
                    });
                }
                // TSK-170 / TSK-233 -- 16 slots sac à dos principal (GUID 64-bit complet avec HighGUID)
                idx if (object_type == ObjectType::Player || object_type == ObjectType::Unit)
                    && (UF_PLAYER_FIELD_PACK_SLOT_1..UF_PLAYER_FIELD_PACK_SLOT_1 + 16 * 2).contains(&idx) =>
                {
                    let rel = (idx - UF_PLAYER_FIELD_PACK_SLOT_1) as usize;
                    let slot = rel / 2;
                    let is_high = rel % 2 == 1;
                    let cur = fields.backpack_items[slot].unwrap_or(0);
                    fields.backpack_items[slot] = Some(if is_high {
                        (cur & 0x0000_0000_FFFF_FFFF) | ((value as u64) << 32)
                    } else {
                        (cur & 0xFFFF_FFFF_0000_0000) | (value as u64)
                    });
                }
                // TSK-489 -- 28 slots banque personnelle (GUID 64-bit complet)
                idx if object_type == ObjectType::Player
                    && (UF_PLAYER_FIELD_BANK_SLOT_1..UF_PLAYER_FIELD_BANK_SLOT_1 + 28 * 2).contains(&idx) =>
                {
                    let rel = (idx - UF_PLAYER_FIELD_BANK_SLOT_1) as usize;
                    let slot = rel / 2;
                    let is_high = rel % 2 == 1;
                    let cur = fields.bank_items[slot].unwrap_or(0);
                    fields.bank_items[slot] = Some(if is_high {
                        (cur & 0x0000_0000_FFFF_FFFF) | ((value as u64) << 32)
                    } else {
                        (cur & 0xFFFF_FFFF_0000_0000) | (value as u64)
                    });
                }
                // TSK-489 -- 7 slots sacs de banque équipés (GUID 64-bit complet)
                idx if object_type == ObjectType::Player
                    && (UF_PLAYER_FIELD_BANKBAG_SLOT_1..UF_PLAYER_FIELD_BANKBAG_SLOT_1 + 7 * 2).contains(&idx) =>
                {
                    let rel = (idx - UF_PLAYER_FIELD_BANKBAG_SLOT_1) as usize;
                    let slot = rel / 2;
                    let is_high = rel % 2 == 1;
                    let cur = fields.bank_bag_items[slot].unwrap_or(0);
                    fields.bank_bag_items[slot] = Some(if is_high {
                        (cur & 0x0000_0000_FFFF_FFFF) | ((value as u64) << 32)
                    } else {
                        (cur & 0xFFFF_FFFF_0000_0000) | (value as u64)
                    });
                }
                // TSK-723 -- 12 emplacements de rachat (GUID 64-bit complet)
                idx if object_type == ObjectType::Player
                    && (UF_PLAYER_FIELD_VENDORBUYBACK_SLOT_1..UF_PLAYER_FIELD_VENDORBUYBACK_SLOT_1 + 12 * 2).contains(&idx) =>
                {
                    let rel = (idx - UF_PLAYER_FIELD_VENDORBUYBACK_SLOT_1) as usize;
                    let slot = rel / 2;
                    let is_high = rel % 2 == 1;
                    let cur = fields.buyback_items[slot].unwrap_or(0);
                    fields.buyback_items[slot] = Some(if is_high {
                        (cur & 0x0000_0000_FFFF_FFFF) | ((value as u64) << 32)
                    } else {
                        (cur & 0xFFFF_FFFF_0000_0000) | (value as u64)
                    });
                }
                // TSK-155 / TSK-166 -- 25 slots x 5 dwords, cf. `UpdateFields::quest_log`.
                idx if (object_type == ObjectType::Player || object_type == ObjectType::Unit)
                    && (UF_PLAYER_QUEST_LOG_START..UF_PLAYER_QUEST_LOG_START + QUEST_LOG_SLOTS * QUEST_LOG_STRIDE).contains(&idx) =>
                {
                    let rel = idx - UF_PLAYER_QUEST_LOG_START;
                    let slot = (rel / QUEST_LOG_STRIDE) as usize;
                    let offset = (rel % QUEST_LOG_STRIDE) as usize;
                    fields.quest_log[slot][offset] = Some(value);
                }
                // TSK-303 -- 128 slots x 3 dwords, cf. `UpdateFields::skill_info`.
                idx if object_type == ObjectType::Player
                    && (UF_PLAYER_SKILL_INFO_START..UF_PLAYER_SKILL_INFO_START + SKILL_INFO_SLOTS * SKILL_INFO_STRIDE).contains(&idx) =>
                {
                    let rel = idx - UF_PLAYER_SKILL_INFO_START;
                    let slot = (rel / SKILL_INFO_STRIDE) as usize;
                    let offset = (rel % SKILL_INFO_STRIDE) as usize;
                    fields.skill_info[slot][offset] = Some(value);
                }
                _ => {}
            }
        }
    }
    for (i, v) in powers.iter().enumerate() {
        let echelle = if matches!(i, 1 | 6) { 10 } else { 1 };
        fields.powers[i] = v.map(|v| v / echelle);
        fields.max_powers[i] = max_powers[i].map(|v| v / echelle);
    }
    // Décodage de BYTES_0 (race = byte 0, class = byte 1, gender = byte 2, power_type = byte 3)
    if let Some(bytes_0) = bytes_0 {
        fields.race = Some((bytes_0 & 0xFF) as u8);
        fields.gender = Some(((bytes_0 >> 16) & 0xFF) as u8);
        let power_type = ((bytes_0 >> 24) & 0xFF) as usize;
        if power_type < 7 {
            fields.power_type = Some(power_type as u8);
            // La rage (1) et la puissance runique (6) voyagent ×10 : le serveur
            // annonce 1000 de maximum pour 100 affichés (AC `Unit.cpp:13270,13278`).
            let echelle = if matches!(power_type, 1 | 6) { 10 } else { 1 };
            fields.power = powers[power_type].map(|v| v / echelle);
            fields.max_power = max_powers[power_type].map(|v| v / echelle);
        }
    }
    Some(fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-770 : un bloc de valeurs d'un joueur place l'entree de l'objet visible de chaque emplacement
    /// a `283 + 2 * emplacement` (`PLAYER_VISIBLE_ITEM_1_ENTRYID`, `UpdateFields.h`). Le champ suivant est
    /// l'enchantement et ne doit pas etre pris pour une entree.
    #[test]
    fn les_objets_visibles_d_un_joueur_sont_lus_a_leur_vrai_indice() {
        let champs: [(u32, u32); 4] = [(283, 6098 /* emplacement 0 */), (284, 777 /* enchantement 0 */), (291, 53 /* emplacement 4 */), (321, 9)];
        let mut p = Packet::new(0);
        p.write_u8(11);
        let mut masks = [0u32; 11];
        for (idx, _) in champs {
            masks[(idx / 32) as usize] |= 1 << (idx % 32);
        }
        for m in masks {
            p.write_u32(m);
        }
        for (_, v) in champs {
            p.write_u32(v);
        }
        let fields = parse_update_fields(&mut Packet::with_data(0, p.data), ObjectType::Player).unwrap();
        assert_eq!(fields.visible_item_entries[0], Some(6098));
        assert_eq!(fields.visible_item_entries[4], Some(53));
        assert_eq!(fields.visible_item_entries[1], None);
    }

    /// TSK-1040 : les armes d'une creature sont aux indices 56, 57, 58 ; 0 est garde (main videe).
    /// TSK-1188 : ce sont des champs d'unite, presents aussi chez un joueur (les champs du joueur commencent
    /// a 148) : un joueur deguise par la survie y recoit les armes de son modele.
    #[test]
    fn les_armes_d_une_creature_sont_lues_a_ses_emplacements_virtuels() {
        let bloc = || bloc_de_valeurs(&[(55, 12), (56, 2179), (57, 0), (58, 2507), (59, 0x8)]);
        let fields = parse_update_fields(&mut Packet::with_data(0, bloc().data), ObjectType::Unit).unwrap();
        assert_eq!(fields.virtual_items, [Some(2179), Some(0), Some(2507)]);
        assert_eq!(fields.faction_template, Some(12));
        let joueur = parse_update_fields(&mut Packet::with_data(0, bloc().data), ObjectType::Player).unwrap();
        assert_eq!(joueur.virtual_items, [Some(2179), Some(0), Some(2507)]);
    }

    /// Bloc de valeurs d'un joueur : les (indice, valeur) donnés, dans l'ordre des indices.
    fn bloc_de_valeurs(champs: &[(u32, u32)]) -> Packet {
        let mut tries = champs.to_vec();
        tries.sort_by_key(|c| c.0);
        let blocs = tries.last().map(|c| c.0 / 32 + 1).unwrap_or(0) as usize;
        let mut masks = vec![0u32; blocs];
        for (idx, _) in &tries {
            masks[(idx / 32) as usize] |= 1 << (idx % 32);
        }
        let mut p = Packet::new(0);
        p.write_u8(blocs as u8);
        for m in masks {
            p.write_u32(m);
        }
        for (_, v) in tries {
            p.write_u32(v);
        }
        Packet::with_data(0, p.data)
    }

    #[test]
    fn tsk811_vie_de_base_et_modificateurs_de_cout_lus_a_leur_indice() {
        let mut p = bloc_de_valeurs(&[
            (UF_UNIT_FIELD_BASE_HEALTH, 4321),
            (UF_UNIT_FIELD_POWER_COST_MODIFIER + 2, (-7i32) as u32),
            (UF_UNIT_FIELD_POWER_COST_MULTIPLIER + 4, (-0.15f32).to_bits()),
        ]);
        let f = parse_update_fields(&mut p, ObjectType::Player).unwrap();
        assert_eq!(f.base_health, Some(4321));
        assert_eq!(f.power_cost_modifier[2], Some(-7));
        assert_eq!(f.power_cost_modifier[0], None);
        assert_eq!(f.power_cost_multiplier[4], Some(-0.15));
    }

    #[test]
    fn tsk812_la_forme_de_metamorphose_est_l_octet_haut_de_bytes_2() {
        // Octet 3 = forme (1 = chat), les autres octets (drapeaux PvP…) n'y changent rien.
        let mut p = bloc_de_valeurs(&[(UF_UNIT_FIELD_BYTES_2, (1u32 << 24) | 0x0000_2801)]);
        let f = parse_update_fields(&mut p, ObjectType::Player).unwrap();
        assert_eq!(f.shapeshift_form, Some(1));
        let mut p = bloc_de_valeurs(&[(UF_UNIT_FIELD_BYTES_2, 0x0000_2801)]);
        assert_eq!(parse_update_fields(&mut p, ObjectType::Player).unwrap().shapeshift_form, Some(0));
    }

    /// TSK-727 / TSK-714 : `UNIT_FIELD_CHARMEDBY` (12/13) chez une creature et un joueur, et les
    /// drapeaux dynamiques (79) dont `UnitIsTapped*` lisent les bits 0x04, 0x08 et 0x80.
    #[test]
    fn tsk727_le_charmeur_et_les_drapeaux_dynamiques_sont_lus() {
        let bloc = || bloc_de_valeurs(&[(12, 0x0000_0042), (13, 0x0000_0001), (79, 0x04 | 0x08)]);
        for genre in [ObjectType::Unit, ObjectType::Player] {
            let f = parse_update_fields(&mut bloc(), genre).unwrap();
            assert_eq!((f.charmed_by_lo, f.charmed_by_hi), (Some(0x42), Some(1)), "{genre:?}");
            assert_eq!(f.dynamic_flags, Some(0x0C));
            assert_eq!(f.summoned_by_lo, None, "le charmeur n'est pas l'invocateur (14/15)");
        }
    }

    /// TSK-802 : la hate d'incantation (`UNIT_MOD_CAST_SPEED`, 80) arrive en bits de flottant.
    #[test]
    fn tsk802_la_hate_d_incantation_est_lue_a_son_indice() {
        let f = parse_update_fields(&mut bloc_de_valeurs(&[(80, 0.8f32.to_bits())]), ObjectType::Player).unwrap();
        assert_eq!(f.mod_cast_speed, Some(0.8));
        assert_eq!(f.dynamic_flags, None);
        assert_eq!(f.npc_flags, None);
    }

    #[test]
    fn tsk791_la_mana_de_base_est_lue_a_son_indice() {
        let mut p = bloc_de_valeurs(&[(UF_UNIT_FIELD_BASE_MANA, 1523)]);
        let fields = parse_update_fields(&mut p, ObjectType::Player).unwrap();
        assert_eq!(fields.base_mana, Some(1523));
    }

    #[test]
    fn tsk791_la_rage_et_la_puissance_runique_sont_ramenees_a_l_unite_affichee() {
        // (type de ressource, valeur brute, maximum brut, attendu)
        for (type_res, brut, max, attendu) in [
            (0u32, 3700u32, 4100u32, (3700u32, 4100u32)), // mana : inchangée
            (1, 450, 1000, (45, 100)),                    // rage : ×10 sur le fil
            (3, 85, 100, (85, 100)),                      // énergie : inchangée
            (6, 1000, 1000, (100, 100)),                  // puissance runique : ×10
        ] {
            let mut p = bloc_de_valeurs(&[
                (UF_UNIT_FIELD_BYTES_0, type_res << 24),
                (UF_UNIT_FIELD_POWER1 + type_res, brut),
                (UF_UNIT_FIELD_MAXPOWER1 + type_res, max),
            ]);
            let fields = parse_update_fields(&mut p, ObjectType::Player).unwrap();
            assert_eq!((fields.power, fields.max_power), (Some(attendu.0), Some(attendu.1)), "ressource {type_res}");
        }
    }

    /// TSK-819 : ce que ce client ecrit sur un transport (`write_movement_info`) est relu tel quel par
    /// `parse_incoming_movement` : GUID du transport et pose locale, et rien sans transport.
    #[test]
    fn l_ancrage_ecrit_sur_un_transport_est_relu() {
        use super::super::movement::{build_movement_packet, MovementInfo, TransportMove};
        let sur = build_movement_packet(0xEE, 0xF130_0042, MovementInfo {
            time_ms: 10, x: 1.0, y: 2.0, z: 3.0, orientation: 0.5,
            transport: Some(TransportMove { guid: 0x1000_0000_0001_2345, x: 4.0, y: -5.0, z: 6.0, orientation: 0.25, time_ms: 99 }), ..Default::default() });
        let mut p = Packet::with_data(0xEE, sur.data);
        let (guid, pos) = parse_incoming_movement(&mut p).expect("parse ok");
        assert_eq!(guid, 0xF130_0042);
        assert_eq!(pos.transport, Some(Ancrage { guid: 0x1000_0000_0001_2345, x: 4.0, y: -5.0, z: 6.0, orientation: 0.25 }));
        assert_eq!((pos.x, pos.y, pos.z), (1.0, 2.0, 3.0), "la position monde reste lue telle quelle");
        let sol = build_movement_packet(0xEE, 0xF130_0042, MovementInfo { x: 1.0, ..Default::default() });
        let mut p = Packet::with_data(0xEE, sol.data);
        assert_eq!(parse_incoming_movement(&mut p).expect("parse ok").1.transport, None);
    }

    #[test]
    fn incoming_movement_roundtrip() {
        // TSK-087 : le payload construit par `movement::build_movement_packet`
        // (ce que ce client envoie pour lui-même) doit être exactement ce
        // que `parse_incoming_movement` sait relire pour un *autre* joueur --
        // même format `MovementInfo` des deux côtés.
        let packet = super::super::movement::build_movement_packet(
            0xEE,
            0xF130_0042,
            super::super::movement::MovementInfo {
                time_ms: 1234,
                x: 10.0,
                y: 20.0,
                z: 5.0,
                orientation: 1.5,
                transport: None, ..Default::default() },
        );
        let mut p = Packet::with_data(0, packet.data);
        let (guid, position) = parse_incoming_movement(&mut p).expect("parse ok");
        assert_eq!(guid, 0xF130_0042);
        assert_eq!(position.x, 10.0);
        assert_eq!(position.y, 20.0);
        assert_eq!(position.z, 5.0);
        assert_eq!(position.orientation, 1.5);
    }

    /// TSK-819 : la progression d'un transport (u32 ms apres `UPDATEFLAG_TRANSPORT`) est rendue a part.
    #[test]
    fn la_progression_d_un_transport_est_lue_du_bloc_de_creation() {
        let mut packet = Packet::new(0);
        packet.write_u32(1);
        packet.write_u8(0x02);
        packet.write_packed_guid(0xF110_0001);
        packet.write_u8(5); // GameObject
        packet.write_u16(UPDATEFLAG_STATIONARY_POSITION | UPDATEFLAG_TRANSPORT);
        for v in [10.0f32, 20.0, 5.0, 1.5] {
            packet.write_f32(v);
        }
        packet.write_u32(123_456); // progression
        packet.write_u8(0);
        let updates = parse_update_object(Packet::with_data(0, packet.data));
        assert_eq!(updates.len(), 2);
        assert!(matches!(&updates[0], ObjectUpdate::Create { guid: 0xF110_0001, .. }));
        assert!(matches!(&updates[1], ObjectUpdate::TransportProgress { guid: 0xF110_0001, progress_ms: 123_456, position: Some(_) }));
    }

    #[test]
    fn stationary_create_object_roundtrip() {
        let mut packet = Packet::new(0);
        packet.write_u32(1); // blockCount
        packet.write_u8(0x02); // CREATE_OBJECT
        packet.write_packed_guid(0xF130_0001);
        packet.write_u8(3); // ObjectType::Unit
        packet.write_u16(UPDATEFLAG_STATIONARY_POSITION);
        packet.write_f32(10.0);
        packet.write_f32(20.0);
        packet.write_f32(5.0);
        packet.write_f32(1.5);
        packet.write_u8(0); // update fields mask block count = 0

        let updates = parse_update_object(Packet::with_data(0, packet.data));
        assert_eq!(updates.len(), 1);
        match &updates[0] {
            ObjectUpdate::Create { guid, object_type, position, .. } => {
                assert_eq!(*guid, 0xF130_0001);
                assert_eq!(*object_type, ObjectType::Unit);
                let pos = position.expect("position attendue");
                assert_eq!((pos.x, pos.y, pos.z, pos.orientation), (10.0, 20.0, 5.0, 1.5));
            }
            other => panic!("bloc inattendu : {other:?}"),
        }
    }

    #[test]
    fn update_fields_known_subset_extracted() {
        // OBJECT_FIELD_ENTRY=3 (block 0, bit 3), UNIT_FIELD_HEALTH=24
        // (block 0, bit 24), UNIT_FIELD_MAXHEALTH=32 (block 1, bit 0),
        // UNIT_FIELD_DISPLAYID=67 (block 2, bit 3) -- valeurs lues dans
        // l'ordre des index de champ croissants, un champ inconnu au
        // milieu (bit 5 du bloc 0) doit être lu (avance correcte) sans
        // apparaître dans `UpdateFields`.
        let mut packet = Packet::new(0);
        packet.write_u8(3); // mask_block_count
        packet.write_u32((1 << 3) | (1 << 5) | (1 << 24)); // block 0
        packet.write_u32(1 << 0); // block 1
        packet.write_u32(1 << 3); // block 2
        packet.write_u32(1234); // entry (field 3)
        packet.write_u32(0xDEAD); // champ inconnu (field 5)
        packet.write_u32(50); // health (field 24)
        packet.write_u32(100); // max health (field 32)
        packet.write_u32(999); // display id (field 67)

        let fields = parse_update_fields(&mut Packet::with_data(0, packet.data), ObjectType::Unit).unwrap();
        assert_eq!(fields.entry, Some(1234));
        assert_eq!(fields.health, Some(50));
        assert_eq!(fields.max_health, Some(100));
        assert_eq!(fields.display_id, Some(999));
    }

    #[test]
    fn update_fields_gameobject_displayid_extracted() {
        // GAMEOBJECT_DISPLAYID=8 (block 0, bit 8) -- meme index de champ que
        // UNIT_FIELD_SUMMON pour un Unit, disambigue via ObjectType::GameObject
        // passe a parse_update_fields (TSK-098).
        let mut packet = Packet::new(0);
        packet.write_u8(1); // mask_block_count
        packet.write_u32((1 << 3) | (1 << 8)); // block 0
        packet.write_u32(5678); // entry (field 3)
        packet.write_u32(4242); // display id (field 8)

        let fields = parse_update_fields(
            &mut Packet::with_data(0, packet.data),
            ObjectType::GameObject,
        )
        .unwrap();
        assert_eq!(fields.entry, Some(5678));
        assert_eq!(fields.display_id, Some(4242));
    }

    #[test]
    fn out_of_range_then_create() {
        let mut packet = Packet::new(0);
        packet.write_u32(2); // blockCount (OUT_OF_RANGE + CREATE)
        packet.write_u8(0x04); // OUT_OF_RANGE_OBJECTS
        packet.write_u32(2);
        packet.write_packed_guid(0x1);
        packet.write_packed_guid(0x2);
        packet.write_u8(0x02);
        packet.write_packed_guid(0x99);
        packet.write_u8(4); // Player
        packet.write_u16(0); // pas de bloc mouvement
        packet.write_u8(0); // pas de champs

        let updates = parse_update_object(Packet::with_data(0, packet.data));
        assert_eq!(updates.len(), 2);
        assert!(matches!(&updates[0], ObjectUpdate::OutOfRange(guids) if guids == &vec![1, 2]));
        assert!(matches!(&updates[1], ObjectUpdate::Create { guid: 0x99, position: None, .. }));
    }

    #[test]
    fn spline_create_does_not_swallow_the_rest_of_the_packet() {
        // TSK-099 : un CREATE en spline (lapin/loup/sanglier/tigre en
        // patrouille...) ne doit plus faire perdre le CREATE qui le suit
        // dans le même paquet SMSG_UPDATE_OBJECT.
        let mut packet = Packet::new(0);
        packet.write_u32(2); // blockCount

        // Bloc 1 : CREATE en mouvement, MOVEMENTFLAG_SPLINE_ENABLED posé.
        packet.write_u8(0x02); // CREATE_OBJECT
        packet.write_packed_guid(0xF130_0042);
        packet.write_u8(3); // ObjectType::Unit
        packet.write_u16(UPDATEFLAG_LIVING);
        packet.write_u32(MOVEMENTFLAG_SPLINE_ENABLED); // moveFlags
        packet.write_u16(0); // moveFlags2
        packet.write_u32(1000); // time
        packet.write_f32(10.0);
        packet.write_f32(20.0);
        packet.write_f32(5.0);
        packet.write_f32(1.5);
        packet.write_u32(0); // fallTime (toujours présent)
        for _ in 0..9 {
            packet.write_f32(7.0); // vitesses
        }
        // Trajectoire ecrite comme `WriteCreate` d'AzerothCore.
        packet.write_u32(0); // splineFlags (pas de FINAL_*/ANIMATION)
        packet.write_u32(0); // timePassed
        packet.write_u32(500); // duration
        packet.write_u32(1); // splineId
        packet.write_f32(1.0); // durationMod
        packet.write_f32(1.0); // durationModNext
        packet.write_f32(0.0); // vertAccel
        packet.write_u32(0); // effectStartTime
        packet.write_u32(0); // aucun noeud : seulement le mode et la destination
        packet.write_u8(0); // splineMode
        packet.write_f32(30.0);
        packet.write_f32(40.0);
        packet.write_f32(5.0); // endPoint
        packet.write_u8(0); // update fields mask block count = 0

        // Bloc 2 : CREATE statique -- doit survivre au bloc 1.
        packet.write_u8(0x02);
        packet.write_packed_guid(0xF130_0099);
        packet.write_u8(3);
        packet.write_u16(UPDATEFLAG_STATIONARY_POSITION);
        packet.write_f32(1.0);
        packet.write_f32(2.0);
        packet.write_f32(3.0);
        packet.write_f32(0.0);
        packet.write_u8(0);

        let updates = parse_update_object(Packet::with_data(0, packet.data));
        assert_eq!(updates.len(), 2, "le bloc 2 ne doit pas être avalé par le bloc 1 en spline");
        match &updates[0] {
            ObjectUpdate::Create { guid, position, .. } => {
                assert_eq!(*guid, 0xF130_0042);
                let pos = position.expect("position lue avant le sous-bloc spline");
                assert_eq!((pos.x, pos.y, pos.z), (10.0, 20.0, 5.0));
            }
            other => panic!("bloc inattendu : {other:?}"),
        }
        assert!(matches!(&updates[1], ObjectUpdate::Create { guid: 0xF130_0099, .. }));
    }

    #[test]
    fn container_update_fields_extracted() {
        let mut packet = Packet::new(0);
        packet.write_u32(1); // 1 block

        packet.write_u8(0x02); // CREATE_OBJECT
        packet.write_packed_guid(0x4000_1234_5678_0001);
        packet.write_u8(2); // ObjectType::Container
        packet.write_u16(0); // no flags

        // Mask: UF_OBJECT_FIELD_ENTRY (3), UF_CONTAINER_FIELD_NUM_SLOTS (64 = block 2 bit 0),
        // UF_CONTAINER_FIELD_SLOT_1 (66 = block 2 bit 2 and bit 3 for low+high)
        let block_count = 3u8;
        packet.write_u8(block_count);
        packet.write_u32(1 << 3); // block 0: entry
        packet.write_u32(0);      // block 1: none
        packet.write_u32((1 << 0) | (1 << 2) | (1 << 3)); // block 2: num_slots (64), slot 0 low (66), slot 0 high (67)

        packet.write_u32(2345); // entry
        packet.write_u32(16);   // num_slots
        packet.write_u32(0x5678_0002); // slot 0 low
        packet.write_u32(0x4000_1234); // slot 0 high

        let updates = parse_update_object(Packet::with_data(0, packet.data));
        assert_eq!(updates.len(), 1);
        match &updates[0] {
            ObjectUpdate::Create { guid, object_type, fields, .. } => {
                assert_eq!(*guid, 0x4000_1234_5678_0001);
                assert_eq!(*object_type, ObjectType::Container);
                assert_eq!(fields.entry, Some(2345));
                assert_eq!(fields.container_num_slots, Some(16));
                assert_eq!(fields.container_slots[0], Some(0x4000_1234_5678_0002));
            }
            other => panic!("type d'update inattendu: {other:?}"),
        }
    }
}


#[cfg(test)]
mod tsk592_regression {
    use super::*;

    fn update_packet(create: bool, guid: u64, values: &[(u32, u32)]) -> Packet {
        let mut packet = Packet::new(0);
        packet.write_u32(1);
        packet.write_u8(if create { 2 } else { 0 });
        packet.write_packed_guid(guid);
        if create {
            packet.write_u8(2); // Container
            packet.write_u16(0);
        }
        let blocks = values.iter().map(|(i, _)| i / 32 + 1).max().unwrap_or(0);
        packet.write_u8(blocks as u8);
        for block in 0..blocks {
            let mask = values.iter().filter(|(i, _)| i / 32 == block)
                .fold(0, |mask, (i, _)| mask | (1 << (i % 32)));
            packet.write_u32(mask);
        }
        let mut sorted = values.to_vec();
        sorted.sort_unstable_by_key(|(i, _)| *i);
        for (_, value) in sorted { packet.write_u32(value); }
        Packet::with_data(0, packet.data)
    }

    fn fields(updates: Vec<ObjectUpdate>) -> UpdateFields {
        assert_eq!(updates.len(), 1);
        match updates.into_iter().next().unwrap() {
            ObjectUpdate::Values { fields, .. } | ObjectUpdate::Create { fields, .. } => fields,
            other => panic!("unexpected update: {other:?}"),
        }
    }

    #[test]
    fn tsk592_values_container_slots_without_size_and_explicit_clear() {
        let guid = 0x4000_0000_0000_00d4;
        // Actual reported destination: slot 6 (zero-based wire slot 5).
        for item in [0x4000_0000_0000_00abu64, 0] {
            let result = fields(parse_update_object(update_packet(false, guid,
                &[(76, item as u32), (77, (item >> 32) as u32)])));
            assert_eq!(result.container_num_slots, None);
            assert_eq!(result.container_slots[5], Some(item));
            for (slot, value) in result.container_slots.iter().enumerate() {
                if slot != 5 { assert_eq!(*value, None, "unchanged slot {slot}"); }
            }
        }
    }

    #[test]
    fn tsk592_all_container_slots_create_and_values_do_not_decode_unit_fields() {
        let mut values = vec![(64, 36)];
        for slot in 0..36u32 {
            values.push((66 + slot * 2, 1000 + slot));
            values.push((67 + slot * 2, 0x4000_0000));
        }
        for create in [true, false] {
            let result = fields(parse_update_object(update_packet(create, 0x4000_0000_0000_00d4, &values)));
            assert_eq!(result.container_num_slots, Some(36));
            #[allow(clippy::needless_range_loop)] // TSK-1417 : l'indice sert aussi a la valeur attendue (test)
            for slot in 0..36 { assert_eq!(result.container_slots[slot], Some(0x4000_0000_0000_0000 | (1000 + slot as u64)), "slot {slot}, create={create}"); }
            assert_eq!(result.stats, [None; 5]);
            assert_eq!(result.resistances, [None; 7]);
            assert_eq!(result.attack_power, None);
        }
    }

    #[test]
    fn tsk592_compressed_container_values_and_item_stack_count() {
        use std::io::Write;
        let plain = update_packet(false, 0x4000_0000_0000_00d4, &[(76, 171), (77, 0x4000_0000)]);
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(&plain.data).unwrap();
        let mut compressed = Packet::new(0);
        compressed.write_u32(plain.data.len() as u32);
        compressed.write_bytes(&encoder.finish().unwrap());
        let result = fields(parse_compressed_update_object(Packet::with_data(0, compressed.data)).unwrap());
        assert_eq!(result.container_slots[5], Some(0x4000_0000_0000_00ab));
        let item = fields(parse_update_object(update_packet(false, 0x4000_0000_0000_00ab, &[(14, 7)])));
        assert_eq!(item.stack_count, Some(7));
        assert_eq!(item.container_slots, [None; 36]);
        assert_eq!(item.container_num_slots, None);
    }

    /// TSK-607 : un bloc de creation d'objet (sac du joueur) coupe a n'importe quel octet ne produit
    /// ni panique ni objet aux champs inventes ; le paquet complet donne l'objet exact.
    #[test]
    fn tsk607_un_objet_tronque_ne_produit_pas_d_objet_invente() {
        let guid = 0x4000_0000_0000_0101u64;
        // ITEM_FIELD_OWNER (6-7), ITEM_FIELD_CONTAINED (8-9), entree (3), pile (14).
        let complet = update_packet(true, guid, &[(3, 2589), (6, 1), (8, 1), (14, 3)]);
        let mut octets = complet.data.clone();
        let mut g = Packet::new(0);
        g.write_packed_guid(guid);
        octets[4 + 1 + g.data.len()] = 1; // type d'objet : Item (le gabarit ecrit Container)
        let lire = |o: &[u8]| parse_update_object(Packet::with_data(0, o.to_vec()));
        let entier = fields(lire(&octets));
        assert_eq!((entier.entry, entier.stack_count), (Some(2589), Some(3)));
        for coupe in 0..octets.len() {
            for u in lire(&octets[..coupe]) {
                if let ObjectUpdate::Create { fields, .. } | ObjectUpdate::Values { fields, .. } = u {
                    assert!(fields.stack_count.is_none() || fields.stack_count == Some(3), "pile inventee a {coupe} octets : {:?}", fields.stack_count);
                    assert!(fields.entry.is_none() || fields.entry == Some(2589), "entree inventee a {coupe} octets : {:?}", fields.entry);
                    panic!("bloc rendu a {coupe} octets sur {} : {:?}", octets.len(), (fields.entry, fields.stack_count));
                }
            }
        }
    }

    #[test]
    fn tsk592_unit_fields_are_not_container_slots() {
        let result = fields(parse_update_object(update_packet(false, 0xf130_0000_0000_0001,
            &[(24, 99), (84, 12), (99, 34), (123, 56)])));
        assert_eq!(result.health, Some(99));
        assert_eq!(result.stats[0], Some(12));
        assert_eq!(result.resistances[0], Some(34));
        assert_eq!(result.attack_power, Some(56));
        assert_eq!(result.container_slots, [None; 36]);
    }
}

#[cfg(test)]
mod tsk542_statistiques_de_combat {
    use super::*;

    /// Même forme de paquet que `tsk592_regression`, mais pour un joueur : les
    /// champs du palier B sont PRIVATE et n'arrivent que sur son propre
    /// personnage.
    fn paquet_joueur(guid: u64, valeurs: &[(u32, u32)]) -> Packet {
        let mut packet = Packet::new(0);
        packet.write_u32(1);
        packet.write_u8(0); // Values
        packet.write_packed_guid(guid);
        let blocs = valeurs.iter().map(|(i, _)| i / 32 + 1).max().unwrap_or(0);
        packet.write_u8(blocs as u8);
        for bloc in 0..blocs {
            let masque = valeurs
                .iter()
                .filter(|(i, _)| i / 32 == bloc)
                .fold(0u32, |m, (i, _)| m | (1 << (i % 32)));
            packet.write_u32(masque);
        }
        let mut tries = valeurs.to_vec();
        tries.sort_unstable_by_key(|(i, _)| *i);
        for (_, v) in tries {
            packet.write_u32(v);
        }
        Packet::with_data(0, packet.data)
    }

    fn champs(updates: Vec<ObjectUpdate>) -> UpdateFields {
        assert_eq!(updates.len(), 1);
        match updates.into_iter().next().unwrap() {
            ObjectUpdate::Values { fields, .. } | ObjectUpdate::Create { fields, .. } => fields,
            autre => panic!("update inattendu: {autre:?}"),
        }
    }

    /// Les pourcentages arrivent en flottants : lus comme des entiers, 4,25 %
    /// deviendrait 1 082 654 720 et s'afficherait tel quel.
    #[test]
    fn les_pourcentages_sont_decodes_comme_des_flottants() {
        let guid = 0x0000_0000_0000_0001;
        let r = champs(parse_update_object(paquet_joueur(
            guid,
            &[
                (1029, 4.25f32.to_bits()),
                (1025, 2.75f32.to_bits()),
                (1026, 5.0f32.to_bits()),
                (1024, 1.5f32.to_bits()),
                (1030, 3.5f32.to_bits()),
            ],
        )));
        assert_eq!(r.crit_percentage, Some(4.25));
        assert_eq!(r.dodge_percentage, Some(2.75));
        assert_eq!(r.parry_percentage, Some(5.0));
        assert_eq!(r.block_percentage, Some(1.5));
        assert_eq!(r.ranged_crit_percentage, Some(3.5));
    }

    /// Les 25 cotes sont contiguës : une borne fausse décalerait toute la
    /// série, ou mordrait sur le champ voisin.
    #[test]
    fn les_cotes_de_combat_occupent_leurs_vingt_cinq_rangs() {
        let guid = 0x0000_0000_0000_0001;
        let valeurs: Vec<(u32, u32)> =
            (0..25u32).map(|i| (1231 + i, 500 + i)).collect();
        let r = champs(parse_update_object(paquet_joueur(guid, &valeurs)));
        #[allow(clippy::needless_range_loop)] // TSK-1417 : l'indice sert aussi a la valeur attendue (test)
        for i in 0..25usize {
            assert_eq!(r.combat_ratings[i], Some(500 + i as u32), "cote {i}");
        }
        // Le rang suivant n'appartient pas à la série.
        let r = champs(parse_update_object(paquet_joueur(guid, &[(1231 + 25, 9)])));
        assert!(r.combat_ratings.iter().all(|c| c.is_none()));
    }

    /// Degats et vitesse d'arme : flottants pour les uns, millisecondes
    /// entieres pour les autres. Les confondre donnerait une arme frappant
    /// pour 1,1 milliard, ou une attaque toutes les 0,000002 seconde.
    #[test]
    fn degats_et_vitesse_d_arme_ont_chacun_leur_type() {
        let guid = 0x0000_0000_0000_0001;
        let r = champs(parse_update_object(paquet_joueur(
            guid,
            &[
                (62, 2600),
                (63, 1900),
                (64, 3000),
                (70, 12.5f32.to_bits()),
                (71, 18.5f32.to_bits()),
                (72, 6.25f32.to_bits()),
                (73, 9.75f32.to_bits()),
                (129, 20.0f32.to_bits()),
                (130, 30.0f32.to_bits()),
                (40, 2.5f32.to_bits()),
                (47, 0.5f32.to_bits()),
            ],
        )));
        assert_eq!(r.base_attack_time, [Some(2600), Some(1900)]);
        assert_eq!(r.ranged_attack_time, Some(3000));
        assert_eq!(r.min_damage, Some(12.5));
        assert_eq!(r.max_damage, Some(18.5));
        assert_eq!(r.min_offhand_damage, Some(6.25));
        assert_eq!(r.max_offhand_damage, Some(9.75));
        assert_eq!(r.min_ranged_damage, Some(20.0));
        assert_eq!(r.max_ranged_damage, Some(30.0));
        assert_eq!(r.mana_regen, Some(2.5));
        assert_eq!(r.mana_regen_interrupted, Some(0.5));
    }

    /// Ces rangs n'appartiennent qu'au schéma joueur : sur une créature, le
    /// même index désigne autre chose, et le lire donnerait une statistique
    /// inventée.
    #[test]
    fn une_creature_ne_produit_aucune_statistique_de_joueur() {
        let creature = 0xF130_0000_0000_0001;
        let r = champs(parse_update_object(paquet_joueur(
            creature,
            &[(1029, 4.25f32.to_bits()), (1027, 12), (1231, 500)],
        )));
        assert_eq!(r.crit_percentage, None);
        assert_eq!(r.expertise, None);
        assert_eq!(r.combat_ratings[0], None);
    }

    /// Expertise et bonus de sorts : entiers, pas flottants, et chacun à son
    /// rang. `PLAYER_EXPERTISE` (1027) voisine `PLAYER_OFFHAND_EXPERTISE`.
    #[test]
    fn expertise_et_bonus_de_sorts_gardent_leur_rang() {
        let guid = 0x0000_0000_0000_0001;
        let r = champs(parse_update_object(paquet_joueur(
            guid,
            &[(1027, 12), (1028, 8), (1171, 200), (1177, 206), (1192, 77)],
        )));
        assert_eq!(r.expertise, Some(12));
        assert_eq!(r.offhand_expertise, Some(8));
        assert_eq!(r.spell_damage_done[0], Some(200));
        assert_eq!(r.spell_damage_done[6], Some(206));
        assert_eq!(r.spell_healing_done, Some(77));
    }

    /// TSK-839 / TSK-619 : malus (signe), multiplicateur (flottant), blocage et penetration, chacun a son rang.
    #[test]
    fn tsk839_malus_multiplicateur_blocage_et_penetration() {
        let guid = 0x0000_0000_0000_0001;
        let r = champs(parse_update_object(paquet_joueur(
            guid,
            &[
                (1178, (-15i32) as u32),
                (1185, 1.1f32.to_bits()),
                (1191, 0.9f32.to_bits()),
                (1039, 42),
                (1195, (-10i32) as u32),
                (1184, (-3i32) as u32),
            ],
        )));
        assert_eq!(r.damage_done_neg[0], Some(-15));
        assert_eq!(r.damage_done_neg[6], Some(-3));
        assert_eq!(r.damage_done_pct[0], Some(1.1));
        assert_eq!(r.damage_done_pct[6], Some(0.9));
        assert_eq!(r.shield_block, Some(42));
        assert_eq!(r.mod_target_resistance, Some(-10));
        assert_eq!(r.spell_healing_done, None, "1192 n'a pas ete envoye : rien ne deborde sur lui");
    }
}

#[cfg(test)]
mod tests_indices_drapeaux {
    #[test]
    fn les_drapeaux_de_pnj_et_dynamiques_suivent_le_format_3_3_5a() {
        assert_eq!(super::UF_UNIT_NPC_FLAGS, 82);
        assert_eq!(super::UF_UNIT_DYNAMIC_FLAGS, 79);
    }
}
