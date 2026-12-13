//! TSK-105 — Messages de chat (SMSG_MESSAGECHAT 0x096 et CMSG_MESSAGECHAT 0x095).

use crate::packet::Packet;
use super::opcodes;

// Numerotation 3.3.5a (`ChatMsg`, cf. WoWee `world_packets.hpp` `ChatType`).
// La table precedente etait celle de vanilla 1.12 (SAY = 0) : un message dit
// partait en type 0, soit `SYSTEM` pour AzerothCore, qui le jetait sans rien
// dire, et un message systeme recu s'affichait comme un message dit (TSK-675).
pub const CHAT_MSG_SYSTEM: u8 = 0x00;
pub const CHAT_MSG_SAY: u8 = 0x01;
pub const CHAT_MSG_PARTY: u8 = 0x02;
pub const CHAT_MSG_RAID: u8 = 0x03;
pub const CHAT_MSG_GUILD: u8 = 0x04;
pub const CHAT_MSG_OFFICER: u8 = 0x05;
pub const CHAT_MSG_YELL: u8 = 0x06;
pub const CHAT_MSG_WHISPER: u8 = 0x07;
pub const CHAT_MSG_WHISPER_FOREIGN: u8 = 0x08;
pub const CHAT_MSG_WHISPER_INFORM: u8 = 0x09;
pub const CHAT_MSG_EMOTE: u8 = 0x0A;
pub const CHAT_MSG_TEXT_EMOTE: u8 = 0x0B;
pub const CHAT_MSG_MONSTER_SAY: u8 = 0x0C;
pub const CHAT_MSG_MONSTER_PARTY: u8 = 0x0D;
pub const CHAT_MSG_MONSTER_YELL: u8 = 0x0E;
pub const CHAT_MSG_MONSTER_WHISPER: u8 = 0x0F;
pub const CHAT_MSG_MONSTER_EMOTE: u8 = 0x10;
pub const CHAT_MSG_CHANNEL: u8 = 0x11;
pub const CHAT_MSG_AFK: u8 = 0x17;
pub const CHAT_MSG_DND: u8 = 0x18;
pub const CHAT_MSG_RAID_LEADER: u8 = 0x27;
pub const CHAT_MSG_RAID_WARNING: u8 = 0x28;
pub const CHAT_MSG_BATTLEGROUND: u8 = 0x2C;
pub const CHAT_MSG_BATTLEGROUND_LEADER: u8 = 0x2D;
pub const CHAT_MSG_PARTY_LEADER: u8 = 0x33;
pub const CHAT_MSG_RAID_BOSS_EMOTE: u8 = 0x29;
pub const CHAT_MSG_RAID_BOSS_WHISPER: u8 = 0x2A;

/// Structure représentant un message de chat reçu ou émis
#[derive(Debug, Clone)]
pub struct ChatMessage {
    pub chat_type: u8,
    pub language: u32,
    pub sender_guid: u64,
    pub sender_name: Option<String>,
    pub channel_name: Option<String>,
    pub text: String,
    pub tag: u8,
}

