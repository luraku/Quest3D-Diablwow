//! TSK-274 : Système de Gestion & Interface de Familier (PetActionBar, PetFrameUI, Commandes Réseau)
//! Fournit la barre d'action du familier, le cadre d'unité de familier sous le cadre joueur,
//! les commandes d'ordres / postures (Attaque, Suivre, Rester, Agressif, Défensif, Passif) et les sorts de pet.

use bevy::prelude::*;

use quest3d_net::world::WorldCommand;

use crate::combat_target::CurrentTarget;
use crate::net_entities::{CombatLog, CombatLogKind, NameCache};
use crate::net_movement::{WorldConnection, WorldStatus, WorldStatusRes};

// -----------------------------------------------------------------------------
// Énumérations & Actions du Familier
// -----------------------------------------------------------------------------

/// Posture de réaction du familier
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PetReaction {
    Passive = 1,
    Defensive = 2,
    Aggressive = 3,
}

/// Commandes directes d'ordres au familier
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PetCommand {
    Attack = 1,
    Follow = 2,
    Stay = 3,
    #[allow(dead_code)]
    Dismiss = 4,
    #[allow(dead_code)]
    Abandon = 5,
}

/// Action configurable dans les 10 slots de la barre d'actions du familier
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PetSlotAction {
    Command(PetCommand),
    Reaction(PetReaction),
    Spell(u32),
    Empty,
}

/// Empaquette l'action au format wire WotLK CMSG_PET_ACTION
pub fn pack_pet_action(action: PetSlotAction) -> u32 {
    match action {
        PetSlotAction::Spell(spell_id) => spell_id & 0x00FFFFFF, // Type 0 (Spell)
        PetSlotAction::Command(cmd) => (1 << 24) | (cmd as u32 & 0x00FFFFFF), // Type 1 (Command)
        PetSlotAction::Reaction(react) => (2 << 24) | (react as u32 & 0x00FFFFFF), // Type 2 (Reaction)
        PetSlotAction::Empty => 0,
    }
}

// -----------------------------------------------------------------------------
// État Local du Familier
// -----------------------------------------------------------------------------

/// Ressource stockant l'état et les caractéristiques du familier du joueur local
#[derive(Resource, Clone)]
pub struct LocalPetState {
    pub active: bool,
    pub guid: u64,
    pub name: String,
    pub family: String,
    pub level: u32,
    pub health: u32,
    pub max_health: u32,
    pub focus: u32,
    pub max_focus: u32,
    pub happiness: u8, // 1: Mécontent, 2: Content, 3: Heureux (+25% dégâts)
    pub reaction: PetReaction,
    pub action_bar: [PetSlotAction; 10],
    pub autocast_spells: [bool; 10],
}

impl Default for LocalPetState {
    fn default() -> Self {
        Self {
            active: false,
            guid: 0x1000_0001,
            name: "Loup des bois".to_string(),
            family: "Loup".to_string(),
            level: 1,
            health: 120,
            max_health: 120,
            focus: 100,
            max_focus: 100,
            happiness: 3,
            reaction: PetReaction::Defensive,
            action_bar: [
                PetSlotAction::Command(PetCommand::Attack),
                PetSlotAction::Command(PetCommand::Follow),
                PetSlotAction::Command(PetCommand::Stay),
                PetSlotAction::Spell(16827), // Morsure / Claw
                PetSlotAction::Spell(2649),  // Grondement / Growl
                PetSlotAction::Spell(24394), // Célérité / Dash
                PetSlotAction::Empty,
                PetSlotAction::Reaction(PetReaction::Aggressive),
                PetSlotAction::Reaction(PetReaction::Defensive),
                PetSlotAction::Reaction(PetReaction::Passive),
            ],
            autocast_spells: [false, false, false, true, true, false, false, false, false, false],
        }
    }
}

// -----------------------------------------------------------------------------
// Exécution des Ordres du Familier
// -----------------------------------------------------------------------------

