// TSK-082 volet 2 + TSK-104 -- parsing des opcodes de combat côté client.
// TSK-082 : juste de quoi savoir qui attaque qui (indice visuel simple sur
// les entités distantes, cf. `net_entities.rs`). TSK-104 : dégâts (mêlée
// uniquement, pas les dégâts de sort périodiques -- `SMSG_SPELLDAMAGELOG`,
// hors scope) et incantations (début/déclenchement, pas la résolution de
// cible détaillée historiquement limitée ; TSK-502 préserve désormais les cibles). Wire formats
// vérifiés contre wowee (`include/game/world_packets.hpp`
// `AttackStartData`/`AttackStopData`/`AttackerStateUpdateData`/
// `SpellStartData`/`SpellGoData`, `src/game/world_packets_entity.cpp`
// `AttackStartParser`/`AttackStopParser`/`AttackerStateUpdateParser`/
// `SpellStartParser`, `src/game/world_packets_world.cpp`
// `SpellGoParser`), opcodes WotLK 3.3.5a (12340) depuis
// `Data/expansions/wotlk/opcodes.json` : SMSG_ATTACKSTART = 0x143,
// SMSG_ATTACKSTOP = 0x144, SMSG_ATTACKERSTATEUPDATE = 0x14A,
// SMSG_SPELL_START = 0x131, SMSG_SPELL_GO = 0x132.

use crate::packet::Packet;
use crate::world::opcodes;

/// Bit `hitInfo` signalant un coup critique (wowee `AttackerStateUpdateData::isCrit`).
const HITINFO_CRIT: u32 = 0x0200;
/// Bit `hitInfo` signalant un coup manqué (wowee `AttackerStateUpdateData::isMiss`).
const HITINFO_MISS: u32 = 0x0010;

#[derive(Debug, Clone)]
pub enum CombatEvent {
    /// `attacker_guid`/`victim_guid` bruts (uint64, pas de GUID packé sur
    /// ce paquet -- confirmé wowee `AttackStartParser::parse`).
    AttackStart { attacker_guid: u64, victim_guid: u64 },
    /// GUIDs packés ici (contrairement à ATTACKSTART), cf.
    /// `AttackStopParser::parse`. Le dernier `uint32` optionnel (raison de
    /// l'arrêt) n'est pas exposé -- pas utile pour un simple indice visuel.
    AttackStop { attacker_guid: u64, victim_guid: u64 },
    /// SMSG_ATTACKERSTATEUPDATE -- coup de mêlée. Seul `total_damage` (somme
    /// déjà agrégée par le serveur sur les sous-dégâts par école) est
    /// exposé, pas le détail par école (`subDamages`, pas utile pour un
    /// combat log simple).
    Damage {
        attacker_guid: u64,
        victim_guid: u64,
        total_damage: i32,
        crit: bool,
        miss: bool,
    },
    /// TSK-568 : SMSG_SPELLNONMELEEDAMAGELOG -- dégâts infligés par un sort.
    /// Les sorts ne passent jamais par `Damage` (SMSG_ATTACKERSTATEUPDATE),
    /// réservé à la mêlée : sans cet événement, un sort retirait de la vie à
    /// sa cible sans qu'aucune ligne ne l'explique au joueur.
    ///
    /// `damage` est le montant **déjà net** d'absorption et de résistance, tel
    /// que le serveur l'applique ; `absorbed` et `resisted` sont exposés à part
    /// pour pouvoir le détailler.
    SpellDamage {
        attacker_guid: u64,
        victim_guid: u64,
        spell_id: u32,
        damage: u32,
        absorbed: u32,
        resisted: u32,
        school_mask: u8,
        crit: bool,
    },
    /// TSK-746 : SMSG_ENVIRONMENTAL_DAMAGE_LOG -- chute, noyade, lave, vase ou
    /// feu. Aucun sort ni attaquant : le serveur retire la vie de lui-même (il
    /// calcule la chute à partir de `MSG_MOVE_FALL_LAND`), le client ne fait
    /// que l'annoncer. `damage` est le montant brut ; `absorbed` et `resisted`
    /// sont exposés à part.
    EnvironmentalDamage {
        victim_guid: u64,
        kind: EnvironmentalDamageKind,
        damage: u32,
        absorbed: u32,
        resisted: u32,
    },
    /// TSK-569 : un effet de `SMSG_PERIODICAURALOG` infligeant des dégâts
    /// (types d'aura 3 et 89). Les ticks d'un effet sur la durée n'empruntent
    /// ni `Damage` ni `SpellDamage` : sans cet événement, la moitié d'un sort
    /// comme l'Éclat lunaire retirait de la vie en silence.
    PeriodicDamage {
        caster_guid: u64,
        victim_guid: u64,
        spell_id: u32,
        damage: u32,
        absorbed: u32,
        resisted: u32,
        school_mask: u8,
        crit: bool,
    },
    /// TSK-569 : un effet de `SMSG_PERIODICAURALOG` rendant de la vie (types
    /// d'aura 8 et 20). `heal` est le montant brut, surplus compris.
    PeriodicHeal {
        caster_guid: u64,
        victim_guid: u64,
        spell_id: u32,
        heal: u32,
        absorbed: u32,
        crit: bool,
    },
    /// TSK-921 -- `SMSG_SPELLHEALLOG` : soin direct (`Unit::SendSpellHealLog` d'AC).
    SpellHeal {
        caster_guid: u64,
        victim_guid: u64,
        spell_id: u32,
        heal: u32,
        overheal: u32,
        absorbed: u32,
        crit: bool,
    },
    /// SMSG_SPELL_START -- début d'incantation (temps de cast affiché,
    /// ex. barre de cast). `cast_time` en millisecondes.
    SpellStart {
        caster_guid: u64,
        spell_id: u32,
        cast_time: u32,
        cast_count: u8,
        targets: SpellCastTargets,
    },
    /// SMSG_SPELL_GO -- déclenchement du sort (fin de cast / sorts
    /// instantanés), avec les cibles et résultats confirmés par le serveur.
    SpellGo {
        caster_guid: u64, spell_id: u32, cast_count: u8, timestamp: u32,
        targets: SpellCastTargets, hits: Vec<u64>, misses: Vec<SpellMiss>,
    },
    /// SMSG_CAST_FAILED -- le serveur a rejeté la tentative d'incantation
    /// (`result` = code `SpellCastResult` WotLK, ex. 67 = pas encore prêt
    /// (GCD/recharge), 97 = hors de portée, 47 = ligne de vue). Non géré
    /// jusqu'ici côté client (cf. audit VFX Éclat lunaire) : un sort refusé
    /// par le serveur passait inaperçu, sans remise à zéro de la barre
    /// d'incantation ni retour visible au joueur.
    /// `args` : identifiants qui suivent certains codes (lieu requis, deux outils, composant
    /// manquant), 0 sinon (TSK-547, WoWee `readCastResultArgs`).
    CastFailed { spell_id: u32, result: u8, args: [u32; 2] },
    /// TSK-937 -- `SMSG_SPELLLOGMISS` : un sort rate sur plusieurs cibles (hors `SMSG_SPELL_GO`).
    SpellMissLog { caster_guid: u64, spell_id: u32, misses: Vec<SpellMiss> },
    /// `SMSG_SPELLENERGIZELOG` : gain de ressource (`power_type` 0 mana, 1 rage, 3 energie, 6 runique).
    Energize { caster_guid: u64, victim_guid: u64, spell_id: u32, power_type: u32, amount: u32 },
    /// `SMSG_SPELLDISPELLOG` / `SMSG_SPELLSTEALLOG` : auras dissipees ou volees.
    Dispel { caster_guid: u64, victim_guid: u64, spell_id: u32, stolen: bool, dispelled: Vec<u32> },
    /// `SMSG_SPELLINSTAKILLLOG` : mort instantanee.
    Instakill { caster_guid: u64, victim_guid: u64, spell_id: u32 },
    /// `SMSG_SPELLDAMAGESHIELD` : degats d'un bouclier (epines, bouclier de feu).
    DamageShield { caster_guid: u64, victim_guid: u64, spell_id: u32, damage: u32, overkill: u32, school_mask: u32 },
    /// `SMSG_SPELLLOGEXECUTE` : effets d'un sort qui ne sont ni degats ni soins.
    LogExecute { caster_guid: u64, spell_id: u32, effets: Vec<EffetExecute> },
    /// Synthetique (client) : une aura a change sur une unite, deduit de `SMSG_AURA_UPDATE`.
    AuraChangee { lanceur: u64, cible: u64, spell_id: u32, debuff: bool, charges: u8, genre: GenreAura },
    /// Synthetique (client) : une unite suivie vient de mourir (`UNIT_DIED`).
    UniteMorte { guid: u64 },
    // TSK-984 lot C : les opcodes de combat jamais decodes jusqu'ici.
    /// `SMSG_SPELL_FAILURE` (`autres` faux : aux membres du groupe aussi) et `SMSG_SPELL_FAILED_OTHER`
    /// (`autres` vrai : a tous ceux qui voient le lanceur) : une incantation echoue ou est interrompue.
    SpellFailure { caster_guid: u64, cast_count: u8, spell_id: u32, result: u8, autres: bool },
    /// `SMSG_SPELL_DELAYED` : l'incantation du lanceur est repoussee (coup recu) de `delai_ms`.
    SpellDelayed { caster_guid: u64, delai_ms: u32 },
    /// `SMSG_CANCEL_AUTO_REPEAT` : le tir automatique de l'unite s'arrete.
    AutoRepeatAnnule { guid: u64 },
    /// `SMSG_TOTEM_CREATED` : un totem du joueur, emplacement de 0 a 3.
    TotemCreated { emplacement: u8, guid: u64, duree_ms: u32, spell_id: u32 },
    /// `SMSG_PLAY_SPELL_VISUAL` (`impact` faux) / `SMSG_PLAY_SPELL_IMPACT` : un kit de visuel a jouer sur l'unite.
    VisuelDeSort { guid: u64, kit: u32, impact: bool },
    /// `SMSG_SPELLORDAMAGE_IMMUNE` : la cible est immunisee (`physique` : degats de melee).
    Immune { caster_guid: u64, victim_guid: u64, spell_id: u32, physique: bool },
    /// `SMSG_PROCRESIST` (`proc` vrai) / `SMSG_RESISTLOG` : un effet resiste.
    Resiste { caster_guid: u64, victim_guid: u64, spell_id: u32, proc: bool },
    /// `SMSG_SPELLBREAKLOG` : une aura rompue par des degats (`sorts` : les auras rompues).
    AuraRompue { caster_guid: u64, victim_guid: u64, spell_id: u32, sorts: Vec<u32> },
    /// `SMSG_AI_REACTION` : `reaction` 2 = hostile (l'unite s'en prend au joueur).
    AiReaction { guid: u64, reaction: u32 },
    /// `SMSG_BREAK_TARGET` (`effacee` faux) / `SMSG_CLEAR_TARGET` : le serveur retire la cible.
    CibleRompue { guid: u64, effacee: bool },
    /// `SMSG_ATTACKSWING_*` : le coup de melee du joueur ne part pas.
    ErreurDeFrappe(ErreurDeFrappe),
    /// `SMSG_PARTYKILLLOG` : un membre du groupe a tue cette unite.
    PartyKill { tueur: u64, victime: u64 },
    /// `SMSG_DISPEL_FAILED` : les auras que la dissipation n'a pas retirees.
    DispelFailed { caster_guid: u64, victim_guid: u64, spell_id: u32, sorts: Vec<u32> },
}

