//! TSK-663 -- Protocole et paquets de l'inspection de joueur (`Blizzard_InspectUI` WotLK 3.3.5a build 12340).
//!
//! Aligné sur AzerothCore (`MiscHandler.cpp`, `ArenaTeamHandler.cpp`, `Player.cpp`).

use crate::packet::Packet;
use super::opcodes;

/// Statistiques d'honneur reçues pour un joueur inspecté (`MSG_INSPECT_HONOR_STATS` 0x2D6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InspectHonorStats {
    pub guid: u64,
    pub honor_points: u8,
    pub kills_today: u32,
    pub today_honor: u32,
    pub yesterday_honor: u32,
    pub lifetime_kills: u32,
}

/// Données d'une équipe d'arène inspectée (`MSG_INSPECT_ARENA_TEAMS` 0x377).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InspectArenaTeamStats {
    pub player_guid: u64,
    pub slot: u8, // 0..2
    pub team_id: u32,
    pub rating: u32,
    pub season_games: u32,
    pub season_wins: u32,
    pub member_season_games: u32,
    pub personal_rating: u32,
}

/// Construit `CMSG_INSPECT` (0x114) avec le GUID cible.
pub fn build_inspect(target_guid: u64) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_INSPECT);
    packet.write_u64(target_guid);
    packet
}

/// Construit `MSG_INSPECT_HONOR_STATS` (0x2D6) client-to-server avec le GUID cible.
pub fn build_inspect_honor_stats(target_guid: u64) -> Packet {
    let mut packet = Packet::new(opcodes::MSG_INSPECT_HONOR_STATS);
    packet.write_u64(target_guid);
    packet
}

/// Construit `MSG_INSPECT_ARENA_TEAMS` (0x377) client-to-server avec le GUID cible.
pub fn build_inspect_arena_teams(target_guid: u64) -> Packet {
    let mut packet = Packet::new(opcodes::MSG_INSPECT_ARENA_TEAMS);
    packet.write_u64(target_guid);
    packet
}

/// Construit `CMSG_QUERY_INSPECT_ACHIEVEMENTS` (0x46B) client-to-server avec le GUID cible en packed GUID.
pub fn build_query_inspect_achievements(target_guid: u64) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_QUERY_INSPECT_ACHIEVEMENTS);
    packet.write_packed_guid(target_guid);
    packet
}

/// Parse le paquet `MSG_INSPECT_HONOR_STATS` (0x2D6) envoyé par AzerothCore.
///
/// Format AC:
/// - guid: u64
/// - honor_points: u8
/// - kills_today: u32
/// - today_honor: u32
/// - yesterday_honor: u32
/// - lifetime_kills: u32
pub fn parse_inspect_honor_stats(packet: &Packet) -> Option<InspectHonorStats> {
    let mut cursor = packet.clone();
    if !cursor.has_remaining(8 + 1 + 4 * 4) {
        return None;
    }
    let guid = cursor.read_u64();
    let honor_points = cursor.read_u8();
    let kills_today = cursor.read_u32();
    let today_honor = cursor.read_u32();
    let yesterday_honor = cursor.read_u32();
    let lifetime_kills = cursor.read_u32();

    Some(InspectHonorStats {
        guid,
        honor_points,
        kills_today,
        today_honor,
        yesterday_honor,
        lifetime_kills,
    })
}

/// Parse le paquet `MSG_INSPECT_ARENA_TEAMS` (0x377) envoyé par AzerothCore.
///
/// Format AC:
/// - player_guid: u64
/// - slot: u8
/// - team_id: u32
/// - rating: u32
/// - season_games: u32
/// - season_wins: u32
/// - member_season_games: u32
/// - personal_rating: u32
pub fn parse_inspect_arena_teams(packet: &Packet) -> Option<InspectArenaTeamStats> {
    let mut cursor = packet.clone();
    if !cursor.has_remaining(8 + 1 + 4 * 6) {
        return None;
    }
    let player_guid = cursor.read_u64();
    let slot = cursor.read_u8();
    let team_id = cursor.read_u32();
    let rating = cursor.read_u32();
    let season_games = cursor.read_u32();
    let season_wins = cursor.read_u32();
    let member_season_games = cursor.read_u32();
    let personal_rating = cursor.read_u32();

    Some(InspectArenaTeamStats {
        player_guid,
        slot,
        team_id,
        rating,
        season_games,
        season_wins,
        member_season_games,
        personal_rating,
    })
}

