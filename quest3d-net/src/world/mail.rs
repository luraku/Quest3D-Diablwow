// TSK-446 -- Système de Boîte aux Lettres (MailBox / MailFrame.xml).
// Protocole WotLK build 12340 (3.3.5a), format vérifié sur la référence WoWee
// (`src/game/world_packets_economy.cpp::PacketParsers::parseMailList`).

use crate::packet::Packet;
use super::opcodes;

#[derive(Debug, Clone, Default)]
pub struct MailAttachment {
    pub slot: u8,
    pub item_guid_low: u32,
    pub item_id: u32,
    pub enchant_id: u32,
    pub random_property_id: u32,
    pub random_suffix: u32,
    pub stack_count: u32,
    pub charges_or_durability: u32,
    pub max_durability: u32,
}

#[derive(Debug, Clone, Default)]
pub struct MailMessage {
    pub message_id: u32,
    /// 0=normal, 2=auction, 3=créature, 4=gameobject (cf. WoWee).
    pub message_type: u8,
    pub sender_guid: u64,
    pub sender_entry: u32,
    pub subject: String,
    pub body: String,
    pub stationery_id: u32,
    pub money: u32,
    pub cod: u32,
    pub flags: u32,
    pub expiration_time: f32,
    pub mail_template_id: u32,
    pub read: bool,
    pub attachments: Vec<MailAttachment>,
}

#[derive(Debug, Clone, Default)]
pub struct MailList {
    pub total_count: u32,
    pub messages: Vec<MailMessage>,
}

/// Construit `CMSG_GET_MAIL_LIST` (`0x23A`).
pub fn build_get_mail_list(mailbox_guid: u64) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_GET_MAIL_LIST);
    packet.write_u64(mailbox_guid);
    packet
}

/// Taille minimale d'une entrée mail WotLK avant attachements : size(2) +
/// msgId(4) + type(1) + sender(min 4) + cod/unknown/stationery/money/flags/
/// expiration/template(28) + subject NUL(1) + body NUL(1) + attachCount(1).
const MIN_MAIL_ENTRY_BYTES: usize = 42;
/// Par pièce jointe : slot(1) + guidLow(4) + itemId(4) + 7 triplets
/// enchant/duration/charges (84) + randProp(4) + suffix(4) + stack(4) +
/// charges(4) + maxDur(4) + dur(4) + octet final inconnu(1).
const ATTACHMENT_BYTES: usize = 1 + 4 + 4 + 7 * 12 + 4 + 4 + 4 + 4 + 4 + 4 + 1;

/// Parse `SMSG_MAIL_LIST_RESULT` (`0x23B`).
///
/// Le champ `size` (uint16) déclaré par entrée n'est pas fiable pour le
/// framing (certains cores dérivés d'AzerothCore le sur-déclarent) -- on
/// avance donc naturellement à la position atteinte par le parsing des
/// champs documentés plutôt que de sauter à la taille annoncée.
pub fn parse_mail_list(mut packet: Packet) -> Option<MailList> {
    if !packet.has_remaining(5) {
        return None;
    }
    let total_count = packet.read_u32();
    let shown_count = packet.read_u8();

    let mut messages = Vec::with_capacity((shown_count as usize).min(4096));
    for _ in 0..shown_count {
        if !packet.has_remaining(MIN_MAIL_ENTRY_BYTES) {
            break;
        }
        packet.read_u16(); // taille déclarée (indicative uniquement)

        let mut msg = MailMessage {
            message_id: packet.read_u32(),
            message_type: packet.read_u8(),
            ..Default::default()
        };

        match msg.message_type {
            0 => msg.sender_guid = packet.read_u64(),
            _ => msg.sender_entry = packet.read_u32(),
        }

        msg.cod = packet.read_u32();
        packet.read_u32(); // inconnu (ancien item text id avant 3.3.3)
        msg.stationery_id = packet.read_u32();
        msg.money = packet.read_u32();
        msg.flags = packet.read_u32();
        msg.expiration_time = packet.read_f32();
        msg.mail_template_id = packet.read_u32();
        msg.subject = packet.read_string();
        msg.body = packet.read_string();

        let attach_count = packet.read_u8();
        let mut truncated = false;
        for _ in 0..attach_count {
            if !packet.has_remaining(ATTACHMENT_BYTES) {
                truncated = true;
                break;
            }
            let slot = packet.read_u8();
            let item_guid_low = packet.read_u32();
            let item_id = packet.read_u32();
            let mut enchant_id = 0;
            for e in 0..7 {
                let ench = packet.read_u32();
                packet.read_u32(); // durée
                packet.read_u32(); // charges
                if e == 0 {
                    enchant_id = ench;
                }
            }
            let random_property_id = packet.read_u32();
            let random_suffix = packet.read_u32();
            let stack_count = packet.read_u32();
            let charges_or_durability = packet.read_u32();
            let max_durability = packet.read_u32();
            packet.read_u32(); // durabilité courante
            packet.read_u8(); // octet final WotLK par pièce jointe

            msg.attachments.push(MailAttachment {
                slot,
                item_guid_low,
                item_id,
                enchant_id,
                random_property_id,
                random_suffix,
                stack_count,
                charges_or_durability,
                max_durability,
            });
        }

        msg.read = (msg.flags & 0x01) != 0;
        messages.push(msg);

        if truncated {
            break;
        }
    }

    Some(MailList { total_count, messages })
}

