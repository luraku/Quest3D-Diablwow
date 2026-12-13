// TSK-180 -- Système de sorts, grimoire, barre d'actions, incantation et entraîneurs
// Protocoles WotLK build 12340 (3.3.5a).

use crate::packet::Packet;
use super::opcodes;

#[derive(Debug, Clone, Default)]
pub struct TrainerSpell {
    pub spell_id: u32,
    pub usable_state: u8, // 0 = usable, 1 = unavailable, 2 = already known
    pub cost_copper: u32,
    pub point_cost: u32,
    pub req_level: u32,
    pub req_skill_id: u32,
    pub req_skill_val: u32,
    pub req_ability_1: u32,
    pub req_ability_2: u32,
    pub req_ability_3: u32,
}

#[derive(Debug, Clone, Default)]
pub struct TrainerList {
    pub trainer_guid: u64,
    pub trainer_type: u32,
    pub spells: Vec<TrainerSpell>,
    pub greeting: String,
}

/// Construit `CMSG_CAST_SPELL` (`0x12E`)
pub fn build_cast_spell(cast_count: u8, spell_id: u32, target_guid: u64) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_CAST_SPELL);
    packet.write_u8(cast_count);
    packet.write_u32(spell_id);
    packet.write_u8(0); // cast flags

    if target_guid != 0 {
        // Un objet du monde (noeud de recolte, coffre) n'est pas une unite : `TARGET_FLAG_GAMEOBJECT`,
        // sinon le serveur refuse le sort (cible invalide). Hauts de guid : objet `0xF110`,
        // transport `0xF120`, transport de carte `0x1FC0`.
        let flag = if matches!(target_guid >> 48, 0xF110 | 0xF120 | 0x1FC0) { 0x0800 } else { 0x0002 };
        packet.write_u32(flag);
        packet.write_packed_guid(target_guid);
    } else {
        packet.write_u32(0x0000); // TARGET_FLAG_SELF
    }
    packet
}

/// `CMSG_CAST_SPELL` dont la cible est un objet (`TARGET_FLAG_ITEM` = `0x0010`) : Nourrir le familier
/// (TSK-807), crochetage, enchantement.
pub fn build_cast_spell_item(cast_count: u8, spell_id: u32, item_guid: u64) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_CAST_SPELL);
    packet.write_u8(cast_count);
    packet.write_u32(spell_id);
    packet.write_u8(0); // cast flags
    packet.write_u32(0x0010);
    packet.write_packed_guid(item_guid);
    packet
}

/// Construit `CMSG_CAST_SPELL` pour un sort ciblé au sol (`TARGET_FLAG_DEST_LOCATION` = `0x0040`)
pub fn build_cast_spell_location(cast_count: u8, spell_id: u32, x: f32, y: f32, z: f32) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_CAST_SPELL);
    packet.write_u8(cast_count);
    packet.write_u32(spell_id);
    packet.write_u8(0); // cast flags
    packet.write_u32(0x0040); // TARGET_FLAG_DEST_LOCATION
    packet.write_f32(x);
    packet.write_f32(y);
    packet.write_f32(z);
    packet
}

/// TSK-274 : Construit `CMSG_PET_ACTION` (`0x175`)
pub fn build_pet_action(pet_guid: u64, action: u32, target_guid: u64) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_PET_ACTION);
    packet.write_u64(pet_guid);
    packet.write_u32(action);
    packet.write_u64(target_guid);
    packet
}

/// Parse `SMSG_INITIAL_SPELLS` (`0x12A`)
pub fn parse_initial_spells(mut packet: Packet) -> Vec<u32> {
    let mut spells = Vec::new();
    if !packet.has_remaining(3) {
        return spells;
    }
    let _unknown = packet.read_u8();
    let spell_count = packet.read_u16();
    for _ in 0..spell_count {
        if !packet.has_remaining(6) {
            break;
        }
        let spell_id = packet.read_u32();
        let _slot = packet.read_u16();
        if spell_id != 0 {
            spells.push(spell_id);
        }
    }
    spells
}

/// TSK-566 : nature d'un bouton de barre d'action reçu du serveur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionButton {
    Spell(u32),
    Item(u32),
    Macro(u32),
}

/// TSK-566 : nombre de slots transmis par `SMSG_ACTION_BUTTONS` en WotLK 3.3.5a.
pub const ACTION_BUTTON_COUNT: usize = 144;

