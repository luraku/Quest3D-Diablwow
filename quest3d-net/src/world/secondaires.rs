//! TSK-1001 -- gestes secondaires de mouvement, de sort, de familier et d'objet que le client
//! 3.3.5 emet et qu'AzerothCore traite : unite pilotee (`CMSG_SET_ACTIVE_MOVER`,
//! `CMSG_MOVE_NOT_ACTIVE_MOVER`), temps saute (`CMSG_MOVE_TIME_SKIPPED`, rediffuse en
//! `MSG_MOVE_TIME_SKIPPED`), canalisation interrompue (`CMSG_CANCEL_CHANNELLING`), aura du
//! familier retiree (`CMSG_PET_CANCEL_AURA`), vue a distance (`CMSG_FAR_SIGHT`), resurrection par
//! pierre d'ame (`CMSG_SELF_RES`), depot a la banque (`CMSG_AUTOBANK_ITEM`), enchantement
//! temporaire annule (`CMSG_CANCEL_TEMP_ENCHANTMENT`), glyphe retire (`CMSG_REMOVE_GLYPH`),
//! mascotte renvoyee (`CMSG_DISMISS_CRITTER`), trajectoires de projectiles.
//!
//! Formats AzerothCore 3.3.5a (`MovementHandler.cpp`, `SpellHandler.cpp`, `MiscHandler.cpp`,
//! `BankHandler.cpp`, `ItemHandler.cpp`, `CharacterHandler.cpp`, `PetHandler.cpp`).

use crate::packet::Packet;
use crate::world::movement::{build_movement_packet, MovementInfo};
use crate::world::opcodes;

/// `CMSG_SET_ACTIVE_MOVER` : l'unite dont les mouvements partent desormais (vehicule, possession).
pub fn build_set_active_mover(guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_SET_ACTIVE_MOVER);
    p.write_u64(guid);
    p
}

/// `CMSG_MOVE_NOT_ACTIVE_MOVER` : l'ancienne unite pilotee et sa derniere pose (GUID empaquete).
pub fn build_move_not_active_mover(guid: u64, info: MovementInfo) -> Packet {
    build_movement_packet(opcodes::CMSG_MOVE_NOT_ACTIVE_MOVER, guid, info)
}

/// `CMSG_MOVE_TIME_SKIPPED` : GUID empaquete de l'unite pilotee, millisecondes sautees (gel du client).
pub fn build_move_time_skipped(guid: u64, millisecondes: u32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_MOVE_TIME_SKIPPED);
    p.write_packed_guid(guid);
    p.write_u32(millisecondes);
    p
}

/// Lecture serveur de `CMSG_MOVE_TIME_SKIPPED` ; la rediffusion `MSG_MOVE_TIME_SKIPPED` a le meme corps.
pub fn lire_move_time_skipped(p: &mut Packet) -> Option<(u64, u32)> {
    if !p.has_remaining(2) {
        return None;
    }
    let guid = p.read_packed_guid();
    p.has_remaining(4).then(|| (guid, p.read_u32()))
}
pub fn build_msg_move_time_skipped(guid: u64, millisecondes: u32) -> Packet {
    let mut p = Packet::new(opcodes::MSG_MOVE_TIME_SKIPPED);
    p.write_packed_guid(guid);
    p.write_u32(millisecondes);
    p
}

/// `CMSG_CANCEL_CHANNELLING` : le sort canalise que le client interrompt.
pub fn build_cancel_channelling(sort: u32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_CANCEL_CHANNELLING);
    p.write_u32(sort);
    p
}

/// `CMSG_PET_CANCEL_AURA` : familier et sort de l'aura retiree.
pub fn build_pet_cancel_aura(familier: u64, sort: u32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_PET_CANCEL_AURA);
    p.write_u64(familier);
    p.write_u32(sort);
    p
}
pub fn lire_pet_cancel_aura(p: &mut Packet) -> Option<(u64, u32)> {
    p.has_remaining(12).then(|| (p.read_u64(), p.read_u32()))
}

/// `CMSG_FAR_SIGHT` : la vue suit le point de vue (`PLAYER_FARSIGHT`) ou revient au joueur.
pub fn build_far_sight(active: bool) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_FAR_SIGHT);
    p.write_u8(active as u8);
    p
}

