//! TSK-984 etape 5 : la vie sociale du serveur local, pour valider le protocole social du client
//! sans AzerothCore. Les bots sont des interlocuteurs : groupe (invitation dans les deux sens,
//! chef, exclusion, verification de disponibilite, chat de groupe), guilde du serveur (requete,
//! roster, invitation par un bot, MOTD, depart), amis et ignores, `/who`, chuchotements (un bot
//! repond, et obeit aux mots `invite`, `guild`, `wave`), canaux (General, Commerce, canaux libres),
//! courrier (envoi, liste, argent, lecture, suppression, notification), hotel des ventes vide,
//! calendrier vide, hauts faits (tout a l'entree, niveau 10 gagne), emotes, ping de minicarte,
//! temps joue. Formats 3.3.5a d'AzerothCore tels que `quest3d-net` les relit.

use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use quest3d_net::packet::Packet;
use quest3d_net::world::opcodes;

use crate::bots::Bots;
use crate::personnages::{Courrier, Personnage};
use crate::peuplement::{champs, paquet_de_valeurs, Champs};
use crate::quetes::Envoi;
use quest3d_net::world::systeme as sys;

/// TSK-993 : codes `GMTicketResponse` d'AzerothCore et statuts de `SMSG_GMTICKET_GETTICKET`.
const TICKET_CREE: u32 = 2;
const TICKET_DEJA_OUVERT: u32 = 1;
const TICKET_SUPPRIME: u32 = 9;
const TICKET_ABSENT: u32 = 3;
const STATUT_AVEC_TEXTE: u8 = 6;
const STATUT_SANS_TICKET: u8 = 10;
/// GUID du MJ bot (joueur fictif) ; `CMSG_NAME_QUERY` ne le connait pas, le nom voyage dans le paquet.
pub const GUID_DU_MJ: u64 = 0x0000_0000_00FF_FFFF;

pub const GUILDE_ID: u32 = 1;
pub const GUILDE_NOM: &str = "Quest3D";
const RANGS: [&str; 5] = ["Guild Master", "Officer", "Veteran", "Member", "Initiate"];
const MOTD: &str = "Welcome to the local Quest3D guild.";
const INFO: &str = "A guild of bots, for testing.";
/// Le joueur entre au rang 3 (Member).
pub fn rang_du_joueur() -> u32 {
    3
}

const CONTACT_AMI: u32 = 0x1;
const CONTACT_IGNORE: u32 = 0x2;
const AMI_INTROUVABLE: u8 = 0x04;
const AMI_RETIRE: u8 = 0x05;
const AMI_AJOUTE_EN_LIGNE: u8 = 0x06;
const AMI_DEJA: u8 = 0x08;
const AMI_SOI: u8 = 0x09;
const IGNORE_AJOUTE: u8 = 0x0F;
const IGNORE_RETIRE: u8 = 0x10;

const PARTY_OK: u32 = 0;
const PARTY_BAD_PLAYER_NAME: u32 = 1;
const PARTY_TARGET_NOT_IN_GROUP: u32 = 2;
const PARTY_ALREADY_IN_GROUP: u32 = 5;
const PARTY_NOT_IN_GROUP: u32 = 6;
const PARTY_NOT_LEADER: u32 = 7;

const CHAT_MSG_PARTY: u32 = 2;
const CHAT_MSG_GUILD: u32 = 4;
const CHAT_MSG_WHISPER: u32 = 7;
const CHAT_MSG_WHISPER_INFORM: u32 = 9;
const CHAT_MSG_CHANNEL: u32 = 0x11;

const GE_MOTD: u8 = 2;
const GE_JOINED: u8 = 3;
const GE_LEFT: u8 = 4;

const CANAL_YOU_JOINED: u8 = 0x02;
const CANAL_YOU_LEFT: u8 = 0x03;
const CANAL_NOT_MEMBER: u8 = 0x05;

const MAIL_SEND: u32 = 0;
const MAIL_MONEY_TAKEN: u32 = 1;
const MAIL_DELETED: u32 = 4;
const MAIL_OK: u32 = 0;
const MAIL_ERR_RECIPIENT_NOT_FOUND: u32 = 4;
const MAIL_ERR_NOT_ENOUGH_MONEY: u32 = 3;
const PAPETERIE: u32 = 41;
const ACHIEVEMENT_NIVEAU_10: u32 = 6;
const TEXT_EMOTE_WAVE: u32 = 101;
const EMOTE_ONESHOT_WAVE: u32 = 3;

/// Les opcodes que ce module traite.
pub fn concerne(opcode: u16) -> bool {
    matches!(
        opcode,
        opcodes::CMSG_CONTACT_LIST
            | opcodes::CMSG_ADD_FRIEND
            | opcodes::CMSG_DEL_FRIEND
            | opcodes::CMSG_ADD_IGNORE
            | opcodes::CMSG_DEL_IGNORE
            | opcodes::CMSG_SET_CONTACT_NOTES
            | opcodes::CMSG_WHO
            | opcodes::CMSG_GROUP_INVITE
            | opcodes::CMSG_GROUP_ACCEPT
            | opcodes::CMSG_GROUP_DECLINE
            | opcodes::CMSG_GROUP_UNINVITE
            | opcodes::CMSG_GROUP_SET_LEADER
            | opcodes::CMSG_GROUP_DISBAND
            | opcodes::MSG_RAID_READY_CHECK
            | opcodes::MSG_RAID_READY_CHECK_CONFIRM
            | opcodes::CMSG_GUILD_QUERY
            | opcodes::CMSG_GUILD_ROSTER
            | opcodes::CMSG_GUILD_INFO
            | opcodes::CMSG_GUILD_ACCEPT
            | opcodes::CMSG_GUILD_DECLINE
            | opcodes::CMSG_GUILD_LEAVE
            | opcodes::CMSG_GUILD_MOTD
            | opcodes::CMSG_GUILD_INVITE
            | opcodes::CMSG_JOIN_CHANNEL
            | opcodes::CMSG_LEAVE_CHANNEL
            | opcodes::CMSG_CHANNEL_LIST
            | opcodes::CMSG_GET_CHANNEL_MEMBER_COUNT
            | opcodes::CMSG_GAMEOBJ_USE
            | opcodes::CMSG_GET_MAIL_LIST
            | opcodes::CMSG_SEND_MAIL
            | opcodes::CMSG_MAIL_TAKE_MONEY
            | opcodes::CMSG_MAIL_MARK_AS_READ
            | opcodes::CMSG_MAIL_DELETE
            | opcodes::MSG_QUERY_NEXT_MAIL_TIME
            | opcodes::MSG_AUCTION_HELLO
            | opcodes::CMSG_AUCTION_LIST_ITEMS
            | opcodes::CMSG_AUCTION_LIST_OWNER_ITEMS
            | opcodes::CMSG_AUCTION_LIST_BIDDER_ITEMS
            | opcodes::CMSG_CALENDAR_GET_CALENDAR
            | opcodes::CMSG_TEXT_EMOTE
            | opcodes::CMSG_EMOTE
            | opcodes::MSG_MINIMAP_PING
            | opcodes::CMSG_PLAYED_TIME
            | opcodes::CMSG_WHOIS
            | opcodes::CMSG_GMTICKET_CREATE
            | opcodes::CMSG_GMTICKET_UPDATETEXT
            | opcodes::CMSG_GMTICKET_GETTICKET
            | opcodes::CMSG_GMTICKET_DELETETICKET
            | opcodes::CMSG_GMTICKET_SYSTEMSTATUS
            | opcodes::CMSG_GMRESPONSE_RESOLVE
            | opcodes::CMSG_TUTORIAL_FLAG
            | opcodes::CMSG_TUTORIAL_CLEAR
            | opcodes::CMSG_TUTORIAL_RESET
            | opcodes::CMSG_INSPECT
            | opcodes::MSG_PETITION_RENAME
            | opcodes::MSG_PETITION_DECLINE
            | opcodes::MSG_SAVE_GUILD_EMBLEM
            | opcodes::MSG_TABARDVENDOR_ACTIVATE
            | opcodes::MSG_QUERY_GUILD_BANK_TEXT
            | opcodes::CMSG_SET_GUILD_BANK_TEXT
            | opcodes::CMSG_BATTLEMASTER_HELLO
            | opcodes::CMSG_BATTLEFIELD_LIST
            | opcodes::CMSG_GROUP_UNINVITE_GUID
            | opcodes::CMSG_GROUP_CANCEL
            | opcodes::CMSG_GROUP_SWAP_SUB_GROUP
            | opcodes::CMSG_REQUEST_PARTY_MEMBER_STATS
            | opcodes::CMSG_LEAVE_BATTLEFIELD
            | opcodes::CMSG_PVP_QUEUE_STATS_REQUEST
            | opcodes::CMSG_COMPLAIN
            | opcodes::CMSG_REPORT_PVP_AFK
            | opcodes::CMSG_CHANNEL_DISPLAY_LIST
            | opcodes::CMSG_SET_CHANNEL_WATCH
            | opcodes::CMSG_CLEAR_CHANNEL_WATCH
            | opcodes::CMSG_DECLINE_CHANNEL_INVITE
            | opcodes::CMSG_LFG_GET_STATUS
            | opcodes::CMSG_LFG_SET_ROLES
            | opcodes::CMSG_CALENDAR_GUILD_FILTER
            | opcodes::CMSG_CALENDAR_ARENA_TEAM
            | opcodes::CMSG_CALENDAR_COMPLAIN
            | opcodes::CMSG_SET_SAVED_INSTANCE_EXTEND
            | opcodes::MSG_GUILD_BANK_MONEY_WITHDRAWN
            | opcodes::CMSG_GUILD_CREATE
            | opcodes::CMSG_PETITION_SHOWLIST
            | opcodes::CMSG_BUG
            | opcodes::CMSG_GM_REPORT_LAG
            | opcodes::CMSG_QUESTGIVER_QUEST_AUTOLAUNCH
            | opcodes::CMSG_SET_TAXI_BENCHMARK_MODE
            | opcodes::CMSG_PLAYER_LOGOUT
            | opcodes::CMSG_HEARTH_AND_RESURRECT
            | opcodes::CMSG_UNLEARN_SKILL
            | opcodes::CMSG_LEARN_PREVIEW_TALENTS
            | opcodes::CMSG_PET_CANCEL_AURA
            | opcodes::CMSG_FAR_SIGHT
            | opcodes::CMSG_CANCEL_TEMP_ENCHANTMENT
            | opcodes::CMSG_REMOVE_GLYPH
            | opcodes::CMSG_DISMISS_CRITTER
            | opcodes::CMSG_STABLE_REVIVE_PET
            | opcodes::CMSG_CANCEL_GROWTH_AURA
            | opcodes::CMSG_UPDATE_MISSILE_TRAJECTORY
            | opcodes::CMSG_UPDATE_PROJECTILE_POSITION
            | opcodes::CMSG_SET_LFG_COMMENT
            | opcodes::MSG_GUILD_PERMISSIONS
            | opcodes::MSG_GUILD_BANK_LOG_QUERY
            | opcodes::MSG_GUILD_EVENT_LOG_QUERY
            | opcodes::CMSG_GUILD_RANK
            | opcodes::CMSG_GUILD_ADD_RANK
            | opcodes::CMSG_GUILD_DEL_RANK
            | opcodes::CMSG_LFG_LFR_JOIN
            | opcodes::CMSG_LFG_LFR_LEAVE
    )
}

/// TSK-984 suite : masque de roles d'un inscrit au navigateur de raids, par classe
/// (2 tank, 4 soigneur, 8 degats).
fn roles_de_classe(classe: u8) -> u8 {
    match classe {
        1 | 6 => 2 | 8,
        2 | 11 => 2 | 4 | 8,
        5 | 7 => 4 | 8,
        _ => 8,
    }
}

/// La liste du navigateur de raids : les bots et le joueur, tous inscrits a `donjon`.
fn liste_de_raid(donjon: u32, perso: &Personnage, bots: &Bots) -> Envoi {
    use quest3d_net::world::lfg::{build_smsg_lfg_update_list, JoueurLfr};
    let inscrit = |p: &Personnage, commentaire: &str| JoueurLfr {
        guid: p.guid,
        niveau: p.niveau,
        classe: p.classe,
        race: p.race,
        commentaire: commentaire.to_string(),
        groupe: 0,
        roles: roles_de_classe(p.classe),
        zone: p.zone,
        statut: 1,
    };
    let mut joueurs: Vec<JoueurLfr> = bots.liste.iter().map(|b| inscrit(&b.perso, "LFR, connait les strats")).collect();
    joueurs.push(inscrit(perso, ""));
    let r = build_smsg_lfg_update_list(donjon, &[], &joueurs);
    (opcodes::SMSG_LFG_UPDATE_LIST, r.data)
}

