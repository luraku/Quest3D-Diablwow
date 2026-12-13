//! TSK-280 : Architecture Unifiée du Pipeline des Mécaniques de Sorts (SpellMechanicsPipeline)
//! Fournit une classification automatique de tous les sorts en archétypes de comportement
//! et un pipeline générique d'exécution et de rendu 3D découplé.

use bevy::prelude::*;

use quest3d_net::world::WorldCommand;

use crate::combat_target::CurrentTarget;
use crate::net_entities::{CombatLog, CombatLogKind, NameCache};
use crate::net_movement::{WorldConnection, WorldStatus, WorldStatusRes};

// -----------------------------------------------------------------------------
// Réexportation des Types Métier & VFX Purs (DEC-022 / TSK-412 / TSK-415)
// -----------------------------------------------------------------------------
pub use quest3d_combat::*;
pub use quest3d_vfx::*;

/// TSK-503 : état réseau d'une canalisation de sort en cours (`MSG_CHANNEL_START`/
/// `MSG_CHANNEL_UPDATE`), indexé par GUID du lanceur. Remplace les durées locales
/// arbitraires (ex. `GroundAoeAreaFx` fixée à 8s pour toute zone au sol) par la
/// durée réelle communiquée par le serveur, et permet de détecter la fin d'une
/// canalisation (naturelle ou interrompue) sans dépendre d'un timer local.
#[derive(Debug, Clone, Copy)]
pub struct ChannelState {
    pub spell_id: u32,
    pub duration_ms: u32,
    pub remaining_ms: u32,
}

#[derive(Resource, Default)]
pub struct ActiveChannels(pub std::collections::HashMap<u64, ChannelState>);

impl ActiveChannels {
    /// Durée restante (en secondes) de la canalisation `spell_id` du lanceur `caster_guid`,
    /// si elle est bien en cours -- `None` si le sort n'est pas (ou plus) canalisé par ce
    /// lanceur (repli attendu côté appelant sur une durée locale par défaut).
    pub fn remaining_secs(&self, caster_guid: u64, spell_id: u32) -> Option<f32> {
        self.0.get(&caster_guid)
            .filter(|state| state.spell_id == spell_id)
            .map(|state| state.remaining_ms as f32 / 1000.0)
    }
}

/// TSK-984 suite : tir automatique du joueur (Tir automatique, Tir de baguette, Lancer). Pose a
/// la confirmation du serveur (`SMSG_SPELL_GO` du sort), retire sur `SMSG_CANCEL_AUTO_REPEAT`,
/// un echec du sort, ou un second clic sur sa case (qui envoie `CMSG_CANCEL_AUTO_REPEAT_SPELL`).
/// `annonce` : ce que Lua sait deja (`START_AUTOREPEAT_SPELL` / `STOP_AUTOREPEAT_SPELL`).
#[derive(Resource, Default, Clone, Debug, PartialEq, Eq)]
pub struct TirAutomatique {
    pub sort: Option<u32>,
    pub annonce: Option<u32>,
}

/// TSK-384 : Gestion des temps de recharge des sorts et Global Cooldown (GCD)
#[derive(Resource, Default, Clone)]
pub struct SpellCooldowns(pub SpellCooldownTracker);

/// TSK-781 -- temps de recharge des sorts, lus dans `Spell.dbc` du client (le serveur n'annonce pas la
/// recharge d'un sort lance depuis un objet : le client la connait par sa base, comme le jeu d'origine).
/// Colonnes mesurees (3.3.5a, 234 colonnes) : 29 `RecoveryTime`, 30 `CategoryRecoveryTime` (ms) ;
/// la pierre de foyer (8690) y vaut 1 800 000, les teleportations de mage 0.
/// TSK-802 : seconde table, la recharge globale de chaque sort (colonnes 205
/// `StartRecoveryCategory`, 206 `StartRecoveryTime`) ; un sort absent n'en declenche aucune.
#[derive(Resource, Default)]
pub struct RechargesDuClient(pub std::collections::HashMap<u32, u32>, pub std::collections::HashMap<u32, RechargeGlobaleDuSort>);

/// TSK-802 : recharge globale d'un sort, telle que le client 3.3.5a la tire de `Spell.dbc`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RechargeGlobaleDuSort {
    /// `StartRecoveryTime` (ms).
    pub ms: u32,
    /// La hate d'incantation la raccourcit : categorie 133, ni frappe de melee ni tir a distance
    /// (`DmgClass` 2/3, colonne 213), ni `SPELL_ATTR0_REQ_AMMO` (0x2) ni `SPELL_ATTR0_ABILITY` (0x10).
    pub hate: bool,
}

/// Bornes de la recharge globale (`MIN_GCD`/`MAX_GCD` du serveur, en ms).
const RECHARGE_GLOBALE_MIN_MS: u32 = 1000;
const RECHARGE_GLOBALE_MAX_MS: u32 = 1500;

impl RechargeGlobaleDuSort {
    /// Ligne de `Spell.dbc` -> recharge globale (`None` : le sort n'en declenche pas).
    pub fn depuis_colonnes(categorie: u32, ms: u32, attributs: u32, classe_de_degats: u32) -> Option<Self> {
        if categorie == 0 || ms == 0 {
            return None;
        }
        let melee_ou_distance = matches!(classe_de_degats, 2 | 3) || attributs & (0x2 | 0x10) != 0;
        Some(Self { ms, hate: categorie == 133 && !melee_ou_distance })
    }

    /// Duree en secondes, comme `Spell::TriggerGlobalCooldown` : la hate (`UNIT_MOD_CAST_SPEED`,
    /// facteur < 1) ne s'applique qu'entre 1 et 1,5 s, et le resultat reste dans ces bornes.
    pub fn secondes(self, mod_cast_speed: Option<f32>) -> f32 {
        let mut ms = self.ms as f32;
        if (RECHARGE_GLOBALE_MIN_MS..=RECHARGE_GLOBALE_MAX_MS).contains(&self.ms) {
            if self.hate && self.ms > RECHARGE_GLOBALE_MIN_MS {
                let facteur = mod_cast_speed.filter(|f| f.is_finite() && *f > 0.0).unwrap_or(1.0);
                ms *= facteur;
            }
            ms = ms.clamp(RECHARGE_GLOBALE_MIN_MS as f32, RECHARGE_GLOBALE_MAX_MS as f32);
        }
        ms / 1000.0
    }
}

impl RechargesDuClient {
    pub fn load(mpq: &quest3d_mpq::MpqSet) -> Self {
        let mut t = std::collections::HashMap::new();
        let Some(dbc) = mpq.read(r"DBFilesClient\Spell.dbc").and_then(|o| quest3d_formats::dbc::DbcTable::parse(&o).ok()) else {
            return Self(t, Default::default());
        };
        if dbc.field_count < 234 {
            // Disposition d'une autre version : les colonnes 29 et 30 ne sont pas garanties.
            return Self(t, Default::default());
        }
        let mut globales = std::collections::HashMap::new();
        for i in 0..dbc.record_count {
            let Some(r) = dbc.get_row_by_index(i) else { continue };
            let ms = r.get_u32(29).max(r.get_u32(30));
            if ms > 0 {
                t.insert(r.get_u32(0), ms);
            }
            if let Some(g) = RechargeGlobaleDuSort::depuis_colonnes(r.get_u32(205), r.get_u32(206), r.get_u32(4), r.get_u32(213)) {
                globales.insert(r.get_u32(0), g);
            }
        }
        info!("TSK-781: {} sorts a temps de recharge lus dans Spell.dbc ({} a recharge globale, TSK-802)", t.len(), globales.len());
        Self(t, globales)
    }

    /// Recharge en secondes (0 si aucune).
    pub fn secondes(&self, spell_id: u32) -> f32 {
        self.0.get(&spell_id).map_or(0.0, |ms| *ms as f32 / 1000.0)
    }

    /// TSK-802 : recharge globale du sort en secondes (0 : aucune). Sans table lue (`Spell.dbc`
    /// absent ou d'une autre version), 1,5 s comme avant.
    pub fn recharge_globale(&self, spell_id: u32, mod_cast_speed: Option<f32>) -> f32 {
        if self.1.is_empty() {
            return RECHARGE_GLOBALE_MAX_MS as f32 / 1000.0;
        }
        self.1.get(&spell_id).map_or(0.0, |g| g.secondes(mod_cast_speed))
    }
}

/// TSK-802 : lance la recharge globale du joueur pour `spell_id` (duree par sort et hate).
pub fn declencher_recharge_globale(recharges: &mut SpellCooldowns, table: Option<&RechargesDuClient>, spell_id: u32, mod_cast_speed: Option<f32>) {
    if spell_id == 6603 {
        return;
    }
    let secondes = table.map_or(RECHARGE_GLOBALE_MAX_MS as f32 / 1000.0, |t| t.recharge_globale(spell_id, mod_cast_speed));
    if secondes > 0.05 {
        recharges.gcd = secondes;
        recharges.gcd_total = secondes;
    }
}