/// `CMSG_SELF_RES` (pierre d'ame, `PLAYER_SELF_RES_SPELL`), `CMSG_STABLE_REVIVE_PET`,
/// `CMSG_CANCEL_GROWTH_AURA`, `SMSG_CLEAR_FAR_SIGHT_IMMEDIATE` : sans corps.
pub fn build_sans_corps(opcode: u16) -> Packet {
    Packet::new(opcode)
}

/// `CMSG_AUTOBANK_ITEM` : sac et case de l'objet a deposer a la banque (l'inverse de
/// `CMSG_AUTOSTORE_BANK_ITEM`, qui reprend un objet de la banque).
pub fn build_autobank_item(sac: u8, case: u8) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_AUTOBANK_ITEM);
    p.write_u8(sac);
    p.write_u8(case);
    p
}

/// `CMSG_CANCEL_TEMP_ENCHANTMENT` : emplacement porte (0..18) dont l'enchantement temporaire tombe.
pub fn build_cancel_temp_enchantment(emplacement: u32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_CANCEL_TEMP_ENCHANTMENT);
    p.write_u32(emplacement);
    p
}

/// `CMSG_REMOVE_GLYPH` : emplacement de glyphe (0..5) vide.
pub fn build_remove_glyph(emplacement: u32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_REMOVE_GLYPH);
    p.write_u32(emplacement);
    p
}

/// `CMSG_DISMISS_CRITTER` : la mascotte invoquee.
pub fn build_dismiss_critter(guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_DISMISS_CRITTER);
    p.write_u64(guid);
    p
}

/// `CMSG_UPDATE_MISSILE_TRAJECTORY` : lanceur, sort, elevation, vitesse, source, destination, puis
/// un octet `moveStop` (0 ici : aucun paquet de mouvement enchaine).
pub fn build_update_missile_trajectory(lanceur: u64, sort: u32, elevation: f32, vitesse: f32, source: (f32, f32, f32), destination: (f32, f32, f32)) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_UPDATE_MISSILE_TRAJECTORY);
    p.write_u64(lanceur);
    p.write_u32(sort);
    p.write_f32(elevation);
    p.write_f32(vitesse);
    for v in [source.0, source.1, source.2, destination.0, destination.1, destination.2] {
        p.write_f32(v);
    }
    p.write_u8(0);
    p
}

/// `CMSG_UPDATE_PROJECTILE_POSITION` : lanceur, sort, compteur de lancer, point d'impact.
pub fn build_update_projectile_position(lanceur: u64, sort: u32, compteur: u8, impact: (f32, f32, f32)) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_UPDATE_PROJECTILE_POSITION);
    p.write_u64(lanceur);
    p.write_u32(sort);
    p.write_u8(compteur);
    p.write_f32(impact.0);
    p.write_f32(impact.1);
    p.write_f32(impact.2);
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_gestes_secondaires_s_ecrivent_et_se_relisent() {
        let mut r = Packet::with_data(0, build_set_active_mover(0xF130_0000_0000_0009).data);
        assert_eq!(r.read_u64(), 0xF130_0000_0000_0009);
        let t = build_move_time_skipped(5, 1200);
        assert_eq!(lire_move_time_skipped(&mut Packet::with_data(t.opcode, t.data)), Some((5, 1200)));
        let a = build_pet_cancel_aura(7, 136);
        assert_eq!(lire_pet_cancel_aura(&mut Packet::with_data(a.opcode, a.data)), Some((7, 136)));
        assert_eq!(build_cancel_channelling(5143).data, 5143u32.to_le_bytes());
        assert_eq!(build_far_sight(true).data, vec![1]);
        assert_eq!(build_autobank_item(255, 24).data, vec![255, 24]);
        assert_eq!(build_remove_glyph(2).data, 2u32.to_le_bytes());
        assert_eq!(build_update_missile_trajectory(1, 2, 0.5, 20.0, (0.0, 0.0, 0.0), (1.0, 1.0, 1.0)).data.len(), 8 + 4 + 8 + 24 + 1);
        assert_eq!(build_update_projectile_position(1, 2, 3, (1.0, 2.0, 3.0)).data.len(), 25);
        let m = build_move_not_active_mover(9, MovementInfo::default());
        assert_eq!(m.opcode, opcodes::CMSG_MOVE_NOT_ACTIVE_MOVER);
        assert!(m.data.len() > 20);
    }
}