/// Parse `SMSG_ACTION_BUTTONS` (`0x129`) — WotLK 3.3.5a.
///
/// Format vérifié sur WoWee (`src/game/game_handler_packets.cpp`) : un octet de
/// mode suivi de 144 entrées `uint32` empaquetées, `type = (packed >> 24) & 0xFF`
/// (`0x00` sort, `0x80` objet, `0x40` macro) et `id = packed & 0x00FF_FFFF`.
/// Un `packed` nul désigne un slot vide : il est ignoré plutôt que remonté, afin
/// de ne pas écraser ce que le client a déjà en place.
///
/// Renvoie les couples `(index de slot 0-based, action)`.
pub fn parse_action_buttons(mut packet: Packet) -> Vec<(u8, ActionButton)> {
    let mut buttons = Vec::new();
    // Le serveur peut émettre le paquet en mode « initial » ou « mise à jour » ;
    // l'octet de mode n'est présent qu'en 3.3.5a, où la taille utile vaut
    // 1 + 144 * 4 octets.
    if packet.has_remaining(1 + ACTION_BUTTON_COUNT * 4) {
        let _mode = packet.read_u8();
    }
    for slot in 0..ACTION_BUTTON_COUNT {
        if !packet.has_remaining(4) {
            break;
        }
        let packed = packet.read_u32();
        if packed == 0 {
            continue;
        }
        let id = packed & 0x00FF_FFFF;
        let action = match (packed >> 24) & 0xFF {
            0x00 => ActionButton::Spell(id),
            0x80 => ActionButton::Item(id),
            0x40 => ActionButton::Macro(id),
            _ => continue,
        };
        buttons.push((slot as u8, action));
    }
    buttons
}

/// Parse `SMSG_LEARNED_SPELL` (`0x12B`)
pub fn parse_learned_spell(mut packet: Packet) -> Option<u32> {
    if !packet.has_remaining(4) {
        return None;
    }
    Some(packet.read_u32())
}

/// Parse `SMSG_REMOVED_SPELL` (`0x203`)
pub fn parse_removed_spell(mut packet: Packet) -> Option<u32> {
    if !packet.has_remaining(4) {
        return None;
    }
    Some(packet.read_u32())
}

/// Lecture cote serveur d'un `CMSG_CAST_SPELL` : (compte, sort, cible : 0 soi-meme). Seules les
/// cibles unite (`TARGET_FLAG_UNIT`) sont relues ; les autres rendent 0.
pub fn parse_cast_spell(p: &mut Packet) -> Option<(u8, u32, u64)> {
    if !p.has_remaining(1 + 4 + 1 + 4) {
        return None;
    }
    let compte = p.read_u8();
    let sort = p.read_u32();
    let _drapeaux = p.read_u8();
    let masque = p.read_u32();
    let cible = if masque & 0x2 != 0 && p.has_full_packed_guid() { p.read_packed_guid() } else { 0 };
    Some((compte, sort, cible))
}

#[cfg(test)]
mod cible_objet_tests {
    use super::*;

    #[test]
    fn un_sort_sur_objet_porte_le_drapeau_item_et_le_guid_empaquete() {
        let p = build_cast_spell_item(0, 6991, 0x4000_0000_0000_0123);
        // compte, sort (u32), drapeaux de lancement, masque de cible (u32), guid empaquete (masque + octets non nuls)
        assert_eq!(&p.data[..1], &[0]);
        assert_eq!(&p.data[1..5], &6991u32.to_le_bytes());
        assert_eq!(p.data[5], 0);
        assert_eq!(&p.data[6..10], &0x10u32.to_le_bytes());
        assert_eq!(&p.data[10..], &[0b1000_0011, 0x23, 0x01, 0x40]);
    }

    #[test]
    fn le_serveur_relit_un_lancer_sur_une_unite() {
        let p = build_cast_spell(3, 75, 0xF130_0000_0006_0001);
        assert_eq!(parse_cast_spell(&mut Packet::with_data(p.opcode, p.data)), Some((3, 75, 0xF130_0000_0006_0001)));
        let p = build_cast_spell(0, 133, 0);
        assert_eq!(parse_cast_spell(&mut Packet::with_data(p.opcode, p.data)), Some((0, 133, 0)));
        assert_eq!(parse_cast_spell(&mut Packet::with_data(0, vec![0; 5])), None);
    }
}

