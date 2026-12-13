//! TSK-811 : modificateurs de sort envoyés par le serveur au joueur (talents, auras).
//!
//! `SMSG_SET_FLAT_SPELL_MODIFIER` (`0x266`) et `SMSG_SET_PCT_SPELL_MODIFIER` (`0x267`),
//! format relu dans AzerothCore (`Player.cpp:10003`, `Player::AddSpellMod`) : une suite de
//! triplets `u8 bit`, `u8 opération`, `i32 valeur`, où `bit` est l'indice (0 à 95) dans le
//! masque de famille de sorts (`SpellFamilyFlags`) et `valeur` le **total cumulé** pour ce bit.
//! WoWee (`spell_handler.cpp:4103`) lit le même triplet mais écarte tout `bit` > 5, ce qui
//! perd presque tous les modificateurs d'AzerothCore : ici le bit est gardé en entier.

use crate::packet::Packet;

/// Opération « coût » (`SPELLMOD_COST`, AC `SpellDefines.h:90`).
pub const SPELLMOD_COST: u8 = 14;

/// Un modificateur de sort pour un bit de famille.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpellModifier {
    /// `true` pour `SET_FLAT`, `false` pour `SET_PCT`.
    pub flat: bool,
    /// Indice du bit dans le masque de famille de sorts (0 à 95).
    pub bit: u8,
    /// Opération (`SpellModOp`) : 14 = coût, 10 = temps d'incantation, 11 = recharge…
    pub op: u8,
    /// Total cumulé pour ce bit et cette opération (0 retire le modificateur).
    pub value: i32,
}

/// Octets d'un triplet.
const TAILLE: usize = 6;

/// Au-delà, le paquet est tenu pour illisible : 96 bits × quelques opérations tiennent
/// largement dans cette borne, un paquet plus long est corrompu.
const MAX_TRIPLETS: usize = 96 * 8;

/// Décode un paquet entier. Un reste de moins de 6 octets, un bit hors de 0..96 ou une
/// opération hors de la table rejettent le **paquet** : mieux vaut aucun modificateur
/// qu'un coût faux.
pub fn parse_spell_modifiers(packet: &mut Packet, flat: bool) -> Option<Vec<SpellModifier>> {
    let mut mods = Vec::new();
    while packet.has_remaining(TAILLE) {
        if mods.len() >= MAX_TRIPLETS {
            return None;
        }
        let bit = packet.read_u8();
        let op = packet.read_u8();
        let value = packet.read_u32() as i32;
        if bit >= 96 || op > 40 {
            return None;
        }
        mods.push(SpellModifier { flat, bit, op, value });
    }
    // Un reliquat de 1 à 5 octets n'est pas un triplet : paquet tronqué.
    if packet.has_remaining(1) {
        return None;
    }
    if mods.is_empty() {
        return None;
    }
    Some(mods)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::opcodes;

    /// Fixture bâtie comme `Player::AddSpellMod` : bit, opération, valeur.
    fn paquet(triplets: &[(u8, u8, i32)], opcode: u16) -> Packet {
        let mut p = Packet::new(opcode);
        for &(bit, op, valeur) in triplets {
            p.write_u8(bit);
            p.write_u8(op);
            p.write_u32(valeur as u32);
        }
        Packet::with_data(opcode, p.data)
    }

    #[test]
    fn tsk811_un_triplet_ac_est_lu_champ_par_champ() {
        // Réduction de coût de 10 % (pourcentage, valeur négative) sur le bit 17.
        let mut p = paquet(&[(17, SPELLMOD_COST, -10)], opcodes::SMSG_SET_PCT_SPELL_MODIFIER);
        let mods = parse_spell_modifiers(&mut p, false).expect("doit être lu");
        assert_eq!(mods, vec![SpellModifier { flat: false, bit: 17, op: SPELLMOD_COST, value: -10 }]);
    }

    #[test]
    fn tsk811_plusieurs_bits_et_un_bit_haut_sont_gardes() {
        // Le bit 70 est au-delà de la borne 5 de WoWee : AzerothCore l'envoie bel et bien.
        let mut p = paquet(&[(0, 14, 5), (70, 14, -25), (95, 11, 1000)], opcodes::SMSG_SET_FLAT_SPELL_MODIFIER);
        let mods = parse_spell_modifiers(&mut p, true).unwrap();
        assert_eq!(mods.len(), 3);
        assert_eq!((mods[1].bit, mods[1].value), (70, -25));
        assert!(mods.iter().all(|m| m.flat));
    }

    #[test]
    fn tsk811_une_valeur_zero_est_conservee_car_elle_retire_le_modificateur() {
        let mut p = paquet(&[(3, 14, 0)], opcodes::SMSG_SET_FLAT_SPELL_MODIFIER);
        assert_eq!(parse_spell_modifiers(&mut p, true).unwrap()[0].value, 0);
    }

    #[test]
    fn tsk811_paquet_tronque_ou_hors_bornes_est_rejete() {
        let complet = paquet(&[(17, 14, -10), (18, 14, -10)], opcodes::SMSG_SET_PCT_SPELL_MODIFIER);
        for coupe in 0..complet.data.len() {
            if coupe % TAILLE == 0 && coupe > 0 {
                continue; // coupe pile entre deux triplets : un paquet plus court mais valide
            }
            let mut p = Packet::with_data(0, complet.data[..coupe].to_vec());
            assert!(parse_spell_modifiers(&mut p, false).is_none(), "coupé à {coupe} octets");
        }
        let mut hors_bit = paquet(&[(96, 14, 1)], opcodes::SMSG_SET_FLAT_SPELL_MODIFIER);
        assert!(parse_spell_modifiers(&mut hors_bit, true).is_none());
        let mut vide = Packet::with_data(0, Vec::new());
        assert!(parse_spell_modifiers(&mut vide, true).is_none());
    }
}
