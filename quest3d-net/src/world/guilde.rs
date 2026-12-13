//! TSK-659 -- guilde : adhesion, roster, rangs, MOTD et notes.
//!
//! Formats d'apres AzerothCore (`GuildPackets.cpp`, `Guild.cpp::HandleRoster`, `GuildHandler.cpp`).
//! Le serveur reste seul juge des droits : le client emet les gestes et lit ce qui revient.
//! Le coffre de guilde releve de TSK-545, la creation par charte de TSK-686.

use crate::packet::Packet;
use crate::world::opcodes;

/// Un geste du joueur vers le serveur.
#[derive(Debug, Clone, PartialEq)]
pub enum OrdreGuilde {
    Roster,
    Info,
    /// `CMSG_GUILD_QUERY` : nom de la guilde et noms des rangs, par identifiant.
    Requete(u32),
    Inviter(String),
    Accepter,
    Refuser,
    Quitter,
    Dissoudre,
    Exclure(String),
    Promouvoir(String),
    Retrograder(String),
    Chef(String),
    Motd(String),
    NotePublique { nom: String, note: String },
    NoteOfficier { nom: String, note: String },
    TexteInfo(String),
    /// TSK-686 : `CMSG_PETITION_BUY` aupres d'un maitre de guilde.
    AcheterCharte { pnj: u64, nom: String },
    /// `CMSG_PETITION_SHOW_SIGNATURES` : ouvre la charte (GUID de l'objet).
    VoirCharte(u64),
    /// `CMSG_PETITION_SIGN`.
    SignerCharte(u64),
    /// `CMSG_OFFER_PETITION` : propose la charte a un joueur.
    ProposerCharte { charte: u64, cible: u64 },
    /// `CMSG_TURN_IN_PETITION` : remet la charte, ce qui cree la guilde.
    RendreCharte(u64),
    /// `CMSG_PETITION_QUERY` : titre, proprietaire et nombre de signatures requises.
    RequeteCharte { id: u32, charte: u64 },
    // TSK-984 lot S : droits, journaux et rangs.
    /// `MSG_GUILD_PERMISSIONS` : les droits du joueur dans sa guilde.
    Permissions,
    /// `MSG_GUILD_BANK_LOG_QUERY` : le journal d'un onglet du coffre (6 = l'or).
    JournalDeBanque(u8),
    /// `MSG_GUILD_EVENT_LOG_QUERY` : le journal des arrivees, departs, promotions.
    JournalDEvenements,
    /// `CMSG_GUILD_RANK` : redefinit un rang (droits, nom, retrait d'or, onglets (droits, retraits)).
    DefinirRang { id: u32, droits: u32, nom: String, retrait_or: u32, onglets: Vec<(u32, u32)> },
    /// `CMSG_GUILD_ADD_RANK` / `CMSG_GUILD_DEL_RANK` (le dernier rang).
    AjouterRang(String),
    SupprimerRang,
    // TSK-996 : charte (renommage, refus), embleme, tabard, texte de coffre.
    /// `MSG_PETITION_RENAME` : charte et nouveau nom.
    RenommerCharte { charte: u64, nom: String },
    /// `MSG_PETITION_DECLINE` : refuse la charte proposee.
    RefuserCharte(u64),
    /// `MSG_SAVE_GUILD_EMBLEM` : vendeur de tabards, style, couleur, bordure, couleur de bordure, fond.
    SauverEmbleme { pnj: u64, style: u32, couleur: u32, bordure: u32, couleur_de_bordure: u32, fond: u32 },
    /// `MSG_TABARDVENDOR_ACTIVATE` : ouvre le vendeur de tabards.
    ActiverTabard(u64),
    /// `CMSG_SET_GUILD_BANK_TEXT` / `MSG_QUERY_GUILD_BANK_TEXT` : texte d'un onglet du coffre.
    TexteDeBanque { onglet: u8, texte: String },
    DemanderTexteDeBanque(u8),
    /// TSK-1346 : Cata seulement (rien en 3.3.5a) : actualites, recompenses et defis de la guilde.
    Actualites,
    Recompenses,
    Defis,
}

/// TSK-1346 : une actualite de guilde (Cata, `SMSG_GUILD_NEWS`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ActualiteGuilde {
    pub id: i32,
    /// Date compacte (`decoder_heure` du calendrier, jour de semaine en bits 11-13).
    pub date: u32,
    /// `GuildNews` : 0 haut fait de guilde, 1 haut fait de joueur, 2 boss vaincu, 3 objet ramasse, 4 objet fabrique,
    /// 5 objet achete, 6 niveau de guilde, 7 creation, 8 evenement.
    pub genre: i32,
    /// Drapeaux (1 : epinglee).
    pub drapeaux: i32,
    pub donnees: [i32; 2],
    pub membre: u64,
    /// Nom du membre s'il est connu du pont (roster), sinon vide : l'hote le cherche par GUID.
    pub nom: String,
}

/// TSK-1346 : une recompense de guilde (Cata, `SMSG_GUILD_REWARD_LIST`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RecompenseGuilde {
    pub objet: u32,
    pub hauts_faits: Vec<u32>,
    pub races: u64,
    pub reputation_min: i32,
    pub cout: u64,
}

/// Une ligne du journal du coffre (`MSG_GUILD_BANK_LOG_QUERY`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LigneDeBanque {
    /// `GuildBankEventLogTypes` : 1 depot d'objet, 2 retrait, 3 et 7 deplacement, 4 depot d'or, 5 retrait d'or, 6 reparation, 9 achat d'onglet.
    pub genre: u8,
    pub joueur: u64,
    /// L'or en cuivre pour un mouvement d'argent, sinon l'entree de l'objet.
    pub valeur: u32,
    pub nombre: u32,
    /// Onglet d'arrivee pour un deplacement.
    pub onglet_cible: u8,
    /// Secondes ecoulees depuis la ligne.
    pub depuis_s: u32,
}

