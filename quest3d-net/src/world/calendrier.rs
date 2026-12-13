//! TSK-668 -- calendrier : lecture des evenements, des invitations et de la date du serveur.
//!
//! Formats d'apres `CalendarHandler.cpp::HandleCalendarGetCalendar` et
//! `CalendarMgr::SendCalendarCommandResult` d'AzerothCore. Les identifiants d'evenement et
//! d'invitation sont des 64 bits du serveur. L'edition (creation, invitation, reponse) reste a faire.

use crate::packet::Packet;
use crate::world::opcodes;

/// Heure compacte du serveur (`AppendPackedTime`) decodee.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HeureCompacte {
    pub annee: u32,
    /// De 1 a 12.
    pub mois: u32,
    /// De 1 a 31.
    pub jour: u32,
    pub heure: u32,
    pub minute: u32,
}

/// Bits : minute 0-5, heure 6-10, jour de semaine 11-13, jour du mois 14-19 (de 0), mois 20-23 (de 0), annee 24-28 (depuis 2000).
pub fn decoder_heure(v: u32) -> HeureCompacte {
    HeureCompacte {
        minute: v & 0x3F,
        heure: (v >> 6) & 0x1F,
        jour: ((v >> 14) & 0x3F) + 1,
        mois: ((v >> 20) & 0xF) + 1,
        annee: 2000 + ((v >> 24) & 0x1F),
    }
}

/// Inverse de `decoder_heure` : le jour de la semaine (bits 11-13) reste a zero, le serveur ne le lit pas.
pub fn encoder_heure(h: &HeureCompacte) -> u32 {
    (h.minute & 0x3F)
        | ((h.heure & 0x1F) << 6)
        | ((h.jour.saturating_sub(1) & 0x3F) << 14)
        | ((h.mois.saturating_sub(1) & 0xF) << 20)
        | ((h.annee.saturating_sub(2000) & 0x1F) << 24)
}

/// Un evenement tel que le joueur l'ecrit (creation ou modification).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EvenementEcrit {
    pub titre: String,
    pub description: String,
    /// 0 raid, 1 donjon, 2 JcJ, 3 reunion, 4 autre.
    pub genre: u8,
    pub repetition: u8,
    pub max_invites: u32,
    pub donjon: i32,
    pub heure: HeureCompacte,
    /// `CALENDAR_FLAG_*` : 0x001 invites autorises, 0x010 invitations verrouillees, 0x040 sans invites, 0x400 guilde.
    pub drapeaux: u32,
    /// Pre-invites d'une creation : (GUID, statut, rang).
    pub invites: Vec<(u64, u8, u8)>,
}

/// Un geste du joueur vers le serveur. Le serveur reste seul juge (droits, limites, doublons).
#[derive(Debug, Clone, PartialEq)]
pub enum OrdreCalendrier {
    Evenement(u64),
    Ajouter(EvenementEcrit),
    MettreAJour { evenement: u64, invitation: u64, contenu: EvenementEcrit },
    Supprimer(u64),
    Copier { evenement: u64, invitation: u64, heure: HeureCompacte },
    Inviter { evenement: u64, invitation: u64, nom: String, pre_invitation: bool, guilde: bool },
    Repondre { evenement: u64, invitation: u64, statut: u8 },
    /// `CMSG_CALENDAR_EVENT_SIGNUP` : s'inscrire a un evenement de guilde, ferme ou provisoire.
    Inscrire { evenement: u64, provisoire: bool },
    RetirerInvite { invite: u64, invitation: u64, mon_invitation: u64, evenement: u64 },
    Statut { invite: u64, evenement: u64, invitation: u64, mon_invitation: u64, statut: u8 },
    Moderateur { invite: u64, evenement: u64, invitation: u64, mon_invitation: u64, rang: u8 },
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
    for o in octets {
        p.write_u8(o);
    }
}

fn ecrire_contenu(p: &mut Packet, e: &EvenementEcrit) {
    p.write_string(&e.titre);
    p.write_string(&e.description);
    p.write_u8(e.genre);
    p.write_u8(e.repetition);
    p.write_u32(e.max_invites);
    p.write_u32(e.donjon as u32);
    p.write_u32(encoder_heure(&e.heure));
    // Seconde heure (fuseau) : le serveur la lit sans s'en servir pour decider.
    p.write_u32(encoder_heure(&e.heure));
    p.write_u32(e.drapeaux);
}

