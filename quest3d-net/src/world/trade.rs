//! TSK-664 -- Protocole et paquets du système d'échange sécurisé entre joueurs (`TradeFrame` WotLK 3.3.5a build 12340).
//!
//! Aligné sur WoWee et AzerothCore (`TradeHandler.cpp`).

use crate::packet::Packet;
use super::opcodes;

/// Statut d'un échange (`SMSG_TRADE_STATUS` 0x120), valeurs de 3.3.5a (AzerothCore `SharedDefines.h`,
/// `enum TradeStatus`) ; la table precedente etait celle d'une version posterieure (TSK-664).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum TradeStatusType {
    Busy = 0,
    BeginTrade = 1,
    OpenWindow = 2,
    TradeCanceled = 3,
    TradeAccept = 4,
    Busy2 = 5,
    NoTarget = 6,
    /// `TRADE_STATUS_BACK_TO_TRADE` : un changement annule les acceptations.
    Unaccepted = 7,
    TradeComplete = 8,
    TradeRejected = 9,
    TargetTooFar = 10,
    WrongFaction = 11,
    CloseWindow = 12,
    IgnoreYou = 14,
    YouStunned = 15,
    TargetStunned = 16,
    YouDead = 17,
    TargetDead = 18,
    YouLogout = 19,
    TargetLogout = 20,
    TrialAccount = 21,
    WrongRealm = 22,
    NotOnTaplist = 23,
    Unknown = 99,
}

impl From<u32> for TradeStatusType {
    fn from(val: u32) -> Self {
        use TradeStatusType::*;
        match val {
            0 => Busy,
            1 => BeginTrade,
            2 => OpenWindow,
            3 => TradeCanceled,
            4 => TradeAccept,
            5 => Busy2,
            6 => NoTarget,
            7 => Unaccepted,
            8 => TradeComplete,
            9 => TradeRejected,
            10 => TargetTooFar,
            11 => WrongFaction,
            12 => CloseWindow,
            14 => IgnoreYou,
            15 => YouStunned,
            16 => TargetStunned,
            17 => YouDead,
            18 => TargetDead,
            19 => YouLogout,
            20 => TargetLogout,
            21 => TrialAccount,
            22 => WrongRealm,
            23 => NotOnTaplist,
            _ => Unknown,
        }
    }
}

/// Message de statut d'échange (`SMSG_TRADE_STATUS`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TradeStatusMessage {
    pub status: TradeStatusType,
    pub partner_guid: Option<u64>,
}

/// Description d'un objet présent dans un slot d'échange.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TradeItem {
    pub trade_slot: u8,
    pub item_entry: u32,
    pub display_id: u32,
    pub stack_count: u32,
    pub wrapped: u32,
    pub gift_creator: u64,
    pub enchantment: u32,
    pub creator: u64,
    pub spell_charges: i32,
    pub item_suffix_factor: u32,
    pub random_property_id: u32,
    pub lock_id: u32,
    pub max_durability: u32,
    pub durability: u32,
}

/// État étendu de l'échange (`SMSG_TRADE_STATUS_EXTENDED` 0x121).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TradeStatusExtended {
    pub is_partner: bool,
    pub trade_id: u32,
    pub items: Vec<TradeItem>,
    pub copper: u32,
    pub spell_id: u32,
}

// -----------------------------------------------------------------------------
// Builders
// -----------------------------------------------------------------------------

/// Construit `CMSG_INITIATE_TRADE` (0x116).
pub fn build_initiate_trade(target_guid: u64) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_INITIATE_TRADE);
    packet.write_u64(target_guid);
    packet
}

/// Construit `CMSG_BEGIN_TRADE` (0x117).
pub fn build_begin_trade() -> Packet {
    Packet::new(opcodes::CMSG_BEGIN_TRADE)
}

/// Construit `CMSG_BUSY_TRADE` (0x118).
pub fn build_busy_trade() -> Packet {
    Packet::new(opcodes::CMSG_BUSY_TRADE)
}

/// Construit `CMSG_IGNORE_TRADE` (0x119).
pub fn build_ignore_trade() -> Packet {
    Packet::new(opcodes::CMSG_IGNORE_TRADE)
}

/// Construit `CMSG_ACCEPT_TRADE` (0x11A).
pub fn build_accept_trade() -> Packet {
    Packet::new(opcodes::CMSG_ACCEPT_TRADE)
}

/// Construit `CMSG_UNACCEPT_TRADE` (0x11B).
pub fn build_unaccept_trade() -> Packet {
    Packet::new(opcodes::CMSG_UNACCEPT_TRADE)
}

/// Construit `CMSG_CANCEL_TRADE` (0x11C).
pub fn build_cancel_trade() -> Packet {
    Packet::new(opcodes::CMSG_CANCEL_TRADE)
}

/// Construit `CMSG_SET_TRADE_ITEM` (0x11D).
pub fn build_set_trade_item(trade_slot: u8, bag: u8, slot: u8) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_SET_TRADE_ITEM);
    packet.write_u8(trade_slot);
    packet.write_u8(bag);
    packet.write_u8(slot);
    packet
}

/// Construit `CMSG_CLEAR_TRADE_ITEM` (0x11E).
pub fn build_clear_trade_item(trade_slot: u8) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_CLEAR_TRADE_ITEM);
    packet.write_u8(trade_slot);
    packet
}