/// Une ligne du journal des evenements (`MSG_GUILD_EVENT_LOG_QUERY`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LigneDEvenement {
    /// `GuildEventLogTypes` : 1 invitation, 2 arrivee, 3 promotion, 4 retrogradation, 5 exclusion, 6 depart.
    pub genre: u8,
    pub joueur1: u64,
    pub joueur2: u64,
    pub rang: u8,
    pub depuis_s: u32,
}

/// Genres de lignes du coffre qui portent de l'or plutot qu'un objet.
pub fn ligne_d_or(genre: u8) -> bool {
    matches!(genre, 4 | 5 | 6 | 8 | 9)
}

/// Un rang : droits (`GR_RIGHT_*`) et plafond de retrait quotidien en cuivre.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RangGuilde {
    pub droits: u32,
    pub retrait_or: u32,
}

/// Un membre du roster. La note d'officier est vide quand le serveur ne la divulgue pas.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MembreGuilde {
    pub guid: u64,
    /// Bit 0 en ligne, 1 absent, 2 occupe.
    pub statut: u8,
    pub nom: String,
    pub rang: i32,
    pub niveau: u8,
    pub classe: u8,
    pub sexe: u8,
    pub zone: i32,
    /// Jours depuis la derniere connexion (seulement hors ligne).
    pub derniere_connexion: f32,
    pub note: String,
    pub note_officier: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EvenementGuilde {
    Roster { motd: String, info: String, rangs: Vec<RangGuilde>, membres: Vec<MembreGuilde> },
    /// `SMSG_GUILD_QUERY_RESPONSE`.
    Requete { id: u32, nom: String, rangs: Vec<String> },
    /// `SMSG_GUILD_INFO` : nom, date de creation (jour, mois, annee), membres, comptes.
    Info { nom: String, jour: u32, mois: u32, annee: u32, membres: i32, comptes: i32 },
    Invitation { inviteur: String, guilde: String },
    /// `SMSG_GUILD_EVENT` : `genre` (`GuildEvents`), parametres textuels, GUID pour arrivee, depart, connexion.
    Evenement { genre: u8, params: Vec<String>, guid: Option<u64> },
    /// `SMSG_GUILD_COMMAND_RESULT` : `commande` (`GuildCommandType`), nom, `resultat` (`GuildCommandError`, 0 succes).
    Resultat { commande: i32, nom: String, resultat: i32 },
    /// `SMSG_PETITION_SHOWLIST` : la charte en vente chez ce PNJ.
    /// `entrees` : une charte (maitre de guilde) ou trois (maitre d'arene).
    ListeChartes { pnj: u64, prix: u32, signatures: u32, entrees: u8 },
    /// `SMSG_PETITION_SHOW_SIGNATURES` (aussi apres une proposition).
    SignaturesCharte { charte: u64, proprietaire: u64, id: u32, signataires: Vec<u64> },
    /// `SMSG_PETITION_SIGN_RESULTS` : 0 signee, 1 deja signee, 2 deja en guilde, 3 sa propre charte, 4 autre royaume.
    ResultatSignature { charte: u64, joueur: u64, resultat: u32 },
    /// `SMSG_TURN_IN_PETITION_RESULTS` : 0 guilde creee, 2 deja en guilde, 4 signatures manquantes.
    ResultatRemise(u32),
    /// `SMSG_PETITION_QUERY_RESPONSE`.
    InfosCharte { id: u32, proprietaire: u64, nom: String, requises: u32, maximum: u32 },
    /// `MSG_GUILD_PERMISSIONS` : rang du joueur, droits, retrait d'or par jour, onglets achetes, (droits, retraits) par onglet.
    Permissions { rang: u32, droits: u32, retrait_or: u32, onglets_achetes: u8, onglets: Vec<(u32, u32)> },
    /// `MSG_GUILD_BANK_LOG_QUERY` : onglet (6 = l'or) et lignes.
    JournalDeBanque { onglet: u8, lignes: Vec<LigneDeBanque> },
    /// `MSG_GUILD_EVENT_LOG_QUERY`.
    JournalDEvenements(Vec<LigneDEvenement>),
    // TSK-996.
    /// `MSG_PETITION_RENAME` : la charte porte son nouveau nom.
    CharteRenommee { charte: u64, nom: String },
    /// `MSG_PETITION_DECLINE` : le joueur nomme a refuse la charte.
    CharteRefusee(u64),
    /// `MSG_SAVE_GUILD_EMBLEM` : 0 succes, 1 pas de guilde, 2 pas chef, 3 pas assez d'or, 4 vendeur invalide.
    ResultatDEmbleme(u32),
    /// `MSG_TABARDVENDOR_ACTIVATE` : le vendeur de tabards s'ouvre.
    TabardActif(u64),
    /// `MSG_QUERY_GUILD_BANK_TEXT`.
    TexteDeBanque { onglet: u8, texte: String },
    /// TSK-1346 : Cata, actualites, recompenses, defis (par type : fait, requis, or au niveau max, or).
    Actualites(Vec<ActualiteGuilde>),
    Recompenses(Vec<RecompenseGuilde>),
    Defis(Vec<(i32, i32, i32, i32)>),
}

