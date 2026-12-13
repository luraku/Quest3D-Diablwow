//! TSK-993 -- messages systeme du serveur : MOTD, notifications, annonces d'arret, zone attaquee,
//! chat refuse, tickets et reponses de MJ, heure du serveur, expulsion, temps de jeu, separation
//! de royaume, cache client, drapeaux du tutoriel, listes d'utilisateurs des canaux.
//!
//! Formats AzerothCore 3.3.5 (`WorldSession::SendNotification`, `World::SendServerMessage`,
//! `Channel::JoinNotify`, `GmTicketMgr`, `Player::SendTutorialsData`...).

use crate::packet::Packet;
use crate::world::opcodes;

/// `SMSG_CHAT_SERVER_MESSAGE` : genres (`ServerMessageType`).
pub const SERVEUR_ARRET_DANS: u32 = 1;
pub const SERVEUR_REDEMARRAGE_DANS: u32 = 2;
pub const SERVEUR_TEXTE: u32 = 3;
pub const SERVEUR_ARRET_ANNULE: u32 = 4;
pub const SERVEUR_REDEMARRAGE_ANNULE: u32 = 5;

/// `SMSG_GM_TICKET_STATUS_UPDATE` : statuts (`GMTicketResponse`).
pub const TICKET_MIS_A_JOUR: u32 = 1;
pub const TICKET_FERME: u32 = 2;
pub const TICKET_ENQUETE: u32 = 3;

