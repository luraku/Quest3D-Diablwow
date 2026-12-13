// TSK-082 (suite) -- résolution de noms lisibles pour les entités
// distantes : joueurs (CMSG_NAME_QUERY/SMSG_NAME_QUERY_RESPONSE) et
// créatures (CMSG_CREATURE_QUERY/SMSG_CREATURE_QUERY_RESPONSE, le nom est
// partagé par entrée de créature -- template --, pas par instance/GUID).
// Wire formats vérifiés contre wowee (`src/game/world_packets_entity.cpp`
// `NameQueryResponseParser::parse`/`CreatureQueryResponseParser::parse`,
// `NameQueryPacket::build`/`CreatureQueryPacket::build`), opcodes WotLK
// 3.3.5a (12340) depuis `Data/expansions/wotlk/opcodes.json`.
//
// Seul le nom est exposé -- race/genre/classe (joueur) et sous-titre/type/
// display ids (créature, déjà connu via `UNIT_FIELD_DISPLAYID`, TSK-082
// volet 1) ne sont pas utiles à ce client et ne sont pas conservés.

use crate::packet::Packet;

use super::opcodes;

/// CMSG_NAME_QUERY -- GUID en clair (pas de GUID packé sur cette requête,
/// confirmé wowee `NameQueryPacket::build`).
pub fn build_name_query(guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_NAME_QUERY);
    p.write_u64(guid);
    p
}

/// CMSG_CREATURE_QUERY -- entrée de créature (template) + un GUID
/// d'instance (le serveur s'en sert pour retrouver rapidement l'entité,
/// wowee ne l'exploite pas côté parsing de la réponse).
pub fn build_creature_query(entry: u32, guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_CREATURE_QUERY);
    p.write_u32(entry);
    p.write_u64(guid);
    p
}

/// SMSG_NAME_QUERY_RESPONSE -- `None` si le paquet est illisible OU si le
/// serveur répond "introuvable" (`found != 0`, cf. wowee).
pub fn parse_name_query_response(packet: &mut Packet) -> Option<(u64, String)> {
    if !packet.has_full_packed_guid() {
        return None;
    }
    let guid = packet.read_packed_guid();
    if !packet.has_remaining(1) {
        return None;
    }
    let found = packet.read_u8();
    if found != 0 {
        return None;
    }
    let name = packet.read_string();
    if name.is_empty() {
        return None;
    }
    Some((guid, name))
}

/// TSK-779 -- la classe du joueur dans la meme reponse : apres le nom viennent
/// le royaume (chaine), puis race, sexe et classe (trois octets en 3.3.5a,
/// mesure : 14 octets pour « Toile »). `None` si le
/// paquet s'arrete avant ou si le serveur repond « introuvable ».
pub fn parse_name_query_classe(packet: &mut Packet) -> Option<u8> {
    parse_name_query_identite(packet).map(|(_, _, classe)| classe)
}

/// TSK-984 suite : race, sexe (0 homme, 1 femme) et classe de la meme reponse.
pub fn parse_name_query_identite(packet: &mut Packet) -> Option<(u8, u8, u8)> {
    if !packet.has_full_packed_guid() {
        return None;
    }
    let _ = packet.read_packed_guid();
    if !packet.has_remaining(1) || packet.read_u8() != 0 {
        return None;
    }
    let _nom = packet.read_string();
    let _royaume = packet.read_string();
    if !packet.has_remaining(3) {
        return None;
    }
    let race = packet.read_u8();
    let sexe = packet.read_u8();
    Some((race, sexe, packet.read_u8()))
}

#[cfg(test)]
mod tests_classe {
    use super::*;

