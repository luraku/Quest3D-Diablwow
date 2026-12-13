//! TSK-236 -- Système d'Auras, Buffs & Débuffs (WotLK 3.3.5a)

use crate::packet::Packet;

#[derive(Debug, Clone, PartialEq)]
pub struct AuraInfo {
    pub slot: u8,
    pub spell_id: u32,
    pub flags: u8,
    pub level: u8,
    pub stacks: u8,
    pub duration_ms: u32,
    pub remaining_ms: u32,
    pub is_debuff: bool,
    /// Qui a pose l'aura (l'unite elle-meme quand le serveur l'omet).
    pub caster_guid: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuraUpdate {
    pub target_guid: u64,
    pub aura: Option<AuraInfo>,
    pub slot: u8,
}

/// Drapeaux d'aura 3.3.5a (`AuraFlags` d'AzerothCore, WoWee
/// `AuraUpdateParser`).
const AFLAG_LANCEUR_EST_LA_CIBLE: u8 = 0x08;
const AFLAG_DUREE: u8 = 0x20;
const AFLAG_MONTANTS: u8 = 0x40;
const AFLAG_NEGATIF: u8 = 0x80;

/// `SMSG_AURA_UPDATE` (une case) et `SMSG_AURA_UPDATE_ALL` (toutes les
/// cases d'une unite) : meme corps, repete. Le lanceur n'est ecrit que s'il
/// n'est pas l'unite elle-meme ; les montants d'effet suivent la duree.
pub fn parse_aura_updates(packet: &Packet, toutes: bool) -> Option<(u64, Vec<AuraUpdate>)> {
    let mut cursor = packet.clone();
    let target_guid = cursor.read_packed_guid();
    let mut mises_a_jour = Vec::new();
    while cursor.has_remaining(5) && (toutes || mises_a_jour.is_empty()) {
        let slot = cursor.read_u8();
        let spell_id = cursor.read_u32();
        if spell_id == 0 {
            mises_a_jour.push(AuraUpdate { target_guid, aura: None, slot });
            continue;
        }
        if !cursor.has_remaining(3) {
            break;
        }
        let flags = cursor.read_u8();
        let level = cursor.read_u8();
        let stacks = cursor.read_u8();
        let caster_guid = if flags & AFLAG_LANCEUR_EST_LA_CIBLE != 0 {
            target_guid
        } else if cursor.has_remaining(1) {
            cursor.read_packed_guid()
        } else {
            0
        };
        let (duration_ms, remaining_ms) = if flags & AFLAG_DUREE != 0 && cursor.has_remaining(8) {
            (cursor.read_u32(), cursor.read_u32())
        } else {
            (0, 0)
        };
        if flags & AFLAG_MONTANTS != 0 {
            for i in 0..3 {
                if flags & (1 << i) != 0 && cursor.has_remaining(4) {
                    cursor.read_u32();
                }
            }
        }
        mises_a_jour.push(AuraUpdate {
            target_guid,
            slot,
            aura: Some(AuraInfo {
                slot,
                spell_id,
                flags,
                level,
                stacks: stacks.max(1),
                duration_ms,
                remaining_ms,
                is_debuff: flags & AFLAG_NEGATIF != 0,
                caster_guid,
            }),
        });
    }
    (!mises_a_jour.is_empty() || toutes).then_some((target_guid, mises_a_jour))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::opcodes;

    /// Deux cases : une aura du joueur sur lui-meme (duree), un debuff d'un
    /// autre lanceur (GUID ecrit, montant d'effet).
    #[test]
    fn toutes_les_cases_d_une_unite_se_lisent() {
        let mut p = Packet::new(opcodes::SMSG_AURA_UPDATE_ALL);
        p.write_packed_guid(0x12);
        p.write_u8(0);
        p.write_u32(1459);
        p.write_u8(AFLAG_LANCEUR_EST_LA_CIBLE | AFLAG_DUREE | 0x10 | 0x01);
        p.write_u8(20);
        p.write_u8(0);
        p.write_u32(1_800_000);
        p.write_u32(1_700_000);
        p.write_u8(3);
        p.write_u32(589);
        p.write_u8(AFLAG_NEGATIF | AFLAG_MONTANTS | 0x01);
        p.write_u8(10);
        p.write_u8(2);
        p.write_packed_guid(0xF130_0000_0000_0042);
        p.write_u32(12);
        let (guid, m) = parse_aura_updates(&Packet::with_data(p.opcode, p.data), true).unwrap();
        assert_eq!(guid, 0x12);
        assert_eq!(m.len(), 2);
        let a = m[0].aura.as_ref().unwrap();
        assert_eq!((a.spell_id, a.is_debuff, a.caster_guid, a.remaining_ms), (1459, false, 0x12, 1_700_000));
        let b = m[1].aura.as_ref().unwrap();
        assert_eq!((b.spell_id, b.is_debuff, b.caster_guid, b.stacks), (589, true, 0xF130_0000_0000_0042, 2));
    }
}
