//! TSK-807 -- `SMSG_PET_SPELLS` (0x179) : la barre d'actions du familier et ses postures.
//!
//! Format AzerothCore `Player::PetSpellInitialize` : GUID, famille u16, duree u32, posture de
//! reaction u8, etat de commande u8, drapeaux u16, 10 boutons u32 (`id | type << 24`), liste des
//! sorts du familier, recharges. Un paquet de 8 octets seulement (GUID) vide la barre.

use crate::packet::Packet;
use crate::world::opcodes;

pub const ACT_PASSIVE: u8 = 0x01;
pub const ACT_DISABLED: u8 = 0x81;
pub const ACT_ENABLED: u8 = 0xC1;
pub const ACT_COMMAND: u8 = 0x07;
pub const ACT_REACTION: u8 = 0x06;

/// Commandes (`id` d'un bouton `ACT_COMMAND`) et postures (`ACT_REACTION`).
pub const COMMANDE_RESTER: u32 = 0;
pub const COMMANDE_SUIVRE: u32 = 1;
pub const COMMANDE_ATTAQUER: u32 = 2;
pub const REACTION_PASSIF: u32 = 0;
pub const REACTION_DEFENSIF: u32 = 1;
pub const REACTION_AGRESSIF: u32 = 2;

#[derive(Debug, Clone, PartialEq)]
pub struct BarreFamilier {
    pub guid: u64,
    pub famille: u16,
    /// Boutons bruts `id | type << 24`, `0` = case vide. Tous a zero quand la barre est vidée.
    pub boutons: [u32; 10],
    pub posture: u8,
    pub commande: u8,
    /// Faux pour le paquet court qui retire la barre (familier renvoye).
    pub active: bool,
    /// Recharges en cours `(sort, ms)` : celle du sort, sinon celle de sa categorie.
    pub recharges: Vec<(u32, u32)>,
    /// TSK-997 suite : les sorts connus du familier (son grimoire), identifiants seuls.
    pub sorts: Vec<u32>,
}

pub fn bouton(id: u32, type_: u8) -> u32 {
    (id & 0x00FF_FFFF) | ((type_ as u32) << 24)
}
pub fn bouton_type(b: u32) -> u8 {
    (b >> 24) as u8
}
pub fn bouton_id(b: u32) -> u32 {
    b & 0x00FF_FFFF
}

pub fn parse_pet_spells(mut p: Packet) -> Option<BarreFamilier> {
    if !p.has_remaining(8) {
        return None;
    }
    let guid = p.read_u64();
    if !p.has_remaining(2 + 4 + 1 + 1 + 2 + 40) {
        return Some(BarreFamilier { guid, famille: 0, boutons: [0; 10], posture: 0, commande: 0, active: false, recharges: Vec::new(), sorts: Vec::new() });
    }
    let famille = p.read_u16();
    let _duree = p.read_u32();
    let posture = p.read_u8();
    let commande = p.read_u8();
    let _drapeaux = p.read_u16();
    let mut boutons = [0u32; 10];
    for b in boutons.iter_mut() {
        *b = p.read_u32();
    }
    // Sorts (`u8` + `u32` chacun), puis recharges (`u8` + sort `u32`, categorie `u16`, recharge `u32`,
    // recharge de categorie `u32` ; 0x80000000 = sans fin).
    let mut recharges = Vec::new();
    let mut sorts_connus = Vec::new();
    if p.has_remaining(1) {
        let sorts = p.read_u8() as usize;
        if p.has_remaining(sorts * 4 + 1) {
            for _ in 0..sorts {
                sorts_connus.push(bouton_id(p.read_u32()));
            }
            let compte = p.read_u8() as usize;
            for _ in 0..compte {
                if !p.has_remaining(14) {
                    break;
                }
                let sort = p.read_u32();
                let _categorie = p.read_u16();
                let (recharge, categorie) = (p.read_u32(), p.read_u32());
                let ms = if categorie & 0x8000_0000 != 0 { 0 } else if recharge > 0 { recharge } else { categorie };
                if ms > 0 {
                    recharges.push((sort, ms));
                }
            }
        }
    }
    Some(BarreFamilier { guid, famille, boutons, posture, commande, active: true, recharges, sorts: sorts_connus })
}

