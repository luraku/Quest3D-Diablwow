//! TSK-1000 -- requetes et signalements restants de l'inventaire des opcodes, que le client 3.3.5
//! emet vraiment et qu'AzerothCore traite : plaintes (pourriel de chat ou de courrier, calendrier),
//! joueur absent en champ de bataille, chuchotement ignore, roster d'un canal affiche et surveille,
//! invitation de canal refusee, etat LFG a l'entree, invitations de masse du calendrier (guilde,
//! equipe d'arene), prolongation d'une sauvegarde de raid, retrait d'or restant au coffre de
//! guilde, chartes d'un PNJ, rapport de bogue et de retard, fermeture du dialogue de quete,
//! echange de deux quetes du journal, menu du maitre de vol, mode de reference des vols,
//! annulation de deconnexion, pierre de foyer et resurrection (Joug-d'hiver), position du cadavre
//! sur la carte, desapprentissage d'un metier, apercu des talents appris en bloc, teleportation.
//!
//! Formats AzerothCore 3.3.5a (`MiscHandler.cpp`, `ChatHandler.cpp`, `ChannelHandler.cpp`,
//! `LFGHandler.cpp`, `CalendarHandler.cpp`, `GuildHandler.cpp`, `PetitionsHandler.cpp`,
//! `QuestHandler.cpp`, `TaxiHandler.cpp`, `SkillHandler.cpp`, `TicketHandler.cpp`).

use crate::packet::Packet;
use crate::world::opcodes;

/// `CMSG_COMPLAIN` : pourriel signale, par chat ou par courrier (`SpamType` 0 courrier, 1 chat).
#[derive(Debug, Clone, PartialEq)]
pub enum Plainte {
    /// Un courrier : GUID de l'expediteur, identifiant du courrier.
    Courrier { expediteur: u64, courrier: u32 },
    /// Une ligne de chat : GUID de l'auteur, langue, type de message, canal, age en secondes, texte.
    Chat { auteur: u64, langue: u32, genre: u32, canal: u32, secondes: u32, texte: String },
}

pub fn build_complain(plainte: &Plainte) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_COMPLAIN);
    match plainte {
        Plainte::Courrier { expediteur, courrier } => {
            p.write_u8(0);
            p.write_u64(*expediteur);
            p.write_u32(0);
            p.write_u32(*courrier);
            p.write_u32(0);
        }
        Plainte::Chat { auteur, langue, genre, canal, secondes, texte } => {
            p.write_u8(1);
            p.write_u64(*auteur);
            p.write_u32(*langue);
            p.write_u32(*genre);
            p.write_u32(*canal);
            p.write_u32(*secondes);
            p.write_string(texte);
        }
    }
    p
}

/// Lecture serveur de `CMSG_COMPLAIN`.
pub fn lire_complain(p: &mut Packet) -> Option<Plainte> {
    if !p.has_remaining(9) {
        return None;
    }
    let genre = p.read_u8();
    let guid = p.read_u64();
    match genre {
        0 if p.has_remaining(12) => {
            p.read_u32();
            let courrier = p.read_u32();
            p.read_u32();
            Some(Plainte::Courrier { expediteur: guid, courrier })
        }
        1 if p.has_remaining(17) => {
            let langue = p.read_u32();
            let genre = p.read_u32();
            let canal = p.read_u32();
            let secondes = p.read_u32();
            let texte = p.read_string();
            Some(Plainte::Chat { auteur: guid, langue, genre, canal, secondes, texte })
        }
        _ => None,
    }
}

/// `SMSG_COMPLAIN_RESULT` : AzerothCore ecrit un octet a zero (le client montre « Plainte enregistree »).
pub fn build_complain_result() -> Packet {
    let mut p = Packet::new(opcodes::SMSG_COMPLAIN_RESULT);
    p.write_u8(0);
    p.write_u8(0);
    p
}

/// `CMSG_REPORT_PVP_AFK` : GUID du joueur signale absent.
pub fn build_report_pvp_afk(guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_REPORT_PVP_AFK);
    p.write_u64(guid);
    p
}

/// `SMSG_REPORT_PVP_AFK_RESULT` : resultat, joueur, puis un octet (`PvpAfkReportResult`).
pub const AFK_SIGNALE: u8 = 3;
pub const AFK_PAS_EN_CHAMP: u8 = 2;
pub fn build_report_pvp_afk_result(resultat: u8, guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_REPORT_PVP_AFK_RESULT);
    p.write_u8(resultat);
    p.write_u64(guid);
    p.write_u8(1);
    p
}