impl std::ops::Deref for SpellCooldowns {
    type Target = SpellCooldownTracker;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for SpellCooldowns {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl SpellCooldowns {
    pub fn trigger_cooldown(&mut self, spell_id: u32, duration_sec: f32, trigger_gcd: bool) {
        self.0.trigger_cooldown(spell_id, duration_sec, trigger_gcd);
    }

    pub fn get_remaining(&self, spell_id: u32) -> Option<(f32, f32)> {
        self.0.get_remaining(spell_id)
    }

    pub fn is_on_cooldown(&self, spell_id: u32) -> bool {
        self.0.is_on_cooldown(spell_id)
    }

    pub fn trigger_flash(&mut self, bar_idx: usize, slot_idx: usize) {
        self.0.trigger_flash(bar_idx, slot_idx);
    }
}

/// Système de mise à jour des cooldowns à chaque tick
pub fn update_spell_cooldowns_system(
    time: Res<Time>,
    mut cooldowns: ResMut<SpellCooldowns>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("update_spell_cooldowns_system");
    cooldowns.0.tick(time.delta_secs());
}

// -----------------------------------------------------------------------------
// État & Systèmes de Camouflage (TSK-273), Visée Sol (TSK-275) & Téléportations/Cast (TSK-276)
// -----------------------------------------------------------------------------

/// TSK-273 : État du mode camouflage / furtivité du joueur local
#[derive(Resource, Default, Clone)]
pub struct LocalPlayerStealth {
    pub is_stealthed: bool,
    pub previous_filter: Option<crate::settings::GraphicFilterMode>,
}

/// TSK-275 : Marqueur de l'entité réticule 3D projetée au sol
#[derive(Component)]
pub struct GroundTargetingDecal;

/// TSK-275 : État du mode visée de sort de zone au sol (AOE Decal)
#[derive(Resource, Clone)]
pub struct GroundTargetingState {
    pub is_active: bool,
    pub spell_id: u32,
    pub radius: f32,
    pub max_range: f32,
    pub current_hit: Option<Vec3>,
    pub is_in_range: bool,
}

impl Default for GroundTargetingState {
    fn default() -> Self {
        Self {
            is_active: false,
            spell_id: 0,
            radius: 8.0,
            max_range: 30.0,
            current_hit: None,
            is_in_range: false,
        }
    }
}

/// TSK-276 : État de la barre d'incantation et canalisation du joueur local
#[derive(Resource, Clone, Default)]
pub struct PlayerCastingState {
    pub is_casting: bool,
    pub spell_id: u32,
    pub spell_name: String,
    pub cast_time: f32,
    pub elapsed: f32,
    pub interruptible_on_move: bool,
    pub start_pos: Vec3,
    pub is_hearthstone: bool,
    pub is_group_portal: bool,
    /// TSK-613 : fins d'incantation anormales a relayer au Lua (`UNIT_SPELLCAST_FAILED`,
    /// `_FAILED_QUIET`, `_INTERRUPTED`), videes par `sync_lua_casting_bar_system` avant le `STOP`.
    pub fins: Vec<FinIncantation>,
    /// TSK-613 : sort dont le client a deja signale l'interruption (deplacement, Echap) ; le
    /// `SMSG_SPELL_FAILURE` qui la confirme ne la signale pas une seconde fois.
    pub interruption_locale: Option<u32>,
}

/// TSK-613 : evenement Lua d'une fin d'incantation anormale (client 3.3.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotifFin {
    /// `SMSG_CAST_FAILED` : `UNIT_SPELLCAST_FAILED`.
    Echec,
    /// `SMSG_CAST_FAILED` avec `SPELL_FAILED_DONT_REPORT` (27) : `UNIT_SPELLCAST_FAILED_QUIET`.
    EchecSilencieux,
    /// `SMSG_SPELL_FAILURE`, deplacement, `SpellStopCasting` : `UNIT_SPELLCAST_INTERRUPTED`.
    Interruption,
}

impl MotifFin {
    pub fn evenement(self) -> &'static str {
        match self {
            MotifFin::Echec => "UNIT_SPELLCAST_FAILED",
            MotifFin::EchecSilencieux => "UNIT_SPELLCAST_FAILED_QUIET",
            MotifFin::Interruption => "UNIT_SPELLCAST_INTERRUPTED",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FinIncantation {
    pub motif: MotifFin,
    pub spell_id: u32,
    pub nom: String,
}

impl PlayerCastingState {
    /// TSK-613 : le client interrompt lui-meme l'incantation en cours (deplacement, Echap).
    pub fn interrompre_localement(&mut self) {
        if !self.is_casting {
            return;
        }
        self.is_casting = false;
        self.interruption_locale = Some(self.spell_id);
        self.fins.push(FinIncantation { motif: MotifFin::Interruption, spell_id: self.spell_id, nom: self.spell_name.clone() });
    }

    /// TSK-613 : `SMSG_SPELL_FAILURE` du joueur (interruption confirmee ou decidee par le serveur).
    /// Rend vrai si l'interruption porte sur l'incantation suivie (en cours ou annulee par le client).
    pub fn interruption_serveur(&mut self, spell_id: u32, nom: impl FnOnce() -> String) -> bool {
        let en_cours = self.is_casting && self.spell_id == spell_id;
        if self.interruption_locale.take() == Some(spell_id) && !en_cours {
            return true;
        }
        let nom = if self.spell_id == spell_id && !self.spell_name.is_empty() { self.spell_name.clone() } else { nom() };
        self.is_casting &= !en_cours;
        self.fins.push(FinIncantation { motif: MotifFin::Interruption, spell_id, nom });
        if self.fins.len() > 32 {
            self.fins.remove(0);
        }
        en_cours
    }

    /// TSK-607 : `SMSG_SPELL_FAILURE` (`autres` faux) ou `SMSG_SPELL_FAILED_OTHER` (`autres` vrai) dont
    /// le joueur local est le lanceur. AzerothCore (`Spell::SendInterrupted`) envoie les deux au lanceur
    /// pour la meme interruption : seule la premiere est la sienne, la copie « autres » sert aux
    /// temoins (plaques de nom). Sans ce tri, `UNIT_SPELLCAST_INTERRUPTED` partait deux fois.
    /// `None` : paquet ignore ; sinon le retour de [`Self::interruption_serveur`].
    pub fn fin_annoncee_par_le_serveur(&mut self, spell_id: u32, autres: bool, nom: impl FnOnce() -> String) -> Option<bool> {
        if autres {
            return None;
        }
        Some(self.interruption_serveur(spell_id, nom))
    }

    /// TSK-613 : `SMSG_CAST_FAILED` du joueur (sort refuse, en cours ou instantane).
    pub fn echec_serveur(&mut self, spell_id: u32, result: u8, nom: impl FnOnce() -> String) {
        let nom = if self.spell_id == spell_id && !self.spell_name.is_empty() { self.spell_name.clone() } else { nom() };
        if self.is_casting && self.spell_id == spell_id {
            self.is_casting = false;
        }
        let motif = if result == 27 { MotifFin::EchecSilencieux } else { MotifFin::Echec };
        self.fins.push(FinIncantation { motif, spell_id, nom });
        if self.fins.len() > 32 {
            self.fins.remove(0);
        }
    }
}

/// TSK-276 : Portail arcanique de groupe interactif 3D dans le monde
#[derive(Component)]
#[allow(dead_code)]
pub struct InteractiveMagePortal {
    pub spell_id: u32,
    pub destination_name: String,
    pub timer: Timer,
    pub creator_guid: u64,
}


/// TSK-277 : État des métamorphoses, formes animales et postures du joueur local
#[derive(Resource, Clone)]
pub struct PlayerShapeshiftState {
    pub active_form_id: u8,
    pub form_name: String,
    /// Formes que le personnage sait prendre : (numéro de forme, nom, icône, sort), dérivées
    /// de ses sorts connus (TSK-813).
    pub available_stances: Vec<(u8, String, String, u32)>,
}

impl Default for PlayerShapeshiftState {
    fn default() -> Self {
        Self {
            active_form_id: 0,
            form_name: "Humanoïde".to_string(),
            available_stances: Vec::new(),
        }
    }
}

/// Présences du chevalier de la mort et auras du paladin, par groupe de rangs (du plus bas au plus
/// haut). `Spell.dbc` ne les distingue d'aucun autre sort par une colonne seule (mesure TSK-814,
/// `quest-manager/audits/TSK-814/2026-10-11-mesure-spell-dbc`) et le serveur ne leur donne pas de forme :
/// c'est une liste écrite à la main, **autorisée par l'utilisateur le 2026-10-11** malgré la règle
/// « aucune liste de sorts » de TSK-814, et consignée dans ce ticket.
pub const POSTURES: &[&[u32]] = &[
    &[48266],                                                   // Présence de sang
    &[48263],                                                   // Présence de givre
    &[48265],                                                   // Présence impie
    &[465, 10290, 643, 10291, 1032, 10292, 10293, 27149, 48941, 48942], // Aura de dévotion
    &[7294, 10298, 10299, 10300, 10301, 27150, 54043],          // Aura de vindicte
    &[19746],                                                   // Aura de concentration
    &[19876, 19895, 19896, 27151, 48943],                       // Aura de résistance à l'Ombre
    &[19888, 19897, 19898, 27152, 48945],                       // Aura de résistance au Givre
    &[19891, 19899, 19900, 27153, 48947],                       // Aura de résistance au Feu
    &[32223],                                                   // Aura du croisé
];

/// Les présences et auras connues : un sort par groupe, le rang le plus haut connu.
pub fn postures_connues(connus: &[u32]) -> Vec<u32> {
    POSTURES
        .iter()
        .filter_map(|rangs| rangs.iter().rev().copied().find(|r| connus.contains(r)))
        .collect()
}

/// Le bouton d'une présence ou d'une aura est allumé quand le joueur porte l'aura d'un rang de son
/// groupe (l'aura vient du serveur) ; un bouton de forme suit `UNIT_FIELD_BYTES_2`.
pub fn posture_active(sort: u32, auras: &[u32]) -> bool {
    POSTURES.iter().find(|g| g.contains(&sort)).is_some_and(|g| g.iter().any(|r| auras.contains(r)))
}

/// Les formes que le personnage connaît, dérivées de ses sorts connus (TSK-813) : un sort est
/// un sort de forme quand `Spell.dbc` lui donne l'effet d'aura `MOD_SHAPESHIFT`, et le numéro
/// de forme est celui du serveur. Aucun tableau de classe écrit à la main : une forme absente de
/// la table n'a pas de bouton plutôt qu'un faux. Triées par numéro de forme, sans doublon (un
/// rang plus haut d'un même sort ne double pas le bouton).
pub fn formes_connues(
    connus: &[u32],
    forme_du_sort: &dyn Fn(u32) -> Option<u8>,
    nom: &dyn Fn(u32) -> Option<String>,
    icone: &dyn Fn(u32) -> Option<String>,
) -> Vec<(u8, String, String, u32)> {
    let mut formes: Vec<(u8, String, String, u32)> = Vec::new();
    for &sort in connus {
        let Some(forme) = forme_du_sort(sort) else { continue };
        if formes.iter().any(|f| f.0 == forme) {
            continue;
        }
        formes.push((forme, nom(sort).unwrap_or_default(), icone(sort).unwrap_or_default(), sort));
    }
    formes.sort_by_key(|f| f.0);
    // Numéro 0 : pas de forme (présences, auras), l'état vient des auras du joueur.
    for sort in postures_connues(connus) {
        formes.push((0, nom(sort).unwrap_or_default(), icone(sort).unwrap_or_default(), sort));
    }
    formes
}

/// Demande au serveur de prendre (ou de quitter) la forme d'un sort. L'état affiché ne bouge pas
/// ici : il suit `UNIT_FIELD_BYTES_2` quand le serveur répond, un refus le laisse donc intact.
pub fn demander_la_forme(world_conn: &WorldConnection, spell_id: u32) {
    if let Ok(guard) = world_conn.handle.lock() {
        if let Some(handle) = guard.as_ref() {
            let _ = handle.commands_tx.send(WorldCommand::CastSpell { spell_id, target_guid: 0 });
        }
    }
}

/// TSK-278 : État de chevauchée et montures du joueur local
#[derive(Resource, Clone, Default)]
pub struct PlayerMountState {
    pub is_mounted: bool,
    pub is_flying: bool,
    pub mount_spell_id: u32,
    pub mount_name: String,
    pub speed_bonus: f32,
}


/// TSK-279 : État de contrôle de foule et altérations d'état du joueur local
#[derive(Resource, Clone, Default)]
pub struct PlayerCrowdControlState {
    pub is_stunned: bool,
    pub is_feared: bool,
    pub is_polymorphed: bool,
    pub is_rooted: bool,
    pub is_silenced: bool,
    pub is_disarmed: bool,
    pub active_cc_name: String,
    pub timer: f32,
    pub max_timer: f32,
}

impl PlayerCrowdControlState {

    pub fn clear(&mut self) {
        self.is_stunned = false;
        self.is_feared = false;
        self.is_polymorphed = false;
        self.is_rooted = false;
        self.is_silenced = false;
        self.is_disarmed = false;
        self.active_cc_name.clear();
        self.timer = 0.0;
        self.max_timer = 0.0;
    }

    pub fn is_movement_locked(&self) -> bool {
        self.is_stunned || self.is_rooted || self.is_polymorphed
    }

    pub fn is_action_locked(&self) -> bool {
        self.is_stunned || self.is_feared || self.is_polymorphed
    }
}


/// Composant pour un totem actif dans la scène 3D (TSK-411 / TSK-413)
#[derive(Component)]
pub struct ActiveTotem {
    pub element: TotemElement,
    pub spell_id: u32,
    pub name: String,
    pub timer: Timer,
    pub pulse_timer: Timer,
}

/// État des totems locaux posés par le joueur Chaman (TSK-411)
#[derive(Resource, Default)]
pub struct LocalTotemsState {
    pub pending_spawn: Option<(TotemElement, u32, f32, Vec3, Quat, String)>,
}

// -----------------------------------------------------------------------------
// Pipeline Générique d'Exécution de Sorts
// -----------------------------------------------------------------------------

/// Point d'entrée universel d'exécution d'un sort dans le moteur Bevy
#[allow(clippy::too_many_arguments)] // TSK-1417 : signature conservee, la regrouper serait un refactor hors perimetre
pub fn execute_spell_cast(
    spell_id: u32,
    target: &CurrentTarget,
    status: &WorldStatusRes,
    world_conn: &WorldConnection,
    mut auto_attacking: Option<&mut crate::combat_target::AutoAttacking>,
    mut combat_log: Option<&mut CombatLog>,
    name_cache: Option<&NameCache>,
    mut spell_rush: Option<&mut crate::spell_ui::ActiveSpellRush>,
    mut avatar_tf: Option<&mut Transform>,
    mut ground_targeting: Option<&mut GroundTargetingState>,
    mut player_casting: Option<&mut PlayerCastingState>,
    _shapeshift: Option<&mut PlayerShapeshiftState>,
    mut mount: Option<&mut PlayerMountState>,
    cc: Option<&mut PlayerCrowdControlState>,
    mut cooldowns: Option<&mut SpellCooldowns>,
    mut totems: Option<&mut LocalTotemsState>,
    _player_auras: Option<&mut crate::auras::PlayerAuras>,
) {
    let local_guid = match status.0 {
        WorldStatus::InWorld { player_guid, .. } => player_guid,
        _ => 0,
    };
    let target_guid = target.0.unwrap_or(local_guid);

    let Ok(guard) = world_conn.handle.lock() else { return };
    let Some(handle) = guard.as_ref() else { return };

    let archetype = classify_spell_archetype(spell_id);
    let detailed = crate::spell_ui::spell_detailed_info(spell_id);
    let spell_name = detailed.name;

    // TSK-921 : plus d'aura anticipee (ex-TSK-420) -- elle apparaissait avant la reponse du serveur,
    // meme sur un sort rate ; `SMSG_AURA_UPDATE` (TSK-541) fait foi.

    // TSK-279 : Vérification du blocage des actions sous CC (Stun / Fear / Polymorph)
    if let Some(ref c) = cc {
        if c.is_action_locked() {
            if let Some(ref mut log) = combat_log {
                log.push(format!("Action impossible : sous l'effet de [{}] !", c.active_cc_name), CombatLogKind::Info);
            }
            return;
        }
    }

    // TSK-XXX (fix) : le client émettait un CMSG_CAST_SPELL même quand le sort
    // (ou le GCD partagé) était encore en recharge -- `SpellCooldowns` était
    // bien renseigné (cf. `trigger_cooldown` juste en dessous) mais jamais
    // consulté avant d'autoriser un nouveau cast. Le serveur rejette alors la
    // requête (`SMSG_CAST_FAILED`), paquet que ce client ne parse/gère nulle
    // part (cf. audit VFX Éclat lunaire) -- résultat : un spam de la barre
    // d'action donnait l'impression que le sort "ne faisait rien" la plupart
    // du temps, alors qu'il était simplement refusé en silence. Le vrai
    // client WoW bloque ces tentatives localement avant même d'émettre le
    // paquet ; on reproduit ce comportement ici.
    if let Some(ref cds) = cooldowns {
        if cds.is_on_cooldown(spell_id) {
            return;
        }
    }

    // TSK-384 : Déclenchement du temps de recharge et du GCD
    if let Some(ref mut cds) = cooldowns {
        cds.trigger_cooldown(spell_id, detailed.cooldown, spell_id != 6603);
    }

    // TSK-275 : Si sort de zone ciblé au sol avec portée, interception et activation du réticule
    if let SpellVisualArchetype::GroundAreaOfEffect { radius, max_range, .. } = &archetype {
        if *max_range > 0.0 {
            if let Some(ref mut ground) = ground_targeting {
                ground.is_active = true;
                ground.spell_id = spell_id;
                ground.radius = *radius;
                ground.max_range = *max_range;
                ground.is_in_range = false;
                ground.current_hit = None;
                if let Some(ref mut log) = combat_log {
                    log.push(format!("Sélectionnez la zone au sol pour [{spell_name}] (Clic gauche pour lancer, Clic droit pour annuler)"), CombatLogKind::Info);
                }
                info!("TSK-275: Mode ciblage au sol activé pour sort #{spell_id} (rayon {radius}m, portée {max_range}m)");
                return;
            }
        }
    }

    // TSK-384 : Si le sort a un temps d'incantation et n'est pas instantané
    if detailed.cast_time > 0.0 && !matches!(archetype, SpellVisualArchetype::ChannelingSpell { .. } | SpellVisualArchetype::TeleportWorld { .. } | SpellVisualArchetype::MountSummon { .. }) {
        if let Some(ref mut casting) = player_casting {
            casting.is_casting = true;
            casting.spell_id = spell_id;
            casting.spell_name = spell_name.to_string();
            casting.cast_time = detailed.cast_time;
            casting.elapsed = 0.0;
            casting.interruptible_on_move = true;
            casting.start_pos = avatar_tf.as_ref().map(|t| t.translation).unwrap_or(Vec3::ZERO);
            casting.is_hearthstone = false;
            casting.is_group_portal = false;
        }
    }

    // Envoi du paquet réseau officiel CMSG_CAST_SPELL
    let _ = handle.commands_tx.send(WorldCommand::CastSpell {
        spell_id,
        target_guid,
    });
    info!("SpellMechanics: [Cast #{spell_id}] '{spell_name}' -> Archetype: {archetype:?}");

    // Dispatching selon l'archétype résolu
    match &archetype {
        SpellVisualArchetype::RushMovement { speed, .. } => {
            if let Some(target_id) = target.0 {
                if target_id != local_guid {
                    if let Some(ref mut rush) = spell_rush {
                        rush.is_active = true;
                        rush.target_guid = Some(target_id);
                        rush.speed = *speed;
                        rush.spell_id = spell_id;
                        rush.elapsed = 0.0;
                        info!("SpellMechanics: Ruée engagée à {speed} m/s vers 0x{target_id:X}");
                    }
                }
            }
        }
        SpellVisualArchetype::InstantBlink { distance } => {
            if let Some(ref mut tf) = avatar_tf {
                let forward = tf.rotation * Vec3::NEG_Z;
                tf.translation += forward * *distance;
                info!("SpellMechanics: Transfert instantané (+{distance}m)");
                if let Some(ref mut log) = combat_log {
                    log.push(format!("Transfert (Blink) +{distance}m"), CombatLogKind::Info);
                }
            }
        }
        SpellVisualArchetype::DirectTargetDamage { projectile, school } => {
            if let Some(ref mut log) = combat_log {
                let target_name = {
                    let entry = ((target_guid >> 24) & 0x00FFFFFF) as u32;
                    name_cache.and_then(|nc| nc.creatures.get(&entry)).cloned().unwrap_or_else(|| format!("0x{target_guid:X}"))
                };
                log.push(format!("Incantation de {spell_name} sur {target_name} ({school:?})"), CombatLogKind::SpellCast);
            }
            let _ = projectile;
        }
        SpellVisualArchetype::DirectTargetHeal { school } => {
            if let Some(ref mut log) = combat_log {
                log.push(format!("Soin : {spell_name} ({school:?})"), CombatLogKind::SpellCast);
            }
        }
        SpellVisualArchetype::GroundAreaOfEffect { radius, school, .. } => {
            // Sort AOE centré sur le lanceur (ex: Consécration)
            if let Some(ref log) = combat_log {
                let _ = log;
            }
            let _ = (radius, school);
        }
        SpellVisualArchetype::ChannelingSpell { duration_sec, interrupt_on_move } => {
            if let Some(ref mut casting) = player_casting {
                casting.is_casting = true;
                casting.spell_id = spell_id;
                casting.spell_name = spell_name.to_string();
                casting.cast_time = *duration_sec;
                casting.elapsed = 0.0;
                casting.interruptible_on_move = *interrupt_on_move;
                casting.start_pos = avatar_tf.as_ref().map(|t| t.translation).unwrap_or(Vec3::ZERO);
                casting.is_hearthstone = false;
                casting.is_group_portal = false;
            }
            if let Some(ref mut log) = combat_log {
                log.push(format!("Canalisation de [{spell_name}] ({duration_sec:.1}s)..."), CombatLogKind::SpellCast);
            }
        }
        SpellVisualArchetype::TeleportWorld { is_hearthstone, is_group_portal, .. } => {
            let dest_name = teleport_destination_name(spell_id);
            if let Some(ref mut casting) = player_casting {
                casting.is_casting = true;
                casting.spell_id = spell_id;
                casting.spell_name = spell_name.to_string();
                casting.cast_time = 10.0;
                casting.elapsed = 0.0;
                casting.interruptible_on_move = true;
                casting.start_pos = avatar_tf.as_ref().map(|t| t.translation).unwrap_or(Vec3::ZERO);
                casting.is_hearthstone = *is_hearthstone;
                casting.is_group_portal = *is_group_portal;
            }
            if let Some(ref mut log) = combat_log {
                let txt = if *is_hearthstone {
                    "Incantation de la Pierre de foyer (10.0s)...".to_string()
                } else if *is_group_portal {
                    format!("Création d'un portail vers {dest_name} (10.0s)...")
                } else {
                    format!("Téléportation vers {dest_name} (10.0s)...")
                };
                log.push(txt, CombatLogKind::SpellCast);
            }
        }
        // TSK-718 : l'etat de camouflage suit les auras du serveur
        // (`camouflage_par_auras_system`) ; le basculer ici au lancer le
        // desynchronisait d'un sort refuse, et ignorait tout sort hors liste.
        SpellVisualArchetype::StealthInvisibility { .. } => {}
        // TSK-813 : la forme active vient du serveur (`UNIT_FIELD_BYTES_2`), pas du lancer.
        SpellVisualArchetype::ShapeshiftForm { .. } => {}
        SpellVisualArchetype::MountSummon { is_flying: _is_flying, speed_bonus: _speed_bonus } => {
            if let Some(ref mut m) = mount {
                if m.is_mounted {
                    // Démontage immédiat
                    m.is_mounted = false;
                    m.is_flying = false;
                    m.speed_bonus = 0.0;
                    m.mount_spell_id = 0;
                    if let Some(ref mut log) = combat_log {
                        log.push("Vous descendez de votre monture.".to_string(), CombatLogKind::Info);
                    }
                } else {
                    // Incantation de 1.5s pour monter
                    if let Some(ref mut casting) = player_casting {
                        casting.is_casting = true;
                        casting.spell_id = spell_id;
                        casting.spell_name = spell_name.to_string();
                        casting.cast_time = 1.5;
                        casting.elapsed = 0.0;
                        casting.interruptible_on_move = true;
                        casting.start_pos = avatar_tf.as_ref().map(|t| t.translation).unwrap_or(Vec3::ZERO);
                        casting.is_hearthstone = false;
                        casting.is_group_portal = false;
                    }
                    if let Some(ref mut log) = combat_log {
                        log.push(format!("Invocation de {spell_name} (1.5s)..."), CombatLogKind::SpellCast);
                    }
                }
            }
        }
        SpellVisualArchetype::CrowdControlEffect { kind, duration_sec } => {
            if let Some(ref mut log) = combat_log {
                let cc_kind_name = match kind {
                    CrowdControlKind::Stun => "Étourdissement",
                    CrowdControlKind::Fear => "Peur",
                    CrowdControlKind::Polymorph => "Métamorphose",
                    CrowdControlKind::Root => "Immobilisation",
                    CrowdControlKind::Silence => "Silence",
                    CrowdControlKind::Disarm => "Désarmement",
                    CrowdControlKind::Sleep => "Sommeil",
                };
                log.push(format!("Contrôle de foule : [{spell_name}] applique {cc_kind_name} ({duration_sec}s) sur la cible !"), CombatLogKind::SpellCast);
            }
        }
        SpellVisualArchetype::TotemSummon { element, duration_sec } => {
            if let Some(ref mut log) = combat_log {
                log.push(format!("Totem posé : [{spell_name}] (Élément {})", element.name()), CombatLogKind::SpellCast);
            }
            if let Some(ref mut totems_res) = totems {
                if let Some(ref tf) = avatar_tf {
                    totems_res.pending_spawn = Some((*element, spell_id, *duration_sec, tf.translation, tf.rotation, spell_name.to_string()));
                }
            }
        }
        // Sort non encore classifié dans un archétype dédié (`classify_spell_archetype`
        // retombe ici par défaut) : au minimum une trace dans le combat log, pour ne
        // pas laisser un sort lancé sans aucun retour visible côté joueur. Le VFX
        // d'impact réel reste porté par le chemin réseau générique
        // (`CombatEvent::SpellGo` dans `net_entities.rs`, piloté par `SpellVfxCatalog`
        // et indépendant de cet archétype), pas par ce dispatch synchrone.
        SpellVisualArchetype::GenericCast { school } => {
            if let Some(ref mut log) = combat_log {
                log.push(format!("Incantation de [{spell_name}] ({school:?})"), CombatLogKind::SpellCast);
            }
        }
        _ => {}
    }

    // Si cible ennemie, engagement automatique de l'auto-attack
    if let Some(target_id) = target.0 {
        if target_id != local_guid {
            if let Some(ref mut aa) = auto_attacking {
                if !aa.0 {
                    aa.0 = true;
                    let _ = handle.commands_tx.send(WorldCommand::AttackSwing(target_id));
                    let target_name = {
                        let entry = ((target_id >> 24) & 0x00FFFFFF) as u32;
                        name_cache.and_then(|nc| nc.creatures.get(&entry)).cloned().unwrap_or_else(|| format!("0x{target_id:X}"))
                    };
                    if let Some(ref mut log) = combat_log {
                        log.push(format!("Combat engagé avec {target_name}"), CombatLogKind::Info);
                    }
                }
            }
        }
    }
}

/// TSK-718 : le joueur est camoufle tant qu'il porte une aura dont le sort
/// applique `MOD_STEALTH` ou `MOD_INVISIBILITY` (Spell.dbc), comme le client :
/// Camouflage, Rôder, Camouflage dans l'ombre, Invisibilité, sans liste de sorts.
/// Le serveur retire l'aura (degats, attaque, mouvement) : rien a predire ici.
pub fn camouflage_par_auras_system(
    auras: Res<crate::auras::PlayerAuras>,
    icones: Res<crate::icon_cache::IconCache>,
    mut stealth: ResMut<LocalPlayerStealth>,
    mut filtre: ResMut<crate::settings::GraphicFilter>,
    mut journal: ResMut<CombatLog>,
) {
    if !auras.is_changed() {
        return;
    }
    let camoufle = auras.auras.iter().any(|a| icones.sort_camouflant(a.spell_id));
    if camoufle == stealth.is_stealthed {
        return;
    }
    stealth.is_stealthed = camoufle;
    if camoufle {
        stealth.previous_filter = Some(filtre.0);
        filtre.0 = crate::settings::GraphicFilterMode::StealthShadows;
        journal.push("Passage en mode camouflage".to_string(), CombatLogKind::Info);
    } else {
        filtre.0 = stealth.previous_filter.take().unwrap_or(crate::settings::GraphicFilterMode::Standard);
        journal.push("Sortie du mode camouflage".to_string(), CombatLogKind::Info);
    }
}

/// TSK-273 : Met à jour la transparence du modèle du joueur local lors du camouflage
pub fn update_stealth_visuals_system(
    stealth: Res<LocalPlayerStealth>,
    avatar_q: Query<&Children, With<crate::camera_follow::Avatar>>,
    children_q: Query<&Children>,
    mat_handles_q: Query<&MeshMaterial3d<StandardMaterial>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if !stealth.is_changed() {
        return;
    }

    let target_opacity = if stealth.is_stealthed { 0.45 } else { 1.0 };

    for avatar_children in avatar_q.iter() {
        let mut stack: Vec<Entity> = avatar_children.to_vec();
        while let Some(child_e) = stack.pop() {
            if let Ok(mat_handle) = mat_handles_q.get(child_e) {
                if let Some(mut mat) = materials.get_mut(&mat_handle.0) {
                    let mut color = mat.base_color;
                    color.set_alpha(target_opacity);
                    mat.base_color = color;
                    mat.alpha_mode = if target_opacity < 0.99 {
                        AlphaMode::Blend
                    } else {
                        AlphaMode::Opaque
                    };
                }
            }
            if let Ok(sub_children) = children_q.get(child_e) {
                stack.extend(sub_children.iter());
            }
        }
    }
}

/// TSK-275 : Paramètres ECS groupés pour le système de ciblage au sol
#[derive(bevy::ecs::system::SystemParam)]
#[allow(dead_code)]
pub struct GroundTargetingParams<'w, 's> {
    pub commands: Commands<'w, 's>,
    pub ground_state: ResMut<'w, GroundTargetingState>,
    pub mouse_buttons: Res<'w, ButtonInput<MouseButton>>,
    pub keys: Res<'w, ButtonInput<KeyCode>>,
    pub avatar_anims: Option<ResMut<'w, crate::camera_follow::AvatarAnimations>>,
    pub origin: Res<'w, crate::tiles::WorldOrigin>,
    pub world_conn: Res<'w, WorldConnection>,
    pub combat_log: ResMut<'w, CombatLog>,
    pub materials: ResMut<'w, Assets<StandardMaterial>>,
    pub meshes: ResMut<'w, Assets<Mesh>>,
    #[allow(dead_code)]
    /// TSK-453 / DEC-025
    pub vfx_catalog: Res<'w, quest3d_vfx::SpellVfxCatalog>,
    pub hanabi_assets: Res<'w, quest3d_vfx::HanabiVfxAssets>,
}

/// TSK-275 : Système de raycast, mise à jour du réticule 3D et validation du ciblage au sol
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn ground_targeting_system(
    mut params: GroundTargetingParams,
    windows: Query<&Window>,
    camera_q: Query<(&Camera, &GlobalTransform), (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    avatar_q: Query<&Transform, (With<crate::camera_follow::Avatar>, Without<GroundTargetingDecal>)>,
    mut reticle_q: Query<(Entity, &mut Transform, &MeshMaterial3d<StandardMaterial>), (With<GroundTargetingDecal>, Without<crate::camera_follow::Avatar>)>,
    moitie: crate::souris_du_joueur_1::MoitieDuJoueur1,
) {
    if !params.ground_state.is_active {
        for (entity, _, _) in &reticle_q {
            params.commands.entity(entity).despawn();
        }
        return;
    }

    // Annulation au clic droit ou touche Echap
    if params.mouse_buttons.just_pressed(MouseButton::Right) || params.keys.just_pressed(KeyCode::Escape) {
        params.ground_state.is_active = false;
        for (entity, _, _) in &reticle_q {
            params.commands.entity(entity).despawn();
        }
        params.combat_log.push("Ciblage de zone annulé".to_string(), CombatLogKind::Info);
        return;
    }

    let Some(window) = windows.iter().next() else { return; };
    // TSK-991 : en ecran partage, rien depuis la moitie droite (hors du champ de la camera 1).
    let Some(cursor_pos) = crate::souris_du_joueur_1::curseur_du_monde(window, &moitie) else { return; };
    let Ok((camera, cam_gt)) = camera_q.single() else { return; };
    let Ok(ray) = camera.viewport_to_world(cam_gt, cursor_pos) else { return; };

    let avatar_pos = avatar_q.single().map(|t| t.translation).unwrap_or(Vec3::ZERO);
    let ray_origin = ray.origin;
    let ray_dir = ray.direction.as_vec3();

    // Intersection plan horizontal au niveau du sol de l'avatar
    let hit_pos = if ray_dir.y.abs() > 1e-4 {
        let t = (avatar_pos.y - ray_origin.y) / ray_dir.y;
        if t > 0.0 && t < 120.0 {
            Some(ray_origin + ray_dir * t)
        } else {
            None
        }
    } else {
        None
    };

    let Some(ground_pos) = hit_pos else { return; };
    let dist = (ground_pos - avatar_pos).length();
    let is_in_range = params.ground_state.max_range == 0.0 || dist <= params.ground_state.max_range;
    params.ground_state.is_in_range = is_in_range;
    params.ground_state.current_hit = Some(ground_pos);

    let reticle_translation = ground_pos + Vec3::Y * 0.06;
    let target_color = if is_in_range {
        Color::srgba(0.2, 1.0, 0.4, 0.85)
    } else {
        Color::srgba(1.0, 0.2, 0.2, 0.85)
    };
    let target_emissive = if is_in_range {
        LinearRgba::rgb(0.4, 3.5, 0.8)
    } else {
        LinearRgba::rgb(3.5, 0.4, 0.4)
    };

    if let Ok((_, mut tf, mat_handle)) = reticle_q.single_mut() {
        tf.translation = reticle_translation;
        if let Some(mut mat) = params.materials.get_mut(&mat_handle.0) {
            mat.base_color = target_color;
            mat.emissive = target_emissive;
        }
    } else {
        let inner_r = (params.ground_state.radius - 0.3).max(0.5);
        let radius = params.ground_state.radius;
        params.commands.spawn((
            Mesh3d(params.meshes.add(Torus::new(inner_r, radius))),
            MeshMaterial3d(params.materials.add(StandardMaterial {
                base_color: target_color,
                emissive: target_emissive,
                unlit: true,
                alpha_mode: AlphaMode::Add,
                ..default()
            })),
            Transform::from_translation(reticle_translation),
            GroundTargetingDecal,
        ));
    }

    // Déclenchement du sort au clic gauche
    if params.mouse_buttons.just_pressed(MouseButton::Left) {
        if is_in_range {
            let (wx, wy) = crate::coords::to_world(ground_pos.x, ground_pos.z, params.origin.x, params.origin.y);
            let wz = ground_pos.y;

            if let Ok(guard) = params.world_conn.handle.lock() {
                if let Some(handle) = guard.as_ref() {
                    let _ = handle.commands_tx.send(WorldCommand::CastSpellLocation {
                        spell_id: params.ground_state.spell_id,
                        x: wx,
                        y: wy,
                        z: wz,
                    });
                }
            }

            let (spell_name, _, _, _) = crate::spell_ui::spell_info(params.ground_state.spell_id);
            params.combat_log.push(format!("Zone ciblée : lancement de [{spell_name}]"), CombatLogKind::SpellCast);

            if let Some(ref mut anims) = params.avatar_anims {
                anims.trigger_spellcast(1.5);
            }

            // The authoritative SpellGo destination creates the ground effect.

            params.ground_state.is_active = false;
            for (entity, _, _) in &reticle_q {
                params.commands.entity(entity).despawn();
            }
        } else {
            params.combat_log.push("Cible hors de portée".to_string(), CombatLogKind::Info);
        }
    }
}

// -----------------------------------------------------------------------------
// Systèmes d'Incantation, Portails & Cast Bar (TSK-276)
// -----------------------------------------------------------------------------

/// TSK-276 : Met à jour l'incantation du joueur, gère l'interruption au mouvement et la complétion
/// TSK-453 / DEC-025 : regroupe les ressources visuelles (assets procéduraux et
/// `SpellVfxCatalog` GPU) pour rester sous la limite de paramètres directs
/// d'un système Bevy dans `update_player_casting_system`.
#[derive(bevy::ecs::system::SystemParam)]
pub struct PlayerCastingVisuals<'w> {
    pub meshes: ResMut<'w, Assets<Mesh>>,
    pub materials: ResMut<'w, Assets<StandardMaterial>>,
    pub vfx_catalog: Res<'w, quest3d_vfx::SpellVfxCatalog>,
    pub hanabi_assets: Res<'w, quest3d_vfx::HanabiVfxAssets>,
    pub status: Res<'w, crate::net_movement::WorldStatusRes>,
    /// TSK-781 : pour dire au serveur qu'un deplacement a interrompu le sort.
    pub conn: Option<Res<'w, crate::net_movement::WorldConnection>>,
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn update_player_casting_system(
    mut commands: Commands,
    time: Res<Time>,
    mut casting: ResMut<PlayerCastingState>,
    avatar_q: Query<(Entity, &Transform), With<crate::camera_follow::Avatar>>,
    mut avatar_anims: Option<ResMut<crate::camera_follow::AvatarAnimations>>,
    mut combat_log: ResMut<CombatLog>,
    visuals: PlayerCastingVisuals,
    aura_q: Query<Entity, With<HearthstoneAuraFx>>,
    mut pet: Option<ResMut<crate::pet_ui::LocalPetState>>,
    mut mount: Option<ResMut<PlayerMountState>>,
    mut login_pos: Option<ResMut<crate::net_movement::ServerLoginPos>>,
    player_stats: Option<Res<crate::net_entities::PlayerStats>>,
    target: Option<Res<crate::combat_target::CurrentTarget>>,
    remote_entities_q: Query<(Entity, &crate::net_entities::RemoteEntity, &Transform)>,
    mut floating_text: Option<ResMut<quest3d_vfx::FloatingTextManager>>,
    mut precast: Local<Option<(u32, f32, Entity)>>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("update_player_casting_system");
    let PlayerCastingVisuals { mut meshes, mut materials, vfx_catalog, hanabi_assets, status, conn } = visuals;
    let meshes = &mut *meshes;
    let materials = &mut *materials;
    let vfx_catalog = &vfx_catalog;
    let hanabi_assets = &hanabi_assets;
    if precast.as_ref().is_some_and(|(spell, elapsed, _)|
        !casting.is_casting || *spell != casting.spell_id || casting.elapsed < *elapsed) {
        if let Some((_, _, root)) = precast.take() { commands.entity(root).try_despawn(); }
    }
    if !casting.is_casting {
        for e in aura_q.iter() {
            commands.entity(e).despawn();
        }
        return;
    }

    let Ok((avatar_entity, avatar_tf)) = avatar_q.single() else { return; };
    let current_pos = avatar_tf.translation;
    let dist = (current_pos - casting.start_pos).length();

    // Interruption sur déplacement (> 0.35m)
    if casting.interruptible_on_move && dist > 0.35 {
        info!("TSK-781: incantation de #{} interrompue par le deplacement (distance {dist:.2}, depart {:?}, actuel {:?})", casting.spell_id, casting.start_pos, current_pos);
        casting.interrompre_localement();
        // Sans cet ordre, seul le client renonce : le serveur laisse le sort
        // aller au bout (teleportation de mage, pierre de foyer) alors que la
        // barre a disparu.
        if let Some(conn) = conn.as_ref() {
            conn.send(quest3d_net::world::WorldCommand::AnnulerIncantation(casting.spell_id));
        }
        if let Some((_, _, root)) = precast.take() { commands.entity(root).try_despawn(); }
        combat_log.push(format!("Incantation de [{}] interrompue (Déplacement) !", casting.spell_name), CombatLogKind::Info);
        for e in aura_q.iter() {
            commands.entity(e).despawn();
        }
        return;
    }

    casting.elapsed += time.delta_secs();

    // Déclenchement de l'animation d'incantation
    if let Some(ref mut anims) = avatar_anims {
        anims.trigger_spellcast((casting.cast_time - casting.elapsed + 0.1).max(0.1));
    }

    let archetype = classify_spell_archetype(casting.spell_id);

    if precast.is_none() && casting.elapsed < casting.cast_time {
        let local_guid = match status.0 {
            crate::net_movement::WorldStatus::InWorld { player_guid, .. } => Some(player_guid),
            _ => None,
        };
        let root = quest3d_vfx::spawn_spell_precast(&mut commands, vfx_catalog,
            hanabi_assets, casting.spell_id, avatar_entity, current_pos,
            (casting.cast_time - casting.elapsed).max(0.05) + 0.25, local_guid);
        *precast = Some((casting.spell_id, casting.elapsed, root));
    }
    if let Some((_, elapsed, _)) = precast.as_mut() { *elapsed = casting.elapsed; }

    // Spawn FX d'aura d'incantation de pierre de foyer / portail si pas encore présent
    if aura_q.is_empty() && casting.is_hearthstone {
        commands.spawn((
            Mesh3d(meshes.add(Torus::new(0.65, 0.9))),
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color: Color::srgba(0.3, 0.8, 1.0, 0.85),
                emissive: LinearRgba::rgb(0.5, 4.0, 8.0),
                unlit: true,
                alpha_mode: AlphaMode::Add,
                ..default()
            })),
            Transform::from_translation(current_pos + Vec3::Y * 0.05),
            HearthstoneAuraFx,
        ));
    }

