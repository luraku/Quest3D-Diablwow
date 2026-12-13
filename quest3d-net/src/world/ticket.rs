//! Tickets MJ (`HelpFrame`, TSK-660). Formats 3.3.5a alignes sur WoWee
//! (`chat_handler.cpp` pour la creation, `game_handler_packets.cpp` pour les
//! reponses).

use crate::packet::Packet;
use super::opcodes;

/// Etat du ticket du joueur (`SMSG_GMTICKET_GETTICKET`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TicketOuvert {
    pub texte: String,
    pub age_s: u32,
    pub attente_h: f32,
}

/// Reponses du serveur sur les tickets.
#[derive(Debug, Clone, PartialEq)]
pub enum EvenementTicket {
    /// `None` : pas de ticket ouvert.
    Ticket(Option<TicketOuvert>),
    /// File MJ ouverte (1) ou non (0), `SMSG_GMTICKET_SYSTEMSTATUS`.
    Systeme(u32),
    /// Resultat d'une creation, mise a jour ou suppression.
    Resultat { operation: &'static str, code: u32 },
}

/// Statut « ticket avec texte » de `SMSG_GMTICKET_GETTICKET`.
const STATUT_AVEC_TEXTE: u8 = 6;

/// `CMSG_GMTICKET_CREATE` : ou le ticket est ouvert, son texte, reponse voulue.
pub fn build_create(carte: u32, x: f32, y: f32, z: f32, texte: &str) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_GMTICKET_CREATE);
    p.write_u32(carte);
    p.write_f32(x);
    p.write_f32(y);
    p.write_f32(z);
    p.write_string(texte);
    p.write_u32(1);
    p.write_u8(0);
    p.write_u32(0);
    p.write_u32(0);
    p
}

pub fn build_update(texte: &str) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_GMTICKET_UPDATETEXT);
    p.write_string(texte);
    p
}

pub fn build_delete() -> Packet {
    Packet::new(opcodes::CMSG_GMTICKET_DELETETICKET)
}

pub fn build_get() -> Packet {
    Packet::new(opcodes::CMSG_GMTICKET_GETTICKET)
}

pub fn build_system_status() -> Packet {
    Packet::new(opcodes::CMSG_GMTICKET_SYSTEMSTATUS)
}

pub fn parse(opcode: u16, mut p: Packet) -> Option<EvenementTicket> {
    match opcode {
        opcodes::SMSG_GMTICKET_GETTICKET => {
            if !p.has_remaining(1) {
                return None;
            }
            if p.read_u8() != STATUT_AVEC_TEXTE || !p.has_remaining(1) {
                return Some(EvenementTicket::Ticket(None));
            }
            let texte = p.read_string();
            let age_s = if p.has_remaining(4) { p.read_u32() } else { 0 };
            if p.has_remaining(4) {
                p.read_u32();
            }
            let attente_h = if p.has_remaining(4) { p.read_f32() } else { 0.0 };
            Some(EvenementTicket::Ticket(Some(TicketOuvert { texte, age_s, attente_h })))
        }
        opcodes::SMSG_GMTICKET_SYSTEMSTATUS => p.has_remaining(4).then(|| EvenementTicket::Systeme(p.read_u32())),
        opcodes::SMSG_GMTICKET_CREATE | opcodes::SMSG_GMTICKET_UPDATETEXT | opcodes::SMSG_GMTICKET_DELETETICKET => {
            let operation = match opcode {
                opcodes::SMSG_GMTICKET_CREATE => "creation",
                opcodes::SMSG_GMTICKET_UPDATETEXT => "mise a jour",
                _ => "suppression",
            };
            p.has_remaining(4).then(|| EvenementTicket::Resultat { operation, code: p.read_u32() })
        }
        _ => None,
    }
}

/// TSK-993 suite 2 : `CMSG_GMSURVEY_SUBMIT` (`HandleGMSurveySubmit` d'AzerothCore) : numero de
/// l'enquete, jusqu'a dix reponses `(question, note, commentaire)` closes par une question 0, puis
/// le commentaire general.
pub fn build_survey_submit(enquete: u32, reponses: &[(u32, u8, String)], commentaire: &str) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_GMSURVEY_SUBMIT);
    p.write_u32(enquete);
    for (question, note, texte) in reponses.iter().filter(|r| r.0 != 0).take(10) {
        p.write_u32(*question);
        p.write_u8(*note);
        p.write_string(texte);
    }
    if reponses.iter().filter(|r| r.0 != 0).count() < 10 {
        p.write_u32(0);
    }
    p.write_string(commentaire);
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-993 suite 2 : l'enquete se relit dans l'ordre du serveur.
    #[test]
    fn l_enquete_mj_s_ecrit_comme_le_serveur_la_lit() {
        let p = build_survey_submit(3, &[(10, 5, "bien".into()), (11, 2, String::new())], "merci");
        let mut r = Packet::with_data(p.opcode, p.data);
        assert_eq!(r.opcode, opcodes::CMSG_GMSURVEY_SUBMIT);
        assert_eq!(r.read_u32(), 3);
        assert_eq!((r.read_u32(), r.read_u8(), r.read_string()), (10, 5, "bien".to_string()));
        assert_eq!((r.read_u32(), r.read_u8(), r.read_string()), (11, 2, String::new()));
        assert_eq!(r.read_u32(), 0, "fin des reponses");
        assert_eq!(r.read_string(), "merci");
        assert!(!r.has_remaining(1));
    }

    #[test]
    fn un_ticket_ouvert_rend_son_texte() {
        let mut p = Packet::new(opcodes::SMSG_GMTICKET_GETTICKET);
        p.write_u8(STATUT_AVEC_TEXTE);
        p.write_string("coince");
        p.write_u32(90);
        p.write_u32(0);
        p.write_f32(1.5);
        let e = parse(opcodes::SMSG_GMTICKET_GETTICKET, Packet::with_data(p.opcode, p.data));
        assert_eq!(e, Some(EvenementTicket::Ticket(Some(TicketOuvert { texte: "coince".into(), age_s: 90, attente_h: 1.5 }))));
    }

    #[test]
    fn pas_de_ticket() {
        let mut p = Packet::new(opcodes::SMSG_GMTICKET_GETTICKET);
        p.write_u8(10);
        assert_eq!(parse(opcodes::SMSG_GMTICKET_GETTICKET, Packet::with_data(p.opcode, p.data)), Some(EvenementTicket::Ticket(None)));
    }
}
