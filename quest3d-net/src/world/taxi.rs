// TSK-662 -- Maître de vol et trajets aériens (Taxi WotLK 3.3.5a build 12340).
// Opcodes et formats de paquets alignés sur WoWee (MovementHandler / world_packets_economy.cpp)
// et AzerothCore (Opcodes.h).

use crate::packet::Packet;
use super::opcodes;

/// Taille du masque de noeuds de vol pour WotLK 3.3.5a (12 uint32 = 384 noeuds max).
pub const WOTLK_TAXI_MASK_SIZE: usize = 12;

/// Données du paquet `SMSG_SHOWTAXINODES` (`0x1A9`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShowTaxiNodesData {
    pub window_info: u32,
    pub npc_guid: u64,
    pub nearest_node: u32,
    pub node_mask: [u32; WOTLK_TAXI_MASK_SIZE],
}

impl ShowTaxiNodesData {
    /// Indique si un noeud donné (1-based nodeId) est découvert/connu par le joueur.
    pub fn is_node_known(&self, node_id: u32) -> bool {
        if node_id == 0 {
            return false;
        }
        let index = ((node_id - 1) / 32) as usize;
        let bit = (node_id - 1) % 32;
        if index < WOTLK_TAXI_MASK_SIZE {
            (self.node_mask[index] & (1 << bit)) != 0
        } else {
            false
        }
    }
}

/// Construit `CMSG_TAXINODE_STATUS_QUERY` (`0x1AA`) : demande le statut d'un PNJ maître de vol.
pub fn build_taxinode_status_query(npc_guid: u64) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_TAXINODE_STATUS_QUERY);
    packet.write_u64(npc_guid);
    packet
}

/// Parse `SMSG_SHOWTAXINODES` (`0x1A9`) envoyé par le serveur pour ouvrir la carte de vol.
/// Format WotLK 3.3.5a :
/// - u32 window_info
/// - u64 npc_guid
/// - u32 nearest_node
/// - [u32] node_mask (jusqu'à 12 uint32)
pub fn parse_show_taxinodes(mut packet: Packet) -> Option<ShowTaxiNodesData> {
    if !packet.has_remaining(4 + 8 + 4 + 4) {
        return None;
    }

    let window_info = packet.read_u32();
    let npc_guid = packet.read_u64();
    let nearest_node = packet.read_u32();

    let mut node_mask = [0u32; WOTLK_TAXI_MASK_SIZE];
    let remaining_bytes = packet.remaining();
    let mask_count = (remaining_bytes / 4).min(WOTLK_TAXI_MASK_SIZE);

    for m in node_mask.iter_mut().take(mask_count) {
        *m = packet.read_u32();
    }

    Some(ShowTaxiNodesData {
        window_info,
        npc_guid,
        nearest_node,
        node_mask,
    })
}

/// Construit `CMSG_ACTIVATETAXI` (`0x1AD`) : vol direct à une étape.
pub fn build_activate_taxi(npc_guid: u64, source_node: u32, dest_node: u32) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_ACTIVATETAXI);
    packet.write_u64(npc_guid);
    packet.write_u32(source_node);
    packet.write_u32(dest_node);
    packet
}

/// Construit `CMSG_ACTIVATETAXIEXPRESS` (`0x312`) : vol multi-étapes (WotLK).
/// Wire format :
/// - u64 npc_guid
/// - u32 node_count
/// - loop: u32 node_id
pub fn build_activate_taxi_express(npc_guid: u64, path_nodes: &[u32]) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_ACTIVATETAXIEXPRESS);
    packet.write_u64(npc_guid);
    packet.write_u32(path_nodes.len() as u32);
    for &node_id in path_nodes {
        packet.write_u32(node_id);
    }
    packet
}

/// Parse `SMSG_ACTIVATETAXIREPLY` (`0x1AE`) : réponse du serveur après demande de vol.
/// 0 = OK, sinon code d'erreur (ex. pas assez d'argent, pas le niveau, etc.)
pub fn parse_activate_taxi_reply(mut packet: Packet) -> Option<u32> {
    if packet.has_remaining(4) {
        Some(packet.read_u32())
    } else if packet.has_remaining(1) {
        Some(packet.read_u8() as u32)
    } else {
        None
    }
}

/// Parse `SMSG_TAXINODE_STATUS` (`0x1AB`) : statut du maître de vol.
pub fn parse_taxinode_status(mut packet: Packet) -> Option<(u64, u8)> {
    if !packet.has_remaining(8 + 1) {
        return None;
    }
    let guid = packet.read_u64();
    let status = packet.read_u8();
    Some((guid, status))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_taxinode_status_query_roundtrip() {
        let p = build_taxinode_status_query(0x123456789ABCDEF0);
        assert_eq!(p.opcode, opcodes::CMSG_TAXINODE_STATUS_QUERY);
        let mut p = p;
        assert_eq!(p.read_u64(), 0x123456789ABCDEF0);
    }

    #[test]
    fn test_show_taxinodes_parser() {
        let mut p = Packet::new(opcodes::SMSG_SHOWTAXINODES);
        p.write_u32(1); // window_info
        p.write_u64(0x42); // npc_guid
        p.write_u32(23); // nearest_node
        p.write_u32(0b00000101); // mask 0 (noeuds 1 et 3 connus)
        p.write_u32(0b00000010); // mask 1 (noeud 32 + 2 = 34 connu)

        let parsed = parse_show_taxinodes(p).expect("parse ShowTaxiNodes");
        assert_eq!(parsed.window_info, 1);
        assert_eq!(parsed.npc_guid, 0x42);
        assert_eq!(parsed.nearest_node, 23);
        assert!(parsed.is_node_known(1));
        assert!(!parsed.is_node_known(2));
        assert!(parsed.is_node_known(3));
        assert!(parsed.is_node_known(34));
        assert!(!parsed.is_node_known(33));
    }

    #[test]
    fn test_activate_taxi_builder() {
        let mut p = build_activate_taxi(0x999, 5, 12);
        assert_eq!(p.opcode, opcodes::CMSG_ACTIVATETAXI);
        assert_eq!(p.read_u64(), 0x999);
        assert_eq!(p.read_u32(), 5);
        assert_eq!(p.read_u32(), 12);
    }

    #[test]
    fn test_activate_taxi_express_builder() {
        let mut p = build_activate_taxi_express(0x888, &[1, 4, 9]);
        assert_eq!(p.opcode, opcodes::CMSG_ACTIVATETAXIEXPRESS);
        assert_eq!(p.read_u64(), 0x888);
        assert_eq!(p.read_u32(), 3);
        assert_eq!(p.read_u32(), 1);
        assert_eq!(p.read_u32(), 4);
        assert_eq!(p.read_u32(), 9);
    }

    #[test]
    fn test_activate_taxi_reply_parser() {
        let mut p = Packet::new(opcodes::SMSG_ACTIVATETAXIREPLY);
        p.write_u32(0);
        assert_eq!(parse_activate_taxi_reply(p), Some(0));

        let mut p2 = Packet::new(opcodes::SMSG_ACTIVATETAXIREPLY);
        p2.write_u8(1);
        assert_eq!(parse_activate_taxi_reply(p2), Some(1));
    }
}