pub fn construire(ordre: &OrdreGuilde) -> Packet {
    let avec_texte = |op: u16, t: &str| {
        let mut p = Packet::new(op);
        p.write_string(t);
        p
    };
    match ordre {
        OrdreGuilde::Roster => Packet::new(opcodes::CMSG_GUILD_ROSTER),
        OrdreGuilde::Info => Packet::new(opcodes::CMSG_GUILD_INFO),
        OrdreGuilde::Requete(id) => {
            let mut p = Packet::new(opcodes::CMSG_GUILD_QUERY);
            p.write_u32(*id);
            p
        }
        OrdreGuilde::Inviter(n) => avec_texte(opcodes::CMSG_GUILD_INVITE, n),
        OrdreGuilde::Accepter => Packet::new(opcodes::CMSG_GUILD_ACCEPT),
        OrdreGuilde::Refuser => Packet::new(opcodes::CMSG_GUILD_DECLINE),
        OrdreGuilde::Quitter => Packet::new(opcodes::CMSG_GUILD_LEAVE),
        OrdreGuilde::Dissoudre => Packet::new(opcodes::CMSG_GUILD_DISBAND),
        OrdreGuilde::Exclure(n) => avec_texte(opcodes::CMSG_GUILD_REMOVE, n),
        OrdreGuilde::Promouvoir(n) => avec_texte(opcodes::CMSG_GUILD_PROMOTE, n),
        OrdreGuilde::Retrograder(n) => avec_texte(opcodes::CMSG_GUILD_DEMOTE, n),
        OrdreGuilde::Chef(n) => avec_texte(opcodes::CMSG_GUILD_LEADER, n),
        OrdreGuilde::Motd(t) => avec_texte(opcodes::CMSG_GUILD_MOTD, t),
        OrdreGuilde::TexteInfo(t) => avec_texte(opcodes::CMSG_GUILD_INFO_TEXT, t),
        OrdreGuilde::AcheterCharte { pnj, nom } => {
            let mut p = Packet::new(opcodes::CMSG_PETITION_BUY);
            p.write_u64(*pnj);
            p.write_u32(0);
            p.write_u64(0);
            p.write_string(nom);
            p.write_string("");
            for _ in 0..7 {
                p.write_u32(0);
            }
            p.write_u16(0);
            for _ in 0..3 {
                p.write_u32(0);
            }
            for _ in 0..10 {
                p.write_string("");
            }
            // Indice 1 = charte de guilde.
            p.write_u32(1);
            p.write_u32(0);
            p
        }
        OrdreGuilde::VoirCharte(g) | OrdreGuilde::SignerCharte(g) | OrdreGuilde::RendreCharte(g) => {
            let op = match ordre {
                OrdreGuilde::VoirCharte(_) => opcodes::CMSG_PETITION_SHOW_SIGNATURES,
                OrdreGuilde::SignerCharte(_) => opcodes::CMSG_PETITION_SIGN,
                _ => opcodes::CMSG_TURN_IN_PETITION,
            };
            let mut p = Packet::new(op);
            p.write_u64(*g);
            if matches!(ordre, OrdreGuilde::SignerCharte(_)) {
                p.write_u8(0);
            }
            p
        }
        OrdreGuilde::ProposerCharte { charte, cible } => {
            let mut p = Packet::new(opcodes::CMSG_OFFER_PETITION);
            p.write_u32(0);
            p.write_u64(*charte);
            p.write_u64(*cible);
            p
        }
        OrdreGuilde::RequeteCharte { id, charte } => {
            let mut p = Packet::new(opcodes::CMSG_PETITION_QUERY);
            p.write_u32(*id);
            p.write_u64(*charte);
            p
        }
        OrdreGuilde::Permissions => Packet::new(opcodes::MSG_GUILD_PERMISSIONS),
        OrdreGuilde::JournalDEvenements => Packet::new(opcodes::MSG_GUILD_EVENT_LOG_QUERY),
        OrdreGuilde::JournalDeBanque(onglet) => {
            let mut p = Packet::new(opcodes::MSG_GUILD_BANK_LOG_QUERY);
            p.write_u8(*onglet);
            p
        }
        OrdreGuilde::DefinirRang { id, droits, nom, retrait_or, onglets } => {
            let mut p = Packet::new(opcodes::CMSG_GUILD_RANK);
            p.write_u32(*id);
            p.write_u32(*droits);
            p.write_string(nom);
            p.write_u32(*retrait_or);
            for i in 0..ONGLETS_DE_COFFRE {
                let (d, r) = onglets.get(i).copied().unwrap_or_default();
                p.write_u32(d);
                p.write_u32(r);
            }
            p
        }
        OrdreGuilde::AjouterRang(n) => avec_texte(opcodes::CMSG_GUILD_ADD_RANK, n),
        OrdreGuilde::RenommerCharte { charte, nom } => {
            let mut p = Packet::new(opcodes::MSG_PETITION_RENAME);
            p.write_u64(*charte);
            p.write_string(nom);
            p
        }
        OrdreGuilde::RefuserCharte(charte) => {
            let mut p = Packet::new(opcodes::MSG_PETITION_DECLINE);
            p.write_u64(*charte);
            p
        }
        OrdreGuilde::SauverEmbleme { pnj, style, couleur, bordure, couleur_de_bordure, fond } => {
            let mut p = Packet::new(opcodes::MSG_SAVE_GUILD_EMBLEM);
            p.write_u64(*pnj);
            for v in [style, couleur, bordure, couleur_de_bordure, fond] {
                p.write_u32(*v);
            }
            p
        }
        OrdreGuilde::ActiverTabard(pnj) => {
            let mut p = Packet::new(opcodes::MSG_TABARDVENDOR_ACTIVATE);
            p.write_u64(*pnj);
            p
        }
        OrdreGuilde::TexteDeBanque { onglet, texte } => {
            let mut p = Packet::new(opcodes::CMSG_SET_GUILD_BANK_TEXT);
            p.write_u8(*onglet);
            p.write_string(texte);
            p
        }
        OrdreGuilde::DemanderTexteDeBanque(onglet) => {
            let mut p = Packet::new(opcodes::MSG_QUERY_GUILD_BANK_TEXT);
            p.write_u8(*onglet);
            p
        }
        // TSK-1346 : sans equivalent 3.3.5a ; `dispatch` ne les envoie pas (le roster n'est qu'un paquet inoffensif).
        OrdreGuilde::Actualites | OrdreGuilde::Recompenses | OrdreGuilde::Defis => Packet::new(opcodes::CMSG_GUILD_ROSTER),
        OrdreGuilde::SupprimerRang => Packet::new(opcodes::CMSG_GUILD_DEL_RANK),
        OrdreGuilde::NotePublique { nom, note } | OrdreGuilde::NoteOfficier { nom, note } => {
            let op = if matches!(ordre, OrdreGuilde::NotePublique { .. }) {
                opcodes::CMSG_GUILD_SET_PUBLIC_NOTE
            } else {
                opcodes::CMSG_GUILD_SET_OFFICER_NOTE
            };
            let mut p = Packet::new(op);
            p.write_string(nom);
            p.write_string(note);
            p
        }
    }
}

