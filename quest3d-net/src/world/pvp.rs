//! TSK-656 -- Paquets et structures du système JcJ, Champs de bataille et Arènes (WotLK 3.3.5a).

use crate::packet::Packet;
use crate::world::opcodes::*;

/// Statut d'un slot de file d'attente de champ de bataille (SMSG_BATTLEFIELD_STATUS).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BattlefieldStatus {
    None { queue_slot: u32 },
    WaitQueue {
        queue_slot: u32,
        arena_type: u8,
        bg_type_id: u32,
        min_level: u8,
        max_level: u8,
        instance_id: u32,
        is_rated: bool,
        avg_wait_time_ms: u32,
        time_in_queue_ms: u32,
    },
    WaitJoin {
        queue_slot: u32,
        arena_type: u8,
        bg_type_id: u32,
        min_level: u8,
        max_level: u8,
        instance_id: u32,
        is_rated: bool,
        map_id: u32,
        time_to_remove_ms: u32,
    },
    InProgress {
        queue_slot: u32,
        arena_type: u8,
        bg_type_id: u32,
        min_level: u8,
        max_level: u8,
        instance_id: u32,
        is_rated: bool,
        map_id: u32,
        auto_leave_time_ms: u32,
        time_from_start_ms: u32,
        arena_faction: u8,
    },
}

/// Décode un paquet SMSG_BATTLEFIELD_STATUS (0x2D4).
pub fn parse_battlefield_status(mut packet: Packet) -> Option<BattlefieldStatus> {
    if !packet.has_remaining(4) {
        return None;
    }
    let queue_slot = packet.read_u32();

    // Cas où le slot est vide (4 octets slot + 8 octets zéros)
    if packet.data.len() <= 12 {
        return Some(BattlefieldStatus::None { queue_slot });
    }

    if !packet.has_remaining(1 + 1 + 4 + 2 + 1 + 1 + 4 + 1 + 4) {
        return None;
    }

    let arena_type = packet.read_u8();
    let _is_arena_flag = packet.read_u8();
    let bg_type_id = packet.read_u32();
    let _unk_const = packet.read_u16();
    let min_level = packet.read_u8();
    let max_level = packet.read_u8();
    let instance_id = packet.read_u32();
    let is_rated = packet.read_u8() != 0;
    let status_id = packet.read_u32();

    match status_id {
        0 => Some(BattlefieldStatus::None { queue_slot }),
        1 => {
            // STATUS_WAIT_QUEUE
            if !packet.has_remaining(4 + 4) {
                return None;
            }
            let avg_wait_time_ms = packet.read_u32();
            let time_in_queue_ms = packet.read_u32();
            Some(BattlefieldStatus::WaitQueue {
                queue_slot,
                arena_type,
                bg_type_id,
                min_level,
                max_level,
                instance_id,
                is_rated,
                avg_wait_time_ms,
                time_in_queue_ms,
            })
        }
        2 => {
            // STATUS_WAIT_JOIN
            if !packet.has_remaining(4 + 8 + 4) {
                return None;
            }
            let map_id = packet.read_u32();
            let _unk = packet.read_u64();
            let time_to_remove_ms = packet.read_u32();
            Some(BattlefieldStatus::WaitJoin {
                queue_slot,
                arena_type,
                bg_type_id,
                min_level,
                max_level,
                instance_id,
                is_rated,
                map_id,
                time_to_remove_ms,
            })
        }
        3 => {
            // STATUS_IN_PROGRESS
            if !packet.has_remaining(4 + 8 + 4 + 4 + 1) {
                return None;
            }
            let map_id = packet.read_u32();
            let _unk = packet.read_u64();
            let auto_leave_time_ms = packet.read_u32();
            let time_from_start_ms = packet.read_u32();
            let arena_faction = packet.read_u8();
            Some(BattlefieldStatus::InProgress {
                queue_slot,
                arena_type,
                bg_type_id,
                min_level,
                max_level,
                instance_id,
                is_rated,
                map_id,
                auto_leave_time_ms,
                time_from_start_ms,
                arena_faction,
            })
        }
        _ => None,
    }
}

/// Construit CMSG_BATTLEMASTER_JOIN (0x2EE).
pub fn build_battlemaster_join(
    guid: u64,
    bg_type_id: u32,
    instance_id: u32,
    join_as_group: bool,
) -> Packet {
    let mut packet = Packet::new(CMSG_BATTLEMASTER_JOIN);
    packet.write_u64(guid);
    packet.write_u32(bg_type_id);
    packet.write_u32(instance_id);
    packet.write_u8(if join_as_group { 1 } else { 0 });
    packet
}

/// TSK-996 -- `CMSG_BATTLEMASTER_HELLO` (0x2D7) : le maitre de guerre salue, la liste suit.
pub fn build_battlemaster_hello(guid: u64) -> Packet {
    let mut packet = Packet::new(CMSG_BATTLEMASTER_HELLO);
    packet.write_u64(guid);
    packet
}

/// TSK-996 -- `CMSG_BATTLEFIELD_LIST` (0x23C) : type de champ, d'ou (0 maitre de guerre, 1 interface), experience.
pub fn build_battlefield_list(bg_type_id: u32, depuis_l_interface: bool, avec_experience: bool) -> Packet {
    let mut packet = Packet::new(CMSG_BATTLEFIELD_LIST);
    packet.write_u32(bg_type_id);
    packet.write_u8(depuis_l_interface as u8);
    packet.write_u8(avec_experience as u8);
    packet
}