    if casting.elapsed >= casting.cast_time {
        // Complétion de l'incantation
        casting.is_casting = false;
        if let Some((_, _, root)) = precast.take() { commands.entity(root).try_despawn(); }
        for e in aura_q.iter() {
            commands.entity(e).despawn();
        }

        let dest_name = teleport_destination_name(casting.spell_id);

        match &archetype {
            SpellVisualArchetype::DirectTargetDamage { projectile: _, school: _ } => {
                // TSK-XXX (fix) : le VFX d'impact "simple" (projectile / catalogue GPU)
                // est désormais déclenché par le chemin réseau générique
                // (`CombatEvent::SpellGo` dans `net_entities.rs`), qui se déclenche à
                // la confirmation serveur -- fiable pour n'importe quel sort, y
                // compris ceux sans temps d'incantation. Le reproduire ici, sur la
                // simple complétion du timer client-side (non confirmée par le
                // serveur), produisait un impact en double une fois ce chemin réseau
                // débloqué pour le lanceur local (cf. audit VFX Éclat lunaire).
                //
                // Seul l'arc multi-cible de la foudre en chaîne n'a pas d'équivalent
                // côté réseau (qui ne gère qu'une cible unique) : il reste donc géré
                // ici, en prédiction client.
                if quest3d_combat::is_chain_lightning_spell(casting.spell_id) {
                    let target_guid = target.as_ref().and_then(|t| t.0).unwrap_or(0);
                    let target_data = remote_entities_q.iter().find(|(_, r, _)| r.guid == target_guid);
                    let target_pos = target_data.map(|(_, _, tf)| tf.translation).unwrap_or_else(|| current_pos + avatar_tf.rotation * Vec3::NEG_Z * 10.0);
                    let target_entity = target_data.map(|(e, _, _)| e);

                    let mut chain_targets: Vec<(Vec3, Option<Entity>)> = Vec::new();
                    let mut last_pos = target_pos;
                    let mut used_entities = std::collections::HashSet::new();
                    if let Some(e) = target_entity {
                        used_entities.insert(e);
                    }

                    for _ in 0..2 {
                        if let Some((next_e, _, next_tf)) = remote_entities_q
                            .iter()
                            .filter(|(e, _, tf)| !used_entities.contains(e) && tf.translation.distance(last_pos) <= 15.0)
                            .min_by(|(_, _, a), (_, _, b)| {
                                a.translation.distance(last_pos).total_cmp(&b.translation.distance(last_pos))
                            })
                        {
                            used_entities.insert(next_e);
                            last_pos = next_tf.translation;
                            chain_targets.push((next_tf.translation, Some(next_e)));
                        }
                    }

                    let caster_guid = match status.0 {
                        crate::net_movement::WorldStatus::InWorld { player_guid, .. } => Some(player_guid),
                        _ => None,
                    };
                    quest3d_vfx::spawn_lightning_arc(
                        &mut commands,
                        meshes,
                        materials,
                        current_pos + Vec3::Y * 1.3,
                        None,
                        target_pos,
                        target_entity,
                        casting.spell_id,
                        chain_targets,
                        caster_guid,
                    );
                }
            }
            SpellVisualArchetype::DirectTargetHeal { school: _ } => {
                // TSK-XXX (fix) : VFX géré par le chemin réseau générique (idem
                // ci-dessus) -- on ne garde ici que le texte de soin flottant, qui
                // n'a pas d'équivalent côté réseau (pas de parsing SMSG_SPELLHEALLOG).
                let target_guid = target.as_ref().and_then(|t| t.0).unwrap_or(0);
                let target_data = remote_entities_q.iter().find(|(_, r, _)| r.guid == target_guid);
                let target_pos = target_data.map(|(_, _, tf)| tf.translation).unwrap_or(current_pos);
                if let Some(ref mut fct) = floating_text {
                    fct.spawn_heal(target_pos, 72);
                }
            }
            SpellVisualArchetype::MountSummon { is_flying, speed_bonus } => {
                if let Some(ref mut m) = mount {
                    m.is_mounted = true;
                    m.is_flying = *is_flying;
                    m.mount_spell_id = casting.spell_id;
                    m.mount_name = casting.spell_name.clone();
                    m.speed_bonus = *speed_bonus;
                }
                combat_log.push(
                    format!("Vous chevauchez [{}] (+{:.0}% vitesse) !", casting.spell_name, speed_bonus * 100.0),
                    CombatLogKind::SpellCast,
                );
            }
            _ if casting.spell_id == 1515 => {
                if let Some(ref mut p) = pet {
                    p.active = true;
                    p.name = "Loup des bois".to_string();
                    p.family = "Loup".to_string();
                    p.level = 5;
                    p.health = 150;
                    p.max_health = 150;
                    p.focus = 100;
                    p.max_focus = 100;
                    p.happiness = 3;
                }
                combat_log.push("Apprivoisement réussi ! Le familier vous obéit désormais.".to_string(), CombatLogKind::SpellCast);
            }
            _ if casting.is_group_portal => {
                let forward = avatar_tf.rotation * Vec3::NEG_Z;
                let portal_pos = current_pos + forward * 2.2 + Vec3::Y * 1.2;

                commands.spawn((
                    Mesh3d(meshes.add(Torus::new(1.1, 1.35))),
                    MeshMaterial3d(materials.add(StandardMaterial {
                        base_color: Color::srgba(0.2, 0.6, 1.0, 0.9),
                        emissive: LinearRgba::rgb(0.6, 3.5, 9.0),
                        unlit: true,
                        alpha_mode: AlphaMode::Add,
                        ..default()
                    })),
                    Transform::from_translation(portal_pos).with_rotation(avatar_tf.rotation),
                    PointLight {
                        color: Color::srgb(0.3, 0.7, 1.0),
                        intensity: 30_000.0,
                        range: 7.0,
                        shadow_maps_enabled: false,
                        ..default()
                    },
                    InteractiveMagePortal {
                        spell_id: casting.spell_id,
                        destination_name: dest_name.to_string(),
                        timer: Timer::from_seconds(60.0, TimerMode::Once),
                        creator_guid: 0,
                    },
                ));

                combat_log.push(format!("Portail vers {dest_name} matérialisé (Actif pendant 60s) !"), CombatLogKind::SpellCast);
            }
            // TSK-428 : en jeu, la teleportation vient du serveur (`MSG_MOVE_TELEPORT` + accuse, ou
            // `SMSG_NEW_WORLD`, `net_movement.rs`) ; le client n'avance pas l'avatar seul.
            _ if casting.is_hearthstone && !teleportation_locale_du_foyer(&status.0) => {
                info!("TSK-428: Pierre de foyer incantee -> attente de la teleportation du serveur");
            }
            _ if casting.is_hearthstone => {
                if let Some(ref stats) = player_stats {
                    if let Some(ref bind) = stats.bind_point {
                        if let Some(ref mut lpos) = login_pos {
                            lpos.pos = Some((bind.x, bind.y, bind.z));
                            lpos.applied = false;
                            info!("TSK-382: Pierre de foyer -> Téléportation vers bind point ({:.1}, {:.1}, {:.1}) map={}", bind.x, bind.y, bind.z, bind.map_id);
                        }
                        combat_log.push(format!("Téléportation à l'auberge liée réussie ({:.0}, {:.0}, {:.0}) !", bind.x, bind.y, bind.z), CombatLogKind::SpellCast);
                    } else {
                        combat_log.push("Aucune auberge liée ! Parlez à un aubergiste pour fixer votre foyer.".to_string(), CombatLogKind::Info);
                    }
                } else {
                    combat_log.push("Téléportation à l'auberge liée réussie !".to_string(), CombatLogKind::SpellCast);
                }
            }
            _ => {
                combat_log.push(format!("Téléportation vers {dest_name} réussie !"), CombatLogKind::SpellCast);
            }
        }
    }
}

/// TSK-428 : la pierre de foyer ne deplace l'avatar localement que hors connexion au monde. En jeu
/// (AzerothCore comme partie solo), seul le serveur teleporte ; le serveur solo ne connait pas de
/// foyer (`SMSG_BINDPOINTUPDATE` jamais envoye), donc rien n'y dependait du deplacement local.
pub fn teleportation_locale_du_foyer(statut: &crate::net_movement::WorldStatus) -> bool {
    !matches!(statut, crate::net_movement::WorldStatus::InWorld { .. })
}

/// TSK-276 : Mise à jour, animation et expiration des portails de mages 3D
pub fn update_mage_portals_system(
    mut commands: Commands,
    time: Res<Time>,
    mut portals_q: Query<(Entity, &mut InteractiveMagePortal, &mut Transform)>,
) {
    for (entity, mut portal, mut tf) in portals_q.iter_mut() {
        portal.timer.tick(time.delta());
        tf.rotate_local_z(time.delta_secs() * 0.7);
        if portal.timer.is_finished() {
            commands.entity(entity).despawn();
        }
    }
}

/// TSK-276 : Interaction au clic gauche sur les portails de mage 3D dans le monde
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn portal_interaction_system(
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window>,
    camera_q: Query<(&Camera, &GlobalTransform), (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    avatar_q: Query<&Transform, With<crate::camera_follow::Avatar>>,
    portals_q: Query<(&InteractiveMagePortal, &Transform)>,
    mut combat_log: ResMut<CombatLog>,
    moitie: crate::souris_du_joueur_1::MoitieDuJoueur1,
) {
    let Some(window) = windows.iter().next() else { return; };
    // TSK-991 : en ecran partage, rien depuis la moitie droite (hors du champ de la camera 1).
    let Some(cursor_pos) = crate::souris_du_joueur_1::curseur_du_monde(window, &moitie) else { return; };
    let Ok((camera, cam_gt)) = camera_q.single() else { return; };
    let Ok(ray) = camera.viewport_to_world(cam_gt, cursor_pos) else { return; };

    let avatar_pos = avatar_q.single().map(|t| t.translation).unwrap_or(Vec3::ZERO);
    let ray_origin = ray.origin;
    let ray_dir = ray.direction.as_vec3();

    for (portal, p_tf) in portals_q.iter() {
        let p_pos = p_tf.translation;
        let v = p_pos - ray_origin;
        let t = v.dot(ray_dir);

        if t > 0.5 && t < 40.0 {
            let proj = ray_origin + ray_dir * t;
            let dist_to_ray = (proj - p_pos).length();

            if dist_to_ray <= 1.4 {
                let player_dist = (p_pos - avatar_pos).length();
                let can_interact = player_dist <= 6.0;

                if mouse_buttons.just_pressed(MouseButton::Left) && can_interact {
                    combat_log.push(format!("Vous traversez le portail vers {}...", portal.destination_name), CombatLogKind::Info);
                }
            }
        }
    }
}

/// TSK-277 : Raccourcis claviers pour les postures et formes (Ctrl+F1 à Ctrl+F5). Même
/// demande que le clic sur un bouton de la barre (`demander_la_forme`).
pub fn stance_input_system(
    keys: Res<ButtonInput<KeyCode>>,
    shapeshift: Res<PlayerShapeshiftState>,
    world_conn: Res<WorldConnection>,
) {
    let ctrl_pressed = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
    if !ctrl_pressed {
        return;
    }
    let f_keys = [KeyCode::F1, KeyCode::F2, KeyCode::F3, KeyCode::F4, KeyCode::F5];
    for (idx, f_key) in f_keys.iter().enumerate() {
        if keys.just_pressed(*f_key) {
            if let Some((_, _, _, spell_id)) = shapeshift.available_stances.get(idx) {
                demander_la_forme(&world_conn, *spell_id);
            }
        }
    }
}

/// TSK-278 : Mise à jour et attachement du mesh 3D de la monture sous l'avatar
pub fn update_mount_visual_system(
    mut commands: Commands,
    mount: Res<PlayerMountState>,
    avatar_q: Query<(Entity, &Transform), With<crate::camera_follow::Avatar>>,
    mount_visual_q: Query<Entity, With<MountVisual3d>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if !mount.is_mounted {
        for e in mount_visual_q.iter() {
            commands.entity(e).despawn();
        }
        return;
    }

    if mount_visual_q.is_empty() {
        if let Ok((avatar_entity, _avatar_tf)) = avatar_q.single() {
            let mount_child = commands.spawn((
                Mesh3d(meshes.add(Cylinder::new(0.65, 0.45))),
                MeshMaterial3d(materials.add(StandardMaterial {
                    base_color: if mount.is_flying {
                        Color::srgb(0.2, 0.5, 0.9)
                    } else {
                        Color::srgb(0.5, 0.3, 0.15)
                    },
                    emissive: if mount.is_flying {
                        LinearRgba::rgb(0.2, 0.6, 1.2)
                    } else {
                        LinearRgba::rgb(0.1, 0.05, 0.0)
                    },
                    metallic: 0.2,
                    perceptual_roughness: 0.6,
                    ..default()
                })),
                Transform::from_translation(Vec3::new(0.0, 0.25, 0.0)),
                MountVisual3d,
            )).id();

            commands.entity(avatar_entity).add_child(mount_child);
        }
    }
}

/// TSK-279 : Mise à jour de l'état de contrôle de foule et des FX 3D associés
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn update_crowd_control_system(
    mut commands: Commands,
    time: Res<Time>,
    mut cc: ResMut<PlayerCrowdControlState>,
    avatar_q: Query<(Entity, &Transform), With<crate::camera_follow::Avatar>>,
    mut stun_stars_q: Query<(Entity, &mut Transform, &mut StunOrbitingStarsFx), Without<crate::camera_follow::Avatar>>,
    root_ice_q: Query<Entity, With<RootGroundIceFx>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if cc.timer > 0.0 {
        cc.timer -= time.delta_secs();
        if cc.timer <= 0.0 {
            cc.clear();
        }
    }

    // Gestion des étoiles 3D de stun
    if cc.is_stunned {
        if stun_stars_q.is_empty() {
            if let Ok((avatar_entity, _avatar_tf)) = avatar_q.single() {
                // Spawn de 3 étoiles dorées émissives en orbite
                for i in 0..3 {
                    let angle = (i as f32) * (std::f32::consts::TAU / 3.0);
                    let star_pos = Vec3::new(angle.cos() * 0.45, 1.85, angle.sin() * 0.45);
                    let star_child = commands.spawn((
                        Mesh3d(meshes.add(Sphere::new(0.08))),
                        MeshMaterial3d(materials.add(StandardMaterial {
                            base_color: Color::srgb(1.0, 0.85, 0.2),
                            emissive: LinearRgba::rgb(4.0, 3.2, 0.8),
                            unlit: true,
                            ..default()
                        })),
                        Transform::from_translation(star_pos),
                        StunOrbitingStarsFx { orbit_angle: angle },
                    )).id();

                    commands.entity(avatar_entity).add_child(star_child);
                }
            }
        } else {
            // Rotation orbitale des étoiles
            for (_e, mut star_tf, mut star_fx) in stun_stars_q.iter_mut() {
                star_fx.orbit_angle += time.delta_secs() * 4.5;
                let r = 0.45;
                star_tf.translation.x = star_fx.orbit_angle.cos() * r;
                star_tf.translation.z = star_fx.orbit_angle.sin() * r;
            }
        }
    } else {
        for (e, _, _) in stun_stars_q.iter() {
            commands.entity(e).despawn();
        }
    }

    // Gestion du givre d'enracinement
    if cc.is_rooted {
        if root_ice_q.is_empty() {
            if let Ok((avatar_entity, _)) = avatar_q.single() {
                let ice_child = commands.spawn((
                    Mesh3d(meshes.add(Torus::new(0.5, 0.75))),
                    MeshMaterial3d(materials.add(StandardMaterial {
                        base_color: Color::srgba(0.4, 0.8, 1.0, 0.8),
                        emissive: LinearRgba::rgb(0.8, 2.5, 5.0),
                        unlit: true,
                        alpha_mode: AlphaMode::Add,
                        ..default()
                    })),
                    Transform::from_translation(Vec3::new(0.0, 0.05, 0.0)),
                    RootGroundIceFx,
                )).id();
                commands.entity(avatar_entity).add_child(ice_child);
            }
        }
    } else {
        for e in root_ice_q.iter() {
            commands.entity(e).despawn();
        }
    }
}

// -----------------------------------------------------------------------------
// Système de Gestion des Totems Chaman (TSK-411)
// -----------------------------------------------------------------------------

/// Système de gestion, apparition et cycle de vie des totems Chaman 3D (TSK-411)
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn spawn_and_update_totems_system(
    mut commands: Commands,
    time: Res<Time>,
    mut totems_state: ResMut<LocalTotemsState>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut m2_cache: Option<ResMut<crate::m2_loader::M2ModelCache>>,
    mut active_totems_q: Query<(Entity, &mut ActiveTotem, &mut Transform)>,
    vfx_catalog: Res<quest3d_vfx::SpellVfxCatalog>,
    hanabi_assets: Res<quest3d_vfx::HanabiVfxAssets>,
) {
    // 1. Instanciation du totem en attente
    if let Some((element, spell_id, duration_sec, player_pos, player_rot, name)) = totems_state.pending_spawn.take() {
        // Remplacement de l'ancien totem du même élément si présent
        for (entity, totem, _) in active_totems_q.iter() {
            if totem.element == element {
                commands.entity(entity).despawn();
            }
        }

        let world_pos = player_pos + player_rot * element.offset_local();
        let color = element.color();

        let totem_entity_cmds = commands.spawn((
            Transform::from_translation(world_pos).with_rotation(player_rot),
            Visibility::default(),
            ActiveTotem {
                element,
                spell_id,
                name: name.clone(),
                timer: Timer::from_seconds(duration_sec, TimerMode::Once),
                pulse_timer: Timer::from_seconds(2.0, TimerMode::Repeating),
            },
        ));
        let root_id = totem_entity_cmds.id();

        // Tentative de chargement du modèle M2 natif du totem
        let mut m2_loaded = false;
        if let Some(ref mut cache) = m2_cache {
            if let Some(loaded) = cache.load_m2_model(element.m2_model_path(), None, &mut meshes, &mut materials, &mut images) {
                let mesh_for_display = cache.static_variant_of(&loaded.mesh, &mut meshes);
                let mesh_entity = commands
                    .spawn((
                        Mesh3d(mesh_for_display),
                        MeshMaterial3d(loaded.material.clone()),
                        Transform::from_rotation(crate::coords::zup_rotation()),
                    ))
                    .id();
                commands.entity(root_id).add_child(mesh_entity);
                m2_loaded = true;
            }
        }

        // Rendu géométrique de fallback si modèle M2 absent
        if !m2_loaded {
            let pole = commands.spawn((
                Mesh3d(meshes.add(Cylinder::new(0.18, 1.2))),
                MeshMaterial3d(materials.add(StandardMaterial {
                    base_color: color,
                    metallic: 0.2,
                    perceptual_roughness: 0.7,
                    ..default()
                })),
                Transform::from_xyz(0.0, 0.6, 0.0),
            )).id();
            commands.entity(root_id).add_child(pole);
        }

        // Anneau d'aura runique au sol sous le totem
        let aura_ring = commands.spawn((
            Mesh3d(meshes.add(Torus::new(0.35, 0.55))),
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color: color,
                emissive: LinearRgba::from(color) * 4.0,
                unlit: true,
                alpha_mode: AlphaMode::Add,
                ..default()
            })),
            Transform::from_xyz(0.0, 0.04, 0.0),
        )).id();
        commands.entity(root_id).add_child(aura_ring);