#[cfg(test)]
mod action_button_tests {
    use super::*;

    /// Fabrique une charge utile `SMSG_ACTION_BUTTONS` 3.3.5a complète :
    /// octet de mode puis 144 entrées empaquetées.
    fn wotlk_payload(slots: &[(usize, u32)]) -> Packet {
        let mut packed = vec![0u32; ACTION_BUTTON_COUNT];
        for &(slot, value) in slots {
            packed[slot] = value;
        }
        let mut packet = Packet::new(opcodes::SMSG_ACTION_BUTTONS);
        packet.write_u8(0); // mode : envoi initial
        for value in packed {
            packet.write_u32(value);
        }
        packet
    }

    #[test]
    fn decodes_spell_item_and_macro_types() {
        let packet = wotlk_payload(&[
            (0, 5176),               // sort Colère : type 0x00
            (1, 0x8000_0000 | 4540), // objet : type 0x80
            (2, 0x4000_0000 | 7),    // macro : type 0x40
        ]);
        let buttons = parse_action_buttons(packet);
        assert_eq!(
            buttons,
            vec![
                (0, ActionButton::Spell(5176)),
                (1, ActionButton::Item(4540)),
                (2, ActionButton::Macro(7)),
            ]
        );
    }

    #[test]
    fn skips_empty_slots_without_shifting_indices() {
        let packet = wotlk_payload(&[(0, 6603), (5, 5185), (11, 5176)]);
        let buttons = parse_action_buttons(packet);
        assert_eq!(
            buttons,
            vec![
                (0, ActionButton::Spell(6603)),
                (5, ActionButton::Spell(5185)),
                (11, ActionButton::Spell(5176)),
            ],
            "un slot vide ne doit pas décaler les suivants : le slot 5 doit rester le slot 5"
        );
    }

    #[test]
    fn tolerates_a_truncated_packet() {
        let mut packet = Packet::new(opcodes::SMSG_ACTION_BUTTONS);
        packet.write_u32(5176);
        packet.write_u16(0); // entrée tronquée
        // Trop court pour porter l'octet de mode : lu directement comme des entrées.
        assert_eq!(parse_action_buttons(packet), vec![(0, ActionButton::Spell(5176))]);
    }
}

/// Construit `CMSG_TRAINER_LIST` (`0x1B0`)
pub fn build_trainer_list(trainer_guid: u64) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_TRAINER_LIST);
    packet.write_u64(trainer_guid);
    packet
}

/// Parse `SMSG_TRAINER_LIST` (`0x1B1`)
pub fn parse_trainer_list(mut packet: Packet) -> Option<TrainerList> {
    if !packet.has_remaining(16) {
        return None;
    }
    let trainer_guid = packet.read_u64();
    let trainer_type = packet.read_u32();
    let spell_count = packet.read_u32();

    let mut spells = Vec::with_capacity(spell_count as usize);
    for _ in 0..spell_count {
        if !packet.has_remaining(38) {
            break;
        }
        let spell_id = packet.read_u32();
        let usable_state = packet.read_u8();
        let cost_copper = packet.read_u32();
        let point_cost_1 = packet.read_u32();
        let _point_cost_2 = packet.read_u32();
        let req_level = packet.read_u8() as u32;
        let req_skill_id = packet.read_u32();
        let req_skill_val = packet.read_u32();
        let req_ability_1 = packet.read_u32();
        let req_ability_2 = packet.read_u32();
        let req_ability_3 = packet.read_u32();

        spells.push(TrainerSpell {
            spell_id,
            usable_state,
            cost_copper,
            point_cost: point_cost_1,
            req_level,
            req_skill_id,
            req_skill_val,
            req_ability_1,
            req_ability_2,
            req_ability_3,
        });
    }

    let greeting = packet.read_string();

    Some(TrainerList {
        trainer_guid,
        trainer_type,
        spells,
        greeting,
    })
}

/// Construit `CMSG_TRAINER_BUY_SPELL` (`0x1B2`)
pub fn build_trainer_buy_spell(trainer_guid: u64, spell_id: u32) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_TRAINER_BUY_SPELL);
    packet.write_u64(trainer_guid);
    packet.write_u32(spell_id);
    packet
}