/// `CMSG_PET_SPELL_AUTOCAST` : GUID du familier, sort, etat (1 actif).
pub fn build_autocast(pet_guid: u64, spell: u32, actif: bool) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_PET_SPELL_AUTOCAST);
    p.write_u64(pet_guid);
    p.write_u32(spell);
    p.write_u8(actif as u8);
    p
}

/// `SMSG_PET_MODE` : GUID puis `commande | posture << 8 | drapeaux << 16`.
#[derive(Debug, Clone, PartialEq)]
pub struct ModeFamilier {
    pub guid: u64,
    pub commande: u8,
    pub posture: u8,
}

pub fn parse_pet_mode(mut p: Packet) -> Option<ModeFamilier> {
    if !p.has_remaining(12) {
        return None;
    }
    let guid = p.read_u64();
    let m = p.read_u32();
    Some(ModeFamilier { guid, commande: (m & 0xFF) as u8, posture: ((m >> 8) & 0xFF) as u8 })
}

/// TSK-992 -- retours du serveur sur le familier, hors barre et mode.
#[derive(Debug, Clone, PartialEq)]
pub enum EvenementFamilier {
    /// `SMSG_PET_NAME_QUERY_RESPONSE` : numero du familier, nom, horodatage, declinaisons.
    NomDuFamilier { numero: u32, nom: String },
    /// `SMSG_PET_ACTION_FEEDBACK` : message (1 = cible morte, 2 = pas de chemin, 3 = pas d'energie...) et sort.
    RetourDAction { message: u8, sort: u32 },
    /// `SMSG_PET_ACTION_SOUND` : le familier reagit a un ordre (`action` 1 = attaque... selon `PetTalk`).
    SonDAction { guid: u64, action: u32 },
    /// `SMSG_PET_DISMISS_SOUND` : son `SoundEntries` joue a la position du familier renvoye.
    SonDeRenvoi { son: u32, position: (f32, f32, f32) },
    /// `SMSG_PET_BROKEN` : le familier s'est rebelle.
    Rompu,
    /// `SMSG_PET_CAST_FAILED` : compteur, sort, resultat (`SpellCastResult`).
    SortRefuse { compteur: u8, sort: u32, resultat: u8 },
    SortAppris(u32),
    SortOublie(u32),
    /// `SMSG_PET_UNLEARN_CONFIRM` : GUID du familier et cout en cuivre.
    ConfirmationDOubli { guid: u64, cout: u32 },
    /// `SMSG_PET_NAME_INVALID` : raison (`PetNameInvalidReason`).
    NomInvalide(u32),
    Renommable,
    /// `SMSG_PET_TAME_FAILURE` : raison (`PetTameFailureReason`).
    EchecDApprivoisement(u8),
    /// `SMSG_PET_GUIDS` : GUID des familiers en vue.
    Guids(Vec<u64>),
    /// `SMSG_PET_UPDATE_COMBO_POINTS` : cible et points de combo du familier.
    PointsDeCombo { cible: u64, points: u8 },
}

pub const OPCODES_FAMILIER: &[u16] = &[
    opcodes::SMSG_PET_NAME_QUERY_RESPONSE,
    opcodes::SMSG_PET_ACTION_FEEDBACK,
    opcodes::SMSG_PET_ACTION_SOUND,
    opcodes::SMSG_PET_DISMISS_SOUND,
    opcodes::SMSG_PET_BROKEN,
    opcodes::SMSG_PET_CAST_FAILED,
    opcodes::SMSG_PET_LEARNED_SPELL,
    opcodes::SMSG_PET_UNLEARNED_SPELL,
    opcodes::SMSG_PET_UNLEARN_CONFIRM,
    opcodes::SMSG_PET_NAME_INVALID,
    opcodes::SMSG_PET_RENAMEABLE,
    opcodes::SMSG_PET_TAME_FAILURE,
    opcodes::SMSG_PET_GUIDS,
    opcodes::SMSG_PET_UPDATE_COMBO_POINTS,
];

