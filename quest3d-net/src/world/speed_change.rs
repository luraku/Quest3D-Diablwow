// TSK-762 C03 -- changements de vitesse imposés au joueur (`SMSG_FORCE_*_CHANGE`) et
// leurs accusés (`CMSG_FORCE_*_CHANGE_ACK`).
//
// Format AC (`Unit::SetSpeed`, `Unit.cpp:11931`) : GUID packé, compteur u32, un octet 0
// pour la COURSE seulement (« new 2.1.0 »), puis la vitesse f32. L'accusé
// (`HandleForceSpeedChangeAck`, `MovementHandler.cpp:665`) renvoie GUID packé, compteur,
// `MovementInfo`, vitesse : AC kicke le joueur dont l'accusé annonce une vitesse
// inférieure à la vraie (« Incorrect speed »), l'accusé répète donc la valeur reçue.

use crate::packet::Packet;

use super::movement::{write_movement_info, MovementInfo};
use super::opcodes;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeVitesse {
    Marche,
    Course,
    CourseArriere,
    Nage,
    NageArriere,
    Rotation,
    Vol,
    VolArriere,
    Tangage,
}

pub const TYPES_VITESSE: [TypeVitesse; 9] = [
    TypeVitesse::Marche,
    TypeVitesse::Course,
    TypeVitesse::CourseArriere,
    TypeVitesse::Nage,
    TypeVitesse::NageArriere,
    TypeVitesse::Rotation,
    TypeVitesse::Vol,
    TypeVitesse::VolArriere,
    TypeVitesse::Tangage,
];

impl TypeVitesse {
    /// Opcode serveur -> type (`SetSpeed2Opc_table`, colonne PC).
    pub fn depuis_opcode(opcode: u16) -> Option<Self> {
        Some(match opcode {
            opcodes::SMSG_FORCE_WALK_SPEED_CHANGE => Self::Marche,
            opcodes::SMSG_FORCE_RUN_SPEED_CHANGE => Self::Course,
            opcodes::SMSG_FORCE_RUN_BACK_SPEED_CHANGE => Self::CourseArriere,
            opcodes::SMSG_FORCE_SWIM_SPEED_CHANGE => Self::Nage,
            opcodes::SMSG_FORCE_SWIM_BACK_SPEED_CHANGE => Self::NageArriere,
            opcodes::SMSG_FORCE_TURN_RATE_CHANGE => Self::Rotation,
            opcodes::SMSG_FORCE_FLIGHT_SPEED_CHANGE => Self::Vol,
            opcodes::SMSG_FORCE_FLIGHT_BACK_SPEED_CHANGE => Self::VolArriere,
            opcodes::SMSG_FORCE_PITCH_RATE_CHANGE => Self::Tangage,
            _ => return None,
        })
    }

    /// Opcode de l'accusé (colonne ACK_RESPONSE : le CMSG correspondant).
    pub fn opcode_accuse(self) -> u16 {
        match self {
            Self::Marche => opcodes::CMSG_FORCE_WALK_SPEED_CHANGE_ACK,
            Self::Course => opcodes::CMSG_FORCE_RUN_SPEED_CHANGE_ACK,
            Self::CourseArriere => opcodes::CMSG_FORCE_RUN_BACK_SPEED_CHANGE_ACK,
            Self::Nage => opcodes::CMSG_FORCE_SWIM_SPEED_CHANGE_ACK,
            Self::NageArriere => opcodes::CMSG_FORCE_SWIM_BACK_SPEED_CHANGE_ACK,
            Self::Rotation => opcodes::CMSG_FORCE_TURN_RATE_CHANGE_ACK,
            Self::Vol => opcodes::CMSG_FORCE_FLIGHT_SPEED_CHANGE_ACK,
            Self::VolArriere => opcodes::CMSG_FORCE_FLIGHT_BACK_SPEED_CHANGE_ACK,
            Self::Tangage => opcodes::CMSG_FORCE_PITCH_RATE_CHANGE_ACK,
        }
    }