        // Lumière ponctuelle élémentaire
        let light = commands.spawn((
            PointLight {
                color,
                intensity: 15_000.0,
                range: 4.5,
                shadow_maps_enabled: false,
                ..default()
            },
            Transform::from_xyz(0.0, 0.7, 0.0),
        )).id();
        commands.entity(root_id).add_child(light);

        info!("TSK-411: Totem [{name}] ({element:?}) spawné en 3D à {world_pos:?}");
    }

    // 2. Mise à jour des timers, pulsations périodiques et expiration (TSK-413)
    for (entity, mut totem, tf) in active_totems_q.iter_mut() {
        totem.timer.tick(time.delta());

        if totem.pulse_timer.tick(time.delta()).just_finished() {
            let color = totem.element.color();
            let totem_pos = tf.translation;
            let particle_kind = match totem.element {
                TotemElement::Water => crate::particle_vfx::ParticleEffectKind::HealSparkles,
                TotemElement::Fire => crate::particle_vfx::ParticleEffectKind::Flamestrike,
                TotemElement::Earth => crate::particle_vfx::ParticleEffectKind::Consecration,
                TotemElement::Air => crate::particle_vfx::ParticleEffectKind::ArcaneSpiral,
            };
            // TSK-453 / DEC-025 : rendu GPU réel du sort de totem en priorité sur le repli procédural
            if !quest3d_vfx::spawn_spell_vfx_layers(&mut commands, &vfx_catalog, &hanabi_assets, totem.spell_id, totem_pos, quest3d_vfx::VfxPhase::Cast, None) {
                crate::particle_vfx::spawn_aoe_particle_emitter(&mut commands, totem_pos, 2.5, particle_kind, 1.2);
            }

            // Onde d'impact élémentaire au sol
            commands.spawn((
                Mesh3d(meshes.add(Torus::new(0.4, 0.6))),
                MeshMaterial3d(materials.add(StandardMaterial {
                    base_color: color,
                    emissive: LinearRgba::from(color) * 5.0,
                    unlit: true,
                    alpha_mode: AlphaMode::Add,
                    ..default()
                })),
                Transform::from_translation(totem_pos + Vec3::Y * 0.08),
                quest3d_vfx::SpellImpactFx {
                    timer: Timer::from_seconds(0.8, TimerMode::Once),
                    max_duration: 0.8,
                    initial_scale: 0.5,
                    target_scale: 3.5,
                },
            ));
        }

        if totem.timer.is_finished() {
            info!("TSK-411: Totem [{}] ({:?}) expiré et retiré", totem.name, totem.element);
            commands.entity(entity).despawn();
        }
    }
}

