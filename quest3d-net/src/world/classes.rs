//! TSK-952 -- mecaniques de classe et de rencontre (3.3.5a) : points de combo, runes du chevalier
//! de la mort, listes de menace, cadres de rencontre (`Boss1TargetFrame`). Formats d'AzerothCore
//! (`Unit.cpp`, `Player.cpp`, `InstanceScript.cpp`) ; la menace suit `ThreatManager` de
//! TrinityCore 3.3.5 (GUID packes, menace x100).

use crate::packet::Packet;
use crate::world::opcodes;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EvenementDeClasse {
    /// `SMSG_UPDATE_COMBO_POINTS` : cible packee, points (0 : plus de cible).
    PointsDeCombo { cible: u64, points: u8 },
    /// `SMSG_CONVERT_RUNE` : rune `index` devenue `genre` (0 sang, 1 impie, 2 givre, 3 mort).
    RuneConvertie { index: u8, genre: u8 },
    /// `SMSG_RESYNC_RUNES` : (genre, temps ecoule 0..255) par rune.
    Runes(Vec<(u8, u8)>),
    /// `SMSG_ADD_RUNE_POWER` : masque des runes de nouveau pretes.
    RunesPretes(u32),
    /// `SMSG_THREAT_UPDATE` / `SMSG_HIGHEST_THREAT_UPDATE` : la liste de menace de `unite`.
    Menace { unite: u64, plus_haute: Option<u64>, liste: Vec<(u64, u32)> },
    MenaceEffacee(u64),
    MenaceRetiree { unite: u64, victime: u64 },
    /// `SMSG_UPDATE_INSTANCE_ENCOUNTER_UNIT` : `genre` 0 engage, 1 desengage, 2 priorite,
    /// 3 minuteur, 4 objectif actif, 5 objectif mis a jour, 6 objectif retire, 7 rafraichir.
    Rencontre { genre: u32, unite: Option<u64>, p1: u8, p2: u8 },
}

pub const OPCODES_CLASSES: &[u16] = &[
    opcodes::SMSG_UPDATE_COMBO_POINTS,
    opcodes::SMSG_CONVERT_RUNE,
    opcodes::SMSG_RESYNC_RUNES,
    opcodes::SMSG_ADD_RUNE_POWER,
    opcodes::SMSG_HIGHEST_THREAT_UPDATE,
    opcodes::SMSG_THREAT_UPDATE,
    opcodes::SMSG_THREAT_REMOVE,
    opcodes::SMSG_THREAT_CLEAR,
    opcodes::SMSG_UPDATE_INSTANCE_ENCOUNTER_UNIT,
];

fn packe(p: &mut Packet) -> Option<u64> {
    p.has_full_packed_guid().then(|| p.read_packed_guid())
}

fn liste_de_menace(p: &mut Packet) -> Vec<(u64, u32)> {
    let n = if p.has_remaining(4) { p.read_u32() as usize } else { 0 };
    let mut liste = Vec::with_capacity(n.min(64));
    for _ in 0..n {
        let Some(g) = packe(p) else { break };
        if !p.has_remaining(4) {
            break;
        }
        liste.push((g, p.read_u32()));
    }
    liste
}

