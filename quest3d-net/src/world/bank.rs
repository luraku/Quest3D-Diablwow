// TSK-489 -- Banque personnelle (Banker) et coffre de guilde (Guild Bank).
// Protocole WotLK build 12340 (3.3.5a), format vérifié sur la référence WoWee
// (`src/game/world_packets_economy.cpp::GuildBankListParser::parse`,
// `BankerActivatePacket`/`GuildBank*Packet::build`).
//
// La banque personnelle n'a pas de paquet de liste dédié : ses emplacements
// (`PLAYER_FIELD_BANK_SLOT_1`/`PLAYER_FIELD_BANKBAG_SLOT_1`) sont transmis
// comme n'importe quel autre "update field" du joueur (même mécanisme que le
// sac à dos, cf. `update_object.rs`) -- `SMSG_SHOW_BANK` ne fait qu'annoncer
// que la fenêtre doit s'ouvrir, avec le GUID du banquier.

use crate::packet::Packet;
use super::opcodes;

/// Construit `CMSG_BANKER_ACTIVATE` (`0x1B7`) -- ouvre la banque personnelle
/// auprès d'un PNJ banquier.
pub fn build_banker_activate(banker_guid: u64) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_BANKER_ACTIVATE);
    packet.write_u64(banker_guid);
    packet
}

/// Parse `SMSG_SHOW_BANK` (`0x1B8`) -- ne porte que le GUID du banquier.
pub fn parse_show_bank(mut packet: Packet) -> Option<u64> {
    if !packet.has_remaining(8) {
        return None;
    }
    Some(packet.read_u64())
}

/// Construit `CMSG_BUY_BANK_SLOT` (`0x1B9`) -- achète le prochain emplacement
/// de sac de banque.
pub fn build_buy_bank_slot(banker_guid: u64) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_BUY_BANK_SLOT);
    packet.write_u64(banker_guid);
    packet
}

/// Parse `SMSG_BUY_BANK_SLOT_RESULT` (`0x1BA`) -- code résultat serveur.
pub fn parse_buy_bank_slot_result(mut packet: Packet) -> Option<u32> {
    if !packet.has_remaining(4) {
        return None;
    }
    Some(packet.read_u32())
}

/// Construit `CMSG_GUILD_BANKER_ACTIVATE` (`0x3E6`) -- ouvre le coffre de
/// guilde auprès du GameObject vault. `send_all_slots=true` (comme WoWee) :
/// un `false` ne demande que les noms d'onglets, sans contenu.
pub fn build_guild_banker_activate(vault_guid: u64) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_GUILD_BANKER_ACTIVATE);
    packet.write_u64(vault_guid);
    packet.write_u8(1);
    packet
}

/// Construit `CMSG_GUILD_BANK_QUERY_TAB` (`0x3E7`).
pub fn build_guild_bank_query_tab(vault_guid: u64, tab_id: u8, full_update: bool) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_GUILD_BANK_QUERY_TAB);
    packet.write_u64(vault_guid);
    packet.write_u8(tab_id);
    packet.write_u8(if full_update { 1 } else { 0 });
    packet
}

/// Construit `CMSG_GUILD_BANK_BUY_TAB` (`0x3EA`).
pub fn build_guild_bank_buy_tab(vault_guid: u64, tab_id: u8) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_GUILD_BANK_BUY_TAB);
    packet.write_u64(vault_guid);
    packet.write_u8(tab_id);
    packet
}

/// Construit `CMSG_GUILD_BANK_DEPOSIT_MONEY` (`0x3EC`).
pub fn build_guild_bank_deposit_money(vault_guid: u64, amount: u32) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_GUILD_BANK_DEPOSIT_MONEY);
    packet.write_u64(vault_guid);
    packet.write_u32(amount);
    packet
}

/// Construit `CMSG_GUILD_BANK_WITHDRAW_MONEY` (`0x3ED`).
pub fn build_guild_bank_withdraw_money(vault_guid: u64, amount: u32) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_GUILD_BANK_WITHDRAW_MONEY);
    packet.write_u64(vault_guid);
    packet.write_u32(amount);
    packet
}

