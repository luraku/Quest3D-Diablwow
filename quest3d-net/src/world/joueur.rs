//! TSK-995 -- le joueur lui-meme : etats de mouvement imposes (marche sur l'eau, chute lente, vol
//! stationnaire, gravite, hauteur de collision) et leurs accuses, etats diffuses des autres unites
//! (`MSG_MOVE_*`), mort (lieu de liberation, delai de recuperation, cadavre), exploration, point
//! d'interet de dialogue, monture, peche, secousse de camera, combat annule, vie, reactions forcees,
//! ivresse, talents remis, gain d'experience, niveau offert, taxi, instances, liaison, journaux de
//! sorts restants, projectiles, image miroir, animation forcee.
//!
//! Formats AzerothCore 3.3.5 (`Player::SetWaterWalking` et consorts : GUID packe + compteur ;
//! `HandleMoveFlagChangeOpcode` : GUID packe, compteur, `MovementInfo`, applique ;
//! `Player::SendDeathReleaseLoc`? non, `WorldSession::HandleRepopRequestOpcode` ->
//! `SMSG_DEATH_RELEASE_LOC` : carte, x, y, z ; `Player::SendCorpseReclaimDelay` : ms ;
//! `HandleCorpseQueryOpcode` : trouve, carte, x, y, z, carte du cadavre ; `Player::SendExplorationExperience` :
//! aire, xp ; `WorldSession::SendGossipPoi`? `Player::PlayerTalkClass->SendPointOfInterest` :
//! drapeaux, x, y, icone, donnees, nom ; `SMSG_MOUNTRESULT` : resultat ; `SMSG_CAMERA_SHAKE` :
//! secousse, son ; `SMSG_HEALTH_UPDATE` : GUID packe, vie ; `SMSG_SET_FORCED_REACTIONS` : nombre,
//! (faction, reaction) ; `SMSG_CROSSED_INEBRIATION_THRESHOLD` : GUID, seuil, objet ;
//! `SMSG_MIRRORIMAGE_DATA` : GUID, modele, race, sexe, classe, apparence (5), guilde, 11 objets).

use crate::packet::Packet;
use crate::world::movement::{write_movement_info, MovementInfo};
use crate::world::opcodes;

/// `SMSG_MOUNTRESULT` (`MountResult`).
pub const MONTURE_OK: u32 = 0;
pub const MONTURE_INVALIDE: u32 = 1;
pub const MONTURE_NE_PEUT_PAS: u32 = 2;
pub const MONTURE_PAS_ICI: u32 = 3;
pub const MONTURE_VOUS_ETES_DEJA_MONTE: u32 = 4;
pub const MONTURE_ENTRAINE: u32 = 5;
pub const MONTURE_EN_COMBAT: u32 = 6;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EtatDeMouvement {
    MarcheSurLEau,
    ChuteLente,
    VolStationnaire,
    /// `actif` = gravite coupee.
    SansGravite,
    Racine,
    PeutVoler,
}

