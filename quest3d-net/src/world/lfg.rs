//! TSK-646 -- Recherche de donjons (LFD / LFG WotLK 3.3.5a).
//!
//! Formats de paquets client/serveur vérifiés selon AzerothCore / TrinityCore 3.3.5a.

use crate::packet::Packet;
use crate::world::opcodes;

/// Masques de bits pour les rôles LFG (WotLK 3.3.5a).
pub const LFG_ROLE_LEADER: u32 = 0x01;
pub const LFG_ROLE_TANK: u32 = 0x02;
pub const LFG_ROLE_HEALER: u32 = 0x04;
pub const LFG_ROLE_DAMAGE: u32 = 0x08;

/// Convertit 4 booléens (leader, tank, healer, damage) en masque de bits.
pub fn roles_to_mask(leader: bool, tank: bool, healer: bool, damage: bool) -> u32 {
    let mut mask = 0u32;
    if leader {
        mask |= LFG_ROLE_LEADER;
    }
    if tank {
        mask |= LFG_ROLE_TANK;
    }
    if healer {
        mask |= LFG_ROLE_HEALER;
    }
    if damage {
        mask |= LFG_ROLE_DAMAGE;
    }
    mask
}

/// Convertit un masque de bits en 4 booléens (leader, tank, healer, damage).
pub fn mask_to_roles(mask: u32) -> (bool, bool, bool, bool) {
    (
        (mask & LFG_ROLE_LEADER) != 0,
        (mask & LFG_ROLE_TANK) != 0,
        (mask & LFG_ROLE_HEALER) != 0,
        (mask & LFG_ROLE_DAMAGE) != 0,
    )
}

/// Construit `CMSG_LFG_SET_ROLES` (`0x36A`). Le serveur lit un octet
/// (`HandleLfgSetRolesOpcode`).
pub fn build_cmsg_lfg_set_roles(roles_mask: u32) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_LFG_SET_ROLES);
    packet.write_u8(roles_mask as u8);
    packet
}

/// Construit `CMSG_LFG_JOIN` (`0x35C`), dans l'ordre de `LFGJoin::Read`
/// d'AzerothCore : roles, deux drapeaux, nombre d'entrees sur un octet, les
/// entrees, trois besoins precedes de leur nombre, commentaire.
pub fn build_cmsg_lfg_join(roles_mask: u32, dungeons: &[i32], comment: &str) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_LFG_JOIN);
    packet.write_u32(roles_mask);
    packet.write_u8(0); // NoPartialClear
    packet.write_u8(0); // Achievements
    packet.write_u8(dungeons.len() as u8);
    for &dungeon_id in dungeons {
        packet.write_u32(dungeon_id as u32);
    }
    packet.write_u8(3); // nombre de besoins, fixe a 3 par le client
    for _ in 0..3 {
        packet.write_u8(0);
    }
    packet.write_string(comment);
    packet
}

/// Construit `CMSG_LFG_LEAVE` (`0x35D`). AzerothCore ne lit rien du corps.
/// TSK-996 -- `CMSG_SET_LFG_COMMENT` (0x366) : le commentaire de recherche de groupe.
pub fn build_cmsg_lfg_set_comment(comment: &str) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_SET_LFG_COMMENT);
    packet.write_string(comment);
    packet
}

pub fn build_cmsg_lfg_leave(dungeon_id: i32) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_LFG_LEAVE);
    packet.write_u32(dungeon_id as u32);
    packet
}

/// Construit `CMSG_LFG_PROPOSAL_RESULT` (`0x362`).
pub fn build_cmsg_lfg_proposal_response(proposal_id: u32, accept: bool) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_LFG_PROPOSAL_RESULT);
    packet.write_u32(proposal_id);
    packet.write_u8(if accept { 1 } else { 0 });
    packet
}

/// Construit `CMSG_LFG_TELEPORT` (`0x370`).
pub fn build_cmsg_lfg_teleport(teleport_out: bool) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_LFG_TELEPORT);
    packet.write_u8(if teleport_out { 1 } else { 0 });
    packet
}

/// Construit la demande de verrous du joueur (`0x36E`) ou du groupe
/// (`0x371`) ; corps vide. Le serveur repond `SMSG_LFG_PLAYER_INFO` /
/// `SMSG_LFG_PARTY_INFO`.
pub fn build_cmsg_lfd_lock_info_request(groupe: bool) -> Packet {
    Packet::new(if groupe {
        opcodes::CMSG_LFD_PARTY_LOCK_INFO_REQUEST
    } else {
        opcodes::CMSG_LFD_PLAYER_LOCK_INFO_REQUEST
    })
}