fn horodatage() -> u32 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as u32).unwrap_or(0)
}

/// Heure compacte d'AzerothCore (`AppendPackedTime`) pour maintenant.
pub fn heure_compacte() -> u32 {
    let secondes = horodatage() as u64;
    let jours = secondes / 86_400;
    let heure = ((secondes % 86_400) / 3600) as u32;
    let minute = ((secondes % 3600) / 60) as u32;
    let jour_de_semaine = ((jours + 4) % 7) as u32;
    let z = jours as i64 + 719_468;
    let ere = z.div_euclid(146_097);
    let jour_de_l_ere = z - ere * 146_097;
    let annee_de_l_ere = (jour_de_l_ere - jour_de_l_ere / 1460 + jour_de_l_ere / 36_524 - jour_de_l_ere / 146_096) / 365;
    let jour_de_l_annee = jour_de_l_ere - (365 * annee_de_l_ere + annee_de_l_ere / 4 - annee_de_l_ere / 100);
    let mp = (5 * jour_de_l_annee + 2) / 153;
    let jour = (jour_de_l_annee - (153 * mp + 2) / 5 + 1) as u32;
    let mois = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let annee = (annee_de_l_ere + ere * 400 + if mois <= 2 { 1 } else { 0 }) as u32;
    minute | (heure << 6) | (jour_de_semaine << 11) | ((jour - 1) << 14) | ((mois - 1) << 20) | (annee.saturating_sub(2000) << 24)
}

/// Un membre du groupe courant (bot).
#[derive(Clone, Debug, PartialEq)]
pub struct MembreDeGroupe {
    pub guid: u64,
    pub nom: String,
}

/// Etat social d'une session.
pub struct Social {
    /// Guid des bots du groupe, dans l'ordre d'arrivee ; `chef` est le joueur ou un bot.
    pub groupe: Vec<MembreDeGroupe>,
    pub chef: Option<u64>,
    /// Bot qui a invite le joueur (en attente d'acceptation).
    pub invitation_de: Option<u64>,
    pub invitation_de_guilde: bool,
    pub canaux: HashMap<String, u32>,
    pub prochain_courrier: u32,
    /// Envois differes (reponses des bots).
    pub differes: Vec<(Instant, Envoi)>,
    pub connexion: Instant,
    pub niveau_10_annonce: bool,
    /// TSK-993 : ticket MJ ouvert (texte, ouverture) et reponse du MJ en attente de lecture.
    pub ticket: Option<(String, Instant)>,
    pub reponse_du_mj: bool,
    /// TSK-996 : texte des onglets du coffre de guilde et commentaire LFG.
    pub textes_de_banque: HashMap<u8, String>,
    pub commentaire_lfg: String,
    /// TSK-993 suite 3 : zone du joueur (alertes de defense), prochaine alerte, expiration de
    /// l'invitation d'un bot (`SMSG_GROUP_CANCEL`).
    pub zone: u32,
    pub prochaine_alerte: Instant,
    pub invitation_expire: Option<Instant>,
    /// TSK-999 : derniere liste de champs demandee (une redemande sous une seconde est temporisee).
    pub derniere_liste: Option<Instant>,
    /// TSK-1000 : canal dont le roster est surveille (`USERLIST_*` recus), mode de reference des vols.
    pub canal_surveille: Option<String>,
    pub mode_de_reference: bool,
}

/// TSK-999 : delai sous lequel `CMSG_BATTLEFIELD_LIST` repond `SMSG_BATTLEGROUND_INFO_THROTTLED`.
const TEMPORISATION_DE_LISTE: Duration = Duration::from_secs(1);

/// TSK-993 suite 3 : premiere alerte de zone apres ce delai, puis toutes les `PERIODE_D_ALERTE`.
const PREMIERE_ALERTE: Duration = Duration::from_secs(90);
const PERIODE_D_ALERTE: Duration = Duration::from_secs(600);
/// Une invitation de bot sans reponse est annulee apres ce delai.
const DELAI_D_INVITATION: Duration = Duration::from_secs(60);
/// `SMSG_PLAY_TIME_WARNING` a partir de trois heures de jeu cumulees (type « fatigue »).
const SEUIL_DE_FATIGUE: u32 = 3 * 3600;
const AVERTISSEMENT_FATIGUE: u32 = 1;

impl Default for Social {
    fn default() -> Self {
        Self::new()
    }
}

impl Social {
    pub fn new() -> Self {
        Self {
            groupe: Vec::new(),
            chef: None,
            invitation_de: None,
            invitation_de_guilde: false,
            canaux: HashMap::new(),
            prochain_courrier: 1,
            differes: Vec::new(),
            connexion: Instant::now(),
            niveau_10_annonce: false,
            ticket: None,
            reponse_du_mj: false,
            textes_de_banque: HashMap::new(),
            commentaire_lfg: String::new(),
            zone: 0,
            prochaine_alerte: Instant::now() + PREMIERE_ALERTE,
            invitation_expire: None,
            derniere_liste: None,
            canal_surveille: None,
            mode_de_reference: false,
        }
    }

    fn differer(&mut self, delai_ms: u64, envoi: Envoi) {
        self.differes.push((Instant::now() + Duration::from_millis(delai_ms), envoi));
    }

    /// Les envois differes dont l'heure est venue.
    pub fn a_envoyer(&mut self, maintenant: Instant) -> Vec<Envoi> {
        let (prets, reste): (Vec<_>, Vec<_>) = self.differes.drain(..).partition(|(t, _)| *t <= maintenant);
        self.differes = reste;
        let mut envois: Vec<Envoi> = prets.into_iter().map(|(_, e)| e).collect();
        // TSK-993 suite 3 : la zone du joueur est attaquee (kobolds), la defense l'annonce.
        if maintenant >= self.prochaine_alerte {
            self.prochaine_alerte = maintenant + PERIODE_D_ALERTE;
            let attaque = sys::build_zone_under_attack(self.zone);
            let defense = sys::build_defense_message(self.zone, "Les kobolds attaquent la mine d'Echo ! Les gardes repoussent l'assaut.");
            envois.push((attaque.opcode, attaque.data));
            envois.push((defense.opcode, defense.data));
        }
        // Une invitation de bot restee sans reponse est annulee.
        if self.invitation_expire.is_some_and(|t| maintenant >= t) {
            self.invitation_expire = None;
            if self.invitation_de.take().is_some() {
                envois.push((opcodes::SMSG_GROUP_CANCEL, Vec::new()));
            }
        }
        envois
    }

