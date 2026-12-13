// TSK-661 -- Hôtel des Ventes (Auction House WotLK 3.3.5a build 12340).
// Opcodes et formats de paquets alignés sur WoWee et AzerothCore (AuctionHouseHandler.cpp / AuctionHouseSearcher.cpp).

use crate::packet::Packet;
use super::opcodes;

pub const MAX_AUCTION_ENCHANTS: usize = 7;

/// Information d'enchantement/gemme d'un objet en vente.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AuctionEnchantInfo {
    pub id: u32,
    pub duration: u32,
    pub charges: u32,
}

/// Description complète d'un lot d'enchère reçu du serveur (BuildAuctionInfo).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuctionItem {
    pub auction_id: u32,
    pub item_entry: u32,
    pub enchants: [AuctionEnchantInfo; MAX_AUCTION_ENCHANTS],
    pub random_property_id: i32,
    pub suffix_factor: u32,
    pub count: u32,
    pub spell_charges: u32,
    pub flags: u32,
    pub owner_guid: u64,
    pub start_bid: u32,
    pub min_increment: u32,
    pub buyout: u32,
    pub time_left_ms: u32,
    pub bidder_guid: u64,
    pub current_bid: u32,
}

/// Résultat d'une recherche d'enchères (`SMSG_AUCTION_LIST_RESULT`, `SMSG_AUCTION_OWNER_LIST_RESULT`, `SMSG_AUCTION_BIDDER_LIST_RESULT`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuctionListResult {
    pub items: Vec<AuctionItem>,
    pub total_count: u32,
    pub search_delay_ms: u32,
}

/// Résultat d'une commande d'enchère (`SMSG_AUCTION_COMMAND_RESULT` `0x25B`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuctionCommandResult {
    pub auction_id: u32,
    pub action: u32,
    pub error_code: u32,
    pub bid_error: Option<u32>,
}

/// Construit `MSG_AUCTION_HELLO` (`0x255`) pour engager le dialogue avec le commissaire-priseur.
pub fn build_auction_hello(auctioneer_guid: u64) -> Packet {
    let mut packet = Packet::new(opcodes::MSG_AUCTION_HELLO);
    packet.write_u64(auctioneer_guid);
    packet
}

/// Parse la réponse `MSG_AUCTION_HELLO` (`0x255`) envoyée par le serveur.
/// Format : u64 guid, u32 house_id, u8 enabled
pub fn parse_auction_hello(mut packet: Packet) -> Option<(u64, u32, bool)> {
    if !packet.has_remaining(8 + 4 + 1) {
        return None;
    }
    let guid = packet.read_u64();
    let house_id = packet.read_u32();
    let enabled = packet.read_u8() != 0;
    Some((guid, house_id, enabled))
}

/// Construit `CMSG_AUCTION_LIST_ITEMS` (`0x258`) pour rechercher des objets à l'HV.
#[allow(clippy::too_many_arguments)] // TSK-1417 : signature conservee, la regrouper serait un refactor hors perimetre
pub fn build_auction_list_items(
    auctioneer_guid: u64,
    list_from: u32,
    name: &str,
    min_level: u8,
    max_level: u8,
    slot_id: u32,
    category: u32,
    sub_category: u32,
    quality: u32,
    usable: u8,
    get_all: u8,
    sorts: &[(u8, bool)],
) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_AUCTION_LIST_ITEMS);
    packet.write_u64(auctioneer_guid);
    packet.write_u32(list_from);
    packet.write_string(name);
    packet.write_u8(min_level);
    packet.write_u8(max_level);
    packet.write_u32(slot_id);
    packet.write_u32(category);
    packet.write_u32(sub_category);
    packet.write_u32(quality);
    packet.write_u8(usable);
    packet.write_u8(get_all);
    // Bloc de tri : le premier critere est le principal (`AuctionSortOrder`, puis 1 = decroissant).
    packet.write_u8(sorts.len().min(10) as u8);
    for &(critere, inverse) in sorts.iter().take(10) {
        packet.write_u8(critere);
        packet.write_u8(inverse as u8);
    }
    packet
}

/// Construit `CMSG_AUCTION_PLACE_BID` (`0x25A`) : placer une enchère ou achat immédiat.
pub fn build_auction_place_bid(auctioneer_guid: u64, auction_id: u32, price: u32) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_AUCTION_PLACE_BID);
    packet.write_u64(auctioneer_guid);
    packet.write_u32(auction_id);
    packet.write_u32(price);
    packet
}