impl EtatDeMouvement {
    /// L'accuse que le serveur attend pour un etat impose au joueur (`HandleMoveFlagChangeOpcode`).
    pub fn opcode_d_accuse(self, actif: bool) -> Option<u16> {
        Some(match (self, actif) {
            (EtatDeMouvement::MarcheSurLEau, _) => opcodes::CMSG_MOVE_WATER_WALK_ACK,
            (EtatDeMouvement::ChuteLente, _) => opcodes::CMSG_MOVE_FEATHER_FALL_ACK,
            (EtatDeMouvement::VolStationnaire, _) => opcodes::CMSG_MOVE_HOVER_ACK,
            (EtatDeMouvement::SansGravite, true) => opcodes::CMSG_MOVE_GRAVITY_DISABLE_ACK,
            (EtatDeMouvement::SansGravite, false) => opcodes::CMSG_MOVE_GRAVITY_ENABLE_ACK,
            (EtatDeMouvement::Racine, _) | (EtatDeMouvement::PeutVoler, _) => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImageMiroir {
    pub guid: u64,
    pub modele: u32,
    pub race: u8,
    pub sexe: u8,
    pub classe: u8,
    /// Peau, visage, coiffure, couleur des cheveux, pilosite.
    pub apparence: [u8; 5],
    pub guilde: u32,
    /// Modeles des 11 objets visibles (tete, epaules, corps, torse, taille, jambes, pieds, poignets, mains, dos, tabard).
    pub objets: [u32; 11],
}

#[derive(Debug, Clone, PartialEq)]
pub enum EvenementJoueur {
    /// `SMSG_MOVE_WATER_WALK` / `LAND_WALK` / `FEATHER_FALL` / `NORMAL_FALL` / `SET_HOVER` /
    /// `UNSET_HOVER` / `GRAVITY_DISABLE` / `ENABLE` : un etat impose, a accuser si c'est le joueur.
    EtatImpose { guid: u64, compteur: u32, etat: EtatDeMouvement, actif: bool },
    /// `SMSG_MOVE_SET_COLLISION_HGT` : hauteur de collision imposee, a accuser.
    HauteurDeCollision { guid: u64, compteur: u32, hauteur: f32 },
    /// `MSG_MOVE_WATER_WALK` / `FEATHER_FALL` / `HOVER` / `ROOT` / `UNROOT` / `UPDATE_CAN_FLY` : l'etat d'une autre unite.
    EtatDiffuse { guid: u64, etat: EtatDeMouvement, actif: bool },
    /// `MSG_MOVE_KNOCK_BACK` : une autre unite est projetee.
    ProjectionDiffusee { guid: u64 },
    /// `MSG_MOVE_SET_RUN_MODE` / `SET_WALK_MODE`.
    ModeDeCourse { guid: u64, court: bool },
    /// `MSG_MOVE_START_PITCH_UP` / `DOWN` / `STOP_PITCH` : tangage (-1, 1, 0) en nage ou en vol.
    Tangage { guid: u64, sens: i8 },
    /// `MSG_MOVE_TIME_SKIPPED` : millisecondes sautees par l'horloge de l'unite.
    TempsSaute { guid: u64, ms: u32 },
    /// `SMSG_DEATH_RELEASE_LOC` : cimetiere ou l'esprit est libere.
    LieuDeLiberation { carte: u32, x: f32, y: f32, z: f32 },
    /// `SMSG_CORPSE_RECLAIM_DELAY` : ms avant de pouvoir reprendre son corps.
    DelaiDeRecuperation(u32),
    /// `MSG_CORPSE_QUERY` : ou est le cadavre (`None` : pas de cadavre).
    Cadavre(Option<(u32, f32, f32, f32, u32)>),
    /// `SMSG_FORCED_DEATH_UPDATE`.
    MortForcee,
    /// `SMSG_RESURRECT_FAILED`.
    EchecDeResurrection,
    /// `SMSG_FEIGN_DEATH_RESISTED`.
    FeinteResistee,
    /// `SMSG_EXPLORATION_EXPERIENCE`.
    Exploration { aire: u32, xp: u32 },
    /// `SMSG_GOSSIP_POI`.
    PointDInteret { drapeaux: u32, x: f32, y: f32, icone: u32, donnee: u32, nom: String },
    /// `SMSG_NPC_WONT_TALK` : GUID du PNJ, raison.
    PnjMuet { guid: u64, raison: u8 },
    /// `SMSG_MOUNTRESULT` (`MONTURE_*`).
    ResultatDeMonture(u32),
    /// `SMSG_MOUNTSPECIAL_ANIM` : l'unite cabre sa monture.
    AnimationDeMonture(u64),
    /// `SMSG_DISMOUNT` : descente forcee.
    Descente(u64),
    PoissonPasFerre,
    PoissonEchappe,
    /// `SMSG_CAMERA_SHAKE` : `CameraShakes.dbc` et son.
    SecousseDeCamera { secousse: u32, son: u32 },
    /// `SMSG_CANCEL_COMBAT`.
    CombatAnnule,
    /// `SMSG_HEALTH_UPDATE`.
    VieMiseAJour { guid: u64, vie: u32 },
    /// `SMSG_SET_FORCED_REACTIONS` : `(faction, reaction)`.
    ReactionsForcees(Vec<(u32, u32)>),
    /// `SMSG_CROSSED_INEBRIATION_THRESHOLD`.
    Ivresse { guid: u64, seuil: u32, objet: u32 },
    /// `SMSG_TALENTS_INVOLUNTARILY_RESET` : 1 = familier.
    TalentsRemis(u8),
    /// `SMSG_TOGGLE_XP_GAIN` : gain d'experience actif.
    GainDXp(bool),
    /// `SMSG_PROPOSE_LEVEL_GRANT` : un ami recruteur offre un niveau.
    NiveauOffert(u64),
    /// `SMSG_NEW_TAXI_PATH`.
    NouveauCheminDeTaxi,
    /// TSK-821 : `SMSG_CORPSE_NOT_IN_INSTANCE` (vide) : le fantome entre dans une instance ou son
    /// cadavre n'est pas ; le client 3.3.5 affiche `ERR_CORPSE_IS_NOT_IN_INSTANCE`.
    CadavreHorsDInstance,
    /// `SMSG_UPDATE_INSTANCE_OWNERSHIP` : 1 = le joueur possede l'instance.
    ProprieteDInstance(u32),
    /// `SMSG_UPDATE_LAST_INSTANCE` : carte.
    DerniereInstance(u32),
    /// `SMSG_BINDZONEREPLY`.
    LiaisonDeZone(u32),
    /// `SMSG_PLAYERBOUND` : lieur et aire.
    Lie { guid: u64, aire: u32 },
    /// `SMSG_PLAYERBINDERROR`.
    ErreurDeLiaison(u32),
    /// `SMSG_AURACASTLOG`, `SMSG_SPELL_CHANCE_PROC_LOG`, `SMSG_DAMAGE_CALC_LOG`, `SMSG_RESUME_CAST_BAR`,
    /// `SMSG_NOTIFY_DEST_LOC_SPELL_CAST` : journaux que le serveur n'emet pas en 3.3.5 ; gardes bruts.
    JournalDeSort { opcode: u16, octets: usize },
    /// `SMSG_SET_PROJECTILE_POSITION`.
    Projectile { lanceur: u64, compteur: u8, x: f32, y: f32, z: f32 },
    /// `SMSG_MIRRORIMAGE_DATA`.
    ImageMiroir(ImageMiroir),
    /// `SMSG_FORCE_ANIM` : GUID et nom d'animation.
    AnimationForcee { guid: u64, animation: String },
    /// `SMSG_FORCE_DISPLAY_UPDATE`.
    AffichageForce,
    // TSK-997.
    /// `SMSG_RESET_RANGED_COMBAT_TIMER` : delai (ms) avant le prochain tir automatique.
    MinuteurADistanceRemis(u32),
    /// `SMSG_SEND_UNLEARN_SPELLS` : sorts retires du grimoire.
    SortsDesappris(Vec<u32>),
    /// `SMSG_SPELL_CHANCE_RESIST_PUSHBACK`.
    RepoussementResiste,
}

pub const OPCODES_JOUEUR: &[u16] = &[
    opcodes::SMSG_MOVE_WATER_WALK,
    opcodes::SMSG_MOVE_LAND_WALK,
    opcodes::SMSG_MOVE_FEATHER_FALL,
    opcodes::SMSG_MOVE_NORMAL_FALL,
    opcodes::SMSG_MOVE_SET_HOVER,
    opcodes::SMSG_MOVE_UNSET_HOVER,
    opcodes::SMSG_MOVE_GRAVITY_DISABLE,
    opcodes::SMSG_MOVE_GRAVITY_ENABLE,
    opcodes::SMSG_MOVE_SET_COLLISION_HGT,
    opcodes::MSG_MOVE_ROOT,
    opcodes::MSG_MOVE_UNROOT,
    opcodes::MSG_MOVE_KNOCK_BACK,
    opcodes::MSG_MOVE_HOVER,
    opcodes::MSG_MOVE_FEATHER_FALL,
    opcodes::MSG_MOVE_WATER_WALK,
    opcodes::MSG_MOVE_SET_RUN_MODE,
    opcodes::MSG_MOVE_SET_WALK_MODE,
    opcodes::MSG_MOVE_START_PITCH_UP,
    opcodes::MSG_MOVE_START_PITCH_DOWN,
    opcodes::MSG_MOVE_STOP_PITCH,
    opcodes::MSG_MOVE_TIME_SKIPPED,
    opcodes::MSG_MOVE_UPDATE_CAN_FLY,
    opcodes::SMSG_DEATH_RELEASE_LOC,
    opcodes::SMSG_CORPSE_RECLAIM_DELAY,
    opcodes::MSG_CORPSE_QUERY,
    opcodes::SMSG_FORCED_DEATH_UPDATE,
    opcodes::SMSG_RESURRECT_FAILED,
    opcodes::SMSG_FEIGN_DEATH_RESISTED,
    opcodes::SMSG_EXPLORATION_EXPERIENCE,
    opcodes::SMSG_GOSSIP_POI,
    opcodes::SMSG_NPC_WONT_TALK,
    opcodes::SMSG_MOUNTRESULT,
    opcodes::SMSG_MOUNTSPECIAL_ANIM,
    opcodes::SMSG_DISMOUNT,
    opcodes::SMSG_FISH_NOT_HOOKED,
    opcodes::SMSG_FISH_ESCAPED,
    opcodes::SMSG_CAMERA_SHAKE,
    opcodes::SMSG_CANCEL_COMBAT,
    opcodes::SMSG_HEALTH_UPDATE,
    opcodes::SMSG_SET_FORCED_REACTIONS,
    opcodes::SMSG_CROSSED_INEBRIATION_THRESHOLD,
    opcodes::SMSG_TALENTS_INVOLUNTARILY_RESET,
    opcodes::SMSG_TOGGLE_XP_GAIN,
    opcodes::SMSG_PROPOSE_LEVEL_GRANT,
    opcodes::SMSG_NEW_TAXI_PATH,
    opcodes::SMSG_CORPSE_NOT_IN_INSTANCE,
    opcodes::SMSG_UPDATE_INSTANCE_OWNERSHIP,
    opcodes::SMSG_UPDATE_LAST_INSTANCE,
    opcodes::SMSG_BINDZONEREPLY,
    opcodes::SMSG_PLAYERBOUND,
    opcodes::SMSG_PLAYERBINDERROR,
    opcodes::SMSG_AURACASTLOG,
    opcodes::SMSG_SPELL_CHANCE_PROC_LOG,
    opcodes::SMSG_DAMAGE_CALC_LOG,
    opcodes::SMSG_RESUME_CAST_BAR,
    opcodes::SMSG_NOTIFY_DEST_LOC_SPELL_CAST,
    opcodes::SMSG_SET_PROJECTILE_POSITION,
    opcodes::SMSG_MIRRORIMAGE_DATA,
    opcodes::SMSG_FORCE_ANIM,
    opcodes::SMSG_FORCE_DISPLAY_UPDATE,
    opcodes::SMSG_RESET_RANGED_COMBAT_TIMER,
    opcodes::SMSG_SEND_UNLEARN_SPELLS,
    opcodes::SMSG_SPELL_CHANCE_RESIST_PUSHBACK,
];

fn impose(p: &mut Packet, etat: EtatDeMouvement, actif: bool) -> Option<EvenementJoueur> {
    if !p.has_remaining(2) {
        return None;
    }
    let guid = p.read_packed_guid();
    if !p.has_remaining(4) {
        return None;
    }
    Some(EvenementJoueur::EtatImpose { guid, compteur: p.read_u32(), etat, actif })
}

fn diffuse(p: &mut Packet, etat: EtatDeMouvement, actif: bool) -> Option<EvenementJoueur> {
    if !p.has_remaining(2) {
        return None;
    }
    Some(EvenementJoueur::EtatDiffuse { guid: p.read_packed_guid(), etat, actif })
}

pub fn parse_joueur(opcode: u16, mut p: Packet) -> Option<EvenementJoueur> {
    use EtatDeMouvement as M;
    use EvenementJoueur as E;
    Some(match opcode {
        opcodes::SMSG_MOVE_WATER_WALK => impose(&mut p, M::MarcheSurLEau, true)?,
        opcodes::SMSG_MOVE_LAND_WALK => impose(&mut p, M::MarcheSurLEau, false)?,
        opcodes::SMSG_MOVE_FEATHER_FALL => impose(&mut p, M::ChuteLente, true)?,
        opcodes::SMSG_MOVE_NORMAL_FALL => impose(&mut p, M::ChuteLente, false)?,
        opcodes::SMSG_MOVE_SET_HOVER => impose(&mut p, M::VolStationnaire, true)?,
        opcodes::SMSG_MOVE_UNSET_HOVER => impose(&mut p, M::VolStationnaire, false)?,
        opcodes::SMSG_MOVE_GRAVITY_DISABLE => impose(&mut p, M::SansGravite, true)?,
        opcodes::SMSG_MOVE_GRAVITY_ENABLE => impose(&mut p, M::SansGravite, false)?,
        opcodes::SMSG_MOVE_SET_COLLISION_HGT => {
            if !p.has_remaining(2) {
                return None;
            }
            let guid = p.read_packed_guid();
            if !p.has_remaining(8) {
                return None;
            }
            E::HauteurDeCollision { guid, compteur: p.read_u32(), hauteur: p.read_f32() }
        }
        opcodes::MSG_MOVE_ROOT => diffuse(&mut p, M::Racine, true)?,
        opcodes::MSG_MOVE_UNROOT => diffuse(&mut p, M::Racine, false)?,
        opcodes::MSG_MOVE_HOVER => diffuse(&mut p, M::VolStationnaire, true)?,
        opcodes::MSG_MOVE_FEATHER_FALL => diffuse(&mut p, M::ChuteLente, true)?,
        opcodes::MSG_MOVE_WATER_WALK => diffuse(&mut p, M::MarcheSurLEau, true)?,
        opcodes::MSG_MOVE_UPDATE_CAN_FLY => diffuse(&mut p, M::PeutVoler, true)?,
        opcodes::MSG_MOVE_KNOCK_BACK => {
            if !p.has_remaining(2) {
                return None;
            }
            E::ProjectionDiffusee { guid: p.read_packed_guid() }
        }
        opcodes::MSG_MOVE_SET_RUN_MODE | opcodes::MSG_MOVE_SET_WALK_MODE => {
            if !p.has_remaining(2) {
                return None;
            }
            E::ModeDeCourse { guid: p.read_packed_guid(), court: opcode == opcodes::MSG_MOVE_SET_RUN_MODE }
        }
        opcodes::MSG_MOVE_START_PITCH_UP | opcodes::MSG_MOVE_START_PITCH_DOWN | opcodes::MSG_MOVE_STOP_PITCH => {
            if !p.has_remaining(2) {
                return None;
            }
            let sens = match opcode {
                opcodes::MSG_MOVE_START_PITCH_UP => 1,
                opcodes::MSG_MOVE_START_PITCH_DOWN => -1,
                _ => 0,
            };
            E::Tangage { guid: p.read_packed_guid(), sens }
        }
        opcodes::MSG_MOVE_TIME_SKIPPED => {
            if !p.has_remaining(2) {
                return None;
            }
            let guid = p.read_packed_guid();
            if !p.has_remaining(4) {
                return None;
            }
            E::TempsSaute { guid, ms: p.read_u32() }
        }
        opcodes::SMSG_DEATH_RELEASE_LOC => {
            if !p.has_remaining(16) {
                return None;
            }
            E::LieuDeLiberation { carte: p.read_u32(), x: p.read_f32(), y: p.read_f32(), z: p.read_f32() }
        }
        opcodes::SMSG_CORPSE_RECLAIM_DELAY => {
            if !p.has_remaining(4) {
                return None;
            }
            E::DelaiDeRecuperation(p.read_u32())
        }
        opcodes::MSG_CORPSE_QUERY => {
            if !p.has_remaining(1) {
                return None;
            }
            if p.read_u8() == 0 || !p.has_remaining(20) {
                E::Cadavre(None)
            } else {
                E::Cadavre(Some((p.read_u32(), p.read_f32(), p.read_f32(), p.read_f32(), p.read_u32())))
            }
        }
        opcodes::SMSG_FORCED_DEATH_UPDATE => E::MortForcee,
        opcodes::SMSG_RESURRECT_FAILED => E::EchecDeResurrection,
        opcodes::SMSG_FEIGN_DEATH_RESISTED => E::FeinteResistee,
        opcodes::SMSG_EXPLORATION_EXPERIENCE => {
            if !p.has_remaining(8) {
                return None;
            }
            E::Exploration { aire: p.read_u32(), xp: p.read_u32() }
        }
        opcodes::SMSG_GOSSIP_POI => {
            if !p.has_remaining(4 + 4 + 4 + 4 + 4 + 1) {
                return None;
            }
            E::PointDInteret { drapeaux: p.read_u32(), x: p.read_f32(), y: p.read_f32(), icone: p.read_u32(), donnee: p.read_u32(), nom: p.read_string() }
        }
        opcodes::SMSG_NPC_WONT_TALK => {
            if !p.has_remaining(9) {
                return None;
            }
            E::PnjMuet { guid: p.read_u64(), raison: p.read_u8() }
        }
        opcodes::SMSG_MOUNTRESULT => {
            if !p.has_remaining(4) {
                return None;
            }
            E::ResultatDeMonture(p.read_u32())
        }
        opcodes::SMSG_MOUNTSPECIAL_ANIM => {
            if !p.has_remaining(8) {
                return None;
            }
            E::AnimationDeMonture(p.read_u64())
        }
        opcodes::SMSG_DISMOUNT => {
            if !p.has_remaining(2) {
                return None;
            }
            E::Descente(p.read_packed_guid())
        }
        opcodes::SMSG_FISH_NOT_HOOKED => E::PoissonPasFerre,
        opcodes::SMSG_FISH_ESCAPED => E::PoissonEchappe,
        opcodes::SMSG_CAMERA_SHAKE => {
            if !p.has_remaining(8) {
                return None;
            }
            E::SecousseDeCamera { secousse: p.read_u32(), son: p.read_u32() }
        }
        opcodes::SMSG_CANCEL_COMBAT => E::CombatAnnule,
        opcodes::SMSG_HEALTH_UPDATE => {
            if !p.has_remaining(2) {
                return None;
            }
            let guid = p.read_packed_guid();
            if !p.has_remaining(4) {
                return None;
            }
            E::VieMiseAJour { guid, vie: p.read_u32() }
        }
        opcodes::SMSG_SET_FORCED_REACTIONS => {
            if !p.has_remaining(4) {
                return None;
            }
            let n = p.read_u32() as usize;
            let mut reactions = Vec::with_capacity(n.min(64));
            for _ in 0..n {
                if !p.has_remaining(8) {
                    break;
                }
                reactions.push((p.read_u32(), p.read_u32()));
            }
            E::ReactionsForcees(reactions)
        }
        opcodes::SMSG_CROSSED_INEBRIATION_THRESHOLD => {
            if !p.has_remaining(16) {
                return None;
            }
            E::Ivresse { guid: p.read_u64(), seuil: p.read_u32(), objet: p.read_u32() }
        }
        opcodes::SMSG_TALENTS_INVOLUNTARILY_RESET => E::TalentsRemis(if p.has_remaining(1) { p.read_u8() } else { 0 }),
        opcodes::SMSG_TOGGLE_XP_GAIN => E::GainDXp(!p.has_remaining(1) || p.read_u8() != 0),
        opcodes::SMSG_PROPOSE_LEVEL_GRANT => {
            if !p.has_remaining(2) {
                return None;
            }
            E::NiveauOffert(p.read_packed_guid())
        }
        opcodes::SMSG_NEW_TAXI_PATH => E::NouveauCheminDeTaxi,
        opcodes::SMSG_CORPSE_NOT_IN_INSTANCE => E::CadavreHorsDInstance,
        opcodes::SMSG_UPDATE_INSTANCE_OWNERSHIP => {
            if !p.has_remaining(4) {
                return None;
            }
            E::ProprieteDInstance(p.read_u32())
        }
        opcodes::SMSG_UPDATE_LAST_INSTANCE => {
            if !p.has_remaining(4) {
                return None;
            }
            E::DerniereInstance(p.read_u32())
        }
        opcodes::SMSG_BINDZONEREPLY => {
            if !p.has_remaining(4) {
                return None;
            }
            E::LiaisonDeZone(p.read_u32())
        }
        opcodes::SMSG_PLAYERBOUND => {
            if !p.has_remaining(12) {
                return None;
            }
            E::Lie { guid: p.read_u64(), aire: p.read_u32() }
        }
        opcodes::SMSG_PLAYERBINDERROR => {
            if !p.has_remaining(4) {
                return None;
            }
            E::ErreurDeLiaison(p.read_u32())
        }
        opcodes::SMSG_AURACASTLOG | opcodes::SMSG_SPELL_CHANCE_PROC_LOG | opcodes::SMSG_DAMAGE_CALC_LOG | opcodes::SMSG_RESUME_CAST_BAR | opcodes::SMSG_NOTIFY_DEST_LOC_SPELL_CAST => {
            E::JournalDeSort { opcode, octets: p.data.len() }
        }
        opcodes::SMSG_SET_PROJECTILE_POSITION => {
            if !p.has_remaining(8 + 1 + 12) {
                return None;
            }
            E::Projectile { lanceur: p.read_u64(), compteur: p.read_u8(), x: p.read_f32(), y: p.read_f32(), z: p.read_f32() }
        }
        opcodes::SMSG_MIRRORIMAGE_DATA => {
            if !p.has_remaining(8 + 4 + 3 + 5 + 4 + 44) {
                return None;
            }
            let guid = p.read_u64();
            let modele = p.read_u32();
            let (race, sexe, classe) = (p.read_u8(), p.read_u8(), p.read_u8());
            let mut apparence = [0u8; 5];
            for a in apparence.iter_mut() {
                *a = p.read_u8();
            }
            let guilde = p.read_u32();
            let mut objets = [0u32; 11];
            for o in objets.iter_mut() {
                *o = p.read_u32();
            }
            E::ImageMiroir(ImageMiroir { guid, modele, race, sexe, classe, apparence, guilde, objets })
        }
        opcodes::SMSG_FORCE_ANIM => {
            if !p.has_remaining(9) {
                return None;
            }
            E::AnimationForcee { guid: p.read_u64(), animation: p.read_string() }
        }
        opcodes::SMSG_FORCE_DISPLAY_UPDATE => E::AffichageForce,
        opcodes::SMSG_RESET_RANGED_COMBAT_TIMER => E::MinuteurADistanceRemis(if p.has_remaining(4) { p.read_u32() } else { 0 }),
        opcodes::SMSG_SEND_UNLEARN_SPELLS => {
            if !p.has_remaining(4) {
                return None;
            }
            let n = p.read_u32() as usize;
            let mut sorts = Vec::with_capacity(n.min(64));
            for _ in 0..n {
                if !p.has_remaining(4) {
                    break;
                }
                sorts.push(p.read_u32());
            }
            E::SortsDesappris(sorts)
        }
        opcodes::SMSG_SPELL_CHANCE_RESIST_PUSHBACK => E::RepoussementResiste,
        _ => return None,
    })
}

/// Accuse d'un etat impose (`HandleMoveFlagChangeOpcode` : GUID packe, compteur, mouvement, applique).
pub fn build_accuse_d_etat(ack: u16, guid: u64, compteur: u32, info: MovementInfo, actif: bool) -> Packet {
    let mut p = Packet::new(ack);
    p.write_packed_guid(guid);
    p.write_u32(compteur);
    write_movement_info(&mut p, info);
    p.write_u32(actif as u32);
    p
}

/// `CMSG_MOVE_SET_COLLISION_HGT_ACK` : GUID packe, compteur, mouvement, hauteur.
pub fn build_accuse_de_hauteur(guid: u64, compteur: u32, info: MovementInfo, hauteur: f32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_MOVE_SET_COLLISION_HGT_ACK);
    p.write_packed_guid(guid);
    p.write_u32(compteur);
    write_movement_info(&mut p, info);
    p.write_f32(hauteur);
    p
}

/// `CMSG_GET_MIRRORIMAGE_DATA` : GUID de l'image.
pub fn build_get_mirror_image_data(guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_GET_MIRRORIMAGE_DATA);
    p.write_u64(guid);
    p
}

/// `CMSG_ACCEPT_LEVEL_GRANT` / `CMSG_GRANT_LEVEL` : GUID packe de l'ami.
pub fn build_level_grant(opcode: u16, guid: u64) -> Packet {
    let mut p = Packet::new(opcode);
    p.write_packed_guid(guid);
    p
}

// Constructeurs pour le serveur local et les tests.

pub fn build_etat_impose(opcode: u16, guid: u64, compteur: u32) -> Packet {
    let mut p = Packet::new(opcode);
    p.write_packed_guid(guid);
    p.write_u32(compteur);
    p
}

pub fn build_set_collision_hgt(guid: u64, compteur: u32, hauteur: f32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_MOVE_SET_COLLISION_HGT);
    p.write_packed_guid(guid);
    p.write_u32(compteur);
    p.write_f32(hauteur);
    p
}

pub fn build_death_release_loc(carte: u32, x: f32, y: f32, z: f32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_DEATH_RELEASE_LOC);
    p.write_u32(carte);
    p.write_f32(x);
    p.write_f32(y);
    p.write_f32(z);
    p
}