pub fn parse_familier(opcode: u16, mut p: Packet) -> Option<EvenementFamilier> {
    use EvenementFamilier as E;
    Some(match opcode {
        opcodes::SMSG_PET_NAME_QUERY_RESPONSE => {
            if !p.has_remaining(5) {
                return None;
            }
            let numero = p.read_u32();
            let nom = p.read_string();
            E::NomDuFamilier { numero, nom }
        }
        opcodes::SMSG_PET_ACTION_FEEDBACK => {
            if !p.has_remaining(5) {
                return None;
            }
            E::RetourDAction { message: p.read_u8(), sort: p.read_u32() }
        }
        opcodes::SMSG_PET_ACTION_SOUND => {
            if !p.has_remaining(12) {
                return None;
            }
            E::SonDAction { guid: p.read_u64(), action: p.read_u32() }
        }
        opcodes::SMSG_PET_DISMISS_SOUND => {
            if !p.has_remaining(16) {
                return None;
            }
            E::SonDeRenvoi { son: p.read_u32(), position: (p.read_f32(), p.read_f32(), p.read_f32()) }
        }
        opcodes::SMSG_PET_BROKEN => E::Rompu,
        opcodes::SMSG_PET_CAST_FAILED => {
            if !p.has_remaining(6) {
                return None;
            }
            E::SortRefuse { compteur: p.read_u8(), sort: p.read_u32(), resultat: p.read_u8() }
        }
        opcodes::SMSG_PET_LEARNED_SPELL => {
            if !p.has_remaining(4) {
                return None;
            }
            E::SortAppris(p.read_u32())
        }
        opcodes::SMSG_PET_UNLEARNED_SPELL => {
            if !p.has_remaining(4) {
                return None;
            }
            E::SortOublie(p.read_u32())
        }
        opcodes::SMSG_PET_UNLEARN_CONFIRM => {
            if !p.has_remaining(12) {
                return None;
            }
            E::ConfirmationDOubli { guid: p.read_u64(), cout: p.read_u32() }
        }
        opcodes::SMSG_PET_NAME_INVALID => {
            if !p.has_remaining(4) {
                return None;
            }
            E::NomInvalide(p.read_u32())
        }
        opcodes::SMSG_PET_RENAMEABLE => E::Renommable,
        opcodes::SMSG_PET_TAME_FAILURE => {
            if !p.has_remaining(1) {
                return None;
            }
            E::EchecDApprivoisement(p.read_u8())
        }
        opcodes::SMSG_PET_GUIDS => {
            if !p.has_remaining(4) {
                return None;
            }
            let n = p.read_u32() as usize;
            let mut guids = Vec::with_capacity(n.min(64));
            for _ in 0..n {
                if !p.has_remaining(8) {
                    break;
                }
                guids.push(p.read_u64());
            }
            E::Guids(guids)
        }
        opcodes::SMSG_PET_UPDATE_COMBO_POINTS => {
            let cible = p.read_packed_guid();
            if !p.has_remaining(1) {
                return None;
            }
            E::PointsDeCombo { cible, points: p.read_u8() }
        }
        _ => return None,
    })
}

/// `CMSG_PET_NAME_QUERY` : numero du familier (`UNIT_FIELD_PETNUMBER`) puis son GUID.
pub fn build_pet_name_query(numero: u32, guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_PET_NAME_QUERY);
    p.write_u32(numero);
    p.write_u64(guid);
    p
}

/// `SMSG_PET_NAME_QUERY_RESPONSE` (serveur local et tests).
pub fn build_pet_name_query_response(numero: u32, nom: &str, horodatage: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_PET_NAME_QUERY_RESPONSE);
    p.write_u32(numero);
    p.write_string(nom);
    p.write_u32(horodatage);
    p.write_u8(0);
    p
}

pub fn build_pet_action_feedback(message: u8, sort: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_PET_ACTION_FEEDBACK);
    p.write_u8(message);
    p.write_u32(sort);
    p
}

pub fn build_pet_action_sound(guid: u64, action: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_PET_ACTION_SOUND);
    p.write_u64(guid);
    p.write_u32(action);
    p
}

