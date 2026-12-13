//! Plugin Bevy `GuiPlugin` : enregistre les ressources et systèmes du moteur
//! de widgets FrameXML (TSK-440, Tier 2 du découpage acté en TSK-436/DEC-024).

use bevy::prelude::*;

use crate::drag::{update_drag_cursor_system, CursorState};
use crate::focus::{keyboard_text_input_system, ClavierInterface, GuiFocusState};
use crate::input::{gui_input_system, gui_mouse_wheel_system, GuiInputEvent, GuiInputState, MoletteInterface};
use crate::render::{decouper_les_entites_system, spawn_gui_entities_system, GuiModelTargets, GuiState, GuiTextureCache};

pub struct GuiPlugin;

impl Plugin for GuiPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(bevy::sprite_render::Material2dPlugin::<crate::additif::MateriauAdditif>::default())
            .init_resource::<GuiState>()
            .init_resource::<GuiTextureCache>()
            .init_resource::<GuiModelTargets>()
            .init_resource::<GuiInputState>()
            .init_resource::<GuiFocusState>()
            .init_resource::<CursorState>()
            .init_resource::<MoletteInterface>()
            .init_resource::<ClavierInterface>()
            .add_message::<GuiInputEvent>()
            .add_systems(
                Update,
                (
                    spawn_gui_entities_system,
                    decouper_les_entites_system,
                    gui_input_system,
                    gui_mouse_wheel_system,
                    keyboard_text_input_system,
                    update_drag_cursor_system,
                )
                    .chain(),
            );
        // NB : `spawn_gui_entities_system` respawn les entités quand `GuiState.dirty` change,
        // `gui_input_system` hit-teste ensuite l'état à jour (et émet OnDragStart/OnDragStop/
        // OnReceiveDrag, TSK-454), puis `keyboard_text_input_system` route la saisie clavier
        // vers l'`EditBox` focalisé, et enfin `update_drag_cursor_system` fait suivre l'icône
        // de glisser au curseur -- ordre garanti par `.chain()`.
    }
}