/// Construit `CMSG_AUCTION_SELL_ITEM` (`0x256`) : mettre en vente un objet.
/// etime en minutes (1 = 12h, 2 = 24h, 4 = 48h selon WoW 3.3.5a).
pub fn build_auction_sell_item(
    auctioneer_guid: u64,
    item_guid: u64,
    count: u32,
    bid: u32,
    buyout: u32,
    etime: u32,
) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_AUCTION_SELL_ITEM);
    packet.write_u64(auctioneer_guid);
    packet.write_u32(1); // itemsCount = 1
    packet.write_u64(item_guid);
    packet.write_u32(count);
    packet.write_u32(bid);
    packet.write_u32(buyout);
    packet.write_u32(etime);
    packet
}

/// Construit `CMSG_AUCTION_REMOVE_ITEM` (`0x257`) : annuler une vente.
pub fn build_auction_remove_item(auctioneer_guid: u64, auction_id: u32) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_AUCTION_REMOVE_ITEM);
    packet.write_u64(auctioneer_guid);
    packet.write_u32(auction_id);
    packet
}

/// Construit `CMSG_AUCTION_LIST_OWNER_ITEMS` (`0x259`) : liste des enchères créées par le joueur.
pub fn build_auction_list_owner_items(auctioneer_guid: u64, list_from: u32) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_AUCTION_LIST_OWNER_ITEMS);
    packet.write_u64(auctioneer_guid);
    packet.write_u32(list_from);
    packet
}

/// Construit `CMSG_AUCTION_LIST_BIDDER_ITEMS` (`0x264`) : liste des enchères où le joueur a surenchéri.
pub fn build_auction_list_bidder_items(auctioneer_guid: u64, list_from: u32, outbidded: &[u32]) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_AUCTION_LIST_BIDDER_ITEMS);
    packet.write_u64(auctioneer_guid);
    packet.write_u32(list_from);
    packet.write_u32(outbidded.len() as u32);
    for &id in outbidded {
        packet.write_u32(id);
    }
    packet
}

/// Parse une entrée d'enchère unitaire dans un paquet de résultat.
pub fn parse_auction_item_entry(packet: &mut Packet) -> Option<AuctionItem> {
    // Taille minimale requise pour un lot :
    // u32 auction_id (4) + u32 item_entry (4) + 7 * 3 * 4 enchants (84) +
    // i32 rand_prop (4) + u32 suffix (4) + u32 count (4) + u32 charges (4) +
    // u32 flags (4) + u64 owner (8) + u32 start_bid (4) + u32 min_inc (4) +
    // u32 buyout (4) + u32 time_left (4) + u64 bidder (8) + u32 bid (4) = 144 octets.
    if !packet.has_remaining(144) {
        return None;
    }

    let auction_id = packet.read_u32();
    let item_entry = packet.read_u32();

    let mut enchants = [AuctionEnchantInfo::default(); MAX_AUCTION_ENCHANTS];
    for enchant in enchants.iter_mut() {
        *enchant = AuctionEnchantInfo {
            id: packet.read_u32(),
            duration: packet.read_u32(),
            charges: packet.read_u32(),
        };
    }

    let random_property_id = packet.read_u32() as i32;
    let suffix_factor = packet.read_u32();
    let count = packet.read_u32();
    let spell_charges = packet.read_u32();
    let flags = packet.read_u32();
    let owner_guid = packet.read_u64();
    let start_bid = packet.read_u32();
    let min_increment = packet.read_u32();
    let buyout = packet.read_u32();
    let time_left_ms = packet.read_u32();
    let bidder_guid = packet.read_u64();
    let current_bid = packet.read_u32();

    Some(AuctionItem {
        auction_id,
        item_entry,
        enchants,
        random_property_id,
        suffix_factor,
        count,
        spell_charges,
        flags,
        owner_guid,
        start_bid,
        min_increment,
        buyout,
        time_left_ms,
        bidder_guid,
        current_bid,
    })
}

/// Parse `SMSG_AUCTION_LIST_RESULT` (`0x25C`) / `OWNER` (`0x25D`) / `BIDDER` (`0x265`).
pub fn parse_auction_list_result(mut packet: Packet) -> Option<AuctionListResult> {
    if !packet.has_remaining(4) {
        return None;
    }
    let count = packet.read_u32() as usize;
    let mut items = Vec::with_capacity(count.min(4096));

    for _ in 0..count {
        let item = parse_auction_item_entry(&mut packet)?;
        items.push(item);
    }

    let total_count = if packet.has_remaining(4) {
        packet.read_u32()
    } else {
        count as u32
    };

    let search_delay_ms = if packet.has_remaining(4) {
        packet.read_u32()
    } else {
        300
    };

    Some(AuctionListResult {
        items,
        total_count,
        search_delay_ms,
    })
}

