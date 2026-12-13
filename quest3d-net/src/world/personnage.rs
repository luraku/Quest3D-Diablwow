//! TSK-998 -- services de personnage a l'ecran de selection (renommage, personnalisation payante,
//! changement de faction ou de race) et noms declines en jeu.
//!
//! Formats AzerothCore 3.3.5a : `CMSG_CHAR_RENAME` (GUID, nom) -> `SMSG_CHAR_RENAME` (code ; succes :
//! GUID, nom) ; `CMSG_CHAR_CUSTOMIZE` (GUID, nom, sexe, peau, visage, coiffure, couleur, pilosite) ->
//! `SMSG_CHAR_CUSTOMIZE` (code ; succes : GUID, nom, sexe, peau, visage, coiffure, couleur, pilosite) ;
//! `CMSG_CHAR_FACTION_CHANGE` / `CMSG_CHAR_RACE_CHANGE` (GUID, nom, sexe, peau, couleur, coiffure,
//! pilosite, visage, race) -> `SMSG_CHAR_FACTION_CHANGE` (code ; succes : GUID, nom, sexe, peau, visage,
//! coiffure, couleur, pilosite, race) ; `CMSG_SET_PLAYER_DECLINED_NAMES` (GUID, cinq chaines) ->
//! `SMSG_SET_PLAYER_DECLINED_NAMES_RESULT` (resultat u32, GUID).

use crate::packet::Packet;
use crate::world::opcodes;

/// `ResponseCodes` utiles ici.
pub const REPONSE_SUCCES: u8 = 0x00;
pub const CREATION_ERREUR: u8 = 0x30;
pub const NOM_DEJA_PRIS: u8 = 0x32;
pub const NOM_ECHEC: u8 = 0x58;
pub const NOM_VIDE: u8 = 0x59;
pub const NOM_TROP_COURT: u8 = 0x5A;
pub const NOM_TROP_LONG: u8 = 0x5B;
pub const NOM_CARACTERE_INVALIDE: u8 = 0x5C;
/// Drapeaux de `SMSG_CHAR_ENUM` : personnage a renommer ; services payants disponibles.
pub const DRAPEAU_RENOMMAGE: u32 = 0x4000;
pub const PERSONNALISATION_APPARENCE: u32 = 0x0000_0001;
pub const PERSONNALISATION_FACTION: u32 = 0x0001_0000;
pub const PERSONNALISATION_RACE: u32 = 0x0010_0000;
/// Resultat de `SMSG_SET_PLAYER_DECLINED_NAMES_RESULT`.
pub const NOMS_DECLINES_OK: u32 = 0;
pub const NOMS_DECLINES_REFUSES: u32 = 1;

/// Apparence demandee ou confirmee : sexe, peau, visage, coiffure, couleur, pilosite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Apparence {
    pub sexe: u8,
    pub peau: u8,
    pub visage: u8,
    pub coiffure: u8,
    pub couleur: u8,
    pub pilosite: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EvenementPersonnage {
    /// `SMSG_CHAR_RENAME` : code, puis le nouveau nom en cas de succes.
    Renomme { code: u8, guid: u64, nom: String },
    /// `SMSG_CHAR_CUSTOMIZE`.
    Personnalise { code: u8, guid: u64, nom: String, apparence: Apparence },
    /// `SMSG_CHAR_FACTION_CHANGE` (aussi la reponse au changement de race).
    FactionOuRaceChangee { code: u8, guid: u64, nom: String, apparence: Apparence, race: u8 },
    /// `SMSG_SET_PLAYER_DECLINED_NAMES_RESULT`.
    NomsDeclinesPoses { resultat: u32, guid: u64 },
}

pub const OPCODES_PERSONNAGE: &[u16] = &[opcodes::SMSG_CHAR_RENAME, opcodes::SMSG_CHAR_CUSTOMIZE, opcodes::SMSG_CHAR_FACTION_CHANGE, opcodes::SMSG_SET_PLAYER_DECLINED_NAMES_RESULT];

fn lire_apparence(p: &mut Packet, ordre_de_la_demande: bool) -> Apparence {
    if ordre_de_la_demande {
        // Demande de faction / race : sexe, peau, couleur, coiffure, pilosite, visage.
        let (sexe, peau, couleur, coiffure, pilosite, visage) = (p.read_u8(), p.read_u8(), p.read_u8(), p.read_u8(), p.read_u8(), p.read_u8());
        Apparence { sexe, peau, visage, coiffure, couleur, pilosite }
    } else {
        let (sexe, peau, visage, coiffure, couleur, pilosite) = (p.read_u8(), p.read_u8(), p.read_u8(), p.read_u8(), p.read_u8(), p.read_u8());
        Apparence { sexe, peau, visage, coiffure, couleur, pilosite }
    }
}

