//! TSK-104 / TSK-177 -- Journal de combat avec coloration dynamique
//!
//! Ne garde que la logique du raccourci clavier `Action::ToggleCombatLog`
//! (touche J), qui bascule désormais l'onglet `ChatTab::Combat` du panneau
//! de chat natif au lieu d'ouvrir une fenêtre egui séparée -- le rendu est
//! `chat_native::chat_native_ui_system` (TSK-459 phase 3). Les entrées
//! (`CombatLog`, `CombatLogKind`) restent dans `net_entities.rs`, inchangées.

use bevy::prelude::*;

use crate::chat_ui::{ChatLog, ChatTab, ChatVisible};
use crate::keybindings::{action_just_pressed, Action, KeyBindings};

/// TSK-459 phase 3 : touche J -> ouvre le chat sur l'onglet Combat, ou le
/// referme si cet onglet est déjà affiché (même sémantique de bascule que
/// l'ancienne fenêtre egui dédiée).
pub fn combat_log_toggle_system(
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<KeyBindings>,
    mut chat_visible: ResMut<ChatVisible>,
    mut chat_log: ResMut<ChatLog>,
) {
    if !action_just_pressed(&bindings, &keys, Action::ToggleCombatLog) {
        return;
    }

    if chat_visible.0 && chat_log.active_tab == ChatTab::Combat {
        chat_visible.0 = false;
    } else {
        chat_visible.0 = true;
        chat_log.active_tab = ChatTab::Combat;
    }
}