pub fn build_pet_dismiss_sound(son: u32, position: (f32, f32, f32)) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_PET_DISMISS_SOUND);
    p.write_u32(son);
    p.write_f32(position.0);
    p.write_f32(position.1);
    p.write_f32(position.2);
    p
}

pub fn build_pet_name_invalid(raison: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_PET_NAME_INVALID);
    p.write_u32(raison);
    p
}

// TSK-997 : barre du familier et ordres complementaires.

/// `CMSG_PET_SET_ACTION` : GUID du familier puis des paires `(position, bouton)` (deux pour un echange).
pub fn build_pet_set_action(pet_guid: u64, cases: &[(u32, u32)]) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_PET_SET_ACTION);
    p.write_u64(pet_guid);
    for (position, bouton) in cases {
        p.write_u32(*position);
        p.write_u32(*bouton);
    }
    p
}

/// Lit un `CMSG_PET_SET_ACTION` : GUID et paires.
pub fn parse_pet_set_action(p: &mut Packet) -> Option<(u64, Vec<(u32, u32)>)> {
    if !p.has_remaining(8) {
        return None;
    }
    let guid = p.read_u64();
    let mut cases = Vec::new();
    while p.has_remaining(8) {
        cases.push((p.read_u32(), p.read_u32()));
    }
    Some((guid, cases))
}

/// `CMSG_PET_STOP_ATTACK` : GUID du familier.
pub fn build_pet_stop_attack(pet_guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_PET_STOP_ATTACK);
    p.write_u64(pet_guid);
    p
}

/// `CMSG_PET_UNLEARN` / `CMSG_PET_UNLEARN_TALENTS` : GUID du familier.
pub fn build_pet_unlearn(opcode: u16, pet_guid: u64) -> Packet {
    let mut p = Packet::new(opcode);
    p.write_u64(pet_guid);
    p
}

/// `CMSG_PET_CAST_SPELL` : GUID, compteur, sort, drapeaux, cible (unite ou aucune).
pub fn build_pet_cast_spell(pet_guid: u64, sort: u32, cible: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_PET_CAST_SPELL);
    p.write_u64(pet_guid);
    p.write_u8(0);
    p.write_u32(sort);
    p.write_u8(0);
    if cible == 0 {
        p.write_u32(0);
    } else {
        p.write_u32(0x0002);
        p.write_packed_guid(cible);
    }
    p
}