/// Parse un paquet SMSG_MESSAGECHAT reçu du serveur
pub fn parse_message_chat(packet: &Packet) -> Option<ChatMessage> {
    let data = &packet.data;
    if data.len() < 13 {
        return None;
    }

    let mut cursor = 0;
    let chat_type = data[cursor];
    cursor += 1;

    let language = u32::from_le_bytes(data[cursor..cursor + 4].try_into().ok()?);
    cursor += 4;

    let sender_guid = u64::from_le_bytes(data[cursor..cursor + 8].try_into().ok()?);
    cursor += 8;

    // Flags (u32)
    if cursor + 4 <= data.len() {
        cursor += 4;
    }

    // Les types `MONSTER_*` portent le nom de l'emetteur, puis la cible et,
    // si elle n'est pas un joueur, son nom (WoWee `MessageChatParser::parse`).
    // Ils n'ont pas le GUID de cible generique lu plus bas.
    let est_monstre = matches!(
        chat_type,
        CHAT_MSG_MONSTER_SAY
            | CHAT_MSG_MONSTER_PARTY
            | CHAT_MSG_MONSTER_YELL
            | CHAT_MSG_MONSTER_WHISPER
            | CHAT_MSG_MONSTER_EMOTE
            | CHAT_MSG_RAID_BOSS_EMOTE
            | CHAT_MSG_RAID_BOSS_WHISPER
    );
    let mut sender_name = None;
    if est_monstre {
        let lire_nom = |cursor: &mut usize| -> Option<String> {
            let n = u32::from_le_bytes(data.get(*cursor..*cursor + 4)?.try_into().ok()?) as usize;
            *cursor += 4;
            let octets = data.get(*cursor..*cursor + n)?;
            *cursor += n;
            Some(String::from_utf8_lossy(octets).trim_end_matches('\0').to_string())
        };
        sender_name = Some(lire_nom(&mut cursor)?);
        let cible = u64::from_le_bytes(data.get(cursor..cursor + 8)?.try_into().ok()?);
        cursor += 8;
        if cible != 0 && (cible >> 48) != 0 {
            lire_nom(&mut cursor)?;
        }
    }

    // Nom de canal si CHAT_MSG_CHANNEL
    let mut channel_name = None;
    if chat_type == CHAT_MSG_CHANNEL {
        let mut end = cursor;
        while end < data.len() && data[end] != 0 {
            end += 1;
        }
        if end <= data.len() {
            channel_name = Some(String::from_utf8_lossy(&data[cursor..end]).to_string());
            cursor = (end + 1).min(data.len());
        }
    }

    // Target GUID (u64)
    if !est_monstre && cursor + 8 <= data.len() {
        cursor += 8;
    }

    // Longueur du message (u32)
    if cursor + 4 > data.len() {
        return None;
    }
    let msg_len = u32::from_le_bytes(data[cursor..cursor + 4].try_into().ok()?) as usize;
    cursor += 4;

    if cursor + msg_len > data.len() {
        return None;
    }
    let text = String::from_utf8_lossy(&data[cursor..cursor + msg_len]).trim_end_matches('\0').to_string();
    cursor += msg_len;

    let tag = if cursor < data.len() { data[cursor] } else { 0 };

    Some(ChatMessage {
        chat_type,
        language,
        sender_guid,
        sender_name,
        channel_name,
        text,
        tag,
    })
}

/// TSK-993 -- `SMSG_GM_MESSAGECHAT` : comme `SMSG_MESSAGECHAT`, avec le nom de l'emetteur
/// (`u32` longueur + chaine) apres les drapeaux ; le message porte l'etiquette MJ.
pub const CHAT_TAG_GM: u8 = 0x04;

pub fn parse_gm_message_chat(packet: &Packet) -> Option<ChatMessage> {
    let data = &packet.data;
    if data.len() < 17 {
        return None;
    }
    let chat_type = data[0];
    let est_monstre = matches!(
        chat_type,
        CHAT_MSG_MONSTER_SAY | CHAT_MSG_MONSTER_PARTY | CHAT_MSG_MONSTER_YELL | CHAT_MSG_MONSTER_WHISPER | CHAT_MSG_MONSTER_EMOTE | CHAT_MSG_RAID_BOSS_EMOTE | CHAT_MSG_RAID_BOSS_WHISPER
    );
    if est_monstre {
        return parse_message_chat(packet).map(|mut m| {
            m.tag |= CHAT_TAG_GM;
            m
        });
    }
    // type (1), langue (4), GUID (8), drapeaux (4), puis la longueur du nom.
    if data.len() < 21 {
        return None;
    }
    let n = u32::from_le_bytes(data[17..21].try_into().ok()?) as usize;
    let octets = data.get(21..21 + n)?;
    let nom = String::from_utf8_lossy(octets).trim_end_matches('\0').to_string();
    let mut reste = data[..17].to_vec();
    reste.extend_from_slice(&data[21 + n..]);
    let mut m = parse_message_chat(&Packet::with_data(packet.opcode, reste))?;
    m.sender_name = Some(nom);
    m.tag |= CHAT_TAG_GM;
    Some(m)
}