    /// Ce qui est envoye a l'entree en jeu : hauts faits, guilde si membre, courrier non lu.
    pub fn a_l_entree(&mut self, perso: &Personnage) -> Vec<Envoi> {
        self.zone = perso.zone;
        let mut envois = vec![paquet_de_tous_les_hauts_faits(perso)];
        // TSK-993 suite 3 : l'horloge du serveur ; l'avertissement de fatigue apres trois heures.
        envois.push((opcodes::SMSG_SERVERTIME, (SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as u32).unwrap_or(0)).to_le_bytes().to_vec()));
        if perso.temps_joue >= SEUIL_DE_FATIGUE {
            let a = sys::build_play_time_warning(AVERTISSEMENT_FATIGUE, perso.temps_joue as i32);
            envois.push((a.opcode, a.data));
        }
        if perso.guilde {
            envois.push(evenement_de_guilde(GE_MOTD, &[MOTD], None));
        }
        if perso.courriers.iter().any(|c| !c.lu) {
            envois.push((opcodes::SMSG_RECEIVED_MAIL, 0f32.to_le_bytes().to_vec()));
        }
        envois
    }

    /// Montee de niveau : haut fait « niveau 10 ».
    pub fn apres_montee(&mut self, perso: &Personnage) -> Vec<Envoi> {
        if perso.niveau >= 10 && !self.niveau_10_annonce {
            self.niveau_10_annonce = true;
            return vec![paquet_de_haut_fait_gagne(perso.guid, ACHIEVEMENT_NIVEAU_10)];
        }
        Vec::new()
    }

    /// Traite un paquet social ; `perso` est le joueur, `bots` les joueurs factices de la session.
    pub fn traiter(&mut self, opcode: u16, p: &mut Packet, perso: &mut Personnage, bots: &Bots) -> Vec<Envoi> {
        match opcode {
            opcodes::CMSG_CONTACT_LIST => vec![paquet_de_contacts(perso, bots)],
            opcodes::CMSG_ADD_FRIEND => {
                let nom = p.read_string();
                let _note = p.read_string();
                match bot_par_nom(bots, &nom) {
                    Some(b) if perso.amis.contains(&b.perso.guid) => vec![statut_d_ami(AMI_DEJA, b.perso.guid, None, None)],
                    Some(b) => {
                        perso.amis.push(b.perso.guid);
                        vec![statut_d_ami(AMI_AJOUTE_EN_LIGNE, b.perso.guid, Some(""), Some(&b.perso))]
                    }
                    None if nom.eq_ignore_ascii_case(&perso.nom) => vec![statut_d_ami(AMI_SOI, perso.guid, None, None)],
                    None => vec![statut_d_ami(AMI_INTROUVABLE, 0, None, None)],
                }
            }
            opcodes::CMSG_DEL_FRIEND => {
                let guid = p.read_u64();
                perso.amis.retain(|g| *g != guid);
                vec![statut_d_ami(AMI_RETIRE, guid, None, None)]
            }
            opcodes::CMSG_ADD_IGNORE => {
                let nom = p.read_string();
                match bot_par_nom(bots, &nom) {
                    Some(b) => {
                        if !perso.ignores.contains(&b.perso.guid) {
                            perso.ignores.push(b.perso.guid);
                        }
                        vec![statut_d_ami(IGNORE_AJOUTE, b.perso.guid, None, None)]
                    }
                    None => vec![statut_d_ami(AMI_INTROUVABLE, 0, None, None)],
                }
            }
            opcodes::CMSG_DEL_IGNORE => {
                let guid = p.read_u64();
                perso.ignores.retain(|g| *g != guid);
                vec![statut_d_ami(IGNORE_RETIRE, guid, None, None)]
            }
            opcodes::CMSG_SET_CONTACT_NOTES => Vec::new(),
            opcodes::CMSG_WHO => {
                let niveau_min = p.read_u32();
                let niveau_max = p.read_u32();
                let nom = p.read_string().to_lowercase();
                let _guilde = p.read_string();
                vec![paquet_de_qui(perso, bots, niveau_min, niveau_max, &nom)]
            }
            opcodes::CMSG_GROUP_INVITE => {
                let nom = p.read_string();
                self.inviter(perso, bots, &nom)
            }
            opcodes::CMSG_GROUP_ACCEPT => {
                self.invitation_expire = None;
                self.accepter_l_invitation(perso, bots)
            }
            opcodes::CMSG_GROUP_DECLINE => {
                self.invitation_de = None;
                self.invitation_expire = None;
                Vec::new()
            }
            opcodes::CMSG_GROUP_UNINVITE => {
                let nom = p.read_string();
                self.exclure(perso, &nom)
            }
            opcodes::CMSG_GROUP_SET_LEADER => {
                let guid = p.read_u64();
                self.promouvoir(perso, guid)
            }
            opcodes::CMSG_GROUP_DISBAND => self.quitter(perso),
            opcodes::MSG_RAID_READY_CHECK => {
                // TSK-993 suite 3 : sans groupe, le client est prevenu.
                if self.groupe.is_empty() {
                    return vec![(opcodes::SMSG_RAID_READY_CHECK_ERROR, Vec::new())];
                }
                let mut envois = vec![(opcodes::MSG_RAID_READY_CHECK, perso.guid.to_le_bytes().to_vec())];
                for (i, m) in self.groupe.iter().enumerate() {
                    let mut c = Packet::new(0);
                    c.write_u64(m.guid);
                    c.write_u8(1);
                    self.differes.push((Instant::now() + Duration::from_millis(300 * (i as u64 + 1)), (opcodes::MSG_RAID_READY_CHECK_CONFIRM, c.data)));
                }
                self.differes.push((Instant::now() + Duration::from_millis(300 * (self.groupe.len() as u64 + 1)), (opcodes::MSG_RAID_READY_CHECK_FINISHED, Vec::new())));
                envois.push(paquet_de_liste_de_groupe(perso, &self.groupe, self.chef.unwrap_or(perso.guid)));
                envois
            }
            opcodes::MSG_RAID_READY_CHECK_CONFIRM => Vec::new(),
            opcodes::CMSG_GUILD_QUERY => {
                let id = p.read_u32();
                vec![paquet_de_requete_de_guilde(id)]
            }
            opcodes::CMSG_GUILD_ROSTER => {
                if perso.guilde {
                    vec![paquet_de_roster(perso, bots)]
                } else {
                    // TSK-1157 : GUILD_COMMAND_ROSTER (5), ERR_GUILD_PLAYER_NOT_IN_GUILD (9), comme TrinityCore. Le code 2
                    // (ERR_ALREADY_IN_GUILD) faisait dire « Vous etes deja dans une guilde » a chaque entree en jeu.
                    vec![resultat_de_guilde(5, "", 9)]
                }
            }
            opcodes::CMSG_GUILD_INFO => {
                let mut r = Packet::new(0);
                r.write_string(GUILDE_NOM);
                r.write_u32(21);
                r.write_u32(10);
                r.write_u32(2026);
                r.write_u32(bots.liste.len() as u32 + u32::from(perso.guilde));
                r.write_u32(bots.liste.len() as u32 + u32::from(perso.guilde));
                vec![(opcodes::SMSG_GUILD_INFO, r.data)]
            }
            opcodes::CMSG_GUILD_ACCEPT => {
                if !self.invitation_de_guilde || perso.guilde {
                    return Vec::new();
                }
                self.invitation_de_guilde = false;
                perso.guilde = true;
                let mut champs = Champs::nouveau();
                champs.poser(champs::PLAYER_GUILDID, GUILDE_ID);
                champs.poser(champs::PLAYER_GUILDRANK, rang_du_joueur());
                vec![
                    evenement_de_guilde(GE_JOINED, &[perso.nom.as_str()], Some(perso.guid)),
                    evenement_de_guilde(GE_MOTD, &[MOTD], None),
                    (opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(perso.guid, &champs)),
                ]
            }
            opcodes::CMSG_GUILD_DECLINE => {
                self.invitation_de_guilde = false;
                Vec::new()
            }
            opcodes::CMSG_GUILD_LEAVE => {
                if !perso.guilde {
                    return vec![resultat_de_guilde(3, "", 9)];
                }
                perso.guilde = false;
                let mut champs = Champs::nouveau();
                champs.poser(champs::PLAYER_GUILDID, 0);
                champs.poser(champs::PLAYER_GUILDRANK, 0);
                vec![evenement_de_guilde(GE_LEFT, &[perso.nom.as_str()], Some(perso.guid)), resultat_de_guilde(3, &perso.nom, 0), (opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(perso.guid, &champs))]
            }
            opcodes::CMSG_GUILD_MOTD => {
                let texte = p.read_string();
                if perso.guilde {
                    vec![evenement_de_guilde(GE_MOTD, &[texte.as_str()], None)]
                } else {
                    vec![resultat_de_guilde(11, "", 9)] // GUILD_COMMAND_EDIT_MOTD, pas de guilde
                }
            }
            opcodes::CMSG_GUILD_INVITE => {
                let nom = p.read_string();
                match bot_par_nom(bots, &nom) {
                    Some(_) => vec![resultat_de_guilde(1, &nom, 3)], // ERR_ALREADY_IN_GUILD_S : les bots y sont deja
                    None => vec![resultat_de_guilde(1, &nom, 11)],  // ERR_GUILD_PLAYER_NOT_FOUND_S
                }
            }
            opcodes::CMSG_JOIN_CHANNEL => {
                let id = p.read_u32();
                let _ = p.read_u8();
                let _ = p.read_u8();
                let nom = p.read_string();
                let _mot_de_passe = p.read_string();
                let id = if id != 0 { id } else { self.canaux.len() as u32 + 100 };
                self.canaux.insert(nom.clone(), id);
                let mut r = Packet::new(0);
                r.write_u8(CANAL_YOU_JOINED);
                r.write_string(&nom);
                r.write_u8(if id < 100 { 0x19 } else { 0x00 });
                r.write_u32(id);
                r.write_u32(0);
                let mut envois = vec![(opcodes::SMSG_CHANNEL_NOTIFY, r.data)];
                if let Some(b) = bots.liste.first() {
                    let texte = if nom.to_lowercase().starts_with("trade") || nom.to_lowercase().starts_with("commerce") { "WTS linen cloth, cheap!" } else { "Welcome to the channel!" };
                    self.differer(1200, message_de_canal(b.perso.guid, &nom, texte));
                }
                envois.extend(Vec::new());
                envois
            }
            opcodes::CMSG_LEAVE_CHANNEL => {
                let _ = p.read_u32();
                let nom = p.read_string();
                let mut r = Packet::new(0);
                match self.canaux.remove(&nom) {
                    Some(id) => {
                        r.write_u8(CANAL_YOU_LEFT);
                        r.write_string(&nom);
                        r.write_u32(id);
                        r.write_u8(0);
                    }
                    None => {
                        r.write_u8(CANAL_NOT_MEMBER);
                        r.write_string(&nom);
                    }
                }
                vec![(opcodes::SMSG_CHANNEL_NOTIFY, r.data)]
            }
            opcodes::CMSG_CHANNEL_LIST | opcodes::CMSG_CHANNEL_DISPLAY_LIST => {
                let nom = p.read_string();
                let mut r = Packet::new(0);
                r.write_u8(1);
                r.write_string(&nom);
                r.write_u8(0);
                r.write_u32(bots.liste.len() as u32 + 1);
                r.write_u64(perso.guid);
                r.write_u8(0x08); // proprietaire
                for b in &bots.liste {
                    r.write_u64(b.perso.guid);
                    r.write_u8(0);
                }
                vec![(opcodes::SMSG_CHANNEL_LIST, r.data)]
            }
            opcodes::CMSG_GET_CHANNEL_MEMBER_COUNT => {
                let nom = p.read_string();
                let mut r = Packet::new(0);
                r.write_string(&nom);
                r.write_u8(0);
                r.write_u32(bots.liste.len() as u32 + 1);
                vec![(opcodes::SMSG_CHANNEL_MEMBER_COUNT, r.data)]
            }
            opcodes::CMSG_GAMEOBJ_USE => {
                // Une boite aux lettres (type 19) ouvre le courrier ; les autres objets n'ont pas d'usage ici.
                let guid = p.read_u64();
                vec![(opcodes::SMSG_SHOW_MAILBOX, guid.to_le_bytes().to_vec())]
            }
            opcodes::CMSG_GET_MAIL_LIST => vec![paquet_de_courriers(perso)],
            opcodes::CMSG_SEND_MAIL => {
                let _boite = p.read_u64();
                let destinataire = p.read_string();
                let sujet = p.read_string();
                let corps = p.read_string();
                let _papeterie = p.read_u32();
                let _ = p.read_u32();
                let n = p.read_u8();
                for _ in 0..n {
                    let _ = p.read_u8();
                    let _ = p.read_u64();
                }
                let argent = p.read_u32();
                let _cod = p.read_u32();
                let port = 30 + argent;
                if perso.argent < port {
                    return vec![resultat_de_courrier(0, MAIL_SEND, MAIL_ERR_NOT_ENOUGH_MONEY)];
                }
                let a_soi = destinataire.eq_ignore_ascii_case(&perso.nom);
                let bot = bot_par_nom(bots, &destinataire).map(|b| b.perso.clone());
                if !a_soi && bot.is_none() {
                    return vec![resultat_de_courrier(0, MAIL_SEND, MAIL_ERR_RECIPIENT_NOT_FOUND)];
                }
                perso.argent -= port;
                let mut envois = vec![resultat_de_courrier(0, MAIL_SEND, MAIL_OK), (opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(perso.guid, &crate::quetes::champs_de_progression(perso, &[])))];
                let id = self.prochain_courrier;
                self.prochain_courrier += 1;
                if a_soi {
                    perso.courriers.push(Courrier { id, expediteur: perso.guid, sujet, corps, argent, lu: false });
                    envois.push((opcodes::SMSG_RECEIVED_MAIL, 0f32.to_le_bytes().to_vec()));
                } else if let Some(b) = bot {
                    // Le bot repond par courrier, et renvoie l'argent.
                    perso.courriers.push(Courrier { id, expediteur: b.guid, sujet: format!("Re: {sujet}"), corps: format!("Thanks for your letter, {}!", perso.nom), argent, lu: false });
                    self.differer(1500, (opcodes::SMSG_RECEIVED_MAIL, 0f32.to_le_bytes().to_vec()));
                }
                envois
            }
            opcodes::CMSG_MAIL_TAKE_MONEY => {
                let _boite = p.read_u64();
                let id = p.read_u32();
                let Some(c) = perso.courriers.iter_mut().find(|c| c.id == id) else {
                    return vec![resultat_de_courrier(id, MAIL_MONEY_TAKEN, 1)];
                };
                let argent = std::mem::take(&mut c.argent);
                perso.argent = perso.argent.saturating_add(argent);
                vec![resultat_de_courrier(id, MAIL_MONEY_TAKEN, MAIL_OK), (opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(perso.guid, &crate::quetes::champs_de_progression(perso, &[])))]
            }
            opcodes::CMSG_MAIL_MARK_AS_READ => {
                let _boite = p.read_u64();
                let id = p.read_u32();
                if let Some(c) = perso.courriers.iter_mut().find(|c| c.id == id) {
                    c.lu = true;
                }
                Vec::new()
            }
            opcodes::CMSG_MAIL_DELETE => {
                let _boite = p.read_u64();
                let id = p.read_u32();
                perso.courriers.retain(|c| c.id != id);
                vec![resultat_de_courrier(id, MAIL_DELETED, MAIL_OK)]
            }
            opcodes::MSG_QUERY_NEXT_MAIL_TIME => {
                let non_lus: Vec<&Courrier> = perso.courriers.iter().filter(|c| !c.lu).collect();
                let mut r = Packet::new(0);
                r.write_f32(if non_lus.is_empty() { -86_400.0 } else { 0.0 });
                r.write_u32(non_lus.len() as u32);
                for c in non_lus {
                    r.write_u64(c.expediteur);
                    r.write_u32(0);
                    r.write_u32(0);
                    r.write_u32(PAPETERIE);
                    r.write_f32(0.0);
                }
                vec![(opcodes::MSG_QUERY_NEXT_MAIL_TIME, r.data)]
            }
            opcodes::MSG_AUCTION_HELLO => {
                let guid = p.read_u64();
                let mut r = Packet::new(0);
                r.write_u64(guid);
                r.write_u32(7); // maison des ventes neutre (Booty Bay)
                r.write_u8(1);
                vec![(opcodes::MSG_AUCTION_HELLO, r.data)]
            }
            opcodes::CMSG_AUCTION_LIST_ITEMS | opcodes::CMSG_AUCTION_LIST_OWNER_ITEMS | opcodes::CMSG_AUCTION_LIST_BIDDER_ITEMS => {
                let mut r = Packet::new(0);
                r.write_u32(0);
                r.write_u32(0);
                r.write_u32(300);
                let op = match opcode {
                    opcodes::CMSG_AUCTION_LIST_OWNER_ITEMS => opcodes::SMSG_AUCTION_OWNER_LIST_RESULT,
                    opcodes::CMSG_AUCTION_LIST_BIDDER_ITEMS => opcodes::SMSG_AUCTION_BIDDER_LIST_RESULT,
                    _ => opcodes::SMSG_AUCTION_LIST_RESULT,
                };
                vec![(op, r.data)]
            }
            opcodes::CMSG_CALENDAR_GET_CALENDAR => {
                let mut r = Packet::new(0);
                r.write_u32(0); // invitations
                r.write_u32(0); // evenements
                r.write_u32(horodatage());
                r.write_u32(heure_compacte());
                r.write_u32(0); // verrous d'instance
                r.write_u32(0); // remises a zero de raid
                r.write_u32(0); // fetes
                vec![(opcodes::SMSG_CALENDAR_SEND_CALENDAR, r.data)]
            }
            opcodes::CMSG_TEXT_EMOTE => {
                let emote_texte = p.read_u32();
                let emote = p.read_u32();
                let cible = p.read_u64();
                let nom_de_la_cible = bots.par_guid(cible).map(|b| b.perso.nom.clone()).unwrap_or_default();
                let mut envois = vec![emote_textuelle(perso.guid, emote_texte, emote, &nom_de_la_cible)];
                if emote != 0 {
                    envois.push(emote_animee(perso.guid, emote));
                }
                if let Some(b) = bots.par_guid(cible) {
                    self.differer(1000, emote_textuelle(b.perso.guid, TEXT_EMOTE_WAVE, EMOTE_ONESHOT_WAVE, &perso.nom));
                    self.differer(1000, emote_animee(b.perso.guid, EMOTE_ONESHOT_WAVE));
                }
                envois
            }
            opcodes::CMSG_EMOTE => {
                let emote = p.read_u32();
                vec![emote_animee(perso.guid, emote)]
            }
            opcodes::MSG_MINIMAP_PING => {
                let x = p.read_f32();
                let y = p.read_f32();
                let ping = |guid: u64, x: f32, y: f32| {
                    let mut r = Packet::new(0);
                    r.write_u64(guid);
                    r.write_f32(x);
                    r.write_f32(y);
                    (opcodes::MSG_MINIMAP_PING, r.data)
                };
                // Un coequipier repond en pointant juste a cote, pour voir deux pings sur la minimap.
                if let Some(m) = self.groupe.first() {
                    self.differer(800, ping(m.guid, x + 0.05, y - 0.05));
                }
                vec![ping(perso.guid, x, y)]
            }
            // TSK-993 : un MJ bot repond au ticket ; les tutoriels vus sont sauves.
            opcodes::CMSG_GMTICKET_CREATE => {
                let _carte = p.read_u32();
                let (_x, _y, _z) = (p.read_f32(), p.read_f32(), p.read_f32());
                let texte = p.read_string();
                if self.ticket.is_some() {
                    return vec![(opcodes::SMSG_GMTICKET_CREATE, TICKET_DEJA_OUVERT.to_le_bytes().to_vec())];
                }
                self.ticket = Some((texte.clone(), Instant::now()));
                self.reponse_du_mj = true;
                let reponse = [
                    "Bonjour, ici le MJ de Quest3D.".to_string(),
                    format!("J'ai bien lu votre demande : \"{}\".", texte.chars().take(60).collect::<String>()),
                    "Sur ce serveur local, tout se regle en vous deconnectant et en revenant.".to_string(),
                ];
                let refs: Vec<&str> = reponse.iter().map(String::as_str).collect();
                for (delai, paquet) in [
                    (1200, sys::build_gm_ticket_status_update(sys::TICKET_MIS_A_JOUR)),
                    (1200, sys::build_gmresponse_received(1, 1, &texte, &refs)),
                    (1200, sys::build_gmresponse_status_update(true)),
                    (1500, quest3d_net::world::chat::build_gm_message_chat(quest3d_net::world::chat::CHAT_MSG_WHISPER, GUID_DU_MJ, "Mj", "Votre ticket a recu une reponse.")),
                ] {
                    self.differer(delai, (paquet.opcode, paquet.data));
                }
                vec![(opcodes::SMSG_GMTICKET_CREATE, TICKET_CREE.to_le_bytes().to_vec())]
            }
            opcodes::CMSG_GMTICKET_UPDATETEXT => {
                let texte = p.read_string();
                match self.ticket.as_mut() {
                    Some(t) => {
                        t.0 = texte;
                        vec![(opcodes::SMSG_GMTICKET_UPDATETEXT, TICKET_CREE.to_le_bytes().to_vec())]
                    }
                    None => vec![(opcodes::SMSG_GMTICKET_UPDATETEXT, TICKET_ABSENT.to_le_bytes().to_vec())],
                }
            }
            opcodes::CMSG_GMTICKET_GETTICKET => {
                let mut r = Packet::new(0);
                match &self.ticket {
                    Some((texte, depuis)) => {
                        r.write_u8(STATUT_AVEC_TEXTE);
                        r.write_string(texte);
                        r.write_u32(depuis.elapsed().as_secs() as u32);
                        r.write_u32(0);
                        r.write_f32(0.0);
                        r.write_u8(if self.reponse_du_mj { 1 } else { 0 });
                        r.write_u8(0);
                    }
                    None => r.write_u8(STATUT_SANS_TICKET),
                }
                vec![(opcodes::SMSG_GMTICKET_GETTICKET, r.data)]
            }
            opcodes::CMSG_GMTICKET_DELETETICKET | opcodes::CMSG_GMRESPONSE_RESOLVE => {
                let avait = self.ticket.take().is_some();
                self.reponse_du_mj = false;
                let mut envois = Vec::new();
                if opcode == opcodes::CMSG_GMTICKET_DELETETICKET {
                    envois.push((opcodes::SMSG_GMTICKET_DELETETICKET, (if avait { TICKET_SUPPRIME } else { TICKET_ABSENT }).to_le_bytes().to_vec()));
                }
                if avait {
                    let s = sys::build_gmresponse_status_update(false);
                    envois.push((s.opcode, s.data));
                    let s = sys::build_gm_ticket_status_update(sys::TICKET_FERME);
                    envois.push((s.opcode, s.data));
                }
                envois
            }
            opcodes::CMSG_GMTICKET_SYSTEMSTATUS => vec![(opcodes::SMSG_GMTICKET_SYSTEMSTATUS, 1u32.to_le_bytes().to_vec())],
            // TSK-996 : reponses minimales (inspection, charte, embleme, tabard, texte de coffre, maitre de guerre, LFG).
            opcodes::CMSG_INSPECT => {
                let guid = p.read_u64();
                let cible = if guid == perso.guid { Some(perso.clone()) } else { bots.par_guid(guid).map(|b| b.perso.clone()) };
                let Some(cible) = cible else { return Vec::new() };
                let arme = crate::personnages::arme_de_depart(cible.classe).entree;
                let fiche = quest3d_net::world::inspect::InspectTalent { guid: cible.guid, points_libres: 0, specialisation_active: 0, talents: vec![Vec::new()], glyphes: vec![Vec::new()], objets: vec![(15, arme, Vec::new())] };
                let r = quest3d_net::world::inspect::build_inspect_talent(&fiche);
                vec![(r.opcode, r.data)]
            }
            opcodes::MSG_PETITION_RENAME => {
                let charte = p.read_u64();
                let nom = p.read_string();
                let mut r = Packet::new(0);
                r.write_u64(charte);
                r.write_string(&nom);
                vec![(opcodes::MSG_PETITION_RENAME, r.data)]
            }
            opcodes::MSG_PETITION_DECLINE => {
                let _charte = p.read_u64();
                vec![(opcodes::MSG_PETITION_DECLINE, perso.guid.to_le_bytes().to_vec())]
            }
            opcodes::MSG_SAVE_GUILD_EMBLEM => {
                let _pnj = p.read_u64();
                let resultat: u32 = if perso.guilde { 0 } else { 1 };
                vec![(opcodes::MSG_SAVE_GUILD_EMBLEM, resultat.to_le_bytes().to_vec())]
            }
            opcodes::MSG_TABARDVENDOR_ACTIVATE => {
                let pnj = p.read_u64();
                vec![(opcodes::MSG_TABARDVENDOR_ACTIVATE, pnj.to_le_bytes().to_vec())]
            }
            opcodes::CMSG_SET_GUILD_BANK_TEXT => {
                let onglet = p.read_u8();
                let texte = p.read_string();
                self.textes_de_banque.insert(onglet, texte.clone());
                let mut r = Packet::new(0);
                r.write_u8(onglet);
                r.write_string(&texte);
                vec![(opcodes::MSG_QUERY_GUILD_BANK_TEXT, r.data)]
            }
            opcodes::MSG_QUERY_GUILD_BANK_TEXT => {
                let onglet = p.read_u8();
                let mut r = Packet::new(0);
                r.write_u8(onglet);
                r.write_string(self.textes_de_banque.get(&onglet).map(String::as_str).unwrap_or(""));
                vec![(opcodes::MSG_QUERY_GUILD_BANK_TEXT, r.data)]
            }
            opcodes::CMSG_BATTLEMASTER_HELLO => {
                let maitre = p.read_u64();
                let r = quest3d_net::world::pvp::build_battlefield_list_response(maitre, 2, &[]);
                vec![(r.opcode, r.data)]
            }
            opcodes::CMSG_BATTLEFIELD_LIST => {
                let type_bg = p.read_u32();
                // TSK-999 : une liste redemandee sous une seconde est temporisee, comme AzerothCore.
                let maintenant = Instant::now();
                if self.derniere_liste.is_some_and(|d| maintenant.duration_since(d) < TEMPORISATION_DE_LISTE) {
                    return vec![(opcodes::SMSG_BATTLEGROUND_INFO_THROTTLED, Vec::new())];
                }
                self.derniere_liste = Some(maintenant);
                let r = quest3d_net::world::pvp::build_battlefield_list_response(0, type_bg, &[]);
                vec![(r.opcode, r.data)]
            }
            // TSK-999 : gestes de groupe et de champ de bataille restants.
            opcodes::CMSG_GROUP_UNINVITE_GUID => {
                let guid = p.read_u64();
                let _motif = p.read_string();
                match self.groupe.iter().find(|m| m.guid == guid).map(|m| m.nom.clone()) {
                    Some(nom) => self.exclure(perso, &nom),
                    None => vec![resultat_de_groupe(1, "", PARTY_TARGET_NOT_IN_GROUP)],
                }
            }
            opcodes::CMSG_GROUP_CANCEL => {
                self.invitation_de = None;
                self.invitation_expire = None;
                Vec::new()
            }
            opcodes::CMSG_GROUP_SWAP_SUB_GROUP => {
                let premier = p.read_string();
                let second = p.read_string();
                // Pas de raid sur le serveur local : les deux membres restent dans le seul sous-groupe,
                // la liste est renvoyee si les deux sont du groupe.
                let du_groupe = |nom: &str| nom.eq_ignore_ascii_case(&perso.nom) || self.groupe.iter().any(|m| m.nom.eq_ignore_ascii_case(nom));
                if self.groupe.is_empty() {
                    vec![resultat_de_groupe(0, &premier, PARTY_NOT_IN_GROUP)]
                } else if !du_groupe(&premier) || !du_groupe(&second) {
                    vec![resultat_de_groupe(0, if du_groupe(&premier) { &second } else { &premier }, PARTY_TARGET_NOT_IN_GROUP)]
                } else {
                    vec![paquet_de_liste_de_groupe(perso, &self.groupe, self.chef.unwrap_or(perso.guid))]
                }
            }
            opcodes::CMSG_REQUEST_PARTY_MEMBER_STATS => {
                let guid = p.read_u64();
                match bots.par_guid(guid).filter(|_| self.groupe.iter().any(|m| m.guid == guid)) {
                    Some(bot) => vec![paquet_de_statistiques_completes(guid, bot.perso.niveau, bot.perso.zone)],
                    None => Vec::new(),
                }
            }
            opcodes::CMSG_LEAVE_BATTLEFIELD => {
                // Aucun champ en cours : le statut « aucun » de la file 0.
                let mut r = Packet::new(0);
                r.write_u32(0);
                r.write_u64(0);
                vec![(opcodes::SMSG_BATTLEFIELD_STATUS, r.data)]
            }
            opcodes::CMSG_PVP_QUEUE_STATS_REQUEST => Vec::new(),
            // TSK-1000 : requetes et signalements restants.
            opcodes::CMSG_COMPLAIN => {
                let plainte = quest3d_net::world::requetes::lire_complain(p);
                eprintln!("[social] plainte de {} : {plainte:?}", perso.nom);
                let r = quest3d_net::world::requetes::build_complain_result();
                vec![(r.opcode, r.data)]
            }
            opcodes::CMSG_REPORT_PVP_AFK => {
                // Aucun champ de bataille sur le serveur local : le signalement est refuse.
                let guid = p.read_u64();
                let r = quest3d_net::world::requetes::build_report_pvp_afk_result(quest3d_net::world::requetes::AFK_PAS_EN_CHAMP, guid);
                vec![(r.opcode, r.data)]
            }
            opcodes::CMSG_SET_CHANNEL_WATCH => {
                let nom = p.read_string();
                self.canal_surveille = (!nom.is_empty()).then_some(nom);
                Vec::new()
            }
            opcodes::CMSG_CLEAR_CHANNEL_WATCH => {
                let nom = p.read_string();
                if self.canal_surveille.as_deref().is_some_and(|c| c.eq_ignore_ascii_case(&nom)) {
                    self.canal_surveille = None;
                }
                Vec::new()
            }
            opcodes::CMSG_DECLINE_CHANNEL_INVITE | opcodes::CMSG_CALENDAR_COMPLAIN | opcodes::CMSG_SET_SAVED_INSTANCE_EXTEND | opcodes::CMSG_GUILD_CREATE | opcodes::CMSG_GM_REPORT_LAG
            | opcodes::CMSG_QUESTGIVER_QUEST_AUTOLAUNCH | opcodes::CMSG_PLAYER_LOGOUT | opcodes::CMSG_HEARTH_AND_RESURRECT | opcodes::CMSG_UNLEARN_SKILL => Vec::new(),
            // TSK-1001 : sans familier a auras, point de vue, enchantement temporaire, glyphe,
            // mascotte, ecurie ni projectile simule sur le serveur local : acceptes sans effet.
            opcodes::CMSG_PET_CANCEL_AURA | opcodes::CMSG_FAR_SIGHT | opcodes::CMSG_CANCEL_TEMP_ENCHANTMENT | opcodes::CMSG_REMOVE_GLYPH | opcodes::CMSG_DISMISS_CRITTER
            | opcodes::CMSG_STABLE_REVIVE_PET | opcodes::CMSG_CANCEL_GROWTH_AURA | opcodes::CMSG_UPDATE_MISSILE_TRAJECTORY | opcodes::CMSG_UPDATE_PROJECTILE_POSITION => Vec::new(),
            opcodes::CMSG_LFG_GET_STATUS => {
                // Hors de toute file : une mise a jour « retire de la file » pour le joueur et le groupe.
                let corps = vec![LFG_UPDATETYPE_RETIRE, 0];
                vec![(opcodes::SMSG_LFG_UPDATE_PLAYER, corps.clone()), (opcodes::SMSG_LFG_UPDATE_PARTY, corps)]
            }
            opcodes::CMSG_LFG_SET_ROLES => {
                let roles = p.read_u8();
                if self.groupe.is_empty() {
                    return Vec::new();
                }
                let r = quest3d_net::world::requetes::build_lfg_role_chosen(perso.guid, roles as u32);
                vec![(r.opcode, r.data)]
            }
            opcodes::CMSG_CALENDAR_GUILD_FILTER => {
                let niveau_min = p.read_u32();
                let niveau_max = p.read_u32();
                let _rang_min = p.read_u32();
                // Les bots sont la guilde du serveur local : ceux du niveau demande.
                let guids: Vec<u64> = if perso.guilde { bots.liste.iter().filter(|b| (niveau_min..=niveau_max).contains(&u32::from(b.perso.niveau))).map(|b| b.perso.guid).collect() } else { Vec::new() };
                let r = quest3d_net::world::requetes::build_calendar_invites_de_masse(opcodes::SMSG_CALENDAR_FILTER_GUILD, &guids);
                vec![(r.opcode, r.data)]
            }
            opcodes::CMSG_CALENDAR_ARENA_TEAM => {
                let _equipe = p.read_u32();
                let r = quest3d_net::world::requetes::build_calendar_invites_de_masse(opcodes::SMSG_CALENDAR_ARENA_TEAM, &[]);
                vec![(r.opcode, r.data)]
            }
            opcodes::MSG_GUILD_BANK_MONEY_WITHDRAWN => {
                if !perso.guilde {
                    return Vec::new();
                }
                let r = quest3d_net::world::requetes::build_guild_bank_money_withdrawn(-1);
                vec![(r.opcode, r.data)]
            }
            opcodes::CMSG_PETITION_SHOWLIST => {
                let pnj = p.read_u64();
                vec![liste_des_chartes(pnj)]
            }
            opcodes::CMSG_BUG => {
                if let Some((suggestion, texte, categorie)) = quest3d_net::world::requetes::lire_bug(p) {
                    eprintln!("[social] {} de {} ({categorie}) : {texte}", if suggestion { "suggestion" } else { "bogue" }, perso.nom);
                }
                Vec::new()
            }
            opcodes::CMSG_SET_TAXI_BENCHMARK_MODE => {
                self.mode_de_reference = p.read_u8() != 0;
                Vec::new()
            }
            opcodes::CMSG_LEARN_PREVIEW_TALENTS => {
                let talents = quest3d_net::world::requetes::lire_learn_preview_talents(p);
                eprintln!("[social] {} talents d'apercu demandes par {} (sans talents sur le serveur local)", talents.len(), perso.nom);
                Vec::new()
            }
            opcodes::CMSG_SET_LFG_COMMENT => {
                self.commentaire_lfg = p.read_string();
                Vec::new()
            }
            opcodes::CMSG_TUTORIAL_FLAG => {
                let indice = p.read_u32();
                if indice < 256 {
                    perso.tutoriels[(indice / 32) as usize] |= 1 << (indice % 32);
                }
                Vec::new()
            }
            opcodes::CMSG_TUTORIAL_CLEAR => {
                perso.tutoriels = [0xFFFF_FFFF; 8];
                Vec::new()
            }
            opcodes::CMSG_TUTORIAL_RESET => {
                perso.tutoriels = [0; 8];
                Vec::new()
            }
            // TSK-984 lot S : `/whois` (texte d'AzerothCore), droits, journaux et rangs de guilde.
            opcodes::CMSG_WHOIS => {
                let nom = p.read_string();
                let mut r = Packet::new(0);
                r.write_string(&match bot_par_nom(bots, &nom) {
                    Some(b) => format!("{}'s account is 'bot', e-mail: 'bot@quest3d.local', last ip: '127.0.0.1'", b.perso.nom),
                    None if nom.eq_ignore_ascii_case(&perso.nom) => format!("{}'s account is 'local', e-mail: 'local@quest3d.local', last ip: '127.0.0.1'", perso.nom),
                    None => "Player not found".to_string(),
                });
                vec![(opcodes::SMSG_WHOIS, r.data)]
            }
            opcodes::MSG_GUILD_PERMISSIONS => {
                if !perso.guilde {
                    return Vec::new();
                }
                let mut r = Packet::new(0);
                r.write_u32(rang_du_joueur());
                r.write_u32(0x0000_00FF);
                r.write_u32(0);
                r.write_u8(0);
                for _ in 0..6 {
                    r.write_u32(0);
                    r.write_u32(0);
                }
                vec![(opcodes::MSG_GUILD_PERMISSIONS, r.data)]
            }
            opcodes::MSG_GUILD_BANK_LOG_QUERY => {
                let onglet = p.read_u8();
                if !perso.guilde {
                    return Vec::new();
                }
                // L'onglet de l'or (6) a un depot du premier bot ; les onglets d'objets sont vides (pas de coffre).
                let mut r = Packet::new(0);
                r.write_u8(onglet);
                if onglet == 6 && !bots.liste.is_empty() {
                    r.write_u8(1);
                    r.write_u8(4); // depot d'or
                    r.write_u64(bots.liste[0].perso.guid);
                    r.write_u32(12_500);
                    r.write_u32(3600);
                } else {
                    r.write_u8(0);
                }
                vec![(opcodes::MSG_GUILD_BANK_LOG_QUERY, r.data)]
            }
            opcodes::MSG_GUILD_EVENT_LOG_QUERY => {
                if !perso.guilde {
                    return Vec::new();
                }
                let mut r = Packet::new(0);
                let chef = bots.liste.first().map(|b| b.perso.guid);
                #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
                let mut lignes: Vec<(u8, u64, Option<u64>, Option<u8>, u32)> = vec![(2, perso.guid, None, None, 60)];
                if let Some(chef) = chef {
                    lignes.push((1, chef, Some(perso.guid), None, 120));
                    if let Some(second) = bots.liste.get(1) {
                        lignes.push((3, chef, Some(second.perso.guid), Some(1), 3600));
                    }
                }
                r.write_u8(lignes.len() as u8);
                for (genre, j1, j2, rang, depuis) in lignes {
                    r.write_u8(genre);
                    r.write_u64(j1);
                    if let Some(j2) = j2 {
                        r.write_u64(j2);
                    }
                    if let Some(rang) = rang {
                        r.write_u8(rang);
                    }
                    r.write_u32(depuis);
                }
                vec![(opcodes::MSG_GUILD_EVENT_LOG_QUERY, r.data)]
            }
            // Le joueur n'est pas le maitre (le premier bot l'est) : ERR_GUILD_PERMISSIONS sur CHANGE_RANK (16).
            opcodes::CMSG_GUILD_RANK | opcodes::CMSG_GUILD_ADD_RANK | opcodes::CMSG_GUILD_DEL_RANK => {
                vec![resultat_de_guilde(16, "", if perso.guilde { 8 } else { 9 })]
            }
            // TSK-984 suite : navigateur de raids ; tous les bots y sont inscrits.
            opcodes::CMSG_LFG_LFR_JOIN => {
                let donjon = p.read_u32();
                vec![liste_de_raid(donjon, perso, bots)]
            }
            opcodes::CMSG_LFG_LFR_LEAVE => {
                let donjon = p.read_u32();
                let r = quest3d_net::world::lfg::build_smsg_lfg_update_list(donjon, &[], &[]);
                vec![(opcodes::SMSG_LFG_UPDATE_LIST, r.data)]
            }
            opcodes::CMSG_PLAYED_TIME => {
                let afficher = if p.has_remaining(1) { p.read_u8() } else { 1 };
                let session = self.connexion.elapsed().as_secs() as u32;
                let mut r = Packet::new(0);
                r.write_u32(perso.temps_joue + session);
                r.write_u32(perso.temps_joue + session);
                r.write_u8(afficher);
                vec![(opcodes::SMSG_PLAYED_TIME, r.data)]
            }
            _ => Vec::new(),
        }
    }

    /// `CMSG_MESSAGECHAT` de groupe, de guilde, de canal ou chuchote ; `None` si le genre n'est pas
    /// social (le monde traite dire, crier, emote).
    pub fn discuter(&mut self, genre: u32, langue: u32, p: &mut Packet, perso: &Personnage, bots: &Bots) -> Option<Vec<Envoi>> {
        match genre {
            CHAT_MSG_PARTY => {
                let texte = p.read_string();
                if self.groupe.is_empty() {
                    return Some(vec![message_systeme("You aren't in a party.")]);
                }
                let mut envois = vec![message_simple(CHAT_MSG_PARTY as u8, langue, perso.guid, &texte)];
                if let Some(m) = self.groupe.first() {
                    self.differer(900, message_simple(CHAT_MSG_PARTY as u8, langue, m.guid, &reponse_du_bot(&texte)));
                }
                envois.extend(Vec::new());
                Some(envois)
            }
            CHAT_MSG_GUILD => {
                let texte = p.read_string();
                if !perso.guilde {
                    return Some(vec![message_systeme("You are not in a guild.")]);
                }
                let mut envois = vec![message_simple(CHAT_MSG_GUILD as u8, langue, perso.guid, &texte)];
                if let Some(b) = bots.liste.first() {
                    self.differer(900, message_simple(CHAT_MSG_GUILD as u8, langue, b.perso.guid, &reponse_du_bot(&texte)));
                }
                envois.extend(Vec::new());
                Some(envois)
            }
            CHAT_MSG_WHISPER => {
                let cible = p.read_string();
                let texte = p.read_string();
                let Some(b) = bot_par_nom(bots, &cible) else {
                    let mut r = Packet::new(0);
                    r.write_string(&cible);
                    return Some(vec![(opcodes::SMSG_CHAT_PLAYER_NOT_FOUND, r.data)]);
                };
                let guid = b.perso.guid;
                let mut envois = vec![message_simple(CHAT_MSG_WHISPER_INFORM as u8, langue, guid, &texte)];
                match texte.trim().to_lowercase().as_str() {
                    "invite" => {
                        if self.groupe.is_empty() {
                            self.invitation_de = Some(guid);
                            self.invitation_expire = Some(Instant::now() + DELAI_D_INVITATION);
                            let mut r = Packet::new(0);
                            r.write_u8(1);
                            r.write_string(&b.perso.nom);
                            r.write_u32(0);
                            r.write_u8(0);
                            r.write_u32(0);
                            self.differer(600, (opcodes::SMSG_GROUP_INVITE, r.data));
                        } else {
                            self.differer(600, message_simple(CHAT_MSG_WHISPER as u8, langue, guid, "You are already in a group."));
                        }
                    }
                    "guild" => {
                        if !perso.guilde {
                            self.invitation_de_guilde = true;
                            let mut r = Packet::new(0);
                            r.write_string(&b.perso.nom);
                            r.write_string(GUILDE_NOM);
                            self.differer(600, (opcodes::SMSG_GUILD_INVITE, r.data));
                        } else {
                            self.differer(600, message_simple(CHAT_MSG_WHISPER as u8, langue, guid, "You are already in our guild."));
                        }
                    }
                    "wave" => {
                        self.differer(600, emote_textuelle(guid, TEXT_EMOTE_WAVE, EMOTE_ONESHOT_WAVE, &perso.nom));
                        self.differer(600, emote_animee(guid, EMOTE_ONESHOT_WAVE));
                    }
                    _ => self.differer(900, message_simple(CHAT_MSG_WHISPER as u8, langue, guid, &reponse_du_bot(&texte))),
                }
                envois.extend(Vec::new());
                Some(envois)
            }
            CHAT_MSG_CHANNEL => {
                let canal = p.read_string();
                let texte = p.read_string();
                if !self.canaux.contains_key(&canal) {
                    let mut r = Packet::new(0);
                    r.write_u8(CANAL_NOT_MEMBER);
                    r.write_string(&canal);
                    return Some(vec![(opcodes::SMSG_CHANNEL_NOTIFY, r.data)]);
                }
                let mut envois = vec![message_de_canal(perso.guid, &canal, &texte)];
                if let Some(b) = bots.liste.get(1).or(bots.liste.first()) {
                    self.differer(900, message_de_canal(b.perso.guid, &canal, &reponse_du_bot(&texte)));
                }
                envois.extend(Vec::new());
                Some(envois)
            }
            _ => None,
        }
    }

    fn inviter(&mut self, perso: &Personnage, bots: &Bots, nom: &str) -> Vec<Envoi> {
        let Some(b) = bot_par_nom(bots, nom) else {
            return vec![resultat_de_groupe(0, nom, PARTY_BAD_PLAYER_NAME)];
        };
        if self.groupe.iter().any(|m| m.guid == b.perso.guid) {
            return vec![resultat_de_groupe(0, nom, PARTY_ALREADY_IN_GROUP)];
        }
        if self.chef.is_some_and(|c| c != perso.guid) {
            return vec![resultat_de_groupe(0, nom, PARTY_NOT_LEADER)];
        }
        if self.groupe.len() >= 4 {
            return vec![resultat_de_groupe(0, nom, 4)]; // ERR_GROUP_FULL
        }
        self.chef.get_or_insert(perso.guid);
        self.groupe.push(MembreDeGroupe { guid: b.perso.guid, nom: b.perso.nom.clone() });
        // Le bot accepte aussitot : resultat puis liste.
        vec![resultat_de_groupe(0, nom, PARTY_OK), paquet_de_liste_de_groupe(perso, &self.groupe, self.chef.unwrap_or(perso.guid))]
    }

    fn accepter_l_invitation(&mut self, perso: &Personnage, bots: &Bots) -> Vec<Envoi> {
        let Some(guid) = self.invitation_de.take() else { return Vec::new() };
        let Some(b) = bots.par_guid(guid) else { return Vec::new() };
        self.groupe.clear();
        self.groupe.push(MembreDeGroupe { guid, nom: b.perso.nom.clone() });
        self.chef = Some(guid);
        vec![paquet_de_liste_de_groupe(perso, &self.groupe, guid)]
    }

    fn exclure(&mut self, perso: &Personnage, nom: &str) -> Vec<Envoi> {
        if self.groupe.is_empty() {
            return vec![resultat_de_groupe(1, nom, PARTY_NOT_IN_GROUP)];
        }
        if self.chef != Some(perso.guid) {
            return vec![resultat_de_groupe(1, nom, PARTY_NOT_LEADER)];
        }
        let avant = self.groupe.len();
        self.groupe.retain(|m| !m.nom.eq_ignore_ascii_case(nom));
        if self.groupe.len() == avant {
            return vec![resultat_de_groupe(1, nom, PARTY_TARGET_NOT_IN_GROUP)];
        }
        if self.groupe.is_empty() {
            self.chef = None;
            return vec![(opcodes::SMSG_GROUP_DESTROYED, Vec::new())];
        }
        vec![paquet_de_liste_de_groupe(perso, &self.groupe, perso.guid)]
    }

    fn promouvoir(&mut self, perso: &Personnage, guid: u64) -> Vec<Envoi> {
        if self.chef != Some(perso.guid) {
            return vec![resultat_de_groupe(0, "", PARTY_NOT_LEADER)];
        }
        let Some(m) = self.groupe.iter().find(|m| m.guid == guid) else {
            return vec![resultat_de_groupe(0, "", PARTY_TARGET_NOT_IN_GROUP)];
        };
        self.chef = Some(guid);
        let mut r = Packet::new(0);
        r.write_string(&m.nom);
        vec![(opcodes::SMSG_GROUP_SET_LEADER, r.data), paquet_de_liste_de_groupe(perso, &self.groupe, guid)]
    }

    fn quitter(&mut self, _perso: &Personnage) -> Vec<Envoi> {
        if self.groupe.is_empty() {
            return vec![resultat_de_groupe(2, "", PARTY_NOT_IN_GROUP)];
        }
        self.groupe.clear();
        self.chef = None;
        vec![(opcodes::SMSG_GROUP_DESTROYED, Vec::new())]
    }
}

