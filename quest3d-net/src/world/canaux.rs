//! TSK-950 -- canaux de discussion (3.3.5a) : avis du serveur (`SMSG_CHANNEL_NOTIFY`), liste des
//! membres, nombre de membres, et les ordres du joueur. Formats d'AzerothCore
//! (`Channel.cpp` : `MakeNotifyPacket` et freres, `ChannelHandler.cpp`).

use crate::packet::Packet;
use crate::world::opcodes;

/// Les genres d'avis (`ChatNotify` d'AzerothCore), dans l'ordre du protocole.
pub const GENRES_D_AVIS: [&str; 36] = [
    "JOINED", "LEFT", "YOU_JOINED", "YOU_LEFT", "WRONG_PASSWORD", "NOT_MEMBER", "NOT_MODERATOR",
    "PASSWORD_CHANGED", "OWNER_CHANGED", "PLAYER_NOT_FOUND", "NOT_OWNER", "CHANNEL_OWNER",
    "MODE_CHANGE", "ANNOUNCEMENTS_ON", "ANNOUNCEMENTS_OFF", "MODERATION_ON", "MODERATION_OFF",
    "MUTED", "PLAYER_KICKED", "BANNED", "PLAYER_BANNED", "PLAYER_UNBANNED", "PLAYER_NOT_BANNED",
    "PLAYER_ALREADY_MEMBER", "INVITE", "INVITE_WRONG_FACTION", "WRONG_FACTION", "INVALID_NAME",
    "NOT_MODERATED", "PLAYER_INVITED", "PLAYER_INVITE_BANNED", "THROTTLED", "NOT_IN_AREA",
    "NOT_IN_LFG", "VOICE_ON", "VOICE_OFF",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EvenementCanal {
    /// `SMSG_CHANNEL_NOTIFY` : `genre` (indice de `GENRES_D_AVIS`), canal, puis selon le genre un
    /// joueur (`guid`), un second (`guid2` : l'auteur d'une expulsion), un nom, l'id de canal
    /// (`YOU_JOINED` / `YOU_LEFT`), des drapeaux (`YOU_JOINED`, `MODE_CHANGE`).
    Avis { genre: u8, canal: String, guid: Option<u64>, guid2: Option<u64>, nom: Option<String>, id: u32, drapeaux: u8 },
    /// `SMSG_CHANNEL_LIST` : membres (GUID, drapeaux de membre).
    Liste { canal: String, drapeaux: u8, membres: Vec<(u64, u8)> },
    /// `SMSG_CHANNEL_MEMBER_COUNT`.
    NombreDeMembres { canal: String, drapeaux: u8, nombre: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OrdreCanal {
    /// `CMSG_JOIN_CHANNEL` : `id` de `ChatChannels.dbc` (0 pour un canal libre), nom, mot de passe.
    Rejoindre { id: u32, nom: String, mot_de_passe: String },
    Quitter(String),
    Lister(String),
    MotDePasse { canal: String, mot_de_passe: String },
    Proprietaire(String),
    DefinirProprietaire { canal: String, joueur: String },
    Moderateur { canal: String, joueur: String },
    Demoderateur { canal: String, joueur: String },
    Muet { canal: String, joueur: String },
    NonMuet { canal: String, joueur: String },
    Inviter { canal: String, joueur: String },
    Expulser { canal: String, joueur: String },
    Bannir { canal: String, joueur: String },
    Debannir { canal: String, joueur: String },
    Annonces(String),
    Moderer(String),
    NombreDeMembres(String),
}

pub const OPCODES_CANAUX: &[u16] = &[opcodes::SMSG_CHANNEL_NOTIFY, opcodes::SMSG_CHANNEL_LIST, opcodes::SMSG_CHANNEL_MEMBER_COUNT];

fn chaine(p: &mut Packet) -> Option<String> {
    p.has_data().then(|| p.read_string())
}

pub fn parse_canal(opcode: u16, mut p: Packet) -> Option<EvenementCanal> {
    match opcode {
        opcodes::SMSG_CHANNEL_NOTIFY => {
            if !p.has_remaining(1) {
                return None;
            }
            let genre = p.read_u8();
            let canal = chaine(&mut p)?;
            let mut ev = EvenementCanal::Avis { genre, canal, guid: None, guid2: None, nom: None, id: 0, drapeaux: 0 };
            let EvenementCanal::Avis { guid, guid2, nom, id, drapeaux, .. } = &mut ev else { unreachable!() };
            let u64_a = |p: &mut Packet| p.has_remaining(8).then(|| p.read_u64());
            match genre {
                0x00 | 0x01 | 0x07 | 0x08 | 0x0D | 0x0E | 0x0F | 0x10 | 0x18 | 0x22 | 0x23 => *guid = u64_a(&mut p),
                0x02 => {
                    if p.has_remaining(9) {
                        *drapeaux = p.read_u8();
                        *id = p.read_u32();
                    }
                }
                0x03 => {
                    if p.has_remaining(4) {
                        *id = p.read_u32();
                    }
                }
                0x0B | 0x09 | 0x16 | 0x17 | 0x1D | 0x1E => *nom = chaine(&mut p),
                0x0C => {
                    *guid = u64_a(&mut p);
                    if p.has_remaining(2) {
                        let _ancien = p.read_u8();
                        *drapeaux = p.read_u8();
                    }
                }
                0x12 | 0x14 | 0x15 => {
                    *guid = u64_a(&mut p);
                    *guid2 = u64_a(&mut p);
                }
                _ => {}
            }
            Some(ev)
        }
        opcodes::SMSG_CHANNEL_LIST => {
            if !p.has_remaining(1) {
                return None;
            }
            let _genre = p.read_u8();
            let canal = chaine(&mut p)?;
            if !p.has_remaining(5) {
                return None;
            }
            let drapeaux = p.read_u8();
            let n = p.read_u32() as usize;
            let mut membres = Vec::with_capacity(n.min(512));
            for _ in 0..n {
                if !p.has_remaining(9) {
                    break;
                }
                membres.push((p.read_u64(), p.read_u8()));
            }
            Some(EvenementCanal::Liste { canal, drapeaux, membres })
        }
        opcodes::SMSG_CHANNEL_MEMBER_COUNT => {
            let canal = chaine(&mut p)?;
            if !p.has_remaining(5) {
                return None;
            }
            Some(EvenementCanal::NombreDeMembres { canal, drapeaux: p.read_u8(), nombre: p.read_u32() })
        }
        _ => None,
    }
}

pub fn construire_ordre_canal(ordre: &OrdreCanal) -> Packet {
    use OrdreCanal as O;
    let nom_et_joueur = |opcode: u16, canal: &str, joueur: &str| {
        let mut p = Packet::new(opcode);
        p.write_string(canal);
        p.write_string(joueur);
        p
    };
    let nom_seul = |opcode: u16, canal: &str| {
        let mut p = Packet::new(opcode);
        p.write_string(canal);
        p
    };
    match ordre {
        O::Rejoindre { id, nom, mot_de_passe } => {
            let mut p = Packet::new(opcodes::CMSG_JOIN_CHANNEL);
            p.write_u32(*id);
            p.write_u8(0);
            p.write_u8(0);
            p.write_string(nom);
            p.write_string(mot_de_passe);
            p
        }
        O::Quitter(nom) => {
            let mut p = Packet::new(opcodes::CMSG_LEAVE_CHANNEL);
            p.write_u32(0);
            p.write_string(nom);
            p
        }
        O::Lister(nom) => nom_seul(opcodes::CMSG_CHANNEL_LIST, nom),
        O::MotDePasse { canal, mot_de_passe } => nom_et_joueur(opcodes::CMSG_CHANNEL_PASSWORD, canal, mot_de_passe),
        O::Proprietaire(nom) => nom_seul(opcodes::CMSG_CHANNEL_OWNER, nom),
        O::DefinirProprietaire { canal, joueur } => nom_et_joueur(opcodes::CMSG_CHANNEL_SET_OWNER, canal, joueur),
        O::Moderateur { canal, joueur } => nom_et_joueur(opcodes::CMSG_CHANNEL_MODERATOR, canal, joueur),
        O::Demoderateur { canal, joueur } => nom_et_joueur(opcodes::CMSG_CHANNEL_UNMODERATOR, canal, joueur),
        O::Muet { canal, joueur } => nom_et_joueur(opcodes::CMSG_CHANNEL_MUTE, canal, joueur),
        O::NonMuet { canal, joueur } => nom_et_joueur(opcodes::CMSG_CHANNEL_UNMUTE, canal, joueur),
        O::Inviter { canal, joueur } => nom_et_joueur(opcodes::CMSG_CHANNEL_INVITE, canal, joueur),
        O::Expulser { canal, joueur } => nom_et_joueur(opcodes::CMSG_CHANNEL_KICK, canal, joueur),
        O::Bannir { canal, joueur } => nom_et_joueur(opcodes::CMSG_CHANNEL_BAN, canal, joueur),
        O::Debannir { canal, joueur } => nom_et_joueur(opcodes::CMSG_CHANNEL_UNBAN, canal, joueur),
        O::Annonces(nom) => nom_seul(opcodes::CMSG_CHANNEL_ANNOUNCEMENTS, nom),
        O::Moderer(nom) => nom_seul(opcodes::CMSG_CHANNEL_MODERATE, nom),
        O::NombreDeMembres(nom) => nom_seul(opcodes::CMSG_GET_CHANNEL_MEMBER_COUNT, nom),
    }
}

/// `CMSG_TEXT_EMOTE` : emote textuelle (`EmotesText.dbc`), numero d'emote, cible (0 sans cible).
pub fn construire_emote_textuelle(emote_texte: u32, emote: u32, cible: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_TEXT_EMOTE);
    p.write_u32(emote_texte);
    p.write_u32(emote);
    p.write_u64(cible);
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avis_de_canal_et_liste() {
        let mut p = Packet::new(opcodes::SMSG_CHANNEL_NOTIFY);
        p.write_u8(0x02);
        p.write_string("General - Foret d'Elwynn");
        p.write_u8(0x11);
        p.write_u32(1);
        p.write_u32(0);
        assert_eq!(
            parse_canal(opcodes::SMSG_CHANNEL_NOTIFY, p),
            Some(EvenementCanal::Avis { genre: 2, canal: "General - Foret d'Elwynn".into(), guid: None, guid2: None, nom: None, id: 1, drapeaux: 0x11 })
        );
        let mut p = Packet::new(opcodes::SMSG_CHANNEL_NOTIFY);
        p.write_u8(0x12);
        p.write_string("Amis");
        p.write_u64(5);
        p.write_u64(6);
        assert_eq!(
            parse_canal(opcodes::SMSG_CHANNEL_NOTIFY, p),
            Some(EvenementCanal::Avis { genre: 0x12, canal: "Amis".into(), guid: Some(5), guid2: Some(6), nom: None, id: 0, drapeaux: 0 })
        );
        let mut p = Packet::new(opcodes::SMSG_CHANNEL_LIST);
        p.write_u8(1);
        p.write_string("Amis");
        p.write_u8(0);
        p.write_u32(2);
        p.write_u64(5);
        p.write_u8(1);
        p.write_u64(6);
        p.write_u8(0);
        assert_eq!(parse_canal(opcodes::SMSG_CHANNEL_LIST, p), Some(EvenementCanal::Liste { canal: "Amis".into(), drapeaux: 0, membres: vec![(5, 1), (6, 0)] }));
        let p = construire_ordre_canal(&OrdreCanal::Rejoindre { id: 1, nom: "General - X".into(), mot_de_passe: String::new() });
        assert_eq!(p.opcode, opcodes::CMSG_JOIN_CHANNEL);
        assert_eq!(&p.data[0..6], &[1, 0, 0, 0, 0, 0]);
        assert_eq!(construire_emote_textuelle(101, 0xFFFF_FFFF, 7).data.len(), 16);
    }
}
