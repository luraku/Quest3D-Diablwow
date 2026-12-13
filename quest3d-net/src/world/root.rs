// TSK-762 C06 -- immobilisation imposée au joueur (`SMSG_FORCE_MOVE_ROOT` / `_UNROOT`) et accusés.
//
// Format AC (`Unit::SetRooted`, `Unit.cpp:15387`) : GUID packé + compteur u32. Accusé
// (`HandleMoveRootAck`, `MovementHandler.cpp:978`) : GUID packé, compteur, `MovementInfo`.
// AC rediffuse le corps de l'accusé aux autres joueurs (`MSG_MOVE_ROOT` / `MSG_MOVE_UNROOT`) :
// l'accusé de root annonce donc `MOVEMENTFLAG_ROOT`, celui d'unroot non.

use crate::packet::Packet;

use super::movement::{write_movement_info_avec_flags, MovementInfo};
use super::opcodes;

pub const MOVEMENTFLAG_ROOT: u32 = 0x0000_0800;

/// `Some(true)` pour un root, `Some(false)` pour un unroot, `None` hors de ces deux opcodes.
pub fn est_un_root(opcode: u16) -> Option<bool> {
    match opcode {
        opcodes::SMSG_FORCE_MOVE_ROOT => Some(true),
        opcodes::SMSG_FORCE_MOVE_UNROOT => Some(false),
        _ => None,
    }
}

/// `(guid, compteur)` ; `None` si le paquet est tronqué.
pub fn parse_force_root(packet: &mut Packet) -> Option<(u64, u32)> {
    if !packet.has_remaining(1) {
        return None;
    }
    let guid = packet.read_packed_guid();
    if !packet.has_remaining(4) {
        return None;
    }
    Some((guid, packet.read_u32()))
}

pub fn build_accuse_de_root(enracine: bool, guid: u64, compteur: u32, info: MovementInfo) -> Packet {
    let mut packet = Packet::new(if enracine {
        opcodes::CMSG_FORCE_MOVE_ROOT_ACK
    } else {
        opcodes::CMSG_FORCE_MOVE_UNROOT_ACK
    });
    packet.write_packed_guid(guid);
    packet.write_u32(compteur);
    write_movement_info_avec_flags(&mut packet, info, if enracine { MOVEMENTFLAG_ROOT } else { 0 });
    packet
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paquet(octets: &[u8]) -> Packet {
        let mut p = Packet::new(opcodes::SMSG_FORCE_MOVE_ROOT);
        p.data = octets.to_vec();
        p
    }

    #[test]
    fn tsk762_le_root_ac_donne_guid_et_compteur() {
        let mut o = vec![0b0000_0011, 0x34, 0x12];
        o.extend(6u32.to_le_bytes());
        assert_eq!(parse_force_root(&mut paquet(&o)), Some((0x1234, 6)));
        for coupe in 0..o.len() {
            assert_eq!(parse_force_root(&mut paquet(&o[..coupe])), None, "coupe à {coupe}");
        }
    }

    #[test]
    fn tsk762_les_opcodes_root_et_unroot_se_distinguent() {
        assert_eq!(est_un_root(opcodes::SMSG_FORCE_MOVE_ROOT), Some(true));
        assert_eq!(est_un_root(opcodes::SMSG_FORCE_MOVE_UNROOT), Some(false));
        assert_eq!(est_un_root(opcodes::SMSG_FORCE_RUN_SPEED_CHANGE), None);
    }

    #[test]
    fn tsk762_l_accuse_de_root_annonce_le_flag_root_et_celui_d_unroot_non() {
        let info = MovementInfo { time_ms: 1, x: 1.0, y: 2.0, z: 3.0, orientation: 0.5, transport: None, ..Default::default() };
        let root = build_accuse_de_root(true, 0x1234, 6, info);
        let libre = build_accuse_de_root(false, 0x1234, 6, info);
        assert_eq!(root.opcode, opcodes::CMSG_FORCE_MOVE_ROOT_ACK);
        assert_eq!(libre.opcode, opcodes::CMSG_FORCE_MOVE_UNROOT_ACK);
        // guid packé (3) + compteur (4) puis flags u32
        assert_eq!(&root.data[7..11], &MOVEMENTFLAG_ROOT.to_le_bytes());
        assert_eq!(&libre.data[7..11], &0u32.to_le_bytes());
        assert_eq!(&root.data[3..7], &6u32.to_le_bytes());
        assert_eq!(root.data.len(), libre.data.len());
    }
}
