//! Liste d'amis, liste d'ignores et recherche « Qui » (`FriendsFrame`,
//! TSK-658). Formats 3.3.5a alignes sur WoWee (`world_packets_social.cpp`,
//! `social_handler.cpp`) et AzerothCore (`SocialMgr`).

use crate::packet::Packet;
use super::opcodes;

/// Drapeaux d'un contact (`SMSG_CONTACT_LIST`).
pub const CONTACT_AMI: u32 = 0x1;
pub const CONTACT_IGNORE: u32 = 0x2;

/// Un contact : ami ou ignore. `statut` 0 = hors ligne.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Contact {
    pub guid: u64,
    pub drapeaux: u32,
    pub note: String,
    pub statut: u8,
    pub zone: u32,
    pub niveau: u32,
    pub classe: u32,
}

/// `SMSG_CONTACT_LIST` : la liste entiere, envoyee a la connexion et sur
/// `CMSG_CONTACT_LIST`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ListeDeContacts {
    pub masque: u32,
    pub contacts: Vec<Contact>,
}

/// Resultats de `SMSG_FRIEND_STATUS` (`FriendsResult` d'AzerothCore).
pub mod resultat_ami {
    pub const DB_ERROR: u8 = 0x00;
    pub const LIST_FULL: u8 = 0x01;
    pub const ONLINE: u8 = 0x02;
    pub const OFFLINE: u8 = 0x03;
    pub const NOT_FOUND: u8 = 0x04;
    pub const REMOVED: u8 = 0x05;
    pub const ADDED_ONLINE: u8 = 0x06;
    pub const ADDED_OFFLINE: u8 = 0x07;
    pub const ALREADY: u8 = 0x08;
    pub const SELF: u8 = 0x09;
    pub const ENEMY: u8 = 0x0A;
    pub const IGNORE_FULL: u8 = 0x0B;
    pub const IGNORE_SELF: u8 = 0x0C;
    pub const IGNORE_NOT_FOUND: u8 = 0x0D;
    pub const IGNORE_ALREADY: u8 = 0x0E;
    pub const IGNORE_ADDED: u8 = 0x0F;
    pub const IGNORE_REMOVED: u8 = 0x10;
}

/// `SMSG_FRIEND_STATUS` : un changement sur un contact.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StatutAmi {
    pub resultat: u8,
    pub guid: u64,
    pub note: Option<String>,
    pub statut: u8,
    pub zone: u32,
    pub niveau: u32,
    pub classe: u32,
}

/// Une ligne de `SMSG_WHO`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct JoueurTrouve {
    pub nom: String,
    pub guilde: String,
    pub niveau: u32,
    pub classe: u32,
    pub race: u32,
    pub zone: u32,
}

/// `SMSG_WHO` : resultats affiches et nombre total en ligne.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ResultatQui {
    pub total: u32,
    pub joueurs: Vec<JoueurTrouve>,
}

pub fn build_contact_list() -> Packet {
    let mut p = Packet::new(opcodes::CMSG_CONTACT_LIST);
    // Le client demande amis et ignores.
    p.write_u32(CONTACT_AMI | CONTACT_IGNORE);
    p
}

pub fn build_add_friend(nom: &str, note: &str) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_ADD_FRIEND);
    p.write_string(nom);
    p.write_string(note);
    p
}

pub fn build_del_friend(guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_DEL_FRIEND);
    p.write_u64(guid);
    p
}

/// `CMSG_SET_CONTACT_NOTES` : GUID du contact puis texte (`HandleSetContactNotesOpcode`).
pub fn build_set_contact_notes(guid: u64, note: &str) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_SET_CONTACT_NOTES);
    p.write_u64(guid);
    p.write_string(note);
    p
}

pub fn build_add_ignore(nom: &str) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_ADD_IGNORE);
    p.write_string(nom);
    p
}

pub fn build_del_ignore(guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_DEL_IGNORE);
    p.write_u64(guid);
    p
}

/// `CMSG_WHO` : bornes de niveau, filtres de nom et de guilde, masques de
/// race et de classe (0 = tous), pas de zone, un texte libre au plus.
pub fn build_who(niveau_min: u32, niveau_max: u32, nom: &str, guilde: &str, texte: &str) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_WHO);
    p.write_u32(niveau_min);
    p.write_u32(niveau_max);
    p.write_string(nom);
    p.write_string(guilde);
    p.write_u32(0xFFFF_FFFF);
    p.write_u32(0xFFFF_FFFF);
    p.write_u32(0);
    if texte.is_empty() {
        p.write_u32(0);
    } else {
        p.write_u32(1);
        p.write_string(texte);
    }
    p
}

