// TSK-210 -- Système Marchand / Vendeur (Achat / Vente d'objets)
// Protocoles WotLK build 12340 (3.3.5a).

use crate::packet::Packet;
use super::opcodes;

#[derive(Debug, Clone, Default)]
pub struct VendorItem {
    pub slot: u32,
    pub item_entry: u32,
    pub display_id: u32,
    pub max_count: i32,
    pub price_copper: u32,
    pub durability: u32,
    pub buy_count: u32,
    pub extended_cost: u32,
}

#[derive(Debug, Clone, Default)]
pub struct VendorList {
    pub vendor_guid: u64,
    pub items: Vec<VendorItem>,
}

/// Construit `CMSG_LIST_INVENTORY` (`0x19E`)
pub fn build_list_inventory(vendor_guid: u64) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_LIST_INVENTORY);
    packet.write_u64(vendor_guid);
    packet
}

/// Parse `SMSG_LIST_INVENTORY` (`0x19F`)
pub fn parse_list_inventory(mut packet: Packet) -> Option<VendorList> {
    if !packet.has_remaining(9) {
        return None;
    }
    let vendor_guid = packet.read_u64();
    let count = packet.read_u8() as usize;

    let mut items = Vec::with_capacity(count);
    for i in 0..count {
        if !packet.has_remaining(28) {
            break;
        }
        let slot = packet.read_u32();
        let item_entry = packet.read_u32();
        let display_id = packet.read_u32();
        let max_count = packet.read_u32() as i32;
        let price_copper = packet.read_u32();
        let durability = packet.read_u32();
        let buy_count = packet.read_u32();
        let extended_cost = if packet.has_remaining(4) {
            packet.read_u32()
        } else {
            0
        };

        items.push(VendorItem {
            slot: if slot > 0 { slot } else { (i + 1) as u32 },
            item_entry,
            display_id,
            max_count,
            price_copper,
            durability,
            buy_count: buy_count.max(1),
            extended_cost,
        });
    }

    Some(VendorList {
        vendor_guid,
        items,
    })
}

/// Construit `CMSG_BUY_ITEM` (`0x1A2`)
pub fn build_buy_item_in_slot(vendor_guid: u64, item_entry: u32, slot: u32, count: u32) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_BUY_ITEM);
    packet.write_u64(vendor_guid);
    packet.write_u32(item_entry);
    packet.write_u32(slot);
    packet.write_u32(count.max(1));
    packet.write_u8(0);
    packet
}

/// Construit `CMSG_BUYBACK_ITEM` (`0x290`) : GUID du marchand puis creneau de
/// rachat du joueur (74 a 85, l'indice de l'anneau serveur + 74).
pub fn build_buyback_item(vendor_guid: u64, slot: u32) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_BUYBACK_ITEM);
    packet.write_u64(vendor_guid);
    packet.write_u32(slot);
    packet
}

/// Construit `CMSG_SELL_ITEM` (`0x1A1`)
pub fn build_sell_item(vendor_guid: u64, item_guid: u64, count: u32) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_SELL_ITEM);
    packet.write_u64(vendor_guid);
    packet.write_u64(item_guid);
    packet.write_u32(count.max(1));
    packet
}

#[cfg(test)]
mod tests_rachat {
    use super::*;

    /// TSK-723 : `CMSG_BUYBACK_ITEM` = GUID du marchand puis creneau (WoWee,
    /// `BuybackItemPacket::build`), opcode 0x290.
    #[test]
    fn buyback_item_ecrit_le_guid_puis_le_creneau() {
        let p = build_buyback_item(0xF130_0000_1234_5678, 75);
        assert_eq!(p.opcode, 0x290);
        assert_eq!(p.data.len(), 12);
        assert_eq!(&p.data[..8], &0xF130_0000_1234_5678u64.to_le_bytes());
        assert_eq!(&p.data[8..], &75u32.to_le_bytes());
    }
}