#[derive(Debug, Clone, PartialEq)]
pub enum ListeDUtilisateurs {
    Ajoute,
    Retire,
    MisAJour,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EvenementSysteme {
    /// `SMSG_MOTD` : lignes du message du jour.
    Motd(Vec<String>),
    /// `SMSG_NOTIFICATION` : texte en haut de l'ecran (`UIErrorsFrame`).
    Notification(String),
    /// `SMSG_CHAT_SERVER_MESSAGE` : annonce du serveur (arret dans..., texte libre).
    MessageDuServeur { genre: u32, texte: String },
    /// `SMSG_ZONE_UNDER_ATTACK` : id d'aire attaquee.
    ZoneAttaquee(u32),
    /// `SMSG_DEFENSE_MESSAGE` : message de defense d'une zone.
    MessageDeDefense { zone: u32, texte: String },
    /// `SMSG_CHAT_WRONG_FACTION`.
    MauvaiseFaction,
    /// `SMSG_CHAT_RESTRICTED` : raison (0 compte restreint, 1 trop de messages, 2 reduit au silence).
    ChatRestreint(u8),
    /// `SMSG_CHAT_NOT_IN_PARTY`.
    PasDansLeGroupe,
    /// `SMSG_CHAT_PLAYER_AMBIGUOUS` : nom ambigu (plusieurs royaumes).
    JoueurAmbigu(String),
    /// `SMSG_GM_TICKET_STATUS_UPDATE` : `TICKET_*`.
    StatutDuTicket(u32),
    /// `SMSG_GMRESPONSE_RECEIVED` : la reponse du MJ au ticket.
    ReponseDuMJ { reponse: u32, ticket: u32, texte_du_ticket: String, reponses: Vec<String> },
    /// `SMSG_GMRESPONSE_STATUS_UPDATE` : afficher le bouton de reponse.
    BoutonDeReponseDuMJ(bool),
    /// `SMSG_GMRESPONSE_DB_ERROR`.
    ErreurDeReponseDuMJ,
    /// `SMSG_FEATURE_SYSTEM_STATUS` : systeme de plaintes (0 off, 1 on, 2 on + survey), chat vocal.
    Fonctions { plaintes: u8, voix: bool },
    /// `SMSG_QUERY_TIME_RESPONSE` : heure Unix du serveur et secondes avant la remise des quetes journalieres.
    HeureDuServeur { unix: u32, prochaine_remise: u32 },
    /// `SMSG_SERVERTIME`.
    HorlogeDuServeur(u32),
    /// `SMSG_KICK_REASON` : raison (0 inconnu, 1 doublon de compte, 2 tricheur, 3 manque de temps...), texte.
    Expulsion { raison: u8, texte: String },
    /// `SMSG_PLAY_TIME_WARNING` : genre (`PlayTimeFlag`) et secondes restantes.
    AvertissementDeTempsDeJeu { genre: u32, secondes: i32 },
    /// `SMSG_REALM_SPLIT` : etat (0 normal, 1 en cours, 2 en attente) et date.
    SeparationDeRoyaume { etat: u32, date: String },
    /// `SMSG_CLIENTCACHE_VERSION`.
    VersionDuCache(u32),
    /// `SMSG_TUTORIAL_FLAGS` : 8 mots de 32 bits de tutoriels vus.
    Tutoriels([u32; 8]),
    /// `SMSG_GROUP_CANCEL`.
    GroupeAnnule,
    /// `SMSG_GUILD_DECLINE` : le joueur nomme a refuse l'invitation.
    GuildeRefusee(String),
    /// `SMSG_RAID_READY_CHECK_ERROR`.
    ErreurDeReadyCheck,
    /// `SMSG_ADDON_INFO` : nombre d'addons reconnus par le serveur et nombre d'addons bannis.
    Addons { entrees: usize, bannis: u32 },
    /// TSK-999 : `SMSG_BATTLEGROUND_INFO_THROTTLED` : « Vous ne pouvez pas encore faire cela » (liste redemandee trop vite).
    ChampsDeBatailleTemporises,
    /// TSK-1001 : `SMSG_CLEAR_FAR_SIGHT_IMMEDIATE` : la vue revient au joueur sur-le-champ.
    VueDistanteEffacee,
    /// `SMSG_USERLIST_ADD/REMOVE/UPDATE` : un membre d'un canal.
    Utilisateur { genre: ListeDUtilisateurs, guid: u64, drapeaux: u8, drapeaux_du_canal: u8, membres: u32, canal: String },
}

pub const OPCODES_SYSTEME: &[u16] = &[
    opcodes::SMSG_MOTD,
    opcodes::SMSG_NOTIFICATION,
    opcodes::SMSG_CHAT_SERVER_MESSAGE,
    opcodes::SMSG_ZONE_UNDER_ATTACK,
    opcodes::SMSG_DEFENSE_MESSAGE,
    opcodes::SMSG_CHAT_WRONG_FACTION,
    opcodes::SMSG_CHAT_RESTRICTED,
    opcodes::SMSG_CHAT_NOT_IN_PARTY,
    opcodes::SMSG_CHAT_PLAYER_AMBIGUOUS,
    opcodes::SMSG_GM_TICKET_STATUS_UPDATE,
    opcodes::SMSG_GMRESPONSE_RECEIVED,
    opcodes::SMSG_GMRESPONSE_STATUS_UPDATE,
    opcodes::SMSG_GMRESPONSE_DB_ERROR,
    opcodes::SMSG_FEATURE_SYSTEM_STATUS,
    opcodes::SMSG_QUERY_TIME_RESPONSE,
    opcodes::SMSG_SERVERTIME,
    opcodes::SMSG_KICK_REASON,
    opcodes::SMSG_PLAY_TIME_WARNING,
    opcodes::SMSG_REALM_SPLIT,
    opcodes::SMSG_CLIENTCACHE_VERSION,
    opcodes::SMSG_TUTORIAL_FLAGS,
    opcodes::SMSG_GROUP_CANCEL,
    opcodes::SMSG_GUILD_DECLINE,
    opcodes::SMSG_RAID_READY_CHECK_ERROR,
    opcodes::SMSG_BATTLEGROUND_INFO_THROTTLED,
    opcodes::SMSG_CLEAR_FAR_SIGHT_IMMEDIATE,
    opcodes::SMSG_USERLIST_ADD,
    opcodes::SMSG_USERLIST_REMOVE,
    opcodes::SMSG_USERLIST_UPDATE,
    opcodes::SMSG_ADDON_INFO,
];

pub fn parse_systeme(opcode: u16, mut p: Packet) -> Option<EvenementSysteme> {
    use EvenementSysteme as E;
    Some(match opcode {
        opcodes::SMSG_MOTD => {
            if !p.has_remaining(4) {
                return None;
            }
            let n = p.read_u32() as usize;
            let mut lignes = Vec::with_capacity(n.min(16));
            for _ in 0..n {
                if !p.has_remaining(1) {
                    break;
                }
                lignes.push(p.read_string());
            }
            E::Motd(lignes)
        }
        opcodes::SMSG_NOTIFICATION => E::Notification(p.read_string()),
        opcodes::SMSG_CHAT_SERVER_MESSAGE => {
            if !p.has_remaining(4) {
                return None;
            }
            E::MessageDuServeur { genre: p.read_u32(), texte: p.read_string() }
        }
        opcodes::SMSG_ZONE_UNDER_ATTACK => {
            if !p.has_remaining(4) {
                return None;
            }
            E::ZoneAttaquee(p.read_u32())
        }
        opcodes::SMSG_DEFENSE_MESSAGE => {
            if !p.has_remaining(8) {
                return None;
            }
            let zone = p.read_u32();
            let _longueur = p.read_u32();
            E::MessageDeDefense { zone, texte: p.read_string() }
        }
        opcodes::SMSG_CHAT_WRONG_FACTION => E::MauvaiseFaction,
        opcodes::SMSG_CHAT_RESTRICTED => E::ChatRestreint(if p.has_remaining(1) { p.read_u8() } else { 0 }),
        opcodes::SMSG_CHAT_NOT_IN_PARTY => E::PasDansLeGroupe,
        opcodes::SMSG_CHAT_PLAYER_AMBIGUOUS => E::JoueurAmbigu(p.read_string()),
        opcodes::SMSG_GM_TICKET_STATUS_UPDATE => {
            if !p.has_remaining(4) {
                return None;
            }
            E::StatutDuTicket(p.read_u32())
        }
        opcodes::SMSG_GMRESPONSE_RECEIVED => {
            if !p.has_remaining(8) {
                return None;
            }
            let reponse = p.read_u32();
            let ticket = p.read_u32();
            let texte_du_ticket = p.read_string();
            let mut reponses = Vec::new();
            for _ in 0..4 {
                if !p.has_remaining(1) {
                    break;
                }
                let r = p.read_string();
                if !r.is_empty() {
                    reponses.push(r);
                }
            }
            E::ReponseDuMJ { reponse, ticket, texte_du_ticket, reponses }
        }
        opcodes::SMSG_GMRESPONSE_STATUS_UPDATE => E::BoutonDeReponseDuMJ(p.has_remaining(1) && p.read_u8() != 0),
        opcodes::SMSG_GMRESPONSE_DB_ERROR => E::ErreurDeReponseDuMJ,
        opcodes::SMSG_FEATURE_SYSTEM_STATUS => {
            if !p.has_remaining(2) {
                return None;
            }
            E::Fonctions { plaintes: p.read_u8(), voix: p.read_u8() != 0 }
        }
        opcodes::SMSG_QUERY_TIME_RESPONSE => {
            if !p.has_remaining(4) {
                return None;
            }
            let unix = p.read_u32();
            E::HeureDuServeur { unix, prochaine_remise: if p.has_remaining(4) { p.read_u32() } else { 0 } }
        }
        opcodes::SMSG_SERVERTIME => {
            if !p.has_remaining(4) {
                return None;
            }
            E::HorlogeDuServeur(p.read_u32())
        }
        opcodes::SMSG_KICK_REASON => {
            if !p.has_remaining(1) {
                return None;
            }
            E::Expulsion { raison: p.read_u8(), texte: p.read_string() }
        }
        opcodes::SMSG_PLAY_TIME_WARNING => {
            if !p.has_remaining(8) {
                return None;
            }
            E::AvertissementDeTempsDeJeu { genre: p.read_u32(), secondes: p.read_u32() as i32 }
        }
        opcodes::SMSG_REALM_SPLIT => {
            if !p.has_remaining(8) {
                return None;
            }
            let _inconnu = p.read_u32();
            E::SeparationDeRoyaume { etat: p.read_u32(), date: p.read_string() }
        }
        opcodes::SMSG_CLIENTCACHE_VERSION => {
            if !p.has_remaining(4) {
                return None;
            }
            E::VersionDuCache(p.read_u32())
        }
        opcodes::SMSG_TUTORIAL_FLAGS => {
            if !p.has_remaining(32) {
                return None;
            }
            let mut mots = [0u32; 8];
            for m in mots.iter_mut() {
                *m = p.read_u32();
            }
            E::Tutoriels(mots)
        }
        opcodes::SMSG_GROUP_CANCEL => E::GroupeAnnule,
        opcodes::SMSG_ADDON_INFO => {
            // Par addon : etat (2), cle publique demandee, [cle (256 octets)], u32, u8 ; puis le nombre de bannis.
            let mut entrees = 0;
            while p.has_remaining(4 + 2) {
                let _etat = p.read_u8();
                let avec_cle = p.read_u8() != 0;
                if avec_cle {
                    if !p.has_remaining(1) {
                        break;
                    }
                    let cle_jointe = p.read_u8() != 0;
                    if cle_jointe {
                        if !p.has_remaining(256) {
                            break;
                        }
                        for _ in 0..256 {
                            p.read_u8();
                        }
                    }
                    if !p.has_remaining(4) {
                        break;
                    }
                    let _ = p.read_u32();
                }
                if !p.has_remaining(1) {
                    break;
                }
                let _ = p.read_u8();
                entrees += 1;
            }
            E::Addons { entrees, bannis: if p.has_remaining(4) { p.read_u32() } else { 0 } }
        }
        opcodes::SMSG_GUILD_DECLINE => E::GuildeRefusee(p.read_string()),
        opcodes::SMSG_RAID_READY_CHECK_ERROR => E::ErreurDeReadyCheck,
        opcodes::SMSG_BATTLEGROUND_INFO_THROTTLED => E::ChampsDeBatailleTemporises,
        opcodes::SMSG_CLEAR_FAR_SIGHT_IMMEDIATE => E::VueDistanteEffacee,
        opcodes::SMSG_USERLIST_ADD | opcodes::SMSG_USERLIST_REMOVE | opcodes::SMSG_USERLIST_UPDATE => {
            let genre = match opcode {
                opcodes::SMSG_USERLIST_ADD => ListeDUtilisateurs::Ajoute,
                opcodes::SMSG_USERLIST_REMOVE => ListeDUtilisateurs::Retire,
                _ => ListeDUtilisateurs::MisAJour,
            };
            // REMOVE n'a pas les drapeaux du membre.
            let avec_drapeaux = genre != ListeDUtilisateurs::Retire;
            if !p.has_remaining(8 + 1 + 4 + if avec_drapeaux { 1 } else { 0 }) {
                return None;
            }
            let guid = p.read_u64();
            let drapeaux = if avec_drapeaux { p.read_u8() } else { 0 };
            let drapeaux_du_canal = p.read_u8();
            let membres = p.read_u32();
            E::Utilisateur { genre, guid, drapeaux, drapeaux_du_canal, membres, canal: p.read_string() }
        }
        _ => return None,
    })
}

/// `CMSG_QUERY_TIME` : vide.
pub fn build_query_time() -> Packet {
    Packet::new(opcodes::CMSG_QUERY_TIME)
}

/// `CMSG_REALM_SPLIT` : la decision du client (`0xFFFFFFFF` = pas de choix).
pub fn build_realm_split(decision: u32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_REALM_SPLIT);
    p.write_u32(decision);
    p
}