/// `CMSG_CHAT_IGNORED` : l'auteur d'un chuchotement que l'on ignore (le serveur le previent).
pub fn build_chat_ignored(guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_CHAT_IGNORED);
    p.write_u64(guid);
    p.write_u8(0);
    p
}

/// `CMSG_CHANNEL_DISPLAY_LIST` (roster sans etre membre), `CMSG_SET_CHANNEL_WATCH`,
/// `CMSG_CLEAR_CHANNEL_WATCH`, `CMSG_DECLINE_CHANNEL_INVITE` : un nom de canal.
pub fn build_canal_nomme(opcode: u16, canal: &str) -> Packet {
    let mut p = Packet::new(opcode);
    p.write_string(canal);
    p
}

/// `CMSG_LFG_GET_STATUS` : sans corps ; le serveur renvoie `SMSG_LFG_UPDATE_PLAYER` et `_PARTY`.
pub fn build_lfg_get_status() -> Packet {
    Packet::new(opcodes::CMSG_LFG_GET_STATUS)
}

/// `CMSG_CALENDAR_GUILD_FILTER` : niveaux et rang minimal des membres a inviter.
pub fn build_calendar_guild_filter(niveau_min: u32, niveau_max: u32, rang_min: u32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_CALENDAR_GUILD_FILTER);
    p.write_u32(niveau_min);
    p.write_u32(niveau_max);
    p.write_u32(rang_min);
    p
}

/// `CMSG_CALENDAR_ARENA_TEAM` : identifiant serveur de l'equipe.
pub fn build_calendar_arena_team(equipe: u32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_CALENDAR_ARENA_TEAM);
    p.write_u32(equipe);
    p
}

/// `CMSG_CALENDAR_COMPLAIN` : evenement et joueur signales.
pub fn build_calendar_complain(evenement: u64, guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_CALENDAR_COMPLAIN);
    p.write_u64(evenement);
    p.write_u64(guid);
    p
}

/// `SMSG_CALENDAR_FILTER_GUILD` / `SMSG_CALENDAR_ARENA_TEAM` : nombre, puis (GUID empaquete, u8).
pub fn build_calendar_invites_de_masse(opcode: u16, guids: &[u64]) -> Packet {
    let mut p = Packet::new(opcode);
    p.write_u32(guids.len() as u32);
    for g in guids {
        p.write_packed_guid(*g);
        p.write_u8(0);
    }
    p
}

/// `CMSG_SET_SAVED_INSTANCE_EXTEND` : carte, difficulte, prolonger (1) ou non.
pub fn build_set_saved_instance_extend(carte: u32, difficulte: u32, prolonger: bool) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_SET_SAVED_INSTANCE_EXTEND);
    p.write_u32(carte);
    p.write_u32(difficulte);
    p.write_u8(prolonger as u8);
    p
}

/// `SMSG_CALENDAR_RAID_LOCKOUT_ADDED` (heure compacte, carte, difficulte, secondes, instance) ;
/// `_REMOVED` sans l'heure ; `_UPDATED` (heure, carte, difficulte, ancien delai, nouveau delai).
pub fn build_calendar_raid_lockout(ajoute: bool, heure: u32, carte: u32, difficulte: u32, secondes: u32, instance: u64) -> Packet {
    let mut p = Packet::new(if ajoute { opcodes::SMSG_CALENDAR_RAID_LOCKOUT_ADDED } else { opcodes::SMSG_CALENDAR_RAID_LOCKOUT_REMOVED });
    if ajoute {
        p.write_u32(heure);
    }
    p.write_u32(carte);
    p.write_u32(difficulte);
    p.write_u32(secondes);
    p.write_u64(instance);
    p
}
pub fn build_calendar_raid_lockout_updated(heure: u32, carte: u32, difficulte: u32, ancien: u32, nouveau: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_CALENDAR_RAID_LOCKOUT_UPDATED);
    p.write_u32(heure);
    p.write_u32(carte);
    p.write_u32(difficulte);
    p.write_u32(ancien);
    p.write_u32(nouveau);
    p
}

