//! TSK-657 -- hauts faits : liste complete a la connexion, gain, progression et suppression.
//!
//! Formats d'apres `AchievementMgr.cpp` d'AzerothCore (`BuildAllDataPacket`, `SendAchievementEarned`,
//! `SendCriteriaUpdate`). Le catalogue (noms, points) vient de `Achievement.dbc`, pas du serveur.

use crate::packet::Packet;
use crate::world::calendrier::{decoder_heure, HeureCompacte};
use crate::world::opcodes;

#[derive(Debug, Clone, PartialEq)]
pub struct HautFaitAcquis {
    pub id: u32,
    pub date: HeureCompacte,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Progression {
    pub critere: u32,
    pub compteur: u64,
    pub date: HeureCompacte,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EvenementHautFait {
    /// `SMSG_ALL_ACHIEVEMENT_DATA` : tout ce que le joueur a acquis et sa progression.
    Tout { acquis: Vec<HautFaitAcquis>, progression: Vec<Progression> },
    /// `SMSG_ACHIEVEMENT_EARNED` : `soi` quand le GUID est celui du joueur local (sinon un voisin).
    Gagne { guid: u64, id: u32, date: HeureCompacte },
    /// `SMSG_CRITERIA_UPDATE`.
    Critere(Progression),
    HautFaitSupprime(u32),
    CritereSupprime(u32),
    /// TSK-953 `SMSG_TITLE_EARNED` : titre (`bit_index` de `CharTitles.dbc`) gagne ou perdu.
    Titre { index: u32, gagne: bool },
    /// TSK-953 `SMSG_SERVER_FIRST_ACHIEVEMENT` : `nom` du joueur (ou de la guilde) premier du royaume.
    PremierDuRoyaume { nom: String, guid: u64, id: u32, nom_brut: bool },
    /// TSK-953 `SMSG_RESPOND_INSPECT_ACHIEVEMENTS` : les hauts faits d'un autre joueur.
    Inspection { guid: u64, acquis: Vec<HautFaitAcquis>, progression: Vec<Progression> },
}

/// Le bloc « toutes les donnees » (`BuildAllDataPacket`) : acquis puis progression, listes
/// terminees par -1.
fn lire_toutes_les_donnees(p: &mut Packet) -> Option<(Vec<HautFaitAcquis>, Vec<Progression>)> {
    let mut acquis = Vec::new();
    loop {
        if !p.has_remaining(4) {
            return None;
        }
        let id = p.read_u32();
        if id == u32::MAX {
            break;
        }
        if !p.has_remaining(4) {
            return None;
        }
        acquis.push(HautFaitAcquis { id, date: decoder_heure(p.read_u32()) });
    }
    let mut progression = Vec::new();
    loop {
        if !p.has_remaining(4) {
            return None;
        }
        let critere = p.read_u32();
        if critere == u32::MAX {
            break;
        }
        let compteur = guid_empaquete(p)?;
        let _joueur = guid_empaquete(p)?;
        if !p.has_remaining(4 + 4 + 4 + 4) {
            return None;
        }
        let _echec = p.read_u32();
        let date = decoder_heure(p.read_u32());
        let _ecoule = p.read_u32();
        let _ecoule2 = p.read_u32();
        progression.push(Progression { critere, compteur, date });
    }
    Some((acquis, progression))
}

fn guid_empaquete(p: &mut Packet) -> Option<u64> {
    if !p.has_remaining(1) {
        return None;
    }
    let masque = p.read_u8();
    let mut v = 0u64;
    for i in 0..8 {
        if masque & (1 << i) != 0 {
            if !p.has_remaining(1) {
                return None;
            }
            v |= u64::from(p.read_u8()) << (8 * i);
        }
    }
    Some(v)
}

pub fn parse(opcode: u16, mut p: Packet) -> Option<EvenementHautFait> {
    match opcode {
        opcodes::SMSG_ALL_ACHIEVEMENT_DATA => {
            let (acquis, progression) = lire_toutes_les_donnees(&mut p)?;
            Some(EvenementHautFait::Tout { acquis, progression })
        }
        opcodes::SMSG_RESPOND_INSPECT_ACHIEVEMENTS => {
            let guid = guid_empaquete(&mut p)?;
            let (acquis, progression) = lire_toutes_les_donnees(&mut p)?;
            Some(EvenementHautFait::Inspection { guid, acquis, progression })
        }
        opcodes::SMSG_TITLE_EARNED => {
            if !p.has_remaining(8) {
                return None;
            }
            let index = p.read_u32();
            Some(EvenementHautFait::Titre { index, gagne: p.read_u32() != 0 })
        }
        opcodes::SMSG_SERVER_FIRST_ACHIEVEMENT => {
            let nom = p.read_string();
            if !p.has_remaining(16) {
                return None;
            }
            let guid = p.read_u64();
            let id = p.read_u32();
            Some(EvenementHautFait::PremierDuRoyaume { nom, guid, id, nom_brut: p.read_u32() != 0 })
        }
        opcodes::SMSG_ACHIEVEMENT_EARNED => {
            let guid = guid_empaquete(&mut p)?;
            if !p.has_remaining(4 + 4) {
                return None;
            }
            Some(EvenementHautFait::Gagne { guid, id: p.read_u32(), date: decoder_heure(p.read_u32()) })
        }
        opcodes::SMSG_CRITERIA_UPDATE => {
            if !p.has_remaining(4) {
                return None;
            }
            let critere = p.read_u32();
            let compteur = guid_empaquete(&mut p)?;
            let _joueur = guid_empaquete(&mut p)?;
            if !p.has_remaining(4 + 4) {
                return None;
            }
            let _minute = p.read_u32();
            Some(EvenementHautFait::Critere(Progression { critere, compteur, date: decoder_heure(p.read_u32()) }))
        }
        opcodes::SMSG_ACHIEVEMENT_DELETED => p.has_remaining(4).then(|| EvenementHautFait::HautFaitSupprime(p.read_u32())),
        opcodes::SMSG_CRITERIA_DELETED => p.has_remaining(4).then(|| EvenementHautFait::CritereSupprime(p.read_u32())),
        _ => None,
    }
}

/// TSK-953 : `CMSG_SET_TITLE` (`index` 0 : aucun) et `CMSG_QUERY_INSPECT_ACHIEVEMENTS`.
pub fn construire_choix_de_titre(index: i32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_SET_TITLE);
    p.write_u32(index as u32);
    p
}

pub fn construire_inspection(guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_QUERY_INSPECT_ACHIEVEMENTS);
    p.write_packed_guid(guid);
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-953 : titre gagne, premier du royaume, inspection.
    #[test]
    fn titres_et_premier_du_royaume() {
        let mut p = Packet::new(opcodes::SMSG_TITLE_EARNED);
        p.write_u32(42);
        p.write_u32(1);
        assert_eq!(parse(opcodes::SMSG_TITLE_EARNED, p), Some(EvenementHautFait::Titre { index: 42, gagne: true }));
        let mut p = Packet::new(opcodes::SMSG_SERVER_FIRST_ACHIEVEMENT);
        p.write_string("Alice");
        p.write_u64(7);
        p.write_u32(1234);
        p.write_u32(1);
        assert_eq!(parse(opcodes::SMSG_SERVER_FIRST_ACHIEVEMENT, p), Some(EvenementHautFait::PremierDuRoyaume { nom: "Alice".into(), guid: 7, id: 1234, nom_brut: true }));
        let mut p = Packet::new(opcodes::SMSG_RESPOND_INSPECT_ACHIEVEMENTS);
        p.write_packed_guid(7);
        p.write_u32(6);
        p.write_u32(0);
        p.write_u32(u32::MAX);
        p.write_u32(u32::MAX);
        match parse(opcodes::SMSG_RESPOND_INSPECT_ACHIEVEMENTS, p) {
            Some(EvenementHautFait::Inspection { guid, acquis, progression }) => {
                assert_eq!(guid, 7);
                assert_eq!(acquis.len(), 1);
                assert!(progression.is_empty());
            }
            autre => panic!("{autre:?}"),
        }
        assert_eq!(construire_choix_de_titre(0).data, vec![0, 0, 0, 0]);
        assert_eq!(construire_inspection(7).data, vec![1, 7]);
    }

