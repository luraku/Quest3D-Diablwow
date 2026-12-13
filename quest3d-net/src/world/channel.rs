//! TSK-503 -- Canalisation de sort (`MSG_CHANNEL_START`/`MSG_CHANNEL_UPDATE`,
//! WotLK 3.3.5a). Jusqu'ici totalement absent : aucun opcode de canalisation
//! n'était parsé, si bien qu'un sort canalisé (Éclair, Pluie de feu,
//! Blizzard...) n'avait aucune durée réelle connue côté client -- seules des
//! constantes locales arbitraires (`ground_aoe.rs` : 8s pour toute zone au
//! sol) servaient de filet. Payload vérifié dans WoWee
//! (`src/game/spell_handler.cpp::handleChannelStart/handleChannelUpdate`).

use crate::packet::Packet;

/// Début d'une canalisation : `casterGuid` (packed) + `spellId` (u32) +
/// `totalDurationMs` (u32).
#[derive(Debug, Clone, PartialEq)]
pub struct ChannelStart {
    pub caster_guid: u64,
    pub spell_id: u32,
    pub duration_ms: u32,
}

/// Mise à jour de la durée restante d'une canalisation en cours :
/// `casterGuid` (packed) + `remainingMs` (u32). `remaining_ms == 0` signale
/// la fin (naturelle ou interrompue) de la canalisation.
#[derive(Debug, Clone, PartialEq)]
pub struct ChannelUpdate {
    pub caster_guid: u64,
    pub remaining_ms: u32,
}

pub fn parse_channel_start(packet: &Packet) -> Option<ChannelStart> {
    let mut cursor = packet.clone();
    let caster_guid = cursor.read_packed_guid();
    if !cursor.has_remaining(8) {
        return None;
    }
    let spell_id = cursor.read_u32();
    let duration_ms = cursor.read_u32();
    if spell_id == 0 || duration_ms == 0 {
        return None;
    }
    Some(ChannelStart { caster_guid, spell_id, duration_ms })
}

pub fn parse_channel_update(packet: &Packet) -> Option<ChannelUpdate> {
    let mut cursor = packet.clone();
    let caster_guid = cursor.read_packed_guid();
    if !cursor.has_remaining(4) {
        return None;
    }
    let remaining_ms = cursor.read_u32();
    Some(ChannelUpdate { caster_guid, remaining_ms })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet::Packet;

    fn packed_guid_bytes(guid: u64) -> Vec<u8> {
        // Masque à 1 octet (tous les 8 octets présents) -- suffisant pour ces tests,
        // même format que celui produit par le vrai serveur pour un GUID non nul.
        let mut out = vec![0xFFu8];
        out.extend_from_slice(&guid.to_le_bytes());
        out
    }

    #[test]
    fn parses_channel_start() {
        let mut data = packed_guid_bytes(0xDEAD_BEEF);
        data.extend_from_slice(&133u32.to_le_bytes()); // spell_id
        data.extend_from_slice(&8000u32.to_le_bytes()); // duration_ms
        let packet = Packet::with_data(0x139, data);
        let parsed = parse_channel_start(&packet).expect("doit parser");
        assert_eq!(parsed, ChannelStart { caster_guid: 0xDEAD_BEEF, spell_id: 133, duration_ms: 8000 });
    }

    #[test]
    fn rejects_zero_duration_channel_start() {
        let mut data = packed_guid_bytes(1);
        data.extend_from_slice(&133u32.to_le_bytes());
        data.extend_from_slice(&0u32.to_le_bytes());
        let packet = Packet::with_data(0x139, data);
        assert_eq!(parse_channel_start(&packet), None);
    }

    #[test]
    fn parses_channel_update_including_end_of_channel() {
        let mut data = packed_guid_bytes(0xCAFE);
        data.extend_from_slice(&4200u32.to_le_bytes());
        let packet = Packet::with_data(0x13A, data);
        let parsed = parse_channel_update(&packet).expect("doit parser");
        assert_eq!(parsed, ChannelUpdate { caster_guid: 0xCAFE, remaining_ms: 4200 });

        let mut end_data = packed_guid_bytes(0xCAFE);
        end_data.extend_from_slice(&0u32.to_le_bytes());
        let end_packet = Packet::with_data(0x13A, end_data);
        let end = parse_channel_update(&end_packet).expect("doit parser meme a 0");
        assert_eq!(end.remaining_ms, 0);
    }

    #[test]
    fn truncated_channel_packets_are_rejected_without_inventing_data() {
        let packet = Packet::with_data(0x139, packed_guid_bytes(1));
        assert_eq!(parse_channel_start(&packet), None);
        let empty = Packet::with_data(0x13A, Vec::new());
        assert_eq!(parse_channel_update(&empty), None);
    }
}