/// Parse `SMSG_AUCTION_COMMAND_RESULT` (`0x25B`).
pub fn parse_auction_command_result(mut packet: Packet) -> Option<AuctionCommandResult> {
    if !packet.has_remaining(4 + 4 + 4) {
        return None;
    }
    let auction_id = packet.read_u32();
    let action = packet.read_u32();
    let error_code = packet.read_u32();
    let bid_error = if packet.has_remaining(4) {
        Some(packet.read_u32())
    } else {
        None
    };

    Some(AuctionCommandResult {
        auction_id,
        action,
        error_code,
        bid_error,
    })
}

/// Avis du serveur sur une enchere, hors reponse a une commande du joueur.
#[derive(Debug, Clone, PartialEq)]
pub enum AvisHotel {
    /// `SMSG_AUCTION_BIDDER_NOTIFICATION` : `diff` non nul = surencheri, sinon l'enchere est gagnee.
    Encherisseur { enchere: u32, mise: u32, difference: u32, objet: u32 },
    /// `SMSG_AUCTION_OWNER_NOTIFICATION` : l'objet de ce proprietaire a ete vendu.
    Proprietaire { enchere: u32, mise: u32, objet: u32 },
    /// Refus d'une commande du joueur (`SMSG_AUCTION_COMMAND_RESULT` avec erreur), pose par l'hote.
    Refus { action: u32, erreur: u32 },
    /// `SMSG_AUCTION_REMOVED_NOTIFICATION` : une vente du joueur a expire sans acheteur.
    Expiree { vente: u32, objet: u32 },
}

/// Lit une notification de l'hotel des ventes (`SendAuctionBidderNotification` / `SendAuctionOwnerNotification`).
pub fn parse_avis_hotel(opcode: u16, mut p: Packet) -> Option<AvisHotel> {
    match opcode {
        opcodes::SMSG_AUCTION_BIDDER_NOTIFICATION => {
            // lieu, enchere, GUID de l'enchérisseur, mise, difference, objet, zero.
            if !p.has_remaining(4 + 4 + 8 + 4 + 4 + 4) {
                return None;
            }
            let _lieu = p.read_u32();
            let enchere = p.read_u32();
            let _enchérisseur = p.read_u64();
            Some(AvisHotel::Encherisseur { enchere, mise: p.read_u32(), difference: p.read_u32(), objet: p.read_u32() })
        }
        opcodes::SMSG_AUCTION_OWNER_NOTIFICATION => {
            // enchere, mise, zero, GUID, objet, zero, reel.
            if !p.has_remaining(4 + 4 + 4 + 8 + 4) {
                return None;
            }
            let enchere = p.read_u32();
            let mise = p.read_u32();
            let _inconnu = p.read_u32();
            let _guid = p.read_u64();
            Some(AvisHotel::Proprietaire { enchere, mise, objet: p.read_u32() })
        }
        opcodes::SMSG_AUCTION_REMOVED_NOTIFICATION => {
            // vente, objet, propriete aleatoire.
            if !p.has_remaining(12) {
                return None;
            }
            Some(AvisHotel::Expiree { vente: p.read_u32(), objet: p.read_u32() })
        }
        _ => None,
    }
}