    fn guid_emp(p: &mut Packet, v: u64) {
        let mut masque = 0u8;
        let mut octets = Vec::new();
        for i in 0..8 {
            let o = ((v >> (8 * i)) & 0xFF) as u8;
            if o != 0 {
                masque |= 1 << i;
                octets.push(o);
            }
        }
        p.write_u8(masque);
        for o in octets {
            p.write_u8(o);
        }
    }

    fn h(a: u32, m: u32, j: u32) -> u32 {
        ((a - 2000) << 24) | ((m - 1) << 20) | ((j - 1) << 14)
    }

    #[test]
    fn la_liste_complete_se_lit_jusqu_aux_sentinelles() {
        let mut p = Packet::new(opcodes::SMSG_ALL_ACHIEVEMENT_DATA);
        p.write_u32(6);
        p.write_u32(h(2026, 3, 2));
        p.write_u32(7);
        p.write_u32(h(2026, 4, 5));
        p.write_u32(u32::MAX);
        p.write_u32(1234);
        guid_emp(&mut p, 80);
        guid_emp(&mut p, 5);
        p.write_u32(0);
        p.write_u32(h(2026, 4, 5));
        p.write_u32(10);
        p.write_u32(10);
        p.write_u32(u32::MAX);
        let Some(EvenementHautFait::Tout { acquis, progression }) = parse(opcodes::SMSG_ALL_ACHIEVEMENT_DATA, p) else { panic!() };
        assert_eq!(acquis.iter().map(|a| a.id).collect::<Vec<_>>(), vec![6, 7]);
        assert_eq!((acquis[1].date.mois, acquis[1].date.jour), (4, 5));
        assert_eq!((progression[0].critere, progression[0].compteur), (1234, 80));
    }