fn bot_par_nom<'a>(bots: &'a Bots, nom: &str) -> Option<&'a crate::bots::Bot> {
    bots.liste.iter().find(|b| b.perso.nom.eq_ignore_ascii_case(nom.trim()))
}

fn reponse_du_bot(texte: &str) -> String {
    let t = texte.to_lowercase();
    if t.contains('?') {
        "No idea, sorry!".into()
    } else if t.contains("hello") || t.contains("hi") || t.contains("salut") {
        "Hello there!".into()
    } else if t.contains("thank") || t.contains("merci") {
        "You're welcome.".into()
    } else {
        "ok".into()
    }
}

fn message_simple(genre: u8, langue: u32, emetteur: u64, texte: &str) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u8(genre);
    p.write_u32(langue);
    p.write_u64(emetteur);
    p.write_u32(0);
    p.write_u64(emetteur);
    p.write_u32(texte.len() as u32 + 1);
    p.write_string(texte);
    p.write_u8(0);
    (opcodes::SMSG_MESSAGECHAT, p.data)
}

fn message_de_canal(emetteur: u64, canal: &str, texte: &str) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u8(CHAT_MSG_CHANNEL as u8);
    p.write_u32(7);
    p.write_u64(emetteur);
    p.write_u32(0);
    p.write_string(canal);
    p.write_u64(emetteur);
    p.write_u32(texte.len() as u32 + 1);
    p.write_string(texte);
    p.write_u8(0);
    (opcodes::SMSG_MESSAGECHAT, p.data)
}