/// `SMSG_ATTACKSWING_*` (TSK-984 lot C).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErreurDeFrappe {
    /// `SMSG_ATTACKSWING_NOTINRANGE` : trop loin (`ERR_BADATTACKPOS`).
    TropLoin,
    /// `SMSG_ATTACKSWING_BADFACING` : mauvaise direction (`ERR_BADATTACKFACING`).
    MauvaiseDirection,
    /// `SMSG_ATTACKSWING_DEADTARGET` : la cible est morte.
    CibleMorte,
    /// `SMSG_ATTACKSWING_CANT_ATTACK` : cible inattaquable.
    Inattaquable,
}

impl ErreurDeFrappe {
    /// Nom de la chaine du client (`GlobalStrings`) a afficher dans `UIErrorsFrame`.
    pub fn chaine_du_client(self) -> &'static str {
        match self {
            Self::TropLoin => "ERR_BADATTACKPOS",
            Self::MauvaiseDirection => "ERR_BADATTACKFACING",
            Self::CibleMorte => "SPELL_FAILED_TARGETS_DEAD",
            Self::Inattaquable => "SPELL_FAILED_BAD_TARGETS",
        }
    }
}

/// TSK-984 lot C : les opcodes de combat decodes par [`parse_combat_divers`].
pub const OPCODES_COMBAT_DIVERS: [u16; 19] = [
    opcodes::SMSG_SPELL_FAILURE,
    opcodes::SMSG_SPELL_FAILED_OTHER,
    opcodes::SMSG_SPELL_DELAYED,
    opcodes::SMSG_CANCEL_AUTO_REPEAT,
    opcodes::SMSG_TOTEM_CREATED,
    opcodes::SMSG_PLAY_SPELL_VISUAL,
    opcodes::SMSG_PLAY_SPELL_IMPACT,
    opcodes::SMSG_SPELLORDAMAGE_IMMUNE,
    opcodes::SMSG_PROCRESIST,
    opcodes::SMSG_RESISTLOG,
    opcodes::SMSG_SPELLBREAKLOG,
    opcodes::SMSG_AI_REACTION,
    opcodes::SMSG_BREAK_TARGET,
    opcodes::SMSG_CLEAR_TARGET,
    opcodes::SMSG_ATTACKSWING_NOTINRANGE,
    opcodes::SMSG_ATTACKSWING_BADFACING,
    opcodes::SMSG_ATTACKSWING_DEADTARGET,
    opcodes::SMSG_ATTACKSWING_CANT_ATTACK,
    opcodes::SMSG_PARTYKILLLOG,
];

/// TSK-984 lot C : formats d'AzerothCore (`Spell.cpp`, `Unit.cpp`, `PlayerMisc.cpp`).
pub fn parse_combat_divers(opcode: u16, p: &mut Packet) -> Option<CombatEvent> {
    // `caster, cible, sort` en GUID complets puis une liste de sorts jusqu'a la fin.
    let trio_puis_liste = |p: &mut Packet| -> Option<(u64, u64, u32, Vec<u32>)> {
        if !p.has_remaining(20) {
            return None;
        }
        let (caster, victim, spell) = (p.read_u64(), p.read_u64(), p.read_u32());
        let mut sorts = Vec::new();
        while p.has_remaining(4) {
            sorts.push(p.read_u32());
        }
        Some((caster, victim, spell, sorts))
    };
    match opcode {
        opcodes::SMSG_SPELL_FAILURE | opcodes::SMSG_SPELL_FAILED_OTHER => {
            let caster_guid = packed_guid(p)?;
            if !p.has_remaining(6) {
                return None;
            }
            let cast_count = p.read_u8();
            let spell_id = p.read_u32();
            Some(CombatEvent::SpellFailure { caster_guid, cast_count, spell_id, result: p.read_u8(), autres: opcode == opcodes::SMSG_SPELL_FAILED_OTHER })
        }
        opcodes::SMSG_SPELL_DELAYED => {
            let caster_guid = packed_guid(p)?;
            p.has_remaining(4).then(|| CombatEvent::SpellDelayed { caster_guid, delai_ms: p.read_u32() })
        }
        opcodes::SMSG_CANCEL_AUTO_REPEAT => Some(CombatEvent::AutoRepeatAnnule { guid: packed_guid(p)? }),
        opcodes::SMSG_TOTEM_CREATED => {
            if !p.has_remaining(1 + 8 + 4 + 4) {
                return None;
            }
            Some(CombatEvent::TotemCreated { emplacement: p.read_u8(), guid: p.read_u64(), duree_ms: p.read_u32(), spell_id: p.read_u32() })
        }
        opcodes::SMSG_PLAY_SPELL_VISUAL | opcodes::SMSG_PLAY_SPELL_IMPACT => {
            p.has_remaining(12).then(|| CombatEvent::VisuelDeSort { guid: p.read_u64(), kit: p.read_u32(), impact: opcode == opcodes::SMSG_PLAY_SPELL_IMPACT })
        }
        opcodes::SMSG_SPELLORDAMAGE_IMMUNE => {
            if !p.has_remaining(21) {
                return None;
            }
            Some(CombatEvent::Immune { caster_guid: p.read_u64(), victim_guid: p.read_u64(), spell_id: p.read_u32(), physique: p.read_u8() != 0 })
        }
        opcodes::SMSG_PROCRESIST | opcodes::SMSG_RESISTLOG => {
            // `SMSG_PROCRESIST` d'AzerothCore finit par un octet (`uint8(0)`).
            let proc = opcode == opcodes::SMSG_PROCRESIST;
            if !p.has_remaining(if proc { 21 } else { 20 }) {
                return None;
            }
            Some(CombatEvent::Resiste { caster_guid: p.read_u64(), victim_guid: p.read_u64(), spell_id: p.read_u32(), proc })
        }
        opcodes::SMSG_SPELLBREAKLOG => {
            let (caster_guid, victim_guid, spell_id, sorts) = trio_puis_liste(p)?;
            Some(CombatEvent::AuraRompue { caster_guid, victim_guid, spell_id, sorts })
        }
        opcodes::SMSG_AI_REACTION => p.has_remaining(12).then(|| CombatEvent::AiReaction { guid: p.read_u64(), reaction: p.read_u32() }),
        opcodes::SMSG_BREAK_TARGET | opcodes::SMSG_CLEAR_TARGET => {
            // GUID complet (huit octets) ou packe selon l'emetteur.
            let guid = if p.has_remaining(8) && p.data.len() - p.read_pos == 8 { p.read_u64() } else { packed_guid(p)? };
            Some(CombatEvent::CibleRompue { guid, effacee: opcode == opcodes::SMSG_CLEAR_TARGET })
        }
        opcodes::SMSG_ATTACKSWING_NOTINRANGE => Some(CombatEvent::ErreurDeFrappe(ErreurDeFrappe::TropLoin)),
        opcodes::SMSG_ATTACKSWING_BADFACING => Some(CombatEvent::ErreurDeFrappe(ErreurDeFrappe::MauvaiseDirection)),
        opcodes::SMSG_ATTACKSWING_DEADTARGET => Some(CombatEvent::ErreurDeFrappe(ErreurDeFrappe::CibleMorte)),
        opcodes::SMSG_ATTACKSWING_CANT_ATTACK => Some(CombatEvent::ErreurDeFrappe(ErreurDeFrappe::Inattaquable)),
        opcodes::SMSG_PARTYKILLLOG => p.has_remaining(16).then(|| CombatEvent::PartyKill { tueur: p.read_u64(), victime: p.read_u64() }),
        opcodes::SMSG_DISPEL_FAILED => {
            let (caster_guid, victim_guid, spell_id, sorts) = trio_puis_liste(p)?;
            Some(CombatEvent::DispelFailed { caster_guid, victim_guid, spell_id, sorts })
        }
        _ => None,
    }
}

/// TSK-937 -- ce qu'une aura a fait entre deux mises a jour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GenreAura {
    Appliquee,
    Retiree,
    DoseAjoutee,
    DoseRetiree,
    Rafraichie,
}