/// Un transfert d'objet entre le sac du joueur et le coffre de guilde (`CMSG_GUILD_BANK_SWAP_ITEMS`).
#[derive(Debug, Clone, PartialEq)]
pub enum TransfertCoffre {
    /// Range l'objet du coffre dans le premier emplacement libre du sac (`AutoStore`).
    VersLeSacAuto { onglet: u8, emplacement: u8, nombre: i32 },
    /// Depose l'objet du sac (`sac`, `case`) dans le coffre ; le serveur choisit l'emplacement quand `auto`.
    VersLeCoffre { onglet: u8, emplacement: u8, sac: u8, case: u8, nombre: i32 },
    /// Retire l'objet du coffre vers une case precise du sac.
    VersUneCase { onglet: u8, emplacement: u8, sac: u8, case: u8, nombre: i32 },
    /// Deplace un objet d'un emplacement du coffre a un autre (`BankOnly`).
    DansLeCoffre { de_onglet: u8, de_emplacement: u8, onglet: u8, emplacement: u8, nombre: i32 },
}

/// Construit `CMSG_GUILD_BANK_SWAP_ITEMS` (`0x3E9`) d'apres `GuildBankSwapItems::Read` d'AzerothCore.
/// Les identifiants d'objet sont ecrits a zero : le serveur ne s'en sert pas.
pub fn build_guild_bank_swap_items(vault_guid: u64, t: &TransfertCoffre) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_GUILD_BANK_SWAP_ITEMS);
    p.write_u64(vault_guid);
    match *t {
        TransfertCoffre::DansLeCoffre { de_onglet, de_emplacement, onglet, emplacement, nombre } => {
            p.write_u8(1);
            p.write_u8(onglet);
            p.write_u8(emplacement);
            p.write_u32(0);
            p.write_u8(de_onglet);
            p.write_u8(de_emplacement);
            p.write_u32(0);
            p.write_u8(0);
            p.write_u32(nombre as u32);
        }
        TransfertCoffre::VersLeSacAuto { onglet, emplacement, nombre } => {
            p.write_u8(0);
            p.write_u8(onglet);
            p.write_u8(emplacement);
            p.write_u32(0);
            p.write_u8(1);
            p.write_u32(nombre as u32);
            // Sens coffre -> sac, puis nombre a separer.
            p.write_u8(1);
            p.write_u32(0);
        }
        TransfertCoffre::VersLeCoffre { onglet, emplacement, sac, case, nombre }
        | TransfertCoffre::VersUneCase { onglet, emplacement, sac, case, nombre } => {
            let vers_le_sac = matches!(t, TransfertCoffre::VersUneCase { .. });
            p.write_u8(0);
            p.write_u8(onglet);
            p.write_u8(emplacement);
            p.write_u32(0);
            p.write_u8(0);
            p.write_u8(sac);
            p.write_u8(case);
            p.write_u8(u8::from(vers_le_sac));
            p.write_u32(nombre as u32);
        }
    }
    p
}

#[derive(Debug, Clone, Default)]
pub struct GuildBankTab {
    pub name: String,
    pub icon: String,
}

#[derive(Debug, Clone, Default)]
pub struct GuildBankItemSlot {
    pub slot_id: u8,
    pub item_entry: u32,
    pub random_property_id: u32,
    pub stack_count: u32,
    pub enchant_id: u32,
}

#[derive(Debug, Clone, Default)]
pub struct GuildBankList {
    pub money: u64,
    pub tab_id: u8,
    pub withdraw_amount: i32,
    /// `true` si `tabs` a été (re)transmis par ce paquet (annonce de la liste
    /// complète d'onglets) -- sinon `tabs` doit être ignoré (rester tel quel
    /// côté état applicatif), cf. commentaire `GuildBankListParser::parse`.
    /// TSK-545 : vaut l'envoi complet de l'onglet (`fullUpdate`) ; `tabs` n'est lu que pour l'onglet 0.
    pub tabs_included: bool,
    pub tabs: Vec<GuildBankTab>,
    pub items: Vec<GuildBankItemSlot>,
}

