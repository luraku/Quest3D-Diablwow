//! TSK-951 -- suivi de quete (3.3.5a) : progression, fin, echec, journal plein, retrait force,
//! statuts de plusieurs donneurs, points d'interet, objets recus, achat refuse. Formats
//! d'AzerothCore (`QuestPackets.cpp`, `PlayerQuest.cpp`, `PlayerStorage.cpp`) ; le point
//! d'interet suit TrinityCore 3.3.5 (`HandleQuestPOIQuery`).

use crate::packet::Packet;
use crate::world::opcodes;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoiDeQuete {
    pub quete: u32,
    /// -1 : point de rendu (quete terminee), sinon l'indice de l'objectif.
    pub objectif: i32,
    pub carte: u32,
    /// `WorldMapArea` de la zone.
    pub zone: u32,
    /// Points monde (x, y) entiers.
    pub points: Vec<(i32, i32)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EvenementDeQuete {
    /// `SMSG_QUESTUPDATE_ADD_KILL` : `entree` de creature (ou d'objet, bit haut) tuee ou utilisee.
    Progres { quete: u32, entree: u32, actuel: u32, requis: u32, guid: u64 },
    ProgresJcJ { quete: u32, actuel: u32, requis: u32 },
    Terminee(u32),
    /// `SMSG_QUESTGIVER_QUEST_FAILED` (`raison` : `INVALIDREASON_*`) ou `SMSG_QUESTUPDATE_FAILED` (raison 0).
    Echouee { quete: u32, raison: u32 },
    MinuteurEchu(u32),
    JournalPlein,
    Retiree(u32),
    /// `SMSG_QUESTGIVER_STATUS_MULTIPLE`.
    Statuts(Vec<(u64, u8)>),
    PointsDInteret(Vec<PoiDeQuete>),
    /// `SMSG_ITEM_PUSH_RESULT` : `provenance` 0 butin, 1 PNJ ; `fabrique` ; `nombre` recu, `total` porte.
    /// `sac` (255 : sac a dos) et `case` : ou l'objet est range (TSK-1255 : depot au coffre de guilde).
    ObjetRecu { joueur: u64, provenance: u32, fabrique: bool, afficher: bool, sac: u8, case: u32, objet: u32, nombre: u32, total: u32 },
    /// `SMSG_BUY_FAILED` : `erreur` (`BUY_ERR_*` : 2 pas assez d'argent, 8 sacs pleins).
    AchatRefuse { vendeur: u64, objet: u32, erreur: u8 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OrdreDeQuete {
    /// `CMSG_QUESTGIVER_STATUS_MULTIPLE_QUERY` : le serveur renvoie le statut de tous les donneurs visibles.
    StatutsMultiples,
    /// `CMSG_QUEST_POI_QUERY` pour ces quetes du journal.
    PointsDInteret(Vec<u32>),
}

pub const OPCODES_SUIVI_DE_QUETE: &[u16] = &[
    opcodes::SMSG_QUESTUPDATE_ADD_KILL,
    opcodes::SMSG_QUESTUPDATE_ADD_ITEM,
    opcodes::SMSG_QUESTUPDATE_COMPLETE,
    opcodes::SMSG_QUESTUPDATE_FAILED,
    opcodes::SMSG_QUESTUPDATE_FAILEDTIMER,
    opcodes::SMSG_QUESTLOG_FULL,
    opcodes::SMSG_QUEST_FORCE_REMOVE,
    opcodes::SMSG_QUESTGIVER_QUEST_FAILED,
    opcodes::SMSG_QUESTUPDATE_ADD_PVP_KILL,
    opcodes::SMSG_QUESTGIVER_STATUS_MULTIPLE,
    opcodes::SMSG_QUEST_POI_QUERY_RESPONSE,
    opcodes::SMSG_ITEM_PUSH_RESULT,
    opcodes::SMSG_BUY_FAILED,
];

pub fn parse_suivi_de_quete(opcode: u16, mut p: Packet) -> Option<EvenementDeQuete> {
    use EvenementDeQuete as E;
    let u32_a = |p: &mut Packet| p.has_remaining(4).then(|| p.read_u32());
    match opcode {
        opcodes::SMSG_QUESTUPDATE_ADD_KILL => {
            if !p.has_remaining(24) {
                return None;
            }
            Some(E::Progres { quete: p.read_u32(), entree: p.read_u32(), actuel: p.read_u32(), requis: p.read_u32(), guid: p.read_u64() })
        }
        opcodes::SMSG_QUESTUPDATE_ADD_PVP_KILL => {
            if !p.has_remaining(12) {
                return None;
            }
            Some(E::ProgresJcJ { quete: p.read_u32(), actuel: p.read_u32(), requis: p.read_u32() })
        }
        // AzerothCore envoie ce paquet vide : la progression d'objet arrive par les champs du journal.
        opcodes::SMSG_QUESTUPDATE_ADD_ITEM => None,
        opcodes::SMSG_QUESTUPDATE_COMPLETE => Some(E::Terminee(u32_a(&mut p)?)),
        opcodes::SMSG_QUESTUPDATE_FAILED => Some(E::Echouee { quete: u32_a(&mut p)?, raison: 0 }),
        opcodes::SMSG_QUESTGIVER_QUEST_FAILED => {
            let quete = u32_a(&mut p)?;
            Some(E::Echouee { quete, raison: u32_a(&mut p).unwrap_or(0) })
        }
        opcodes::SMSG_QUESTUPDATE_FAILEDTIMER => Some(E::MinuteurEchu(u32_a(&mut p)?)),
        opcodes::SMSG_QUESTLOG_FULL => Some(E::JournalPlein),
        opcodes::SMSG_QUEST_FORCE_REMOVE => Some(E::Retiree(u32_a(&mut p)?)),
        opcodes::SMSG_QUESTGIVER_STATUS_MULTIPLE => {
            let n = u32_a(&mut p)? as usize;
            let mut statuts = Vec::with_capacity(n.min(1024));
            for _ in 0..n {
                if !p.has_remaining(9) {
                    break;
                }
                statuts.push((p.read_u64(), p.read_u8()));
            }
            Some(E::Statuts(statuts))
        }
        opcodes::SMSG_QUEST_POI_QUERY_RESPONSE => {
            let n = u32_a(&mut p)? as usize;
            let mut pois = Vec::new();
            for _ in 0..n {
                if !p.has_remaining(8) {
                    break;
                }
                let quete = p.read_u32();
                let nb = p.read_u32() as usize;
                for _ in 0..nb {
                    if !p.has_remaining(32) {
                        return Some(E::PointsDInteret(pois));
                    }
                    let _id = p.read_u32();
                    let objectif = p.read_u32() as i32;
                    let carte = p.read_u32();
                    let zone = p.read_u32();
                    let _etage = p.read_u32();
                    let _ = (p.read_u32(), p.read_u32());
                    let np = p.read_u32() as usize;
                    let mut points = Vec::with_capacity(np.min(256));
                    for _ in 0..np {
                        if !p.has_remaining(8) {
                            break;
                        }
                        points.push((p.read_u32() as i32, p.read_u32() as i32));
                    }
                    pois.push(PoiDeQuete { quete, objectif, carte, zone, points });
                }
            }
            Some(E::PointsDInteret(pois))
        }
        opcodes::SMSG_ITEM_PUSH_RESULT => {
            if !p.has_remaining(45) {
                return None;
            }
            let joueur = p.read_u64();
            let provenance = p.read_u32();
            let fabrique = p.read_u32() != 0;
            let afficher = p.read_u32() != 0;
            let sac = p.read_u8();
            let case = p.read_u32();
            let objet = p.read_u32();
            let _suffixe = p.read_u32();
            let _aleatoire = p.read_u32();
            let nombre = p.read_u32();
            let total = p.read_u32();
            Some(E::ObjetRecu { joueur, provenance, fabrique, afficher, sac, case, objet, nombre, total })
        }
        opcodes::SMSG_BUY_FAILED => {
            if !p.has_remaining(13) {
                return None;
            }
            Some(E::AchatRefuse { vendeur: p.read_u64(), objet: p.read_u32(), erreur: p.read_u8() })
        }
        _ => None,
    }
}

pub fn construire_ordre_de_quete(ordre: &OrdreDeQuete) -> Packet {
    match ordre {
        OrdreDeQuete::StatutsMultiples => Packet::new(opcodes::CMSG_QUESTGIVER_STATUS_MULTIPLE_QUERY),
        OrdreDeQuete::PointsDInteret(quetes) => {
            let mut p = Packet::new(opcodes::CMSG_QUEST_POI_QUERY);
            p.write_u32(quetes.len() as u32);
            for q in quetes {
                p.write_u32(*q);
            }
            p
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progression_objets_et_points_d_interet() {
        let mut p = Packet::new(opcodes::SMSG_QUESTUPDATE_ADD_KILL);
        for v in [176u32, 299, 3, 10] {
            p.write_u32(v);
        }
        p.write_u64(0xF13);
        assert_eq!(parse_suivi_de_quete(opcodes::SMSG_QUESTUPDATE_ADD_KILL, p), Some(EvenementDeQuete::Progres { quete: 176, entree: 299, actuel: 3, requis: 10, guid: 0xF13 }));
        let mut p = Packet::new(opcodes::SMSG_ITEM_PUSH_RESULT);
        p.write_u64(7);
        for v in [0u32, 0, 1] {
            p.write_u32(v);
        }
        p.write_u8(0);
        for v in [0xFFFF_FFFFu32, 2589, 0, 0, 2, 5] {
            p.write_u32(v);
        }
        assert_eq!(
            parse_suivi_de_quete(opcodes::SMSG_ITEM_PUSH_RESULT, p),
            Some(EvenementDeQuete::ObjetRecu { joueur: 7, provenance: 0, fabrique: false, afficher: true, sac: 0, case: 0xFFFF_FFFF, objet: 2589, nombre: 2, total: 5 })
        );
        let mut p = Packet::new(opcodes::SMSG_QUEST_POI_QUERY_RESPONSE);
        p.write_u32(1);
        p.write_u32(176);
        p.write_u32(1);
        for v in [0u32, 0xFFFF_FFFF, 0, 12, 0, 0, 0, 2] {
            p.write_u32(v);
        }
        for v in [-8900i32, -120, -8850, -100] {
            p.write_u32(v as u32);
        }
        assert_eq!(
            parse_suivi_de_quete(opcodes::SMSG_QUEST_POI_QUERY_RESPONSE, p),
            Some(EvenementDeQuete::PointsDInteret(vec![PoiDeQuete { quete: 176, objectif: -1, carte: 0, zone: 12, points: vec![(-8900, -120), (-8850, -100)] }]))
        );
        let p = construire_ordre_de_quete(&OrdreDeQuete::PointsDInteret(vec![176, 177]));
        assert_eq!(p.opcode, opcodes::CMSG_QUEST_POI_QUERY);
        assert_eq!(p.data.len(), 12);
    }
}
