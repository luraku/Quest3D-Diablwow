//! TSK-999 -- gestes d'inventaire et de groupe restants de l'inventaire des opcodes : equipement
//! vers un emplacement precis, rangement automatique dans un sac ou a la banque, echange de deux
//! emplacements portes, ouverture et emballage d'objets, lettre tiree d'un courrier, usage
//! rapporte d'un objet du monde, munitions ; echange de sous-groupes, exclusion par GUID,
//! annulation d'invitation, statistiques d'un membre, sortie d'un champ de bataille, file JcJ.
//!
//! Formats AzerothCore 3.3.5a (`ItemHandler.cpp`, `GroupHandler.cpp`, `BattleGroundHandler.cpp`).

use crate::packet::Packet;
use crate::world::opcodes;

/// `CMSG_AUTOEQUIP_ITEM_SLOT` : GUID de l'objet, emplacement d'equipement vise (0..18).
pub fn build_autoequip_item_slot(guid: u64, emplacement: u8) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_AUTOEQUIP_ITEM_SLOT);
    p.write_u64(guid);
    p.write_u8(emplacement);
    p
}

/// `CMSG_AUTOSTORE_BAG_ITEM` : sac et case de depart, sac d'arrivee (255 : sac a dos, sinon 19..22).
pub fn build_autostore_bag_item(sac: u8, case: u8, sac_d_arrivee: u8) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_AUTOSTORE_BAG_ITEM);
    p.write_u8(sac);
    p.write_u8(case);
    p.write_u8(sac_d_arrivee);
    p
}

/// `CMSG_AUTOSTORE_BANK_ITEM` : sac et case de l'objet a deposer a la banque.
pub fn build_autostore_bank_item(sac: u8, case: u8) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_AUTOSTORE_BANK_ITEM);
    p.write_u8(sac);
    p.write_u8(case);
    p
}

/// `CMSG_SWAP_INV_ITEM` : deux emplacements d'inventaire (portes 0..18, sacs 19..22, sac a dos 23..38).
/// TSK-607 : l'ordre du paquet est celui de `HandleSwapInvItemOpcode` (AzerothCore/TrinityCore,
/// `recvData >> dstslot >> srcslot`) : la case d'arrivee d'abord. L'ordre inverse faisait lire au
/// serveur la case vide comme depart : `SLOT_IS_EMPTY` pour tout deplacement vers une case libre.
pub fn build_swap_inv_item(depuis: u8, vers: u8) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_SWAP_INV_ITEM);
    p.write_u8(vers);
    p.write_u8(depuis);
    p
}

/// `CMSG_STORE_LOOT_IN_SLOT` : case du butin, sac et case d'arrivee (format presume, sans
/// gestionnaire chez AzerothCore).
pub fn build_store_loot_in_slot(case_du_butin: u8, sac: u8, case: u8) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_STORE_LOOT_IN_SLOT);
    p.write_u8(case_du_butin);
    p.write_u8(sac);
    p.write_u8(case);
    p
}

/// `CMSG_OPEN_ITEM` : sac et case de l'objet a ouvrir (coffret, cadeau emballe).
pub fn build_open_item(sac: u8, case: u8) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_OPEN_ITEM);
    p.write_u8(sac);
    p.write_u8(case);
    p
}

/// `CMSG_WRAP_ITEM` : sac et case du papier cadeau, sac et case de l'objet a emballer.
pub fn build_wrap_item(sac_du_papier: u8, case_du_papier: u8, sac: u8, case: u8) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_WRAP_ITEM);
    p.write_u8(sac_du_papier);
    p.write_u8(case_du_papier);
    p.write_u8(sac);
    p.write_u8(case);
    p
}

/// `CMSG_MAIL_CREATE_TEXT_ITEM` : boite aux lettres, courrier dont le texte devient une lettre.
pub fn build_mail_create_text_item(boite: u64, courrier: u32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_MAIL_CREATE_TEXT_ITEM);
    p.write_u64(boite);
    p.write_u32(courrier);
    p
}

/// `CMSG_GAMEOBJ_REPORT_USE` : usage d'un objet du monde sans effet (focalisateur de sort).
pub fn build_gameobj_report_use(guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_GAMEOBJ_REPORT_USE);
    p.write_u64(guid);
    p
}