/// TSK-996 -- `SMSG_BATTLEFIELD_LIST` sans instance (serveur local et tests).
pub fn build_battlefield_list_response(maitre: u64, bg_type_id: u32, instances: &[u32]) -> Packet {
    let mut p = Packet::new(SMSG_BATTLEFIELD_LIST);
    p.write_u64(maitre);
    p.write_u8(0);
    p.write_u32(bg_type_id);
    p.write_u8(0);
    p.write_u8(0);
    p.write_u8(0);
    p.write_u32(0);
    p.write_u32(0);
    p.write_u32(0);
    p.write_u8(0);
    p.write_u32(instances.len() as u32);
    for i in instances {
        p.write_u32(*i);
    }
    p
}

/// Construit CMSG_BATTLEFIELD_PORT (0x2D5).
pub fn build_battlefield_port(arena_type: u8, bg_type_id: u32, action: u8) -> Packet {
    let mut packet = Packet::new(CMSG_BATTLEFIELD_PORT);
    packet.write_u8(arena_type);
    packet.write_u8(0); // unk2
    packet.write_u32(bg_type_id);
    packet.write_u16(0x1F90);
    packet.write_u8(action);
    packet
}

/// Construit CMSG_BATTLEFIELD_STATUS (0x2D3).
pub fn build_battlefield_status_query() -> Packet {
    Packet::new(CMSG_BATTLEFIELD_STATUS)
}

// ---------------------------------------------------------------------------------------------
// TSK-940 -- etats du monde, scores, positions, liste des champs, cimetieres.

/// Une ligne du tableau des scores (`MSG_PVP_LOG_DATA`, `BattlegroundScore::AppendToPacket`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScoreJoueur {
    pub guid: u64,
    pub coups_fatals: u32,
    /// Champ de bataille seulement (en arene : `equipe`).
    pub kills_honorables: u32,
    pub morts: u32,
    pub honneur_bonus: u32,
    /// Arene seulement : 0 ou 1.
    pub equipe: Option<u32>,
    pub degats: u32,
    pub soins: u32,
    /// Objectifs propres au champ (drapeaux pris / rendus, bases prises / defendues...).
    pub objectifs: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EvenementPvp {
    /// `SMSG_INIT_WORLD_STATES` : carte, zone, zone fine, puis les etats (identifiant, valeur).
    EtatsDuMonde { carte: u32, zone: u32, zone_fine: u32, etats: Vec<(u32, u32)> },
    /// `SMSG_UPDATE_WORLD_STATE` : un etat change.
    EtatDuMonde { id: u32, valeur: u32 },
    /// `SMSG_WORLD_STATE_UI_TIMER_UPDATE` : l'heure du serveur (s depuis l'epoque) pour les minuteurs.
    MinuteurUi { heure: u32 },
    /// `MSG_PVP_LOG_DATA` : le tableau des scores.
    Scores { arene: bool, equipes: Vec<(u32, u32, u32, String)>, termine: Option<u8>, lignes: Vec<ScoreJoueur> },
    /// `MSG_BATTLEGROUND_PLAYER_POSITIONS` : porteurs de drapeau (guid, x, y).
    Positions(Vec<(u64, f32, f32)>),
    /// `SMSG_BATTLEGROUND_PLAYER_JOINED` / `_LEFT`.
    JoueurArrive(u64),
    JoueurParti(u64),
    /// `SMSG_GROUP_JOINED_BATTLEGROUND` : negatif = erreur (`ERR_BATTLEGROUND_JOIN_*`), sinon le type.
    GroupeInscrit(i32),
    /// `SMSG_BATTLEFIELD_LIST` : le maitre de guerre, le type, les instances ouvertes.
    ListeDesChamps { maitre: u64, type_bg: u32, aleatoire: bool, gagne_aujourdhui: bool, instances: Vec<u32> },
    /// `SMSG_BATTLEFIELD_PORT_DENIED`.
    PortRefuse,
    /// `SMSG_AREA_SPIRIT_HEALER_TIME` : le gardien des ames de zone et le delai avant sa resurrection.
    SoigneurDeZone { guid: u64, delai_ms: u32 },
    /// `SMSG_SPIRIT_HEALER_CONFIRM` : le gardien demande confirmation.
    SoigneurConfirme { guid: u64 },
    // TSK-954 : duel.
    /// `SMSG_DUEL_REQUESTED` : le drapeau de duel (arbitre) et celui qui defie.
    DuelDemande { arbitre: u64, adversaire: u64 },
    /// `SMSG_DUEL_OUTOFBOUNDS` / `SMSG_DUEL_INBOUNDS`.
    DuelHorsLimites,
    DuelDansLimites,
    /// `SMSG_DUEL_COMPLETE` : vrai si le duel est alle au bout (faux : interrompu).
    DuelTermine(bool),
    /// `SMSG_DUEL_WINNER` : `fui` vrai si le perdant a fui, puis vainqueur et perdant.
    DuelVainqueur { fui: bool, vainqueur: String, perdant: String },
    /// `SMSG_DUEL_COUNTDOWN` : secondes avant le debut.
    DuelCompteARebours(u32),
    // TSK-954 : equipes d'arene.
    /// `SMSG_ARENA_TEAM_COMMAND_RESULT` : action, equipe, joueur, erreur (`ERR_ARENA_TEAM_*`).
    AreneResultat { action: u32, equipe: String, joueur: String, erreur: u32 },
    /// `SMSG_ARENA_TEAM_QUERY_RESPONSE` : identite et blason d'une equipe.
    AreneEquipe(EquipeDArene),
    /// `SMSG_ARENA_TEAM_ROSTER` : l'effectif d'une equipe.
    AreneEffectif { id: u32, taille: u32, membres: Vec<MembreDArene> },
    /// `SMSG_ARENA_TEAM_STATS` : cote, parties et rang d'une equipe.
    AreneStats { id: u32, cote: u32, semaine_jouees: u32, semaine_gagnees: u32, saison_jouees: u32, saison_gagnees: u32, rang: u32 },
    /// `SMSG_ARENA_TEAM_INVITE` : qui invite, dans quelle equipe.
    AreneInvitation { invitant: String, equipe: String },
    /// `SMSG_ARENA_TEAM_EVENT` : genre (`ERR_ARENA_TEAM_*_SS`), textes, guid eventuel.
    AreneEvenement { genre: u8, textes: Vec<String>, guid: Option<u64> },
    /// `SMSG_ARENA_TEAM_CHANGE_FAILED_QUEUED` : pas de changement d'equipe en file.
    AreneChangementRefuse,
    /// `SMSG_PVP_CREDIT` : honneur gagne (points), victime, rang de la victime.
    CreditPvp { honneur: u32, victime: u64, rang: u32 },
    // TSK-954 : Joug-d'hiver (gestionnaire de champ de bataille de monde).
    /// `SMSG_BATTLEFIELD_MGR_QUEUE_INVITE` : invitation a rejoindre la file (echauffement ou non).
    JougInvitationFile { bataille: u32, echauffement: bool },
    /// `SMSG_BATTLEFIELD_MGR_QUEUE_REQUEST_RESPONSE`.
    JougReponseFile { bataille: u32, zone: u32, accepte: bool, connexion: bool, echauffement: bool },
    /// `SMSG_BATTLEFIELD_MGR_ENTRY_INVITE` : invitation a entrer, delai en secondes.
    JougInvitationEntree { bataille: u32, zone: u32, delai: u32 },
    /// `SMSG_BATTLEFIELD_MGR_ENTERED`.
    JougEntre { bataille: u32, afk: bool },
    /// `SMSG_BATTLEFIELD_MGR_EJECT_PENDING`.
    JougEjectionImminente { bataille: u32, distant: bool },
    /// `SMSG_BATTLEFIELD_MGR_EJECTED` : raison (0 reste, 1 sortie, 2 bas niveau), relocalise.
    JougEjecte { bataille: u32, raison: u8, relocalise: bool },
}