/// Construit `CMSG_SEND_MAIL` (`0x238`).
pub fn build_send_mail(
    mailbox_guid: u64,
    recipient: &str,
    subject: &str,
    body: &str,
    money: u32,
    cod: u32,
    item_guids: &[u64],
) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_SEND_MAIL);
    packet.write_u64(mailbox_guid);
    packet.write_string(recipient);
    packet.write_string(subject);
    packet.write_string(body);
    packet.write_u32(0); // stationery
    packet.write_u32(0); // inconnu
    packet.write_u8(item_guids.len() as u8);
    for (i, guid) in item_guids.iter().enumerate() {
        packet.write_u8(i as u8); // slot d'attachement
        packet.write_u64(*guid);
    }
    packet.write_u32(money);
    packet.write_u32(cod);
    packet.write_u64(0);
    packet.write_u8(0);
    packet
}

/// Construit `CMSG_MAIL_TAKE_MONEY` (`0x245`).
pub fn build_mail_take_money(mailbox_guid: u64, mail_id: u32) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_MAIL_TAKE_MONEY);
    packet.write_u64(mailbox_guid);
    packet.write_u32(mail_id);
    packet
}

/// Construit `CMSG_MAIL_TAKE_ITEM` (`0x246`) -- attend le GUID bas de
/// l'objet joint (et non l'index de slot d'attachement).
pub fn build_mail_take_item(mailbox_guid: u64, mail_id: u32, item_guid_low: u32) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_MAIL_TAKE_ITEM);
    packet.write_u64(mailbox_guid);
    packet.write_u32(mail_id);
    packet.write_u32(item_guid_low);
    packet
}

/// Construit `CMSG_MAIL_MARK_AS_READ` (`0x247`).
pub fn build_mail_mark_as_read(mailbox_guid: u64, mail_id: u32) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_MAIL_MARK_AS_READ);
    packet.write_u64(mailbox_guid);
    packet.write_u32(mail_id);
    packet
}

/// Construit `CMSG_MAIL_RETURN_TO_SENDER` (`0x248`) : boite, courrier, puis le GUID de l'expediteur
/// que le serveur lit et ignore (`HandleMailReturnToSender`).
pub fn build_mail_return_to_sender(mailbox_guid: u64, mail_id: u32) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_MAIL_RETURN_TO_SENDER);
    packet.write_u64(mailbox_guid);
    packet.write_u32(mail_id);
    packet.write_u64(0);
    packet
}

