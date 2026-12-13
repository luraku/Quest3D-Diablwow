//! TSK-170 / TSK-184 -- État de bascule du sac à dos.
//!
//! TSK-454 étape 2.3 : le rendu egui du sac à dos (grille 16 emplacements +
//! sacs équipés + monnaie) a été retiré et remplacé par le portage FrameXML
//! natif `inventory_native::container_native_ui_system` (`ContainerFrame`).
//! Ce module ne conserve que l'état de bascule d'ouverture, partagé entre les
//! deux (la touche `B` et le bouton de fermeture natif pilotent la même
//! ressource `InventoryOpen`).

use bevy::prelude::*;

use crate::keybindings::{action_just_pressed, Action, KeyBindings};

#[derive(Resource, Default)]
pub struct InventoryOpen(pub bool);

pub fn inventory_toggle_system(
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<KeyBindings>,
    mut open: ResMut<InventoryOpen>,
) {
    if action_just_pressed(&bindings, &keys, Action::ToggleInventory) {
        open.0 = !open.0;
    }
}