/// TSK-954 : identite d'une equipe d'arene (`SMSG_ARENA_TEAM_QUERY_RESPONSE`). Couleurs en ARGB.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EquipeDArene {
    pub id: u32,
    pub nom: String,
    /// 2, 3 ou 5.
    pub taille: u32,
    pub fond: u32,
    pub embleme_style: u32,
    pub embleme_couleur: u32,
    pub bordure_style: u32,
    pub bordure_couleur: u32,
}

/// TSK-954 : un membre d'une equipe d'arene (`SMSG_ARENA_TEAM_ROSTER`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MembreDArene {
    pub guid: u64,
    pub en_ligne: bool,
    pub nom: String,
    pub capitaine: bool,
    pub niveau: u8,
    pub classe: u8,
    pub semaine_jouees: u32,
    pub semaine_gagnees: u32,
    pub saison_jouees: u32,
    pub saison_gagnees: u32,
    pub cote: u32,
}

/// Ce que le client envoie (`WorldCommand::Pvp`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OrdrePvp {
    /// `MSG_PVP_LOG_DATA` vide : demande le tableau des scores.
    DemanderScores,
    /// `CMSG_WORLD_STATE_UI_TIMER_UPDATE` vide.
    DemanderMinuteurUi,
    /// `CMSG_AREA_SPIRIT_HEALER_QUERY` : le delai du gardien de zone.
    SoigneurDemander(u64),
    /// `CMSG_AREA_SPIRIT_HEALER_QUEUE` : rejoindre la file de resurrection du gardien.
    SoigneurRejoindre(u64),
    // TSK-954 : duel (le guid est celui de l'arbitre, le drapeau).
    AccepterDuel(u64),
    RefuserDuel(u64),
    // TSK-954 : equipes d'arene.
    AreneDemanderEquipe(u32),
    AreneDemanderEffectif(u32),
    AreneInviter { id: u32, nom: String },
    AreneAccepter,
    AreneRefuser,
    AreneQuitter(u32),
    AreneExclure { id: u32, nom: String },
    AreneDissoudre(u32),
    AreneChef { id: u32, nom: String },
    /// `CMSG_BATTLEMASTER_JOIN_ARENA` : le maitre d'arene, l'emplacement (0 : 2c2, 1 : 3c3, 2 : 5c5), en groupe, cotee.
    RejoindreArene { maitre: u64, emplacement: u8, en_groupe: bool, cotee: bool },
    // TSK-954 : Joug-d'hiver.
    JougReponseFile { bataille: u32, accepte: bool },
    JougReponseEntree { bataille: u32, accepte: bool },
    JougDemanderFile(u32),
    JougSortir(u32),
    /// TSK-996 : `CMSG_BATTLEMASTER_HELLO` et `CMSG_BATTLEFIELD_LIST` depuis l'interface.
    SaluerLeMaitreDeGuerre(u64),
    ListeDesChamps(u32),
}