/// Construit `CMSG_SET_TRADE_GOLD` (0x11F).
pub fn build_set_trade_gold(copper: u32) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_SET_TRADE_GOLD);
    packet.write_u32(copper);
    packet
}

// -----------------------------------------------------------------------------
// Parsers
// -----------------------------------------------------------------------------

/// Décode `SMSG_TRADE_STATUS` (0x120).
pub fn parse_trade_status(mut packet: Packet) -> Option<TradeStatusMessage> {
    if !packet.has_remaining(4) {
        return None;
    }
    let raw_status = packet.read_u32();
    let status = TradeStatusType::from(raw_status);

    let partner_guid = if status == TradeStatusType::BeginTrade && packet.has_remaining(8) {
        Some(packet.read_u64())
    } else {
        None
    };

    Some(TradeStatusMessage {
        status,
        partner_guid,
    })
}

/// Décode `SMSG_TRADE_STATUS_EXTENDED` (0x121), format d'AzerothCore `SendUpdateTrade` : drapeau,
/// identifiant, deux fois le nombre de cases, argent, sort, puis 7 cases de 73 octets (numero et
/// 18 mots, nuls pour une case vide ; enchantement permanent puis 3 gemmes).
pub fn parse_trade_status_extended(mut packet: Packet) -> Option<TradeStatusExtended> {
    if !packet.has_remaining(1 + 4 * 5) {
        return None;
    }
    let is_partner = packet.read_u8() != 0;
    let trade_id = packet.read_u32();
    let trade_count = packet.read_u32();
    let _ = packet.read_u32();
    let copper = packet.read_u32();
    let spell_id = packet.read_u32();
    let mut items = Vec::new();
    for _ in 0..trade_count.min(7) {
        if !packet.has_remaining(1 + 18 * 4) {
            break;
        }
        let trade_slot = packet.read_u8();
        let item_entry = packet.read_u32();
        let display_id = packet.read_u32();
        let stack_count = packet.read_u32();
        let wrapped = packet.read_u32();
        let gift_creator = packet.read_u64();
        let enchantment = packet.read_u32();
        for _ in 0..3 {
            packet.read_u32(); // gemmes
        }
        let creator = packet.read_u64();
        let spell_charges = packet.read_u32() as i32;
        let item_suffix_factor = packet.read_u32();
        let random_property_id = packet.read_u32();
        let lock_id = packet.read_u32();
        let max_durability = packet.read_u32();
        let durability = packet.read_u32();
        if item_entry != 0 {
            items.push(TradeItem { trade_slot, item_entry, display_id, stack_count, wrapped, gift_creator, enchantment, creator, spell_charges, item_suffix_factor, random_property_id, lock_id, max_durability, durability });
        }
    }
    Some(TradeStatusExtended { is_partner, trade_id, items, copper, spell_id })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_trade_packets() {
        let p_init = build_initiate_trade(0x1234567890ABCDEF);
        assert_eq!(p_init.opcode, opcodes::CMSG_INITIATE_TRADE);
        assert_eq!(p_init.data.len(), 8);

        let p_set_item = build_set_trade_item(0, 255, 4);
        assert_eq!(p_set_item.opcode, opcodes::CMSG_SET_TRADE_ITEM);
        assert_eq!(p_set_item.data, vec![0, 255, 4]);

        let p_set_gold = build_set_trade_gold(15000);
        assert_eq!(p_set_gold.opcode, opcodes::CMSG_SET_TRADE_GOLD);
        assert_eq!(p_set_gold.data.len(), 4);
    }

    #[test]
    fn test_parse_trade_status() {
        let mut p = Packet::new(opcodes::SMSG_TRADE_STATUS);
        p.write_u32(TradeStatusType::BeginTrade as u32);
        p.write_u64(0xFEEDFACE);

        let parsed = parse_trade_status(p).expect("parse trade status");
        assert_eq!(parsed.status, TradeStatusType::BeginTrade);
        assert_eq!(parsed.partner_guid, Some(0xFEEDFACE));
    }

    /// TSK-664 : paquet d'AzerothCore (`SendUpdateTrade`, 532 octets) : 5 pieces 117 en case 0,
    /// 1234 pieces de cuivre ; statut 7 = retour a l'echange, 8 = echange termine (3.3.5a).
    #[test]
    fn le_detail_d_echange_d_azerothcore_se_lit() {
        let mut p = Packet::new(opcodes::SMSG_TRADE_STATUS_EXTENDED);
        p.write_u8(1);
        for v in [0u32, 7, 7, 1234, 0] {
            p.write_u32(v);
        }
        for case in 0..7u8 {
            p.write_u8(case);
            let mots: [u32; 18] = if case == 0 { [117, 2473, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0] } else { [0; 18] };
            for m in mots {
                p.write_u32(m);
            }
        }
        assert_eq!(p.data.len(), 532);
        let d = parse_trade_status_extended(p).unwrap();
        assert!(d.is_partner);
        assert_eq!(d.copper, 1234);
        assert_eq!(d.items.iter().map(|i| (i.trade_slot, i.item_entry, i.stack_count)).collect::<Vec<_>>(), vec![(0, 117, 5)]);
        assert_eq!(TradeStatusType::from(7), TradeStatusType::Unaccepted);
        assert_eq!(TradeStatusType::from(8), TradeStatusType::TradeComplete);
    }
}