/// Recompense d'un donjon aleatoire, telle que le serveur la calcule pour ce
/// personnage.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LfgRecompense {
    pub donjon: u32,
    pub fait_aujourd_hui: bool,
    pub argent: u32,
    pub experience: u32,
    /// (objet, affichage, nombre)
    pub objets: Vec<(u32, u32, u32)>,
}

/// `SMSG_LFG_PLAYER_INFO` : donjons aleatoires ouverts a ce personnage et
/// leurs recompenses, puis les donjons qui lui sont fermes et pourquoi.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LfgInfosJoueur {
    pub aleatoires: Vec<LfgRecompense>,
    /// (donjon, statut de verrou `LFG_LOCKSTATUS_*`)
    pub verrous: Vec<(u32, u32)>,
}

/// Les entrees du serveur portent le type dans l'octet haut (`id | type << 24`).
fn donjon_seul(entree: u32) -> u32 {
    entree & 0x00FF_FFFF
}

/// Lit `SMSG_LFG_PLAYER_INFO`, dans l'ordre de
/// `HandleLfgPlayerLockInfoRequestOpcode` d'AzerothCore. Le bloc des
/// recompenses est parcouru en entier : les verrous sont derriere lui.
pub fn parse_lfg_player_info(mut packet: Packet) -> Option<LfgInfosJoueur> {
    let mut infos = LfgInfosJoueur::default();
    if !packet.has_remaining(1) {
        return None;
    }
    let nombre = packet.read_u8();
    for _ in 0..nombre {
        if !packet.has_remaining(4 + 1 + 16 + 1) {
            return None;
        }
        let mut r = LfgRecompense {
            donjon: donjon_seul(packet.read_u32()),
            fait_aujourd_hui: packet.read_u8() != 0,
            argent: packet.read_u32(),
            experience: packet.read_u32(),
            objets: Vec::new(),
        };
        packet.read_u32(); // parts variables, toujours nulles
        packet.read_u32();
        let objets = packet.read_u8();
        for _ in 0..objets {
            if !packet.has_remaining(12) {
                return None;
            }
            r.objets.push((packet.read_u32(), packet.read_u32(), packet.read_u32()));
        }
        infos.aleatoires.push(r);
    }
    if !packet.has_remaining(4) {
        return None;
    }
    let verrous = packet.read_u32();
    for _ in 0..verrous {
        if !packet.has_remaining(8) {
            return None;
        }
        infos.verrous.push((donjon_seul(packet.read_u32()), packet.read_u32()));
    }
    Some(infos)
}

/// `CMSG_LFG_SET_BOOT_VOTE` : accord (vrai) ou refus du vote d'exclusion.
pub fn build_cmsg_lfg_boot_vote(accord: bool) -> Packet {
    let mut packet = Packet::new(opcodes::CMSG_LFG_SET_BOOT_VOTE);
    packet.write_u8(u8::from(accord));
    packet
}

/// Identifiant de donjon sans l'octet de genre que le serveur place en haut (`GetLFGDungeonEntry`).
pub fn donjon_sans_genre(entree: u32) -> u32 {
    entree & 0x00FF_FFFF
}

/// Un membre dans une proposition de donjon.
#[derive(Debug, Clone, PartialEq)]
pub struct MembreProposition {
    /// Bits de role du serveur : 1 chef, 2 tank, 4 soigneur, 8 degats.
    pub role: u32,
    pub soi: bool,
    pub a_repondu: bool,
    pub a_accepte: bool,
}

/// Un membre dans une verification des roles.
#[derive(Debug, Clone, PartialEq)]
pub struct MembreRoles {
    pub guid: u64,
    pub pret: bool,
    pub roles: u32,
    pub niveau: u8,
}