    /// `SMSG_SPLINE_SET_*` (colonne NPC) : vitesse d'une autre unité, diffusée par AC.
    pub fn depuis_opcode_spline(opcode: u16) -> Option<Self> {
        Some(match opcode {
            opcodes::SMSG_SPLINE_SET_WALK_SPEED => Self::Marche,
            opcodes::SMSG_SPLINE_SET_RUN_SPEED => Self::Course,
            opcodes::SMSG_SPLINE_SET_RUN_BACK_SPEED => Self::CourseArriere,
            opcodes::SMSG_SPLINE_SET_SWIM_SPEED => Self::Nage,
            opcodes::SMSG_SPLINE_SET_SWIM_BACK_SPEED => Self::NageArriere,
            opcodes::SMSG_SPLINE_SET_TURN_RATE => Self::Rotation,
            opcodes::SMSG_SPLINE_SET_FLIGHT_SPEED => Self::Vol,
            opcodes::SMSG_SPLINE_SET_FLIGHT_BACK_SPEED => Self::VolArriere,
            opcodes::SMSG_SPLINE_SET_PITCH_RATE => Self::Tangage,
            _ => return None,
        })
    }

    /// `MSG_MOVE_SET_*` (colonne ACK_RESPONSE) : vitesse d'un autre joueur relayée par AC.
    pub fn depuis_opcode_diffuse(opcode: u16) -> Option<Self> {
        Some(match opcode {
            opcodes::MSG_MOVE_SET_WALK_SPEED => Self::Marche,
            opcodes::MSG_MOVE_SET_RUN_SPEED => Self::Course,
            opcodes::MSG_MOVE_SET_RUN_BACK_SPEED => Self::CourseArriere,
            opcodes::MSG_MOVE_SET_SWIM_SPEED => Self::Nage,
            opcodes::MSG_MOVE_SET_SWIM_BACK_SPEED => Self::NageArriere,
            opcodes::MSG_MOVE_SET_TURN_RATE => Self::Rotation,
            opcodes::MSG_MOVE_SET_FLIGHT_SPEED => Self::Vol,
            opcodes::MSG_MOVE_SET_FLIGHT_BACK_SPEED => Self::VolArriere,
            opcodes::MSG_MOVE_SET_PITCH_RATE => Self::Tangage,
            _ => return None,
        })
    }

    pub fn indice(self) -> usize {
        TYPES_VITESSE.iter().position(|t| *t == self).unwrap_or(0)
    }
}

/// Un changement de vitesse imposé par le serveur.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChangementDeVitesse {
    pub guid: u64,
    pub compteur: u32,
    pub type_vitesse: TypeVitesse,
    pub vitesse: f32,
}

/// `None` sur un paquet tronqué ou une vitesse négative/non finie (AC ramène les
/// négatives à 0 avant d'émettre : zéro est valide, il immobilise).
pub fn parse_changement_de_vitesse(opcode: u16, packet: &mut Packet) -> Option<ChangementDeVitesse> {
    let type_vitesse = TypeVitesse::depuis_opcode(opcode)?;
    let guid = packet.read_packed_guid();
    let octet_course = usize::from(type_vitesse == TypeVitesse::Course);
    if !packet.has_remaining(4 + octet_course + 4) {
        return None;
    }
    let compteur = packet.read_u32();
    if octet_course == 1 {
        packet.read_u8();
    }
    let vitesse = packet.read_f32();
    if !vitesse.is_finite() || vitesse < 0.0 {
        return None;
    }
    Some(ChangementDeVitesse { guid, compteur, type_vitesse, vitesse })
}

/// Vitesse d'une autre unité : `(guid, type, vitesse)`.
pub type VitesseDUnite = (u64, TypeVitesse, f32);

fn vitesse_valide(v: f32) -> bool {
    v.is_finite() && v >= 0.0
}

/// `SMSG_SPLINE_SET_*` : GUID packé puis vitesse f32 (`Unit::SetSpeed`, branche NPC).
pub fn parse_vitesse_spline(opcode: u16, packet: &mut Packet) -> Option<VitesseDUnite> {
    let type_vitesse = TypeVitesse::depuis_opcode_spline(opcode)?;
    if !packet.has_remaining(1) {
        return None;
    }
    let guid = packet.read_packed_guid();
    if !packet.has_remaining(4) {
        return None;
    }
    let vitesse = packet.read_f32();
    vitesse_valide(vitesse).then_some((guid, type_vitesse, vitesse))
}