/// `CMSG_TUTORIAL_FLAG` : indice du tutoriel vu (0..255).
pub fn build_tutorial_flag(indice: u32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_TUTORIAL_FLAG);
    p.write_u32(indice);
    p
}

/// `CMSG_GMRESPONSE_RESOLVE` : vide, ferme le ticket repondu.
pub fn build_gmresponse_resolve() -> Packet {
    Packet::new(opcodes::CMSG_GMRESPONSE_RESOLVE)
}

// Constructeurs pour le serveur local et les tests.

pub fn build_motd(lignes: &[&str]) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_MOTD);
    p.write_u32(lignes.len() as u32);
    for l in lignes {
        p.write_string(l);
    }
    p
}

pub fn build_notification(texte: &str) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_NOTIFICATION);
    p.write_string(texte);
    p
}

pub fn build_server_message(genre: u32, texte: &str) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_CHAT_SERVER_MESSAGE);
    p.write_u32(genre);
    p.write_string(texte);
    p
}

pub fn build_zone_under_attack(zone: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_ZONE_UNDER_ATTACK);
    p.write_u32(zone);
    p
}

pub fn build_defense_message(zone: u32, texte: &str) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_DEFENSE_MESSAGE);
    p.write_u32(zone);
    p.write_u32(texte.len() as u32 + 1);
    p.write_string(texte);
    p
}