/// `MSG_GUILD_BANK_MONEY_WITHDRAWN` : demande sans corps ; reponse : or restant a retirer (-1 : illimite).
pub fn build_guild_bank_money_withdrawn_query() -> Packet {
    Packet::new(opcodes::MSG_GUILD_BANK_MONEY_WITHDRAWN)
}
pub fn build_guild_bank_money_withdrawn(restant: i32) -> Packet {
    let mut p = Packet::new(opcodes::MSG_GUILD_BANK_MONEY_WITHDRAWN);
    p.write_u32(restant as u32);
    p
}

/// `CMSG_GUILD_CREATE` : nom (AzerothCore l'ignore : une guilde nait d'une charte).
pub fn build_guild_create(nom: &str) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_GUILD_CREATE);
    p.write_string(nom);
    p
}

/// `CMSG_PETITION_SHOWLIST` : le PNJ vendeur de chartes.
pub fn build_petition_showlist(pnj: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_PETITION_SHOWLIST);
    p.write_u64(pnj);
    p
}

/// `CMSG_BUG` : suggestion (1) ou bogue (0), texte et categorie, chacun precede de sa longueur.
pub fn build_bug(suggestion: bool, texte: &str, categorie: &str) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_BUG);
    p.write_u32(suggestion as u32);
    p.write_u32(texte.len() as u32);
    p.write_string(texte);
    p.write_u32(categorie.len() as u32);
    p.write_string(categorie);
    p
}

/// Lecture serveur de `CMSG_BUG` : (suggestion, texte, categorie).
pub fn lire_bug(p: &mut Packet) -> Option<(bool, String, String)> {
    if !p.has_remaining(10) {
        return None;
    }
    let suggestion = p.read_u32() != 0;
    p.read_u32();
    let texte = p.read_string();
    if !p.has_remaining(5) {
        return None;
    }
    p.read_u32();
    Some((suggestion, texte, p.read_string()))
}

/// `CMSG_GM_REPORT_LAG` : genre (0 boucle, 1 chat, 2 butin, 3 courrier, 4 hotel, 5 deplacement), carte, position.
pub fn build_gm_report_lag(genre: u32, carte: u32, position: (f32, f32, f32)) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_GM_REPORT_LAG);
    p.write_u32(genre);
    p.write_u32(carte);
    p.write_f32(position.0);
    p.write_f32(position.1);
    p.write_f32(position.2);
    p
}

/// `CMSG_QUESTGIVER_CANCEL` : sans corps (le serveur ferme le dialogue).
pub fn build_questgiver_cancel() -> Packet {
    Packet::new(opcodes::CMSG_QUESTGIVER_CANCEL)
}

/// `CMSG_QUESTLOG_SWAP_QUEST` : deux emplacements du journal (de 0).
pub fn build_questlog_swap_quest(premier: u8, second: u8) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_QUESTLOG_SWAP_QUEST);
    p.write_u8(premier);
    p.write_u8(second);
    p
}

/// `CMSG_TAXIQUERYAVAILABLENODES` : le maitre de vol (sans dialogue) ; `CMSG_ENABLETAXI` a le meme corps.
pub fn build_taxi_query_available_nodes(pnj: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_TAXIQUERYAVAILABLENODES);
    p.write_u64(pnj);
    p
}

/// `CMSG_SET_TAXI_BENCHMARK_MODE` : `/timetest` (`PLAYER_FLAGS_TAXI_BENCHMARK`).
pub fn build_set_taxi_benchmark_mode(actif: bool) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_SET_TAXI_BENCHMARK_MODE);
    p.write_u8(actif as u8);
    p
}

/// `CMSG_LOGOUT_CANCEL` / `CMSG_PLAYER_LOGOUT` / `CMSG_HEARTH_AND_RESURRECT` : sans corps.
pub fn build_sans_corps(opcode: u16) -> Packet {
    Packet::new(opcode)
}

/// `CMSG_CORPSE_MAP_POSITION_QUERY` : un u32 a zero ; la reponse donne x, y, z, orientation.
pub fn build_corpse_map_position_query() -> Packet {
    let mut p = Packet::new(opcodes::CMSG_CORPSE_MAP_POSITION_QUERY);
    p.write_u32(0);
    p
}

/// `CMSG_UNLEARN_SKILL` : metier principal abandonne.
pub fn build_unlearn_skill(competence: u32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_UNLEARN_SKILL);
    p.write_u32(competence);
    p
}