/// Ce que le serveur dit du cycle de file, de proposition et de vote.
#[derive(Debug, Clone, PartialEq)]
pub enum EvenementLfg {
    /// `SMSG_LFG_UPDATE_PLAYER` / `_PARTY` : genre de mise a jour (`LfgUpdateType`), file ou non, donjons, commentaire.
    MiseAJour { groupe: bool, genre: u8, en_file: bool, donjons: Vec<u32>, commentaire: String },
    /// `SMSG_LFG_QUEUE_STATUS`.
    Statut { donjon: u32, attente_moyenne: i32, attente: i32, tanks: u8, soigneurs: u8, degats: u8, en_file_depuis: u32 },
    /// `SMSG_LFG_PROPOSAL_UPDATE` : `etat` 0 en cours, 1 echec, 2 reussie.
    Proposition { donjon: u32, etat: u8, id: u32, rencontres: u32, silencieuse: bool, membres: Vec<MembreProposition> },
    /// `SMSG_LFG_ROLE_CHECK_UPDATE` : `etat` du serveur (1 par defaut ... 4 erreur), `initiale` pour l'ouverture.
    VerificationRoles { etat: u32, initiale: bool, donjons: Vec<u32>, membres: Vec<MembreRoles> },
    /// `SMSG_LFG_JOIN_RESULT` : refus d'inscription (`resultat`, `etat`).
    ResultatInscription { resultat: u32, etat: u32 },
    /// `SMSG_LFG_BOOT_PROPOSAL_UPDATE`.
    Vote { en_cours: bool, a_vote: bool, accord: bool, victime: u64, votes: u32, pour: u32, reste: u32, requis: u32, raison: String },
    /// `SMSG_LFG_TELEPORT_DENIED`.
    TeleportationRefusee(u32),
    /// `SMSG_LFG_DISABLED`.
    Desactive,
    /// TSK-942 `SMSG_LFG_OFFER_CONTINUE` : proposer de poursuivre ce donjon apres un depart.
    Continuer(u32),
    /// TSK-942 `SMSG_LFG_PLAYER_REWARD` : recompense du donjon aleatoire termine
    /// (`aleatoire` : entree du donjon aleatoire, `donjon` : celui joue, `objets` : (id, affichage, nombre)).
    Recompense { aleatoire: u32, donjon: u32, termine: bool, etrangers: u32, argent: u32, experience: u32, objets: Vec<(u32, u32, u32)> },
    /// TSK-984 suite `SMSG_LFG_UPDATE_LIST` : la liste du navigateur de raids.
    Liste(ListeLfr),
}

/// Un groupe inscrit a la recherche de raid (`SMSG_LFG_UPDATE_LIST`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GroupeLfr {
    pub guid: u64,
    pub commentaire: String,
    /// Tanks, soigneurs, degats cherches.
    pub roles: [u8; 3],
}

/// Un joueur inscrit a la recherche de raid.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct JoueurLfr {
    pub guid: u64,
    pub niveau: u8,
    pub classe: u8,
    pub race: u8,
    pub commentaire: String,
    pub groupe: u64,
    /// Masque `LfgRoles` (2 tank, 4 soigneur, 8 degats ; 1 chef).
    pub roles: u8,
    pub zone: u32,
    pub statut: u8,
}

/// `SMSG_LFG_UPDATE_LIST` : `complete` (mise a jour entiere), guids retires, groupes, joueurs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ListeLfr {
    pub donjon: u32,
    pub complete: bool,
    pub retires: Vec<u64>,
    pub groupes: Vec<GroupeLfr>,
    pub joueurs: Vec<JoueurLfr>,
}

/// Drapeaux des entrees de `SMSG_LFG_UPDATE_LIST` (disposition de mangos ; AzerothCore n'emet
/// qu'une liste vide). Joueur : fiche (0x01), commentaire (0x02), groupe (0x04), roles (0x08),
/// zone (0x10), statut (0x20), lie (0x40, u64). Groupe : commentaire (0x02), roles (0x08, trois octets).
pub const LFR_FICHE: u32 = 0x01;
pub const LFR_COMMENTAIRE: u32 = 0x02;
pub const LFR_GROUPE: u32 = 0x04;
pub const LFR_ROLES: u32 = 0x08;
pub const LFR_ZONE: u32 = 0x10;
pub const LFR_STATUT: u32 = 0x20;
pub const LFR_LIE: u32 = 0x40;
/// Octets de la fiche (niveau, classe, race, trois talents, vingt-quatre statistiques sur 4 octets).
const OCTETS_DE_FICHE: usize = 6 + 20 * 4;

pub fn build_cmsg_lfr_join(donjon: u32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_LFG_LFR_JOIN);
    p.write_u32(donjon);
    p
}

pub fn build_cmsg_lfr_leave(donjon: u32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_LFG_LFR_LEAVE);
    p.write_u32(donjon);
    p
}