/// TSK-996 -- `SMSG_INSPECT_TALENT` (0x3F4) : la fiche de la cible inspectee
/// (`Player::BuildPlayerTalentsInfoData` puis `BuildEnchantmentsInfoData`, AzerothCore) : GUID packe,
/// points libres, nombre de specialisations, specialisation active, par specialisation ses talents
/// `(id, rang)` et ses glyphes ; puis le masque des emplacements equipes et, pour chacun, l'entree de
/// l'objet, ses enchantements (masque + `u16` par bit), un `u16`, le createur (GUID packe) et un `u32`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InspectTalent {
    pub guid: u64,
    pub points_libres: u32,
    pub specialisation_active: u8,
    /// Par specialisation : `(talent, rang)`.
    pub talents: Vec<Vec<(u32, u8)>>,
    pub glyphes: Vec<Vec<u16>>,
    /// `(emplacement 0..19, entree, enchantements)`.
    pub objets: Vec<(u8, u32, Vec<u16>)>,
}

pub fn parse_inspect_talent(packet: &Packet) -> Option<InspectTalent> {
    let mut p = packet.clone();
    if !p.has_remaining(2) {
        return None;
    }
    let guid = p.read_packed_guid();
    if !p.has_remaining(4 + 1 + 1) {
        return None;
    }
    let points_libres = p.read_u32();
    let specialisations = p.read_u8() as usize;
    let specialisation_active = p.read_u8();
    let mut talents = Vec::with_capacity(specialisations.min(2));
    let mut glyphes = Vec::with_capacity(specialisations.min(2));
    for _ in 0..specialisations.min(2) {
        if !p.has_remaining(1) {
            break;
        }
        let n = p.read_u8() as usize;
        let mut liste = Vec::with_capacity(n.min(80));
        for _ in 0..n {
            if !p.has_remaining(5) {
                break;
            }
            liste.push((p.read_u32(), p.read_u8()));
        }
        talents.push(liste);
        if !p.has_remaining(1) {
            glyphes.push(Vec::new());
            break;
        }
        let g = p.read_u8() as usize;
        let mut liste = Vec::with_capacity(g.min(6));
        for _ in 0..g {
            if !p.has_remaining(2) {
                break;
            }
            liste.push(p.read_u16());
        }
        glyphes.push(liste);
    }
    let mut objets = Vec::new();
    if p.has_remaining(4) {
        let masque = p.read_u32();
        for emplacement in 0..19u8 {
            if masque & (1 << emplacement) == 0 {
                continue;
            }
            if !p.has_remaining(4 + 2) {
                break;
            }
            let entree = p.read_u32();
            let masque_d_enchantements = p.read_u16();
            let mut enchantements = Vec::new();
            for bit in 0..16 {
                if masque_d_enchantements & (1 << bit) != 0 {
                    if !p.has_remaining(2) {
                        break;
                    }
                    enchantements.push(p.read_u16());
                }
            }
            if p.has_remaining(2) {
                let _ = p.read_u16();
            }
            if p.has_remaining(1) {
                let _createur = p.read_packed_guid();
            }
            if p.has_remaining(4) {
                let _ = p.read_u32();
            }
            objets.push((emplacement, entree, enchantements));
        }
    }
    Some(InspectTalent { guid, points_libres, specialisation_active, talents, glyphes, objets })
}