/// `CMSG_LEARN_PREVIEW_TALENTS` : nombre, puis (talent, rang) ; le serveur renvoie les talents.
pub fn build_learn_preview_talents(talents: &[(u32, u32)]) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_LEARN_PREVIEW_TALENTS);
    p.write_u32(talents.len() as u32);
    for (talent, rang) in talents {
        p.write_u32(*talent);
        p.write_u32(*rang);
    }
    p
}

/// Lecture serveur de `CMSG_LEARN_PREVIEW_TALENTS`.
pub fn lire_learn_preview_talents(p: &mut Packet) -> Vec<(u32, u32)> {
    if !p.has_remaining(4) {
        return Vec::new();
    }
    let n = (p.read_u32() as usize).min(150);
    let mut talents = Vec::with_capacity(n);
    for _ in 0..n {
        if !p.has_remaining(8) {
            break;
        }
        talents.push((p.read_u32(), p.read_u32()));
    }
    talents
}

/// `CMSG_WORLD_TELEPORT` : horodatage, carte, position, orientation (reserve aux MJ).
pub fn build_world_teleport(carte: u32, position: (f32, f32, f32), orientation: f32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_WORLD_TELEPORT);
    p.write_u32(0);
    p.write_u32(carte);
    p.write_f32(position.0);
    p.write_f32(position.1);
    p.write_f32(position.2);
    p.write_f32(orientation);
    p
}

/// Lecture serveur de `CMSG_WORLD_TELEPORT` : (carte, position, orientation).
pub fn lire_world_teleport(p: &mut Packet) -> Option<(u32, (f32, f32, f32), f32)> {
    if !p.has_remaining(24) {
        return None;
    }
    p.read_u32();
    let carte = p.read_u32();
    let position = (p.read_f32(), p.read_f32(), p.read_f32());
    Some((carte, position, p.read_f32()))
}

/// `SMSG_LFG_ROLE_CHOSEN`, `SMSG_LFG_UPDATE_SEARCH`, `SMSG_OPEN_LFG_DUNGEON_FINDER`.
pub fn build_lfg_role_chosen(guid: u64, roles: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_LFG_ROLE_CHOSEN);
    p.write_u64(guid);
    p.write_u8((roles > 0) as u8);
    p.write_u32(roles);
    p
}
pub fn build_lfg_update_search(en_file: bool) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_LFG_UPDATE_SEARCH);
    p.write_u8(en_file as u8);
    p
}
pub fn build_open_lfg_dungeon_finder(donjon: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_OPEN_LFG_DUNGEON_FINDER);
    p.write_u32(donjon);
    p
}

/// Les reponses du serveur de ce lot.
#[derive(Debug, Clone, PartialEq)]
pub enum EvenementRequete {
    /// `SMSG_COMPLAIN_RESULT` : la plainte est enregistree.
    PlainteEnregistree,
    /// `SMSG_REPORT_PVP_AFK_RESULT` : resultat (`AFK_SIGNALE` : signale) et joueur.
    AbsentSignale { resultat: u8, guid: u64 },
    /// `SMSG_LOGOUT_CANCEL_ACK` : la deconnexion est annulee.
    DeconnexionAnnulee,
    /// `SMSG_LFG_ROLE_CHOSEN` : un membre a choisi ses roles (pret si non nuls).
    RoleChoisi { guid: u64, pret: bool, roles: u32 },
    /// `SMSG_LFG_UPDATE_SEARCH` : inscrit ou non a la recherche de raid.
    RechercheMiseAJour(bool),
    /// `SMSG_OPEN_LFG_DUNGEON_FINDER` : ouvrir l'outil donjon sur ce donjon (`LFG_OPEN_FROM_GOSSIP`).
    OuvrirOutilDonjon(u32),
    /// `SMSG_CALENDAR_FILTER_GUILD` / `SMSG_CALENDAR_ARENA_TEAM` : les joueurs a inviter en masse.
    InvitesDeMasse { guilde: bool, guids: Vec<u64> },
    /// `SMSG_CALENDAR_RAID_LOCKOUT_ADDED` / `_REMOVED` : verrou de raid (carte, difficulte, secondes, instance).
    Verrou { ajoute: bool, carte: u32, difficulte: u32, secondes: u32, instance: u64 },
    /// `SMSG_CALENDAR_RAID_LOCKOUT_UPDATED` : delai avant remise a zero change (ancien, nouveau).
    VerrouMisAJour { carte: u32, difficulte: u32, ancien: u32, nouveau: u32 },
    /// `SMSG_CALENDAR_EVENT_INVITE_NOTES` : note d'un invite (invite, invitation, texte).
    NoteDInvite { invite: u64, invitation: u64, texte: String },
    /// `SMSG_CALENDAR_EVENT_INVITE_NOTES_ALERT` : note recue sur sa propre invitation.
    NoteRecue { invitation: u64, texte: String },
    /// `MSG_GUILD_BANK_MONEY_WITHDRAWN` : or encore retirable aujourd'hui (-1 : sans limite).
    RetraitRestant(i32),
}