pub fn construire_ordre_pvp(ordre: &OrdrePvp) -> Packet {
    match ordre {
        OrdrePvp::DemanderScores => Packet::new(MSG_PVP_LOG_DATA),
        OrdrePvp::DemanderMinuteurUi => Packet::new(CMSG_WORLD_STATE_UI_TIMER_UPDATE),
        OrdrePvp::SoigneurDemander(guid) => {
            let mut p = Packet::new(CMSG_AREA_SPIRIT_HEALER_QUERY);
            p.write_u64(*guid);
            p
        }
        OrdrePvp::SoigneurRejoindre(guid) => {
            let mut p = Packet::new(CMSG_AREA_SPIRIT_HEALER_QUEUE);
            p.write_u64(*guid);
            p
        }
        OrdrePvp::AccepterDuel(guid) => guid_seul(CMSG_DUEL_ACCEPTED, *guid),
        OrdrePvp::RefuserDuel(guid) => guid_seul(CMSG_DUEL_CANCELLED, *guid),
        OrdrePvp::AreneDemanderEquipe(id) => id_seul(CMSG_ARENA_TEAM_QUERY, *id),
        OrdrePvp::AreneDemanderEffectif(id) => id_seul(CMSG_ARENA_TEAM_ROSTER, *id),
        OrdrePvp::AreneInviter { id, nom } => id_et_nom(CMSG_ARENA_TEAM_INVITE, *id, nom),
        OrdrePvp::AreneAccepter => Packet::new(CMSG_ARENA_TEAM_ACCEPT),
        OrdrePvp::AreneRefuser => Packet::new(CMSG_ARENA_TEAM_DECLINE),
        OrdrePvp::AreneQuitter(id) => id_seul(CMSG_ARENA_TEAM_LEAVE, *id),
        OrdrePvp::AreneExclure { id, nom } => id_et_nom(CMSG_ARENA_TEAM_REMOVE, *id, nom),
        OrdrePvp::AreneDissoudre(id) => id_seul(CMSG_ARENA_TEAM_DISBAND, *id),
        OrdrePvp::AreneChef { id, nom } => id_et_nom(CMSG_ARENA_TEAM_LEADER, *id, nom),
        OrdrePvp::RejoindreArene { maitre, emplacement, en_groupe, cotee } => {
            let mut p = Packet::new(CMSG_BATTLEMASTER_JOIN_ARENA);
            p.write_u64(*maitre);
            p.write_u8(*emplacement);
            p.write_u8(u8::from(*en_groupe));
            p.write_u8(u8::from(*cotee));
            p
        }
        OrdrePvp::JougReponseFile { bataille, accepte } => {
            let mut p = Packet::new(CMSG_BATTLEFIELD_MGR_QUEUE_INVITE_RESPONSE);
            p.write_u32(*bataille);
            p.write_u8(u8::from(*accepte));
            p
        }
        OrdrePvp::JougReponseEntree { bataille, accepte } => {
            let mut p = Packet::new(CMSG_BATTLEFIELD_MGR_ENTRY_INVITE_RESPONSE);
            p.write_u32(*bataille);
            p.write_u8(u8::from(*accepte));
            p
        }
        OrdrePvp::JougDemanderFile(bataille) => id_seul(CMSG_BATTLEFIELD_MGR_QUEUE_REQUEST, *bataille),
        OrdrePvp::JougSortir(bataille) => id_seul(CMSG_BATTLEFIELD_MGR_EXIT_REQUEST, *bataille),
        OrdrePvp::SaluerLeMaitreDeGuerre(guid) => build_battlemaster_hello(*guid),
        OrdrePvp::ListeDesChamps(type_bg) => build_battlefield_list(*type_bg, true, true),
    }
}

fn guid_seul(opcode: u16, guid: u64) -> Packet {
    let mut p = Packet::new(opcode);
    p.write_u64(guid);
    p
}

fn id_seul(opcode: u16, id: u32) -> Packet {
    let mut p = Packet::new(opcode);
    p.write_u32(id);
    p
}

fn id_et_nom(opcode: u16, id: u32, nom: &str) -> Packet {
    let mut p = Packet::new(opcode);
    p.write_u32(id);
    p.write_string(nom);
    p
}

/// Les opcodes que `parse_pvp` comprend.
pub const OPCODES_PVP: [u16; 31] = [
    SMSG_PVP_CREDIT,
    SMSG_DUEL_REQUESTED,
    SMSG_DUEL_OUTOFBOUNDS,
    SMSG_DUEL_INBOUNDS,
    SMSG_DUEL_COMPLETE,
    SMSG_DUEL_WINNER,
    SMSG_DUEL_COUNTDOWN,
    SMSG_ARENA_TEAM_COMMAND_RESULT,
    SMSG_ARENA_TEAM_QUERY_RESPONSE,
    SMSG_ARENA_TEAM_ROSTER,
    SMSG_ARENA_TEAM_STATS,
    SMSG_ARENA_TEAM_INVITE,
    SMSG_ARENA_TEAM_EVENT,
    SMSG_ARENA_TEAM_CHANGE_FAILED_QUEUED,
    SMSG_BATTLEFIELD_MGR_QUEUE_INVITE,
    SMSG_BATTLEFIELD_MGR_QUEUE_REQUEST_RESPONSE,
    SMSG_BATTLEFIELD_MGR_ENTRY_INVITE,
    SMSG_BATTLEFIELD_MGR_ENTERED,
    SMSG_BATTLEFIELD_MGR_EJECT_PENDING,
    SMSG_BATTLEFIELD_MGR_EJECTED,
    SMSG_INIT_WORLD_STATES,
    SMSG_UPDATE_WORLD_STATE,
    SMSG_WORLD_STATE_UI_TIMER_UPDATE,
    MSG_PVP_LOG_DATA,
    MSG_BATTLEGROUND_PLAYER_POSITIONS,
    SMSG_BATTLEGROUND_PLAYER_JOINED,
    SMSG_BATTLEGROUND_PLAYER_LEFT,
    SMSG_GROUP_JOINED_BATTLEGROUND,
    SMSG_BATTLEFIELD_LIST,
    SMSG_BATTLEFIELD_PORT_DENIED,
    SMSG_AREA_SPIRIT_HEALER_TIME,
];