pub fn parse_contact_list(mut p: Packet) -> Option<ListeDeContacts> {
    if !p.has_remaining(8) {
        return None;
    }
    let masque = p.read_u32();
    let n = p.read_u32();
    let mut contacts = Vec::new();
    for _ in 0..n {
        if !p.has_remaining(12) {
            break;
        }
        let guid = p.read_u64();
        let drapeaux = p.read_u32();
        let note = p.read_string();
        let mut c = Contact { guid, drapeaux, note, ..Default::default() };
        if drapeaux & CONTACT_AMI != 0 {
            if !p.has_remaining(1) {
                break;
            }
            c.statut = p.read_u8();
            if c.statut != 0 && p.has_remaining(12) {
                c.zone = p.read_u32();
                c.niveau = p.read_u32();
                c.classe = p.read_u32();
            }
        }
        contacts.push(c);
    }
    Some(ListeDeContacts { masque, contacts })
}

/// Le corps depend du resultat, en deux blocs successifs (cf. WoWee
/// `FriendStatusParser::parse`) : la note pour un ajout, puis statut, zone,
/// niveau et classe pour un ami en ligne.
pub fn parse_friend_status(mut p: Packet) -> Option<StatutAmi> {
    use resultat_ami::*;
    if !p.has_remaining(9) {
        return None;
    }
    let resultat = p.read_u8();
    let guid = p.read_u64();
    let mut s = StatutAmi { resultat, guid, ..Default::default() };
    if matches!(resultat, ADDED_ONLINE | ADDED_OFFLINE) && p.has_remaining(1) {
        s.note = Some(p.read_string());
    }
    if matches!(resultat, ADDED_ONLINE | ONLINE) && p.has_remaining(13) {
        s.statut = p.read_u8();
        s.zone = p.read_u32();
        s.niveau = p.read_u32();
        s.classe = p.read_u32();
    }
    Some(s)
}

pub fn parse_who(mut p: Packet) -> Option<ResultatQui> {
    if !p.has_remaining(8) {
        return None;
    }
    let affiches = p.read_u32();
    let total = p.read_u32();
    let mut joueurs = Vec::new();
    for _ in 0..affiches {
        if !p.has_remaining(1) {
            break;
        }
        let nom = p.read_string();
        let guilde = p.read_string();
        if !p.has_remaining(13) {
            break;
        }
        let niveau = p.read_u32();
        let classe = p.read_u32();
        let race = p.read_u32();
        let _sexe = p.read_u8();
        let zone = if p.has_remaining(4) { p.read_u32() } else { 0 };
        joueurs.push(JoueurTrouve { nom, guilde, niveau, classe, race, zone });
    }
    Some(ResultatQui { total, joueurs })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paquet(op: u16, f: impl FnOnce(&mut Packet)) -> Packet {
        let mut p = Packet::new(op);
        f(&mut p);
        Packet::with_data(op, p.data)
    }

    #[test]
    fn une_liste_d_un_ami_en_ligne_et_d_un_ignore() {
        let p = paquet(opcodes::SMSG_CONTACT_LIST, |p| {
            p.write_u32(7);
            p.write_u32(2);
            p.write_u64(0x10);
            p.write_u32(CONTACT_AMI);
            p.write_string("tank");
            p.write_u8(1);
            p.write_u32(12);
            p.write_u32(20);
            p.write_u32(1);
            p.write_u64(0x11);
            p.write_u32(CONTACT_IGNORE);
            p.write_string("");
        });
        let l = parse_contact_list(p).expect("liste lisible");
        assert_eq!(l.contacts.len(), 2);
        assert_eq!((l.contacts[0].statut, l.contacts[0].zone, l.contacts[0].niveau), (1, 12, 20));
        assert_eq!(l.contacts[1].drapeaux, CONTACT_IGNORE);
    }

    #[test]
    fn un_ami_ajoute_en_ligne_porte_sa_note_puis_sa_position() {
        let p = paquet(opcodes::SMSG_FRIEND_STATUS, |p| {
            p.write_u8(resultat_ami::ADDED_ONLINE);
            p.write_u64(0x10);
            p.write_string("note");
            p.write_u8(1);
            p.write_u32(12);
            p.write_u32(20);
            p.write_u32(1);
        });
        let s = parse_friend_status(p).unwrap();
        assert_eq!(s.note.as_deref(), Some("note"));
        assert_eq!((s.zone, s.niveau, s.classe), (12, 20, 1));
    }

    #[test]
    fn une_recherche_qui_rend_ses_joueurs() {
        let p = paquet(opcodes::SMSG_WHO, |p| {
            p.write_u32(1);
            p.write_u32(5);
            p.write_string("Locki");
            p.write_string("");
            p.write_u32(20);
            p.write_u32(1);
            p.write_u32(1);
            p.write_u8(0);
            p.write_u32(12);
        });
        let r = parse_who(p).unwrap();
        assert_eq!(r.total, 5);
        assert_eq!(r.joueurs[0].nom, "Locki");
        assert_eq!(r.joueurs[0].zone, 12);
    }

    #[test]
    fn la_note_d_un_contact_part_comme_le_serveur_la_lit() {
        let p = build_set_contact_notes(7, "tank");
        assert_eq!((p.opcode, p.data.as_slice()), (opcodes::CMSG_SET_CONTACT_NOTES, &[7, 0, 0, 0, 0, 0, 0, 0, b't', b'a', b'n', b'k', 0][..]));
    }
}
