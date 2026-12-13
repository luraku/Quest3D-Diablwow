// TSK-762 C08 -- états de mouvement d'une unité que ne contrôle pas un joueur : famille
// `SMSG_SPLINE_MOVE_*` (AC `Unit.cpp:15378,17682,17743,17837,17872`, `Creature.cpp:3525,3536`).
// Chaque paquet ne contient que le GUID packé de l'unité ; l'opcode porte tout le sens.
// Attention à `Unit::SetDisableGravity(disable)` : `GRAVITY_DISABLE` signifie « plus de gravité ».

use crate::packet::Packet;

use super::opcodes;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EtatDeSpline {
    Racine,
    ChuteLente,
    Survol,
    MarcheSurEau,
    Nage,
    /// Allure de marche (par opposition à la course).
    Marche,
    Vol,
    SansGravite,
}

impl EtatDeSpline {
    pub fn bit(self) -> u8 {
        1 << (self as u8)
    }
}

/// Opcode -> (état, actif). `None` hors de la famille.
pub fn etat_depuis_opcode(opcode: u16) -> Option<(EtatDeSpline, bool)> {
    Some(match opcode {
        opcodes::SMSG_SPLINE_MOVE_UNROOT => (EtatDeSpline::Racine, false),
        opcodes::SMSG_SPLINE_MOVE_FEATHER_FALL => (EtatDeSpline::ChuteLente, true),
        opcodes::SMSG_SPLINE_MOVE_NORMAL_FALL => (EtatDeSpline::ChuteLente, false),
        opcodes::SMSG_SPLINE_MOVE_SET_HOVER => (EtatDeSpline::Survol, true),
        opcodes::SMSG_SPLINE_MOVE_UNSET_HOVER => (EtatDeSpline::Survol, false),
        opcodes::SMSG_SPLINE_MOVE_WATER_WALK => (EtatDeSpline::MarcheSurEau, true),
        opcodes::SMSG_SPLINE_MOVE_LAND_WALK => (EtatDeSpline::MarcheSurEau, false),
        opcodes::SMSG_SPLINE_MOVE_START_SWIM => (EtatDeSpline::Nage, true),
        opcodes::SMSG_SPLINE_MOVE_STOP_SWIM => (EtatDeSpline::Nage, false),
        opcodes::SMSG_SPLINE_MOVE_SET_RUN_MODE => (EtatDeSpline::Marche, false),
        opcodes::SMSG_SPLINE_MOVE_SET_WALK_MODE => (EtatDeSpline::Marche, true),
        opcodes::SMSG_SPLINE_MOVE_ROOT => (EtatDeSpline::Racine, true),
        opcodes::SMSG_SPLINE_MOVE_SET_FLYING => (EtatDeSpline::Vol, true),
        opcodes::SMSG_SPLINE_MOVE_UNSET_FLYING => (EtatDeSpline::Vol, false),
        opcodes::SMSG_SPLINE_MOVE_GRAVITY_DISABLE => (EtatDeSpline::SansGravite, true),
        opcodes::SMSG_SPLINE_MOVE_GRAVITY_ENABLE => (EtatDeSpline::SansGravite, false),
        _ => return None,
    })
}

/// GUID packé de l'unité ; `None` si le paquet est vide ou coupé dans le GUID.
pub fn parse_etat_spline(packet: &mut Packet) -> Option<u64> {
    if !packet.has_remaining(1) {
        return None;
    }
    let masque = packet.data[packet.read_pos];
    if !packet.has_remaining(1 + masque.count_ones() as usize) {
        return None;
    }
    Some(packet.read_packed_guid())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOUS: [u16; 16] = [
        opcodes::SMSG_SPLINE_MOVE_UNROOT, opcodes::SMSG_SPLINE_MOVE_FEATHER_FALL,
        opcodes::SMSG_SPLINE_MOVE_NORMAL_FALL, opcodes::SMSG_SPLINE_MOVE_SET_HOVER,
        opcodes::SMSG_SPLINE_MOVE_UNSET_HOVER, opcodes::SMSG_SPLINE_MOVE_WATER_WALK,
        opcodes::SMSG_SPLINE_MOVE_LAND_WALK, opcodes::SMSG_SPLINE_MOVE_START_SWIM,
        opcodes::SMSG_SPLINE_MOVE_STOP_SWIM, opcodes::SMSG_SPLINE_MOVE_SET_RUN_MODE,
        opcodes::SMSG_SPLINE_MOVE_SET_WALK_MODE, opcodes::SMSG_SPLINE_MOVE_ROOT,
        opcodes::SMSG_SPLINE_MOVE_SET_FLYING, opcodes::SMSG_SPLINE_MOVE_UNSET_FLYING,
        opcodes::SMSG_SPLINE_MOVE_GRAVITY_DISABLE, opcodes::SMSG_SPLINE_MOVE_GRAVITY_ENABLE,
    ];

    #[test]
    fn tsk762_les_seize_opcodes_se_repartissent_en_huit_etats_a_deux_sens() {
        let mut vus = std::collections::HashSet::new();
        for op in TOUS {
            let (etat, actif) = etat_depuis_opcode(op).expect("opcode connu");
            assert!(vus.insert((etat, actif)), "doublon pour 0x{op:X}");
        }
        assert_eq!(vus.len(), 16);
        assert_eq!(etat_depuis_opcode(opcodes::SMSG_FORCE_MOVE_ROOT), None);
    }

    #[test]
    fn tsk762_sens_des_cas_ambigus() {
        assert_eq!(etat_depuis_opcode(opcodes::SMSG_SPLINE_MOVE_GRAVITY_DISABLE), Some((EtatDeSpline::SansGravite, true)));
        assert_eq!(etat_depuis_opcode(opcodes::SMSG_SPLINE_MOVE_SET_WALK_MODE), Some((EtatDeSpline::Marche, true)));
        assert_eq!(etat_depuis_opcode(opcodes::SMSG_SPLINE_MOVE_LAND_WALK), Some((EtatDeSpline::MarcheSurEau, false)));
        assert_eq!(etat_depuis_opcode(opcodes::SMSG_SPLINE_MOVE_UNROOT), Some((EtatDeSpline::Racine, false)));
    }

    #[test]
    fn tsk762_le_guid_packe_est_lu_et_le_tronque_rejete() {
        let mut p = Packet::new(opcodes::SMSG_SPLINE_MOVE_ROOT);
        p.data = vec![0b0000_0011, 0x34, 0x12];
        assert_eq!(parse_etat_spline(&mut p), Some(0x1234));
        for coupe in 0..3 {
            let mut p = Packet::new(opcodes::SMSG_SPLINE_MOVE_ROOT);
            p.data = vec![0b0000_0011, 0x34, 0x12][..coupe].to_vec();
            assert_eq!(parse_etat_spline(&mut p), None, "coupe à {coupe}");
        }
    }
}