fn message_systeme(texte: &str) -> Envoi {
    crate::combat::message_systeme(texte)
}

fn statut_d_ami(resultat: u8, guid: u64, note: Option<&str>, bot: Option<&Personnage>) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u8(resultat);
    p.write_u64(guid);
    if let Some(n) = note {
        p.write_string(n);
    }
    if let Some(b) = bot {
        p.write_u8(1); // en ligne
        p.write_u32(b.zone);
        p.write_u32(b.niveau as u32);
        p.write_u32(b.classe as u32);
    }
    (opcodes::SMSG_FRIEND_STATUS, p.data)
}

fn paquet_de_contacts(perso: &Personnage, bots: &Bots) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u32(CONTACT_AMI | CONTACT_IGNORE);
    p.write_u32((perso.amis.len() + perso.ignores.len()) as u32);
    for guid in &perso.amis {
        p.write_u64(*guid);
        p.write_u32(CONTACT_AMI);
        p.write_string("");
        match bots.par_guid(*guid) {
            Some(b) => {
                p.write_u8(1);
                p.write_u32(b.perso.zone);
                p.write_u32(b.perso.niveau as u32);
                p.write_u32(b.perso.classe as u32);
            }
            None => p.write_u8(0),
        }
    }
    for guid in &perso.ignores {
        p.write_u64(*guid);
        p.write_u32(CONTACT_IGNORE);
        p.write_string("");
    }
    (opcodes::SMSG_CONTACT_LIST, p.data)
}