fn ecrire_apparence(p: &mut Packet, a: &Apparence) {
    for v in [a.sexe, a.peau, a.visage, a.coiffure, a.couleur, a.pilosite] {
        p.write_u8(v);
    }
}

pub fn parse_personnage(opcode: u16, mut p: Packet) -> Option<EvenementPersonnage> {
    use EvenementPersonnage as E;
    Some(match opcode {
        opcodes::SMSG_CHAR_RENAME => {
            if !p.has_remaining(1) {
                return None;
            }
            let code = p.read_u8();
            if code != REPONSE_SUCCES || !p.has_remaining(9) {
                return Some(E::Renomme { code, guid: 0, nom: String::new() });
            }
            E::Renomme { code, guid: p.read_u64(), nom: p.read_string() }
        }
        opcodes::SMSG_CHAR_CUSTOMIZE => {
            if !p.has_remaining(1) {
                return None;
            }
            let code = p.read_u8();
            if code != REPONSE_SUCCES || !p.has_remaining(9) {
                return Some(E::Personnalise { code, guid: 0, nom: String::new(), apparence: Apparence::default() });
            }
            let guid = p.read_u64();
            let nom = p.read_string();
            if !p.has_remaining(6) {
                return None;
            }
            E::Personnalise { code, guid, nom, apparence: lire_apparence(&mut p, false) }
        }
        opcodes::SMSG_CHAR_FACTION_CHANGE => {
            if !p.has_remaining(1) {
                return None;
            }
            let code = p.read_u8();
            if code != REPONSE_SUCCES || !p.has_remaining(9) {
                return Some(E::FactionOuRaceChangee { code, guid: 0, nom: String::new(), apparence: Apparence::default(), race: 0 });
            }
            let guid = p.read_u64();
            let nom = p.read_string();
            if !p.has_remaining(7) {
                return None;
            }
            let apparence = lire_apparence(&mut p, false);
            E::FactionOuRaceChangee { code, guid, nom, apparence, race: p.read_u8() }
        }
        opcodes::SMSG_SET_PLAYER_DECLINED_NAMES_RESULT => {
            if !p.has_remaining(12) {
                return None;
            }
            E::NomsDeclinesPoses { resultat: p.read_u32(), guid: p.read_u64() }
        }
        _ => return None,
    })
}

// ---- demandes du client ----

pub fn build_char_rename(guid: u64, nom: &str) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_CHAR_RENAME);
    p.write_u64(guid);
    p.write_string(nom);
    p
}

pub fn build_char_customize(guid: u64, nom: &str, a: &Apparence) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_CHAR_CUSTOMIZE);
    p.write_u64(guid);
    p.write_string(nom);
    ecrire_apparence(&mut p, a);
    p
}

/// `CMSG_CHAR_FACTION_CHANGE` (`faction` vrai) ou `CMSG_CHAR_RACE_CHANGE`, meme corps.
pub fn build_char_faction_or_race_change(faction: bool, guid: u64, nom: &str, a: &Apparence, race: u8) -> Packet {
    let mut p = Packet::new(if faction { opcodes::CMSG_CHAR_FACTION_CHANGE } else { opcodes::CMSG_CHAR_RACE_CHANGE });
    p.write_u64(guid);
    p.write_string(nom);
    for v in [a.sexe, a.peau, a.couleur, a.coiffure, a.pilosite, a.visage] {
        p.write_u8(v);
    }
    p.write_u8(race);
    p
}

/// Les cinq declinaisons du nom (client russe) ; les chaines manquantes partent vides.
pub fn build_set_player_declined_names(guid: u64, noms: &[String]) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_SET_PLAYER_DECLINED_NAMES);
    p.write_u64(guid);
    for i in 0..5 {
        p.write_string(noms.get(i).map(String::as_str).unwrap_or(""));
    }
    p
}

/// Lecture cote serveur de `CMSG_CHAR_CUSTOMIZE` : GUID, nom, apparence.
pub fn lire_char_customize(p: &mut Packet) -> Option<(u64, String, Apparence)> {
    if !p.has_remaining(9) {
        return None;
    }
    let guid = p.read_u64();
    let nom = p.read_string();
    if !p.has_remaining(6) {
        return None;
    }
    Some((guid, nom, lire_apparence(p, false)))
}

/// Lecture cote serveur de `CMSG_CHAR_FACTION_CHANGE` / `CMSG_CHAR_RACE_CHANGE` : GUID, nom, apparence, race.
pub fn lire_char_faction_or_race_change(p: &mut Packet) -> Option<(u64, String, Apparence, u8)> {
    if !p.has_remaining(9) {
        return None;
    }
    let guid = p.read_u64();
    let nom = p.read_string();
    if !p.has_remaining(7) {
        return None;
    }
    let apparence = lire_apparence(p, true);
    Some((guid, nom, apparence, p.read_u8()))
}

