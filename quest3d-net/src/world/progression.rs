//! TSK-921 -- experience, montee de niveau et demande de resurrection (3.3.5a, AzerothCore
//! `Player::SendLogXPGain`, `SMSG_LEVELUP_INFO` de `MiscPackets.h`, `Spell::EffectResurrect`).

use crate::packet::Packet;
use crate::world::opcodes;

/// `SMSG_LOG_XPGAIN` : victime (0 hors combat), total, type (0 = combat, 1 = autre), puis pour un
/// combat l'experience de base et le bonus de groupe ; un octet final (recrutement).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GainDXp {
    pub victime: u64,
    pub total: u32,
    pub par_un_combat: bool,
    pub base: u32,
}

pub fn parse_log_xpgain(packet: &mut Packet) -> Option<GainDXp> {
    if !packet.has_remaining(8 + 4 + 1) {
        return None;
    }
    let victime = packet.read_u64();
    let total = packet.read_u32();
    let par_un_combat = packet.read_u8() == 0;
    let base = if par_un_combat {
        if !packet.has_remaining(8) {
            return None;
        }
        let base = packet.read_u32();
        let _bonus_groupe = packet.read_f32();
        base
    } else {
        total
    };
    Some(GainDXp { victime, total, par_un_combat, base })
}

/// `SMSG_LEVELUP_INFO` : niveau, gain de points de vie, gains des 7 ressources (mana, rage,
/// focus, energie, bonheur, runes, puissance runique), gains des 5 caracteristiques.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MonteeDeNiveau {
    pub niveau: u32,
    pub points_de_vie: u32,
    pub ressources: [u32; 7],
    pub caracteristiques: [u32; 5],
}

pub fn parse_levelup_info(packet: &mut Packet) -> Option<MonteeDeNiveau> {
    if !packet.has_remaining(4 * (2 + 7 + 5)) {
        return None;
    }
    let niveau = packet.read_u32();
    let points_de_vie = packet.read_u32();
    let mut ressources = [0u32; 7];
    for r in ressources.iter_mut() {
        *r = packet.read_u32();
    }
    let mut caracteristiques = [0u32; 5];
    for c in caracteristiques.iter_mut() {
        *c = packet.read_u32();
    }
    Some(MonteeDeNiveau { niveau, points_de_vie, ressources, caracteristiques })
}

/// `SMSG_RESURRECT_REQUEST` : GUID du lanceur, longueur du nom (terminateur compris), nom, puis
/// deux octets (gardien des ames ; maladie de resurrection).
#[derive(Debug, Clone, PartialEq)]
pub struct DemandeDeResurrection {
    pub guid: u64,
    pub nom: String,
    pub par_un_gardien: bool,
}

pub fn parse_resurrect_request(packet: &mut Packet) -> Option<DemandeDeResurrection> {
    if !packet.has_remaining(8 + 4) {
        return None;
    }
    let guid = packet.read_u64();
    let longueur = packet.read_u32() as usize;
    if longueur == 0 || longueur > 64 || !packet.has_remaining(longueur) {
        return None;
    }
    let octets = packet.read_bytes(longueur);
    let nom = String::from_utf8_lossy(&octets).trim_end_matches('\0').to_string();
    let par_un_gardien = packet.has_remaining(1) && packet.read_u8() != 0;
    Some(DemandeDeResurrection { guid, nom, par_un_gardien })
}

/// `CMSG_RESURRECT_RESPONSE` : GUID du lanceur, 1 = accepte, 0 = refuse.
pub fn build_resurrect_response(guid: u64, accepte: bool) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_RESURRECT_RESPONSE);
    p.write_u64(guid);
    p.write_u8(u8::from(accepte));
    p
}

/// `CMSG_RECLAIM_CORPSE` : GUID du joueur (le serveur verifie la distance au cadavre et le delai).
pub fn build_reclaim_corpse(player_guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_RECLAIM_CORPSE);
    p.write_u64(player_guid);
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_experience_d_un_combat_porte_sa_base_et_son_bonus() {
        let mut p = Packet::new(0);
        p.write_u64(0xF130_0000_0000_0001);
        p.write_u32(120);
        p.write_u8(0);
        p.write_u32(100);
        p.write_f32(1.0);
        p.write_u8(0);
        let g = parse_log_xpgain(&mut p).unwrap();
        assert_eq!((g.total, g.base, g.par_un_combat), (120, 100, true));
        let mut q = Packet::new(0);
        q.write_u64(0);
        q.write_u32(250);
        q.write_u8(1);
        q.write_u8(0);
        let g = parse_log_xpgain(&mut q).unwrap();
        assert_eq!((g.total, g.base, g.par_un_combat), (250, 250, false));
    }

    #[test]
    fn la_montee_de_niveau_lit_quatorze_valeurs() {
        let mut p = Packet::new(0);
        for v in [12u32, 30, 5, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1] {
            p.write_u32(v);
        }
        let m = parse_levelup_info(&mut p).unwrap();
        assert_eq!((m.niveau, m.points_de_vie, m.ressources[0], m.caracteristiques[4]), (12, 30, 5, 1));
    }

    #[test]
    fn la_demande_de_resurrection_porte_le_nom_et_la_reponse_le_guid() {
        let mut p = Packet::new(0);
        p.write_u64(0x42);
        p.write_u32(5);
        p.write_bytes(b"Aria\0");
        p.write_u8(0);
        p.write_u8(0);
        let d = parse_resurrect_request(&mut p).unwrap();
        assert_eq!((d.guid, d.nom.as_str(), d.par_un_gardien), (0x42, "Aria", false));
        let r = build_resurrect_response(0x42, true);
        assert_eq!((r.opcode, r.data.len(), r.data[8]), (opcodes::CMSG_RESURRECT_RESPONSE, 9, 1));
        assert_eq!(build_reclaim_corpse(7).opcode, opcodes::CMSG_RECLAIM_CORPSE);
    }
}
