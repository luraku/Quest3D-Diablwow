//! TSK-807 -- l'ecurie du chasseur (`MSG_LIST_STABLED_PETS` 0x26F et ordres associes).
//!
//! Format AzerothCore `WorldSession::SendStablePet` : GUID du maitre, nombre de familiers u8,
//! emplacements achetes u8, puis par familier numero u32, creature u32, niveau u32, nom, drapeau u8
//! (1 actif, 2 en ecurie). Le familier actif vient en premier.

use crate::packet::Packet;
use crate::world::opcodes;

pub const RESULTAT_ARGENT: u8 = 0x01;
pub const RESULTAT_ECHEC: u8 = 0x06;
pub const RESULTAT_MIS_EN_ECURIE: u8 = 0x08;
pub const RESULTAT_RAPPELE: u8 = 0x09;
pub const RESULTAT_EMPLACEMENT_ACHETE: u8 = 0x0A;

/// Prix des emplacements 1 a 4, en cuivre (`StableSlotPrices.dbc` du serveur).
pub const PRIX_DES_EMPLACEMENTS: [u32; 4] = [500, 50_000, 500_000, 1_500_000];

#[derive(Debug, Clone, PartialEq)]
pub struct FamilierEnEcurie {
    pub numero: u32,
    pub creature: u32,
    pub niveau: u32,
    pub nom: String,
    pub actif: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ListeEcurie {
    pub maitre: u64,
    pub emplacements: u8,
    pub familiers: Vec<FamilierEnEcurie>,
}

pub fn parse_liste(mut p: Packet) -> Option<ListeEcurie> {
    if !p.has_remaining(10) {
        return None;
    }
    let maitre = p.read_u64();
    let nombre = p.read_u8();
    let emplacements = p.read_u8();
    let mut familiers = Vec::new();
    for _ in 0..nombre {
        if !p.has_remaining(13) {
            break;
        }
        let numero = p.read_u32();
        let creature = p.read_u32();
        let niveau = p.read_u32();
        let nom = p.read_string();
        let drapeau = p.read_u8();
        familiers.push(FamilierEnEcurie { numero, creature, niveau, nom, actif: drapeau == 1 });
    }
    Some(ListeEcurie { maitre, emplacements, familiers })
}

pub fn parse_resultat(mut p: Packet) -> Option<u8> {
    p.has_remaining(1).then(|| p.read_u8())
}

pub fn build_liste(maitre: u64) -> Packet {
    let mut p = Packet::new(opcodes::MSG_LIST_STABLED_PETS);
    p.write_u64(maitre);
    p
}
pub fn build_mettre_en_ecurie(maitre: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_STABLE_PET);
    p.write_u64(maitre);
    p
}
pub fn build_rappeler(maitre: u64, numero: u32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_UNSTABLE_PET);
    p.write_u64(maitre);
    p.write_u32(numero);
    p
}
pub fn build_echanger(maitre: u64, numero: u32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_STABLE_SWAP_PET);
    p.write_u64(maitre);
    p.write_u32(numero);
    p
}
pub fn build_acheter_emplacement(maitre: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_BUY_STABLE_SLOT);
    p.write_u64(maitre);
    p
}
pub fn build_abandonner(familier: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_PET_ABANDON);
    p.write_u64(familier);
    p
}
pub fn build_renommer(familier: u64, nom: &str) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_PET_RENAME);
    p.write_u64(familier);
    p.write_string(nom);
    p.write_u8(0); // pas de nom declinaison
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_liste_lit_le_familier_actif_et_ceux_en_ecurie() {
        let mut d = Vec::new();
        d.extend_from_slice(&0xF130_0000_0099u64.to_le_bytes());
        d.extend_from_slice(&[2, 3]);
        for (n, c, l, nom, f) in [(7u32, 17u32, 12u32, "Grrr", 1u8), (9, 299, 5, "Pic", 2)] {
            d.extend_from_slice(&n.to_le_bytes());
            d.extend_from_slice(&c.to_le_bytes());
            d.extend_from_slice(&l.to_le_bytes());
            d.extend_from_slice(nom.as_bytes());
            d.push(0);
            d.push(f);
        }
        let l = parse_liste(Packet::with_data(opcodes::MSG_LIST_STABLED_PETS, d)).unwrap();
        assert_eq!(l.emplacements, 3);
        assert_eq!(l.familiers.len(), 2);
        assert!(l.familiers[0].actif && !l.familiers[1].actif);
        assert_eq!(l.familiers[1].nom, "Pic");
        assert_eq!(l.familiers[1].numero, 9);
    }

    #[test]
    fn les_ordres_portent_le_maitre_et_le_numero() {
        let p = build_rappeler(0x42, 9);
        assert_eq!(p.opcode, opcodes::CMSG_UNSTABLE_PET);
        assert_eq!(p.data.len(), 12);
        assert_eq!(build_mettre_en_ecurie(1).data.len(), 8);
    }
}