/// `MSG_MOVE_SET_*` : GUID packé, `MovementInfo`, vitesse f32 (`HandleForceSpeedChangeAck`
/// la relaie aux joueurs voisins). Le corps de mouvement est lu par `parse_incoming_movement`.
pub fn parse_vitesse_diffusee(opcode: u16, packet: &mut Packet) -> Option<VitesseDUnite> {
    let type_vitesse = TypeVitesse::depuis_opcode_diffuse(opcode)?;
    let (guid, _) = super::update_object::parse_incoming_movement(packet)?;
    if !packet.has_remaining(4) {
        return None;
    }
    let vitesse = packet.read_f32();
    vitesse_valide(vitesse).then_some((guid, type_vitesse, vitesse))
}

/// Accusé : GUID packé, compteur, corps `MovementInfo`, vitesse.
pub fn build_accuse_de_vitesse(
    type_vitesse: TypeVitesse,
    guid: u64,
    compteur: u32,
    info: MovementInfo,
    vitesse: f32,
) -> Packet {
    let mut packet = Packet::new(type_vitesse.opcode_accuse());
    packet.write_packed_guid(guid);
    packet.write_u32(compteur);
    write_movement_info(&mut packet, info);
    packet.write_f32(vitesse);
    packet
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paquet(octets: &[u8]) -> Packet {
        let mut p = Packet::new(0);
        p.data = octets.to_vec();
        p
    }

    /// Construit comme `Unit::SetSpeed` : GUID packé (0x34, 0x12), compteur, [0], vitesse.
    fn serialise_ac(avec_octet_course: bool, vitesse: f32) -> Vec<u8> {
        let mut o = vec![0b0000_0011, 0x34, 0x12];
        o.extend(5u32.to_le_bytes());
        if avec_octet_course {
            o.push(0);
        }
        o.extend(vitesse.to_le_bytes());
        o
    }

    #[test]
    fn tsk762_la_course_ac_porte_un_octet_de_plus_avant_la_vitesse() {
        let mut p = paquet(&serialise_ac(true, 14.0));
        let c = parse_changement_de_vitesse(opcodes::SMSG_FORCE_RUN_SPEED_CHANGE, &mut p).unwrap();
        assert_eq!(c, ChangementDeVitesse { guid: 0x1234, compteur: 5, type_vitesse: TypeVitesse::Course, vitesse: 14.0 });
    }

    #[test]
    fn tsk762_les_autres_vitesses_n_ont_pas_l_octet_de_course() {
        let mut p = paquet(&serialise_ac(false, 2.5));
        let c = parse_changement_de_vitesse(opcodes::SMSG_FORCE_WALK_SPEED_CHANGE, &mut p).unwrap();
        assert_eq!((c.type_vitesse, c.vitesse, c.compteur), (TypeVitesse::Marche, 2.5, 5));
    }

    #[test]
    fn tsk762_chaque_opcode_serveur_a_son_accuse() {
        let serveur = [
            opcodes::SMSG_FORCE_WALK_SPEED_CHANGE, opcodes::SMSG_FORCE_RUN_SPEED_CHANGE,
            opcodes::SMSG_FORCE_RUN_BACK_SPEED_CHANGE, opcodes::SMSG_FORCE_SWIM_SPEED_CHANGE,
            opcodes::SMSG_FORCE_SWIM_BACK_SPEED_CHANGE, opcodes::SMSG_FORCE_TURN_RATE_CHANGE,
            opcodes::SMSG_FORCE_FLIGHT_SPEED_CHANGE, opcodes::SMSG_FORCE_FLIGHT_BACK_SPEED_CHANGE,
            opcodes::SMSG_FORCE_PITCH_RATE_CHANGE,
        ];
        let mut accuses: Vec<u16> = Vec::new();
        for (i, op) in serveur.iter().enumerate() {
            let t = TypeVitesse::depuis_opcode(*op).unwrap();
            assert_eq!(t, TYPES_VITESSE[i]);
            assert_eq!(t.indice(), i);
            accuses.push(t.opcode_accuse());
        }
        accuses.sort();
        accuses.dedup();
        assert_eq!(accuses.len(), 9, "un accusé distinct par type");
        assert_eq!(TypeVitesse::depuis_opcode(0x0DD), None);
    }

    #[test]
    fn tsk762_l_accuse_repete_compteur_position_et_vitesse() {
        let info = MovementInfo { time_ms: 1000, x: 1.0, y: 2.0, z: 3.0, orientation: 0.5, transport: None, ..Default::default() };
        let p = build_accuse_de_vitesse(TypeVitesse::Course, 0x1234, 5, info, 14.0);
        assert_eq!(p.opcode, opcodes::CMSG_FORCE_RUN_SPEED_CHANGE_ACK);
        // guid packé (3) + compteur 4 + flags 4 + flags2 2 + temps 4 + position 12 + o 4 + chute 4 + vitesse 4
        assert_eq!(p.data.len(), 3 + 4 + 4 + 2 + 4 + 12 + 4 + 4 + 4);
        assert_eq!(&p.data[3..7], &5u32.to_le_bytes());
        assert_eq!(&p.data[p.data.len() - 4..], &14.0f32.to_le_bytes());
    }

    #[test]
    fn tsk762_la_vitesse_spline_d_un_pnj_ac_est_decodee() {
        let mut o = vec![0b0000_0011, 0x34, 0x12];
        o.extend(4.5f32.to_le_bytes());
        let mut p = paquet(&o);
        assert_eq!(
            parse_vitesse_spline(opcodes::SMSG_SPLINE_SET_RUN_SPEED, &mut p),
            Some((0x1234, TypeVitesse::Course, 4.5))
        );
        for coupe in 0..o.len() {
            let mut p = paquet(&o[..coupe]);
            assert_eq!(parse_vitesse_spline(opcodes::SMSG_SPLINE_SET_RUN_SPEED, &mut p), None, "coupe à {coupe}");
        }
        assert_eq!(parse_vitesse_spline(opcodes::SMSG_FORCE_RUN_SPEED_CHANGE, &mut paquet(&o)), None);
    }

    #[test]
    fn tsk762_la_vitesse_diffusee_d_un_joueur_suit_son_mouvement() {
        let info = MovementInfo { time_ms: 7, x: 1.0, y: 2.0, z: 3.0, orientation: 0.5, transport: None, ..Default::default() };
        let mut corps = Packet::new(0);
        corps.write_packed_guid(0x1234);
        write_movement_info(&mut corps, info);
        corps.write_f32(9.0);
        let mut p = paquet(&corps.data);
        assert_eq!(
            parse_vitesse_diffusee(opcodes::MSG_MOVE_SET_SWIM_SPEED, &mut p),
            Some((0x1234, TypeVitesse::Nage, 9.0))
        );
        for coupe in 0..corps.data.len() {
            let mut p = paquet(&corps.data[..coupe]);
            assert_eq!(parse_vitesse_diffusee(opcodes::MSG_MOVE_SET_SWIM_SPEED, &mut p), None, "coupe à {coupe}");
        }
    }

    #[test]
    fn tsk762_chaque_opcode_d_unite_distante_a_son_type() {
        let spline = [0x301u16, 0x2FE, 0x2FF, 0x300, 0x302, 0x303, 0x385, 0x386, 0x45E];
        let diffuse = [0x0D1u16, 0x0CD, 0x0CF, 0x0D3, 0x0D5, 0x0D8, 0x37E, 0x380, 0x45B];
        for (i, (s, d)) in spline.iter().zip(diffuse).enumerate() {
            assert_eq!(TypeVitesse::depuis_opcode_spline(*s), Some(TYPES_VITESSE[i]));
            assert_eq!(TypeVitesse::depuis_opcode_diffuse(d), Some(TYPES_VITESSE[i]));
        }
    }

    #[test]
    fn tsk762_un_changement_tronque_ou_invalide_est_rejete() {
        let complet = serialise_ac(true, 14.0);
        for coupe in 0..complet.len() {
            let mut p = paquet(&complet[..coupe]);
            assert_eq!(parse_changement_de_vitesse(opcodes::SMSG_FORCE_RUN_SPEED_CHANGE, &mut p), None, "coupe à {coupe}");
        }
        for mauvaise in [-1.0f32, f32::NAN, f32::INFINITY] {
            let mut p = paquet(&serialise_ac(true, mauvaise));
            assert_eq!(parse_changement_de_vitesse(opcodes::SMSG_FORCE_RUN_SPEED_CHANGE, &mut p), None);
        }
        let mut zero = paquet(&serialise_ac(true, 0.0));
        assert!(parse_changement_de_vitesse(opcodes::SMSG_FORCE_RUN_SPEED_CHANGE, &mut zero).is_some());
    }
}
