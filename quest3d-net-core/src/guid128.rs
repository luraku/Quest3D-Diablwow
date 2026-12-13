//! TSK-1003 -- le GUID de 128 bits du protocole moderne (`ObjectGuid` de TrinityCore `cata_classic`) :
//! deux mots de 64 bits. Le mot haut porte le genre (`HighGuid`, bits 58 a 63), le royaume (42 a 57),
//! la carte (29 a 41), l'entree (6 a 28) et un sous-type (0 a 5) ; le mot bas porte le compteur
//! (40 bits), sauf pour un transport dont le compteur est dans le mot haut (bits 38 a 57).
//!
//! Empaquetage (`operator<<`) : un masque de 16 bits (un bit par octet non nul des seize octets, le
//! mot bas d'abord) puis les octets non nuls ; a la lecture, un masque sans le bit 15 (octet du genre)
//! vaut un GUID vide.

use crate::bits::{EcrivainDeBits, LecteurDeBits};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Guid128 {
    pub bas: u64,
    pub haut: u64,
}

impl Guid128 {
    pub const VIDE: Guid128 = Guid128 { bas: 0, haut: 0 };

    pub const fn new(bas: u64, haut: u64) -> Self {
        Self { bas, haut }
    }

    /// Un GUID ordinaire : genre, royaume, carte, entree, compteur (sous-type 0).
    pub fn creer(genre: u8, royaume: u32, carte: u32, entree: u32, compteur: u64) -> Self {
        let haut = (u64::from(genre & 0x3F) << 58)
            | (u64::from(royaume & 0xFFFF) << 42)
            | (u64::from(carte & 0x1FFF) << 29)
            | (u64::from(entree & 0x7F_FFFF) << 6);
        Self { bas: compteur & 0xFF_FFFF_FFFF, haut }
    }

    /// Un GUID global (joueur, compte, groupe...) : genre, royaume, compteur.
    pub fn global(genre: u8, royaume: u32, compteur: u64) -> Self {
        Self::creer(genre, royaume, 0, 0, compteur)
    }

    pub fn est_vide(&self) -> bool {
        self.bas == 0 && self.haut == 0
    }

    /// `HighGuid` (voir `genre_de_guid`).
    /// TSK-1403 (deplace de `quest3d-pont-cata`, meme disposition en Cata et Retail). GUID 128 bits (`ObjectGuid.h:310-324` : `HighGuid` bits 58-63, entree bits 6-28 du mot haut, compteur 40 bits
    /// du mot bas) -> GUID 64 bits WotLK (3.3.5a, `HighGuid` sur les 16 bits hauts : `0xF130` creature, `0xF140` familier,
    /// `0xF150` vehicule, `0xF110` objet de jeu, `0xF120` transport, `0xF100` objet dynamique, `0xF101` cadavre,
    /// `0x4000` objet ; joueur : compteur seul). Creature, objet de jeu, etc. : `HighGuid | entree << 24 | compteur`
    /// (24 bits, la perte des bits 24-39 du compteur est le seul ecart).
    pub fn vers_wotlk(&self) -> u64 {
        use crate::genre_de_guid as hg;
        let (entree, compteur) = (u64::from(self.entree()), self.compteur());
        let avec_entree = |haut: u64| haut << 48 | (entree & 0xFF_FFFF) << 24 | (compteur & 0xFF_FFFF);
        match self.genre() {
            hg::CREATURE => avec_entree(0xF130),
            hg::PET => avec_entree(0xF140),
            hg::VEHICLE => avec_entree(0xF150),
            hg::GAME_OBJECT => avec_entree(0xF110),
            hg::TRANSPORT => avec_entree(0xF120),
            hg::DYNAMIC_OBJECT => 0xF100 << 48 | (compteur & 0xFF_FFFF),
            hg::CORPSE => 0xF101 << 48 | (compteur & 0xFF_FFFF),
            hg::ITEM => 0x4000 << 48 | compteur,
            _ => compteur,
        }
    }

    pub fn genre(&self) -> u8 {
        ((self.haut >> 58) & 0x3F) as u8
    }

    pub fn royaume(&self) -> u32 {
        ((self.haut >> 42) & 0xFFFF) as u32
    }

    pub fn carte(&self) -> u32 {
        ((self.haut >> 29) & 0x1FFF) as u32
    }

    pub fn entree(&self) -> u32 {
        ((self.haut >> 6) & 0x7F_FFFF) as u32
    }

