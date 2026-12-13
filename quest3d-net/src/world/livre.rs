//! TSK-688 -- documents et objets lisibles (livres, lettres) pour WotLK 3.3.5a.
//!
//! Paquets geres :
//! - CMSG_READ_ITEM (0x0AD) : le joueur lit un objet de ses sacs (sac, case) ;
//!   le serveur repond `SMSG_READ_ITEM_OK` (0x0AE) ou `SMSG_READ_ITEM_FAILED` (0x0AF),
//!   tous deux portant le GUID de l'objet. Le texte, lui, n'y est pas.
//! - CMSG_PAGE_TEXT_QUERY (0x05A) : page de texte d'un livre ; AzerothCore repond par
//!   toute la chaine de pages d'un coup (`SMSG_PAGE_TEXT_QUERY_RESPONSE` 0x05B), chacune
//!   portant l'identifiant de la suivante (0 pour la derniere).
//! - SMSG_ITEM_TEXT_QUERY_RESPONSE (0x244) : corps d'une lettre (`octet 0`, GUID, texte ;
//!   `octet 1` si l'objet n'a pas de texte).
//!
//! Formats verifies contre AzerothCore (`ItemHandler.cpp`, `QueryHandler.cpp`) et WoWee
//! (`world_packets_entity.cpp`, `world_packets_world.cpp`).

use crate::packet::Packet;

use super::opcodes;

/// CMSG_READ_ITEM : `bag` 0xFF pour le sac a dos / les emplacements portes, `slot` du serveur.
pub fn build_read_item(bag: u8, slot: u8) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_READ_ITEM);
    p.write_u8(bag);
    p.write_u8(slot);
    p
}

/// CMSG_PAGE_TEXT_QUERY : identifiant de page + GUID de l'objet (ou de l'objet de jeu) lu.
pub fn build_page_text_query(page_id: u32, guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_PAGE_TEXT_QUERY);
    p.write_u32(page_id);
    p.write_u64(guid);
    p
}

/// Une page recue : son identifiant, ses mots, et la page qui la suit (0 = derniere).
#[derive(Debug, Clone, PartialEq)]
pub struct PageDeTexte {
    pub page_id: u32,
    pub texte: String,
    pub page_suivante: u32,
}

/// SMSG_PAGE_TEXT_QUERY_RESPONSE. `None` si le paquet est tronque ou si la page vaut 0 (le
/// serveur dit alors qu'il n'a pas de telle page).
pub fn parse_page_text_response(packet: &mut Packet) -> Option<PageDeTexte> {
    if !packet.has_remaining(4) {
        return None;
    }
    let page_id = packet.read_u32();
    if page_id == 0 {
        return None;
    }
    let texte = packet.read_string();
    let page_suivante = if packet.has_remaining(4) { packet.read_u32() } else { 0 };
    Some(PageDeTexte { page_id, texte, page_suivante })
}

/// SMSG_READ_ITEM_OK / SMSG_READ_ITEM_FAILED : le GUID de l'objet, s'il est la.
pub fn parse_read_item(packet: &mut Packet) -> u64 {
    if packet.has_remaining(8) {
        packet.read_u64()
    } else {
        0
    }
}

/// SMSG_ITEM_TEXT_QUERY_RESPONSE : le corps d'une lettre. `None` si le serveur n'a pas de
/// texte pour cet objet (`octet 1`) ou si le texte est vide.
pub fn parse_item_text_response(packet: &mut Packet) -> Option<String> {
    if !packet.has_remaining(1) || packet.read_u8() != 0 {
        return None;
    }
    if !packet.has_remaining(9) {
        return None;
    }
    let _guid = packet.read_u64();
    let texte = packet.read_string();
    (!texte.is_empty()).then_some(texte)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_demandes_ont_les_octets_du_serveur() {
        let p = build_read_item(0xFF, 23);
        assert_eq!((p.opcode, p.data.as_slice()), (0x0AD, &[0xFF, 23][..]));
        let p = build_page_text_query(7, 0x0102);
        assert_eq!(p.opcode, 0x05A);
        assert_eq!(p.data, [7, 0, 0, 0, 2, 1, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn une_page_porte_la_suivante() {
        let mut d = 5u32.to_le_bytes().to_vec();
        d.extend_from_slice(b"Il etait une fois\0");
        d.extend_from_slice(&6u32.to_le_bytes());
        let mut p = Packet::with_data(opcodes::SMSG_PAGE_TEXT_QUERY_RESPONSE, d);
        assert_eq!(
            parse_page_text_response(&mut p),
            Some(PageDeTexte { page_id: 5, texte: "Il etait une fois".into(), page_suivante: 6 })
        );
    }

    #[test]
    fn une_page_zero_ou_tronquee_est_rejetee() {
        let mut p = Packet::with_data(opcodes::SMSG_PAGE_TEXT_QUERY_RESPONSE, 0u32.to_le_bytes().to_vec());
        assert_eq!(parse_page_text_response(&mut p), None);
        let mut p = Packet::with_data(opcodes::SMSG_PAGE_TEXT_QUERY_RESPONSE, vec![1, 0]);
        assert_eq!(parse_page_text_response(&mut p), None);
    }

    #[test]
    fn une_page_sans_suivante_n_en_invente_pas() {
        let mut d = 9u32.to_le_bytes().to_vec();
        d.extend_from_slice(b"fin\0");
        let mut p = Packet::with_data(opcodes::SMSG_PAGE_TEXT_QUERY_RESPONSE, d);
        assert_eq!(parse_page_text_response(&mut p).unwrap().page_suivante, 0);
    }

    #[test]
    fn le_corps_d_une_lettre() {
        let mut d = vec![0u8];
        d.extend_from_slice(&0x55u64.to_le_bytes());
        d.extend_from_slice(b"Cher ami,\0");
        let mut p = Packet::with_data(opcodes::SMSG_ITEM_TEXT_QUERY_RESPONSE, d);
        assert_eq!(parse_item_text_response(&mut p).as_deref(), Some("Cher ami,"));
        let mut p = Packet::with_data(opcodes::SMSG_ITEM_TEXT_QUERY_RESPONSE, vec![1]);
        assert_eq!(parse_item_text_response(&mut p), None);
    }

    #[test]
    fn la_lecture_rend_le_guid_de_l_objet() {
        let mut p = Packet::with_data(opcodes::SMSG_READ_ITEM_OK, 0x1234u64.to_le_bytes().to_vec());
        assert_eq!(parse_read_item(&mut p), 0x1234);
        let mut p = Packet::with_data(opcodes::SMSG_READ_ITEM_FAILED, vec![]);
        assert_eq!(parse_read_item(&mut p), 0);
    }
}