/// `SMSG_GM_MESSAGECHAT` d'un MJ (serveur local, tests) : type, langue, GUID, drapeaux, nom, cible, texte, etiquette.
pub fn build_gm_message_chat(chat_type: u8, sender_guid: u64, nom: &str, text: &str) -> Packet {
    let mut p = Packet::new(crate::world::opcodes::SMSG_GM_MESSAGECHAT);
    p.write_u8(chat_type);
    p.write_u32(0);
    p.write_u64(sender_guid);
    p.write_u32(0);
    p.write_u32(nom.len() as u32 + 1);
    p.write_string(nom);
    p.write_u64(0);
    p.write_u32(text.len() as u32 + 1);
    p.write_string(text);
    p.write_u8(CHAT_TAG_GM);
    p
}

/// Construit un paquet CMSG_MESSAGECHAT pour envoyer un message au serveur
pub fn build_message_chat(chat_type: u32, language: u32, target: Option<&str>, text: &str) -> Packet {
    let mut data = Vec::with_capacity(32 + text.len());
    data.extend_from_slice(&chat_type.to_le_bytes());
    data.extend_from_slice(&language.to_le_bytes());

    if let Some(t) = target {
        data.extend_from_slice(t.as_bytes());
        data.push(0);
    }

    data.extend_from_slice(text.as_bytes());
    data.push(0);

    Packet::with_data(opcodes::CMSG_MESSAGECHAT, data)
}

#[cfg(test)]
mod tests_types_3_3_5 {
    use super::*;

    fn paquet(octets: Vec<u8>) -> Packet {
        Packet::with_data(opcodes::SMSG_MESSAGECHAT, octets)
    }

    fn entete(chat_type: u8) -> Vec<u8> {
        let mut d = vec![chat_type];
        d.extend_from_slice(&7u32.to_le_bytes());
        d.extend_from_slice(&0x42u64.to_le_bytes());
        d.extend_from_slice(&0u32.to_le_bytes());
        d
    }

    fn texte(d: &mut Vec<u8>, t: &str) {
        d.extend_from_slice(&((t.len() + 1) as u32).to_le_bytes());
        d.extend_from_slice(t.as_bytes());
        d.push(0);
        d.push(0);
    }

    /// Un message dit part en type 1 : en 3.3.5a, 0 est `SYSTEM`.
    #[test]
    fn un_message_dit_part_en_type_1() {
        let p = build_message_chat(CHAT_MSG_SAY as u32, 7, None, "salut");
        assert_eq!(p.data[0], 1);
    }

    #[test]
    fn un_cri_de_monstre_porte_le_nom_de_l_emetteur() {
        let mut d = entete(CHAT_MSG_MONSTER_YELL);
        d.extend_from_slice(&4u32.to_le_bytes());
        d.extend_from_slice(b"Hogg");
        d.extend_from_slice(&0u64.to_le_bytes());
        texte(&mut d, "Grrr");
        let m = parse_message_chat(&paquet(d)).expect("paquet lisible");
        assert_eq!(m.sender_name.as_deref(), Some("Hogg"));
        assert_eq!(m.text, "Grrr");
    }

    #[test]
    fn un_message_dit_se_lit_toujours() {
        let mut d = entete(CHAT_MSG_SAY);
        d.extend_from_slice(&0x42u64.to_le_bytes());
        texte(&mut d, "bonjour");
        let m = parse_message_chat(&paquet(d)).expect("paquet lisible");
        assert_eq!(m.chat_type, CHAT_MSG_SAY);
        assert_eq!(m.text, "bonjour");
    }
}