/// TSK-937 -- un effet de `SMSG_SPELLLOGEXECUTE` (`Spell::SendLogExecute` d'AzerothCore).
#[derive(Debug, Clone, PartialEq)]
pub enum EffetExecute {
    /// `SPELL_EFFECT_POWER_DRAIN` (8).
    Drain { cible: u64, montant: u32, pouvoir: u32 },
    /// `SPELL_EFFECT_ADD_EXTRA_ATTACKS` (19).
    AttaquesSupplementaires { cible: u64, nombre: u32 },
    /// `SPELL_EFFECT_INTERRUPT_CAST` (68) : le sort interrompu.
    Interruption { cible: u64, sort: u32 },
    /// `SPELL_EFFECT_DURABILITY_DAMAGE` (111).
    Durabilite { cible: u64, objet: u32, emplacement: i32 },
    /// `SPELL_EFFECT_OPEN_LOCK` (33).
    Verrou { cible: u64 },
    /// `SPELL_EFFECT_CREATE_ITEM` (24, 157), `FEED_PET` (101) : un objet.
    Objet { objet: u32 },
    /// Invocations (28, 50, 56, 76, 81, 83, 104..107), `DISMISS_PET` (102).
    Invocation { cible: u64 },
    /// `SPELL_EFFECT_RESURRECT` (18), `RESURRECT_NEW` (113).
    Resurrection { cible: u64 },
}

/// TSK-162 -- CMSG_SET_SELECTION, cible affichée serveur (nameplate/
/// target frame) : `targetGuid(u64)` brut, non packé (wowee
/// `SetSelectionPacket::build`).
pub fn build_set_selection(target_guid: u64) -> Packet {
    let mut p = Packet::new(super::opcodes::CMSG_SET_SELECTION);
    p.write_u64(target_guid);
    p
}

/// TSK-162 -- CMSG_ATTACKSWING, démarre l'auto-attack mêlée sur la cible :
/// `targetGuid(u64)` brut (wowee `AttackSwingPacket::build`).
pub fn build_attack_swing(target_guid: u64) -> Packet {
    let mut p = Packet::new(super::opcodes::CMSG_ATTACKSWING);
    p.write_u64(target_guid);
    p
}

/// TSK-162 -- CMSG_ATTACKSTOP, arrête l'auto-attack mêlée en cours : pas de
/// payload (wowee `AttackStopPacket::build`).
pub fn build_attack_stop() -> Packet {
    Packet::new(super::opcodes::CMSG_ATTACKSTOP)
}

pub fn parse_attack_start(mut packet: Packet) -> Option<CombatEvent> {
    if packet.data.len() < 16 {
        return None;
    }
    let attacker_guid = packet.read_u64();
    let victim_guid = packet.read_u64();
    Some(CombatEvent::AttackStart { attacker_guid, victim_guid })
}

/// TSK-921 -- `SMSG_SPELLHEALLOG` : cible packee, lanceur packe, sort, soin, surplus, absorbe,
/// critique, un octet (`Unit::SendSpellHealLog` d'AzerothCore).
pub fn parse_spell_heal_log(packet: &mut Packet) -> Option<CombatEvent> {
    let victim_guid = packed_guid(packet)?;
    let caster_guid = packed_guid(packet)?;
    if !packet.has_remaining(4 * 4 + 1) {
        return None;
    }
    let spell_id = packet.read_u32();
    let heal = packet.read_u32();
    let overheal = packet.read_u32();
    let absorbed = packet.read_u32();
    let crit = packet.read_u8() != 0;
    Some(CombatEvent::SpellHeal { caster_guid, victim_guid, spell_id, heal, overheal, absorbed, crit })
}

/// AzerothCore (`Unit::SendMeleeAttackStop`) n'ecrit la victime (et son `isDead` u32) que s'il y en a
/// une : sans victime, le paquet ne porte que l'attaquant (7 octets vus en jeu, TSK-920) et la
/// lecture de la victime passait la fin du paquet.
pub fn parse_attack_stop(mut packet: Packet) -> Option<CombatEvent> {
    let attacker_guid = packet.read_packed_guid();
    let victim_guid = if packet.has_remaining(1) { packet.read_packed_guid() } else { 0 };
    Some(CombatEvent::AttackStop { attacker_guid, victim_guid })
}

/// SMSG_ATTACKERSTATEUPDATE -- s'arrête après `total_damage`/`overkill`,
/// sans lire les sous-dégâts par école ni les champs de fin (victimState/
/// attackerState/meleeSpellId/blocked...) : pas utiles pour un combat log
/// simple, et wowee lui-même les traite en best-effort (`hasRemaining`
/// checks partout, champs par défaut si absents) -- s'arrêter tôt ne
/// désynchronise pas les paquets suivants puisqu'on ne lit jamais au-delà
/// de ce que le paquet courant contient.
pub fn parse_attacker_state_update(packet: &mut Packet) -> Option<CombatEvent> {
    if !packet.has_remaining(4) {
        return None;
    }
    let hit_info = packet.read_u32();
    if !packet.has_full_packed_guid() {
        return None;
    }
    let attacker_guid = packet.read_packed_guid();
    if !packet.has_full_packed_guid() {
        return None;
    }
    let victim_guid = packet.read_packed_guid();
    if !packet.has_remaining(8) {
        return None;
    }
    let total_damage = packet.read_u32() as i32;
    let _overkill = packet.read_u32();
    Some(CombatEvent::Damage {
        attacker_guid,
        victim_guid,
        total_damage,
        crit: hit_info & HITINFO_CRIT != 0,
        miss: hit_info & HITINFO_MISS != 0,
    })
}

/// `SPELL_HIT_TYPE_CRIT` (AzerothCore `SharedDefines.h`) : bit du champ `HitInfo` d'un coup de sort critique.
const SPELL_HIT_TYPE_CRIT: u32 = 0x02;

/// Parse `SMSG_SPELLNONMELEEDAMAGELOG` (`0x250`).
///
/// Provenance (TSK-1451) : AzerothCore `Unit::SendSpellNonMeleeDamageLog` (`Unit.cpp`) écrit, dans l'ordre :
/// GUID packé de la **cible** puis de l'attaquant, `u32` sort, `u32` dégâts, `u32` excédent, `u8` masque d'école,
/// `u32` absorbé, `u32` résisté, `u8` journal physique, `u8` inutilisé, `u32` bloqué, `u32` `HitInfo`, puis un
/// octet de débogage (non lu ici). Un paquet incomplet ne rend rien : une ligne de journal au montant inventé
/// serait pire qu'une ligne absente.
pub fn parse_spell_damage_log(packet: &mut Packet) -> Option<CombatEvent> {
    let victim_guid = packed_guid(packet)?;
    let attacker_guid = packed_guid(packet)?;
    // sort, dégâts, excédent (3 × u32), école (u8), absorbé, résisté (2 × u32), deux octets, bloqué, HitInfo
    const CORPS: usize = 3 * 4 + 1 + 2 * 4 + 2 + 2 * 4;
    if !packet.has_remaining(CORPS) {
        return None;
    }
    let spell_id = packet.read_u32();
    let damage = packet.read_u32();
    packet.read_u32(); // excédent
    let school_mask = packet.read_u8();
    let absorbed = packet.read_u32();
    let resisted = packet.read_u32();
    packet.read_bytes(2); // journal physique, inutilisé
    packet.read_u32(); // bloqué
    let hit_info = packet.read_u32();
    Some(CombatEvent::SpellDamage {
        attacker_guid,
        victim_guid,
        spell_id,
        damage,
        absorbed,
        resisted,
        school_mask,
        crit: hit_info & SPELL_HIT_TYPE_CRIT != 0,
    })
}

/// TSK-746 : cause d'un dégât d'environnement (`EnviromentalDamage`, AC
/// `Player.h:829`). Une valeur hors table reste lisible plutôt que perdue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvironmentalDamageKind {
    Exhausted,
    Drowning,
    Fall,
    Lava,
    Slime,
    Fire,
    /// Chute dans le vide : même dégât que `Fall`, sans usure des objets.
    FallToVoid,
    Unknown(u8),
}

impl EnvironmentalDamageKind {
    pub fn from_wire(octet: u8) -> Self {
        match octet {
            0 => Self::Exhausted,
            1 => Self::Drowning,
            2 => Self::Fall,
            3 => Self::Lava,
            4 => Self::Slime,
            5 => Self::Fire,
            6 => Self::FallToVoid,
            autre => Self::Unknown(autre),
        }
    }

    /// Libellé du journal de combat.
    pub fn libelle(self) -> &'static str {
        match self {
            Self::Exhausted => "l'épuisement",
            Self::Drowning => "la noyade",
            Self::Fall | Self::FallToVoid => "une chute",
            Self::Lava => "la lave",
            Self::Slime => "la vase",
            Self::Fire => "le feu",
            Self::Unknown(_) => "l'environnement",
        }
    }

    /// Nom de l'argument d'environnement du journal de combat du client d'origine.
    pub fn nom_du_journal(self) -> &'static str {
        match self {
            Self::Exhausted => "Fatigue",
            Self::Drowning => "Drowning",
            Self::Fall | Self::FallToVoid => "Falling",
            Self::Lava => "Lava",
            Self::Slime => "Slime",
            Self::Fire => "Fire",
            Self::Unknown(_) => "Unknown",
        }
    }
}

/// Parse `SMSG_ENVIRONMENTAL_DAMAGE_LOG` (`0x1FC`).
///
/// Format relu dans AzerothCore (`CombatLogPackets.cpp:20`,
/// `EnvironmentalDamageLog::Write`) : GUID **brut** de 8 octets (pas packé),
/// type (u8), puis `Amount`, `Resisted`, `Absorbed` (u32), soit 21 octets. Un
/// paquet tronqué est rejeté, comme les autres décodeurs de combat.
pub fn parse_environmental_damage_log(packet: &mut Packet) -> Option<CombatEvent> {
    if !packet.has_remaining(21) {
        return None;
    }
    let victim_guid = packet.read_u64();
    let kind = EnvironmentalDamageKind::from_wire(packet.read_u8());
    let damage = packet.read_u32();
    let resisted = packet.read_u32();
    let absorbed = packet.read_u32();
    Some(CombatEvent::EnvironmentalDamage { victim_guid, kind, damage, absorbed, resisted })
}