fn paquet_de_qui(perso: &Personnage, bots: &Bots, niveau_min: u32, niveau_max: u32, nom: &str) -> Envoi {
    let tous: Vec<&Personnage> = std::iter::once(perso).chain(bots.liste.iter().map(|b| &b.perso)).collect();
    let trouves: Vec<&&Personnage> = tous
        .iter()
        .filter(|j| (j.niveau as u32) >= niveau_min && (j.niveau as u32) <= niveau_max.max(1) && (nom.is_empty() || j.nom.to_lowercase().contains(nom)))
        .collect();
    let mut p = Packet::new(0);
    p.write_u32(trouves.len().min(49) as u32);
    p.write_u32(trouves.len() as u32);
    for j in trouves.iter().take(49) {
        p.write_string(&j.nom);
        p.write_string(if j.guilde || j.guid >= crate::bots::PREMIER_GUID_DE_BOT { GUILDE_NOM } else { "" });
        p.write_u32(j.niveau as u32);
        p.write_u32(j.classe as u32);
        p.write_u32(j.race as u32);
        p.write_u8(j.genre);
        p.write_u32(j.zone);
    }
    (opcodes::SMSG_WHO, p.data)
}

fn resultat_de_groupe(operation: u32, nom: &str, resultat: u32) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u32(operation);
    p.write_string(nom);
    p.write_u32(resultat);
    p.write_u32(0);
    (opcodes::SMSG_PARTY_COMMAND_RESULT, p.data)
}

/// `SMSG_GROUP_LIST` : le joueur n'est pas liste (comme sur AzerothCore), les bots le sont.
pub fn paquet_de_liste_de_groupe(perso: &Personnage, groupe: &[MembreDeGroupe], chef: u64) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u8(0); // type : groupe normal
    p.write_u8(0); // sous-groupe du joueur
    #[allow(clippy::if_same_then_else)] // TSK-1417 : drapeaux du chef a definir ; branche gardee comme repere
    p.write_u8(if chef == perso.guid { 0 } else { 0 }); // drapeaux
    p.write_u8(0); // roles
    p.write_u64(0x1F50_0000_0000_0001); // guid du groupe
    p.write_u32(1); // compteur
    p.write_u32(groupe.len() as u32);
    for m in groupe {
        p.write_string(&m.nom);
        p.write_u64(m.guid);
        p.write_u8(1); // en ligne
        p.write_u8(0); // sous-groupe
        p.write_u8(0); // drapeaux
        p.write_u8(0); // roles
    }
    p.write_u64(chef);
    if !groupe.is_empty() {
        p.write_u8(3); // butin : au tour de chacun
        p.write_u64(0);
        p.write_u8(2); // seuil : rare
        p.write_u8(0); // difficulte de donjon
        p.write_u8(0); // difficulte de raid
        p.write_u8(0); // difficulte dynamique
    }
    (opcodes::SMSG_GROUP_LIST, p.data)
}

fn paquet_de_requete_de_guilde(id: u32) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u32(id);
    if id != GUILDE_ID {
        p.write_string("");
        for _ in 0..10 {
            p.write_string("");
        }
        for _ in 0..5 {
            p.write_u32(0);
        }
        p.write_u32(0);
        return (opcodes::SMSG_GUILD_QUERY_RESPONSE, p.data);
    }
    p.write_string(GUILDE_NOM);
    for i in 0..10 {
        p.write_string(RANGS.get(i).copied().unwrap_or(""));
    }
    p.write_u32(0); // style d'embleme
    p.write_u32(0);
    p.write_u32(0);
    p.write_u32(0);
    p.write_u32(0);
    p.write_u32(RANGS.len() as u32);
    (opcodes::SMSG_GUILD_QUERY_RESPONSE, p.data)
}

fn paquet_de_roster(perso: &Personnage, bots: &Bots) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u32(bots.liste.len() as u32 + 1);
    p.write_string(MOTD);
    p.write_string(INFO);
    p.write_u32(RANGS.len() as u32);
    for i in 0..RANGS.len() {
        p.write_u32(if i == 0 { 0xFFFF_FFFF } else { 0x0000_00FF }); // droits
        p.write_u32(if i == 0 { 0xFFFF_FFFF } else { 0 }); // retrait d'or
        for _ in 0..6 {
            p.write_u32(0);
            p.write_u32(0);
        }
    }
    let mut ecrire = |j: &Personnage, rang: u32| {
        p.write_u64(j.guid);
        p.write_u8(1); // en ligne
        p.write_string(&j.nom);
        p.write_u32(rang);
        p.write_u8(j.niveau);
        p.write_u8(j.classe);
        p.write_u8(j.genre);
        p.write_u32(j.zone);
        p.write_string("");
        p.write_string("");
    };
    ecrire(perso, rang_du_joueur());
    for (i, b) in bots.liste.iter().enumerate() {
        ecrire(&b.perso, if i == 0 { 0 } else { 1 + (i as u32 % 3) });
    }
    (opcodes::SMSG_GUILD_ROSTER, p.data)
}

fn evenement_de_guilde(genre: u8, params: &[&str], guid: Option<u64>) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u8(genre);
    p.write_u8(params.len() as u8);
    for s in params {
        p.write_string(s);
    }
    if let Some(g) = guid {
        p.write_u64(g);
    }
    (opcodes::SMSG_GUILD_EVENT, p.data)
}

fn resultat_de_guilde(commande: u32, nom: &str, resultat: u32) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u32(commande);
    p.write_string(nom);
    p.write_u32(resultat);
    (opcodes::SMSG_GUILD_COMMAND_RESULT, p.data)
}