/// Six onglets de coffre : drapeaux et retrait d'objets par jour, apres l'or.
const ONGLETS_DE_COFFRE: usize = 6;
const OCTETS_PAR_RANG: usize = 4 + 4 + ONGLETS_DE_COFFRE * 8;

pub fn parse(opcode: u16, mut p: Packet) -> Option<EvenementGuilde> {
    match opcode {
        // TSK-996.
        opcodes::MSG_PETITION_RENAME => {
            if !p.has_remaining(9) {
                return None;
            }
            Some(EvenementGuilde::CharteRenommee { charte: p.read_u64(), nom: p.read_string() })
        }
        opcodes::MSG_PETITION_DECLINE => p.has_remaining(8).then(|| EvenementGuilde::CharteRefusee(p.read_u64())),
        opcodes::MSG_SAVE_GUILD_EMBLEM => p.has_remaining(4).then(|| EvenementGuilde::ResultatDEmbleme(p.read_u32())),
        opcodes::MSG_TABARDVENDOR_ACTIVATE => p.has_remaining(8).then(|| EvenementGuilde::TabardActif(p.read_u64())),
        opcodes::MSG_QUERY_GUILD_BANK_TEXT => {
            if !p.has_remaining(2) {
                return None;
            }
            Some(EvenementGuilde::TexteDeBanque { onglet: p.read_u8(), texte: p.read_string() })
        }
        opcodes::SMSG_GUILD_ROSTER => {
            if !p.has_remaining(4) {
                return None;
            }
            let n_membres = p.read_u32() as usize;
            let motd = p.read_string();
            let info = p.read_string();
            if !p.has_remaining(4) {
                return None;
            }
            let n_rangs = p.read_u32() as usize;
            if n_rangs > 10 || !p.has_remaining(n_rangs * OCTETS_PAR_RANG) {
                return None;
            }
            let rangs = (0..n_rangs)
                .map(|_| {
                    let droits = p.read_u32();
                    let retrait_or = p.read_u32();
                    for _ in 0..ONGLETS_DE_COFFRE {
                        p.read_u32();
                        p.read_u32();
                    }
                    RangGuilde { droits, retrait_or }
                })
                .collect();
            let mut membres = Vec::new();
            for _ in 0..n_membres {
                // guid, statut, nom (au moins l'octet nul), rang, niveau, classe, sexe, zone.
                if !p.has_remaining(8 + 1 + 1 + 4 + 3 + 4) {
                    break;
                }
                let guid = p.read_u64();
                let statut = p.read_u8();
                let nom = p.read_string();
                if !p.has_remaining(4 + 3 + 4) {
                    break;
                }
                let rang = p.read_u32() as i32;
                let (niveau, classe, sexe) = (p.read_u8(), p.read_u8(), p.read_u8());
                let zone = p.read_u32() as i32;
                let derniere_connexion = if statut == 0 && p.has_remaining(4) { f32::from_bits(p.read_u32()) } else { 0.0 };
                let note = p.read_string();
                let note_officier = p.read_string();
                membres.push(MembreGuilde { guid, statut, nom, rang, niveau, classe, sexe, zone, derniere_connexion, note, note_officier });
            }
            Some(EvenementGuilde::Roster { motd, info, rangs, membres })
        }
        opcodes::SMSG_GUILD_QUERY_RESPONSE => {
            if !p.has_remaining(4) {
                return None;
            }
            let id = p.read_u32();
            let nom = p.read_string();
            // Dix noms de rang (vides au-dela du dernier), puis cinq valeurs d'emblème et le nombre de rangs.
            let mut rangs = Vec::new();
            for _ in 0..10 {
                if !p.has_remaining(1) {
                    return None;
                }
                rangs.push(p.read_string());
            }
            if p.has_remaining(6 * 4) {
                for _ in 0..5 {
                    p.read_u32();
                }
                let n = p.read_u32() as usize;
                rangs.truncate(n.min(10));
            }
            Some(EvenementGuilde::Requete { id, nom, rangs })
        }
        opcodes::SMSG_GUILD_INFO => {
            // AzerothCore : nom, jour, mois, annee, membres, comptes (cinq u32).
            let nom = p.read_string();
            if !p.has_remaining(20) {
                return None;
            }
            Some(EvenementGuilde::Info { nom, jour: p.read_u32(), mois: p.read_u32(), annee: p.read_u32(), membres: p.read_u32() as i32, comptes: p.read_u32() as i32 })
        }
        opcodes::SMSG_GUILD_INVITE => {
            if !p.has_remaining(2) {
                return None;
            }
            let inviteur = p.read_string();
            Some(EvenementGuilde::Invitation { inviteur, guilde: p.read_string() })
        }
        opcodes::SMSG_GUILD_EVENT => {
            if !p.has_remaining(2) {
                return None;
            }
            let genre = p.read_u8();
            let n = p.read_u8() as usize;
            let params = (0..n).map(|_| p.read_string()).collect();
            // Arrivee (3), depart (4), connexion (12) et deconnexion (13) terminent par le GUID.
            let guid = (matches!(genre, 3 | 4 | 12 | 13) && p.has_remaining(8)).then(|| p.read_u64());
            Some(EvenementGuilde::Evenement { genre, params, guid })
        }
        opcodes::SMSG_PETITION_SHOWLIST => {
            // PNJ, nombre, puis par entree : indice, objet, affichage, prix, inconnu, signatures requises.
            if !p.has_remaining(8 + 1 + 6 * 4) {
                return None;
            }
            let pnj = p.read_u64();
            let entrees = p.read_u8();
            let (_indice, _objet, _affichage) = (p.read_u32(), p.read_u32(), p.read_u32());
            let prix = p.read_u32();
            let _inconnu = p.read_u32();
            Some(EvenementGuilde::ListeChartes { pnj, prix, signatures: p.read_u32(), entrees })
        }
        opcodes::SMSG_PETITION_SHOW_SIGNATURES => {
            if !p.has_remaining(8 + 8 + 4 + 1) {
                return None;
            }
            let (charte, proprietaire, id) = (p.read_u64(), p.read_u64(), p.read_u32());
            let n = p.read_u8() as usize;
            let mut signataires = Vec::new();
            for _ in 0..n {
                if !p.has_remaining(12) {
                    break;
                }
                signataires.push(p.read_u64());
                p.read_u32();
            }
            Some(EvenementGuilde::SignaturesCharte { charte, proprietaire, id, signataires })
        }
        opcodes::SMSG_PETITION_SIGN_RESULTS => {
            if !p.has_remaining(20) {
                return None;
            }
            Some(EvenementGuilde::ResultatSignature { charte: p.read_u64(), joueur: p.read_u64(), resultat: p.read_u32() })
        }
        opcodes::SMSG_TURN_IN_PETITION_RESULTS => {
            if !p.has_remaining(4) {
                return None;
            }
            Some(EvenementGuilde::ResultatRemise(p.read_u32()))
        }
        opcodes::SMSG_PETITION_QUERY_RESPONSE => {
            if !p.has_remaining(4 + 8 + 1) {
                return None;
            }
            let (id, proprietaire) = (p.read_u32(), p.read_u64());
            let nom = p.read_string();
            let _corps = p.read_string();
            if !p.has_remaining(8) {
                return None;
            }
            Some(EvenementGuilde::InfosCharte { id, proprietaire, nom, requises: p.read_u32(), maximum: p.read_u32() })
        }
        opcodes::SMSG_GUILD_COMMAND_RESULT => {
            if !p.has_remaining(4) {
                return None;
            }
            let commande = p.read_u32() as i32;
            let nom = p.read_string();
            if !p.has_remaining(4) {
                return None;
            }
            Some(EvenementGuilde::Resultat { commande, nom, resultat: p.read_u32() as i32 })
        }
        opcodes::MSG_GUILD_PERMISSIONS => {
            if !p.has_remaining(4 + 4 + 4 + 1 + ONGLETS_DE_COFFRE * 8) {
                return None;
            }
            let rang = p.read_u32();
            let droits = p.read_u32();
            let retrait_or = p.read_u32();
            let onglets_achetes = p.read_u8();
            let onglets = (0..ONGLETS_DE_COFFRE).map(|_| (p.read_u32(), p.read_u32())).collect();
            Some(EvenementGuilde::Permissions { rang, droits, retrait_or, onglets_achetes, onglets })
        }
        opcodes::MSG_GUILD_BANK_LOG_QUERY => {
            if !p.has_remaining(2) {
                return None;
            }
            let onglet = p.read_u8();
            let n = p.read_u8() as usize;
            let mut lignes = Vec::with_capacity(n.min(25));
            for _ in 0..n {
                if !p.has_remaining(1 + 8 + 4 + 4) {
                    break;
                }
                let genre = p.read_u8();
                let joueur = p.read_u64();
                let mut ligne = LigneDeBanque { genre, joueur, ..Default::default() };
                if ligne_d_or(genre) {
                    ligne.valeur = p.read_u32();
                } else {
                    ligne.valeur = p.read_u32();
                    if !p.has_remaining(4 + 4) {
                        break;
                    }
                    ligne.nombre = p.read_u32();
                    if matches!(genre, 3 | 7) {
                        if !p.has_remaining(1 + 4) {
                            break;
                        }
                        ligne.onglet_cible = p.read_u8();
                    }
                }
                ligne.depuis_s = p.read_u32();
                lignes.push(ligne);
            }
            Some(EvenementGuilde::JournalDeBanque { onglet, lignes })
        }
        opcodes::MSG_GUILD_EVENT_LOG_QUERY => {
            if !p.has_remaining(1) {
                return None;
            }
            let n = p.read_u8() as usize;
            let mut lignes = Vec::with_capacity(n.min(100));
            for _ in 0..n {
                if !p.has_remaining(1 + 8 + 4) {
                    break;
                }
                let genre = p.read_u8();
                let joueur1 = p.read_u64();
                let mut ligne = LigneDEvenement { genre, joueur1, ..Default::default() };
                if !matches!(genre, 2 | 6) {
                    if !p.has_remaining(8 + 4) {
                        break;
                    }
                    ligne.joueur2 = p.read_u64();
                }
                if matches!(genre, 3 | 4) {
                    if !p.has_remaining(1 + 4) {
                        break;
                    }
                    ligne.rang = p.read_u8();
                }
                ligne.depuis_s = p.read_u32();
                lignes.push(ligne);
            }
            Some(EvenementGuilde::JournalDEvenements(lignes))
        }
        _ => None,
    }
}