/// Nombre d'effets d'un sort (`MAX_SPELL_EFFECTS`, AzerothCore `DataStores/DBCStructure.h`).
pub const MAX_SPELL_EFFECTS: u32 = 3;

/// Parse `SMSG_PERIODICAURALOG` : les ticks d'un effet sur la durée.
///
/// Provenance (TSK-1451) : AzerothCore `Unit::SendPeriodicAuraLog` (`Unit.cpp`) écrit le GUID packé de la cible,
/// celui du lanceur, `u32` sort, `u32` nombre d'effets (toujours 1 chez AzerothCore), puis pour chaque effet un
/// `u32` type d'aura (`AuraType`, `SpellAuraDefines.h`) suivi d'un corps qui dépend de ce type :
/// - 3 `PERIODIC_DAMAGE`, 89 `PERIODIC_DAMAGE_PERCENT` : dégâts, excédent, masque d'école (`u32`), absorbé,
///   résisté, critique (`u8`) ;
/// - 8 `PERIODIC_HEAL`, 20 `OBS_MOD_HEALTH` : soin, excédent, absorbé, critique (`u8`) ;
/// - 21 `OBS_MOD_POWER`, 24 `PERIODIC_ENERGIZE` : type de ressource, montant ;
/// - 64 `PERIODIC_MANA_LEECH` : type de ressource, montant, multiplicateur (`f32`).
///
/// AzerothCore n'écrit aucun autre type : un type inconnu arrête la lecture (sa taille est inconnue), de même qu'un
/// corps incomplet. Un sort n'a jamais plus de `MAX_SPELL_EFFECTS` effets : un compte plus grand signale un paquet
/// illisible, qui ne rend rien. Les effets de ressource sont lus sans produire d'événement (dégâts et soins seuls).
pub fn parse_periodic_aura_log(packet: &mut Packet) -> Vec<CombatEvent> {
    let mut events = Vec::new();
    let (Some(victim_guid), Some(caster_guid)) = (packed_guid(packet), packed_guid(packet)) else { return events };
    if !packet.has_remaining(8) {
        return events;
    }
    let spell_id = packet.read_u32();
    let effets = packet.read_u32();
    if effets > MAX_SPELL_EFFECTS {
        return events;
    }
    for _ in 0..effets {
        if !packet.has_remaining(4) {
            break;
        }
        let aura = packet.read_u32();
        let corps = match aura {
            3 | 89 => 5 * 4 + 1,
            8 | 20 => 3 * 4 + 1,
            21 | 24 => 2 * 4,
            64 => 3 * 4,
            _ => break,
        };
        if !packet.has_remaining(corps) {
            break;
        }
        match aura {
            3 | 89 => {
                let damage = packet.read_u32();
                packet.read_u32(); // excédent
                // Une école par sort : le masque tient dans l'octet de poids faible du `u32`.
                let school_mask = packet.read_u32() as u8;
                let absorbed = packet.read_u32();
                let resisted = packet.read_u32();
                let crit = packet.read_u8() != 0;
                events.push(CombatEvent::PeriodicDamage { caster_guid, victim_guid, spell_id, damage, absorbed, resisted, school_mask, crit });
            }
            8 | 20 => {
                let heal = packet.read_u32();
                packet.read_u32(); // excédent de soin
                let absorbed = packet.read_u32();
                let crit = packet.read_u8() != 0;
                events.push(CombatEvent::PeriodicHeal { caster_guid, victim_guid, spell_id, heal, absorbed, crit });
            }
            _ => {
                packet.read_bytes(corps);
            }
        }
    }
    events
}

/// Coordinates stay in the server's Z-up frame until the scene adapter resolves them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpellLocation { pub transport: u64, pub position: [f32; 3] }

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpellCastTargets {
    pub flags: u32,
    pub object: Option<u64>,
    pub item: Option<u64>,
    pub source: Option<SpellLocation>,
    pub destination: Option<SpellLocation>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpellMiss { pub target: u64, pub reason: u8, pub reflect_result: Option<u8> }

fn packed_guid(packet: &mut Packet) -> Option<u64> {
    packet.has_full_packed_guid().then(|| packet.read_packed_guid())
}

fn location(packet: &mut Packet) -> Option<SpellLocation> {
    let transport = packed_guid(packet)?;
    if !packet.has_remaining(12) { return None; }
    let position = [packet.read_f32(), packet.read_f32(), packet.read_f32()];
    position.iter().all(|v| v.is_finite()).then_some(SpellLocation { transport, position })
}

/// WotLK SpellCastTargets, checked at every variable-length boundary.
fn parse_spell_targets(packet: &mut Packet) -> Option<SpellCastTargets> {
    if !packet.has_remaining(4) { return None; }
    let flags = packet.read_u32();
    let mut targets = SpellCastTargets { flags, ..Default::default() };
    if flags & (0x2 | 0x4 | 0x400 | 0x800 | 0x8000 | 0x10000) != 0 {
        targets.object = Some(packed_guid(packet)?);
    }
    if flags & (0x10 | 0x100) != 0 { targets.item = Some(packed_guid(packet)?); }
    if flags & 0x20 != 0 { targets.source = Some(location(packet)?); }
    if flags & 0x40 != 0 { targets.destination = Some(location(packet)?); }
    if flags & 0x200 != 0 {
        loop {
            if !packet.has_remaining(1) { return None; }
            if packet.read_u8() == 0 { break; }
        }
    }
    Some(targets)
}

fn cast_header(packet: &mut Packet) -> Option<(u64, u8, u32, u32)> {
    let caster_object = packed_guid(packet)?;
    let caster_unit = packed_guid(packet)?;
    if !packet.has_remaining(13) { return None; }
    let cast_count = packet.read_u8();
    let spell_id = packet.read_u32();
    let _flags = packet.read_u32();
    let time = packet.read_u32();
    Some((if caster_unit != 0 { caster_unit } else { caster_object }, cast_count, spell_id, time))
}

pub fn parse_spell_start(packet: &mut Packet) -> Option<CombatEvent> {
    let (caster_guid, cast_count, spell_id, cast_time) = cast_header(packet)?;
    let targets = parse_spell_targets(packet)?;
    Some(CombatEvent::SpellStart { caster_guid, spell_id, cast_time, cast_count, targets })
}

pub fn parse_spell_go(packet: &mut Packet) -> Option<CombatEvent> {
    let (caster_guid, cast_count, spell_id, timestamp) = cast_header(packet)?;
    if !packet.has_remaining(1) { return None; }
    let hit_count = packet.read_u8() as usize;
    if !packet.has_remaining(hit_count * 8 + 1) { return None; }
    let hits = (0..hit_count).map(|_| packet.read_u64()).collect();
    let miss_count = packet.read_u8() as usize;
    let mut misses = Vec::with_capacity(miss_count.min(4096));
    for _ in 0..miss_count {
        if !packet.has_remaining(9) { return None; }
        let target = packet.read_u64();
        let reason = packet.read_u8();
        let reflect_result = if reason == 11 {
            if !packet.has_remaining(1) { return None; }
            Some(packet.read_u8())
        } else { None };
        misses.push(SpellMiss { target, reason, reflect_result });
    }
    let targets = parse_spell_targets(packet)?;
    Some(CombatEvent::SpellGo { caster_guid, spell_id, cast_count, timestamp, targets, hits, misses })
}

/// TSK-937 -- `SMSG_SPELLLOGMISS` : sort, lanceur (GUID complet), un octet, nombre, puis
/// `(cible, raison)` par cible (`Spell::SendLogMiss`... `Unit::SendSpellMiss` d'AzerothCore).
pub fn parse_spell_log_miss(p: &mut Packet) -> Option<CombatEvent> {
    if !p.has_remaining(4 + 8 + 1 + 4) {
        return None;
    }
    let spell_id = p.read_u32();
    let caster_guid = p.read_u64();
    let _ = p.read_u8();
    let n = p.read_u32() as usize;
    let mut misses = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        if !p.has_remaining(9) {
            return None;
        }
        let target = p.read_u64();
        let reason = p.read_u8();
        misses.push(SpellMiss { target, reason, reflect_result: None });
    }
    Some(CombatEvent::SpellMissLog { caster_guid, spell_id, misses })
}

/// `SMSG_SPELLENERGIZELOG` : cible packee, lanceur packe, sort, type de ressource, montant.
pub fn parse_spell_energize_log(p: &mut Packet) -> Option<CombatEvent> {
    let victim_guid = packed_guid(p)?;
    let caster_guid = packed_guid(p)?;
    if !p.has_remaining(12) {
        return None;
    }
    let spell_id = p.read_u32();
    let power_type = p.read_u32();
    let amount = p.read_u32();
    Some(CombatEvent::Energize { caster_guid, victim_guid, spell_id, power_type, amount })
}

/// `SMSG_SPELLDISPELLOG` et `SMSG_SPELLSTEALLOG` : cible packee, lanceur packe, sort de
/// dissipation, un octet, nombre, puis `(sort, octet)` par aura.
pub fn parse_spell_dispel_log(p: &mut Packet, stolen: bool) -> Option<CombatEvent> {
    let victim_guid = packed_guid(p)?;
    let caster_guid = packed_guid(p)?;
    if !p.has_remaining(9) {
        return None;
    }
    let spell_id = p.read_u32();
    let _ = p.read_u8();
    let n = p.read_u32() as usize;
    let mut dispelled = Vec::with_capacity(n.min(64));
    for _ in 0..n {
        if !p.has_remaining(5) {
            return None;
        }
        dispelled.push(p.read_u32());
        let _ = p.read_u8();
    }
    Some(CombatEvent::Dispel { caster_guid, victim_guid, spell_id, stolen, dispelled })
}

/// `SMSG_SPELLINSTAKILLLOG` : lanceur, victime (GUID complets), sort.
pub fn parse_spell_instakill_log(p: &mut Packet) -> Option<CombatEvent> {
    if !p.has_remaining(20) {
        return None;
    }
    let caster_guid = p.read_u64();
    let victim_guid = p.read_u64();
    let spell_id = p.read_u32();
    Some(CombatEvent::Instakill { caster_guid, victim_guid, spell_id })
}

