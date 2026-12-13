//! TSK-149 / TSK-200 / TSK-207 / TSK-459 -- État partagé de la minimap
//! (visibilité, niveau de zoom). Le rendu est le panneau FrameXML natif
//! `minimap_native::minimap_native_ui_system` (TSK-459 phase 1) ; ce module
//! ne garde que les ressources et le raccourci de bascule (`Action::ToggleMinimap`).

use bevy::prelude::*;

use crate::keybindings::{action_just_pressed, Action, KeyBindings};

#[derive(Resource)]
pub struct MinimapVisible(pub bool);

impl Default for MinimapVisible {
    fn default() -> Self {
        Self(true) // Visible par défaut
    }
}

/// Niveau de zoom interactif de la minimap
#[derive(Resource)]
pub struct MinimapZoom {
    pub scale: f32,
    pub level: usize,
}

impl Default for MinimapZoom {
    fn default() -> Self {
        Self {
            scale: 1.5,
            level: 1,
        }
    }
}

pub const ZOOM_LEVELS: [f32; 4] = [1.0, 1.5, 2.2, 3.2];


pub fn minimap_toggle_system(
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<KeyBindings>,
    mut visible: ResMut<MinimapVisible>,
    registry: Option<Res<crate::gui_host::UiFamilyRegistry>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
) {
    if !action_just_pressed(&bindings, &keys, Action::ToggleMinimap) {
        return;
    }
    // TSK-541 : sous le FrameXML, la touche est celle du client
    // (`ToggleMinimap`, `Minimap.lua`).
    if registry.is_some_and(|r| r.is_lua(crate::gui_host::UiFamily::Minimap)) {
        if let Some(Ok(engine)) = lua_runtime.as_ref().map(|r| r.0.read()) {
            if let Err(e) = engine.lua.load("ToggleMinimap()").exec() {
                warn!("[minicarte] ToggleMinimap en echec : {e}");
            }
        }
        return;
    }
    visible.0 = !visible.0;
}