/// TSK-503 : fait disparaître toute entité VFX marquée [`quest3d_vfx::ChannelLinkedVfx`]
/// (zone au sol, ou tout autre type de VFX rattaché à une canalisation via
/// `spawn_ground_aoe_effect`/`spawn_spell_vfx_instance`) dès que la canalisation réseau qui la
/// porte se termine -- naturellement (`remaining_ms == 0` reçu) ou par interruption (le serveur
/// cesse d'envoyer `MSG_CHANNEL_UPDATE` pour ce lanceur, l'entrée est alors absente de
/// `ActiveChannels`). Généralise l'ancien `sync_ground_aoe_with_channel_system`, qui ne
/// s'appliquait qu'à `GroundAoeAreaFx`, à tout type de VFX de sort canalisé -- avant ce
/// système, la durée de vie d'un tel VFX était uniquement pilotée par son timer local fixe,
/// sans lien avec la vraie fin de canalisation côté serveur -- un sort interrompu laissait le
/// VFX visible plusieurs secondes de trop, un sort dont la durée réelle différait de la
/// constante de repli (rang, buffs) ne correspondait pas non plus à l'animation.
/// Les VFX sans [`quest3d_vfx::ChannelLinkedVfx`] (sorts instantanés : Consécration,
/// Choc de flammes...) gardent leur timer local, seule source de vérité disponible pour eux.
pub fn sync_channel_linked_vfx_system(
    mut commands: Commands,
    channels: Res<ActiveChannels>,
    linked_q: Query<(Entity, &quest3d_vfx::ChannelLinkedVfx)>,
) {
    if !channels.is_changed() {
        return;
    }
    for (entity, linked) in &linked_q {
        if channels.remaining_secs(linked.caster_guid, linked.spell_id).is_none() {
            commands.entity(entity).despawn();
        }
    }
}