/// Parse `SMSG_GUILD_BANK_LIST` (`0x3E8`).
///
/// Format (WotLK 3.3.5a, cf. `GuildBankListParser::parse` WoWee) : money(8) +
/// tabId(1) + withdrawAmount(4) + fullUpdate(1) [+ tabCount(1) + tabCount x
/// (name NUL, icon NUL) si fullUpdate] + numSlots(1) + numSlots x (slotId(1) +
/// itemEntry(4) [+ si itemEntry != 0 : flags(4) + randomPropertyId(4) [+
/// seed(4) si randomPropertyId != 0] + stackCount(4) + enchantId(4) +
/// charges(1) + socketCount(1) + socketCount x (socketIndex(1) +
/// socketEnchant(4))]).
pub fn parse_guild_bank_list(mut packet: Packet) -> Option<GuildBankList> {
    if !packet.has_remaining(14) {
        return None;
    }

    let money = packet.read_u64();
    let tab_id = packet.read_u8();
    let withdraw_amount = packet.read_u32() as i32;
    let full_update = packet.read_u8() != 0;

    // TSK-545 : le serveur n'ecrit la liste des onglets qu'avec l'envoi complet de l'onglet 0
    // (AC `GuildBankQueryResults::Write` : `if (!Tab && FullUpdate)`). Lue pour un autre onglet, elle
    // avalait le nombre de cases et decalait tout le contenu.
    let mut tabs = Vec::new();
    if full_update && tab_id == 0
        && packet.has_remaining(1) {
            let tab_count = packet.read_u8().min(8);
            for _ in 0..tab_count {
                if !packet.has_remaining(1) {
                    break;
                }
                let name = packet.read_string();
                let icon = if packet.has_remaining(1) { packet.read_string() } else { String::new() };
                tabs.push(GuildBankTab { name, icon });
            }
        }

    let mut items = Vec::new();
    if packet.has_remaining(1) {
        let num_slots = packet.read_u8();
        for _ in 0..num_slots {
            if !packet.has_remaining(5) {
                break;
            }
            let slot_id = packet.read_u8();
            let item_entry = packet.read_u32();
            let mut slot = GuildBankItemSlot { slot_id, item_entry, ..Default::default() };

            if item_entry != 0 {
                if !packet.has_remaining(8) {
                    break;
                }
                packet.read_u32(); // flags
                slot.random_property_id = packet.read_u32();
                if slot.random_property_id != 0 {
                    if !packet.has_remaining(4) {
                        break;
                    }
                    packet.read_u32(); // seed
                }
                if !packet.has_remaining(10) {
                    break;
                }
                slot.stack_count = packet.read_u32();
                slot.enchant_id = packet.read_u32();
                packet.read_u8(); // charges
                let socket_count = packet.read_u8();
                for _ in 0..socket_count {
                    if !packet.has_remaining(5) {
                        break;
                    }
                    packet.read_u8(); // socket index
                    packet.read_u32(); // socket enchantment
                }
            }
            items.push(slot);
        }
    }

    Some(GuildBankList { money, tab_id, withdraw_amount, tabs_included: full_update, tabs, items })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_banker_activate_writes_guid() {
        let packet = build_banker_activate(0xABCD);
        assert_eq!(packet.opcode, opcodes::CMSG_BANKER_ACTIVATE);
    }

    #[test]
    fn parses_show_bank_guid() {
        let mut p = Packet::new(opcodes::SMSG_SHOW_BANK);
        p.write_u64(0x1234);
        assert_eq!(parse_show_bank(p), Some(0x1234));
    }

    #[test]
    fn parses_buy_bank_slot_result() {
        let mut p = Packet::new(opcodes::SMSG_BUY_BANK_SLOT_RESULT);
        p.write_u32(0);
        assert_eq!(parse_buy_bank_slot_result(p), Some(0));
    }

    #[test]
    fn parses_guild_bank_list_with_tabs_and_item() {
        let mut p = Packet::new(opcodes::SMSG_GUILD_BANK_LIST);
        p.write_u64(50000); // money
        p.write_u8(0); // tabId
        p.write_u32(1000); // withdrawAmount
        p.write_u8(1); // fullUpdate
        p.write_u8(1); // tabCount
        p.write_string("Onglet 1");
        p.write_string("INV_Misc_Bag_08");
        p.write_u8(1); // numSlots
        p.write_u8(0); // slotId
        p.write_u32(12345); // itemEntry
        p.write_u32(0); // flags
        p.write_u32(0); // randomPropertyId
        p.write_u32(5); // stackCount
        p.write_u32(0); // enchantId
        p.write_u8(0); // charges
        p.write_u8(0); // socketCount

        let list = parse_guild_bank_list(p).unwrap();
        assert_eq!(list.money, 50000);
        assert_eq!(list.withdraw_amount, 1000);
        assert!(list.tabs_included);
        assert_eq!(list.tabs.len(), 1);
        assert_eq!(list.tabs[0].name, "Onglet 1");
        assert_eq!(list.items.len(), 1);
        assert_eq!(list.items[0].item_entry, 12345);
        assert_eq!(list.items[0].stack_count, 5);
    }

    /// TSK-545 : envoi complet d'un autre onglet que le premier : pas de liste d'onglets, les cases suivent.
    #[test]
    fn tsk545_l_envoi_complet_d_un_onglet_autre_que_0_n_a_pas_d_onglets() {
        let mut p = Packet::new(opcodes::SMSG_GUILD_BANK_LIST);
        p.write_u64(7);
        p.write_u8(2); // tabId
        p.write_u32(5); // retraits restants
        p.write_u8(1); // fullUpdate
        p.write_u8(1); // numSlots (pas de tabCount)
        p.write_u8(3); // slotId
        p.write_u32(2589);
        p.write_u32(0); // flags
        p.write_u32(0); // randomPropertyId
        p.write_u32(12); // stackCount
        p.write_u32(0); // enchantId
        p.write_u8(0); // charges
        p.write_u8(0); // socketCount
        let list = parse_guild_bank_list(p).unwrap();
        assert!(list.tabs_included && list.tabs.is_empty());
        assert_eq!(list.items.len(), 1);
        assert_eq!((list.items[0].slot_id, list.items[0].item_entry, list.items[0].stack_count), (3, 2589, 12));
    }

    #[test]
    fn parses_guild_bank_list_partial_update_no_tabs() {
        let mut p = Packet::new(opcodes::SMSG_GUILD_BANK_LIST);
        p.write_u64(0);
        p.write_u8(2); // tabId
        p.write_u32(0);
        p.write_u8(0); // fullUpdate = false -> pas de tabs
        p.write_u8(0); // numSlots

        let list = parse_guild_bank_list(p).unwrap();
        assert!(!list.tabs_included);
        assert!(list.tabs.is_empty());
        assert!(list.items.is_empty());
    }

    #[test]
    fn le_transfert_d_objet_suit_le_format_du_serveur() {
        let auto = build_guild_bank_swap_items(9, &TransfertCoffre::VersLeSacAuto { onglet: 1, emplacement: 4, nombre: 5 });
        assert_eq!(auto.opcode, opcodes::CMSG_GUILD_BANK_SWAP_ITEMS);
        // GUID, BankOnly, tab, slot, item, AutoStore, count, toslot, stack.
        assert_eq!(auto.data.len(), 8 + 1 + 1 + 1 + 4 + 1 + 4 + 1 + 4);
        assert_eq!(&auto.data[8..11], &[0, 1, 4]);
        assert_eq!(auto.data[15], 1, "AutoStore");
        let deposer = build_guild_bank_swap_items(9, &TransfertCoffre::VersLeCoffre { onglet: 0, emplacement: 2, sac: 255, case: 23, nombre: 1 });
        assert_eq!(deposer.data.len(), 8 + 1 + 1 + 1 + 4 + 1 + 1 + 1 + 1 + 4);
        assert_eq!(deposer.data[15], 0, "pas d'AutoStore");
        assert_eq!(&deposer.data[16..19], &[255, 23, 0], "sac, case, sens vers le coffre");
        let retirer = build_guild_bank_swap_items(9, &TransfertCoffre::VersUneCase { onglet: 0, emplacement: 2, sac: 255, case: 23, nombre: 1 });
        assert_eq!(retirer.data[18], 1, "sens vers le sac");
        let interne = build_guild_bank_swap_items(9, &TransfertCoffre::DansLeCoffre { de_onglet: 0, de_emplacement: 1, onglet: 2, emplacement: 3, nombre: 4 });
        assert_eq!(interne.data[8], 1, "BankOnly");
        assert_eq!(interne.data.len(), 8 + 1 + 2 + 4 + 2 + 4 + 1 + 4);
        assert_eq!(&interne.data[9..11], &[2, 3], "destination d'abord");
        assert_eq!(&interne.data[15..17], &[0, 1], "puis la source");
    }
}