/// `SMSG_INSPECT_TALENT` (serveur local et tests).
pub fn build_inspect_talent(fiche: &InspectTalent) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_INSPECT_TALENT);
    p.write_packed_guid(fiche.guid);
    p.write_u32(fiche.points_libres);
    p.write_u8(fiche.talents.len() as u8);
    p.write_u8(fiche.specialisation_active);
    for (i, liste) in fiche.talents.iter().enumerate() {
        p.write_u8(liste.len() as u8);
        for (id, rang) in liste {
            p.write_u32(*id);
            p.write_u8(*rang);
        }
        let g = fiche.glyphes.get(i).cloned().unwrap_or_default();
        p.write_u8(g.len() as u8);
        for glyphe in g {
            p.write_u16(glyphe);
        }
    }
    let masque = fiche.objets.iter().fold(0u32, |m, (e, ..)| m | (1 << *e));
    p.write_u32(masque);
    for (_, entree, enchantements) in &fiche.objets {
        p.write_u32(*entree);
        let masque_d_enchantements = (0..enchantements.len()).fold(0u16, |m, b| m | (1 << b));
        p.write_u16(masque_d_enchantements);
        for e in enchantements {
            p.write_u16(*e);
        }
        p.write_u16(0);
        p.write_packed_guid(0);
        p.write_u32(0);
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tsk996_la_fiche_d_inspection_se_lit() {
        let fiche = InspectTalent {
            guid: 0x42,
            points_libres: 3,
            specialisation_active: 0,
            talents: vec![vec![(1234, 2), (1240, 5)], vec![]],
            glyphes: vec![vec![40, 41], vec![]],
            objets: vec![(0, 2092, vec![2504]), (15, 25, vec![])],
        };
        assert_eq!(parse_inspect_talent(&build_inspect_talent(&fiche)), Some(fiche));
        assert!(parse_inspect_talent(&Packet::with_data(opcodes::SMSG_INSPECT_TALENT, vec![0])).is_none());
    }

    #[test]
    fn test_build_inspect() {
        let p = build_inspect(0x12345678_9ABCDEF0);
        assert_eq!(p.opcode, opcodes::CMSG_INSPECT);
        assert_eq!(p.data.len(), 8);
        assert_eq!(u64::from_le_bytes(p.data[0..8].try_into().unwrap()), 0x12345678_9ABCDEF0);
    }

    #[test]
    fn test_build_inspect_honor_stats() {
        let p = build_inspect_honor_stats(0xAABBCCDDEEFF0011);
        assert_eq!(p.opcode, opcodes::MSG_INSPECT_HONOR_STATS);
        assert_eq!(p.data.len(), 8);
        assert_eq!(u64::from_le_bytes(p.data[0..8].try_into().unwrap()), 0xAABBCCDDEEFF0011);
    }

    #[test]
    fn test_build_inspect_arena_teams() {
        let p = build_inspect_arena_teams(0x42);
        assert_eq!(p.opcode, opcodes::MSG_INSPECT_ARENA_TEAMS);
        assert_eq!(p.data.len(), 8);
        assert_eq!(u64::from_le_bytes(p.data[0..8].try_into().unwrap()), 0x42);
    }

    #[test]
    fn test_parse_inspect_honor_stats() {
        let mut p = Packet::new(opcodes::MSG_INSPECT_HONOR_STATS);
        p.write_u64(0x100);
        p.write_u8(75); // honor points
        p.write_u32(12); // kills today
        p.write_u32(1500); // today honor
        p.write_u32(2300); // yesterday honor
        p.write_u32(45000); // lifetime kills

        let stats = parse_inspect_honor_stats(&p).expect("parse honor stats");
        assert_eq!(stats.guid, 0x100);
        assert_eq!(stats.honor_points, 75);
        assert_eq!(stats.kills_today, 12);
        assert_eq!(stats.today_honor, 1500);
        assert_eq!(stats.yesterday_honor, 2300);
        assert_eq!(stats.lifetime_kills, 45000);
    }

    #[test]
    fn test_parse_inspect_arena_teams() {
        let mut p = Packet::new(opcodes::MSG_INSPECT_ARENA_TEAMS);
        p.write_u64(0x200);
        p.write_u8(0); // slot 0 (2v2)
        p.write_u32(101); // team id
        p.write_u32(1850); // rating
        p.write_u32(120); // season games
        p.write_u32(80); // season wins
        p.write_u32(110); // member games
        p.write_u32(1820); // personal rating

        let stats = parse_inspect_arena_teams(&p).expect("parse arena stats");
        assert_eq!(stats.player_guid, 0x200);
        assert_eq!(stats.slot, 0);
        assert_eq!(stats.team_id, 101);
        assert_eq!(stats.rating, 1850);
        assert_eq!(stats.season_games, 120);
        assert_eq!(stats.season_wins, 80);
        assert_eq!(stats.member_season_games, 110);
        assert_eq!(stats.personal_rating, 1820);
    }
}
