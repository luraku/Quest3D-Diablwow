//! TSK-179 -- Paquets de mort et résurrection WotLK

use crate::packet::Packet;
use crate::world::opcodes;

/// CMSG_REPOP_REQUEST (0x15A) -- Demande de libération de l'esprit (Release Spirit).
/// Téléporte le fantôme vers le cimetière le plus proche.
pub fn build_repop_request() -> Packet {
    let mut p = Packet::new(opcodes::CMSG_REPOP_REQUEST);
    p.write_u8(1); // 1 = libération manuelle demandée par le joueur
    p
}

/// CMSG_SPIRIT_HEALER_ACTIVATE (0x21C) -- Demande de résurrection auprès du Gardien des âmes (Spirit Healer).
pub fn build_spirit_healer_activate(npc_guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_SPIRIT_HEALER_ACTIVATE);
    p.write_u64(npc_guid);
    p
}