    #[test]
    fn une_liste_sans_sentinelle_est_tronquee_et_rejetee() {
        let mut p = Packet::new(opcodes::SMSG_ALL_ACHIEVEMENT_DATA);
        p.write_u32(6);
        p.write_u32(h(2026, 3, 2));
        assert_eq!(parse(opcodes::SMSG_ALL_ACHIEVEMENT_DATA, p), None);
        let mut q = Packet::new(opcodes::SMSG_ALL_ACHIEVEMENT_DATA);
        q.write_u32(u32::MAX);
        assert_eq!(parse(opcodes::SMSG_ALL_ACHIEVEMENT_DATA, q), None, "pas de seconde sentinelle");
    }

    #[test]
    fn gain_progression_et_suppression() {
        let mut g = Packet::new(opcodes::SMSG_ACHIEVEMENT_EARNED);
        guid_emp(&mut g, 5);
        g.write_u32(6);
        g.write_u32(h(2026, 10, 9));
        g.write_u32(0);
        let Some(EvenementHautFait::Gagne { guid, id, date }) = parse(opcodes::SMSG_ACHIEVEMENT_EARNED, g) else { panic!() };
        assert_eq!((guid, id, date.jour), (5, 6, 9));
        let mut c = Packet::new(opcodes::SMSG_CRITERIA_UPDATE);
        c.write_u32(1234);
        guid_emp(&mut c, 81);
        guid_emp(&mut c, 5);
        c.write_u32(0);
        c.write_u32(h(2026, 10, 9));
        c.write_u32(3);
        c.write_u32(3);
        assert_eq!(parse(opcodes::SMSG_CRITERIA_UPDATE, c).map(|e| matches!(e, EvenementHautFait::Critere(p) if p.compteur == 81)), Some(true));
        let mut d = Packet::new(opcodes::SMSG_ACHIEVEMENT_DELETED);
        d.write_u32(6);
        assert_eq!(parse(opcodes::SMSG_ACHIEVEMENT_DELETED, d), Some(EvenementHautFait::HautFaitSupprime(6)));
        assert_eq!(parse(opcodes::SMSG_CRITERIA_DELETED, Packet::new(opcodes::SMSG_CRITERIA_DELETED)), None);
    }
}