/// Lecture cote serveur de `CMSG_SET_PLAYER_DECLINED_NAMES`.
pub fn lire_set_player_declined_names(p: &mut Packet) -> Option<(u64, Vec<String>)> {
    if !p.has_remaining(8) {
        return None;
    }
    let guid = p.read_u64();
    let noms = (0..5).map(|_| p.read_string()).collect();
    Some((guid, noms))
}

// ---- reponses du serveur ----

pub fn build_char_rename_response(code: u8, succes: Option<(u64, &str)>) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_CHAR_RENAME);
    p.write_u8(code);
    if let Some((guid, nom)) = succes.filter(|_| code == REPONSE_SUCCES) {
        p.write_u64(guid);
        p.write_string(nom);
    }
    p
}

pub fn build_char_customize_response(code: u8, succes: Option<(u64, &str, &Apparence)>) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_CHAR_CUSTOMIZE);
    p.write_u8(code);
    if let Some((guid, nom, a)) = succes.filter(|_| code == REPONSE_SUCCES) {
        p.write_u64(guid);
        p.write_string(nom);
        ecrire_apparence(&mut p, a);
    }
    p
}

pub fn build_char_faction_change_response(code: u8, succes: Option<(u64, &str, &Apparence, u8)>) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_CHAR_FACTION_CHANGE);
    p.write_u8(code);
    if let Some((guid, nom, a, race)) = succes.filter(|_| code == REPONSE_SUCCES) {
        p.write_u64(guid);
        p.write_string(nom);
        ecrire_apparence(&mut p, a);
        p.write_u8(race);
    }
    p
}

pub fn build_set_player_declined_names_result(resultat: u32, guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_SET_PLAYER_DECLINED_NAMES_RESULT);
    p.write_u32(resultat);
    p.write_u64(guid);
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relire(p: Packet) -> Option<EvenementPersonnage> {
        parse_personnage(p.opcode, Packet::with_data(p.opcode, p.data))
    }

    #[test]
    fn les_reponses_se_relisent_et_les_demandes_se_lisent() {
        let a = Apparence { sexe: 1, peau: 2, visage: 3, coiffure: 4, couleur: 5, pilosite: 6 };
        assert_eq!(relire(build_char_rename_response(REPONSE_SUCCES, Some((7, "Rex")))), Some(EvenementPersonnage::Renomme { code: 0, guid: 7, nom: "Rex".into() }));
        assert_eq!(relire(build_char_rename_response(NOM_DEJA_PRIS, Some((7, "Rex")))), Some(EvenementPersonnage::Renomme { code: NOM_DEJA_PRIS, guid: 0, nom: String::new() }));
        assert_eq!(relire(build_char_customize_response(0, Some((7, "Rex", &a)))), Some(EvenementPersonnage::Personnalise { code: 0, guid: 7, nom: "Rex".into(), apparence: a }));
        assert_eq!(relire(build_char_faction_change_response(0, Some((7, "Rex", &a, 5)))), Some(EvenementPersonnage::FactionOuRaceChangee { code: 0, guid: 7, nom: "Rex".into(), apparence: a, race: 5 }));
        assert_eq!(relire(build_set_player_declined_names_result(1, 7)), Some(EvenementPersonnage::NomsDeclinesPoses { resultat: 1, guid: 7 }));

        let d = build_char_customize(7, "Rex", &a);
        assert_eq!(lire_char_customize(&mut Packet::with_data(d.opcode, d.data)), Some((7, "Rex".into(), a)));
        let d = build_char_faction_or_race_change(true, 7, "Rex", &a, 5);
        assert_eq!(d.opcode, opcodes::CMSG_CHAR_FACTION_CHANGE);
        assert_eq!(lire_char_faction_or_race_change(&mut Packet::with_data(d.opcode, d.data)), Some((7, "Rex".into(), a, 5)), "l'ordre de la demande differe de celui de la reponse");
        assert_eq!(build_char_faction_or_race_change(false, 7, "Rex", &a, 3).opcode, opcodes::CMSG_CHAR_RACE_CHANGE);
        let d = build_set_player_declined_names(7, &["Un".into(), "Deux".into()]);
        let (guid, noms) = lire_set_player_declined_names(&mut Packet::with_data(d.opcode, d.data)).unwrap();
        assert_eq!((guid, noms.len(), noms[0].as_str(), noms[4].as_str()), (7, 5, "Un", ""));
        let mut r = Packet::with_data(opcodes::CMSG_CHAR_RENAME, build_char_rename(7, "Rex").data);
        assert_eq!((r.read_u64(), r.read_string()), (7, "Rex".into()));
        assert!(parse_personnage(opcodes::SMSG_CHAR_RENAME, Packet::new(opcodes::SMSG_CHAR_RENAME)).is_none());
    }
}