#[cfg(test)]
mod cleanup_policy_tests {
    use super::*;
    use bevy_hanabi::EffectAsset;
    use crate::camera_follow::Avatar;

    /// TSK-503 : le serveur signale la fin d'une canalisation de la même façon qu'elle soit
    /// naturelle, causée par une interruption (déplacement, dégât...) ou par la mort de la
    /// cible -- dans tous les cas l'entrée disparaît de `ActiveChannels` (`MSG_CHANNEL_UPDATE`
    /// avec `remaining_ms == 0`, ou absence de mise à jour). `sync_channel_linked_vfx_system`
    /// doit donc nettoyer tout VFX marqué `ChannelLinkedVfx` dans ces trois cas, sans affecter
    /// les canalisations d'autres lanceurs toujours actives.
    #[test]
    fn channel_end_despawns_only_its_own_linked_vfx() {
        let mut world = World::new();
        world.init_resource::<ActiveChannels>();
        world.resource_mut::<ActiveChannels>().0.insert(7, ChannelState {
            spell_id: 99, duration_ms: 3000, remaining_ms: 3000,
        });
        world.resource_mut::<ActiveChannels>().0.insert(8, ChannelState {
            spell_id: 50, duration_ms: 3000, remaining_ms: 3000,
        });
        let interrupted_or_dead_target = world.spawn(
            quest3d_vfx::ChannelLinkedVfx { caster_guid: 7, spell_id: 99 }).id();
        let still_channeling = world.spawn(
            quest3d_vfx::ChannelLinkedVfx { caster_guid: 8, spell_id: 50 }).id();

        let mut schedule = Schedule::default();
        schedule.add_systems(sync_channel_linked_vfx_system);
        schedule.run(&mut world);
        assert!(world.get_entity(interrupted_or_dead_target).is_ok());
        assert!(world.get_entity(still_channeling).is_ok());

        // Interruption ou mort de la cible du lanceur 7 : son entrée disparaît de
        // `ActiveChannels`, celle du lanceur 8 reste active.
        world.resource_mut::<ActiveChannels>().0.remove(&7);
        schedule.run(&mut world);
        assert!(world.get_entity(interrupted_or_dead_target).is_err(),
            "le VFX du lanceur interrompu/dont la cible est morte doit disparaître");
        assert!(world.get_entity(still_channeling).is_ok(),
            "le VFX d'une canalisation encore active ne doit pas être affecté");
    }