/// Lit `SMSG_LFG_UPDATE_LIST` ; `None` si l'en-tete manque, entrees tronquees ignorees.
pub fn parse_update_lfg_list(p: &mut Packet) -> Option<ListeLfr> {
    if !p.has_remaining(5) {
        return None;
    }
    let mut l = ListeLfr { donjon: p.read_u32(), complete: p.read_u8() != 0, ..Default::default() };
    if l.complete {
        if !p.has_remaining(4) {
            return None;
        }
        let n = p.read_u32() as usize;
        for _ in 0..n {
            if !p.has_remaining(8) {
                return Some(l);
            }
            l.retires.push(p.read_u64());
        }
    }
    if !p.has_remaining(8) {
        return Some(l);
    }
    let n_groupes = p.read_u32() as usize;
    let _ = p.read_u32();
    for _ in 0..n_groupes {
        if !p.has_remaining(12) {
            return Some(l);
        }
        let mut g = GroupeLfr { guid: p.read_u64(), ..Default::default() };
        let drapeaux = p.read_u32();
        if drapeaux & LFR_COMMENTAIRE != 0 {
            g.commentaire = p.read_string();
        }
        if drapeaux & LFR_ROLES != 0 {
            if !p.has_remaining(3) {
                return Some(l);
            }
            g.roles = [p.read_u8(), p.read_u8(), p.read_u8()];
        }
        l.groupes.push(g);
    }
    if !p.has_remaining(8) {
        return Some(l);
    }
    let n_joueurs = p.read_u32() as usize;
    let _ = p.read_u32();
    for _ in 0..n_joueurs {
        if !p.has_remaining(12) {
            return Some(l);
        }
        let mut j = JoueurLfr { guid: p.read_u64(), ..Default::default() };
        let drapeaux = p.read_u32();
        if drapeaux & LFR_FICHE != 0 {
            if !p.has_remaining(OCTETS_DE_FICHE) {
                return Some(l);
            }
            j.niveau = p.read_u8();
            j.classe = p.read_u8();
            j.race = p.read_u8();
            for _ in 0..3 {
                let _ = p.read_u8();
            }
            for _ in 0..20 {
                let _ = p.read_u32();
            }
        }
        if drapeaux & LFR_COMMENTAIRE != 0 {
            j.commentaire = p.read_string();
        }
        if drapeaux & LFR_GROUPE != 0 {
            if !p.has_remaining(8) {
                return Some(l);
            }
            j.groupe = p.read_u64();
        }
        if drapeaux & LFR_ROLES != 0 {
            if !p.has_remaining(1) {
                return Some(l);
            }
            j.roles = p.read_u8();
        }
        if drapeaux & LFR_ZONE != 0 {
            if !p.has_remaining(4) {
                return Some(l);
            }
            j.zone = p.read_u32();
        }
        if drapeaux & LFR_STATUT != 0 {
            if !p.has_remaining(1) {
                return Some(l);
            }
            j.statut = p.read_u8();
        }
        if drapeaux & LFR_LIE != 0 {
            if !p.has_remaining(8) {
                return Some(l);
            }
            let _ = p.read_u64();
        }
        l.joueurs.push(j);
    }
    Some(l)
}

/// Ecrit un joueur de `SMSG_LFG_UPDATE_LIST` avec fiche, commentaire, groupe, roles, zone et statut
/// (statistiques a zero) : la forme que le serveur local emet et que le client relit.
pub fn ecrire_joueur_lfr(p: &mut Packet, j: &JoueurLfr) {
    p.write_u64(j.guid);
    p.write_u32(LFR_FICHE | LFR_COMMENTAIRE | LFR_GROUPE | LFR_ROLES | LFR_ZONE | LFR_STATUT);
    p.write_u8(j.niveau);
    p.write_u8(j.classe);
    p.write_u8(j.race);
    for _ in 0..3 {
        p.write_u8(0);
    }
    for _ in 0..20 {
        p.write_u32(0);
    }
    p.write_string(&j.commentaire);
    p.write_u64(j.groupe);
    p.write_u8(j.roles);
    p.write_u32(j.zone);
    p.write_u8(j.statut);
}

/// `SMSG_LFG_UPDATE_LIST` complete : donjon, aucun retire, groupes (commentaire et roles), joueurs.
pub fn build_smsg_lfg_update_list(donjon: u32, groupes: &[GroupeLfr], joueurs: &[JoueurLfr]) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_LFG_UPDATE_LIST);
    p.write_u32(donjon);
    p.write_u8(1);
    p.write_u32(0);
    p.write_u32(groupes.len() as u32);
    p.write_u32(groupes.len() as u32);
    for g in groupes {
        p.write_u64(g.guid);
        p.write_u32(LFR_COMMENTAIRE | LFR_ROLES);
        p.write_string(&g.commentaire);
        for r in g.roles {
            p.write_u8(r);
        }
    }
    p.write_u32(joueurs.len() as u32);
    p.write_u32(joueurs.len() as u32);
    for j in joueurs {
        ecrire_joueur_lfr(&mut p, j);
    }
    p
}