pub fn build_corpse_reclaim_delay(ms: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_CORPSE_RECLAIM_DELAY);
    p.write_u32(ms);
    p
}

pub fn build_corpse_query_response(cadavre: Option<(u32, f32, f32, f32, u32)>) -> Packet {
    let mut p = Packet::new(opcodes::MSG_CORPSE_QUERY);
    match cadavre {
        None => p.write_u8(0),
        Some((carte, x, y, z, carte_du_cadavre)) => {
            p.write_u8(1);
            p.write_u32(carte);
            p.write_f32(x);
            p.write_f32(y);
            p.write_f32(z);
            p.write_u32(carte_du_cadavre);
        }
    }
    p
}

pub fn build_exploration_experience(aire: u32, xp: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_EXPLORATION_EXPERIENCE);
    p.write_u32(aire);
    p.write_u32(xp);
    p
}

pub fn build_gossip_poi(drapeaux: u32, x: f32, y: f32, icone: u32, donnee: u32, nom: &str) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_GOSSIP_POI);
    p.write_u32(drapeaux);
    p.write_f32(x);
    p.write_f32(y);
    p.write_u32(icone);
    p.write_u32(donnee);
    p.write_string(nom);
    p
}

pub fn build_mount_result(resultat: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_MOUNTRESULT);
    p.write_u32(resultat);
    p
}