/// Texte d'un refus du serveur (`GuildCommandError`), tel que le client d'origine l'affiche.
pub fn texte_du_resultat(nom: &str, resultat: i32) -> Option<String> {
    Some(match resultat {
        0 => return None,
        2 => "Vous etes deja dans une guilde.".to_string(),
        3 => format!("{nom} est deja dans une guilde."),
        4 => "Vous avez deja ete invite dans une guilde.".to_string(),
        5 => format!("{nom} a deja ete invite dans une guilde."),
        6 => "Nom de guilde invalide.".to_string(),
        7 => format!("Le nom de guilde {nom} existe deja."),
        8 => "Vous n'avez pas les droits pour faire cela.".to_string(),
        9 => "Vous n'etes pas dans une guilde.".to_string(),
        10 => format!("{nom} n'est pas dans votre guilde."),
        11 => format!("Joueur {nom} introuvable."),
        12 => format!("{nom} n'est pas de votre faction."),
        13 => format!("Le rang de {nom} est trop eleve."),
        14 => format!("Le rang de {nom} est trop bas."),
        17 => "Les rangs sont verrouilles.".to_string(),
        18 => "Ce rang est encore utilise.".to_string(),
        19 => format!("{nom} vous ignore."),
        // 20 force seulement une relecture du roster.
        20 => return None,
        _ => format!("Commande de guilde refusee (code {resultat})."),
    })
}