    #[test]
    fn la_classe_se_lit_dans_la_reponse_de_nom_de_14_octets() {
        let mut p = Packet::new(opcodes::SMSG_NAME_QUERY_RESPONSE);
        p.write_u8(0x01);
        p.write_u8(97);
        p.write_u8(0);
        p.write_string("Toile");
        p.write_string("");
        p.write_u8(11);
        p.write_u8(1);
        p.write_u8(8);
        p.write_u8(0);
        assert_eq!(p.data.len(), 14);
        let mut lu = Packet::with_data(p.opcode, p.data.clone());
        assert_eq!(parse_name_query_classe(&mut lu), Some(8));
        assert_eq!(parse_name_query_identite(&mut Packet::with_data(p.opcode, p.data.clone())), Some((11, 1, 8)));
    }
}

/// SMSG_CREATURE_QUERY_RESPONSE -- le bit haut de `entry` signale "non
/// trouvé" (cf. wowee `CreatureQueryResponseParser::parse`). Seul le
/// premier des 4 champs `name` (les 3 suivants sont des traductions
/// alternatives rarement peuplées par les cores serveur) est conservé --
/// les champs restants du paquet (sous-titre, icône, type, display ids...)
/// ne sont pas lus : paquet discret, pas de risque de désynchroniser un
/// flux au-delà de ce paquet en s'arrêtant tôt.
pub fn parse_creature_query_response(packet: &mut Packet) -> Option<(u32, String)> {
    if !packet.has_remaining(4) {
        return None;
    }
    let entry = packet.read_u32();
    if entry & 0x8000_0000 != 0 {
        return None;
    }
    if !packet.has_remaining(1) {
        return None;
    }
    let name = packet.read_string();
    if name.is_empty() {
        return None;
    }
    Some((entry, name))
}

/// TSK-757 -- gabarit d'un objet de jeu (`SMSG_GAMEOBJECT_QUERY_RESPONSE`), de quoi savoir si
/// c'est un noeud de recolte : `go_type` 3 (CHEST) porte son `lockId` en `data[0]`.
#[derive(Debug, Clone, PartialEq)]
pub struct GameObjectInfo {
    pub entry: u32,
    pub go_type: u32,
    pub display_id: u32,
    pub name: String,
    pub data: [u32; 24],
}

/// CMSG_GAMEOBJECT_QUERY -- entree (template) + GUID d'instance (WoWee `GameObjectQueryPacket`).
pub fn build_gameobject_query(entry: u32, guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_GAMEOBJECT_QUERY);
    p.write_u32(entry);
    p.write_u64(guid);
    p
}

/// SMSG_GAMEOBJECT_QUERY_RESPONSE WotLK : entry, type, displayId, 4 noms, 3 chaines
/// (icone, legende de la barre de lancement, inconnue), 24 champs `data`, taille, objets de
/// quete (WoWee `parseGameObjectQueryBody`, `extraStrings = 3`). Le bit haut de `entry` signale
/// "introuvable". Un paquet tronque avant les 24 champs est rejete plutot que lu de travers.
pub fn parse_gameobject_query_response(packet: &mut Packet) -> Option<GameObjectInfo> {
    if !packet.has_remaining(4) {
        return None;
    }
    let entry = packet.read_u32();
    if entry & 0x8000_0000 != 0 || !packet.has_remaining(8) {
        return None;
    }
    let go_type = packet.read_u32();
    let display_id = packet.read_u32();
    let name = packet.read_string();
    for _ in 0..6 {
        // noms 2 a 4, puis icone, legende, inconnue
        packet.read_string();
    }
    if !packet.has_remaining(24 * 4) {
        return None;
    }
    let mut data = [0u32; 24];
    for d in &mut data {
        *d = packet.read_u32();
    }
    Some(GameObjectInfo { entry, go_type, display_id, name, data })
}

/// CMSG_ITEM_QUERY_SINGLE -- entrée d'item (template) + GUID optionnel
pub fn build_item_query(entry: u32, guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_ITEM_QUERY_SINGLE);
    p.write_u32(entry);
    p.write_u64(guid);
    p
}

/// TSK-781 -- un des cinq sorts d'un objet : `trigger` 0 = a l'utilisation (la pierre de foyer, les
/// potions), le sort que `CMSG_USE_ITEM` doit annoncer ; la recharge est en millisecondes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ItemSpell {
    pub spell: u32,
    pub trigger: u32,
    pub cooldown_ms: i32,
    pub category: u32,
}