    pub fn sous_type(&self) -> u8 {
        (self.haut & 0x3F) as u8
    }

    pub fn compteur(&self) -> u64 {
        if self.genre() == crate::genre_de_guid::TRANSPORT {
            (self.haut >> 38) & 0xF_FFFF
        } else {
            self.bas & 0xFF_FFFF_FFFF
        }
    }

    pub fn est_joueur(&self) -> bool {
        !self.est_vide() && self.genre() == crate::genre_de_guid::PLAYER
    }

    pub fn est_creature(&self) -> bool {
        matches!(self.genre(), crate::genre_de_guid::CREATURE | crate::genre_de_guid::PET | crate::genre_de_guid::VEHICLE)
    }

    pub fn est_objet_du_monde(&self) -> bool {
        matches!(self.genre(), crate::genre_de_guid::GAME_OBJECT | crate::genre_de_guid::TRANSPORT)
    }

    /// Les seize octets, mot bas puis mot haut, en petit-boutien.
    pub fn octets(&self) -> [u8; 16] {
        let mut o = [0u8; 16];
        o[..8].copy_from_slice(&self.bas.to_le_bytes());
        o[8..].copy_from_slice(&self.haut.to_le_bytes());
        o
    }

    /// `operator<<` : masque de 16 bits puis les octets non nuls.
    pub fn ecrire(&self, e: &mut EcrivainDeBits) {
        let octets = self.octets();
        let mut masque = 0u16;
        let mut corps = Vec::with_capacity(16);
        for (i, o) in octets.iter().enumerate() {
            if *o != 0 {
                masque |= 1 << i;
                corps.push(*o);
            }
        }
        e.ecrire_u16(masque);
        e.ecrire_tranche(&corps);
    }

    /// `operator>>` : un masque sans l'octet du genre donne un GUID vide (les octets sont consommes).
    pub fn lire(l: &mut LecteurDeBits<'_>) -> Guid128 {
        let masque = l.lire_u16();
        let corps = l.lire_tranche(masque.count_ones() as usize);
        if masque & 0x8000 == 0 {
            return Guid128::VIDE;
        }
        let mut octets = [0u8; 16];
        let mut j = 0;
        for (i, o) in octets.iter_mut().enumerate() {
            if (masque >> i) & 1 != 0 {
                *o = corps.get(j).copied().unwrap_or(0);
                j += 1;
            }
        }
        Guid128 { bas: u64::from_le_bytes(octets[..8].try_into().unwrap()), haut: u64::from_le_bytes(octets[8..].try_into().unwrap()) }
    }
}

impl std::fmt::Display for Guid128 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.est_vide() {
            return write!(f, "Vide");
        }
        write!(f, "{}-{}-{}-{}-{}", crate::genre_de_guid::nom(self.genre()), self.royaume(), self.carte(), self.entree(), self.compteur())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::genre_de_guid as g;

    #[test]
    fn les_champs_se_lisent_et_le_guid_s_empaquete() {
        let guid = Guid128::creer(g::CREATURE, 1, 0, 1234, 5678);
        assert_eq!((guid.genre(), guid.royaume(), guid.carte(), guid.entree(), guid.compteur()), (g::CREATURE, 1, 0, 1234, 5678));
        assert!(guid.est_creature() && !guid.est_joueur());
        let mut e = EcrivainDeBits::new();
        guid.ecrire(&mut e);
        let octets = e.terminer();
        // Octets non nuls : bas = 5678 (deux octets), haut = entree et royaume et genre.
        let masque = u16::from_le_bytes([octets[0], octets[1]]);
        assert_eq!(masque.count_ones() as usize, octets.len() - 2);
        assert!(masque & 0x8000 != 0, "l'octet du genre est toujours present");
        let mut l = LecteurDeBits::new(&octets);
        assert_eq!(Guid128::lire(&mut l), guid);
        assert_eq!(format!("{guid}"), "Creature-1-0-1234-5678");

        let joueur = Guid128::global(g::PLAYER, 1, 42);
        assert!(joueur.est_joueur());
        let mut e = EcrivainDeBits::new();
        Guid128::VIDE.ecrire(&mut e);
        assert_eq!(e.terminer(), vec![0, 0]);
        let mut l = LecteurDeBits::new(&[0x03, 0x00, 1, 2]);
        assert_eq!(Guid128::lire(&mut l), Guid128::VIDE, "sans octet de genre : vide, octets consommes");
        assert_eq!(l.reste(), 0);
    }
}
