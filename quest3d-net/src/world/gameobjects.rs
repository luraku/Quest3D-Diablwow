//! TSK-989 -- animations des objets de jeu et batiments destructibles (3.3.5a) :
//! `SMSG_GAMEOBJECT_CUSTOM_ANIM`, `SMSG_GAMEOBJECT_DESPAWN_ANIM`, `SMSG_GAMEOBJECT_RESET_STATE`,
//! `SMSG_GAMEOBJECT_PAGETEXT`, `SMSG_DESTRUCTIBLE_BUILDING_DAMAGE`.
//!
//! Formats d'apres AzerothCore (`GameObject.cpp`, `Unit.cpp`).

use crate::packet::Packet;
use crate::world::opcodes;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EvenementGameobject {
    /// `SMSG_GAMEOBJECT_CUSTOM_ANIM` : l'objet joue sa sequence personnalisee `animation`.
    AnimationPersonnalisee { guid: u64, animation: u32 },
    /// `SMSG_GAMEOBJECT_DESPAWN_ANIM` : l'objet va disparaitre, il joue sa fermeture.
    Disparition(u64),
    /// `SMSG_GAMEOBJECT_RESET_STATE` : l'objet reprend sa pose initiale.
    EtatRemis(u64),
    /// `SMSG_GAMEOBJECT_PAGETEXT` : le texte de l'objet est a lire (`CMSG_PAGE_TEXT_QUERY`).
    TexteDePage(u64),
    /// `SMSG_DESTRUCTIBLE_BUILDING_DAMAGE` : un batiment destructible encaisse `degats`.
    DegatsDeBatiment { batiment: u64, attaquant: u64, lanceur: u64, degats: u32, sort: u32 },
}

pub const OPCODES_GAMEOBJECTS: &[u16] = &[
    opcodes::SMSG_GAMEOBJECT_CUSTOM_ANIM,
    opcodes::SMSG_GAMEOBJECT_DESPAWN_ANIM,
    opcodes::SMSG_GAMEOBJECT_RESET_STATE,
    opcodes::SMSG_GAMEOBJECT_PAGETEXT,
    opcodes::SMSG_DESTRUCTIBLE_BUILDING_DAMAGE,
];

pub fn parse_gameobject(opcode: u16, mut p: Packet) -> Option<EvenementGameobject> {
    use EvenementGameobject as E;
    match opcode {
        opcodes::SMSG_GAMEOBJECT_CUSTOM_ANIM => {
            if !p.has_remaining(12) {
                return None;
            }
            let guid = p.read_u64();
            Some(E::AnimationPersonnalisee { guid, animation: p.read_u32() })
        }
        opcodes::SMSG_GAMEOBJECT_DESPAWN_ANIM => p.has_remaining(8).then(|| E::Disparition(p.read_u64())),
        opcodes::SMSG_GAMEOBJECT_RESET_STATE => p.has_remaining(8).then(|| E::EtatRemis(p.read_u64())),
        opcodes::SMSG_GAMEOBJECT_PAGETEXT => p.has_remaining(8).then(|| E::TexteDePage(p.read_u64())),
        opcodes::SMSG_DESTRUCTIBLE_BUILDING_DAMAGE => {
            if !p.has_remaining(3) {
                return None;
            }
            let batiment = p.read_packed_guid();
            let attaquant = p.read_packed_guid();
            let lanceur = p.read_packed_guid();
            if !p.has_remaining(8) {
                return None;
            }
            let degats = p.read_u32();
            Some(E::DegatsDeBatiment { batiment, attaquant, lanceur, degats, sort: p.read_u32() })
        }
        _ => None,
    }
}

pub fn build_smsg_gameobject_custom_anim(guid: u64, animation: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_GAMEOBJECT_CUSTOM_ANIM);
    p.write_u64(guid);
    p.write_u32(animation);
    p
}

pub fn build_smsg_gameobject_despawn_anim(guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_GAMEOBJECT_DESPAWN_ANIM);
    p.write_u64(guid);
    p
}

pub fn build_smsg_gameobject_reset_state(guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_GAMEOBJECT_RESET_STATE);
    p.write_u64(guid);
    p
}

pub fn build_smsg_destructible_building_damage(batiment: u64, attaquant: u64, lanceur: u64, degats: u32, sort: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_DESTRUCTIBLE_BUILDING_DAMAGE);
    p.write_packed_guid(batiment);
    p.write_packed_guid(attaquant);
    p.write_packed_guid(lanceur);
    p.write_u32(degats);
    p.write_u32(sort);
    p
}

/// `CMSG_GAMEOBJ_USE` : le joueur utilise l'objet (porte, coffre, levier).
pub fn build_cmsg_gameobj_use(guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_GAMEOBJ_USE);
    p.write_u64(guid);
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relire(p: Packet) -> Option<EvenementGameobject> {
        let op = p.opcode;
        parse_gameobject(op, Packet::with_data(op, p.data))
    }

    #[test]
    fn les_animations_d_objets_font_l_aller_retour() {
        assert_eq!(relire(build_smsg_gameobject_custom_anim(0xF110_0000_0000_0042, 2)), Some(EvenementGameobject::AnimationPersonnalisee { guid: 0xF110_0000_0000_0042, animation: 2 }));
        assert_eq!(relire(build_smsg_gameobject_despawn_anim(7)), Some(EvenementGameobject::Disparition(7)));
        assert_eq!(relire(build_smsg_gameobject_reset_state(8)), Some(EvenementGameobject::EtatRemis(8)));
        assert_eq!(relire(build_smsg_destructible_building_damage(0xF110_0000_0001_0042, 9, 9, 1500, 62297)), Some(EvenementGameobject::DegatsDeBatiment { batiment: 0xF110_0000_0001_0042, attaquant: 9, lanceur: 9, degats: 1500, sort: 62297 }));
        assert!(parse_gameobject(opcodes::SMSG_GAMEOBJECT_CUSTOM_ANIM, Packet::with_data(opcodes::SMSG_GAMEOBJECT_CUSTOM_ANIM, vec![1, 2, 3])).is_none());
        let mut u = build_cmsg_gameobj_use(5);
        assert_eq!((u.opcode, u.read_u64()), (opcodes::CMSG_GAMEOBJ_USE, 5));
    }
}