pub fn build_gm_ticket_status_update(statut: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_GM_TICKET_STATUS_UPDATE);
    p.write_u32(statut);
    p
}

pub fn build_gmresponse_received(reponse: u32, ticket: u32, texte_du_ticket: &str, reponses: &[&str]) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_GMRESPONSE_RECEIVED);
    p.write_u32(reponse);
    p.write_u32(ticket);
    p.write_string(texte_du_ticket);
    for i in 0..4 {
        p.write_string(reponses.get(i).copied().unwrap_or(""));
    }
    p
}

pub fn build_gmresponse_status_update(bouton: bool) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_GMRESPONSE_STATUS_UPDATE);
    p.write_u8(bouton as u8);
    p
}

pub fn build_feature_system_status(plaintes: u8, voix: bool) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_FEATURE_SYSTEM_STATUS);
    p.write_u8(plaintes);
    p.write_u8(voix as u8);
    p
}

pub fn build_query_time_response(unix: u32, prochaine_remise: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_QUERY_TIME_RESPONSE);
    p.write_u32(unix);
    p.write_u32(prochaine_remise);
    p
}

pub fn build_kick_reason(raison: u8, texte: &str) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_KICK_REASON);
    p.write_u8(raison);
    p.write_string(texte);
    p
}

pub fn build_play_time_warning(genre: u32, secondes: i32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_PLAY_TIME_WARNING);
    p.write_u32(genre);
    p.write_u32(secondes as u32);
    p
}