/// `CMSG_PET_RENAME` : GUID, nom, declinaisons (0).
pub fn build_pet_rename(guid: u64, nom: &str) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_PET_RENAME);
    p.write_u64(guid);
    p.write_string(nom);
    p.write_u8(0);
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tsk992_les_retours_du_familier_se_lisent() {
        let r = build_pet_name_query_response(7, "Loup", 12);
        assert_eq!(parse_familier(r.opcode, r), Some(EvenementFamilier::NomDuFamilier { numero: 7, nom: "Loup".into() }));
        let r = build_pet_action_feedback(2, 0);
        assert_eq!(parse_familier(r.opcode, r), Some(EvenementFamilier::RetourDAction { message: 2, sort: 0 }));
        let r = build_pet_action_sound(0xF140_0000_0001, 1);
        assert_eq!(parse_familier(r.opcode, r), Some(EvenementFamilier::SonDAction { guid: 0xF140_0000_0001, action: 1 }));
        let r = build_pet_dismiss_sound(3, (1.0, 2.0, 3.0));
        assert_eq!(parse_familier(r.opcode, r), Some(EvenementFamilier::SonDeRenvoi { son: 3, position: (1.0, 2.0, 3.0) }));
        assert_eq!(parse_familier(opcodes::SMSG_PET_BROKEN, Packet::new(opcodes::SMSG_PET_BROKEN)), Some(EvenementFamilier::Rompu));
        let mut d = vec![1u8];
        d.extend_from_slice(&3110u32.to_le_bytes());
        d.push(0x12);
        assert_eq!(
            parse_familier(opcodes::SMSG_PET_CAST_FAILED, Packet::with_data(opcodes::SMSG_PET_CAST_FAILED, d)),
            Some(EvenementFamilier::SortRefuse { compteur: 1, sort: 3110, resultat: 0x12 })
        );
        let mut d = 2u32.to_le_bytes().to_vec();
        d.extend_from_slice(&0xF140_0000_0001u64.to_le_bytes());
        d.extend_from_slice(&0xF140_0000_0002u64.to_le_bytes());
        assert_eq!(parse_familier(opcodes::SMSG_PET_GUIDS, Packet::with_data(opcodes::SMSG_PET_GUIDS, d)), Some(EvenementFamilier::Guids(vec![0xF140_0000_0001, 0xF140_0000_0002])));
        let mut q = Packet::new(0);
        q.write_packed_guid(0x42);
        q.write_u8(3);
        assert_eq!(parse_familier(opcodes::SMSG_PET_UPDATE_COMBO_POINTS, Packet::with_data(opcodes::SMSG_PET_UPDATE_COMBO_POINTS, q.data)), Some(EvenementFamilier::PointsDeCombo { cible: 0x42, points: 3 }));
        let q = build_pet_name_query(7, 0xF140_0000_0001);
        assert_eq!(q.opcode, opcodes::CMSG_PET_NAME_QUERY);
        assert_eq!(q.data.len(), 12);
        let r = build_pet_rename(0x42, "Rex");
        assert_eq!(r.data.len(), 8 + 4 + 1);
        // TSK-997.
        let s = build_pet_set_action(0x42, &[(3, 0xC100_0C26), (4, 0)]);
        assert_eq!(parse_pet_set_action(&mut Packet::with_data(s.opcode, s.data)), Some((0x42, vec![(3, 0xC100_0C26), (4, 0)])));
        assert_eq!(build_pet_stop_attack(0x42).data, 0x42u64.to_le_bytes());
        assert_eq!(build_pet_cast_spell(0x42, 3110, 0).data.len(), 8 + 1 + 4 + 1 + 4);
        assert!(build_pet_cast_spell(0x42, 3110, 0x9).data.len() > 18);
        assert!(parse_familier(opcodes::SMSG_PET_TAME_FAILURE, Packet::new(opcodes::SMSG_PET_TAME_FAILURE)).is_none());
    }

    #[test]
    fn la_barre_se_lit_et_le_paquet_court_la_vide() {
        let mut d = Vec::new();
        d.extend_from_slice(&0xF140_0000_0042u64.to_le_bytes());
        d.extend_from_slice(&23u16.to_le_bytes());
        d.extend_from_slice(&0u32.to_le_bytes());
        d.extend_from_slice(&[1, 1]);
        d.extend_from_slice(&0u16.to_le_bytes());
        for i in 0..10u32 {
            let b = if i == 0 { bouton(COMMANDE_ATTAQUER, ACT_COMMAND) } else { 0 };
            d.extend_from_slice(&b.to_le_bytes());
        }
        d.push(1);
        d.extend_from_slice(&0x8100_0C26u32.to_le_bytes());
        d.push(1);
        d.extend_from_slice(&3110u32.to_le_bytes());
        d.extend_from_slice(&0u16.to_le_bytes());
        d.extend_from_slice(&6000u32.to_le_bytes());
        d.extend_from_slice(&0u32.to_le_bytes());
        let barre = parse_pet_spells(Packet::with_data(0x179, d)).unwrap();
        assert_eq!(barre.recharges, vec![(3110, 6000)]);
        assert_eq!(barre.sorts, vec![0x0C26]);
        assert!(barre.active);
        assert_eq!(barre.boutons[0], 0x0700_0002);
        assert_eq!(bouton_type(barre.boutons[0]), ACT_COMMAND);
        assert_eq!(bouton_id(barre.boutons[0]), COMMANDE_ATTAQUER);
        let mode = parse_pet_mode(Packet::with_data(0x17A, [0x42u64.to_le_bytes().to_vec(), 0x0002_0102u32.to_le_bytes().to_vec()].concat())).unwrap();
        assert_eq!((mode.commande, mode.posture), (2, 1));
        let court = parse_pet_spells(Packet::with_data(0x179, 0xF140_0000_0042u64.to_le_bytes().to_vec())).unwrap();
        assert!(!court.active);
        assert_eq!(court.boutons, [0; 10]);
    }
}
