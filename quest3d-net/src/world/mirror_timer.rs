//! TSK-813 : minuteries du serveur affichées au joueur (souffle, fatigue, feu).
//!
//! `SMSG_START_MIRROR_TIMER` (`0x1D9`), `SMSG_PAUSE_MIRROR_TIMER` (`0x1DA`) et
//! `SMSG_STOP_MIRROR_TIMER` (`0x1DB`), format relu dans AzerothCore
//! (`MiscPackets.cpp:101-126`). Le serveur décide seul : il ne démarre pas la minuterie du
//! souffle quand le joueur a l'aura de respiration aquatique (forme aquatique du druide, Potion
//! de respiration aquatique…, `Player::getMaxTimer`, `Player.cpp:839`), et c'est lui qui retire
//! la vie de noyade.

use crate::packet::Packet;

/// Minuteries (AC `Player.h:561`).
pub const TIMER_FATIGUE: u32 = 0;
pub const TIMER_SOUFFLE: u32 = 1;
pub const TIMER_FEU: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MirrorTimerEvent {
    /// Démarrage ou rafraîchissement. Valeurs en millisecondes ; `scale` est le sens et la
    /// vitesse (-1 : décompte à vitesse réelle).
    Start { timer: u32, value: u32, max: u32, scale: i32, paused: bool, spell_id: u32 },
    Pause { timer: u32, paused: bool },
    Stop { timer: u32 },
}

/// Décode un des trois paquets ; un paquet tronqué est rejeté (les `read_*` rendent zéro en fin
/// de tampon : sans garde, une minuterie à zéro passerait pour une noyade).
pub fn parse_mirror_timer(packet: &mut Packet, opcode: u16) -> Option<MirrorTimerEvent> {
    use crate::world::opcodes;
    match opcode {
        opcodes::SMSG_START_MIRROR_TIMER => {
            if !packet.has_remaining(21) {
                return None;
            }
            let timer = packet.read_u32();
            let value = packet.read_u32();
            let max = packet.read_u32();
            let scale = packet.read_u32() as i32;
            let paused = packet.read_u8() != 0;
            let spell_id = packet.read_u32();
            Some(MirrorTimerEvent::Start { timer, value, max, scale, paused, spell_id })
        }
        opcodes::SMSG_PAUSE_MIRROR_TIMER => {
            if !packet.has_remaining(5) {
                return None;
            }
            let timer = packet.read_u32();
            Some(MirrorTimerEvent::Pause { timer, paused: packet.read_u8() != 0 })
        }
        opcodes::SMSG_STOP_MIRROR_TIMER => {
            if !packet.has_remaining(4) {
                return None;
            }
            Some(MirrorTimerEvent::Stop { timer: packet.read_u32() })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::opcodes;

    fn octets(champs: &[&[u8]]) -> Packet {
        Packet::with_data(0, champs.concat())
    }

    #[test]
    fn tsk813_demarrage_du_souffle_lu_champ_par_champ() {
        // 180 s de souffle, 120 s restantes, décompte réel, non en pause, sort 0.
        let mut p = octets(&[
            &1u32.to_le_bytes(), &120_000u32.to_le_bytes(), &180_000u32.to_le_bytes(),
            &(-1i32).to_le_bytes(), &[0], &0u32.to_le_bytes(),
        ]);
        assert_eq!(
            parse_mirror_timer(&mut p, opcodes::SMSG_START_MIRROR_TIMER),
            Some(MirrorTimerEvent::Start {
                timer: TIMER_SOUFFLE, value: 120_000, max: 180_000, scale: -1, paused: false, spell_id: 0,
            })
        );
    }

    #[test]
    fn tsk813_pause_et_arret() {
        let mut p = octets(&[&1u32.to_le_bytes(), &[1]]);
        assert_eq!(
            parse_mirror_timer(&mut p, opcodes::SMSG_PAUSE_MIRROR_TIMER),
            Some(MirrorTimerEvent::Pause { timer: 1, paused: true })
        );
        let mut p = octets(&[&1u32.to_le_bytes()]);
        assert_eq!(parse_mirror_timer(&mut p, opcodes::SMSG_STOP_MIRROR_TIMER), Some(MirrorTimerEvent::Stop { timer: 1 }));
    }

    #[test]
    fn tsk813_paquets_tronques_rejetes_a_tout_octet() {
        let complet: Vec<u8> = [
            1u32.to_le_bytes().to_vec(), 5u32.to_le_bytes().to_vec(), 9u32.to_le_bytes().to_vec(),
            (-1i32).to_le_bytes().to_vec(), vec![0], 0u32.to_le_bytes().to_vec(),
        ].concat();
        for coupe in 0..complet.len() {
            let mut p = Packet::with_data(0, complet[..coupe].to_vec());
            assert!(parse_mirror_timer(&mut p, opcodes::SMSG_START_MIRROR_TIMER).is_none(), "start coupé à {coupe}");
        }
        for coupe in 0..5 {
            let mut p = Packet::with_data(0, vec![0; coupe]);
            assert!(parse_mirror_timer(&mut p, opcodes::SMSG_PAUSE_MIRROR_TIMER).is_none(), "pause coupé à {coupe}");
        }
        assert!(parse_mirror_timer(&mut Packet::with_data(0, vec![0; 3]), opcodes::SMSG_STOP_MIRROR_TIMER).is_none());
    }
}