/// Texte du resultat d'une signature de charte.
pub fn texte_de_la_signature(resultat: u32) -> &'static str {
    match resultat {
        0 => "Charte signee.",
        1 => "Vous avez deja signe cette charte.",
        2 => "Ce joueur est deja dans une guilde.",
        3 => "Vous ne pouvez pas signer votre propre charte.",
        4 => "Ce joueur n'est pas de votre royaume.",
        _ => "Signature de la charte refusee.",
    }
}

/// Texte du resultat de la remise d'une charte ; `None` quand la guilde est creee (le serveur le dit par ailleurs).
pub fn texte_de_la_remise(resultat: u32) -> Option<&'static str> {
    match resultat {
        0 => None,
        2 => Some("Vous etes deja dans une guilde."),
        4 => Some("Il manque des signatures sur la charte."),
        _ => Some("Remise de la charte refusee."),
    }
}

/// Texte d'un evenement de guilde, ou `None` s'il ne s'affiche pas.
pub fn texte_de_l_evenement(genre: u8, params: &[String]) -> Option<String> {
    let p = |i: usize| params.get(i).map_or("", String::as_str);
    Some(match genre {
        0 => format!("{} a promu {} au rang {}.", p(0), p(1), p(2)),
        1 => format!("{} a retrograde {} au rang {}.", p(0), p(1), p(2)),
        2 => format!("Message du jour de la guilde : {}", p(0)),
        3 => format!("{} a rejoint la guilde.", p(0)),
        4 => format!("{} a quitte la guilde.", p(0)),
        5 => format!("{} a ete expulse de la guilde par {}.", p(0), p(1)),
        6 => format!("{} est le maitre de guilde.", p(0)),
        7 => format!("{} a transfere la direction de la guilde a {}.", p(0), p(1)),
        8 => "La guilde a ete dissoute.".to_string(),
        12 => format!("{} s'est connecte.", p(0)),
        13 => format!("{} s'est deconnecte.", p(0)),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tsk996_charte_embleme_tabard_et_texte_de_coffre() {
        let p = construire(&OrdreGuilde::RenommerCharte { charte: 9, nom: "Les Gardiens".into() });
        assert_eq!(parse(opcodes::MSG_PETITION_RENAME, Packet::with_data(p.opcode, p.data)), Some(EvenementGuilde::CharteRenommee { charte: 9, nom: "Les Gardiens".into() }));
        let p = construire(&OrdreGuilde::RefuserCharte(9));
        assert_eq!(parse(opcodes::MSG_PETITION_DECLINE, Packet::with_data(p.opcode, p.data)), Some(EvenementGuilde::CharteRefusee(9)));
        let p = construire(&OrdreGuilde::SauverEmbleme { pnj: 5, style: 1, couleur: 2, bordure: 3, couleur_de_bordure: 4, fond: 5 });
        assert_eq!((p.opcode, p.data.len()), (opcodes::MSG_SAVE_GUILD_EMBLEM, 28));
        assert_eq!(parse(opcodes::MSG_SAVE_GUILD_EMBLEM, Packet::with_data(opcodes::MSG_SAVE_GUILD_EMBLEM, 0u32.to_le_bytes().to_vec())), Some(EvenementGuilde::ResultatDEmbleme(0)));
        let p = construire(&OrdreGuilde::ActiverTabard(5));
        assert_eq!(parse(opcodes::MSG_TABARDVENDOR_ACTIVATE, Packet::with_data(p.opcode, p.data)), Some(EvenementGuilde::TabardActif(5)));
        let p = construire(&OrdreGuilde::TexteDeBanque { onglet: 1, texte: "Potions".into() });
        assert_eq!(p.opcode, opcodes::CMSG_SET_GUILD_BANK_TEXT);
        assert_eq!(parse(opcodes::MSG_QUERY_GUILD_BANK_TEXT, Packet::with_data(opcodes::MSG_QUERY_GUILD_BANK_TEXT, p.data)), Some(EvenementGuilde::TexteDeBanque { onglet: 1, texte: "Potions".into() }));
        assert_eq!(construire(&OrdreGuilde::DemanderTexteDeBanque(2)).data, vec![2]);
    }

    fn rang(p: &mut Packet, droits: u32) {
        p.write_u32(droits);
        p.write_u32(0);
        for _ in 0..ONGLETS_DE_COFFRE {
            p.write_u32(0);
            p.write_u32(0);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn membre(p: &mut Packet, guid: u64, statut: u8, nom: &str, rang: u32, zone: u32, jours: f32, note: &str, officier: &str) {
        p.write_u64(guid);
        p.write_u8(statut);
        p.write_string(nom);
        p.write_u32(rang);
        p.write_u8(80);
        p.write_u8(1);
        p.write_u8(0);
        p.write_u32(zone);
        if statut == 0 {
            p.write_u32(jours.to_bits());
        }
        p.write_string(note);
        p.write_string(officier);
    }

    #[test]
    fn le_roster_se_lit_avec_ses_rangs_et_la_derniere_connexion_des_absents() {
        let mut p = Packet::new(opcodes::SMSG_GUILD_ROSTER);
        p.write_u32(2);
        p.write_string("Bienvenue");
        p.write_string("Infos");
        p.write_u32(2);
        rang(&mut p, 0x1DF1FF);
        rang(&mut p, 0x41);
        membre(&mut p, 5, 1, "Toile", 0, 1519, 0.0, "chef", "secret");
        membre(&mut p, 6, 0, "Lutop", 1, 12, 2.5, "", "");
        let Some(EvenementGuilde::Roster { motd, info, rangs, membres }) = parse(opcodes::SMSG_GUILD_ROSTER, p) else { panic!() };
        assert_eq!((motd.as_str(), info.as_str()), ("Bienvenue", "Infos"));
        assert_eq!(rangs.len(), 2);
        assert_eq!(rangs[0].droits, 0x1DF1FF);
        assert_eq!((membres[0].nom.as_str(), membres[0].zone, membres[0].note_officier.as_str()), ("Toile", 1519, "secret"));
        assert_eq!((membres[1].statut, membres[1].derniere_connexion, membres[1].rang), (0, 2.5, 1));
    }

    #[test]
    fn un_roster_tronque_garde_les_membres_complets() {
        let mut p = Packet::new(opcodes::SMSG_GUILD_ROSTER);
        p.write_u32(3);
        p.write_string("");
        p.write_string("");
        p.write_u32(1);
        rang(&mut p, 0x41);
        membre(&mut p, 5, 1, "Toile", 0, 1519, 0.0, "", "");
        p.write_u64(7);
        p.write_u8(1);
        let Some(EvenementGuilde::Roster { membres, .. }) = parse(opcodes::SMSG_GUILD_ROSTER, p) else { panic!() };
        assert_eq!(membres.len(), 1);
        assert_eq!(parse(opcodes::SMSG_GUILD_ROSTER, Packet::new(opcodes::SMSG_GUILD_ROSTER)), None);
    }

    #[test]
    fn la_requete_donne_le_nom_et_les_rangs_utilises() {
        let mut p = Packet::new(opcodes::SMSG_GUILD_QUERY_RESPONSE);
        p.write_u32(42);
        p.write_string("Les Gardiens");
        for i in 0..10 {
            p.write_string(if i < 3 { ["Maitre", "Officier", "Membre"][i] } else { "" });
        }
        for _ in 0..5 {
            p.write_u32(0);
        }
        p.write_u32(3);
        let Some(EvenementGuilde::Requete { id, nom, rangs }) = parse(opcodes::SMSG_GUILD_QUERY_RESPONSE, p) else { panic!() };
        assert_eq!((id, nom.as_str(), rangs.len()), (42, "Les Gardiens", 3));
        assert_eq!(rangs[1], "Officier");
    }

    #[test]
    fn evenement_invitation_et_resultat() {
        let mut p = Packet::new(opcodes::SMSG_GUILD_EVENT);
        p.write_u8(12);
        p.write_u8(1);
        p.write_string("Toile");
        p.write_u64(5);
        assert_eq!(
            parse(opcodes::SMSG_GUILD_EVENT, p),
            Some(EvenementGuilde::Evenement { genre: 12, params: vec!["Toile".into()], guid: Some(5) })
        );
        let mut q = Packet::new(opcodes::SMSG_GUILD_INVITE);
        q.write_string("Toile");
        q.write_string("Les Gardiens");
        assert_eq!(parse(opcodes::SMSG_GUILD_INVITE, q), Some(EvenementGuilde::Invitation { inviteur: "Toile".into(), guilde: "Les Gardiens".into() }));
        let mut r = Packet::new(opcodes::SMSG_GUILD_COMMAND_RESULT);
        r.write_u32(1);
        r.write_string("Lutop");
        r.write_u32(11);
        assert_eq!(parse(opcodes::SMSG_GUILD_COMMAND_RESULT, r), Some(EvenementGuilde::Resultat { commande: 1, nom: "Lutop".into(), resultat: 11 }));
        assert_eq!(texte_du_resultat("Lutop", 11).as_deref(), Some("Joueur Lutop introuvable."));
        assert_eq!(texte_du_resultat("x", 0), None);
        assert!(texte_de_l_evenement(3, &["Lutop".into()]).unwrap().contains("Lutop"));
    }

    #[test]
    fn la_charte_se_lit_et_s_ecrit_comme_le_serveur() {
        let mut p = Packet::new(opcodes::SMSG_PETITION_SHOWLIST);
        p.write_u64(9);
        p.write_u8(1);
        for v in [1u32, 5863, 16161, 1000, 0, 9] {
            p.write_u32(v);
        }
        assert_eq!(parse(opcodes::SMSG_PETITION_SHOWLIST, p), Some(EvenementGuilde::ListeChartes { pnj: 9, prix: 1000, signatures: 9, entrees: 1 }));
        let mut s = Packet::new(opcodes::SMSG_PETITION_SHOW_SIGNATURES);
        s.write_u64(100);
        s.write_u64(5);
        s.write_u32(42);
        s.write_u8(2);
        for g in [6u64, 7] {
            s.write_u64(g);
            s.write_u32(0);
        }
        assert_eq!(
            parse(opcodes::SMSG_PETITION_SHOW_SIGNATURES, s),
            Some(EvenementGuilde::SignaturesCharte { charte: 100, proprietaire: 5, id: 42, signataires: vec![6, 7] })
        );
        let mut r = Packet::new(opcodes::SMSG_PETITION_SIGN_RESULTS);
        r.write_u64(100);
        r.write_u64(6);
        r.write_u32(1);
        assert_eq!(parse(opcodes::SMSG_PETITION_SIGN_RESULTS, r), Some(EvenementGuilde::ResultatSignature { charte: 100, joueur: 6, resultat: 1 }));
        let mut q = Packet::new(opcodes::SMSG_PETITION_QUERY_RESPONSE);
        q.write_u32(42);
        q.write_u64(5);
        q.write_string("Les Gardiens");
        q.write_string("");
        q.write_u32(9);
        q.write_u32(9);
        assert_eq!(
            parse(opcodes::SMSG_PETITION_QUERY_RESPONSE, q),
            Some(EvenementGuilde::InfosCharte { id: 42, proprietaire: 5, nom: "Les Gardiens".into(), requises: 9, maximum: 9 })
        );
        assert_eq!(parse(opcodes::SMSG_TURN_IN_PETITION_RESULTS, Packet::new(opcodes::SMSG_TURN_IN_PETITION_RESULTS)), None);
        assert_eq!(texte_de_la_remise(4), Some("Il manque des signatures sur la charte."));
        // L'achat : npc, deux zeros, nom, chaine vide, 7 u32, u16, 3 u32, 10 chaines, indice, zero.
        let achat = construire(&OrdreGuilde::AcheterCharte { pnj: 9, nom: "Les Gardiens".into() });
        assert_eq!(achat.opcode, opcodes::CMSG_PETITION_BUY);
        assert_eq!(achat.data.len(), 8 + 4 + 8 + 13 + 1 + 28 + 2 + 12 + 10 + 4 + 4);
        let signer = construire(&OrdreGuilde::SignerCharte(100));
        assert_eq!(signer.data.len(), 9, "GUID puis un octet");
        assert_eq!(construire(&OrdreGuilde::ProposerCharte { charte: 100, cible: 6 }).data.len(), 20);
    }

    #[test]
    fn les_ordres_partent_comme_le_client_d_origine() {
        assert!(construire(&OrdreGuilde::Roster).data.is_empty());
        assert_eq!(construire(&OrdreGuilde::Inviter("Lutop".into())).data, b"Lutop\0");
        let p = construire(&OrdreGuilde::NotePublique { nom: "Lutop".into(), note: "tank".into() });
        assert_eq!((p.opcode, p.data.as_slice()), (opcodes::CMSG_GUILD_SET_PUBLIC_NOTE, &b"Lutop\0tank\0"[..]));
        assert_eq!(construire(&OrdreGuilde::Requete(42)).data, 42u32.to_le_bytes());
    }

    #[test]
    fn l_info_les_droits_et_les_journaux_se_lisent_comme_azerothcore() {
        // SMSG_GUILD_INFO : nom puis jour, mois, annee, membres, comptes.
        let mut p = Packet::new(opcodes::SMSG_GUILD_INFO);
        p.write_string("Quest3D");
        for v in [21u32, 10, 2026, 4, 3] {
            p.write_u32(v);
        }
        assert_eq!(parse(opcodes::SMSG_GUILD_INFO, p), Some(EvenementGuilde::Info { nom: "Quest3D".into(), jour: 21, mois: 10, annee: 2026, membres: 4, comptes: 3 }));
        // MSG_GUILD_PERMISSIONS.
        let mut p = Packet::new(opcodes::MSG_GUILD_PERMISSIONS);
        p.write_u32(3);
        p.write_u32(0xFF);
        p.write_u32(5000);
        p.write_u8(2);
        for i in 0..6u32 {
            p.write_u32(i);
            p.write_u32(i * 10);
        }
        match parse(opcodes::MSG_GUILD_PERMISSIONS, p) {
            Some(EvenementGuilde::Permissions { rang: 3, droits: 0xFF, retrait_or: 5000, onglets_achetes: 2, onglets }) => assert_eq!(onglets[5], (5, 50)),
            autre => panic!("{autre:?}"),
        }
        // Journal du coffre : un depot d'or, un retrait d'objet, un deplacement.
        let mut p = Packet::new(opcodes::MSG_GUILD_BANK_LOG_QUERY);
        p.write_u8(6);
        p.write_u8(3);
        p.write_u8(4);
        p.write_u64(7);
        p.write_u32(12_345);
        p.write_u32(60);
        p.write_u8(2);
        p.write_u64(8);
        p.write_u32(2589);
        p.write_u32(5);
        p.write_u32(120);
        p.write_u8(3);
        p.write_u64(8);
        p.write_u32(2589);
        p.write_u32(1);
        p.write_u8(1);
        p.write_u32(180);
        match parse(opcodes::MSG_GUILD_BANK_LOG_QUERY, p) {
            Some(EvenementGuilde::JournalDeBanque { onglet: 6, lignes }) => {
                assert_eq!(lignes.len(), 3);
                assert_eq!(lignes[0], LigneDeBanque { genre: 4, joueur: 7, valeur: 12_345, nombre: 0, onglet_cible: 0, depuis_s: 60 });
                assert_eq!(lignes[1], LigneDeBanque { genre: 2, joueur: 8, valeur: 2589, nombre: 5, onglet_cible: 0, depuis_s: 120 });
                assert_eq!(lignes[2].onglet_cible, 1);
            }
            autre => panic!("{autre:?}"),
        }
        // Journal des evenements : invitation (deux joueurs), arrivee (un), promotion (deux et un rang).
        let mut p = Packet::new(opcodes::MSG_GUILD_EVENT_LOG_QUERY);
        p.write_u8(3);
        p.write_u8(1);
        p.write_u64(1);
        p.write_u64(2);
        p.write_u32(10);
        p.write_u8(2);
        p.write_u64(2);
        p.write_u32(20);
        p.write_u8(3);
        p.write_u64(1);
        p.write_u64(2);
        p.write_u8(1);
        p.write_u32(30);
        match parse(opcodes::MSG_GUILD_EVENT_LOG_QUERY, p) {
            Some(EvenementGuilde::JournalDEvenements(l)) => {
                assert_eq!(l.len(), 3);
                assert_eq!(l[0], LigneDEvenement { genre: 1, joueur1: 1, joueur2: 2, rang: 0, depuis_s: 10 });
                assert_eq!(l[1], LigneDEvenement { genre: 2, joueur1: 2, joueur2: 0, rang: 0, depuis_s: 20 });
                assert_eq!(l[2], LigneDEvenement { genre: 3, joueur1: 1, joueur2: 2, rang: 1, depuis_s: 30 });
            }
            autre => panic!("{autre:?}"),
        }
        // Les ordres : rang (id, droits, nom, or, 6 x 2 u32), ajout, suppression, journaux.
        let p = construire(&OrdreGuilde::DefinirRang { id: 1, droits: 0xFF, nom: "Officier".into(), retrait_or: 100, onglets: vec![(1, 2)] });
        assert_eq!((p.opcode, p.data.len()), (opcodes::CMSG_GUILD_RANK, 4 + 4 + 9 + 4 + 48));
        assert_eq!(construire(&OrdreGuilde::AjouterRang("Recrue".into())).data, b"Recrue\0");
        assert!(construire(&OrdreGuilde::SupprimerRang).data.is_empty());
        assert_eq!(construire(&OrdreGuilde::JournalDeBanque(6)).data, [6]);
        assert_eq!(construire(&OrdreGuilde::JournalDEvenements).opcode, opcodes::MSG_GUILD_EVENT_LOG_QUERY);
        assert_eq!(construire(&OrdreGuilde::Permissions).opcode, opcodes::MSG_GUILD_PERMISSIONS);
    }
}