pub fn build_mountspecial_anim(guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_MOUNTSPECIAL_ANIM);
    p.write_u64(guid);
    p
}

pub fn build_dismount(guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_DISMOUNT);
    p.write_packed_guid(guid);
    p
}

pub fn build_camera_shake(secousse: u32, son: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_CAMERA_SHAKE);
    p.write_u32(secousse);
    p.write_u32(son);
    p
}

pub fn build_health_update(guid: u64, vie: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_HEALTH_UPDATE);
    p.write_packed_guid(guid);
    p.write_u32(vie);
    p
}

pub fn build_set_forced_reactions(reactions: &[(u32, u32)]) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_SET_FORCED_REACTIONS);
    p.write_u32(reactions.len() as u32);
    for (f, r) in reactions {
        p.write_u32(*f);
        p.write_u32(*r);
    }
    p
}

pub fn build_crossed_inebriation_threshold(guid: u64, seuil: u32, objet: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_CROSSED_INEBRIATION_THRESHOLD);
    p.write_u64(guid);
    p.write_u32(seuil);
    p.write_u32(objet);
    p
}

pub fn build_playerbound(guid: u64, aire: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_PLAYERBOUND);
    p.write_u64(guid);
    p.write_u32(aire);
    p
}

pub fn build_mirror_image_data(image: &ImageMiroir) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_MIRRORIMAGE_DATA);
    p.write_u64(image.guid);
    p.write_u32(image.modele);
    p.write_u8(image.race);
    p.write_u8(image.sexe);
    p.write_u8(image.classe);
    for a in image.apparence {
        p.write_u8(a);
    }
    p.write_u32(image.guilde);
    for o in image.objets {
        p.write_u32(o);
    }
    p
}

