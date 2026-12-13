//! TSK-628 -- Reputations du personnage (WotLK 3.3.5a).
//!
//! Le serveur n'envoie jamais de nom de faction : les paquets ne portent que
//! des standings indexes par `ReputationListID`, et c'est `Faction.dbc` qui
//! dit a quelle faction chaque index correspond (cote client, `src/factions.rs`).
//!
//! Formes du fil d'apres AzerothCore (`ReputationMgr::SendInitialReputations`,
//! `ReputationMgr::SendState`, `src/server/game/Reputation/ReputationMgr.cpp`).

use crate::packet::Packet;

/// Le joueur a rencontre cette faction : sans ce drapeau, elle n'apparait pas
/// dans l'onglet, meme avec un standing.
pub const FACTION_FLAG_VISIBLE: u8 = 0x01;
pub const FACTION_FLAG_AT_WAR: u8 = 0x02;
/// Faction technique, jamais montree (les « factions » de creatures).
pub const FACTION_FLAG_HIDDEN: u8 = 0x04;
pub const FACTION_FLAG_INVISIBLE_FORCED: u8 = 0x08;
/// Guerre interdite : la case « en guerre » reste grisee.
pub const FACTION_FLAG_PEACE_FORCED: u8 = 0x10;
pub const FACTION_FLAG_INACTIVE: u8 = 0x20;
pub const FACTION_FLAG_RIVAL: u8 = 0x40;

/// Une entree de la liste de reputation, telle qu'elle arrive du serveur :
/// sa place dans le tableau **est** son `ReputationListID`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FactionStanding {
    pub flags: u8,
    pub standing: i32,
}

/// Un rang de reputation et l'intervalle de valeurs qu'il couvre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReputationStanding {
    /// 1..8, comme les numerote `FACTION_STANDING_LABEL<n>` du FrameXML.
    pub id: u32,
    /// Valeur la plus basse encore a ce rang.
    pub floor: i32,
    /// Valeur la plus haute encore a ce rang.
    pub ceiling: i32,
}

/// Provenance (TSK-1451) : AzerothCore `ReputationMgr` (`ReputationMgr.cpp`) : `Reputation_Bottom` (-42000), puis
/// la largeur de chaque rang, `PointsInRank` = {36000, 3000, 3000, 3000, 6000, 12000, 21000, 1000}. Le dernier rang
/// (Exalte) a donc une largeur de 1000 et s'arrete a `Reputation_Cap` (42999) : la barre d'une faction exaltee
/// se lit sur ces 1000 points.
const PLANCHER_DE_REPUTATION: i32 = -42_000;
const LARGEUR_DES_RANGS: [i32; 8] = [36_000, 3_000, 3_000, 3_000, 6_000, 12_000, 21_000, 1_000];

const fn rangs_de_reputation() -> [ReputationStanding; 8] {
    let mut rangs = [ReputationStanding { id: 0, floor: 0, ceiling: 0 }; 8];
    let mut debut = PLANCHER_DE_REPUTATION;
    let mut i = 0;
    while i < 8 {
        let fin = debut + LARGEUR_DES_RANGS[i];
        rangs[i] = ReputationStanding { id: i as u32 + 1, floor: debut, ceiling: fin - 1 };
        debut = fin;
        i += 1;
    }
    rangs
}

pub const REPUTATION_STANDINGS: [ReputationStanding; 8] = rangs_de_reputation();

/// Le rang dans lequel tombe une valeur brute ; sous le plancher, c'est le premier rang, au-dessus du plafond le
/// dernier (`ReputationMgr::ReputationToRank` d'AzerothCore borne de la meme facon).
pub fn standing_for(value: i32) -> ReputationStanding {
    REPUTATION_STANDINGS.iter().copied().take_while(|r| value >= r.floor).last().unwrap_or(REPUTATION_STANDINGS[0])
}

/// SMSG_INITIALIZE_FACTIONS (0x122) : `u32 count`, puis `count` fois
/// `u8 flags` + `u32 standing`. Envoye une fois a l'entree en jeu ; c'est le
/// seul paquet qui porte les standings *deja acquis*.
pub fn parse_initialize_factions(packet: &Packet) -> Vec<FactionStanding> {
    let mut cursor = packet.clone();
    if !cursor.has_remaining(4) {
        return Vec::new();
    }
    let count = cursor.read_u32() as usize;
    if !cursor.has_remaining(count * 5) {
        return Vec::new();
    }
    (0..count)
        .map(|_| FactionStanding {
            flags: cursor.read_u8(),
            standing: cursor.read_u32() as i32,
        })
        .collect()
}

/// SMSG_SET_FACTION_STANDING (0x124) : `f32 bonus parrainage`, `u8 afficher`,
/// `u32 count`, puis `count` fois `u32 repListId` + `u32 standing`.
///
/// Forme ecrite par `ReputationMgr::SendState` d'AzerothCore : le flottant et l'octet viennent avant le compte.
pub fn parse_set_faction_standing(packet: &Packet) -> Vec<(u32, i32)> {
    let mut cursor = packet.clone();
    if !cursor.has_remaining(9) {
        return Vec::new();
    }
    let _bonus_parrainage = cursor.read_f32();
    let _afficher = cursor.read_u8();
    let count = cursor.read_u32() as usize;
    let mut standings = Vec::with_capacity(count.min(128));
    for _ in 0..count {
        if !cursor.has_remaining(8) {
            break;
        }
        let rep_list_id = cursor.read_u32();
        standings.push((rep_list_id, cursor.read_u32() as i32));
    }
    standings
}

