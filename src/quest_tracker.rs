//! TSK-155 -- panneau des quêtes en cours du personnage (quest log serveur,
//! `PLAYER_QUEST_LOG_START` -- cf. `net_entities::QuestLog`), à distinguer
//! du statut !/? affiché au-dessus des PNJ donneurs de quête
//! (`questgiver_status.rs`).
//!
//! Titre affiché via `QuestTitles` (cache alimenté par les flux gossip/
//! questgiver déjà parsés, cf. son doc dans `net_entities.rs` -- pas de
//! round-trip `CMSG_QUEST_QUERY` dédié). Une quête acceptée avant que son
//! titre soit passé par ce cache (cas limite -- pas encore observé en
//! pratique, le client n'a pas d'autre moyen d'obtenir une quête que par
//! un PNJ) retombe sur `Quête #<id>`. Le texte d'objectifs (`QuestText::
//! objectives`) est affiché en complément des compteurs numériques quand
//! disponible dans le cache.

use bevy::prelude::*;

use crate::keybindings::{action_just_pressed, Action, KeyBindings};

#[derive(Resource, Default)]
pub struct QuestTrackerOpen(pub bool);

#[derive(Resource, Default)]
pub struct SelectedQuestId(pub Option<u32>);

/// TSK-744 -- Onglet actif dans le journal de quêtes (En cours vs Terminées).
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuestLogTab {
    #[default]
    Active,
    Completed,
}

/// TSK-744 -- Ensemble des quêtes complétées par le joueur, synchronisé avec
/// AzerothCore via `CMSG_QUERY_QUESTS_COMPLETED` (0x500) / `SMSG_QUERY_QUESTS_COMPLETED_RESPONSE` (0x501).
#[derive(Resource, Default, Debug, Clone)]
pub struct CompletedQuests {
    pub quest_ids: std::collections::HashSet<u32>,
    pub initial_query_sent: bool,
}

pub fn quest_tracker_toggle_system(
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<KeyBindings>,
    mut open: ResMut<QuestTrackerOpen>,
) {
    if action_just_pressed(&bindings, &keys, Action::ToggleQuestTracker) {
        open.0 = !open.0;
    }
}