pub fn parse_classe(opcode: u16, mut p: Packet) -> Option<EvenementDeClasse> {
    use EvenementDeClasse as E;
    match opcode {
        opcodes::SMSG_UPDATE_COMBO_POINTS => {
            let cible = packe(&mut p)?;
            p.has_remaining(1).then(|| E::PointsDeCombo { cible, points: p.read_u8() })
        }
        opcodes::SMSG_CONVERT_RUNE => p.has_remaining(2).then(|| E::RuneConvertie { index: p.read_u8(), genre: p.read_u8() }),
        opcodes::SMSG_RESYNC_RUNES => {
            if !p.has_remaining(4) {
                return None;
            }
            let n = p.read_u32() as usize;
            let mut runes = Vec::with_capacity(n.min(6));
            for _ in 0..n.min(6) {
                if !p.has_remaining(2) {
                    break;
                }
                runes.push((p.read_u8(), p.read_u8()));
            }
            Some(E::Runes(runes))
        }
        opcodes::SMSG_ADD_RUNE_POWER => p.has_remaining(4).then(|| E::RunesPretes(p.read_u32())),
        opcodes::SMSG_THREAT_UPDATE => {
            let unite = packe(&mut p)?;
            let liste = liste_de_menace(&mut p);
            Some(E::Menace { unite, plus_haute: None, liste })
        }
        opcodes::SMSG_HIGHEST_THREAT_UPDATE => {
            let unite = packe(&mut p)?;
            let plus_haute = packe(&mut p)?;
            let liste = liste_de_menace(&mut p);
            Some(E::Menace { unite, plus_haute: Some(plus_haute), liste })
        }
        opcodes::SMSG_THREAT_CLEAR => Some(E::MenaceEffacee(packe(&mut p)?)),
        opcodes::SMSG_THREAT_REMOVE => {
            let unite = packe(&mut p)?;
            Some(E::MenaceRetiree { unite, victime: packe(&mut p)? })
        }
        opcodes::SMSG_UPDATE_INSTANCE_ENCOUNTER_UNIT => {
            if !p.has_remaining(4) {
                return None;
            }
            let genre = p.read_u32();
            let (mut unite, mut p1, mut p2) = (None, 0, 0);
            match genre {
                0..=2 => {
                    unite = packe(&mut p);
                    if p.has_remaining(1) {
                        p1 = p.read_u8();
                    }
                }
                3 | 4 | 6 => {
                    if p.has_remaining(1) {
                        p1 = p.read_u8();
                    }
                }
                5
                    if p.has_remaining(2) => {
                        p1 = p.read_u8();
                        p2 = p.read_u8();
                    }
                _ => {}
            }
            Some(E::Rencontre { genre, unite, p1, p2 })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combo_runes_menace_et_rencontre() {
        let mut p = Packet::new(opcodes::SMSG_UPDATE_COMBO_POINTS);
        p.write_packed_guid(0x42);
        p.write_u8(3);
        assert_eq!(parse_classe(opcodes::SMSG_UPDATE_COMBO_POINTS, p), Some(EvenementDeClasse::PointsDeCombo { cible: 0x42, points: 3 }));
        let mut p = Packet::new(opcodes::SMSG_RESYNC_RUNES);
        p.write_u32(2);
        p.write_u8(0);
        p.write_u8(255);
        p.write_u8(2);
        p.write_u8(100);
        assert_eq!(parse_classe(opcodes::SMSG_RESYNC_RUNES, p), Some(EvenementDeClasse::Runes(vec![(0, 255), (2, 100)])));
        let mut p = Packet::new(opcodes::SMSG_HIGHEST_THREAT_UPDATE);
        p.write_packed_guid(0x10);
        p.write_packed_guid(0x7);
        p.write_u32(2);
        p.write_packed_guid(0x7);
        p.write_u32(15000);
        p.write_packed_guid(0x8);
        p.write_u32(9000);
        assert_eq!(
            parse_classe(opcodes::SMSG_HIGHEST_THREAT_UPDATE, p),
            Some(EvenementDeClasse::Menace { unite: 0x10, plus_haute: Some(0x7), liste: vec![(0x7, 15000), (0x8, 9000)] })
        );
        let mut p = Packet::new(opcodes::SMSG_UPDATE_INSTANCE_ENCOUNTER_UNIT);
        p.write_u32(0);
        p.write_packed_guid(0x10);
        p.write_u8(1);
        assert_eq!(parse_classe(opcodes::SMSG_UPDATE_INSTANCE_ENCOUNTER_UNIT, p), Some(EvenementDeClasse::Rencontre { genre: 0, unite: Some(0x10), p1: 1, p2: 0 }));
    }
}