/// SMSG_SET_FACTION_VISIBLE (0x123) et SMSG_SET_FACTION_ATWAR (0x313) portent
/// la meme forme : `u32 repListId` + `u8 actif`.
pub fn parse_set_faction_flag(packet: &Packet) -> Option<(u32, bool)> {
    let mut cursor = packet.clone();
    if !cursor.has_remaining(5) {
        return None;
    }
    let rep_list_id = cursor.read_u32();
    Some((rep_list_id, cursor.read_u8() != 0))
}

/// CMSG_SET_FACTION_ATWAR (0x125) : `u32 repListId` + `u8 actif`.
///
/// L'etat de guerre appartient au serveur : le basculer sans le lui dire
/// rendrait une case cochee que la prochaine connexion dementirait.
pub fn build_set_faction_at_war(rep_list_id: u32, at_war: bool) -> Packet {
    let mut packet = Packet::new(crate::world::opcodes::CMSG_SET_FACTION_ATWAR);
    packet.write_u32(rep_list_id);
    packet.write_u8(u8::from(at_war));
    packet
}

/// CMSG_SET_FACTION_INACTIVE (0x317) : meme forme.
pub fn build_set_faction_inactive(rep_list_id: u32, inactive: bool) -> Packet {
    let mut packet = Packet::new(crate::world::opcodes::CMSG_SET_FACTION_INACTIVE);
    packet.write_u32(rep_list_id);
    packet.write_u8(u8::from(inactive));
    packet
}

/// CMSG_SET_WATCHED_FACTION (0x318) : `i32 repListId`, `-1` pour n'en suivre
/// aucune (AzerothCore `WorldSession::HandleSetWatchedFactionOpcode` recopie ce mot dans `PLAYER_FIELD_WATCHED_FACTION_INDEX`).
pub fn build_set_watched_faction(rep_list_id: Option<u32>) -> Packet {
    let mut packet = Packet::new(crate::world::opcodes::CMSG_SET_WATCHED_FACTION);
    packet.write_u32(rep_list_id.unwrap_or(u32::MAX));
    packet
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paquet(octets: Vec<u8>) -> Packet {
        Packet::with_data(0, octets)
    }

    #[test]
    fn les_factions_initiales_gardent_leur_ordre() {
        let mut octets = 2u32.to_le_bytes().to_vec();
        octets.push(FACTION_FLAG_VISIBLE);
        octets.extend_from_slice(&3000u32.to_le_bytes());
        octets.push(FACTION_FLAG_VISIBLE | FACTION_FLAG_AT_WAR);
        octets.extend_from_slice(&(-3000i32 as u32).to_le_bytes());

        let liste = parse_initialize_factions(&paquet(octets));

        assert_eq!(liste.len(), 2);
        assert_eq!(liste[0], FactionStanding { flags: FACTION_FLAG_VISIBLE, standing: 3000 });
        assert_eq!(liste[1].standing, -3000, "un standing negatif reste negatif");
    }

    #[test]
    fn un_paquet_tronque_ne_rend_pas_de_faction_a_moitie_lue() {
        let mut octets = 2u32.to_le_bytes().to_vec();
        octets.push(FACTION_FLAG_VISIBLE);
        octets.extend_from_slice(&3000u32.to_le_bytes());
        // La deuxieme entree manque.
        assert!(parse_initialize_factions(&paquet(octets)).is_empty());
    }

    #[test]
    fn le_changement_de_standing_saute_le_bonus_et_l_octet_d_affichage() {
        // Sans les cinq octets de tete, le compte se lirait dans le flottant.
        let mut octets = 0f32.to_le_bytes().to_vec();
        octets.push(1);
        octets.extend_from_slice(&1u32.to_le_bytes());
        octets.extend_from_slice(&72u32.to_le_bytes());
        octets.extend_from_slice(&4200u32.to_le_bytes());

        assert_eq!(parse_set_faction_standing(&paquet(octets)), vec![(72, 4200)]);
    }

    #[test]
    fn le_drapeau_dit_quelle_faction_et_dans_quel_sens() {
        let mut octets = 21u32.to_le_bytes().to_vec();
        octets.push(0);
        assert_eq!(parse_set_faction_flag(&paquet(octets)), Some((21, false)));
    }

    #[test]
    fn les_bornes_des_rangs_se_suivent_sans_trou() {
        assert_eq!(standing_for(-42000).id, 1);
        assert_eq!(standing_for(-100000).id, 1, "sous Hai, c'est encore Hai");
        assert_eq!(standing_for(-1).id, 3);
        assert_eq!(standing_for(0).id, 4);
        assert_eq!(standing_for(2999).id, 4);
        assert_eq!(standing_for(3000).id, 5);
        assert_eq!(standing_for(42000).id, 8);
        for paire in REPUTATION_STANDINGS.windows(2) {
            assert_eq!(
                paire[0].ceiling + 1,
                paire[1].floor,
                "rang {} et rang {} laissent un trou",
                paire[0].id,
                paire[1].id
            );
        }
    }

    #[test]
    fn la_faction_suivie_se_retire_avec_moins_un() {
        let packet = build_set_watched_faction(None);
        assert_eq!(packet.data, (-1i32 as u32).to_le_bytes().to_vec());
        let packet = build_set_watched_faction(Some(21));
        assert_eq!(packet.data, 21u32.to_le_bytes().to_vec());
    }

    #[test]
    fn la_guerre_part_avec_son_index_et_son_sens() {
        let packet = build_set_faction_at_war(72, true);
        assert_eq!(packet.opcode, crate::world::opcodes::CMSG_SET_FACTION_ATWAR);
        assert_eq!(packet.data, vec![72, 0, 0, 0, 1]);
    }
}