/// TSK-204 : Construit `CMSG_LEARN_TALENT` (`0x251`)
///
/// TSK-792 : `requested_rank` est compté à partir de 1 partout dans le client ;
/// sur le fil il part à partir de 0 (indice dans `TalentEntry::RankID`, cf.
/// WoWee `LearnTalentPacket::build`). Envoyé tel quel, le premier rang d'un
/// talent se lisait « deuxième rang » : deux points dépensés pour un clic, et
/// des rangs affichés à 2/3 sans rapport avec ce que le joueur avait choisi.
pub fn build_learn_talent(talent_id: u32, requested_rank: u32) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_LEARN_TALENT);
    packet.write_u32(talent_id);
    packet.write_u32(requested_rank.saturating_sub(1));
    packet
}

/// `CMSG_PET_LEARN_TALENT` : comme `build_learn_talent`, le rang demande compte a partir de un.
pub fn build_pet_learn_talent(pet_guid: u64, talent_id: u32, requested_rank: u32) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_PET_LEARN_TALENT);
    packet.write_u64(pet_guid);
    packet.write_u32(talent_id);
    packet.write_u32(requested_rank.saturating_sub(1));
    packet
}

/// `CMSG_LEARN_PREVIEW_TALENTS_PET` : GUID du familier, nombre de talents, puis `(talent, index du rang)` chacun.
/// Le serveur en lit 30 au plus.
pub fn build_pet_learn_talents(pet_guid: u64, talents: &[(u32, u32)]) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_LEARN_PREVIEW_TALENTS_PET);
    packet.write_u64(pet_guid);
    packet.write_u32(talents.len().min(30) as u32);
    for &(talent, rang) in talents.iter().take(30) {
        packet.write_u32(talent);
        packet.write_u32(rang.saturating_sub(1));
    }
    packet
}

/// `MSG_TALENT_WIPE_CONFIRM` du client : l'accord de remise a zero, avec le GUID du maitre qui l'a propose.
pub fn build_talent_wipe_confirm(npc_guid: u64) -> Packet {
    let mut packet = Packet::new(opcodes::MSG_TALENT_WIPE_CONFIRM);
    packet.write_u64(npc_guid);
    packet
}

#[cfg(test)]
mod tests_pet_talent {
    #[test]
    fn plusieurs_talents_du_familier_et_confirmation_de_remise_a_zero() {
        use super::*;
        let p = build_pet_learn_talents(7, &[(2107, 2), (2108, 1)]);
        assert_eq!(p.opcode, 0x4C2);
        assert_eq!(&p.data[8..12], &2u32.to_le_bytes());
        assert_eq!(&p.data[12..16], &2107u32.to_le_bytes());
        assert_eq!(&p.data[16..20], &1u32.to_le_bytes());
        assert_eq!(&p.data[24..28], &0u32.to_le_bytes());
        let c = build_talent_wipe_confirm(9);
        assert_eq!((c.opcode, c.data.len()), (0x2AA, 8));
    }

    use super::*;

    #[test]
    fn le_talent_du_familier_part_avec_le_guid_complet_et_l_index_du_rang() {
        let p = build_pet_learn_talent(0xF140_0000_2800_0021, 411, 2);
        assert_eq!(&p.data[..8], &0xF140_0000_2800_0021u64.to_le_bytes());
        assert_eq!(&p.data[8..12], &411u32.to_le_bytes());
        assert_eq!(&p.data[12..16], &1u32.to_le_bytes());
    }
}

#[cfg(test)]
mod tests_talent_rang {
    use super::*;

    #[test]
    fn le_premier_rang_part_a_zero_sur_le_fil() {
        let p = build_learn_talent(124, 1);
        assert_eq!(&p.data[4..8], &0u32.to_le_bytes());
        let p = build_learn_talent(124, 3);
        assert_eq!(&p.data[4..8], &2u32.to_le_bytes());
    }
}

#[cfg(test)]
mod tests_cible_objet {
    use super::*;

    /// Recolte : le sort vise un objet du monde, pas une unite.
    #[test]
    fn un_sort_sur_un_objet_du_monde_porte_le_drapeau_objet() {
        let mut p = build_cast_spell(0, 2575, 0xF110_0006_8B00_0042);
        p.read_u8();
        p.read_u32();
        p.read_u8();
        assert_eq!(p.read_u32(), 0x0800);
        let mut u = build_cast_spell(0, 100, 0xF130_0000_0000_0001);
        u.read_u8();
        u.read_u32();
        u.read_u8();
        assert_eq!(u.read_u32(), 0x0002);
    }
}