    fn minimal_casting_app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<Assets<Image>>();
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<StandardMaterial>>();
        app.init_resource::<Assets<EffectAsset>>();
        app.init_resource::<HanabiVfxAssets>();
        app.init_resource::<SpellVfxCatalog>();
        app.init_resource::<WorldStatusRes>();
        app.init_resource::<PlayerCastingState>();
        app.init_resource::<CombatLog>();
        app.add_systems(Update, update_player_casting_system);
        app
    }

    /// TSK-428 : en jeu, la fin du minuteur de la pierre de foyer ne deplace pas l'avatar ; hors
    /// connexion, l'ancien comportement local demeure.
    #[test]
    fn la_pierre_de_foyer_n_avance_pas_l_avatar_en_jeu() {
        for (statut, attendu) in [
            (crate::net_movement::WorldStatus::InWorld { player_guid: 1, map_id: 0 }, None),
            (crate::net_movement::WorldStatus::Idle, Some((10.0, 20.0, 30.0))),
        ] {
            let mut app = minimal_casting_app();
            app.init_resource::<crate::net_movement::ServerLoginPos>();
            let stats = crate::net_entities::PlayerStats {
                bind_point: Some(crate::net_entities::BindPoint { x: 10.0, y: 20.0, z: 30.0, map_id: 0, zone_id: 12 }),
                ..Default::default()
            };
            app.insert_resource(stats);
            app.world_mut().resource_mut::<WorldStatusRes>().0 = statut;
            app.world_mut().spawn((Avatar, Transform::default()));
            {
                let mut casting = app.world_mut().resource_mut::<PlayerCastingState>();
                casting.is_casting = true;
                casting.spell_id = 8690;
                casting.spell_name = "Pierre de foyer".into();
                casting.cast_time = 0.0;
                casting.is_hearthstone = true;
            }
            app.update();
            assert!(!app.world().resource::<PlayerCastingState>().is_casting);
            assert_eq!(app.world().resource::<crate::net_movement::ServerLoginPos>().pos, attendu);
        }
    }

    /// TSK-613 : l'interruption par le deplacement est relayee au Lua (`UNIT_SPELLCAST_INTERRUPTED`).
    #[test]
    fn le_deplacement_pendant_l_incantation_signale_l_interruption() {
        let mut app = minimal_casting_app();
        let avatar = app.world_mut().spawn((Avatar, Transform::default())).id();
        {
            let mut casting = app.world_mut().resource_mut::<PlayerCastingState>();
            casting.is_casting = true;
            casting.spell_id = 133;
            casting.spell_name = "Boule de feu".into();
            casting.cast_time = 3.0;
            casting.interruptible_on_move = true;
            casting.start_pos = Vec3::ZERO;
        }
        app.update();
        assert!(app.world().resource::<PlayerCastingState>().fins.is_empty());
        app.world_mut().get_mut::<Transform>(avatar).unwrap().translation = Vec3::new(1.0, 0.0, 0.0);
        app.update();
        let casting = app.world().resource::<PlayerCastingState>();
        assert!(!casting.is_casting);
        assert_eq!(casting.fins, vec![FinIncantation { motif: MotifFin::Interruption, spell_id: 133, nom: "Boule de feu".into() }]);
        assert_eq!(casting.interruption_locale, Some(133));
    }

    /// TSK-503 : une incantation interrompue (déplacement, ou `CombatEvent::CastFailed` reçu
    /// du serveur qui remet `is_casting` à `false`, cf. `net_entities.rs`) doit despawn le VFX
    /// de precast déjà en cours, pas seulement arrêter la barre d'incantation.
    #[test]
    fn cast_interruption_despawns_precast_vfx() {
        let mut app = minimal_casting_app();
        app.world_mut().spawn((Avatar, Transform::default()));
        {
            let mut casting = app.world_mut().resource_mut::<PlayerCastingState>();
            casting.is_casting = true;
            casting.spell_id = 133;
            casting.spell_name = "Boule de feu".into();
            casting.cast_time = 3.0;
            casting.elapsed = 0.0;
            casting.start_pos = Vec3::ZERO;
        }
        app.update();
        assert_eq!(app.world_mut().query::<&SpellVisualInstance>().iter(app.world()).count(), 1,
            "le precast doit apparaître pendant l'incantation");

        app.world_mut().resource_mut::<PlayerCastingState>().is_casting = false;
        app.update();
        assert_eq!(app.world_mut().query::<&SpellVisualInstance>().iter(app.world()).count(), 0,
            "le precast doit disparaître dès l'interruption du cast");
    }
}

#[cfg(test)]
mod tests_tsk813_formes {
    use super::*;

    fn forme(sort: u32) -> Option<u8> {
        match sort {
            768 => Some(1),
            783 => Some(3),
            1066 => Some(4),
            5487 => Some(5),
            9634 => Some(8),
            40120 => Some(27),
            33943 => Some(29),
            _ => None,
        }
    }

    #[test]
    fn les_formes_viennent_des_sorts_connus_avec_les_numeros_du_serveur() {
        // Ordre d'apprentissage quelconque, sort ordinaire au milieu : seul compte le sort de forme.
        let connus = [5487, 774, 783, 768, 9634, 1066, 33943, 40120, 8921];
        let formes = formes_connues(&connus, &forme, &|s| Some(format!("sort{s}")), &|_| None);
        let numeros: Vec<u8> = formes.iter().map(|f| f.0).collect();
        assert_eq!(numeros, vec![1, 3, 4, 5, 8, 27, 29], "triées par numéro de forme du serveur");
        assert_eq!(formes[0].3, 768, "Félin = forme 1 -> sort 768, et non Ours");
        assert_eq!(formes[3].3, 5487, "Ours = forme 5");
    }

    #[test]
    fn un_personnage_sans_sort_de_forme_n_a_aucun_bouton() {
        let formes = formes_connues(&[774, 8921, 1126], &forme, &|_| None, &|_| None);
        assert!(formes.is_empty());
    }

    #[test]
    fn un_sort_de_forme_en_double_ne_double_pas_le_bouton() {
        // Deux sorts menant à la même forme (deux rangs) : un seul bouton, le premier connu.
        let double = |s: u32| if s == 100 || s == 101 { Some(5) } else { None };
        let formes = formes_connues(&[100, 101], &double, &|_| None, &|_| None);
        assert_eq!(formes.len(), 1);
        assert_eq!(formes[0].3, 100);
    }

    /// TSK-814 : présences et auras. Un seul bouton par groupe (le rang connu le plus haut), forme 0,
    /// rangées après les formes ; l'état vient des auras portées, pas d'un numéro de forme.
    #[test]
    fn les_presences_et_les_auras_ont_un_bouton_par_groupe_de_rangs() {
        let connus = [465, 10290, 643, 7294, 48263, 48265, 48266, 133];
        let formes = formes_connues(&connus, &forme, &|s| Some(format!("sort{s}")), &|_| None);
        let sorts: Vec<u32> = formes.iter().map(|f| f.3).collect();
        assert_eq!(sorts, vec![48266, 48263, 48265, 643, 7294], "dévotion : le plus haut rang connu (643, rang 3)");
        assert!(formes.iter().all(|f| f.0 == 0));
        // Avec une forme du serveur, la forme passe devant.
        let mixte = formes_connues(&[768, 48266], &forme, &|_| None, &|_| None);
        assert_eq!(mixte.iter().map(|f| f.0).collect::<Vec<_>>(), vec![1, 0]);
    }