/// TSK-750 -- ce que l'infobulle d'origine ecrit en plus des caracteristiques : liaison, unicite,
/// classes autorisees, resistances, blocage, description. Lu dans `SMSG_ITEM_QUERY_SINGLE_RESPONSE`
/// (disposition AzerothCore `ItemHandler.cpp`, `HandleItemQuerySingleOpcode`) ; `None` : non envoye.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DetailsDObjet {
    /// `Flags` du modele (`ITEM_FLAG_IS_BOUND_TO_ACCOUNT` = 0x0800_0000, `ITEM_FLAG_HEROIC_TOOLTIP` = 0x8).
    pub flags: u32,
    /// Masque des classes autorisees (`AllowableClass`, -1 = toutes).
    pub allowable_class: Option<u32>,
    /// `MaxCount` (1 = « Unique »).
    pub max_count: Option<u32>,
    /// Resistances sacre, feu, nature, givre, ombre, arcanes.
    pub resistances: [i32; 6],
    /// `Bonding` : 1 ramasse, 2 equipe, 3 utilise, 4 objet de quete.
    pub bonding: Option<u32>,
    /// Texte en jaune entre guillemets, vide s'il n'y en a pas.
    pub description: String,
    /// Valeur de blocage d'un bouclier.
    pub block: Option<u32>,
    /// Charges de chaque sort de l'objet, dans l'ordre de `ItemQueryInfo::spells`.
    pub charges: Vec<i32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ItemQueryInfo {
    pub entry: u32,
    pub class: u32,
    pub subclass: u32,
    pub name: String,
    pub display_id: u32,
    pub quality: u32,
    pub inventory_type: u32,
    /// TSK-632 -- ce que porte la suite du paquet. `None` veut dire « le
    /// serveur n'a pas envoyé le champ », pas « zéro » : un anneau sans
    /// durabilité et une pièce à durabilité zéro ne se montrent pas pareil.
    pub item_level: Option<u32>,
    pub required_level: Option<u32>,
    /// Paires (type de caractéristique, valeur), telles qu'envoyées.
    pub stats: Vec<(u32, i32)>,
    pub armor: Option<i32>,
    /// Dégâts de l'entrée d'arme principale, et le délai en millisecondes.
    pub damage: Option<(f32, f32)>,
    pub delay_ms: Option<u32>,
    pub max_durability: Option<u32>,
    /// TSK-955 : couleur de chaque chasse (1 meta, 2 rouge, 4 jaune, 8 bleue ; 0 sans) et
    /// identifiant `GemProperties.dbc` pour une gemme.
    pub socket_colors: [u32; 3],
    pub gem_properties: u32,
    /// TSK-547 : categorie d'outil (`TotemCategory.dbc` : marteau, pioche, baguette runique), 0 sinon.
    pub totem_category: u32,
    /// TSK-723 -- prix de vente a un marchand, en cuivre (le prix du rachat
    /// est ce prix multiplie par la quantite).
    pub sell_price: Option<u32>,
    /// TSK-661 -- taille maximale d'une pile (`Stackable`).
    pub stackable: Option<u32>,
    /// TSK-688 -- premiere page du texte lisible (0 : l'objet ne se lit pas) et son support
    /// (`PageTextMaterial.dbc`). `None` : le paquet s'est arrete avant.
    pub page_text: Option<u32>,
    pub page_material: Option<u32>,
    /// TSK-781 -- les cinq sorts de l'objet (ceux dont le numero est nul sont omis).
    pub spells: Vec<ItemSpell>,
    /// TSK-750 -- liaison, unicite, classes, resistances, blocage, description.
    pub details: DetailsDObjet,
}