pub fn parse_cycle(opcode: u16, mut p: Packet) -> Option<EvenementLfg> {
    match opcode {
        opcodes::SMSG_LFG_UPDATE_LIST => parse_update_lfg_list(&mut p).map(EvenementLfg::Liste),
        opcodes::SMSG_LFG_OFFER_CONTINUE => {
            if !p.has_remaining(4) {
                return None;
            }
            Some(EvenementLfg::Continuer(p.read_u32()))
        }
        opcodes::SMSG_LFG_PLAYER_REWARD => {
            // AzerothCore `SendLfgPlayerReward` : aleatoire, donjon, termine (u8), etrangers, argent,
            // experience, deux u32 a zero, nombre d'objets puis (id, affichage, nombre).
            if !p.has_remaining(30) {
                return None;
            }
            let aleatoire = p.read_u32();
            let donjon = p.read_u32();
            let termine = p.read_u8() != 0;
            let etrangers = p.read_u32();
            let argent = p.read_u32();
            let experience = p.read_u32();
            let _ = (p.read_u32(), p.read_u32());
            let n = p.read_u8() as usize;
            if !p.has_remaining(n * 12) {
                return None;
            }
            let objets = (0..n).map(|_| (p.read_u32(), p.read_u32(), p.read_u32())).collect();
            Some(EvenementLfg::Recompense { aleatoire, donjon, termine, etrangers, argent, experience, objets })
        }
        opcodes::SMSG_LFG_UPDATE_PLAYER | opcodes::SMSG_LFG_UPDATE_PARTY => {
            let groupe = opcode == opcodes::SMSG_LFG_UPDATE_PARTY;
            if !p.has_remaining(2) {
                return None;
            }
            let genre = p.read_u8();
            let extra = p.read_u8() != 0;
            let (mut en_file, mut donjons, mut commentaire) = (false, Vec::new(), String::new());
            if extra {
                // Joueur : file, 0, 0 ; groupe : inscrit, file, 0, 0, 0, 0, 0.
                let entete = if groupe { 7 } else { 3 };
                if !p.has_remaining(entete + 1) {
                    return None;
                }
                if groupe {
                    let _inscrit = p.read_u8();
                }
                en_file = p.read_u8() != 0;
                for _ in 0..(entete - if groupe { 2 } else { 1 }) {
                    p.read_u8();
                }
                let n = p.read_u8() as usize;
                if !p.has_remaining(n * 4) {
                    return None;
                }
                donjons = (0..n).map(|_| donjon_sans_genre(p.read_u32())).collect();
                commentaire = p.read_string();
            }
            Some(EvenementLfg::MiseAJour { groupe, genre, en_file, donjons, commentaire })
        }
        opcodes::SMSG_LFG_QUEUE_STATUS => {
            if !p.has_remaining(4 + 5 * 4 + 3 + 4) {
                return None;
            }
            let donjon = donjon_sans_genre(p.read_u32());
            let attente_moyenne = p.read_u32() as i32;
            let attente = p.read_u32() as i32;
            let _tank = p.read_u32();
            let _soigneur = p.read_u32();
            let _degats = p.read_u32();
            let (tanks, soigneurs, degats) = (p.read_u8(), p.read_u8(), p.read_u8());
            Some(EvenementLfg::Statut { donjon, attente_moyenne, attente, tanks, soigneurs, degats, en_file_depuis: p.read_u32() })
        }
        opcodes::SMSG_LFG_PROPOSAL_UPDATE => {
            if !p.has_remaining(4 + 1 + 4 + 4 + 1 + 1) {
                return None;
            }
            let donjon = donjon_sans_genre(p.read_u32());
            let etat = p.read_u8();
            let id = p.read_u32();
            let rencontres = p.read_u32();
            let silencieuse = p.read_u8() != 0;
            let n = p.read_u8() as usize;
            if !p.has_remaining(n * 9) {
                return None;
            }
            let membres = (0..n)
                .map(|_| {
                    let role = p.read_u32();
                    let soi = p.read_u8() != 0;
                    let _dans_donjon = p.read_u8();
                    let _meme_groupe = p.read_u8();
                    MembreProposition { role, soi, a_repondu: p.read_u8() != 0, a_accepte: p.read_u8() != 0 }
                })
                .collect();
            Some(EvenementLfg::Proposition { donjon, etat, id, rencontres, silencieuse, membres })
        }
        opcodes::SMSG_LFG_ROLE_CHECK_UPDATE => {
            if !p.has_remaining(4 + 1 + 1) {
                return None;
            }
            let etat = p.read_u32();
            let initiale = p.read_u8() != 0;
            let n = p.read_u8() as usize;
            if !p.has_remaining(n * 4 + 1) {
                return None;
            }
            let donjons = (0..n).map(|_| donjon_sans_genre(p.read_u32())).collect();
            let m = p.read_u8() as usize;
            let mut membres = Vec::new();
            for _ in 0..m {
                if !p.has_remaining(8 + 1 + 4 + 1) {
                    break;
                }
                membres.push(MembreRoles { guid: p.read_u64(), pret: p.read_u8() != 0, roles: p.read_u32(), niveau: p.read_u8() });
            }
            Some(EvenementLfg::VerificationRoles { etat, initiale, donjons, membres })
        }
        opcodes::SMSG_LFG_JOIN_RESULT => {
            if !p.has_remaining(8) {
                return None;
            }
            Some(EvenementLfg::ResultatInscription { resultat: p.read_u32(), etat: p.read_u32() })
        }
        opcodes::SMSG_LFG_BOOT_PROPOSAL_UPDATE => {
            if !p.has_remaining(3 + 8 + 16) {
                return None;
            }
            let (en_cours, a_vote, accord) = (p.read_u8() != 0, p.read_u8() != 0, p.read_u8() != 0);
            let victime = p.read_u64();
            let (votes, pour, reste, requis) = (p.read_u32(), p.read_u32(), p.read_u32(), p.read_u32());
            Some(EvenementLfg::Vote { en_cours, a_vote, accord, victime, votes, pour, reste, requis, raison: p.read_string() })
        }
        opcodes::SMSG_LFG_TELEPORT_DENIED => {
            if !p.has_remaining(4) {
                return None;
            }
            Some(EvenementLfg::TeleportationRefusee(p.read_u32()))
        }
        opcodes::SMSG_LFG_DISABLED => Some(EvenementLfg::Desactive),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_roles_mask_conversion() {
        let mask = roles_to_mask(true, true, false, true);
        assert_eq!(mask, LFG_ROLE_LEADER | LFG_ROLE_TANK | LFG_ROLE_DAMAGE);
        assert_eq!(mask_to_roles(mask), (true, true, false, true));
    }

    #[test]
    fn test_build_cmsg_lfg_packets() {
        let p_roles = build_cmsg_lfg_set_roles(0x02);
        assert_eq!(p_roles.opcode, opcodes::CMSG_LFG_SET_ROLES);

        let p_join = build_cmsg_lfg_join(0x08, &[242, 243], "");
        assert_eq!(p_join.opcode, opcodes::CMSG_LFG_JOIN);

        let p_leave = build_cmsg_lfg_leave(0);
        assert_eq!(p_leave.opcode, opcodes::CMSG_LFG_LEAVE);

        let p_prop = build_cmsg_lfg_proposal_response(1234, true);
        assert_eq!(p_prop.opcode, opcodes::CMSG_LFG_PROPOSAL_RESULT);

        let p_teleport = build_cmsg_lfg_teleport(false);
        assert_eq!(p_teleport.opcode, opcodes::CMSG_LFG_TELEPORT);
    }

    /// TSK-649 : la forme lue par `LFGJoin::Read` d'AzerothCore.
    #[test]
    fn inscription_dans_l_ordre_du_serveur() {
        let p = build_cmsg_lfg_join(0x08, &[261], "");
        let mut attendu = vec![0x08, 0, 0, 0, 0, 0, 1];
        attendu.extend_from_slice(&261u32.to_le_bytes());
        attendu.extend_from_slice(&[3, 0, 0, 0, 0]);
        assert_eq!(p.data, attendu);
        assert_eq!(build_cmsg_lfg_set_roles(0x0A).data, vec![0x0A]);
    }

    /// TSK-654 : un aleatoire avec un objet, puis deux verrous ; le type
    /// porte dans l'octet haut des entrees est retire.
    #[test]
    fn infos_joueur_recompenses_puis_verrous() {
        let mut p = Packet::new(opcodes::SMSG_LFG_PLAYER_INFO);
        p.write_u8(1);
        p.write_u32(258 | (6 << 24));
        p.write_u8(0);
        p.write_u32(1500);
        p.write_u32(4200);
        p.write_u32(0);
        p.write_u32(0);
        p.write_u8(1);
        p.write_u32(29434);
        p.write_u32(12345);
        p.write_u32(2);
        p.write_u32(2);
        p.write_u32(4 | (1 << 24));
        p.write_u32(2);
        p.write_u32(261);
        p.write_u32(1);
        let infos = parse_lfg_player_info(Packet::with_data(p.opcode, p.data)).expect("paquet complet");
        assert_eq!(
            infos.aleatoires,
            vec![LfgRecompense { donjon: 258, fait_aujourd_hui: false, argent: 1500, experience: 4200, objets: vec![(29434, 12345, 2)] }]
        );
        assert_eq!(infos.verrous, vec![(4, 2), (261, 1)]);
    }

    fn paquet(op: u16) -> Packet {
        Packet::new(op)
    }

    #[test]
    fn la_mise_a_jour_du_joueur_donne_la_file_et_les_donjons() {
        let mut p = paquet(opcodes::SMSG_LFG_UPDATE_PLAYER);
        p.write_u8(6); // genre
        p.write_u8(1); // infos
        p.write_u8(1); // file
        p.write_u8(0);
        p.write_u8(0);
        p.write_u8(2);
        p.write_u32(0x0100_0102);
        p.write_u32(0x0100_0103);
        p.write_string("Bonjour");
        assert_eq!(
            parse_cycle(opcodes::SMSG_LFG_UPDATE_PLAYER, p),
            Some(EvenementLfg::MiseAJour { groupe: false, genre: 6, en_file: true, donjons: vec![0x102, 0x103], commentaire: "Bonjour".into() })
        );
        let mut vide = paquet(opcodes::SMSG_LFG_UPDATE_PLAYER);
        vide.write_u8(7);
        vide.write_u8(0);
        let Some(EvenementLfg::MiseAJour { en_file, donjons, .. }) = parse_cycle(opcodes::SMSG_LFG_UPDATE_PLAYER, vide) else { panic!() };
        assert!(!en_file && donjons.is_empty());
    }

    #[test]
    fn la_mise_a_jour_du_groupe_saute_ses_sept_octets_d_entete() {
        let mut p = paquet(opcodes::SMSG_LFG_UPDATE_PARTY);
        p.write_u8(8);
        p.write_u8(1);
        p.write_u8(1); // inscrit
        p.write_u8(1); // file
        for _ in 0..5 {
            p.write_u8(0);
        }
        p.write_u8(1);
        p.write_u32(0x105);
        p.write_string("");
        let Some(EvenementLfg::MiseAJour { groupe, en_file, donjons, .. }) = parse_cycle(opcodes::SMSG_LFG_UPDATE_PARTY, p) else { panic!() };
        assert!(groupe && en_file);
        assert_eq!(donjons, vec![0x105]);
    }

    #[test]
    fn le_statut_de_file_se_lit() {
        let mut p = paquet(opcodes::SMSG_LFG_QUEUE_STATUS);
        for v in [0x0100_0102u32, 300, 120, 100, 200, 300] {
            p.write_u32(v);
        }
        for v in [1u8, 0, 2] {
            p.write_u8(v);
        }
        p.write_u32(45);
        assert_eq!(
            parse_cycle(opcodes::SMSG_LFG_QUEUE_STATUS, p),
            Some(EvenementLfg::Statut { donjon: 0x102, attente_moyenne: 300, attente: 120, tanks: 1, soigneurs: 0, degats: 2, en_file_depuis: 45 })
        );
    }

    #[test]
    fn la_proposition_donne_le_role_et_la_reponse_de_chaque_membre() {
        let mut p = paquet(opcodes::SMSG_LFG_PROPOSAL_UPDATE);
        p.write_u32(0x0100_0102);
        p.write_u8(0);
        p.write_u32(77);
        p.write_u32(0);
        p.write_u8(0);
        p.write_u8(2);
        for (role, soi, repondu, accepte) in [(2u32, 1u8, 1u8, 1u8), (4, 0, 0, 0)] {
            p.write_u32(role);
            p.write_u8(soi);
            p.write_u8(0);
            p.write_u8(0);
            p.write_u8(repondu);
            p.write_u8(accepte);
        }
        let Some(EvenementLfg::Proposition { id, membres, silencieuse, .. }) = parse_cycle(opcodes::SMSG_LFG_PROPOSAL_UPDATE, p) else { panic!() };
        assert_eq!((id, silencieuse, membres.len()), (77, false, 2));
        assert!(membres[0].soi && membres[0].a_accepte && !membres[1].a_repondu);
        // Tronquee : un membre annonce, aucun octet.
        let mut t = paquet(opcodes::SMSG_LFG_PROPOSAL_UPDATE);
        t.write_u32(0);
        t.write_u8(0);
        t.write_u32(0);
        t.write_u32(0);
        t.write_u8(0);
        t.write_u8(3);
        assert_eq!(parse_cycle(opcodes::SMSG_LFG_PROPOSAL_UPDATE, t), None);
    }

    #[test]
    fn la_verification_des_roles_garde_les_membres_lus() {
        let mut p = paquet(opcodes::SMSG_LFG_ROLE_CHECK_UPDATE);
        p.write_u32(1);
        p.write_u8(1);
        p.write_u8(1);
        p.write_u32(0x0100_0102);
        p.write_u8(2);
        for (guid, roles) in [(5u64, 2u32), (6, 0)] {
            p.write_u64(guid);
            p.write_u8(u8::from(roles > 0));
            p.write_u32(roles);
            p.write_u8(80);
        }
        let Some(EvenementLfg::VerificationRoles { initiale, donjons, membres, .. }) = parse_cycle(opcodes::SMSG_LFG_ROLE_CHECK_UPDATE, p) else { panic!() };
        assert!(initiale);
        assert_eq!(donjons, vec![0x102]);
        assert!(membres[0].pret && !membres[1].pret);
    }

    #[test]
    fn le_vote_d_exclusion_porte_decompte_et_raison() {
        let mut p = paquet(opcodes::SMSG_LFG_BOOT_PROPOSAL_UPDATE);
        for v in [1u8, 0, 0] {
            p.write_u8(v);
        }
        p.write_u64(9);
        for v in [2u32, 1, 110, 3] {
            p.write_u32(v);
        }
        p.write_string("AFK");
        assert_eq!(
            parse_cycle(opcodes::SMSG_LFG_BOOT_PROPOSAL_UPDATE, p),
            Some(EvenementLfg::Vote { en_cours: true, a_vote: false, accord: false, victime: 9, votes: 2, pour: 1, reste: 110, requis: 3, raison: "AFK".into() })
        );
        assert_eq!(build_cmsg_lfg_boot_vote(true).data, vec![1]);
    }

    /// TSK-942 : la recompense du donjon aleatoire et l'offre de poursuite.
    #[test]
    fn la_recompense_du_donjon_aleatoire_et_l_offre_de_poursuite() {
        let mut p = paquet(opcodes::SMSG_LFG_PLAYER_REWARD);
        p.write_u32(258);
        p.write_u32(4);
        p.write_u8(1);
        for v in [1u32, 1500, 4200, 0, 0] {
            p.write_u32(v);
        }
        p.write_u8(1);
        for v in [47241u32, 0, 2] {
            p.write_u32(v);
        }
        assert_eq!(
            parse_cycle(opcodes::SMSG_LFG_PLAYER_REWARD, p),
            Some(EvenementLfg::Recompense { aleatoire: 258, donjon: 4, termine: true, etrangers: 1, argent: 1500, experience: 4200, objets: vec![(47241, 0, 2)] })
        );
        let mut p = paquet(opcodes::SMSG_LFG_OFFER_CONTINUE);
        p.write_u32(4);
        assert_eq!(parse_cycle(opcodes::SMSG_LFG_OFFER_CONTINUE, p), Some(EvenementLfg::Continuer(4)));
    }

    /// TSK-984 suite : la liste du navigateur de raids fait l'aller-retour, et refuse l'en-tete tronque.
    #[test]
    fn la_liste_lfr_fait_l_aller_retour() {
        let groupes = vec![GroupeLfr { guid: 0x1F50_0000_0000_0001, commentaire: "besoin tank".into(), roles: [1, 0, 2] }];
        let joueurs = vec![
            JoueurLfr { guid: 7, niveau: 80, classe: 8, race: 11, commentaire: "mage".into(), groupe: 0, roles: 8, zone: 1519, statut: 1 },
            JoueurLfr { guid: 9, niveau: 78, classe: 1, race: 1, commentaire: String::new(), groupe: 0x1F50_0000_0000_0001, roles: 2 | 1, zone: 12, statut: 1 },
        ];
        let p = build_smsg_lfg_update_list(249, &groupes, &joueurs);
        let lu = parse_cycle(opcodes::SMSG_LFG_UPDATE_LIST, Packet::with_data(p.opcode, p.data.clone()));
        assert_eq!(lu, Some(EvenementLfg::Liste(ListeLfr { donjon: 249, complete: true, retires: vec![], groupes, joueurs })));
        assert_eq!(parse_update_lfg_list(&mut Packet::with_data(0, p.data[..4].to_vec())), None);
        let partiel = parse_update_lfg_list(&mut Packet::with_data(0, p.data[..40].to_vec())).unwrap();
        assert_eq!(partiel.donjon, 249);
        assert_eq!(build_cmsg_lfr_join(249).data, 249u32.to_le_bytes());
        assert_eq!(build_cmsg_lfr_leave(249).opcode, opcodes::CMSG_LFG_LFR_LEAVE);
    }
}