/// Texte d'un refus de l'hotel des ventes (`AuctionError`), `None` si la commande a reussi.
/// `action` : 0 vente, 1 annulation, 2 enchere.
pub fn texte_du_refus_hotel(action: u32, erreur: u32) -> Option<&'static str> {
    Some(match erreur {
        0 => return None,
        1 => "Inventaire plein ou objet impossible a deplacer.",
        2 => match action {
            0 => "Vente impossible : erreur interne de l'hotel des ventes.",
            1 => "Annulation impossible : erreur interne de l'hotel des ventes.",
            _ => "Enchere impossible : erreur interne de l'hotel des ventes.",
        },
        3 => "Vous n'avez pas assez d'argent.",
        4 => "Objet introuvable.",
        5 => "Une mise plus elevee existe deja.",
        7 => "La mise est inferieure au minimum.",
        10 => "Vous ne pouvez pas encherir sur votre propre vente.",
        13 => "Compte restreint : l'hotel des ventes est inaccessible.",
        _ => "Commande refusee par l'hotel des ventes.",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_auction_hello_roundtrip() {
        let p = build_auction_hello(0xABCD1234);
        assert_eq!(p.opcode, opcodes::MSG_AUCTION_HELLO);

        let mut p_resp = Packet::new(opcodes::MSG_AUCTION_HELLO);
        p_resp.write_u64(0xABCD1234);
        p_resp.write_u32(1); // house_id = Alliance
        p_resp.write_u8(1); // enabled = true

        let (guid, house, enabled) = parse_auction_hello(p_resp).expect("parse hello");
        assert_eq!(guid, 0xABCD1234);
        assert_eq!(house, 1);
        assert!(enabled);
    }

    #[test]
    fn test_auction_command_result_parser() {
        let mut p = Packet::new(opcodes::SMSG_AUCTION_COMMAND_RESULT);
        p.write_u32(101);
        p.write_u32(2); // Action = PlaceBid
        p.write_u32(0); // ErrorCode = OK
        p.write_u32(0); // BidError = 0

        let res = parse_auction_command_result(p).expect("parse command result");
        assert_eq!(res.auction_id, 101);
        assert_eq!(res.action, 2);
        assert_eq!(res.error_code, 0);
        assert_eq!(res.bid_error, Some(0));
    }

    #[test]
    fn test_auction_list_result_parser() {
        let mut p = Packet::new(opcodes::SMSG_AUCTION_LIST_RESULT);
        p.write_u32(1); // 1 item

        // Auction item
        p.write_u32(42); // auction_id
        p.write_u32(12064); // item_entry
        for _ in 0..MAX_AUCTION_ENCHANTS {
            p.write_u32(0);
            p.write_u32(0);
            p.write_u32(0);
        }
        p.write_u32(0); // random_prop
        p.write_u32(0); // suffix
        p.write_u32(1); // count
        p.write_u32(0); // charges
        p.write_u32(0); // flags
        p.write_u64(0x1000); // owner_guid
        p.write_u32(5000); // start_bid
        p.write_u32(250); // min_inc
        p.write_u32(10000); // buyout
        p.write_u32(3600000); // time_left_ms
        p.write_u64(0); // bidder_guid
        p.write_u32(0); // current_bid

        p.write_u32(1); // total_count
        p.write_u32(300); // search_delay_ms

        let res = parse_auction_list_result(p).expect("parse auction list");
        assert_eq!(res.items.len(), 1);
        assert_eq!(res.items[0].auction_id, 42);
        assert_eq!(res.items[0].item_entry, 12064);
        assert_eq!(res.items[0].buyout, 10000);
        assert_eq!(res.total_count, 1);
        assert_eq!(res.search_delay_ms, 300);
    }

    #[test]
    fn les_avis_de_l_hotel_se_lisent_comme_le_serveur() {
        let mut p = Packet::new(opcodes::SMSG_AUCTION_BIDDER_NOTIFICATION);
        p.write_u32(2);
        p.write_u32(101);
        p.write_u64(5);
        for v in [5000u32, 300, 29434, 0] {
            p.write_u32(v);
        }
        assert_eq!(
            parse_avis_hotel(opcodes::SMSG_AUCTION_BIDDER_NOTIFICATION, p),
            Some(AvisHotel::Encherisseur { enchere: 101, mise: 5000, difference: 300, objet: 29434 })
        );
        let mut q = Packet::new(opcodes::SMSG_AUCTION_OWNER_NOTIFICATION);
        q.write_u32(101);
        q.write_u32(7500);
        q.write_u32(0);
        q.write_u64(0);
        q.write_u32(29434);
        assert_eq!(parse_avis_hotel(opcodes::SMSG_AUCTION_OWNER_NOTIFICATION, q), Some(AvisHotel::Proprietaire { enchere: 101, mise: 7500, objet: 29434 }));
        let mut r = Packet::new(opcodes::SMSG_AUCTION_REMOVED_NOTIFICATION);
        r.write_u32(101);
        r.write_u32(29434);
        r.write_u32(0);
        assert_eq!(parse_avis_hotel(opcodes::SMSG_AUCTION_REMOVED_NOTIFICATION, r), Some(AvisHotel::Expiree { vente: 101, objet: 29434 }));
        assert_eq!(parse_avis_hotel(opcodes::SMSG_AUCTION_OWNER_NOTIFICATION, Packet::new(opcodes::SMSG_AUCTION_OWNER_NOTIFICATION)), None);
        assert_eq!(texte_du_refus_hotel(2, 10), Some("Vous ne pouvez pas encherir sur votre propre vente."));
        assert_eq!(texte_du_refus_hotel(0, 0), None);
    }
}