impl ItemQueryInfo {
    /// Un objet dont on ne connaît que l'en-tête : le paquet s'est arrêté
    /// avant la suite, et aucun champ n'est inventé.
    fn entete(entry: u32, class: u32, subclass: u32, name: String) -> Self {
        Self {
            entry,
            class,
            subclass,
            name,
            display_id: 0,
            quality: 1,
            inventory_type: 0,
            item_level: None,
            required_level: None,
            stats: Vec::new(),
            armor: None,
            damage: None,
            delay_ms: None,
            max_durability: None,
            socket_colors: [0; 3],
            gem_properties: 0,
            totem_category: 0,
            sell_price: None,
            stackable: None,
            page_text: None,
            page_material: None,
            spells: Vec::new(),
            details: DetailsDObjet::default(),
        }
    }
}

/// TSK-632 -- certains cores omettent `BuyCount`, ce qui décale d'un champ
/// tout ce qui suit. `inventory_type` seul ne les distingue pas : sans
/// `BuyCount`, la lecture atterrit sur `AllowableClass`, et le masque d'un
/// objet réservé à une classe est un petit nombre qui passe n'importe quel
/// test de plage (WoWee, `world_packets_entity.cpp:466`).
///
/// On note donc les deux lectures sur plusieurs champs à la fois : une
/// mauvaise hypothèse les décale tous, donc la bonne est celle où *chaque*
/// champ reste crédible, pas seulement le premier.
fn note_de_la_disposition(packet: &mut Packet, depart: usize, avec_buy_count: bool) -> i32 {
    packet.set_read_pos(depart);
    if !packet.has_remaining(if avec_buy_count { 36 } else { 32 }) {
        return -1;
    }
    let _flags = packet.read_u32();
    let _flags2 = packet.read_u32();
    let buy_count = if avec_buy_count { packet.read_u32() } else { 1 };
    let buy_price = packet.read_u32();
    let sell_price = packet.read_u32();
    let inventory_type = packet.read_u32();
    let allowable_class = packet.read_u32();
    let allowable_race = packet.read_u32();
    let item_level = packet.read_u32();
    let required_level = packet.read_u32();

    const TOUTES_CLASSES: u32 = 0xFFFF_FFFF;
    let mut note = 0;
    if inventory_type <= 28 {
        note += 1; // INVTYPE_RELIC est le dernier
    }
    if allowable_class == TOUTES_CLASSES || allowable_class & !0x7FF == 0 {
        note += 1; // onze classes
    }
    if allowable_race == TOUTES_CLASSES || allowable_race & !0x7FF == 0 {
        note += 1; // onze races jouables
    }
    if item_level <= 1000 {
        note += 1;
    }
    if required_level <= 255 {
        note += 1;
    }
    if sell_price <= buy_price {
        note += 1; // un vendeur ne rachète jamais plus cher qu'il ne vend
    }
    // Le champ qui tranche quand tout le reste semble plausible des deux
    // côtés : `BuyCount` est un lot de vente, un pour presque tout. Lire une
    // disposition qui n'en a pas comme si elle en avait pose un prix ici, et
    // les prix ne sont pas petits.
    if avec_buy_count && buy_count > 100 {
        note -= 2;
    }
    note
}