/// `CMSG_SET_AMMO` : entree des munitions a utiliser (0 : aucune).
pub fn build_set_ammo(entree: u32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_SET_AMMO);
    p.write_u32(entree);
    p
}

/// `CMSG_GROUP_SWAP_SUB_GROUP` : les deux membres (noms) qui echangent de sous-groupe.
pub fn build_group_swap_sub_group(premier: &str, second: &str) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_GROUP_SWAP_SUB_GROUP);
    p.write_string(premier);
    p.write_string(second);
    p
}

/// `CMSG_GROUP_UNINVITE_GUID` : GUID du membre exclu et motif.
pub fn build_group_uninvite_guid(guid: u64, motif: &str) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_GROUP_UNINVITE_GUID);
    p.write_u64(guid);
    p.write_string(motif);
    p
}

/// `CMSG_GROUP_CANCEL` : sans corps.
pub fn build_group_cancel() -> Packet {
    Packet::new(opcodes::CMSG_GROUP_CANCEL)
}

/// `CMSG_REQUEST_PARTY_MEMBER_STATS` : GUID du membre dont on veut la fiche complete.
pub fn build_request_party_member_stats(guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_REQUEST_PARTY_MEMBER_STATS);
    p.write_u64(guid);
    p
}

/// `CMSG_LEAVE_BATTLEFIELD` : deux octets, type de champ, deux octets (`HandleBattlefieldLeaveOpcode`).
pub fn build_leave_battlefield(type_bg: u32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_LEAVE_BATTLEFIELD);
    p.write_u8(0);
    p.write_u8(0);
    p.write_u32(type_bg);
    p.write_u16(0);
    p
}

/// `CMSG_PVP_QUEUE_STATS_REQUEST` : sans corps (AzerothCore ne repond pas).
pub fn build_pvp_queue_stats_request() -> Packet {
    Packet::new(opcodes::CMSG_PVP_QUEUE_STATS_REQUEST)
}

/// Lecture serveur de `CMSG_LEAVE_BATTLEFIELD` : le type de champ.
pub fn lire_leave_battlefield(p: &mut Packet) -> Option<u32> {
    if !p.has_remaining(8) {
        return None;
    }
    p.read_u8();
    p.read_u8();
    Some(p.read_u32())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_gestes_s_ecrivent_dans_l_ordre_du_serveur() {
        let mut r = Packet::with_data(0, build_autoequip_item_slot(7, 11).data);
        assert_eq!((r.read_u64(), r.read_u8()), (7, 11));
        let mut r = Packet::with_data(0, build_autostore_bag_item(255, 23, 19).data);
        assert_eq!((r.read_u8(), r.read_u8(), r.read_u8()), (255, 23, 19));
        let mut r = Packet::with_data(0, build_wrap_item(255, 24, 255, 25).data);
        assert_eq!((r.read_u8(), r.read_u8(), r.read_u8(), r.read_u8()), (255, 24, 255, 25));
        let mut r = Packet::with_data(0, build_mail_create_text_item(9, 3).data);
        assert_eq!((r.read_u64(), r.read_u32()), (9, 3));
        let mut r = Packet::with_data(0, build_group_swap_sub_group("Alpha", "Beta").data);
        assert_eq!((r.read_string(), r.read_string()), ("Alpha".to_string(), "Beta".to_string()));
        let mut r = Packet::with_data(0, build_group_uninvite_guid(5, "afk").data);
        assert_eq!((r.read_u64(), r.read_string()), (5, "afk".to_string()));
        let l = build_leave_battlefield(2);
        assert_eq!(l.data.len(), 8);
        assert_eq!(lire_leave_battlefield(&mut Packet::with_data(l.opcode, l.data)), Some(2));
        assert_eq!(build_set_ammo(2512).data, 2512u32.to_le_bytes());
        assert!(build_group_cancel().data.is_empty() && build_pvp_queue_stats_request().data.is_empty());
    }

    /// TSK-607 : `CMSG_SWAP_INV_ITEM` porte la case d'arrivee puis celle de depart.
    #[test]
    fn l_echange_d_emplacements_ecrit_l_arrivee_avant_le_depart() {
        let p = build_swap_inv_item(23, 24);
        assert_eq!(p.opcode, opcodes::CMSG_SWAP_INV_ITEM);
        assert_eq!(p.data, vec![24, 23]);
    }
}
