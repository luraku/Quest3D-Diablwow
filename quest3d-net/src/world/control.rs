// TSK-762 C05 -- `SMSG_CLIENT_CONTROL_UPDATE` : le serveur rend ou retire au joueur le
// contrôle d'une unité (étourdissement, peur, charme, véhicule, cinématique).
//
// Format AC (`Player::SetClientControl`, `Player.cpp:13057`) : GUID packé de l'unité, puis un
// octet 1 (contrôle accordé) ou 0 (retiré). `None` sur un paquet tronqué : `Packet::read_*`
// rend zéro en fin de tampon, ce qui se lirait sinon comme un contrôle retiré.

use crate::packet::Packet;

pub fn parse_client_control_update(packet: &mut Packet) -> Option<(u64, bool)> {
    if !packet.has_remaining(1) {
        return None;
    }
    let guid = packet.read_packed_guid();
    if !packet.has_remaining(1) {
        return None;
    }
    Some((guid, packet.read_u8() != 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paquet(octets: &[u8]) -> Packet {
        let mut p = Packet::new(super::super::opcodes::SMSG_CLIENT_CONTROL_UPDATE);
        p.data = octets.to_vec();
        p
    }

    #[test]
    fn tsk762_le_controle_accorde_ou_retire_est_decode() {
        assert_eq!(parse_client_control_update(&mut paquet(&[0b0000_0011, 0x34, 0x12, 1])), Some((0x1234, true)));
        assert_eq!(parse_client_control_update(&mut paquet(&[0b0000_0011, 0x34, 0x12, 0])), Some((0x1234, false)));
    }

    #[test]
    fn tsk762_un_controle_tronque_n_est_pas_lu_comme_un_retrait() {
        let complet = [0b0000_0011, 0x34, 0x12, 0];
        for coupe in 0..complet.len() {
            assert_eq!(parse_client_control_update(&mut paquet(&complet[..coupe])), None, "coupe à {coupe}");
        }
    }
}
