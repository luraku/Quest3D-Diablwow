//! TSK-187 -- Protocole de fouille et butin (Loot) pour WotLK 3.3.5a
//!
//! Paquets gérés :
//! - CMSG_LOOT (0x15D) : Demande de loot sur un GUID d'entité/cadavre
//! - SMSG_LOOT_RESPONSE (0x160) : Contenu du butin (argent + objets)
//! - CMSG_AUTOSTORE_LOOT_ITEM (0x108) : Ramassage d'un objet vers le sac
//! - CMSG_LOOT_MONEY (0x15E) : Ramassage de la monnaie
//! - SMSG_LOOT_REMOVED (0x162) : Confirmation de retrait d'un objet
//! - CMSG_LOOT_RELEASE (0x15F) : Libération/fermeture du loot

use crate::packet::Packet;
use super::opcodes;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LootItem {
    pub slot: u8,
    pub item_id: u32,
    pub count: u32,
    pub display_id: u32,
    pub random_suffix: u32,
    pub random_property_id: u32,
    pub loot_slot_type: u8,
    pub is_quest_item: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LootResponse {
    pub loot_guid: u64,
    pub loot_type: u8,
    pub money: u32,
    pub items: Vec<LootItem>,
}

pub fn build_gameobject_use(guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_GAMEOBJ_USE);
    p.write_u64(guid);
    p
}

pub fn build_loot_query(corpse_guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_LOOT);
    p.write_u64(corpse_guid);
    p
}

pub fn build_autostore_loot_item(slot: u8) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_AUTOSTORE_LOOT_ITEM);
    p.write_u8(slot);
    p
}

pub fn build_loot_money() -> Packet {
    Packet::new(opcodes::CMSG_LOOT_MONEY)
}

pub fn build_loot_release(loot_guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_LOOT_RELEASE);
    p.write_u64(loot_guid);
    p
}

pub fn parse_loot_response(packet: &mut Packet) -> Option<LootResponse> {
    if !packet.has_remaining(9) {
        return None;
    }
    let loot_guid = packet.read_u64();
    let loot_type = packet.read_u8();

    if !packet.has_remaining(5) {
        // Paquet vide ou échec
        return None;
    }

    let money = packet.read_u32();
    let item_count = packet.read_u8();

    let mut items = Vec::with_capacity((item_count as usize).min(4096));

    for _ in 0..item_count {
        if !packet.has_remaining(22) {
            break;
        }
        let slot = packet.read_u8();
        let item_id = packet.read_u32();
        let count = packet.read_u32();
        let display_id = packet.read_u32();
        let random_suffix = packet.read_u32();
        let random_property_id = packet.read_u32();
        let loot_slot_type = packet.read_u8();

        items.push(LootItem {
            slot,
            item_id,
            count,
            display_id,
            random_suffix,
            random_property_id,
            loot_slot_type,
            is_quest_item: false,
        });
    }

    if packet.has_remaining(1) {
        let quest_item_count = packet.read_u8();
        for _ in 0..quest_item_count {
            if !packet.has_remaining(22) {
                break;
            }
            let slot = packet.read_u8();
            let item_id = packet.read_u32();
            let count = packet.read_u32();
            let display_id = packet.read_u32();
            let random_suffix = packet.read_u32();
            let random_property_id = packet.read_u32();
            let loot_slot_type = packet.read_u8();

            items.push(LootItem {
                slot,
                item_id,
                count,
                display_id,
                random_suffix,
                random_property_id,
                loot_slot_type,
                is_quest_item: true,
            });
        }
    }

    Some(LootResponse {
        loot_guid,
        loot_type,
        money,
        items,
    })
}

pub fn parse_loot_removed(packet: &mut Packet) -> Option<u8> {
    if !packet.has_remaining(1) {
        return None;
    }
    Some(packet.read_u8())
}