fn paquet_de_courriers(perso: &Personnage) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u32(perso.courriers.len() as u32);
    p.write_u8(perso.courriers.len().min(50) as u8);
    for c in perso.courriers.iter().take(50) {
        let mut m = Packet::new(0);
        m.write_u32(c.id);
        m.write_u8(0); // courrier d'un joueur
        m.write_u64(c.expediteur);
        m.write_u32(0); // contre-remboursement
        m.write_u32(0);
        m.write_u32(PAPETERIE);
        m.write_u32(c.argent);
        m.write_u32(if c.lu { 1 } else { 0 });
        m.write_f32(30.0); // jours avant expiration
        m.write_u32(0); // gabarit
        m.write_string(&c.sujet);
        m.write_string(&c.corps);
        m.write_u8(0); // pieces jointes
        p.write_u16(m.data.len() as u16 + 2);
        p.write_bytes(&m.data);
    }
    (opcodes::SMSG_MAIL_LIST_RESULT, p.data)
}

pub fn resultat_de_courrier(id: u32, action: u32, erreur: u32) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u32(id);
    p.write_u32(action);
    p.write_u32(erreur);
    (opcodes::SMSG_SEND_MAIL_RESULT, p.data)
}

/// TSK-1000 : `LfgUpdateType::LFG_UPDATETYPE_REMOVED_FROM_QUEUE`.
const LFG_UPDATETYPE_RETIRE: u8 = 7;
/// TSK-1000 : charte de guilde (`Guild Charter` 5863), son modele et son prix, neuf signatures.
const CHARTE_DE_GUILDE: u32 = 5863;
const MODELE_DE_CHARTE: u32 = 16161;
const PRIX_DE_LA_CHARTE: u32 = 1000;
const SIGNATURES_REQUISES: u32 = 9;

/// TSK-1000 : `SMSG_PETITION_SHOWLIST` d'un vendeur de chartes de guilde (`SendPetitionShowList`).
pub fn liste_des_chartes(pnj: u64) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u64(pnj);
    p.write_u8(1);
    p.write_u32(1);
    p.write_u32(CHARTE_DE_GUILDE);
    p.write_u32(MODELE_DE_CHARTE);
    p.write_u32(PRIX_DE_LA_CHARTE);
    p.write_u32(0);
    p.write_u32(SIGNATURES_REQUISES);
    (opcodes::SMSG_PETITION_SHOWLIST, p.data)
}

/// TSK-999 : `SMSG_PARTY_MEMBER_STATS_FULL` d'un bot du groupe : statut, vie, niveau et zone
/// (masque `GROUP_UPDATE_FLAG_STATUS | CUR_HP | MAX_HP | LEVEL | ZONE`).
pub fn paquet_de_statistiques_completes(guid: u64, niveau: u8, zone: u32) -> Envoi {
    let vie = crate::personnages::vie_du_joueur(niveau);
    let mut p = Packet::new(0);
    p.write_u8(0);
    ecrire_guid_empaquete(&mut p, guid);
    p.write_u32(0x01 | 0x02 | 0x04 | 0x40 | 0x80);
    p.write_u16(1); // MEMBER_STATUS_ONLINE
    p.write_u32(vie);
    p.write_u32(vie);
    p.write_u16(niveau as u16);
    p.write_u16(zone as u16);
    (opcodes::SMSG_PARTY_MEMBER_STATS_FULL, p.data)
}

fn ecrire_guid_empaquete(p: &mut Packet, v: u64) {
    let mut masque = 0u8;
    let mut octets = Vec::new();
    for i in 0..8 {
        let o = ((v >> (8 * i)) & 0xFF) as u8;
        if o != 0 {
            masque |= 1 << i;
            octets.push(o);
        }
    }
    p.write_u8(masque);
    p.write_bytes(&octets);
}

fn paquet_de_tous_les_hauts_faits(perso: &Personnage) -> Envoi {
    let mut p = Packet::new(0);
    if perso.niveau >= 10 {
        p.write_u32(ACHIEVEMENT_NIVEAU_10);
        p.write_u32(heure_compacte());
    }
    p.write_u32(u32::MAX);
    p.write_u32(u32::MAX);
    (opcodes::SMSG_ALL_ACHIEVEMENT_DATA, p.data)
}

fn paquet_de_haut_fait_gagne(guid: u64, id: u32) -> Envoi {
    let mut p = Packet::new(0);
    ecrire_guid_empaquete(&mut p, guid);
    p.write_u32(id);
    p.write_u32(heure_compacte());
    p.write_u32(0);
    (opcodes::SMSG_ACHIEVEMENT_EARNED, p.data)
}

fn emote_textuelle(guid: u64, emote_texte: u32, emote: u32, cible: &str) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u64(guid);
    p.write_u32(emote_texte);
    p.write_u32(emote);
    p.write_u32(cible.len() as u32 + 1);
    p.write_string(cible);
    (opcodes::SMSG_TEXT_EMOTE, p.data)
}