pub fn build_realm_split_response(etat: u32, date: &str) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_REALM_SPLIT);
    p.write_u32(0);
    p.write_u32(etat);
    p.write_string(date);
    p
}

pub fn build_clientcache_version(version: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_CLIENTCACHE_VERSION);
    p.write_u32(version);
    p
}

pub fn build_tutorial_flags(mots: &[u32; 8]) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_TUTORIAL_FLAGS);
    for m in mots {
        p.write_u32(*m);
    }
    p
}

/// `SMSG_ADDON_INFO` : `n` addons sans cle, puis le nombre de bannis.
pub fn build_addon_info(addons: usize, bannis: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_ADDON_INFO);
    for _ in 0..addons {
        p.write_u8(2);
        p.write_u8(1);
        p.write_u8(0);
        p.write_u32(0);
        p.write_u8(0);
    }
    p.write_u32(bannis);
    p
}

pub fn build_guild_decline(nom: &str) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_GUILD_DECLINE);
    p.write_string(nom);
    p
}

pub fn build_userlist(genre: ListeDUtilisateurs, guid: u64, drapeaux: u8, drapeaux_du_canal: u8, membres: u32, canal: &str) -> Packet {
    let opcode = match genre {
        ListeDUtilisateurs::Ajoute => opcodes::SMSG_USERLIST_ADD,
        ListeDUtilisateurs::Retire => opcodes::SMSG_USERLIST_REMOVE,
        ListeDUtilisateurs::MisAJour => opcodes::SMSG_USERLIST_UPDATE,
    };
    let mut p = Packet::new(opcode);
    p.write_u64(guid);
    if genre != ListeDUtilisateurs::Retire {
        p.write_u8(drapeaux);
    }
    p.write_u8(drapeaux_du_canal);
    p.write_u32(membres);
    p.write_string(canal);
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relire(p: Packet) -> Option<EvenementSysteme> {
        parse_systeme(p.opcode, p)
    }

    #[test]
    fn tsk993_les_messages_systeme_se_lisent() {
        use EvenementSysteme as E;
        assert_eq!(relire(build_motd(&["Bienvenue", "sur Quest3D"])), Some(E::Motd(vec!["Bienvenue".into(), "sur Quest3D".into()])));
        assert_eq!(relire(build_notification("Pas ici.")), Some(E::Notification("Pas ici.".into())));
        assert_eq!(relire(build_server_message(SERVEUR_ARRET_DANS, "05:00")), Some(E::MessageDuServeur { genre: 1, texte: "05:00".into() }));
        assert_eq!(relire(build_zone_under_attack(12)), Some(E::ZoneAttaquee(12)));
        assert_eq!(relire(build_defense_message(12, "La foret d'Elwynn est attaquee !")), Some(E::MessageDeDefense { zone: 12, texte: "La foret d'Elwynn est attaquee !".into() }));
        assert_eq!(relire(Packet::new(opcodes::SMSG_CHAT_WRONG_FACTION)), Some(E::MauvaiseFaction));
        assert_eq!(relire(Packet::with_data(opcodes::SMSG_CHAT_RESTRICTED, vec![1])), Some(E::ChatRestreint(1)));
        assert_eq!(relire(Packet::new(opcodes::SMSG_CHAT_NOT_IN_PARTY)), Some(E::PasDansLeGroupe));
        assert_eq!(relire(build_gm_ticket_status_update(TICKET_FERME)), Some(E::StatutDuTicket(2)));
        assert_eq!(
            relire(build_gmresponse_received(1, 7, "coince", &["Bonjour,", "vous voila libre."])),
            Some(E::ReponseDuMJ { reponse: 1, ticket: 7, texte_du_ticket: "coince".into(), reponses: vec!["Bonjour,".into(), "vous voila libre.".into()] })
        );
        assert_eq!(relire(build_gmresponse_status_update(true)), Some(E::BoutonDeReponseDuMJ(true)));
        assert_eq!(relire(build_feature_system_status(2, false)), Some(E::Fonctions { plaintes: 2, voix: false }));
        assert_eq!(relire(build_query_time_response(1_700_000_000, 3600)), Some(E::HeureDuServeur { unix: 1_700_000_000, prochaine_remise: 3600 }));
        assert_eq!(relire(build_kick_reason(1, "")), Some(E::Expulsion { raison: 1, texte: String::new() }));
        assert_eq!(relire(build_play_time_warning(2, -60)), Some(E::AvertissementDeTempsDeJeu { genre: 2, secondes: -60 }));
        assert_eq!(relire(build_realm_split_response(0, "01/01/01")), Some(E::SeparationDeRoyaume { etat: 0, date: "01/01/01".into() }));
        assert_eq!(relire(build_clientcache_version(12340)), Some(E::VersionDuCache(12340)));
        let mut mots = [0u32; 8];
        mots[0] = 0x5;
        assert_eq!(relire(build_tutorial_flags(&mots)), Some(E::Tutoriels(mots)));
        assert_eq!(relire(build_guild_decline("Alpha")), Some(E::GuildeRefusee("Alpha".into())));
        assert_eq!(
            relire(build_userlist(ListeDUtilisateurs::Retire, 9, 0, 0x02, 3, "General")),
            Some(E::Utilisateur { genre: ListeDUtilisateurs::Retire, guid: 9, drapeaux: 0, drapeaux_du_canal: 2, membres: 3, canal: "General".into() })
        );
        assert_eq!(
            relire(build_userlist(ListeDUtilisateurs::Ajoute, 9, 0x10, 0x02, 4, "General")),
            Some(E::Utilisateur { genre: ListeDUtilisateurs::Ajoute, guid: 9, drapeaux: 0x10, drapeaux_du_canal: 2, membres: 4, canal: "General".into() })
        );
        assert!(relire(Packet::new(opcodes::SMSG_TUTORIAL_FLAGS)).is_none());
        assert_eq!(relire(build_addon_info(3, 1)), Some(E::Addons { entrees: 3, bannis: 1 }));
        assert_eq!(build_tutorial_flag(3).data, 3u32.to_le_bytes());
        assert!(build_query_time().data.is_empty());
    }
}
