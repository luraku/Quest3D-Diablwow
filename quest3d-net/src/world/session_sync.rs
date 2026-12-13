// TSK-762 -- messages de session que le serveur AzerothCore attend d'un client en jeu :
// synchronisation de temps et ping.
//
// `Packet::read_*` rend zéro en fin de tampon : chaque décodeur garde la longueur et
// renvoie `None` sur un paquet tronqué.

use crate::packet::Packet;

use super::opcodes;

/// `WorldSession::SendTimeSync` (`WorldSession.cpp:1447`) : un compteur u32.
pub fn parse_time_sync_req(packet: &mut Packet) -> Option<u32> {
    if !packet.has_remaining(4) {
        return None;
    }
    Some(packet.read_u32())
}

/// `WorldSession::HandleTimeSyncResp` (`MovementHandler.cpp:907`) : le compteur reçu,
/// puis l'horloge du client en millisecondes. Un compteur inconnu est ignoré par AC.
pub fn build_time_sync_resp(counter: u32, client_ms: u32) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_TIME_SYNC_RESP);
    packet.write_u32(counter);
    packet.write_u32(client_ms);
    packet
}

/// `WorldSocket::HandlePing` (`WorldSocket.cpp:734`) : compteur puis dernière latence mesurée (ms).
pub fn build_ping(counter: u32, latency_ms: u32) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_PING);
    packet.write_u32(counter);
    packet.write_u32(latency_ms);
    packet
}

/// `SMSG_PONG` (`WorldSocket.cpp:793`) : le compteur du ping, renvoyé tel quel.
pub fn parse_pong(packet: &mut Packet) -> Option<u32> {
    if !packet.has_remaining(4) {
        return None;
    }
    Some(packet.read_u32())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paquet(opcode: u16, octets: &[u8]) -> Packet {
        let mut p = Packet::new(opcode);
        p.data = octets.to_vec();
        p
    }

    #[test]
    fn tsk762_la_requete_de_temps_ac_donne_son_compteur() {
        let mut p = paquet(opcodes::SMSG_TIME_SYNC_REQ, &7u32.to_le_bytes());
        assert_eq!(parse_time_sync_req(&mut p), Some(7));
    }

    #[test]
    fn tsk762_la_reponse_de_temps_porte_compteur_puis_horloge() {
        let p = build_time_sync_resp(3, 0x0102_0304);
        assert_eq!(p.opcode, opcodes::CMSG_TIME_SYNC_RESP);
        assert_eq!(p.data, [3, 0, 0, 0, 4, 3, 2, 1]);
    }

    #[test]
    fn tsk762_le_ping_porte_compteur_puis_latence() {
        let p = build_ping(9, 45);
        assert_eq!(p.opcode, opcodes::CMSG_PING);
        assert_eq!(p.data, [9, 0, 0, 0, 45, 0, 0, 0]);
    }

    #[test]
    fn tsk762_le_pong_ac_rend_le_compteur_du_ping() {
        let mut p = paquet(opcodes::SMSG_PONG, &9u32.to_le_bytes());
        assert_eq!(parse_pong(&mut p), Some(9));
    }

    #[test]
    fn tsk762_les_paquets_de_session_tronques_ne_donnent_rien() {
        assert_eq!(parse_time_sync_req(&mut paquet(opcodes::SMSG_TIME_SYNC_REQ, &[1, 0, 0])), None);
        assert_eq!(parse_pong(&mut paquet(opcodes::SMSG_PONG, &[])), None);
    }
}