/// Construit le paquet d'un ordre, d'apres `CalendarHandler.cpp` d'AzerothCore.
pub fn construire(ordre: &OrdreCalendrier) -> Packet {
    match ordre {
        OrdreCalendrier::Evenement(id) => {
            let mut p = Packet::new(opcodes::CMSG_CALENDAR_GET_EVENT);
            p.write_u64(*id);
            p
        }
        OrdreCalendrier::Ajouter(e) => {
            let mut p = Packet::new(opcodes::CMSG_CALENDAR_ADD_EVENT);
            ecrire_contenu(&mut p, e);
            // Sans invites (annonce de guilde), le serveur ne lit pas la liste.
            if e.drapeaux & 0x40 == 0 {
                p.write_u32(e.invites.len() as u32);
                for (guid, statut, rang) in &e.invites {
                    ecrire_guid_empaquete(&mut p, *guid);
                    p.write_u8(*statut);
                    p.write_u8(*rang);
                }
            }
            p
        }
        OrdreCalendrier::MettreAJour { evenement, invitation, contenu } => {
            let mut p = Packet::new(opcodes::CMSG_CALENDAR_UPDATE_EVENT);
            p.write_u64(*evenement);
            p.write_u64(*invitation);
            ecrire_contenu(&mut p, contenu);
            p
        }
        OrdreCalendrier::Supprimer(id) => {
            let mut p = Packet::new(opcodes::CMSG_CALENDAR_REMOVE_EVENT);
            p.write_u64(*id);
            // Le serveur lit puis ignore l'identifiant d'invitation et les drapeaux.
            p.write_u64(0);
            p.write_u32(0);
            p
        }
        OrdreCalendrier::Copier { evenement, invitation, heure } => {
            let mut p = Packet::new(opcodes::CMSG_CALENDAR_COPY_EVENT);
            p.write_u64(*evenement);
            p.write_u64(*invitation);
            p.write_u32(encoder_heure(heure));
            p
        }
        OrdreCalendrier::Inviter { evenement, invitation, nom, pre_invitation, guilde } => {
            let mut p = Packet::new(opcodes::CMSG_CALENDAR_EVENT_INVITE);
            p.write_u64(*evenement);
            p.write_u64(*invitation);
            p.write_string(nom);
            p.write_u8(u8::from(*pre_invitation));
            p.write_u8(u8::from(*guilde));
            p
        }
        OrdreCalendrier::Repondre { evenement, invitation, statut } => {
            let mut p = Packet::new(opcodes::CMSG_CALENDAR_EVENT_RSVP);
            p.write_u64(*evenement);
            p.write_u64(*invitation);
            p.write_u8(*statut);
            p
        }
        OrdreCalendrier::Inscrire { evenement, provisoire } => {
            let mut p = Packet::new(opcodes::CMSG_CALENDAR_EVENT_SIGNUP);
            p.write_u64(*evenement);
            p.write_u8(u8::from(*provisoire));
            p
        }
        OrdreCalendrier::RetirerInvite { invite, invitation, mon_invitation, evenement } => {
            let mut p = Packet::new(opcodes::CMSG_CALENDAR_EVENT_REMOVE_INVITE);
            ecrire_guid_empaquete(&mut p, *invite);
            p.write_u64(*invitation);
            p.write_u64(*mon_invitation);
            p.write_u64(*evenement);
            p
        }
        OrdreCalendrier::Statut { invite, evenement, invitation, mon_invitation, statut } => {
            let mut p = Packet::new(opcodes::CMSG_CALENDAR_EVENT_STATUS);
            ecrire_guid_empaquete(&mut p, *invite);
            p.write_u64(*evenement);
            p.write_u64(*invitation);
            p.write_u64(*mon_invitation);
            p.write_u8(*statut);
            p
        }
        OrdreCalendrier::Moderateur { invite, evenement, invitation, mon_invitation, rang } => {
            let mut p = Packet::new(opcodes::CMSG_CALENDAR_EVENT_MODERATOR_STATUS);
            ecrire_guid_empaquete(&mut p, *invite);
            p.write_u64(*evenement);
            p.write_u64(*invitation);
            p.write_u64(*mon_invitation);
            p.write_u8(*rang);
            p
        }
    }
}

/// Un invite dans le detail d'un evenement.
#[derive(Debug, Clone, PartialEq)]
pub struct InviteDetail {
    pub guid: u64,
    pub niveau: u8,
    pub statut: u8,
    pub rang: u8,
    pub de_guilde: bool,
    pub invitation: u64,
    pub heure_reponse: HeureCompacte,
    pub texte: String,
}

/// `SMSG_CALENDAR_SEND_EVENT` : tout un evenement avec ses invites.
#[derive(Debug, Clone, PartialEq)]
pub struct DetailEvenement {
    /// 0 consultation, 1 ajout, 2 copie.
    pub envoi: u8,
    pub createur: u64,
    pub id: u64,
    pub titre: String,
    pub description: String,
    pub genre: u8,
    pub repetition: u8,
    pub max_invites: u32,
    pub donjon: i32,
    pub drapeaux: u32,
    pub heure: HeureCompacte,
    pub guilde: u32,
    pub invites: Vec<InviteDetail>,
}