pub const OPCODES_REQUETES: &[u16] = &[
    opcodes::SMSG_COMPLAIN_RESULT,
    opcodes::SMSG_REPORT_PVP_AFK_RESULT,
    opcodes::SMSG_LOGOUT_CANCEL_ACK,
    opcodes::SMSG_LFG_ROLE_CHOSEN,
    opcodes::SMSG_LFG_UPDATE_SEARCH,
    opcodes::SMSG_OPEN_LFG_DUNGEON_FINDER,
    opcodes::SMSG_CALENDAR_FILTER_GUILD,
    opcodes::SMSG_CALENDAR_ARENA_TEAM,
    opcodes::SMSG_CALENDAR_RAID_LOCKOUT_ADDED,
    opcodes::SMSG_CALENDAR_RAID_LOCKOUT_REMOVED,
    opcodes::SMSG_CALENDAR_RAID_LOCKOUT_UPDATED,
    opcodes::SMSG_CALENDAR_EVENT_INVITE_NOTES,
    opcodes::SMSG_CALENDAR_EVENT_INVITE_NOTES_ALERT,
    opcodes::MSG_GUILD_BANK_MONEY_WITHDRAWN,
];

pub fn parse_requete(opcode: u16, mut p: Packet) -> Option<EvenementRequete> {
    use EvenementRequete as E;
    match opcode {
        opcodes::SMSG_COMPLAIN_RESULT => Some(E::PlainteEnregistree),
        opcodes::SMSG_REPORT_PVP_AFK_RESULT => {
            if !p.has_remaining(9) {
                return None;
            }
            let resultat = p.read_u8();
            Some(E::AbsentSignale { resultat, guid: p.read_u64() })
        }
        opcodes::SMSG_LOGOUT_CANCEL_ACK => Some(E::DeconnexionAnnulee),
        opcodes::SMSG_LFG_ROLE_CHOSEN => {
            if !p.has_remaining(13) {
                return None;
            }
            let guid = p.read_u64();
            let pret = p.read_u8() != 0;
            Some(E::RoleChoisi { guid, pret, roles: p.read_u32() })
        }
        opcodes::SMSG_LFG_UPDATE_SEARCH => p.has_remaining(1).then(|| E::RechercheMiseAJour(p.read_u8() != 0)),
        opcodes::SMSG_OPEN_LFG_DUNGEON_FINDER => p.has_remaining(4).then(|| E::OuvrirOutilDonjon(p.read_u32())),
        opcodes::SMSG_CALENDAR_FILTER_GUILD | opcodes::SMSG_CALENDAR_ARENA_TEAM => {
            if !p.has_remaining(4) {
                return None;
            }
            let n = p.read_u32() as usize;
            let mut guids = Vec::with_capacity(n.min(256));
            for _ in 0..n {
                if !p.has_remaining(2) {
                    return None;
                }
                guids.push(p.read_packed_guid());
                p.read_u8();
            }
            Some(E::InvitesDeMasse { guilde: opcode == opcodes::SMSG_CALENDAR_FILTER_GUILD, guids })
        }
        opcodes::SMSG_CALENDAR_RAID_LOCKOUT_ADDED | opcodes::SMSG_CALENDAR_RAID_LOCKOUT_REMOVED => {
            let ajoute = opcode == opcodes::SMSG_CALENDAR_RAID_LOCKOUT_ADDED;
            if !p.has_remaining(if ajoute { 24 } else { 20 }) {
                return None;
            }
            if ajoute {
                p.read_u32();
            }
            let carte = p.read_u32();
            let difficulte = p.read_u32();
            let secondes = p.read_u32();
            Some(E::Verrou { ajoute, carte, difficulte, secondes, instance: p.read_u64() })
        }
        opcodes::SMSG_CALENDAR_RAID_LOCKOUT_UPDATED => {
            if !p.has_remaining(20) {
                return None;
            }
            p.read_u32();
            let carte = p.read_u32();
            let difficulte = p.read_u32();
            let ancien = p.read_u32();
            Some(E::VerrouMisAJour { carte, difficulte, ancien, nouveau: p.read_u32() })
        }
        opcodes::SMSG_CALENDAR_EVENT_INVITE_NOTES => {
            if !p.has_remaining(10) {
                return None;
            }
            let invite = p.read_packed_guid();
            let invitation = p.read_u64();
            Some(E::NoteDInvite { invite, invitation, texte: p.read_string() })
        }
        opcodes::SMSG_CALENDAR_EVENT_INVITE_NOTES_ALERT => {
            if !p.has_remaining(9) {
                return None;
            }
            let invitation = p.read_u64();
            Some(E::NoteRecue { invitation, texte: p.read_string() })
        }
        opcodes::MSG_GUILD_BANK_MONEY_WITHDRAWN => p.has_remaining(4).then(|| E::RetraitRestant(p.read_u32() as i32)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relire(p: Packet) -> Packet {
        Packet::with_data(p.opcode, p.data)
    }

    #[test]
    fn les_plaintes_et_les_demandes_se_relisent() {
        let chat = Plainte::Chat { auteur: 7, langue: 7, genre: 1, canal: 0, secondes: 12, texte: "wts gold".into() };
        assert_eq!(lire_complain(&mut relire(build_complain(&chat))), Some(chat));
        let courrier = Plainte::Courrier { expediteur: 9, courrier: 3 };
        assert_eq!(lire_complain(&mut relire(build_complain(&courrier))), Some(courrier));
        assert_eq!(lire_bug(&mut relire(build_bug(true, "plus de couleurs", "UI"))), Some((true, "plus de couleurs".into(), "UI".into())));
        assert_eq!(lire_learn_preview_talents(&mut relire(build_learn_preview_talents(&[(1234, 1), (1235, 3)]))), vec![(1234, 1), (1235, 3)]);
        assert_eq!(lire_world_teleport(&mut relire(build_world_teleport(0, (1.0, 2.0, 3.0), 0.5))), Some((0, (1.0, 2.0, 3.0), 0.5)));
        assert_eq!(build_canal_nomme(opcodes::CMSG_SET_CHANNEL_WATCH, "General").data, b"General\0");
        assert_eq!(build_set_saved_instance_extend(533, 1, true).data.len(), 9);
    }

    #[test]
    fn les_reponses_se_lisent() {
        use EvenementRequete as E;
        let lire = |p: Packet| parse_requete(p.opcode, relire(p));
        assert_eq!(lire(build_complain_result()), Some(E::PlainteEnregistree));
        assert_eq!(lire(build_report_pvp_afk_result(AFK_SIGNALE, 5)), Some(E::AbsentSignale { resultat: 3, guid: 5 }));
        assert_eq!(lire(build_lfg_role_chosen(5, 2)), Some(E::RoleChoisi { guid: 5, pret: true, roles: 2 }));
        assert_eq!(lire(build_lfg_update_search(true)), Some(E::RechercheMiseAJour(true)));
        assert_eq!(lire(build_open_lfg_dungeon_finder(258)), Some(E::OuvrirOutilDonjon(258)));
        assert_eq!(lire(build_calendar_invites_de_masse(opcodes::SMSG_CALENDAR_FILTER_GUILD, &[0x10_0000, 0x10_0001])), Some(E::InvitesDeMasse { guilde: true, guids: vec![0x10_0000, 0x10_0001] }));
        assert_eq!(lire(build_calendar_raid_lockout(true, 1, 533, 0, 3600, 77)), Some(E::Verrou { ajoute: true, carte: 533, difficulte: 0, secondes: 3600, instance: 77 }));
        assert_eq!(lire(build_calendar_raid_lockout(false, 1, 533, 0, 0, 77)), Some(E::Verrou { ajoute: false, carte: 533, difficulte: 0, secondes: 0, instance: 77 }));
        assert_eq!(lire(build_calendar_raid_lockout_updated(1, 533, 0, 10, 20)), Some(E::VerrouMisAJour { carte: 533, difficulte: 0, ancien: 10, nouveau: 20 }));
        assert_eq!(lire(build_guild_bank_money_withdrawn(-1)), Some(E::RetraitRestant(-1)));
        assert_eq!(lire(Packet::new(opcodes::SMSG_LOGOUT_CANCEL_ACK)), Some(E::DeconnexionAnnulee));
    }
}