fn emote_animee(guid: u64, emote: u32) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u32(emote);
    p.write_u64(guid);
    (opcodes::SMSG_EMOTE, p.data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_net::world::dispatch::dispatch_packet;
    use quest3d_net::world::groupe::EvenementGroupe;
    use quest3d_net::world::guilde::EvenementGuilde;
    use quest3d_net::world::hauts_faits::EvenementHautFait;
    use quest3d_net::world::lfg::EvenementLfg;
    use quest3d_net::world::social::{build_add_friend, build_contact_list, build_who};
    use quest3d_net::world::WorldEvent;

    fn joueur() -> Personnage {
        Personnage { guid: 3, nom: "Garde".into(), zone: 12, argent: 500, ..Personnage::vide() }
    }

    fn bots(n: u32) -> Bots {
        Bots::autour_de(n, &joueur(), Instant::now())
    }

    /// TSK-993 suite 3 : l'horloge et l'avertissement de fatigue a l'entree, l'alerte de zone
    /// periodique, l'invitation d'un bot qui expire, le ready check sans groupe.
    #[test]
    fn le_serveur_local_emet_horloge_alertes_annulation_et_erreur_de_ready_check() {
        use quest3d_net::world::systeme::EvenementSysteme as S;
        let mut social = Social::new();
        let mut perso = joueur();
        perso.temps_joue = 4 * 3600;
        let entree = evenements(social.a_l_entree(&perso));
        assert!(entree.iter().any(|e| matches!(e, WorldEvent::Systeme(S::HorlogeDuServeur(t)) if *t > 1_700_000_000)));
        assert!(entree.iter().any(|e| matches!(e, WorldEvent::Systeme(S::AvertissementDeTempsDeJeu { .. }))));
        assert_eq!(social.zone, 12);
        let t0 = Instant::now();
        assert!(social.a_envoyer(t0).is_empty());
        let alerte = evenements(social.a_envoyer(t0 + PREMIERE_ALERTE));
        assert!(alerte.iter().any(|e| matches!(e, WorldEvent::Systeme(S::ZoneAttaquee(12)))));
        assert!(alerte.iter().any(|e| matches!(e, WorldEvent::Systeme(S::MessageDeDefense { zone: 12, .. }))));
        assert!(social.a_envoyer(t0 + PREMIERE_ALERTE + Duration::from_secs(1)).is_empty(), "pas deux fois de suite");

        social.invitation_de = Some(9);
        social.invitation_expire = Some(t0 + DELAI_D_INVITATION);
        assert!(social.a_envoyer(t0 + Duration::from_secs(30)).is_empty());
        let annule = social.a_envoyer(t0 + DELAI_D_INVITATION);
        assert_eq!((annule.len(), annule[0].0, social.invitation_de), (1, opcodes::SMSG_GROUP_CANCEL, None));

        let bots = bots(1);
        let mut vide = Packet::new(0);
        let erreur = social.traiter(opcodes::MSG_RAID_READY_CHECK, &mut vide, &mut perso, &bots);
        assert_eq!((erreur.len(), erreur[0].0), (1, opcodes::SMSG_RAID_READY_CHECK_ERROR));
    }

    /// TSK-1000 : plainte enregistree, absent refuse (aucun champ), roster surveille puis non, etat
    /// LFG hors file, roles choisis seulement en groupe, invitations de masse (hors guilde : aucune),
    /// chartes du PNJ, retrait d'or seulement en guilde, mode de reference.
    #[test]
    fn les_requetes_restantes_du_serveur_local() {
        use quest3d_net::world::requetes::{self as rq, EvenementRequete as R};
        let mut s = Social::new();
        let mut perso = joueur();
        let bots = bots(2);
        let client = |p: Packet| paquet_client(p);
        let e = evenements(s.traiter(opcodes::CMSG_COMPLAIN, &mut client(rq::build_complain(&rq::Plainte::Courrier { expediteur: 9, courrier: 1 })), &mut perso, &bots));
        assert!(matches!(e.as_slice(), [WorldEvent::Requete(R::PlainteEnregistree)]));
        let e = evenements(s.traiter(opcodes::CMSG_REPORT_PVP_AFK, &mut client(rq::build_report_pvp_afk(0x10_0000)), &mut perso, &bots));
        assert!(matches!(e.as_slice(), [WorldEvent::Requete(R::AbsentSignale { resultat: rq::AFK_PAS_EN_CHAMP, guid: 0x10_0000 })]));
        s.traiter(opcodes::CMSG_SET_CHANNEL_WATCH, &mut client(rq::build_canal_nomme(opcodes::CMSG_SET_CHANNEL_WATCH, "General")), &mut perso, &bots);
        assert_eq!(s.canal_surveille.as_deref(), Some("General"));
        s.traiter(opcodes::CMSG_CLEAR_CHANNEL_WATCH, &mut client(rq::build_canal_nomme(opcodes::CMSG_CLEAR_CHANNEL_WATCH, "general")), &mut perso, &bots);
        assert!(s.canal_surveille.is_none());
        let e = s.traiter(opcodes::CMSG_LFG_GET_STATUS, &mut client(rq::build_lfg_get_status()), &mut perso, &bots);
        assert_eq!(e.iter().map(|(o, _)| *o).collect::<Vec<_>>(), vec![opcodes::SMSG_LFG_UPDATE_PLAYER, opcodes::SMSG_LFG_UPDATE_PARTY]);
        let mut roles = Packet::new(opcodes::CMSG_LFG_SET_ROLES);
        roles.write_u8(2);
        assert!(s.traiter(opcodes::CMSG_LFG_SET_ROLES, &mut client(roles.clone()), &mut perso, &bots).is_empty(), "sans groupe, rien");
        s.groupe.push(MembreDeGroupe { guid: bots.liste[0].perso.guid, nom: bots.liste[0].perso.nom.clone() });
        let e = evenements(s.traiter(opcodes::CMSG_LFG_SET_ROLES, &mut client(roles), &mut perso, &bots));
        assert!(matches!(e.as_slice(), [WorldEvent::Requete(R::RoleChoisi { guid: 3, pret: true, roles: 2 })]));
        let e = evenements(s.traiter(opcodes::CMSG_CALENDAR_GUILD_FILTER, &mut client(rq::build_calendar_guild_filter(1, 80, 0)), &mut perso, &bots));
        assert!(matches!(e.as_slice(), [WorldEvent::Requete(R::InvitesDeMasse { guilde: true, guids })] if guids.is_empty()), "hors guilde : personne");
        perso.guilde = true;
        let e = evenements(s.traiter(opcodes::CMSG_CALENDAR_GUILD_FILTER, &mut client(rq::build_calendar_guild_filter(1, 80, 0)), &mut perso, &bots));
        assert!(matches!(e.as_slice(), [WorldEvent::Requete(R::InvitesDeMasse { guilde: true, guids })] if guids.len() == 2));
        let e = evenements(s.traiter(opcodes::MSG_GUILD_BANK_MONEY_WITHDRAWN, &mut client(rq::build_guild_bank_money_withdrawn_query()), &mut perso, &bots));
        assert!(matches!(e.as_slice(), [WorldEvent::Requete(R::RetraitRestant(-1))]));
        let e = s.traiter(opcodes::CMSG_PETITION_SHOWLIST, &mut client(rq::build_petition_showlist(0xF130_0000_0000_0007)), &mut perso, &bots);
        assert_eq!(e[0].0, opcodes::SMSG_PETITION_SHOWLIST);
        s.traiter(opcodes::CMSG_SET_TAXI_BENCHMARK_MODE, &mut client(rq::build_set_taxi_benchmark_mode(true)), &mut perso, &bots);
        assert!(s.mode_de_reference);
    }

    fn evenements(envois: Vec<Envoi>) -> Vec<WorldEvent> {
        envois.into_iter().flat_map(|(op, corps)| dispatch_packet(Packet::with_data(op, corps))).collect()
    }

    fn paquet_client(p: Packet) -> Packet {
        Packet::with_data(p.opcode, p.data)
    }

    #[test]
    fn amis_ignores_et_qui_sont_relus_par_le_client() {
        let mut s = Social::new();
        let mut j = joueur();
        let b = bots(3);
        let mut p = paquet_client(build_add_friend("aldric", ""));
        let e = evenements(s.traiter(opcodes::CMSG_ADD_FRIEND, &mut p, &mut j, &b));
        assert!(matches!(&e[0], WorldEvent::StatutAmi(st) if st.resultat == AMI_AJOUTE_EN_LIGNE && st.guid == crate::bots::PREMIER_GUID_DE_BOT && st.niveau == 1));
        assert_eq!(j.amis, vec![crate::bots::PREMIER_GUID_DE_BOT]);
        let mut p = paquet_client(build_add_friend("inconnu", ""));
        let e = evenements(s.traiter(opcodes::CMSG_ADD_FRIEND, &mut p, &mut j, &b));
        assert!(matches!(&e[0], WorldEvent::StatutAmi(st) if st.resultat == AMI_INTROUVABLE));
        let mut p = paquet_client(build_contact_list());
        let e = evenements(s.traiter(opcodes::CMSG_CONTACT_LIST, &mut p, &mut j, &b));
        assert!(matches!(&e[0], WorldEvent::Contacts(l) if l.contacts.len() == 1 && l.contacts[0].statut == 1));
        let mut p = paquet_client(build_who(1, 80, "", "", ""));
        let e = evenements(s.traiter(opcodes::CMSG_WHO, &mut p, &mut j, &b));
        assert!(matches!(&e[0], WorldEvent::ResultatQui(q) if q.total == 4 && q.joueurs[0].nom == "Garde" && q.joueurs[1].guilde == GUILDE_NOM));
    }

    #[test]
    fn le_groupe_avec_des_bots_dans_les_deux_sens() {
        let mut s = Social::new();
        let mut j = joueur();
        let b = bots(2);
        let mut p = paquet_client(quest3d_net::world::groupe::construire(&quest3d_net::world::groupe::OrdreGroupe::Inviter("Brenna".into())));
        let e = evenements(s.traiter(opcodes::CMSG_GROUP_INVITE, &mut p, &mut j, &b));
        assert!(matches!(&e[0], WorldEvent::Groupe(EvenementGroupe::Resultat { resultat: 0, .. })));
        assert!(matches!(&e[1], WorldEvent::Groupe(EvenementGroupe::Liste { chef: 3, membres, .. }) if membres.len() == 1 && membres[0].nom == "Brenna"));
        // Verification de disponibilite : le bot repond puis la verification se termine.
        let e = evenements(s.traiter(opcodes::MSG_RAID_READY_CHECK, &mut Packet::new(0), &mut j, &b));
        assert!(matches!(&e[0], WorldEvent::Groupe(EvenementGroupe::Disponibilite { initiateur: 3 })));
        let differes = evenements(s.a_envoyer(Instant::now() + Duration::from_secs(5)));
        assert!(matches!(&differes[0], WorldEvent::Groupe(EvenementGroupe::ReponseDisponibilite { prete: true, .. })));
        assert!(matches!(differes.last(), Some(WorldEvent::Groupe(EvenementGroupe::FinDisponibilite))));
        // Promotion, exclusion, dissolution.
        let guid_brenna = crate::bots::PREMIER_GUID_DE_BOT + 1;
        let e = evenements(s.traiter(opcodes::CMSG_GROUP_SET_LEADER, &mut Packet::with_data(0, guid_brenna.to_le_bytes().to_vec()), &mut j, &b));
        assert!(matches!(&e[0], WorldEvent::Groupe(EvenementGroupe::Chef { nom }) if nom == "Brenna"));
        let e = evenements(s.traiter(opcodes::CMSG_GROUP_DISBAND, &mut Packet::new(0), &mut j, &b));
        assert!(matches!(&e[0], WorldEvent::Groupe(EvenementGroupe::Dissous)));
        // Un bot invite le joueur quand on lui chuchote « invite ».
        let mut p = Packet::new(0);
        p.write_string("Aldric");
        p.write_string("invite");
        let e = evenements(s.discuter(CHAT_MSG_WHISPER, 7, &mut p, &j, &b).unwrap());
        assert!(matches!(&e[0], WorldEvent::ChatMessage(m) if m.chat_type == CHAT_MSG_WHISPER_INFORM as u8));
        let e = evenements(s.a_envoyer(Instant::now() + Duration::from_secs(5)));
        assert!(matches!(&e[0], WorldEvent::Groupe(EvenementGroupe::Invitation { nom }) if nom == "Aldric"));
        let e = evenements(s.traiter(opcodes::CMSG_GROUP_ACCEPT, &mut Packet::new(0), &mut j, &b));
        assert!(matches!(&e[0], WorldEvent::Groupe(EvenementGroupe::Liste { chef, .. }) if *chef == crate::bots::PREMIER_GUID_DE_BOT));
    }

    #[test]
    fn guilde_canaux_courrier_calendrier_et_hauts_faits() {
        let mut s = Social::new();
        let mut j = joueur();
        let b = bots(2);
        let e = evenements(s.traiter(opcodes::CMSG_GUILD_QUERY, &mut Packet::with_data(0, 1u32.to_le_bytes().to_vec()), &mut j, &b));
        assert!(matches!(&e[0], WorldEvent::Guilde(EvenementGuilde::Requete { id: 1, nom, rangs }) if nom == GUILDE_NOM && rangs.len() == 5));
        let mut p = Packet::new(0);
        p.write_string("Aldric");
        p.write_string("guild");
        s.discuter(CHAT_MSG_WHISPER, 7, &mut p, &j, &b);
        let e = evenements(s.a_envoyer(Instant::now() + Duration::from_secs(5)));
        assert!(matches!(&e[0], WorldEvent::Guilde(EvenementGuilde::Invitation { guilde, .. }) if guilde == GUILDE_NOM));
        let e = evenements(s.traiter(opcodes::CMSG_GUILD_ACCEPT, &mut Packet::new(0), &mut j, &b));
        assert!(j.guilde);
        assert!(matches!(&e[0], WorldEvent::Guilde(EvenementGuilde::Evenement { genre: GE_JOINED, guid: Some(3), .. })));
        let e = evenements(s.traiter(opcodes::CMSG_GUILD_ROSTER, &mut Packet::new(0), &mut j, &b));
        assert!(matches!(&e[0], WorldEvent::Guilde(EvenementGuilde::Roster { membres, rangs, .. }) if membres.len() == 3 && rangs.len() == 5 && membres[0].nom == "Garde"));
        let e = evenements(s.traiter(opcodes::CMSG_GUILD_INFO, &mut Packet::new(0), &mut j, &b));
        assert!(matches!(&e[0], WorldEvent::Guilde(EvenementGuilde::Info { nom, annee: 2026, membres: 3, .. }) if nom == GUILDE_NOM));
        let e = evenements(s.traiter(opcodes::MSG_GUILD_PERMISSIONS, &mut Packet::new(0), &mut j, &b));
        assert!(matches!(&e[0], WorldEvent::Guilde(EvenementGuilde::Permissions { rang: 3, onglets, .. }) if onglets.len() == 6));
        let e = evenements(s.traiter(opcodes::MSG_GUILD_EVENT_LOG_QUERY, &mut Packet::new(0), &mut j, &b));
        assert!(matches!(&e[0], WorldEvent::Guilde(EvenementGuilde::JournalDEvenements(l)) if l.len() == 3 && l[2].genre == 3 && l[2].rang == 1));
        let e = evenements(s.traiter(opcodes::MSG_GUILD_BANK_LOG_QUERY, &mut Packet::with_data(0, vec![6]), &mut j, &b));
        assert!(matches!(&e[0], WorldEvent::Guilde(EvenementGuilde::JournalDeBanque { onglet: 6, lignes }) if lignes.len() == 1 && lignes[0].valeur == 12_500));
        let e = evenements(s.traiter(opcodes::CMSG_GUILD_DEL_RANK, &mut Packet::new(0), &mut j, &b));
        assert!(matches!(&e[0], WorldEvent::Guilde(EvenementGuilde::Resultat { commande: 16, resultat: 8, .. })));
        let mut p = Packet::new(0);
        p.write_string("Aldric");
        let e = evenements(s.traiter(opcodes::CMSG_WHOIS, &mut p, &mut j, &b));
        assert!(matches!(&e[0], WorldEvent::Whois(t) if t.starts_with("Aldric's account")));

        // TSK-984 suite : le navigateur de raids liste les bots et le joueur.
        let mut p = paquet_client(quest3d_net::world::lfg::build_cmsg_lfr_join(249));
        let e = evenements(s.traiter(opcodes::CMSG_LFG_LFR_JOIN, &mut p, &mut j, &b));
        match &e[0] {
            WorldEvent::Lfg(EvenementLfg::Liste(l)) => {
                assert!(l.complete && l.donjon == 249 && l.joueurs.len() == b.liste.len() + 1);
                assert_eq!(l.joueurs.last().map(|x| x.guid), Some(j.guid));
                assert!(l.joueurs[0].roles & 8 != 0 && l.joueurs[0].niveau >= 1);
            }
            _ => panic!("liste LFR attendue"),
        }
        let mut p = paquet_client(quest3d_net::world::lfg::build_cmsg_lfr_leave(249));
        let e = evenements(s.traiter(opcodes::CMSG_LFG_LFR_LEAVE, &mut p, &mut j, &b));
        assert!(matches!(&e[0], WorldEvent::Lfg(EvenementLfg::Liste(l)) if l.complete && l.joueurs.is_empty()));

        let mut p = Packet::new(0);
        p.write_u32(1);
        p.write_u8(0);
        p.write_u8(0);
        p.write_string("General - Elwynn Forest");
        p.write_string("");
        let e = evenements(s.traiter(opcodes::CMSG_JOIN_CHANNEL, &mut p, &mut j, &b));
        assert!(matches!(&e[0], WorldEvent::Canal(quest3d_net::world::canaux::EvenementCanal::Avis { genre: 2, id: 1, .. })));
        let mut p = Packet::new(0);
        p.write_string("General - Elwynn Forest");
        p.write_string("hello all");
        let e = evenements(s.discuter(CHAT_MSG_CHANNEL, 7, &mut p, &j, &b).unwrap());
        assert!(matches!(&e[0], WorldEvent::ChatMessage(m) if m.chat_type == 0x11 && m.channel_name.as_deref() == Some("General - Elwynn Forest") && m.text == "hello all"));

        let courrier = quest3d_net::world::mail::build_send_mail(0, "Garde", "Sujet", "Corps", 100, 0, &[]);
        let mut p = paquet_client(courrier);
        let e = evenements(s.traiter(opcodes::CMSG_SEND_MAIL, &mut p, &mut j, &b));
        assert!(matches!(&e[0], WorldEvent::SendMailResult { error: 0, action: 0, .. }));
        assert_eq!(j.argent, 500 - 130);
        let e = evenements(s.traiter(opcodes::CMSG_GET_MAIL_LIST, &mut Packet::with_data(0, 0u64.to_le_bytes().to_vec()), &mut j, &b));
        assert!(matches!(&e[0], WorldEvent::MailList(l) if l.messages.len() == 1 && l.messages[0].money == 100 && l.messages[0].subject == "Sujet"));
        let mut p = Packet::new(0);
        p.write_u64(0);
        p.write_u32(1);
        s.traiter(opcodes::CMSG_MAIL_TAKE_MONEY, &mut p, &mut j, &b);
        assert_eq!(j.argent, 470);

        let e = evenements(s.traiter(opcodes::CMSG_CALENDAR_GET_CALENDAR, &mut Packet::new(0), &mut j, &b));
        assert!(matches!(&e[0], WorldEvent::Calendrier(quest3d_net::world::calendrier::EvenementCalendrierReseau::Calendrier { maintenant, .. }) if maintenant.annee >= 2026));
        j.niveau = 10;
        let e = evenements(s.a_l_entree(&j));
        assert!(matches!(&e[0], WorldEvent::HautFait(EvenementHautFait::Tout { acquis, .. }) if acquis.len() == 1 && acquis[0].id == ACHIEVEMENT_NIVEAU_10));
        let e = evenements(s.apres_montee(&j));
        assert!(matches!(&e[0], WorldEvent::HautFait(EvenementHautFait::Gagne { guid: 3, id: ACHIEVEMENT_NIVEAU_10, .. })));
    }
}