/// Construit `CMSG_MAIL_DELETE` (`0x249`).
pub fn build_mail_delete(mailbox_guid: u64, mail_id: u32, mail_template_id: u32) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_MAIL_DELETE);
    packet.write_u64(mailbox_guid);
    packet.write_u32(mail_id);
    packet.write_u32(mail_template_id);
    packet
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_test_mail_list_packet(shown_count: u8) -> Packet {
        let mut p = Packet::new(opcodes::SMSG_MAIL_LIST_RESULT);
        p.write_u32(1); // total_count
        p.write_u8(shown_count);
        for i in 0..shown_count {
            p.write_u16(0); // taille déclarée (ignorée par le parseur)
            p.write_u32(1000 + i as u32); // message_id
            p.write_u8(0); // message_type = normal
            p.write_u64(0xDEAD_BEEF); // sender_guid
            p.write_u32(0); // cod
            p.write_u32(0); // inconnu
            p.write_u32(0); // stationery_id
            p.write_u32(500); // money
            p.write_u32(0); // flags
            p.write_f32(3600.0); // expiration_time
            p.write_u32(0); // mail_template_id
            p.write_string("Sujet de test");
            p.write_string("Corps du message.");
            p.write_u8(0); // attach_count
        }
        p
    }

    #[test]
    fn parses_mail_list_with_no_attachments() {
        let packet = build_test_mail_list_packet(2);
        let list = parse_mail_list(packet).unwrap();
        assert_eq!(list.total_count, 1);
        assert_eq!(list.messages.len(), 2);
        assert_eq!(list.messages[0].message_id, 1000);
        assert_eq!(list.messages[0].subject, "Sujet de test");
        assert_eq!(list.messages[0].money, 500);
        assert!(list.messages[0].attachments.is_empty());
    }

    #[test]
    fn parses_mail_list_with_attachment() {
        let mut p = Packet::new(opcodes::SMSG_MAIL_LIST_RESULT);
        p.write_u32(1);
        p.write_u8(1);
        p.write_u16(0);
        p.write_u32(42);
        p.write_u8(0);
        p.write_u64(0x1234);
        p.write_u32(0);
        p.write_u32(0);
        p.write_u32(0);
        p.write_u32(0);
        p.write_u32(0);
        p.write_f32(0.0);
        p.write_u32(0);
        p.write_string("Colis");
        p.write_string("");
        p.write_u8(1); // attach_count
        p.write_u8(0); // slot
        p.write_u32(999); // item_guid_low
        p.write_u32(12345); // item_id
        for _ in 0..7 {
            p.write_u32(0); // enchant
            p.write_u32(0); // durée
            p.write_u32(0); // charges
        }
        p.write_u32(0); // random_property_id
        p.write_u32(0); // random_suffix
        p.write_u32(1); // stack_count
        p.write_u32(0); // charges_or_durability
        p.write_u32(0); // max_durability
        p.write_u32(0); // durabilité courante
        p.write_u8(0); // octet final

        let list = parse_mail_list(p).unwrap();
        assert_eq!(list.messages.len(), 1);
        let att = &list.messages[0].attachments[0];
        assert_eq!(att.item_guid_low, 999);
        assert_eq!(att.item_id, 12345);
        assert_eq!(att.stack_count, 1);
    }

    #[test]
    fn build_get_mail_list_writes_guid() {
        let packet = build_get_mail_list(0xABCD);
        assert_eq!(packet.opcode, opcodes::CMSG_GET_MAIL_LIST);
    }

    #[test]
    fn build_send_mail_with_attachments() {
        let packet = build_send_mail(0x1, "Ami", "Salut", "Corps", 1000, 0, &[0x111, 0x222]);
        assert_eq!(packet.opcode, opcodes::CMSG_SEND_MAIL);
    }

    #[test]
    fn le_retour_a_l_expediteur_suit_le_format_du_serveur() {
        let p = build_mail_return_to_sender(9, 8);
        assert_eq!(p.opcode, opcodes::CMSG_MAIL_RETURN_TO_SENDER);
        assert_eq!(p.data.len(), 8 + 4 + 8);
        assert_eq!(&p.data[8..12], &8u32.to_le_bytes());
        // Le contre-remboursement est le deuxieme entier apres les objets : 4 octets de plus que l'argent.
        let envoi = build_send_mail(9, "Lutop", "S", "C", 100, 2500, &[7]);
        let n = envoi.data.len();
        assert_eq!(&envoi.data[n - 8 - 1 - 4..n - 8 - 1], &2500u32.to_le_bytes());
        assert_eq!(&envoi.data[n - 8 - 1 - 8..n - 8 - 1 - 4], &100u32.to_le_bytes());
    }
}