/// `CMSG_TOTEM_DESTROYED` : emplacement 0..3.
pub fn build_totem_destroyed(emplacement: u8) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_TOTEM_DESTROYED);
    p.write_u8(emplacement);
    p
}

/// `CMSG_UNLEARN_SPELL` : sort.
pub fn build_unlearn_spell(sort: u32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_UNLEARN_SPELL);
    p.write_u32(sort);
    p
}

/// `CMSG_OPT_OUT_OF_LOOT` : 1 = ne pas recevoir de butin.
pub fn build_opt_out_of_loot(refuse: bool) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_OPT_OUT_OF_LOOT);
    p.write_u32(refuse as u32);
    p
}

pub fn build_reset_ranged_combat_timer(ms: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_RESET_RANGED_COMBAT_TIMER);
    p.write_u32(ms);
    p
}

pub fn build_send_unlearn_spells(sorts: &[u32]) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_SEND_UNLEARN_SPELLS);
    p.write_u32(sorts.len() as u32);
    for s in sorts {
        p.write_u32(*s);
    }
    p
}

pub fn build_force_anim(guid: u64, animation: &str) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_FORCE_ANIM);
    p.write_u64(guid);
    p.write_string(animation);
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relire(p: Packet) -> Option<EvenementJoueur> {
        parse_joueur(p.opcode, p)
    }

    #[test]
    fn tsk995_les_evenements_du_joueur_se_lisent() {
        use EvenementJoueur as E;
        assert_eq!(relire(build_etat_impose(opcodes::SMSG_MOVE_WATER_WALK, 7, 3)), Some(E::EtatImpose { guid: 7, compteur: 3, etat: EtatDeMouvement::MarcheSurLEau, actif: true }));
        assert_eq!(relire(build_etat_impose(opcodes::SMSG_MOVE_GRAVITY_ENABLE, 7, 4)), Some(E::EtatImpose { guid: 7, compteur: 4, etat: EtatDeMouvement::SansGravite, actif: false }));
        assert_eq!(relire(build_set_collision_hgt(7, 5, 2.5)), Some(E::HauteurDeCollision { guid: 7, compteur: 5, hauteur: 2.5 }));
        assert_eq!(EtatDeMouvement::SansGravite.opcode_d_accuse(true), Some(opcodes::CMSG_MOVE_GRAVITY_DISABLE_ACK));
        assert_eq!(EtatDeMouvement::ChuteLente.opcode_d_accuse(false), Some(opcodes::CMSG_MOVE_FEATHER_FALL_ACK));
        let mut r = Packet::new(opcodes::MSG_MOVE_ROOT);
        r.write_packed_guid(9);
        assert_eq!(relire(r), Some(E::EtatDiffuse { guid: 9, etat: EtatDeMouvement::Racine, actif: true }));
        let mut r = Packet::new(opcodes::MSG_MOVE_START_PITCH_DOWN);
        r.write_packed_guid(9);
        assert_eq!(relire(r), Some(E::Tangage { guid: 9, sens: -1 }));
        assert_eq!(relire(build_death_release_loc(0, 1.0, 2.0, 3.0)), Some(E::LieuDeLiberation { carte: 0, x: 1.0, y: 2.0, z: 3.0 }));
        assert_eq!(relire(build_corpse_reclaim_delay(30_000)), Some(E::DelaiDeRecuperation(30_000)));
        assert_eq!(relire(build_corpse_query_response(Some((0, 1.0, 2.0, 3.0, 0)))), Some(E::Cadavre(Some((0, 1.0, 2.0, 3.0, 0)))));
        assert_eq!(relire(build_corpse_query_response(None)), Some(E::Cadavre(None)));
        assert_eq!(relire(build_exploration_experience(12, 45)), Some(E::Exploration { aire: 12, xp: 45 }));
        assert_eq!(relire(build_gossip_poi(99, 10.0, 20.0, 7, 0, "Forgeron")), Some(E::PointDInteret { drapeaux: 99, x: 10.0, y: 20.0, icone: 7, donnee: 0, nom: "Forgeron".into() }));
        assert_eq!(relire(build_mount_result(MONTURE_EN_COMBAT)), Some(E::ResultatDeMonture(6)));
        assert_eq!(relire(build_dismount(9)), Some(E::Descente(9)));
        assert_eq!(relire(build_camera_shake(1, 2)), Some(E::SecousseDeCamera { secousse: 1, son: 2 }));
        assert_eq!(relire(build_health_update(9, 42)), Some(E::VieMiseAJour { guid: 9, vie: 42 }));
        assert_eq!(relire(build_set_forced_reactions(&[(1, 2)])), Some(E::ReactionsForcees(vec![(1, 2)])));
        assert_eq!(relire(build_crossed_inebriation_threshold(7, 2, 159)), Some(E::Ivresse { guid: 7, seuil: 2, objet: 159 }));
        assert_eq!(relire(Packet::new(opcodes::SMSG_TOGGLE_XP_GAIN)), Some(E::GainDXp(true)));
        assert_eq!(relire(build_playerbound(5, 12)), Some(E::Lie { guid: 5, aire: 12 }));
        let image = ImageMiroir { guid: 7, modele: 49, race: 1, sexe: 0, classe: 8, apparence: [1, 2, 3, 4, 5], guilde: 0, objets: [0; 11] };
        assert_eq!(relire(build_mirror_image_data(&image)), Some(E::ImageMiroir(image)));
        assert_eq!(relire(build_force_anim(7, "fishing")), Some(E::AnimationForcee { guid: 7, animation: "fishing".into() }));
        assert_eq!(relire(Packet::with_data(opcodes::SMSG_AURACASTLOG, vec![1, 2, 3])), Some(E::JournalDeSort { opcode: opcodes::SMSG_AURACASTLOG, octets: 3 }));
        assert!(relire(Packet::new(opcodes::SMSG_MOUNTRESULT)).is_none());
        // TSK-997.
        assert_eq!(relire(build_reset_ranged_combat_timer(500)), Some(E::MinuteurADistanceRemis(500)));
        assert_eq!(relire(build_send_unlearn_spells(&[133, 168])), Some(E::SortsDesappris(vec![133, 168])));
        assert_eq!(relire(Packet::new(opcodes::SMSG_SPELL_CHANCE_RESIST_PUSHBACK)), Some(E::RepoussementResiste));
        assert_eq!(build_totem_destroyed(2).data, vec![2]);
        assert_eq!(build_opt_out_of_loot(true).data, 1u32.to_le_bytes());
        assert_eq!(build_unlearn_spell(133).data, 133u32.to_le_bytes());
        let ack = build_accuse_d_etat(opcodes::CMSG_MOVE_WATER_WALK_ACK, 7, 3, MovementInfo::default(), true);
        assert_eq!(ack.opcode, opcodes::CMSG_MOVE_WATER_WALK_ACK);
        assert_eq!(&ack.data[ack.data.len() - 4..], &1u32.to_le_bytes());
        let ack = build_accuse_de_hauteur(7, 5, MovementInfo::default(), 2.5);
        assert_eq!(&ack.data[ack.data.len() - 4..], &2.5f32.to_le_bytes());
        assert_eq!(build_level_grant(opcodes::CMSG_ACCEPT_LEVEL_GRANT, 7).opcode, opcodes::CMSG_ACCEPT_LEVEL_GRANT);
    }

    /// TSK-821 : `SMSG_CORPSE_NOT_IN_INSTANCE` est lu (paquet vide) et route vers la famille joueur.
    #[test]
    fn tsk821_le_cadavre_hors_d_instance_se_lit() {
        assert!(OPCODES_JOUEUR.contains(&opcodes::SMSG_CORPSE_NOT_IN_INSTANCE));
        assert_eq!(relire(Packet::new(opcodes::SMSG_CORPSE_NOT_IN_INSTANCE)), Some(EvenementJoueur::CadavreHorsDInstance));
    }
}