/// Lecture des paquets d'edition et d'alerte ; `None` pour un autre opcode ou un paquet tronque.
pub fn parse_edition(opcode: u16, mut p: Packet) -> Option<EvenementCalendrierReseau> {
    match opcode {
        opcodes::SMSG_CALENDAR_SEND_EVENT => {
            if !p.has_remaining(1) {
                return None;
            }
            let envoi = p.read_u8();
            let createur = guid_empaquete(&mut p)?;
            if !p.has_remaining(8) {
                return None;
            }
            let id = p.read_u64();
            let titre = p.read_string();
            let description = p.read_string();
            if !p.has_remaining(1 + 1 + 4 + 4 + 4 + 4 + 4 + 4 + 4) {
                return None;
            }
            let genre = p.read_u8();
            let repetition = p.read_u8();
            let max_invites = p.read_u32();
            let donjon = p.read_u32() as i32;
            let drapeaux = p.read_u32();
            let heure = decoder_heure(p.read_u32());
            let _fuseau = p.read_u32();
            let guilde = p.read_u32();
            let n = p.read_u32() as usize;
            let mut invites = Vec::new();
            for _ in 0..n {
                let guid = guid_empaquete(&mut p)?;
                if !p.has_remaining(1 + 1 + 1 + 1 + 8 + 4 + 1) {
                    return None;
                }
                let (niveau, statut, rang, de_guilde) = (p.read_u8(), p.read_u8(), p.read_u8(), p.read_u8() != 0);
                let invitation = p.read_u64();
                let heure_reponse = decoder_heure(p.read_u32());
                let texte = p.read_string();
                invites.push(InviteDetail { guid, niveau, statut, rang, de_guilde, invitation, heure_reponse, texte });
            }
            Some(EvenementCalendrierReseau::Detail(Box::new(DetailEvenement {
                envoi, createur, id, titre, description, genre, repetition, max_invites, donjon, drapeaux, heure, guilde, invites,
            })))
        }
        opcodes::SMSG_CALENDAR_EVENT_INVITE => {
            let invite = guid_empaquete(&mut p)?;
            if !p.has_remaining(8 + 8 + 1 + 1 + 1) {
                return None;
            }
            let (evenement, invitation) = (p.read_u64(), p.read_u64());
            let (niveau, statut, a_heure) = (p.read_u8(), p.read_u8(), p.read_u8() != 0);
            let heure_reponse = if a_heure {
                if !p.has_remaining(4) {
                    return None;
                }
                Some(decoder_heure(p.read_u32()))
            } else {
                None
            };
            if !p.has_remaining(1) {
                return None;
            }
            // Faux seulement pour une inscription spontanee (l'invite est l'expediteur).
            let par_autrui = p.read_u8() != 0;
            Some(EvenementCalendrierReseau::Invitation { invite, evenement, invitation, niveau, statut, heure_reponse, par_autrui })
        }
        opcodes::SMSG_CALENDAR_EVENT_STATUS => {
            let invite = guid_empaquete(&mut p)?;
            if !p.has_remaining(8 + 4 + 4 + 1 + 1 + 4) {
                return None;
            }
            let evenement = p.read_u64();
            let _heure_evenement = p.read_u32();
            let _drapeaux = p.read_u32();
            let (statut, rang) = (p.read_u8(), p.read_u8());
            Some(EvenementCalendrierReseau::StatutInvite { invite, evenement, statut, rang, heure_reponse: decoder_heure(p.read_u32()) })
        }
        opcodes::SMSG_CALENDAR_EVENT_REMOVED_ALERT => {
            if !p.has_remaining(1 + 8) {
                return None;
            }
            let _ = p.read_u8();
            Some(EvenementCalendrierReseau::EvenementRetire(p.read_u64()))
        }
        // Les autres alertes ne portent pas assez pour reconstruire l'etat : elles imposent une relecture.
        opcodes::SMSG_CALENDAR_EVENT_INVITE_ALERT | opcodes::SMSG_CALENDAR_EVENT_INVITE_REMOVED => {
            Some(EvenementCalendrierReseau::Relecture(p.has_remaining(8).then(|| p.read_u64())))
        }
        opcodes::SMSG_CALENDAR_EVENT_INVITE_REMOVED_ALERT => {
            Some(EvenementCalendrierReseau::Relecture(p.has_remaining(8).then(|| p.read_u64())))
        }
        opcodes::SMSG_CALENDAR_EVENT_UPDATED_ALERT => {
            let _ = p.has_remaining(1).then(|| p.read_u8());
            Some(EvenementCalendrierReseau::Relecture(p.has_remaining(8).then(|| p.read_u64())))
        }
        opcodes::SMSG_CALENDAR_EVENT_MODERATOR_STATUS_ALERT => {
            let _ = guid_empaquete(&mut p);
            Some(EvenementCalendrierReseau::Relecture(p.has_remaining(8).then(|| p.read_u64())))
        }
        opcodes::SMSG_CALENDAR_EVENT_INVITE_STATUS_ALERT | opcodes::SMSG_CALENDAR_CLEAR_PENDING_ACTION => {
            Some(EvenementCalendrierReseau::Relecture(None))
        }
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct InvitationCalendrier {
    pub evenement: u64,
    pub invitation: u64,
    /// 0 invite, 1 accepte, 2 refuse, 3 confirme, 4 sorti, 5 en attente, 6 absent, 7 provisoire, 8 liste d'attente.
    pub statut: u8,
    pub rang: u8,
    pub de_guilde: bool,
    pub createur: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EvenementCalendrier {
    pub id: u64,
    pub titre: String,
    /// 0 raid, 1 donjon, 2 JcJ, 3 reunion, 4 autre.
    pub genre: u32,
    pub heure: HeureCompacte,
    pub drapeaux: u32,
    pub donjon: i32,
    pub createur: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VerrouCalendrier {
    pub carte: u32,
    pub difficulte: u32,
    pub reste: u32,
    pub instance: u64,
}

/// TSK-816 : remise a zero d'un raid (`SMSG_CALENDAR_SEND_CALENDAR`, apres les verrous) : carte,
/// secondes avant la remise, decalage (0 dans les captures d'AzerothCore).
#[derive(Debug, Clone, PartialEq)]
pub struct RemiseCalendrier {
    pub carte: u32,
    pub dans: i32,
    pub decalage: i32,
}

/// TSK-816 : fete dont le serveur a change les dates (`GameEventMgr::modifiedHolidays`) : la ligne de
/// `Holidays.dbc` telle que le serveur la tient (dates compactes, durees en heures par etape).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FeteCalendrier {
    pub id: u32,
    pub region: u32,
    pub boucle: u32,
    pub priorite: u32,
    pub filtre: i32,
    /// 26 dates compactes (`decoder_heure`) ; annee 31 = chaque annee.
    pub dates: Vec<u32>,
    /// 10 durees d'etape, en heures.
    pub durees: Vec<u32>,
    pub drapeaux: Vec<u32>,
    pub texture: String,
}

pub const DATES_DE_FETE: usize = 26;
pub const ETAPES_DE_FETE: usize = 10;

#[derive(Debug, Clone, PartialEq)]
pub enum EvenementCalendrierReseau {
    Calendrier {
        invitations: Vec<InvitationCalendrier>,
        evenements: Vec<EvenementCalendrier>,
        /// Heure de la zone du serveur : donne la date d'aujourd'hui sans l'horloge du poste.
        maintenant: HeureCompacte,
        verrous: Vec<VerrouCalendrier>,
    },
    /// TSK-816 : suite de `SMSG_CALENDAR_SEND_CALENDAR` (remises de raid et fetes modifiees), emise juste
    /// apres `Calendrier` ; vide si le serveur s'arrete aux verrous.
    Complements { remises: Vec<RemiseCalendrier>, fetes: Vec<FeteCalendrier> },
    EnAttente(u32),
    /// `SMSG_CALENDAR_COMMAND_RESULT` : code `CalendarError` (0 succes) et parametre texte eventuel.
    Resultat { erreur: u32, parametre: String },
    /// `SMSG_CALENDAR_SEND_EVENT`.
    /// Boite : le detail est volumineux et `WorldEvent` doit rester petit.
    Detail(Box<DetailEvenement>),
    /// `SMSG_CALENDAR_EVENT_INVITE` : un invite arrive ou change (aussi pour une pre-invitation, evenement 0).
    Invitation { invite: u64, evenement: u64, invitation: u64, niveau: u8, statut: u8, heure_reponse: Option<HeureCompacte>, par_autrui: bool },
    /// `SMSG_CALENDAR_EVENT_STATUS`.
    StatutInvite { invite: u64, evenement: u64, statut: u8, rang: u8, heure_reponse: HeureCompacte },
    /// `SMSG_CALENDAR_EVENT_REMOVED_ALERT`.
    EvenementRetire(u64),
    /// Alerte qui impose de relire le calendrier (et l'evenement ouvert s'il est cite).
    Relecture(Option<u64>),
}

pub fn demander_calendrier() -> Packet {
    Packet::new(opcodes::CMSG_CALENDAR_GET_CALENDAR)
}

pub fn demander_en_attente() -> Packet {
    Packet::new(opcodes::CMSG_CALENDAR_GET_NUM_PENDING)
}

fn guid_empaquete(p: &mut Packet) -> Option<u64> {
    if !p.has_remaining(1) {
        return None;
    }
    let masque = p.read_u8();
    let mut v = 0u64;
    for i in 0..8 {
        if masque & (1 << i) != 0 {
            if !p.has_remaining(1) {
                return None;
            }
            v |= u64::from(p.read_u8()) << (8 * i);
        }
    }
    Some(v)
}

pub fn parse(opcode: u16, p: Packet) -> Option<EvenementCalendrierReseau> {
    lire(opcode, p, None)
}

/// TSK-816 : comme [`parse`], et pour `SMSG_CALENDAR_SEND_CALENDAR` la suite du paquet
/// ([`EvenementCalendrierReseau::Complements`]) juste apres le calendrier.
pub fn parse_tout(opcode: u16, p: Packet) -> Vec<EvenementCalendrierReseau> {
    let mut suite = EvenementCalendrierReseau::Complements { remises: Vec::new(), fetes: Vec::new() };
    let premier = lire(opcode, p, Some(&mut suite));
    match premier {
        Some(c @ EvenementCalendrierReseau::Calendrier { .. }) => vec![c, suite],
        autre => autre.into_iter().collect(),
    }
}

/// Remises de raid puis fetes modifiees (AzerothCore `HandleCalendarGetCalendar`, apres les verrous).
/// Un paquet qui s'arrete avant (serveur local, emulateur plus ancien) donne des listes vides ; une
/// fete tronquee est ecartee.
fn lire_complements(p: &mut Packet) -> EvenementCalendrierReseau {
    let mut remises = Vec::new();
    let mut fetes = Vec::new();
    if p.has_remaining(4) {
        let n = p.read_u32() as usize;
        for _ in 0..n.min(512) {
            if !p.has_remaining(12) {
                break;
            }
            remises.push(RemiseCalendrier { carte: p.read_u32(), dans: p.read_u32() as i32, decalage: p.read_u32() as i32 });
        }
    }
    if p.has_remaining(4) {
        let n = p.read_u32() as usize;
        let taille = 4 * (5 + DATES_DE_FETE + 2 * ETAPES_DE_FETE) + 1;
        for _ in 0..n.min(512) {
            if !p.has_remaining(taille) {
                break;
            }
            let (id, region, boucle, priorite, filtre) = (p.read_u32(), p.read_u32(), p.read_u32(), p.read_u32(), p.read_u32() as i32);
            let dates = (0..DATES_DE_FETE).map(|_| p.read_u32()).collect();
            let durees = (0..ETAPES_DE_FETE).map(|_| p.read_u32()).collect();
            let drapeaux = (0..ETAPES_DE_FETE).map(|_| p.read_u32()).collect();
            let texture = p.read_string();
            fetes.push(FeteCalendrier { id, region, boucle, priorite, filtre, dates, durees, drapeaux, texture });
        }
    }
    EvenementCalendrierReseau::Complements { remises, fetes }
}

fn lire(opcode: u16, mut p: Packet, mut suite: Option<&mut EvenementCalendrierReseau>) -> Option<EvenementCalendrierReseau> {
    match opcode {
        opcodes::SMSG_CALENDAR_SEND_NUM_PENDING => {
            p.has_remaining(4).then(|| EvenementCalendrierReseau::EnAttente(p.read_u32()))
        }
        opcodes::SMSG_CALENDAR_COMMAND_RESULT => {
            if !p.has_remaining(4 + 1 + 1 + 4) {
                return None;
            }
            let _ = p.read_u32();
            let _ = p.read_u8();
            // Un texte pour trois erreurs (invites depassees, deja invite, ignore), sinon un octet nul.
            let parametre = if p.remaining() > 5 {
                p.read_string()
            } else {
                p.read_u8();
                String::new()
            };
            if !p.has_remaining(4) {
                return None;
            }
            Some(EvenementCalendrierReseau::Resultat { erreur: p.read_u32(), parametre })
        }
        opcodes::SMSG_CALENDAR_SEND_CALENDAR => {
            if !p.has_remaining(4) {
                return None;
            }
            let n = p.read_u32() as usize;
            let mut invitations = Vec::new();
            for _ in 0..n {
                if !p.has_remaining(8 + 8 + 1 + 1 + 1 + 1) {
                    return None;
                }
                let (evenement, invitation) = (p.read_u64(), p.read_u64());
                let (statut, rang, de_guilde) = (p.read_u8(), p.read_u8(), p.read_u8() != 0);
                let createur = guid_empaquete(&mut p)?;
                invitations.push(InvitationCalendrier { evenement, invitation, statut, rang, de_guilde, createur });
            }
            if !p.has_remaining(4) {
                return None;
            }
            let m = p.read_u32() as usize;
            let mut evenements = Vec::new();
            for _ in 0..m {
                if !p.has_remaining(8 + 1 + 4 + 4 + 4 + 4 + 1) {
                    return None;
                }
                let id = p.read_u64();
                let titre = p.read_string();
                if !p.has_remaining(4 + 4 + 4 + 4 + 1) {
                    return None;
                }
                let genre = p.read_u32();
                let heure = decoder_heure(p.read_u32());
                let drapeaux = p.read_u32();
                let donjon = p.read_u32() as i32;
                let createur = guid_empaquete(&mut p)?;
                evenements.push(EvenementCalendrier { id, titre, genre, heure, drapeaux, donjon, createur });
            }
            if !p.has_remaining(4 + 4 + 4) {
                return None;
            }
            let _heure_serveur = p.read_u32();
            let maintenant = decoder_heure(p.read_u32());
            let k = p.read_u32() as usize;
            let mut verrous = Vec::new();
            for _ in 0..k {
                if !p.has_remaining(4 + 4 + 4 + 8) {
                    break;
                }
                verrous.push(VerrouCalendrier { carte: p.read_u32(), difficulte: p.read_u32(), reste: p.read_u32(), instance: p.read_u64() });
            }
            if let Some(suite) = suite.as_mut() {
                **suite = lire_complements(&mut p);
            }
            Some(EvenementCalendrierReseau::Calendrier { invitations, evenements, maintenant, verrous })
        }
        _ => None,
    }
}

/// Texte d'une erreur du calendrier (`CalendarError`), `None` pour un succes.
pub fn texte_de_l_erreur(erreur: u32, parametre: &str) -> Option<String> {
    Some(match erreur {
        0 => return None,
        1 => "Trop d'evenements de guilde.".to_string(),
        2 => "Vous avez trop d'evenements.".to_string(),
        4 => "Trop d'invitations pour cet evenement.".to_string(),
        5 => "Vous n'avez pas la permission de faire cela.".to_string(),
        6 => "Cet evenement n'existe pas.".to_string(),
        7 => "Vous n'etes pas invite a cet evenement.".to_string(),
        9 => "Ce joueur n'est pas dans votre guilde.".to_string(),
        10 => format!("{parametre} est deja invite a cet evenement."),
        11 => "Joueur introuvable.".to_string(),
        12 => "Ce joueur n'est pas de votre faction.".to_string(),
        13 => format!("{parametre} vous ignore."),
        16 | 17 => "Date ou heure invalide.".to_string(),
        19 => "L'evenement doit avoir un titre.".to_string(),
        20 => "Cet evenement est deja passe.".to_string(),
        21 => "Cet evenement est verrouille.".to_string(),
        24 => "Le calendrier est desactive sur ce serveur.".to_string(),
        _ => format!("Calendrier : operation refusee (code {erreur})."),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guid_emp(p: &mut Packet, v: u64) {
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
        for o in octets {
            p.write_u8(o);
        }
    }

    fn heure(annee: u32, mois: u32, jour: u32, h: u32, m: u32) -> u32 {
        ((annee - 2000) << 24) | ((mois - 1) << 20) | ((jour - 1) << 14) | (h << 6) | m
    }

    #[test]
    fn l_heure_compacte_se_decode() {
        assert_eq!(decoder_heure(heure(2026, 10, 9, 21, 30)), HeureCompacte { annee: 2026, mois: 10, jour: 9, heure: 21, minute: 30 });
    }

    #[test]
    fn le_calendrier_se_lit_avec_ses_evenements_invitations_et_verrous() {
        let mut p = Packet::new(opcodes::SMSG_CALENDAR_SEND_CALENDAR);
        p.write_u32(1);
        p.write_u64(0x1_0000_0001);
        p.write_u64(77);
        p.write_u8(0);
        p.write_u8(2);
        p.write_u8(1);
        guid_emp(&mut p, 5);
        p.write_u32(1);
        p.write_u64(0x1_0000_0001);
        p.write_string("Raid Naxxramas");
        p.write_u32(0);
        p.write_u32(heure(2026, 10, 12, 20, 0));
        p.write_u32(0x40);
        p.write_u32(533u32);
        guid_emp(&mut p, 5);
        p.write_u32(0);
        p.write_u32(heure(2026, 10, 9, 18, 5));
        p.write_u32(1);
        for v in [533u32, 1, 3600] {
            p.write_u32(v);
        }
        p.write_u64(42);
        let Some(EvenementCalendrierReseau::Calendrier { invitations, evenements, maintenant, verrous }) = parse(opcodes::SMSG_CALENDAR_SEND_CALENDAR, p) else { panic!() };
        assert_eq!((invitations[0].evenement, invitations[0].invitation, invitations[0].statut, invitations[0].createur), (0x1_0000_0001, 77, 0, 5));
        assert!(invitations[0].de_guilde);
        assert_eq!((evenements[0].titre.as_str(), evenements[0].heure.jour, evenements[0].heure.heure, evenements[0].donjon), ("Raid Naxxramas", 12, 20, 533));
        assert_eq!((maintenant.mois, maintenant.jour), (10, 9));
        assert_eq!((verrous[0].carte, verrous[0].reste, verrous[0].instance), (533, 3600, 42));
    }

    /// TSK-816 : apres les verrous, les remises de raid et les fetes modifiees (AzerothCore
    /// `HandleCalendarGetCalendar`) ; un paquet qui s'arrete aux verrous donne des listes vides.
    #[test]
    fn tsk816_remises_de_raid_et_fetes_modifiees_suivent_les_verrous() {
        let entete = |p: &mut Packet| {
            p.write_u32(0); // invitations
            p.write_u32(0); // evenements
            p.write_u32(0);
            p.write_u32(heure(2026, 11, 28, 9, 0));
            p.write_u32(0); // verrous
        };
        let mut p = Packet::new(opcodes::SMSG_CALENDAR_SEND_CALENDAR);
        entete(&mut p);
        p.write_u32(1);
        for v in [533i32, 86_400, 0] {
            p.write_u32(v as u32);
        }
        p.write_u32(1);
        for v in [372u32, 0, 0, 1, u32::MAX] {
            p.write_u32(v);
        }
        for i in 0..DATES_DE_FETE {
            p.write_u32(if i == 0 { heure(2026, 9, 20, 0, 0) } else { 0 });
        }
        for i in 0..ETAPES_DE_FETE {
            p.write_u32(if i == 0 { 384 } else { 0 });
        }
        for _ in 0..ETAPES_DE_FETE {
            p.write_u32(0);
        }
        p.write_string("Calendar_Brewfest");
        let v = parse_tout(opcodes::SMSG_CALENDAR_SEND_CALENDAR, p);
        assert_eq!(v.len(), 2);
        assert!(matches!(v[0], EvenementCalendrierReseau::Calendrier { .. }));
        let EvenementCalendrierReseau::Complements { remises, fetes } = &v[1] else { panic!("{v:?}") };
        assert_eq!(remises, &vec![RemiseCalendrier { carte: 533, dans: 86_400, decalage: 0 }]);
        assert_eq!((fetes[0].id, fetes[0].filtre, fetes[0].durees[0], fetes[0].texture.as_str()), (372, -1, 384, "Calendar_Brewfest"));
        assert_eq!(decoder_heure(fetes[0].dates[0]).jour, 20);

        let mut court = Packet::new(opcodes::SMSG_CALENDAR_SEND_CALENDAR);
        entete(&mut court);
        let v = parse_tout(opcodes::SMSG_CALENDAR_SEND_CALENDAR, court);
        assert_eq!(v[1], EvenementCalendrierReseau::Complements { remises: vec![], fetes: vec![] });
        let mut attente = Packet::new(opcodes::SMSG_CALENDAR_SEND_NUM_PENDING);
        attente.write_u32(2);
        assert_eq!(parse_tout(opcodes::SMSG_CALENDAR_SEND_NUM_PENDING, attente), vec![EvenementCalendrierReseau::EnAttente(2)]);
    }

    #[test]
    fn un_calendrier_tronque_n_invente_rien() {
        let mut p = Packet::new(opcodes::SMSG_CALENDAR_SEND_CALENDAR);
        p.write_u32(2);
        p.write_u64(1);
        assert_eq!(parse(opcodes::SMSG_CALENDAR_SEND_CALENDAR, p), None);
    }

    #[test]
    fn invitations_en_attente_et_erreurs() {
        let mut p = Packet::new(opcodes::SMSG_CALENDAR_SEND_NUM_PENDING);
        p.write_u32(3);
        assert_eq!(parse(opcodes::SMSG_CALENDAR_SEND_NUM_PENDING, p), Some(EvenementCalendrierReseau::EnAttente(3)));
        let mut e = Packet::new(opcodes::SMSG_CALENDAR_COMMAND_RESULT);
        e.write_u32(0);
        e.write_u8(0);
        e.write_string("Lutop");
        e.write_u32(10);
        assert_eq!(
            parse(opcodes::SMSG_CALENDAR_COMMAND_RESULT, e),
            Some(EvenementCalendrierReseau::Resultat { erreur: 10, parametre: "Lutop".into() })
        );
        let mut f = Packet::new(opcodes::SMSG_CALENDAR_COMMAND_RESULT);
        f.write_u32(0);
        f.write_u8(0);
        f.write_u8(0);
        f.write_u32(6);
        assert_eq!(parse(opcodes::SMSG_CALENDAR_COMMAND_RESULT, f), Some(EvenementCalendrierReseau::Resultat { erreur: 6, parametre: String::new() }));
        assert_eq!(texte_de_l_erreur(10, "Lutop").as_deref(), Some("Lutop est deja invite a cet evenement."));
        assert_eq!(texte_de_l_erreur(0, ""), None);
    }

    #[test]
    fn l_heure_se_decode_puis_se_reencode_identique() {
        let h = HeureCompacte { annee: 2026, mois: 12, jour: 31, heure: 23, minute: 59 };
        assert_eq!(decoder_heure(encoder_heure(&h)), h);
    }

    #[test]
    fn la_creation_d_un_evenement_suit_le_format_du_serveur() {
        let e = EvenementEcrit {
            titre: "Raid".into(), description: "Naxx".into(), genre: 0, repetition: 0, max_invites: 100, donjon: 533,
            heure: HeureCompacte { annee: 2026, mois: 10, jour: 12, heure: 20, minute: 0 }, drapeaux: 1,
            invites: vec![(5, 0, 0), (0x1_0000_0002, 0, 1)],
        };
        let p = construire(&OrdreCalendrier::Ajouter(e.clone()));
        assert_eq!(p.opcode, opcodes::CMSG_CALENDAR_ADD_EVENT);
        // titre, description, type, repetition, max, donjon, heure, fuseau, drapeaux, nombre d'invites, 2 invites empaquetes.
        let fixe = ("Raid".len() + 1) + ("Naxx".len() + 1) + 1 + 1 + 4 + 4 + 4 + 4 + 4;
        assert_eq!(&p.data[fixe..fixe + 4], &2u32.to_le_bytes());
        // GUID 5 : masque 1, un octet ; puis statut, rang.
        assert_eq!(&p.data[fixe + 4..fixe + 8], &[1, 5, 0, 0]);
        // Une annonce de guilde (sans invites) n'ecrit pas la liste.
        let annonce = construire(&OrdreCalendrier::Ajouter(EvenementEcrit { drapeaux: 0x40 | 0x400, ..e }));
        assert_eq!(annonce.data.len(), fixe);
    }

    #[test]
    fn les_ordres_d_invitation_et_de_reponse() {
        let inv = construire(&OrdreCalendrier::Inviter { evenement: 9, invitation: 0, nom: "Lutop".into(), pre_invitation: true, guilde: false });
        assert_eq!(inv.data.len(), 8 + 8 + 6 + 1 + 1);
        assert_eq!(&inv.data[inv.data.len() - 2..], &[1, 0]);
        let rsvp = construire(&OrdreCalendrier::Repondre { evenement: 9, invitation: 3, statut: 1 });
        assert_eq!((rsvp.opcode, rsvp.data.len()), (opcodes::CMSG_CALENDAR_EVENT_RSVP, 17));
        let ret = construire(&OrdreCalendrier::RetirerInvite { invite: 5, invitation: 3, mon_invitation: 2, evenement: 9 });
        assert_eq!(ret.data.len(), 2 + 24);
        assert_eq!(construire(&OrdreCalendrier::Evenement(9)).data, 9u64.to_le_bytes());
        assert_eq!(construire(&OrdreCalendrier::Supprimer(9)).data.len(), 8 + 8 + 4);
    }

    #[test]
    fn le_detail_d_un_evenement_se_lit_avec_ses_invites() {
        let mut p = Packet::new(opcodes::SMSG_CALENDAR_SEND_EVENT);
        p.write_u8(0);
        guid_emp(&mut p, 5);
        p.write_u64(0x1_0000_0001);
        p.write_string("Raid");
        p.write_string("Naxx");
        p.write_u8(0);
        p.write_u8(0);
        p.write_u32(100);
        p.write_u32(533);
        p.write_u32(1);
        p.write_u32(heure(2026, 10, 12, 20, 0));
        p.write_u32(heure(2026, 10, 12, 20, 0));
        p.write_u32(42);
        p.write_u32(1);
        guid_emp(&mut p, 6);
        for v in [80u8, 1, 0, 1] {
            p.write_u8(v);
        }
        p.write_u64(77);
        p.write_u32(heure(2026, 10, 9, 18, 5));
        p.write_string("present");
        let Some(EvenementCalendrierReseau::Detail(d)) = parse_edition(opcodes::SMSG_CALENDAR_SEND_EVENT, p) else { panic!() };
        assert_eq!((d.createur, d.id, d.titre.as_str(), d.donjon, d.guilde), (5, 0x1_0000_0001, "Raid", 533, 42));
        assert_eq!(d.invites.len(), 1);
        assert_eq!((d.invites[0].guid, d.invites[0].niveau, d.invites[0].statut, d.invites[0].invitation, d.invites[0].texte.as_str()), (6, 80, 1, 77, "present"));
        // Tronque au milieu des invites : rien n'est devine.
        let mut t = Packet::new(opcodes::SMSG_CALENDAR_SEND_EVENT);
        t.write_u8(0);
        guid_emp(&mut t, 5);
        t.write_u64(1);
        t.write_string("R");
        t.write_string("");
        for v in [0u8, 0] {
            t.write_u8(v);
        }
        for v in [100u32, 0, 0, 0, 0, 0, 3] {
            t.write_u32(v);
        }
        assert_eq!(parse_edition(opcodes::SMSG_CALENDAR_SEND_EVENT, t), None);
    }

    #[test]
    fn invitation_statut_suppression_et_relecture() {
        let mut p = Packet::new(opcodes::SMSG_CALENDAR_EVENT_INVITE);
        guid_emp(&mut p, 6);
        p.write_u64(9);
        p.write_u64(77);
        for v in [80u8, 1, 1] {
            p.write_u8(v);
        }
        p.write_u32(heure(2026, 10, 9, 18, 5));
        p.write_u8(1);
        let Some(EvenementCalendrierReseau::Invitation { invite, evenement, statut, heure_reponse, par_autrui, .. }) = parse_edition(opcodes::SMSG_CALENDAR_EVENT_INVITE, p) else { panic!() };
        assert_eq!((invite, evenement, statut, par_autrui), (6, 9, 1, true));
        assert_eq!(heure_reponse.map(|h| h.jour), Some(9));
        let mut s = Packet::new(opcodes::SMSG_CALENDAR_EVENT_STATUS);
        guid_emp(&mut s, 6);
        s.write_u64(9);
        s.write_u32(0);
        s.write_u32(0);
        s.write_u8(3);
        s.write_u8(0);
        s.write_u32(heure(2026, 10, 9, 18, 5));
        assert!(matches!(parse_edition(opcodes::SMSG_CALENDAR_EVENT_STATUS, s), Some(EvenementCalendrierReseau::StatutInvite { statut: 3, evenement: 9, .. })));
        let mut r = Packet::new(opcodes::SMSG_CALENDAR_EVENT_REMOVED_ALERT);
        r.write_u8(1);
        r.write_u64(9);
        r.write_u32(0);
        assert_eq!(parse_edition(opcodes::SMSG_CALENDAR_EVENT_REMOVED_ALERT, r), Some(EvenementCalendrierReseau::EvenementRetire(9)));
        let mut u = Packet::new(opcodes::SMSG_CALENDAR_EVENT_UPDATED_ALERT);
        u.write_u8(1);
        u.write_u64(9);
        assert_eq!(parse_edition(opcodes::SMSG_CALENDAR_EVENT_UPDATED_ALERT, u), Some(EvenementCalendrierReseau::Relecture(Some(9))));
        assert_eq!(parse_edition(opcodes::SMSG_CALENDAR_CLEAR_PENDING_ACTION, Packet::new(opcodes::SMSG_CALENDAR_CLEAR_PENDING_ACTION)), Some(EvenementCalendrierReseau::Relecture(None)));
    }
}