/// SMSG_ITEM_QUERY_SINGLE_RESPONSE -- lit les informations d'un objet (nom, qualité, display_id...)
pub fn parse_item_query_response(packet: &mut Packet) -> Option<ItemQueryInfo> {
    if !packet.has_remaining(4) {
        return None;
    }
    let entry = packet.read_u32();
    if entry & 0x8000_0000 != 0 {
        return None;
    }
    if !packet.has_remaining(12) {
        return None;
    }
    let class = packet.read_u32();
    let subclass = packet.read_u32();
    let _sound_override = packet.read_u32();
    let name = packet.read_string();
    if name.is_empty() {
        return None;
    }
    let _name2 = packet.read_string();
    let _name3 = packet.read_string();
    let _name4 = packet.read_string();
    if !packet.has_remaining(16) {
        return Some(ItemQueryInfo::entete(entry, class, subclass, name));
    }
    let display_id = packet.read_u32();
    let quality = packet.read_u32();

    let apres_qualite = packet.read_pos;
    let avec_buy_count =
        note_de_la_disposition(packet, apres_qualite, true) >= note_de_la_disposition(packet, apres_qualite, false);

    // On relit la disposition retenue pour que le flux soit place pour la suite.
    packet.set_read_pos(apres_qualite);
    let mut info = ItemQueryInfo::entete(entry, class, subclass, name);
    info.display_id = display_id;
    info.quality = quality;
    info.details.flags = if packet.has_remaining(4) { packet.read_u32() } else { 0 };
    let _flags2 = if packet.has_remaining(4) { packet.read_u32() } else { 0 };
    if avec_buy_count && packet.has_remaining(4) {
        packet.read_u32();
    }
    let _buy_price = if packet.has_remaining(4) { packet.read_u32() } else { 0 };
    let sell_price = if packet.has_remaining(4) { packet.read_u32() } else { 0 };
    info.sell_price = Some(sell_price);
    info.inventory_type = if packet.has_remaining(4) { packet.read_u32() } else { 0 };

    // TSK-632 -- a partir d'ici, tout est optionnel : un paquet tronque rend
    // ce qu'il a lu, jamais un zero invente. Chaque section garde sa taille.
    // Les quatorze champs communs a toutes les extensions (WoWee,
    // `world_packets.cpp:68`), dont sortent le niveau d'objet et le niveau requis.
    if !packet.has_remaining(14 * 4) {
        return Some(info);
    }
    info.details.allowable_class = Some(packet.read_u32());
    let _allowable_race = packet.read_u32();
    info.item_level = Some(packet.read_u32());
    info.required_level = Some(packet.read_u32());
    // skill, rang, sort, honneur, cite, faction, rang de reputation, unicite, pile, cases
    for i in 0..10 {
        let v = packet.read_u32();
        if i == 7 {
            info.details.max_count = Some(v);
        }
        if i == 8 {
            info.stackable = Some(v);
        }
    }

    if !packet.has_remaining(4) {
        return Some(info);
    }
    // Le serveur envoie exactement `stats_count` paires, pas toujours dix.
    let stats_count = packet.read_u32().min(10);
    for _ in 0..stats_count {
        if !packet.has_remaining(8) {
            return Some(info);
        }
        let type_stat = packet.read_u32();
        let valeur = packet.read_u32() as i32;
        info.stats.push((type_stat, valeur));
    }

    if !packet.has_remaining(8) {
        return Some(info);
    }
    packet.read_u32(); // ScalingStatDistribution
    packet.read_u32(); // ScalingStatValue

    // Deux entrees de degats (12 octets), armure, six resistances, delai,
    // type de munition, portee : 64 octets.
    if !packet.has_remaining(64) {
        return Some(info);
    }
    for _ in 0..2 {
        let min = packet.read_f32();
        let max = packet.read_f32();
        let _ecole = packet.read_u32();
        if info.damage.is_none() && max > 0.0 {
            info.damage = Some((min, max));
        }
    }
    info.armor = Some(packet.read_u32() as i32);
    for r in info.details.resistances.iter_mut() {
        *r = packet.read_u32() as i32;
    }
    info.delay_ms = Some(packet.read_u32());
    packet.read_u32(); // AmmoType
    packet.read_f32(); // RangedModRange

    for _ in 0..5 {
        if !packet.has_remaining(24) {
            return Some(info);
        }
        let spell = packet.read_u32();
        let trigger = packet.read_u32();
        let charges = packet.read_u32() as i32;
        let cooldown_ms = packet.read_u32() as i32;
        let category = packet.read_u32();
        let _category_cooldown = packet.read_u32();
        if spell != 0 {
            info.spells.push(ItemSpell { spell, trigger, cooldown_ms, category });
            info.details.charges.push(charges);
        }
    }

    if !packet.has_remaining(4) {
        return Some(info);
    }
    info.details.bonding = Some(packet.read_u32());
    if packet.has_data() {
        info.details.description = packet.read_string();
    }
    if !packet.has_remaining(16) {
        return Some(info);
    }
    info.page_text = Some(packet.read_u32());
    packet.read_u32(); // LanguageID
    info.page_material = Some(packet.read_u32());
    packet.read_u32(); // StartQuest

    // LockID, Material, Sheath, RandomProperty, RandomSuffix, Block, ItemSet,
    // puis MaxDurability en huitieme position.
    if !packet.has_remaining(8 * 4) {
        return Some(info);
    }
    for i in 0..7 {
        let v = packet.read_u32();
        if i == 5 {
            info.details.block = Some(v);
        }
    }
    info.max_durability = Some(packet.read_u32());
    // TSK-955 : Area, Map, BagFamily, TotemCategory, puis trois chasses (couleur, contenu),
    // le bonus de chasse et les proprietes de gemme (`GemProperties.dbc`).
    if packet.has_remaining(16 + 24 + 8) {
        for _ in 0..3 {
            packet.read_u32();
        }
        info.totem_category = packet.read_u32();
        for c in info.socket_colors.iter_mut() {
            *c = packet.read_u32();
            packet.read_u32();
        }
        packet.read_u32();
        info.gem_properties = packet.read_u32();
    }

    Some(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_query_response_roundtrip() {
        let mut data = vec![0xFFu8];
        data.extend_from_slice(&0x1122334455667788u64.to_le_bytes());
        data.push(0); // found
        data.extend_from_slice(b"Thrall\0");
        data.extend_from_slice(b"\0"); // realmName vide
        data.extend_from_slice(&[1, 0, 2]); // race, gender, classId
        let mut packet = Packet::with_data(opcodes::SMSG_NAME_QUERY_RESPONSE, data);
        let (guid, name) = parse_name_query_response(&mut packet).expect("parses");
        assert_eq!(guid, 0x1122334455667788);
        assert_eq!(name, "Thrall");
    }

    #[test]
    fn name_query_response_not_found() {
        let mut data = vec![0xFFu8];
        data.extend_from_slice(&0x1122334455667788u64.to_le_bytes());
        data.push(1); // found != 0 -- introuvable
        let mut packet = Packet::with_data(opcodes::SMSG_NAME_QUERY_RESPONSE, data);
        assert!(parse_name_query_response(&mut packet).is_none());
    }

    #[test]
    fn creature_query_response_roundtrip() {
        let mut data = Vec::new();
        data.extend_from_slice(&42u32.to_le_bytes());
        data.extend_from_slice(b"Loup enrage\0");
        let mut packet = Packet::with_data(opcodes::SMSG_CREATURE_QUERY_RESPONSE, data);
        let (entry, name) = parse_creature_query_response(&mut packet).expect("parses");
        assert_eq!(entry, 42);
        assert_eq!(name, "Loup enrage");
    }

    /// TSK-757 -- un filon tel qu'un core 3.3.5a l'envoie : coffre (3), `lockId` en data[0].
    fn reponse_gameobject(entry: u32, go_type: u32, lock_id: u32, extra_strings: usize) -> Vec<u8> {
        let mut d = Vec::new();
        d.extend_from_slice(&entry.to_le_bytes());
        d.extend_from_slice(&go_type.to_le_bytes());
        d.extend_from_slice(&310u32.to_le_bytes());
        d.extend_from_slice(b"Copper Vein\0\0\0\0");
        d.extend(std::iter::repeat_n(0, extra_strings));
        for i in 0..24u32 {
            d.extend_from_slice(&(if i == 0 { lock_id } else { 0 }).to_le_bytes());
        }
        d.extend_from_slice(&1.0f32.to_le_bytes()); // taille
        d.extend_from_slice(&[0u8; 24]); // objets de quete
        d
    }

    #[test]
    fn gameobject_query_response_lit_type_et_verrou() {
        let mut p = Packet::with_data(opcodes::SMSG_GAMEOBJECT_QUERY_RESPONSE, reponse_gameobject(1731, 3, 19, 3));
        let info = parse_gameobject_query_response(&mut p).expect("parses");
        assert_eq!((info.entry, info.go_type, info.display_id, info.data[0]), (1731, 3, 310, 19));
        assert_eq!(info.name, "Copper Vein");
    }

    #[test]
    fn gameobject_query_response_rejette_introuvable_et_tronque() {
        let mut p = Packet::with_data(opcodes::SMSG_GAMEOBJECT_QUERY_RESPONSE, (1731u32 | 0x8000_0000).to_le_bytes().to_vec());
        assert!(parse_gameobject_query_response(&mut p).is_none());
        let mut tronque = reponse_gameobject(1731, 3, 19, 3);
        tronque.truncate(30);
        let mut p = Packet::with_data(opcodes::SMSG_GAMEOBJECT_QUERY_RESPONSE, tronque);
        assert!(parse_gameobject_query_response(&mut p).is_none());
    }

    #[test]
    fn gameobject_query_build_ecrit_entree_et_guid() {
        let p = build_gameobject_query(1731, 0xF110_0000_0000_0001);
        assert_eq!(p.opcode, opcodes::CMSG_GAMEOBJECT_QUERY);
        assert_eq!(&p.data[..4], &1731u32.to_le_bytes());
        assert_eq!(p.data.len(), 12);
    }

    #[test]
    fn creature_query_response_not_found() {
        let mut data = Vec::new();
        data.extend_from_slice(&(42u32 | 0x8000_0000).to_le_bytes());
        let mut packet = Packet::with_data(opcodes::SMSG_CREATURE_QUERY_RESPONSE, data);
        assert!(parse_creature_query_response(&mut packet).is_none());
    }

    /// TSK-632 -- une epee a une main telle qu'un core 3.3.5a l'envoie.
    /// `avec_buy_count` choisit la disposition : certains cores omettent le
    /// champ, ce qui decale d'un cran tout ce qui suit.
    fn epee_de_test(avec_buy_count: bool) -> Vec<u8> {
        let mut d = Vec::new();
        let u = |v: u32, d: &mut Vec<u8>| d.extend_from_slice(&v.to_le_bytes());
        u(6948, &mut d); // entry
        u(2, &mut d); // class : arme
        u(7, &mut d); // subclass : epee a une main
        u(0xFFFF_FFFF, &mut d); // sound override
        d.extend_from_slice(b"Epee du sergent\0\0\0\0");
        u(31265, &mut d); // display id
        u(2, &mut d); // qualite : rare
        u(0x0800_0000, &mut d); // flags : lie au compte (TSK-750)
        u(0, &mut d); // flags2
        if avec_buy_count {
            u(1, &mut d);
        }
        u(4200, &mut d); // buy price
        u(840, &mut d); // sell price
        u(21, &mut d); // inventory type : INVTYPE_WEAPONMAINHAND
        u(0x400, &mut d); // allowable class : druide seul (TSK-750)
        u(0xFFFF_FFFF, &mut d); // allowable race
        u(23, &mut d); // item level
        u(18, &mut d); // required level
        for i in 0..10 {
            u(if i == 7 { 1 } else { 0 }, &mut d); // skill, rang, sort, honneur, cite, reputation, unicite (1), pile, cases
        }
        u(2, &mut d); // stats count
        u(4, &mut d); // ITEM_MOD_AGILITY
        u(7, &mut d);
        u(7, &mut d); // ITEM_MOD_STAMINA
        u(5, &mut d);
        u(0, &mut d); // scaling stat distribution
        u(0, &mut d); // scaling stat value
        d.extend_from_slice(&18.0f32.to_le_bytes()); // degats min
        d.extend_from_slice(&34.0f32.to_le_bytes()); // degats max
        u(0, &mut d); // ecole
        d.extend_from_slice(&0.0f32.to_le_bytes());
        d.extend_from_slice(&0.0f32.to_le_bytes());
        u(0, &mut d);
        u(0, &mut d); // armure
        for r in [0, 10, 0, 0, 0, 7] {
            u(r, &mut d); // resistances : feu 10, arcanes 7
        }
        u(2600, &mut d); // delai
        u(0, &mut d); // ammo type
        d.extend_from_slice(&0.0f32.to_le_bytes()); // ranged mod range
        for v in [7597, 1, 0, 0xFFFF_FFFF, 0, 0xFFFF_FFFF] {
            u(v, &mut d); // un sort « Equipe : » (declencheur 1)
        }
        for _ in 0..4 * 6 {
            u(0, &mut d); // quatre sorts vides
        }
        u(2, &mut d); // bind type : lie quand equipe
        d.extend_from_slice(b"Forgee a Hurlevent\0"); // description
        u(1234, &mut d); // page text
        u(0, &mut d); // langue
        u(3, &mut d); // materiau de page
        u(0, &mut d); // quete
        for _ in 0..7 {
            u(0, &mut d); // lock, materiau, fourreau, propriete, suffixe, blocage, panoplie
        }
        u(75, &mut d); // max durability
        d
    }

    #[test]
    fn item_query_response_rend_niveau_stats_et_durabilite() {
        for avec_buy_count in [true, false] {
            let mut packet =
                Packet::with_data(opcodes::SMSG_ITEM_QUERY_SINGLE_RESPONSE, epee_de_test(avec_buy_count));
            let info = parse_item_query_response(&mut packet).expect("parses");
            assert_eq!(info.name, "Epee du sergent");
            assert_eq!(info.quality, 2);
            assert_eq!(info.inventory_type, 21, "buy_count={avec_buy_count}");
            assert_eq!(info.item_level, Some(23), "buy_count={avec_buy_count}");
            assert_eq!(info.required_level, Some(18));
            assert_eq!(info.stats, vec![(4, 7), (7, 5)]);
            assert_eq!(info.damage, Some((18.0, 34.0)));
            assert_eq!(info.delay_ms, Some(2600));
            assert_eq!(info.max_durability, Some(75));
            assert_eq!((info.page_text, info.page_material), (Some(1234), Some(3)), "buy_count={avec_buy_count}");
        }
    }

    /// TSK-750 : liaison, unicite, classes, resistances, sort d'equipement et description sont lus.
    #[test]
    fn tsk750_details_de_l_infobulle_lus_du_paquet() {
        for avec_buy_count in [true, false] {
            let mut packet =
                Packet::with_data(opcodes::SMSG_ITEM_QUERY_SINGLE_RESPONSE, epee_de_test(avec_buy_count));
            let info = parse_item_query_response(&mut packet).expect("parses");
            let d = &info.details;
            assert_eq!(d.flags, 0x0800_0000);
            assert_eq!(d.allowable_class, Some(0x400));
            assert_eq!(d.max_count, Some(1));
            assert_eq!(d.resistances, [0, 10, 0, 0, 0, 7]);
            assert_eq!(d.bonding, Some(2));
            assert_eq!(d.description, "Forgee a Hurlevent");
            assert_eq!(d.block, Some(0));
            assert_eq!(info.spells.len(), 1);
            assert_eq!((info.spells[0].spell, info.spells[0].trigger), (7597, 1));
            assert_eq!(d.charges, vec![0]);
            assert_eq!(info.max_durability, Some(75), "la suite reste alignee apres la description");
        }
    }

    /// Un champ absent n'est pas un zero : un paquet coupe avant la durabilite
    /// rend `None`, et l'infobulle d'un anneau ne montre pas « 0 / 0 ».
    #[test]
    fn item_query_response_tronque_ne_comble_pas_les_trous() {
        let complet = epee_de_test(true);
        // Coupe juste apres le niveau requis : le niveau d'objet est lu, rien
        // au-dela ne l'est.
        let mut tronque = complet.clone();
        tronque.truncate(complet.len() - 4);
        let mut packet = Packet::with_data(opcodes::SMSG_ITEM_QUERY_SINGLE_RESPONSE, tronque);
        let info = parse_item_query_response(&mut packet).expect("parses");
        assert_eq!(info.item_level, Some(23));
        assert_eq!(info.max_durability, None);
        assert_eq!(info.stats, vec![(4, 7), (7, 5)]);
    }
}