/// `SMSG_SPELLDAMAGESHIELD` : victime, lanceur (GUID complets), sort, degats, surplus, ecole.
pub fn parse_spell_damage_shield(p: &mut Packet) -> Option<CombatEvent> {
    if !p.has_remaining(32) {
        return None;
    }
    let victim_guid = p.read_u64();
    let caster_guid = p.read_u64();
    let spell_id = p.read_u32();
    let damage = p.read_u32();
    let overkill = p.read_u32();
    let school_mask = p.read_u32();
    Some(CombatEvent::DamageShield { caster_guid, victim_guid, spell_id, damage, overkill, school_mask })
}

/// `SMSG_SPELLLOGEXECUTE` : lanceur packe, sort, nombre d'effets, puis par effet son numero,
/// son nombre de cibles et une charge propre a l'effet. Un effet inconnu arrete la lecture
/// (sa charge est de taille inconnue) : ce qui precede est garde.
pub fn parse_spell_log_execute(p: &mut Packet) -> Option<CombatEvent> {
    let caster_guid = packed_guid(p)?;
    if !p.has_remaining(8) {
        return None;
    }
    let spell_id = p.read_u32();
    let n_effets = p.read_u32() as usize;
    let mut effets = Vec::new();
    'effets: for _ in 0..n_effets {
        if !p.has_remaining(8) {
            break;
        }
        let effet = p.read_u32();
        let nombre = p.read_u32() as usize;
        for _ in 0..nombre {
            let lu = match effet {
                8 => {
                    let cible = packed_guid(p);
                    if !p.has_remaining(12) {
                        break 'effets;
                    }
                    let montant = p.read_u32();
                    let pouvoir = p.read_u32();
                    let _ = p.read_f32();
                    cible.map(|cible| EffetExecute::Drain { cible, montant, pouvoir })
                }
                19 => {
                    let cible = packed_guid(p);
                    if !p.has_remaining(4) {
                        break 'effets;
                    }
                    let nombre = p.read_u32();
                    cible.map(|cible| EffetExecute::AttaquesSupplementaires { cible, nombre })
                }
                68 => {
                    let cible = packed_guid(p);
                    if !p.has_remaining(4) {
                        break 'effets;
                    }
                    let sort = p.read_u32();
                    cible.map(|cible| EffetExecute::Interruption { cible, sort })
                }
                111 => {
                    let cible = packed_guid(p);
                    if !p.has_remaining(8) {
                        break 'effets;
                    }
                    let objet = p.read_u32();
                    let emplacement = p.read_u32() as i32;
                    cible.map(|cible| EffetExecute::Durabilite { cible, objet, emplacement })
                }
                33 => packed_guid(p).map(|cible| EffetExecute::Verrou { cible }),
                24 | 157 | 101 => {
                    if !p.has_remaining(4) {
                        break 'effets;
                    }
                    Some(EffetExecute::Objet { objet: p.read_u32() })
                }
                28 | 50 | 56 | 76 | 81 | 83 | 102 | 104..=107 | 160 => packed_guid(p).map(|cible| EffetExecute::Invocation { cible }),
                18 | 113 => packed_guid(p).map(|cible| EffetExecute::Resurrection { cible }),
                _ => break 'effets,
            };
            match lu {
                Some(e) => effets.push(e),
                None => break 'effets,
            }
        }
    }
    Some(CombatEvent::LogExecute { caster_guid, spell_id, effets })
}

/// TSK-937 -- le libelle de `missType` du journal de combat pour une raison de `SpellMiss`.
pub fn libelle_de_rate(reason: u8) -> &'static str {
    match reason {
        1 => "MISS",
        2 => "RESIST",
        3 => "DODGE",
        4 => "PARRY",
        5 => "BLOCK",
        6 => "EVADE",
        7 | 8 => "IMMUNE",
        9 => "DEFLECT",
        10 => "ABSORB",
        11 => "REFLECT",
        _ => "MISS",
    }
}

/// SMSG_CAST_FAILED -- format WotLK : `castCount(u8) + spellId(u32) +
/// result(u8)` = 6 octets minimum (vérifié contre `WoweeCastFailedParser::parse`).
/// TSK-547 : arguments de certains codes, lus s'ils sont la : lieu requis (102), deux outils
/// (130 categories, 131 objets), composant manquant (100, facultatif selon le serveur).
/// TSK-1091 : objet a equiper (29-31) et erreur personnalisee (172), comme AzerothCore
/// `Spell::SendCastResult`.
pub fn parse_cast_failed(packet: &mut Packet) -> Option<CombatEvent> {
    if !packet.has_remaining(6) {
        return None;
    }
    let _cast_count = packet.read_u8();
    let spell_id = packet.read_u32();
    let result = packet.read_u8();
    let mut args = [0u32; 2];
    // TSK-1091 : objet a equiper (29-31 : classe, masque), erreur personnalisee (172).
    let nombre = match result {
        100 | 102 | 172 => 1,
        29..=31 | 130 | 131 => 2,
        _ => 0,
    };
    for a in args.iter_mut().take(nombre) {
        if packet.has_remaining(4) {
            *a = packet.read_u32();
        }
    }
    Some(CombatEvent::CastFailed { spell_id, result, args })
}

#[cfg(test)]
mod tests_tsk937 {
    use super::*;

    fn paquet(octets: &[u8]) -> Packet {
        let mut p = Packet::new(0);
        for o in octets {
            p.write_u8(*o);
        }
        p
    }

    fn guid_packe(guid: u64) -> Vec<u8> {
        let mut masque = 0u8;
        let mut corps = Vec::new();
        for i in 0..8 {
            let o = ((guid >> (8 * i)) & 0xFF) as u8;
            if o != 0 {
                masque |= 1 << i;
                corps.push(o);
            }
        }
        let mut v = vec![masque];
        v.extend(corps);
        v
    }