pub fn execute_pet_action_slot(
    slot_idx: usize,
    pet: &mut LocalPetState,
    target: &CurrentTarget,
    status: &WorldStatusRes,
    world_conn: &WorldConnection,
    combat_log: &mut CombatLog,
    name_cache: &NameCache,
) {
    if !pet.active || slot_idx >= 10 {
        return;
    }

    let action = pet.action_bar[slot_idx];
    if action == PetSlotAction::Empty {
        return;
    }

    let local_guid = match status.0 {
        WorldStatus::InWorld { player_guid, .. } => player_guid,
        _ => 0,
    };
    let target_guid = target.0.unwrap_or(local_guid);
    let packed = pack_pet_action(action);

    if let Ok(guard) = world_conn.handle.lock() {
        if let Some(handle) = guard.as_ref() {
            let _ = handle.commands_tx.send(WorldCommand::PetAction {
                pet_guid: pet.guid,
                action: packed,
                target_guid,
            });
        }
    }

    match action {
        PetSlotAction::Command(PetCommand::Attack) => {
            let target_name = {
                let entry = ((target_guid >> 24) & 0x00FFFFFF) as u32;
                name_cache.creatures.get(&entry).cloned().unwrap_or_else(|| format!("0x{target_guid:X}"))
            };
            combat_log.push(format!("Ordre au familier : Attaquer [{target_name}] !"), CombatLogKind::Info);
        }
        PetSlotAction::Command(PetCommand::Follow) => {
            combat_log.push("Ordre au familier : Suivre le maître.".to_string(), CombatLogKind::Info);
        }
        PetSlotAction::Command(PetCommand::Stay) => {
            combat_log.push("Ordre au familier : Rester sur place.".to_string(), CombatLogKind::Info);
        }
        PetSlotAction::Command(PetCommand::Dismiss) => {
            pet.active = false;
            combat_log.push("Familier renvoyé.".to_string(), CombatLogKind::Info);
        }
        PetSlotAction::Command(PetCommand::Abandon) => {
            pet.active = false;
            combat_log.push("Familier abandonné.".to_string(), CombatLogKind::Info);
        }
        PetSlotAction::Reaction(react) => {
            pet.reaction = react;
            let txt = match react {
                PetReaction::Aggressive => "Posture du familier : Agressif (attaque à vue)",
                PetReaction::Defensive => "Posture du familier : Défensif (riposte)",
                PetReaction::Passive => "Posture du familier : Passif (n'attaque pas)",
            };
            combat_log.push(txt.to_string(), CombatLogKind::Info);
        }
        PetSlotAction::Spell(spell_id) => {
            let (name, _, _, _) = crate::spell_ui::spell_info(spell_id);
            combat_log.push(format!("Familier : utilisation de [{name}]"), CombatLogKind::SpellCast);
        }
        PetSlotAction::Empty => {}
    }
}

// -----------------------------------------------------------------------------
// Systèmes ECS : Raccourcis Claviers (Ctrl+1 à Ctrl+10)
// -----------------------------------------------------------------------------

pub fn pet_input_system(
    keys: Res<ButtonInput<KeyCode>>,
    mut pet: ResMut<LocalPetState>,
    target: Res<CurrentTarget>,
    status: Res<WorldStatusRes>,
    world_conn: Res<WorldConnection>,
    mut combat_log: ResMut<CombatLog>,
    name_cache: Res<NameCache>,
) {
    if !pet.active {
        return;
    }

    let ctrl_pressed = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
    if !ctrl_pressed {
        return;
    }

    let slot_keys = [
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
        KeyCode::Digit0,
    ];

    for (slot_idx, key) in slot_keys.iter().enumerate() {
        if keys.just_pressed(*key) {
            execute_pet_action_slot(
                slot_idx,
                &mut pet,
                &target,
                &status,
                &world_conn,
                &mut combat_log,
                &name_cache,
            );
        }
    }
}

//