    #[test]
    fn le_bouton_d_une_presence_suit_l_aura_portee_et_une_seule_est_allumee() {
        assert!(posture_active(48266, &[48266]));
        assert!(!posture_active(48263, &[48266]), "une autre présence n'allume pas ce bouton");
        assert!(posture_active(10290, &[643]), "l'aura d'un autre rang du même groupe allume le bouton");
        assert!(!posture_active(10290, &[]), "mort : plus d'aura, plus de bouton allumé");
        assert!(!posture_active(133, &[133]), "hors liste");
    }

    /// TSK-814 : chaque rang de la liste est bien un sort du client 3.3.5a, et un groupe n'a qu'un nom.
    #[test]
    fn les_groupes_de_postures_ne_portent_qu_un_nom_dans_spell_dbc() {
        let cache = crate::icon_cache::IconCache::new();
        if cache.get_spell_name(465).is_none() {
            return; // pas de client 3.3.5a monté sur cette machine
        }
        for groupe in POSTURES {
            let noms: std::collections::BTreeSet<_> = groupe.iter().map(|&s| cache.get_spell_name(s).map(str::to_string)).collect();
            eprintln!("{groupe:?} -> {noms:?}");
            assert_eq!(noms.len(), 1, "{groupe:?} : {noms:?}");
            assert!(noms.iter().next().unwrap().is_some(), "{groupe:?} absent de Spell.dbc");
        }
    }
}

#[cfg(test)]
mod tests_tsk613_fins {
    use super::*;

    fn en_cours(id: u32) -> PlayerCastingState {
        PlayerCastingState { is_casting: true, spell_id: id, spell_name: "Trait de feu".into(), cast_time: 3.0, ..Default::default() }
    }

    #[test]
    fn un_refus_du_serveur_arrete_la_barre_et_signale_l_echec() {
        let mut c = en_cours(133);
        c.echec_serveur(133, 12, || unreachable!("le nom de l'incantation en cours sert"));
        assert!(!c.is_casting);
        assert_eq!(c.fins, vec![FinIncantation { motif: MotifFin::Echec, spell_id: 133, nom: "Trait de feu".into() }]);
    }

    #[test]
    fn un_refus_d_un_sort_instantane_est_signale_sans_toucher_l_incantation() {
        let mut c = en_cours(133);
        c.echec_serveur(2139, 27, || "Contresort".into());
        assert!(c.is_casting, "l'incantation du Trait de feu continue");
        assert_eq!(c.fins[0].motif, MotifFin::EchecSilencieux);
        assert_eq!(c.fins[0].nom, "Contresort");
        assert_eq!(MotifFin::EchecSilencieux.evenement(), "UNIT_SPELLCAST_FAILED_QUIET");
    }

    #[test]
    fn l_interruption_serveur_est_signalee_une_fois() {
        let mut c = en_cours(133);
        assert!(c.interruption_serveur(133, || "x".into()), "l'incantation suivie : la recharge globale tombe");
        assert!(!c.is_casting);
        assert_eq!(c.fins.len(), 1);
        assert_eq!(c.fins[0].motif.evenement(), "UNIT_SPELLCAST_INTERRUPTED");
    }

    #[test]
    fn l_interruption_locale_n_est_pas_doublee_par_la_confirmation_du_serveur() {
        let mut c = en_cours(133);
        c.interrompre_localement();
        assert!(!c.is_casting);
        assert!(c.interruption_serveur(133, || "Trait de feu".into()));
        assert_eq!(c.fins.len(), 1, "le SMSG_SPELL_FAILURE qui confirme l'annulation ne redouble pas");
        // Une interruption suivante du meme sort, relance entre-temps, est bien signalee.
        c.is_casting = true;
        c.interruption_serveur(133, || "Trait de feu".into());
        assert_eq!(c.fins.len(), 2);
        // Sans incantation en cours, l'annulation locale ne signale rien.
        c.interrompre_localement();
        assert_eq!(c.fins.len(), 2);
    }

    /// Les deux paquets qu'AzerothCore (`Spell::SendInterrupted`) envoie au lanceur pour une
    /// interruption : `SMSG_SPELL_FAILURE` puis `SMSG_SPELL_FAILED_OTHER`, meme corps (GUID compacte,
    /// compteur, sort, raison 40 = INTERRUPTED). Fixture synthetique au format du serveur.
    fn interruption_d_azerothcore(lanceur: u64, sort: u32) -> Vec<quest3d_net::world::combat::CombatEvent> {
        use quest3d_net::packet::Packet;
        use quest3d_net::world::opcodes;
        [opcodes::SMSG_SPELL_FAILURE, opcodes::SMSG_SPELL_FAILED_OTHER]
            .into_iter()
            .flat_map(|op| {
                let mut p = Packet::new(op);
                p.write_packed_guid(lanceur);
                p.write_u8(3);
                p.write_u32(sort);
                p.write_u8(40);
                quest3d_net::world::dispatch::dispatch_packet(Packet::with_data(op, p.data))
            })
            .filter_map(|e| match e {
                quest3d_net::world::WorldEvent::Combat(c) => Some(*c),
                _ => None,
            })
            .collect()
    }

    fn appliquer(c: &mut PlayerCastingState, evenements: &[quest3d_net::world::combat::CombatEvent]) -> Vec<Option<bool>> {
        evenements
            .iter()
            .map(|e| match e {
                quest3d_net::world::combat::CombatEvent::SpellFailure { spell_id, autres, .. } => c.fin_annoncee_par_le_serveur(*spell_id, *autres, || "Trait de feu".into()),
                autre => panic!("evenement inattendu {autre:?}"),
            })
            .collect()
    }

    #[test]
    fn tsk607_l_interruption_et_sa_copie_pour_les_autres_ne_font_qu_un_evenement() {
        let evenements = interruption_d_azerothcore(0x42, 133);
        assert_eq!(evenements.len(), 2, "les deux paquets se decodent");
        // Interruption decidee par le serveur (degats, silence) pendant l'incantation.
        let mut c = en_cours(133);
        assert_eq!(appliquer(&mut c, &evenements), vec![Some(true), None]);
        assert!(!c.is_casting);
        assert_eq!(c.fins.len(), 1, "un seul UNIT_SPELLCAST_INTERRUPTED");
        assert_eq!(c.fins[0].motif.evenement(), "UNIT_SPELLCAST_INTERRUPTED");
        // Interruption par le deplacement (le client annule, `CMSG_CANCEL_CAST`), puis la confirmation.
        let mut c = en_cours(133);
        c.interrompre_localement();
        assert_eq!(appliquer(&mut c, &evenements), vec![Some(true), None]);
        assert_eq!(c.fins.len(), 1, "l'annulation locale et ses deux confirmations : un evenement");
        // Paquets tronques : aucun evenement, l'incantation continue.
        use quest3d_net::packet::Packet;
        use quest3d_net::world::opcodes;
        for coupe in [0usize, 1, 3, 6] {
            let mut p = Packet::new(opcodes::SMSG_SPELL_FAILURE);
            p.write_packed_guid(0x42);
            p.write_u8(3);
            p.write_u32(133);
            p.write_u8(40);
            let tronque = p.data[..coupe].to_vec();
            assert!(quest3d_net::world::dispatch::dispatch_packet(Packet::with_data(opcodes::SMSG_SPELL_FAILURE, tronque)).is_empty(), "{coupe} octets");
        }
    }
}

#[cfg(test)]
mod tests_tsk428_foyer {
    use super::*;
    use crate::net_movement::WorldStatus;

    #[test]
    fn en_jeu_la_pierre_de_foyer_attend_le_serveur() {
        assert!(!teleportation_locale_du_foyer(&WorldStatus::InWorld { player_guid: 1, map_id: 0 }));
        assert!(teleportation_locale_du_foyer(&WorldStatus::Idle));
        assert!(teleportation_locale_du_foyer(&WorldStatus::Disconnected(String::new())));
    }
}

#[cfg(test)]
mod tests_tsk802_recharge_globale {
    use super::*;

    fn table() -> RechargesDuClient {
        let mut t = RechargesDuClient::default();
        // Boule de feu (133), Attaque pernicieuse (1752, melee 1 s), Tir des arcanes (3044, distance).
        t.1.insert(133, RechargeGlobaleDuSort::depuis_colonnes(133, 1500, 0, 1).unwrap());
        t.1.insert(1752, RechargeGlobaleDuSort::depuis_colonnes(133, 1000, 0x10, 2).unwrap());
        t.1.insert(3044, RechargeGlobaleDuSort::depuis_colonnes(133, 1500, 0x2, 3).unwrap());
        t
    }

    #[test]
    fn un_sort_sans_start_recovery_ne_declenche_aucune_recharge_globale() {
        assert_eq!(RechargeGlobaleDuSort::depuis_colonnes(0, 1500, 0, 1), None);
        assert_eq!(RechargeGlobaleDuSort::depuis_colonnes(133, 0, 0, 1), None);
        let mut r = SpellCooldowns::default();
        declencher_recharge_globale(&mut r, Some(&table()), 75, None);
        assert_eq!(r.gcd, 0.0, "Tir automatique (absent de la table) : pas de recharge globale");
        declencher_recharge_globale(&mut r, Some(&table()), 6603, None);
        assert_eq!(r.gcd, 0.0);
    }

    #[test]
    fn la_hate_reduit_la_recharge_des_sorts_jusqu_a_une_seconde() {
        let t = table();
        assert_eq!(t.recharge_globale(133, None), 1.5);
        assert!((t.recharge_globale(133, Some(0.8)) - 1.2).abs() < 1e-5, "25 % de hate : 1,2 s");
        assert_eq!(t.recharge_globale(133, Some(0.5)), 1.0, "plancher 1 s");
        assert_eq!(t.recharge_globale(133, Some(1.3)), 1.5, "un ralentissement ne depasse pas 1,5 s");
    }

    #[test]
    fn la_hate_ne_touche_ni_la_melee_ni_le_tir() {
        let t = table();
        assert_eq!(t.recharge_globale(1752, Some(0.8)), 1.0);
        assert_eq!(t.recharge_globale(3044, Some(0.8)), 1.5);
    }

    #[test]
    fn sans_spell_dbc_la_recharge_reste_a_une_seconde_et_demie() {
        let mut r = SpellCooldowns::default();
        declencher_recharge_globale(&mut r, Some(&RechargesDuClient::default()), 133, Some(0.8));
        assert_eq!((r.gcd, r.gcd_total), (1.5, 1.5));
        let mut r = SpellCooldowns::default();
        declencher_recharge_globale(&mut r, Some(&table()), 133, Some(0.8));
        assert!((r.gcd_total - 1.2).abs() < 1e-5);
    }

    /// Colonnes lues dans le vrai `Spell.dbc` 3.3.5a (`QUEST3D_MPQ_CLIENT`).
    #[test]
    fn les_colonnes_du_spell_dbc_donnent_les_recharges_attendues() {
        let Ok(data) = std::env::var("QUEST3D_MPQ_CLIENT") else {
            eprintln!("QUEST3D_MPQ_CLIENT absent : test ignore");
            return;
        };
        let racine = std::path::Path::new(&data);
        let locales: Vec<std::path::PathBuf> = std::fs::read_dir(racine).into_iter().flatten().flatten()
            .map(|e| e.path()).filter(|p| p.is_dir() && p.file_name().is_some_and(|n| n.len() == 4)).collect();
        let Ok(mpq) = quest3d_mpq::MpqSet::open(racine, &locales) else {
            eprintln!("client MPQ illisible : test ignore");
            return;
        };
        let t = RechargesDuClient::load(&mpq);
        assert!(t.1.len() > 1000, "{} sorts a recharge globale", t.1.len());
        assert_eq!(t.1.get(&133), Some(&RechargeGlobaleDuSort { ms: 1500, hate: true }), "Boule de feu");
        assert_eq!(t.1.get(&1752).map(|g| g.ms), Some(1000), "Attaque pernicieuse : 1 s");
        assert_eq!(t.1.get(&1752).map(|g| g.hate), Some(false));
        assert_eq!(t.1.get(&3044).map(|g| g.hate), Some(false), "Tir des arcanes : tir a distance");
        assert_eq!(t.1.get(&75), None, "Tir automatique : aucune");
        assert_eq!(t.1.get(&6603), None, "Attaque : aucune");
        assert_eq!(t.secondes(8690), 1800.0, "pierre de foyer, colonnes 29/30 inchangees");
    }
}