    #[test]
    fn rate_energize_dissipation_et_execution() {
        // SPELLLOGMISS : sort 100, lanceur 7, un octet, deux cibles.
        let mut o = vec![];
        o.extend(100u32.to_le_bytes());
        o.extend(7u64.to_le_bytes());
        o.push(0);
        o.extend(2u32.to_le_bytes());
        o.extend(9u64.to_le_bytes());
        o.push(3);
        o.extend(10u64.to_le_bytes());
        o.push(7);
        let e = parse_spell_log_miss(&mut paquet(&o)).unwrap();
        match e {
            CombatEvent::SpellMissLog { caster_guid, spell_id, misses } => {
                assert_eq!((caster_guid, spell_id, misses.len()), (7, 100, 2));
                assert_eq!(libelle_de_rate(misses[0].reason), "DODGE");
                assert_eq!(libelle_de_rate(misses[1].reason), "IMMUNE");
            }
            autre => panic!("{autre:?}"),
        }
        // ENERGIZE : cible 9, lanceur 7, sort 200, mana, 150.
        let mut o = guid_packe(9);
        o.extend(guid_packe(7));
        o.extend(200u32.to_le_bytes());
        o.extend(0u32.to_le_bytes());
        o.extend(150u32.to_le_bytes());
        assert!(matches!(parse_spell_energize_log(&mut paquet(&o)), Some(CombatEvent::Energize { amount: 150, power_type: 0, .. })));
        // DISPEL : deux auras.
        let mut o = guid_packe(9);
        o.extend(guid_packe(7));
        o.extend(300u32.to_le_bytes());
        o.push(0);
        o.extend(2u32.to_le_bytes());
        o.extend(11u32.to_le_bytes());
        o.push(0);
        o.extend(12u32.to_le_bytes());
        o.push(0);
        match parse_spell_dispel_log(&mut paquet(&o), false).unwrap() {
            CombatEvent::Dispel { dispelled, stolen, .. } => assert_eq!((dispelled, stolen), (vec![11, 12], false)),
            autre => panic!("{autre:?}"),
        }
        // LOGEXECUTE : une interruption (68) puis un effet inconnu qui arrete la lecture.
        let mut o = guid_packe(7);
        o.extend(400u32.to_le_bytes());
        o.extend(2u32.to_le_bytes());
        o.extend(68u32.to_le_bytes());
        o.extend(1u32.to_le_bytes());
        o.extend(guid_packe(9));
        o.extend(555u32.to_le_bytes());
        o.extend(3u32.to_le_bytes());
        o.extend(1u32.to_le_bytes());
        o.extend([1, 2, 3]);
        match parse_spell_log_execute(&mut paquet(&o)).unwrap() {
            CombatEvent::LogExecute { spell_id, effets, .. } => {
                assert_eq!(spell_id, 400);
                assert_eq!(effets, vec![EffetExecute::Interruption { cible: 9, sort: 555 }]);
            }
            autre => panic!("{autre:?}"),
        }
        // Paquets tronques : rien.
        assert!(parse_spell_instakill_log(&mut paquet(&[1, 2, 3])).is_none());
        assert!(parse_spell_damage_shield(&mut paquet(&[0; 10])).is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::opcodes;

    /// TSK-568 : forge une charge utile `SMSG_SPELLNONMELEEDAMAGELOG` complète,
    /// dans l'ordre de `Unit::SendSpellNonMeleeDamageLog` (AzerothCore).
    #[allow(clippy::too_many_arguments)] // TSK-1417 : signature conservee, la regrouper serait un refactor hors perimetre
    fn spell_damage_payload(
        victim: u64, attacker: u64, spell_id: u32, damage: u32,
        school_mask: u8, absorbed: u32, resisted: u32, flags: u32,
    ) -> Packet {
        let mut p = Packet::new(opcodes::SMSG_SPELLNONMELEEDAMAGELOG);
        p.write_packed_guid(victim);
        p.write_packed_guid(attacker);
        p.write_u32(spell_id);
        p.write_u32(damage);
        p.write_u32(0); // overkill
        p.write_u8(school_mask);
        p.write_u32(absorbed);
        p.write_u32(resisted);
        p.write_u8(0); // periodicLog
        p.write_u8(0); // inutilisé
        p.write_u32(0); // blocked
        p.write_u32(flags);
        p
    }

    #[test]
    fn spell_damage_log_reads_every_field() {
        // 0x40 = Arcane, l'école de l'Éclat lunaire.
        let mut packet = spell_damage_payload(0xF130_0000_1234, 13, 8921, 9, 0x40, 3, 2, 0);
        match parse_spell_damage_log(&mut packet).expect("doit être lu") {
            CombatEvent::SpellDamage {
                attacker_guid, victim_guid, spell_id, damage, absorbed, resisted, school_mask, crit,
            } => {
                assert_eq!(attacker_guid, 13);
                assert_eq!(victim_guid, 0xF130_0000_1234);
                assert_eq!(spell_id, 8921);
                assert_eq!(damage, 9);
                assert_eq!(absorbed, 3);
                assert_eq!(resisted, 2);
                assert_eq!(school_mask, 0x40);
                assert!(!crit);
            }
            other => panic!("mauvaise variante : {other:?}"),
        }
    }

    /// TSK-746 : fixture bâtie comme le sérialiseur AC (`EnvironmentalDamageLog::Write`).
    fn environmental_payload(victim: u64, kind: u8, amount: u32, resisted: u32, absorbed: u32) -> Packet {
        let mut p = Packet::new(opcodes::SMSG_ENVIRONMENTAL_DAMAGE_LOG);
        p.write_u64(victim);
        p.write_u8(kind);
        p.write_u32(amount);
        p.write_u32(resisted);
        p.write_u32(absorbed);
        p
    }

    #[test]
    fn tsk746_degats_d_environnement_ac_lus_champ_par_champ() {
        // Chute (2) de 137 points, 5 résistés, 11 absorbés : trois valeurs distinctes
        // pour attraper une inversion d'ordre entre résisté et absorbé.
        let mut packet = environmental_payload(0x12, 2, 137, 5, 11);
        match parse_environmental_damage_log(&mut packet).expect("doit être lu") {
            CombatEvent::EnvironmentalDamage { victim_guid, kind, damage, absorbed, resisted } => {
                assert_eq!(victim_guid, 0x12);
                assert_eq!(kind, EnvironmentalDamageKind::Fall);
                assert_eq!((damage, resisted, absorbed), (137, 5, 11));
            }
            autre => panic!("mauvaise variante : {autre:?}"),
        }
    }

    #[test]
    fn tsk746_chaque_type_d_environnement_et_une_valeur_inconnue() {
        for (octet, attendu) in [
            (0, EnvironmentalDamageKind::Exhausted),
            (1, EnvironmentalDamageKind::Drowning),
            (2, EnvironmentalDamageKind::Fall),
            (3, EnvironmentalDamageKind::Lava),
            (4, EnvironmentalDamageKind::Slime),
            (5, EnvironmentalDamageKind::Fire),
            (6, EnvironmentalDamageKind::FallToVoid),
            (42, EnvironmentalDamageKind::Unknown(42)),
        ] {
            let mut packet = environmental_payload(1, octet, 1, 0, 0);
            match parse_environmental_damage_log(&mut packet) {
                Some(CombatEvent::EnvironmentalDamage { kind, .. }) => assert_eq!(kind, attendu, "octet {octet}"),
                autre => panic!("octet {octet} : {autre:?}"),
            }
        }
    }

    #[test]
    fn tsk746_degats_d_environnement_tronques_a_tout_octet_sont_rejetes() {
        let complet = environmental_payload(0x12, 2, 137, 5, 11);
        for coupe in 0..21 {
            let mut p = Packet::new(opcodes::SMSG_ENVIRONMENTAL_DAMAGE_LOG);
            for octet in &complet.data[..coupe] {
                p.write_u8(*octet);
            }
            assert!(parse_environmental_damage_log(&mut p).is_none(), "coupé à {coupe} octets");
        }
    }

    /// Le GUID de la **cible** vient en premier, à l'inverse de la mêlée.
    /// Une inversion produirait des lignes de journal accusant la victime.
    #[test]
    fn spell_damage_log_reads_victim_before_attacker() {
        let mut packet = spell_damage_payload(999, 13, 5176, 1, 0x08, 0, 0, 0);
        match parse_spell_damage_log(&mut packet).expect("doit être lu") {
            CombatEvent::SpellDamage { attacker_guid, victim_guid, .. } => {
                assert_eq!(victim_guid, 999);
                assert_eq!(attacker_guid, 13);
            }
            other => panic!("mauvaise variante : {other:?}"),
        }
    }

    #[test]
    fn spell_damage_log_detects_crit_flag() {
        let mut packet = spell_damage_payload(999, 13, 8921, 18, 0x40, 0, 0, 0x02);
        match parse_spell_damage_log(&mut packet).expect("doit être lu") {
            CombatEvent::SpellDamage { crit, .. } => assert!(crit, "le bit 0x02 signale un coup critique"),
            other => panic!("mauvaise variante : {other:?}"),
        }
    }

    /// S04 du ticket : un montant nul reste un événement valide — une immunité
    /// ou une absorption totale doit produire une ligne, pas le silence qui
    /// était justement le défaut.
    #[test]
    fn spell_damage_log_keeps_zero_damage_events() {
        let mut packet = spell_damage_payload(999, 13, 8921, 0, 0x40, 12, 0, 0);
        match parse_spell_damage_log(&mut packet).expect("un montant nul reste un événement") {
            CombatEvent::SpellDamage { damage, absorbed, .. } => {
                assert_eq!(damage, 0);
                assert_eq!(absorbed, 12);
            }
            other => panic!("mauvaise variante : {other:?}"),
        }
    }

    /// Un paquet tronqué est rejeté : mieux vaut aucune ligne
    /// qu'une ligne au montant faux.
    #[test]
    fn spell_damage_log_rejects_a_truncated_packet() {
        let full = spell_damage_payload(999, 13, 8921, 9, 0x40, 0, 0, 0);
        for cut in 1..full.data.len() {
            let mut packet = Packet::with_data(
                opcodes::SMSG_SPELLNONMELEEDAMAGELOG,
                full.data[..cut].to_vec(),
            );
            assert!(
                parse_spell_damage_log(&mut packet).is_none(),
                "un paquet tronqué à {cut} octets ne doit rien produire"
            );
        }
    }

    /// TSK-569 : ouvre une charge utile `SMSG_PERIODICAURALOG`, à compléter par
    /// autant de blocs d'effet que `count` en annonce.
    fn periodic_header(victim: u64, caster: u64, spell_id: u32, count: u32) -> Packet {
        let mut p = Packet::new(opcodes::SMSG_PERIODICAURALOG);
        p.write_packed_guid(victim);
        p.write_packed_guid(caster);
        p.write_u32(spell_id);
        p.write_u32(count);
        p
    }

    fn periodic_damage_effect(p: &mut Packet, aura_type: u32, damage: u32, school: u32, absorbed: u32, resisted: u32, crit: bool) {
        p.write_u32(aura_type);
        p.write_u32(damage);
        p.write_u32(0); // overkill
        p.write_u32(school);
        p.write_u32(absorbed);
        p.write_u32(resisted);
        p.write_u8(u8::from(crit));
    }

    #[test]
    fn periodic_aura_log_reads_a_damage_tick() {
        let mut packet = periodic_header(0xF130_0000_1234, 13, 8921, 1);
        periodic_damage_effect(&mut packet, 3, 7, 0x40, 2, 1, false);
        let events = parse_periodic_aura_log(&mut packet);
        assert_eq!(events.len(), 1);
        match &events[0] {
            CombatEvent::PeriodicDamage {
                caster_guid, victim_guid, spell_id, damage, absorbed, resisted, school_mask, crit,
            } => {
                assert_eq!(*caster_guid, 13);
                assert_eq!(*victim_guid, 0xF130_0000_1234);
                assert_eq!(*spell_id, 8921);
                assert_eq!(*damage, 7);
                assert_eq!(*absorbed, 2);
                assert_eq!(*resisted, 1);
                assert_eq!(*school_mask, 0x40);
                assert!(!crit);
            }
            other => panic!("mauvaise variante : {other:?}"),
        }
    }

    #[test]
    fn periodic_aura_log_reads_a_heal_tick() {
        let mut packet = periodic_header(13, 13, 774, 1);
        packet.write_u32(8); // PERIODIC_HEAL
        packet.write_u32(120);
        packet.write_u32(40); // surplus
        packet.write_u32(0);
        packet.write_u8(1);
        let events = parse_periodic_aura_log(&mut packet);
        assert_eq!(events.len(), 1);
        match &events[0] {
            CombatEvent::PeriodicHeal { spell_id, heal, absorbed, crit, .. } => {
                assert_eq!(*spell_id, 774);
                // `heal` est le montant brut : le surplus de 40 ne s'en retire pas.
                assert_eq!(*heal, 120);
                assert_eq!(*absorbed, 0);
                assert!(crit);
            }
            other => panic!("mauvaise variante : {other:?}"),
        }
    }

    /// Le type d'aura occupe un `uint32`. En lire un seul octet laisserait trois
    /// zéros devant le montant (`SendPeriodicAuraLog` écrit un `uint32`).
    #[test]
    fn periodic_aura_log_reads_the_aura_type_as_u32() {
        let mut packet = periodic_header(999, 13, 8921, 1);
        periodic_damage_effect(&mut packet, 3, 7, 0x40, 0, 0, false);
        match &parse_periodic_aura_log(&mut packet)[0] {
            CombatEvent::PeriodicDamage { damage, .. } => assert_eq!(*damage, 7),
            other => panic!("mauvaise variante : {other:?}"),
        }
    }

    /// Un paquet peut mêler plusieurs effets : ceux qui touchent une ressource
    /// sont lus pour rester aligné, sans produire d'événement.
    #[test]
    fn periodic_aura_log_skips_power_effects_but_stays_aligned() {
        let mut packet = periodic_header(999, 13, 8921, 3);
        packet.write_u32(24); // PERIODIC_ENERGIZE
        packet.write_u32(0); // type de ressource
        packet.write_u32(50); // montant
        packet.write_u32(64); // PERIODIC_MANA_LEECH
        packet.write_u32(0);
        packet.write_u32(30);
        packet.write_f32(1.0);
        periodic_damage_effect(&mut packet, 89, 11, 0x40, 0, 0, true);

        let events = parse_periodic_aura_log(&mut packet);
        assert_eq!(events.len(), 1, "seul l'effet de dégâts produit une ligne");
        match &events[0] {
            CombatEvent::PeriodicDamage { damage, crit, .. } => {
                assert_eq!(*damage, 11, "l'effet de dégâts reste correctement aligné");
                assert!(crit);
            }
            other => panic!("mauvaise variante : {other:?}"),
        }
    }

    /// Un type d'aura inconnu est de taille inconnue : on s'arrête là plutôt que
    /// de lire de travers ce qui suit.
    #[test]
    fn periodic_aura_log_stops_on_an_unknown_aura_type() {
        let mut packet = periodic_header(999, 13, 8921, 2);
        packet.write_u32(4242); // type inconnu
        periodic_damage_effect(&mut packet, 3, 7, 0x40, 0, 0, false);
        assert!(parse_periodic_aura_log(&mut packet).is_empty());
    }

    #[test]
    fn periodic_aura_log_rejects_an_absurd_effect_count() {
        let mut packet = periodic_header(999, 13, 8921, MAX_SPELL_EFFECTS + 1);
        periodic_damage_effect(&mut packet, 3, 7, 0x40, 0, 0, false);
        assert!(parse_periodic_aura_log(&mut packet).is_empty());
    }

    /// Un paquet tronqué ne doit jamais produire de ligne au montant faux : les
    /// effets déjà lus en entier restent acquis, le reste est abandonné.
    #[test]
    fn periodic_aura_log_tolerates_truncation() {
        let mut full = periodic_header(999, 13, 8921, 2);
        periodic_damage_effect(&mut full, 3, 7, 0x40, 0, 0, false);
        periodic_damage_effect(&mut full, 3, 9, 0x40, 0, 0, false);
        for cut in 0..full.data.len() {
            let mut packet =
                Packet::with_data(opcodes::SMSG_PERIODICAURALOG, full.data[..cut].to_vec());
            let events = parse_periodic_aura_log(&mut packet);
            assert!(events.len() <= 2, "une troncature ne peut pas créer d'effet");
            for event in &events {
                match event {
                    CombatEvent::PeriodicDamage { damage, .. } => {
                        assert!(*damage == 7 || *damage == 9, "montant inventé : {damage}");
                    }
                    other => panic!("mauvaise variante : {other:?}"),
                }
            }
        }
    }

    #[test]
    fn attack_start_roundtrip() {
        let mut data = Vec::new();
        data.extend_from_slice(&0x1122334455667788u64.to_le_bytes());
        data.extend_from_slice(&0x99AABBCCDDEEFF00u64.to_le_bytes());
        let packet = Packet::with_data(opcodes::SMSG_ATTACKSTART, data);
        let ev = parse_attack_start(packet).expect("parses");
        match ev {
            CombatEvent::AttackStart { attacker_guid, victim_guid } => {
                assert_eq!(attacker_guid, 0x1122334455667788);
                assert_eq!(victim_guid, 0x99AABBCCDDEEFF00);
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn attack_stop_roundtrip() {
        // Packed GUID with all 8 bytes present: mask 0xFF then the 8 raw bytes.
        let mut data = vec![0xFFu8];
        data.extend_from_slice(&0x1122334455667788u64.to_le_bytes());
        data.push(0xFFu8);
        data.extend_from_slice(&0x99AABBCCDDEEFF00u64.to_le_bytes());
        let packet = Packet::with_data(opcodes::SMSG_ATTACKSTOP, data);
        let ev = parse_attack_stop(packet).expect("parses");
        match ev {
            CombatEvent::AttackStop { attacker_guid, victim_guid } => {
                assert_eq!(attacker_guid, 0x1122334455667788);
                assert_eq!(victim_guid, 0x99AABBCCDDEEFF00);
            }
            _ => panic!("wrong variant"),
        }
    }

    /// TSK-920 : ATTACKSTOP sans victime (AzerothCore) : attaquant seul, pas de lecture hors du paquet.
    #[test]
    fn attack_stop_sans_victime_ne_lit_pas_au_dela() {
        let mut data = vec![0b0011_1111u8];
        data.extend_from_slice(&[1, 2, 3, 4, 5, 6]);
        let mut packet = Packet::with_data(opcodes::SMSG_ATTACKSTOP, data);
        let attacker = packet.read_packed_guid();
        let packet_entier = {
            let mut d = vec![0b0011_1111u8];
            d.extend_from_slice(&[1, 2, 3, 4, 5, 6]);
            Packet::with_data(opcodes::SMSG_ATTACKSTOP, d)
        };
        match parse_attack_stop(packet_entier) {
            Some(CombatEvent::AttackStop { attacker_guid, victim_guid }) => {
                assert_eq!((attacker_guid, victim_guid), (attacker, 0));
            }
            _ => panic!("AttackStop attendu"),
        }
        // Le meme paquet relu par l'ancienne methode depassait la fin.
        let _ = packet.read_packed_guid();
        assert!(packet.est_tronque(), "temoin : lire une victime absente tronque le paquet");
    }

    #[test]
    fn attacker_state_update_roundtrip() {
        let mut data = Vec::new();
        data.extend_from_slice(&HITINFO_CRIT.to_le_bytes());
        data.push(0xFFu8);
        data.extend_from_slice(&0x1122334455667788u64.to_le_bytes());
        data.push(0xFFu8);
        data.extend_from_slice(&0x99AABBCCDDEEFF00u64.to_le_bytes());
        data.extend_from_slice(&1234u32.to_le_bytes()); // total_damage
        data.extend_from_slice(&0u32.to_le_bytes()); // overkill
        let mut packet = Packet::with_data(opcodes::SMSG_ATTACKERSTATEUPDATE, data);
        let ev = parse_attacker_state_update(&mut packet).expect("parses");
        match ev {
            CombatEvent::Damage { attacker_guid, victim_guid, total_damage, crit, miss } => {
                assert_eq!(attacker_guid, 0x1122334455667788);
                assert_eq!(victim_guid, 0x99AABBCCDDEEFF00);
                assert_eq!(total_damage, 1234);
                assert!(crit);
                assert!(!miss);
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn spell_start_roundtrip() {
        let mut data = vec![0xFFu8];
        data.extend_from_slice(&0x1122334455667788u64.to_le_bytes());
        data.push(0xFFu8);
        data.extend_from_slice(&0x1122334455667788u64.to_le_bytes());
        data.push(1); // cast_count
        data.extend_from_slice(&133u32.to_le_bytes()); // spell_id
        data.extend_from_slice(&0u32.to_le_bytes()); // cast_flags
        data.extend_from_slice(&2500u32.to_le_bytes()); // cast_time
        data.extend_from_slice(&0u32.to_le_bytes()); // self targets
        let mut packet = Packet::with_data(opcodes::SMSG_SPELL_START, data);
        let ev = parse_spell_start(&mut packet).expect("parses");
        match ev {
            CombatEvent::SpellStart { caster_guid, spell_id, cast_time, .. } => {
                assert_eq!(caster_guid, 0x1122334455667788);
                assert_eq!(spell_id, 133);
                assert_eq!(cast_time, 2500);
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn spell_go_roundtrip() {
        let mut data = vec![0xFFu8];
        data.extend_from_slice(&0x1122334455667788u64.to_le_bytes());
        data.push(0xFFu8);
        data.extend_from_slice(&0x1122334455667788u64.to_le_bytes());
        data.push(1); // cast_count
        data.extend_from_slice(&133u32.to_le_bytes()); // spell_id
        data.extend_from_slice(&0u32.to_le_bytes()); // cast_flags
        data.extend_from_slice(&123u32.to_le_bytes()); // timestamp
        data.extend_from_slice(&[0, 0]); // hit/miss counts
        data.extend_from_slice(&0u32.to_le_bytes()); // self targets
        let mut packet = Packet::with_data(opcodes::SMSG_SPELL_GO, data);
        let ev = parse_spell_go(&mut packet).expect("parses");
        match ev {
            CombatEvent::SpellGo { caster_guid, spell_id, .. } => {
                assert_eq!(caster_guid, 0x1122334455667788);
                assert_eq!(spell_id, 133);
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn cast_failed_roundtrip() {
        let mut data = vec![1u8]; // cast_count
        data.extend_from_slice(&8921u32.to_le_bytes()); // spell_id
        data.push(67); // result = SPELL_FAILED_NOT_READY
        let mut packet = Packet::with_data(opcodes::SMSG_CAST_FAILED, data);
        let ev = parse_cast_failed(&mut packet).expect("parses");
        match ev {
            CombatEvent::CastFailed { spell_id, result, args } => {
                assert_eq!(spell_id, 8921);
                assert_eq!(result, 67);
                assert_eq!(args, [0, 0]);
            }
            _ => panic!("wrong variant"),
        }
    }

    /// TSK-547 : « Requires Forge » porte le lieu (3) ; un refus de composant sans argument reste lisible.
    #[test]
    fn cast_failed_lit_le_lieu_requis() {
        let mut data = vec![1u8];
        data.extend_from_slice(&2657u32.to_le_bytes());
        data.push(102);
        data.extend_from_slice(&3u32.to_le_bytes());
        let ev = parse_cast_failed(&mut Packet::with_data(opcodes::SMSG_CAST_FAILED, data)).expect("lu");
        assert!(matches!(ev, CombatEvent::CastFailed { spell_id: 2657, result: 102, args: [3, 0] }));
        let mut data = vec![1u8];
        data.extend_from_slice(&3275u32.to_le_bytes());
        data.push(100);
        let ev = parse_cast_failed(&mut Packet::with_data(opcodes::SMSG_CAST_FAILED, data)).expect("lu");
        assert!(matches!(ev, CombatEvent::CastFailed { result: 100, args: [0, 0], .. }));
    }

    /// TSK-1091 : Shield Wall (871) refuse sans bouclier porte classe 4 et masque 0x40 ;
    /// une erreur personnalisee porte son numero.
    #[test]
    fn tsk1091_cast_failed_lit_l_objet_a_equiper_et_l_erreur_personnalisee() {
        let mut data = vec![1u8];
        data.extend_from_slice(&871u32.to_le_bytes());
        data.push(29);
        data.extend_from_slice(&4u32.to_le_bytes());
        data.extend_from_slice(&0x40u32.to_le_bytes());
        let ev = parse_cast_failed(&mut Packet::with_data(opcodes::SMSG_CAST_FAILED, data)).expect("lu");
        assert!(matches!(ev, CombatEvent::CastFailed { spell_id: 871, result: 29, args: [4, 0x40] }));
        let mut data = vec![1u8];
        data.extend_from_slice(&49206u32.to_le_bytes());
        data.push(172);
        data.extend_from_slice(&10u32.to_le_bytes());
        let ev = parse_cast_failed(&mut Packet::with_data(opcodes::SMSG_CAST_FAILED, data)).expect("lu");
        assert!(matches!(ev, CombatEvent::CastFailed { result: 172, args: [10, 0], .. }));
    }

    #[test]
    fn cast_failed_too_short_returns_none() {
        let packet = Packet::with_data(opcodes::SMSG_CAST_FAILED, vec![1u8, 2, 3]);
        let mut packet = packet;
        assert!(parse_cast_failed(&mut packet).is_none());
    }
}

#[cfg(test)]
mod target_regressions {
    use super::*;
    fn header() -> Packet {
        let mut p = Packet::new(0);
        p.write_packed_guid(0xAA); // item caster
        p.write_packed_guid(0xBB); // actual unit caster
        p.write_u8(7); p.write_u32(133); p.write_u32(0); p.write_u32(1234);
        p
    }
    fn full_go() -> Packet {
        let mut p = header();
        p.write_u8(2); p.write_u64(0x112233); p.write_u64(0x445566);
        p.write_u8(1); p.write_u64(0x778899); p.write_u8(11); p.write_u8(2);
        p.write_u32(0x2 | 0x20 | 0x40);
        p.write_packed_guid(0x112233);
        p.write_packed_guid(0); p.write_f32(10.0); p.write_f32(20.0); p.write_f32(30.0);
        p.write_packed_guid(0x55); p.write_f32(40.0); p.write_f32(50.0); p.write_f32(60.0);
        p
    }
    #[test]
    fn go_keeps_unit_caster_hits_reflection_and_transport_coordinates() {
        let CombatEvent::SpellGo { caster_guid, cast_count, timestamp, targets, hits, misses, .. } =
            parse_spell_go(&mut full_go()).unwrap() else { panic!() };
        assert_eq!((caster_guid, cast_count, timestamp), (0xBB, 7, 1234));
        assert_eq!(hits, vec![0x112233, 0x445566]);
        assert_eq!(misses, vec![SpellMiss { target: 0x778899, reason: 11, reflect_result: Some(2) }]);
        assert_eq!(targets.object, Some(0x112233));
        assert_eq!(targets.source.unwrap().position, [10.0, 20.0, 30.0]);
        assert_eq!(targets.destination.unwrap(), SpellLocation { transport: 0x55, position: [40.0, 50.0, 60.0] });
    }
    #[test]
    fn every_truncated_go_prefix_is_rejected_without_inventing_a_target() {
        let data = full_go().data;
        for n in 0..data.len() {
            let mut p = Packet::with_data(0, data[..n].to_vec());
            assert!(parse_spell_go(&mut p).is_none(), "accepted prefix {n}");
        }
    }
    #[test]
    fn start_preserves_explicit_target_and_rejects_truncation() {
        let mut p = header(); p.write_u32(2); p.write_packed_guid(0x1234);
        let data = p.data.clone();
        let CombatEvent::SpellStart { targets, cast_time, .. } = parse_spell_start(&mut p).unwrap() else { panic!() };
        assert_eq!(targets.object, Some(0x1234)); assert_eq!(cast_time, 1234);
        for n in 0..data.len() {
            assert!(parse_spell_start(&mut Packet::with_data(0, data[..n].to_vec())).is_none());
        }
    }
    #[test]
    fn self_targets_are_explicit_and_nonfinite_destinations_are_rejected() {
        let mut p = header(); p.write_u32(0);
        let CombatEvent::SpellStart { targets, .. } = parse_spell_start(&mut p).unwrap() else { panic!() };
        assert_eq!(targets, SpellCastTargets::default());
        let mut p = header(); p.write_u32(0x40); p.write_packed_guid(0);
        p.write_f32(f32::NAN); p.write_f32(0.0); p.write_f32(0.0);
        assert!(parse_spell_start(&mut p).is_none());
    }

    // TSK-984 lot C.
    #[test]
    fn les_opcodes_de_combat_divers_se_lisent_et_refusent_les_troncatures() {
        let lire = |op: u16, ecrire: &dyn Fn(&mut Packet)| {
            let mut p = Packet::new(op);
            ecrire(&mut p);
            let octets = p.data.clone();
            let e = parse_combat_divers(op, &mut p);
            // Toute troncature est refusee (sauf les listes ouvertes et les opcodes sans corps).
            if !octets.is_empty() && !matches!(op, opcodes::SMSG_SPELLBREAKLOG | opcodes::SMSG_DISPEL_FAILED | opcodes::SMSG_BREAK_TARGET | opcodes::SMSG_CLEAR_TARGET) {
                assert!(parse_combat_divers(op, &mut Packet::with_data(op, octets[..octets.len() - 1].to_vec())).is_none(), "0x{op:X} tronque");
            }
            e
        };
        assert!(matches!(
            lire(opcodes::SMSG_SPELL_FAILED_OTHER, &|p| { p.write_packed_guid(0xF130_0000_0006_0001); p.write_u8(2); p.write_u32(133); p.write_u8(28); }),
            Some(CombatEvent::SpellFailure { caster_guid: 0xF130_0000_0006_0001, cast_count: 2, spell_id: 133, result: 28, autres: true })
        ));
        assert!(matches!(lire(opcodes::SMSG_SPELL_DELAYED, &|p| { p.write_packed_guid(7); p.write_u32(500); }), Some(CombatEvent::SpellDelayed { caster_guid: 7, delai_ms: 500 })));
        assert!(matches!(lire(opcodes::SMSG_CANCEL_AUTO_REPEAT, &|p| p.write_packed_guid(7)), Some(CombatEvent::AutoRepeatAnnule { guid: 7 })));
        assert!(matches!(
            lire(opcodes::SMSG_TOTEM_CREATED, &|p| { p.write_u8(1); p.write_u64(0xF130_0000_0010_0001); p.write_u32(60_000); p.write_u32(3599); }),
            Some(CombatEvent::TotemCreated { emplacement: 1, duree_ms: 60_000, spell_id: 3599, .. })
        ));
        assert!(matches!(lire(opcodes::SMSG_PLAY_SPELL_IMPACT, &|p| { p.write_u64(7); p.write_u32(422); }), Some(CombatEvent::VisuelDeSort { guid: 7, kit: 422, impact: true })));
        assert!(matches!(
            lire(opcodes::SMSG_SPELLORDAMAGE_IMMUNE, &|p| { p.write_u64(1); p.write_u64(2); p.write_u32(116); p.write_u8(0); }),
            Some(CombatEvent::Immune { caster_guid: 1, victim_guid: 2, spell_id: 116, physique: false })
        ));
        assert!(matches!(lire(opcodes::SMSG_PROCRESIST, &|p| { p.write_u64(1); p.write_u64(2); p.write_u32(116); p.write_u8(0); }), Some(CombatEvent::Resiste { proc: true, spell_id: 116, .. })));
        assert!(matches!(lire(opcodes::SMSG_AI_REACTION, &|p| { p.write_u64(9); p.write_u32(2); }), Some(CombatEvent::AiReaction { guid: 9, reaction: 2 })));
        assert!(matches!(lire(opcodes::SMSG_CLEAR_TARGET, &|p| p.write_u64(9)), Some(CombatEvent::CibleRompue { guid: 9, effacee: true })));
        assert!(matches!(lire(opcodes::SMSG_BREAK_TARGET, &|p| p.write_packed_guid(9)), Some(CombatEvent::CibleRompue { guid: 9, effacee: false })));
        assert!(matches!(lire(opcodes::SMSG_ATTACKSWING_BADFACING, &|_| {}), Some(CombatEvent::ErreurDeFrappe(ErreurDeFrappe::MauvaiseDirection))));
        assert_eq!(ErreurDeFrappe::TropLoin.chaine_du_client(), "ERR_BADATTACKPOS");
        assert!(matches!(lire(opcodes::SMSG_PARTYKILLLOG, &|p| { p.write_u64(1); p.write_u64(2); }), Some(CombatEvent::PartyKill { tueur: 1, victime: 2 })));
        match lire(opcodes::SMSG_DISPEL_FAILED, &|p| { p.write_u64(1); p.write_u64(2); p.write_u32(527); p.write_u32(12544); p.write_u32(168); }) {
            Some(CombatEvent::DispelFailed { spell_id: 527, sorts, .. }) => assert_eq!(sorts, vec![12544, 168]),
            autre => panic!("{autre:?}"),
        }
        assert!(parse_combat_divers(opcodes::SMSG_DISPEL_FAILED, &mut Packet::with_data(0, vec![0; 19])).is_none());
    }
}