pub fn parse_pvp(opcode: u16, mut p: Packet) -> Option<EvenementPvp> {
    match opcode {
        SMSG_INIT_WORLD_STATES => {
            if !p.has_remaining(14) {
                return None;
            }
            let carte = p.read_u32();
            let zone = p.read_u32();
            let zone_fine = p.read_u32();
            let n = p.read_u16() as usize;
            let mut etats = Vec::with_capacity(n.min(512));
            for _ in 0..n {
                if !p.has_remaining(8) {
                    break;
                }
                etats.push((p.read_u32(), p.read_u32()));
            }
            Some(EvenementPvp::EtatsDuMonde { carte, zone, zone_fine, etats })
        }
        SMSG_UPDATE_WORLD_STATE => {
            if !p.has_remaining(8) {
                return None;
            }
            Some(EvenementPvp::EtatDuMonde { id: p.read_u32(), valeur: p.read_u32() })
        }
        SMSG_WORLD_STATE_UI_TIMER_UPDATE => {
            if !p.has_remaining(4) {
                return None;
            }
            Some(EvenementPvp::MinuteurUi { heure: p.read_u32() })
        }
        MSG_PVP_LOG_DATA => {
            if !p.has_remaining(1) {
                return None;
            }
            let arene = p.read_u8() != 0;
            let mut equipes = Vec::new();
            if arene {
                let mut notes = [(0u32, 0u32, 0u32); 2];
                for note in &mut notes {
                    if !p.has_remaining(12) {
                        return None;
                    }
                    *note = (p.read_u32(), p.read_u32(), p.read_u32());
                }
                for note in notes {
                    let nom = p.read_string();
                    equipes.push((note.0, note.1, note.2, nom));
                }
            }
            if !p.has_remaining(1) {
                return None;
            }
            let termine = if p.read_u8() != 0 {
                if !p.has_remaining(1) {
                    return None;
                }
                Some(p.read_u8())
            } else {
                None
            };
            if !p.has_remaining(4) {
                return None;
            }
            let n = p.read_u32() as usize;
            let mut lignes = Vec::with_capacity(n.min(80));
            for _ in 0..n {
                if !p.has_remaining(12) {
                    break;
                }
                let guid = p.read_u64();
                let coups_fatals = p.read_u32();
                let (kills_honorables, morts, honneur_bonus, equipe) = if arene {
                    if !p.has_remaining(4) {
                        break;
                    }
                    (0, 0, 0, Some(p.read_u32()))
                } else {
                    if !p.has_remaining(12) {
                        break;
                    }
                    (p.read_u32(), p.read_u32(), p.read_u32(), None)
                };
                if !p.has_remaining(12) {
                    break;
                }
                let degats = p.read_u32();
                let soins = p.read_u32();
                let k = p.read_u32() as usize;
                let mut objectifs = Vec::with_capacity(k.min(8));
                for _ in 0..k {
                    if !p.has_remaining(4) {
                        break;
                    }
                    objectifs.push(p.read_u32());
                }
                lignes.push(ScoreJoueur { guid, coups_fatals, kills_honorables, morts, honneur_bonus, equipe, degats, soins, objectifs });
            }
            Some(EvenementPvp::Scores { arene, equipes, termine, lignes })
        }
        MSG_BATTLEGROUND_PLAYER_POSITIONS => {
            if !p.has_remaining(8) {
                return None;
            }
            let _ = p.read_u32();
            let n = p.read_u32() as usize;
            let mut v = Vec::with_capacity(n.min(8));
            for _ in 0..n {
                if !p.has_remaining(16) {
                    break;
                }
                v.push((p.read_u64(), p.read_f32(), p.read_f32()));
            }
            Some(EvenementPvp::Positions(v))
        }
        SMSG_BATTLEGROUND_PLAYER_JOINED => p.has_remaining(8).then(|| EvenementPvp::JoueurArrive(p.read_u64())),
        SMSG_BATTLEGROUND_PLAYER_LEFT => p.has_remaining(8).then(|| EvenementPvp::JoueurParti(p.read_u64())),
        SMSG_GROUP_JOINED_BATTLEGROUND => p.has_remaining(4).then(|| EvenementPvp::GroupeInscrit(p.read_u32() as i32)),
        SMSG_BATTLEFIELD_LIST => {
            // guid, fromWhere, type, u8, u8, hasWin, winHonor, winArena, lossHonor, isRandom [, 4 champs]
            if !p.has_remaining(8 + 1 + 4 + 3 + 12 + 1) {
                return None;
            }
            let maitre = p.read_u64();
            let _ = p.read_u8();
            let type_bg = p.read_u32();
            let _ = p.read_u8();
            let _ = p.read_u8();
            let gagne_aujourdhui = p.read_u8() != 0;
            let _ = (p.read_u32(), p.read_u32(), p.read_u32());
            let aleatoire = p.read_u8() != 0;
            if aleatoire {
                if !p.has_remaining(13) {
                    return None;
                }
                let _ = p.read_u8();
                let _ = (p.read_u32(), p.read_u32(), p.read_u32());
            }
            let mut instances = Vec::new();
            if p.has_remaining(4) {
                if type_bg == 32 {
                    // Arene : deux u32 nuls.
                } else {
                    let n = p.read_u32() as usize;
                    for _ in 0..n {
                        if !p.has_remaining(4) {
                            break;
                        }
                        instances.push(p.read_u32());
                    }
                }
            }
            Some(EvenementPvp::ListeDesChamps { maitre, type_bg, aleatoire, gagne_aujourdhui, instances })
        }
        SMSG_BATTLEFIELD_PORT_DENIED => Some(EvenementPvp::PortRefuse),
        SMSG_AREA_SPIRIT_HEALER_TIME => {
            if !p.has_remaining(12) {
                return None;
            }
            Some(EvenementPvp::SoigneurDeZone { guid: p.read_u64(), delai_ms: p.read_u32() })
        }
        SMSG_SPIRIT_HEALER_CONFIRM => p.has_remaining(8).then(|| EvenementPvp::SoigneurConfirme { guid: p.read_u64() }),
        SMSG_PVP_CREDIT => p.has_remaining(16).then(|| EvenementPvp::CreditPvp { honneur: p.read_u32(), victime: p.read_u64(), rang: p.read_u32() }),
        // TSK-954 : duel (AzerothCore `DuelHandler.cpp`, `Player::DuelComplete`).
        SMSG_DUEL_REQUESTED => p.has_remaining(16).then(|| EvenementPvp::DuelDemande { arbitre: p.read_u64(), adversaire: p.read_u64() }),
        SMSG_DUEL_OUTOFBOUNDS => Some(EvenementPvp::DuelHorsLimites),
        SMSG_DUEL_INBOUNDS => Some(EvenementPvp::DuelDansLimites),
        SMSG_DUEL_COMPLETE => Some(EvenementPvp::DuelTermine(!p.has_remaining(1) || p.read_u8() != 0)),
        SMSG_DUEL_WINNER => {
            if !p.has_remaining(1) {
                return None;
            }
            let fui = p.read_u8() != 0;
            let vainqueur = p.read_string();
            let perdant = p.read_string();
            Some(EvenementPvp::DuelVainqueur { fui, vainqueur, perdant })
        }
        SMSG_DUEL_COUNTDOWN => p.has_remaining(4).then(|| EvenementPvp::DuelCompteARebours(p.read_u32())),
        // TSK-954 : equipes d'arene (`ArenaTeam.cpp`, `ArenaTeamHandler.cpp`).
        SMSG_ARENA_TEAM_COMMAND_RESULT => {
            if !p.has_remaining(4) {
                return None;
            }
            let action = p.read_u32();
            let equipe = p.read_string();
            let joueur = p.read_string();
            let erreur = if p.has_remaining(4) { p.read_u32() } else { 0 };
            Some(EvenementPvp::AreneResultat { action, equipe, joueur, erreur })
        }
        SMSG_ARENA_TEAM_QUERY_RESPONSE => {
            if !p.has_remaining(4) {
                return None;
            }
            let id = p.read_u32();
            let nom = p.read_string();
            if !p.has_remaining(24) {
                return None;
            }
            Some(EvenementPvp::AreneEquipe(EquipeDArene {
                id,
                nom,
                taille: p.read_u32(),
                fond: p.read_u32(),
                embleme_style: p.read_u32(),
                embleme_couleur: p.read_u32(),
                bordure_style: p.read_u32(),
                bordure_couleur: p.read_u32(),
            }))
        }
        SMSG_ARENA_TEAM_ROSTER => {
            if !p.has_remaining(13) {
                return None;
            }
            let id = p.read_u32();
            let etendu = p.read_u8() != 0;
            let n = p.read_u32() as usize;
            let taille = p.read_u32();
            let mut membres = Vec::with_capacity(n.min(10));
            for _ in 0..n {
                if !p.has_remaining(9) {
                    break;
                }
                let guid = p.read_u64();
                let en_ligne = p.read_u8() != 0;
                let nom = p.read_string();
                if !p.has_remaining(26) {
                    break;
                }
                let capitaine = p.read_u32() == 0;
                let niveau = p.read_u8();
                let classe = p.read_u8();
                let m = MembreDArene {
                    guid,
                    en_ligne,
                    nom,
                    capitaine,
                    niveau,
                    classe,
                    semaine_jouees: p.read_u32(),
                    semaine_gagnees: p.read_u32(),
                    saison_jouees: p.read_u32(),
                    saison_gagnees: p.read_u32(),
                    cote: p.read_u32(),
                };
                if etendu && p.has_remaining(8) {
                    p.read_f32();
                    p.read_f32();
                }
                membres.push(m);
            }
            Some(EvenementPvp::AreneEffectif { id, taille, membres })
        }
        SMSG_ARENA_TEAM_STATS => p.has_remaining(28).then(|| EvenementPvp::AreneStats {
            id: p.read_u32(),
            cote: p.read_u32(),
            semaine_jouees: p.read_u32(),
            semaine_gagnees: p.read_u32(),
            saison_jouees: p.read_u32(),
            saison_gagnees: p.read_u32(),
            rang: p.read_u32(),
        }),
        SMSG_ARENA_TEAM_INVITE => {
            let invitant = p.read_string();
            let equipe = p.read_string();
            Some(EvenementPvp::AreneInvitation { invitant, equipe })
        }
        SMSG_ARENA_TEAM_EVENT => {
            if !p.has_remaining(2) {
                return None;
            }
            let genre = p.read_u8();
            let n = p.read_u8() as usize;
            let textes = (0..n.min(3)).map(|_| p.read_string()).collect();
            let guid = p.has_remaining(8).then(|| p.read_u64());
            Some(EvenementPvp::AreneEvenement { genre, textes, guid })
        }
        SMSG_ARENA_TEAM_CHANGE_FAILED_QUEUED => Some(EvenementPvp::AreneChangementRefuse),
        // TSK-954 : Joug-d'hiver (`BattlefieldHandler.cpp`, `Battlefield.cpp`).
        SMSG_BATTLEFIELD_MGR_QUEUE_INVITE => p.has_remaining(5).then(|| EvenementPvp::JougInvitationFile { bataille: p.read_u32(), echauffement: p.read_u8() != 0 }),
        SMSG_BATTLEFIELD_MGR_QUEUE_REQUEST_RESPONSE => p.has_remaining(11).then(|| EvenementPvp::JougReponseFile {
            bataille: p.read_u32(),
            zone: p.read_u32(),
            accepte: p.read_u8() != 0,
            connexion: p.read_u8() != 0,
            echauffement: p.read_u8() != 0,
        }),
        SMSG_BATTLEFIELD_MGR_ENTRY_INVITE => p.has_remaining(12).then(|| EvenementPvp::JougInvitationEntree { bataille: p.read_u32(), zone: p.read_u32(), delai: p.read_u32() }),
        SMSG_BATTLEFIELD_MGR_ENTERED => p.has_remaining(7).then(|| {
            let bataille = p.read_u32();
            p.read_u8();
            p.read_u8();
            EvenementPvp::JougEntre { bataille, afk: p.read_u8() != 0 }
        }),
        SMSG_BATTLEFIELD_MGR_EJECT_PENDING => p.has_remaining(4).then(|| {
            let bataille = p.read_u32();
            EvenementPvp::JougEjectionImminente { bataille, distant: p.has_remaining(1) && p.read_u8() != 0 }
        }),
        SMSG_BATTLEFIELD_MGR_EJECTED => p.has_remaining(7).then(|| {
            let bataille = p.read_u32();
            let raison = p.read_u8();
            p.read_u8();
            EvenementPvp::JougEjecte { bataille, raison, relocalise: p.read_u8() != 0 }
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests_tsk954 {
    use super::*;

    #[test]
    fn duel_demande_et_vainqueur() {
        let mut p = Packet::new(SMSG_DUEL_REQUESTED);
        p.write_u64(0xF110_0000_0000_0001);
        p.write_u64(0x42);
        assert_eq!(parse_pvp(SMSG_DUEL_REQUESTED, p), Some(EvenementPvp::DuelDemande { arbitre: 0xF110_0000_0000_0001, adversaire: 0x42 }));
        let mut p = Packet::new(SMSG_DUEL_WINNER);
        p.write_u8(1);
        p.write_string("Alice");
        p.write_string("Bob");
        assert_eq!(parse_pvp(SMSG_DUEL_WINNER, p), Some(EvenementPvp::DuelVainqueur { fui: true, vainqueur: "Alice".into(), perdant: "Bob".into() }));
        let mut p = Packet::new(SMSG_DUEL_COMPLETE);
        p.write_u8(0);
        assert_eq!(parse_pvp(SMSG_DUEL_COMPLETE, p), Some(EvenementPvp::DuelTermine(false)));
        let ordre = construire_ordre_pvp(&OrdrePvp::AccepterDuel(7));
        assert_eq!((ordre.opcode, ordre.data.len()), (CMSG_DUEL_ACCEPTED, 8));
    }

    #[test]
    fn effectif_d_arene_et_ordres() {
        let mut p = Packet::new(SMSG_ARENA_TEAM_ROSTER);
        p.write_u32(12);
        p.write_u8(0);
        p.write_u32(1);
        p.write_u32(2);
        p.write_u64(0x42);
        p.write_u8(1);
        p.write_string("Alice");
        p.write_u32(0);
        p.write_u8(80);
        p.write_u8(4);
        for v in [10, 6, 30, 20, 1700] {
            p.write_u32(v);
        }
        let Some(EvenementPvp::AreneEffectif { id, taille, membres }) = parse_pvp(SMSG_ARENA_TEAM_ROSTER, p) else { panic!() };
        assert_eq!((id, taille, membres.len()), (12, 2, 1));
        assert_eq!(membres[0], MembreDArene { guid: 0x42, en_ligne: true, nom: "Alice".into(), capitaine: true, niveau: 80, classe: 4, semaine_jouees: 10, semaine_gagnees: 6, saison_jouees: 30, saison_gagnees: 20, cote: 1700 });

        let mut p = Packet::new(SMSG_ARENA_TEAM_EVENT);
        p.write_u8(3);
        p.write_u8(2);
        p.write_string("Alice");
        p.write_string("Les Loups");
        p.write_u64(0x42);
        assert_eq!(parse_pvp(SMSG_ARENA_TEAM_EVENT, p), Some(EvenementPvp::AreneEvenement { genre: 3, textes: vec!["Alice".into(), "Les Loups".into()], guid: Some(0x42) }));

        let o = construire_ordre_pvp(&OrdrePvp::AreneInviter { id: 12, nom: "Bob".into() });
        assert_eq!((o.opcode, o.data.len()), (CMSG_ARENA_TEAM_INVITE, 8));
        let o = construire_ordre_pvp(&OrdrePvp::RejoindreArene { maitre: 1, emplacement: 2, en_groupe: true, cotee: true });
        assert_eq!((o.opcode, &o.data[8..]), (CMSG_BATTLEMASTER_JOIN_ARENA, &[2u8, 1, 1][..]));
    }

    #[test]
    fn joug_d_hiver() {
        let mut p = Packet::new(SMSG_BATTLEFIELD_MGR_QUEUE_REQUEST_RESPONSE);
        p.write_u32(1);
        p.write_u32(4197);
        p.write_u8(1);
        p.write_u8(0);
        p.write_u8(1);
        assert_eq!(parse_pvp(SMSG_BATTLEFIELD_MGR_QUEUE_REQUEST_RESPONSE, p), Some(EvenementPvp::JougReponseFile { bataille: 1, zone: 4197, accepte: true, connexion: false, echauffement: true }));
        let mut p = Packet::new(SMSG_BATTLEFIELD_MGR_EJECTED);
        p.write_u32(1);
        p.write_u8(2);
        p.write_u8(2);
        p.write_u8(0);
        assert_eq!(parse_pvp(SMSG_BATTLEFIELD_MGR_EJECTED, p), Some(EvenementPvp::JougEjecte { bataille: 1, raison: 2, relocalise: false }));
        let o = construire_ordre_pvp(&OrdrePvp::JougReponseEntree { bataille: 1, accepte: true });
        assert_eq!((o.opcode, o.data), (CMSG_BATTLEFIELD_MGR_ENTRY_INVITE_RESPONSE, vec![1, 0, 0, 0, 1]));
    }
}

#[cfg(test)]
mod tests_tsk940 {
    use super::*;

    #[test]
    fn etats_scores_et_liste() {
        let mut p = Packet::new(SMSG_INIT_WORLD_STATES);
        p.write_u32(489);
        p.write_u32(3277);
        p.write_u32(0);
        p.write_u16(2);
        p.write_u32(1581);
        p.write_u32(2);
        p.write_u32(1582);
        p.write_u32(1);
        assert_eq!(
            parse_pvp(SMSG_INIT_WORLD_STATES, p),
            Some(EvenementPvp::EtatsDuMonde { carte: 489, zone: 3277, zone_fine: 0, etats: vec![(1581, 2), (1582, 1)] })
        );
        // Scores d'un champ de bataille termine, une ligne avec deux objectifs.
        let mut p = Packet::new(MSG_PVP_LOG_DATA);
        p.write_u8(0);
        p.write_u8(1);
        p.write_u8(1);
        p.write_u32(1);
        p.write_u64(7);
        for v in [3u32, 10, 2, 150, 20_000, 5_000, 2, 1, 4] {
            p.write_u32(v);
        }
        let Some(EvenementPvp::Scores { arene, termine, lignes, .. }) = parse_pvp(MSG_PVP_LOG_DATA, p) else { panic!() };
        assert!(!arene);
        assert_eq!(termine, Some(1));
        assert_eq!(lignes[0], ScoreJoueur { guid: 7, coups_fatals: 3, kills_honorables: 10, morts: 2, honneur_bonus: 150, equipe: None, degats: 20_000, soins: 5_000, objectifs: vec![1, 4] });
        // Liste du maitre de guerre : type 2 (Goulet), deux instances.
        let mut p = Packet::new(SMSG_BATTLEFIELD_LIST);
        p.write_u64(0xF13);
        p.write_u8(0);
        p.write_u32(2);
        p.write_u8(0);
        p.write_u8(0);
        p.write_u8(1);
        p.write_u32(30);
        p.write_u32(25);
        p.write_u32(15);
        p.write_u8(0);
        p.write_u32(2);
        p.write_u32(11);
        p.write_u32(12);
        let Some(EvenementPvp::ListeDesChamps { type_bg, instances, gagne_aujourdhui, .. }) = parse_pvp(SMSG_BATTLEFIELD_LIST, p) else { panic!() };
        assert_eq!((type_bg, instances, gagne_aujourdhui), (2, vec![11, 12], true));
        assert_eq!(construire_ordre_pvp(&OrdrePvp::DemanderScores).opcode, MSG_PVP_LOG_DATA);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_credit_d_honneur_se_lit() {
        let mut p = Packet::new(SMSG_PVP_CREDIT);
        p.write_u32(124);
        p.write_u64(0x0010_0001);
        p.write_u32(5);
        assert_eq!(parse_pvp(SMSG_PVP_CREDIT, p), Some(EvenementPvp::CreditPvp { honneur: 124, victime: 0x0010_0001, rang: 5 }));
        assert!(OPCODES_PVP.contains(&SMSG_PVP_CREDIT));
    }

    #[test]
    fn test_parse_battlefield_status_none() {
        let mut packet = Packet::new(SMSG_BATTLEFIELD_STATUS);
        packet.write_u32(0); // queue slot 0
        packet.write_u64(0); // empty slot zeros

        let status = parse_battlefield_status(packet).expect("parsing none status");
        assert_eq!(status, BattlefieldStatus::None { queue_slot: 0 });
    }

    #[test]
    fn test_parse_battlefield_status_wait_queue() {
        let mut packet = Packet::new(SMSG_BATTLEFIELD_STATUS);
        packet.write_u32(1); // queue slot 1
        packet.write_u8(0); // arena_type
        packet.write_u8(0); // is_arena
        packet.write_u32(2); // bg_type_id (Warsong Gulch)
        packet.write_u16(0x1F90);
        packet.write_u8(10); // min level
        packet.write_u8(19); // max level
        packet.write_u32(0); // instance id
        packet.write_u8(0); // is_rated
        packet.write_u32(1); // status 1 = WAIT_QUEUE
        packet.write_u32(120_000); // avg wait time 2 min
        packet.write_u32(30_000); // time in queue 30s

        let status = parse_battlefield_status(packet).expect("parsing wait queue");
        match status {
            BattlefieldStatus::WaitQueue {
                queue_slot,
                bg_type_id,
                min_level,
                max_level,
                avg_wait_time_ms,
                time_in_queue_ms,
                ..
            } => {
                assert_eq!(queue_slot, 1);
                assert_eq!(bg_type_id, 2);
                assert_eq!(min_level, 10);
                assert_eq!(max_level, 19);
                assert_eq!(avg_wait_time_ms, 120_000);
                assert_eq!(time_in_queue_ms, 30_000);
            }
            _ => panic!("Statut attendu WaitQueue"),
        }
    }

    #[test]
    fn test_build_battlemaster_join() {
        let packet = build_battlemaster_join(0x1234, 2, 0, false);
        assert_eq!(packet.opcode, CMSG_BATTLEMASTER_JOIN);
        assert_eq!(packet.data.len(), 17);
        assert_eq!(&packet.data[0..8], &0x1234u64.to_le_bytes());
        assert_eq!(&packet.data[8..12], &2u32.to_le_bytes());
        assert_eq!(&packet.data[12..16], &0u32.to_le_bytes());
        assert_eq!(packet.data[16], 0);
    }

    #[test]
    fn test_build_battlefield_port() {
        let packet = build_battlefield_port(0, 2, 1);
        assert_eq!(packet.opcode, CMSG_BATTLEFIELD_PORT);
        assert_eq!(packet.data.len(), 9);
        assert_eq!(packet.data[0], 0);
        assert_eq!(packet.data[1], 0);
        assert_eq!(&packet.data[2..6], &2u32.to_le_bytes());
        assert_eq!(&packet.data[6..8], &0x1F90u16.to_le_bytes());
        assert_eq!(packet.data[8], 1);
    }
}
