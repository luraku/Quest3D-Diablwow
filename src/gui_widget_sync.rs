//! TSK-454 : petits utilitaires partagés pour synchroniser `GuiState`
//! (visibilité/texte/texture d'un widget nommé) depuis les systèmes natifs
//! consommateurs (`inventory_native`, `character_native`...), en ne
//! déclenchant un rechargement (`GuiState::load`) que si quelque chose a
//! réellement changé.

use quest3d_gui::GuiState;

pub fn set_visible(gui_state: &mut GuiState, name: &str, value: bool) -> bool {
    let Some(&idx) = gui_state.arena.by_name.get(name) else { return false };
    if gui_state.arena.nodes[idx].visible != value {
        gui_state.arena.nodes[idx].visible = value;
        true
    } else {
        false
    }
}

pub fn set_text(gui_state: &mut GuiState, name: &str, value: &str) -> bool {
    let Some(&idx) = gui_state.arena.by_name.get(name) else { return false };
    if gui_state.arena.nodes[idx].text.as_deref() != Some(value) {
        gui_state.arena.nodes[idx].text = Some(value.to_string());
        true
    } else {
        false
    }
}

pub fn set_texture(gui_state: &mut GuiState, name: &str, value: &str) -> bool {
    let Some(&idx) = gui_state.arena.by_name.get(name) else { return false };
    let new_value = if value.is_empty() { None } else { Some(value.to_string()) };
    if gui_state.arena.nodes[idx].texture_file != new_value {
        gui_state.arena.nodes[idx].texture_file = new_value;
        true
    } else {
        false
    }
}

pub fn set_tex_coords(gui_state: &mut GuiState, name: &str, coords: (f32, f32, f32, f32)) -> bool {
    let Some(&idx) = gui_state.arena.by_name.get(name) else { return false };
    if gui_state.arena.nodes[idx].tex_coords != Some(coords) {
        gui_state.arena.nodes[idx].tex_coords = Some(coords);
        true
    } else {
        false
    }
}

pub fn set_color(gui_state: &mut GuiState, name: &str, value: (f32, f32, f32, f32)) -> bool {
    let Some(&idx) = gui_state.arena.by_name.get(name) else { return false };
    if gui_state.arena.nodes[idx].color != Some(value) {
        gui_state.arena.nodes[idx].color = Some(value);
        true
    } else {
        false
    }
}

pub fn set_offset(gui_state: &mut GuiState, name: &str, offset_x: f32, offset_y: f32) -> bool {
    let Some(&idx) = gui_state.arena.by_name.get(name) else { return false };
    let Some(anchor) = gui_state.arena.nodes[idx].anchors.first_mut() else { return false };
    if anchor.offset_x != offset_x || anchor.offset_y != offset_y {
        anchor.offset_x = offset_x;
        anchor.offset_y = offset_y;
        true
    } else {
        false
    }
}

/// Fixe la fraction de remplissage [0,1] d'un `WidgetKind::StatusBar` (vie, mana,
/// incantation...). Voir `quest3d_gui::render::statusbar_fill_rect` pour le calcul
/// de rendu correspondant.
pub fn set_value(gui_state: &mut GuiState, name: &str, value: f32) -> bool {
    let Some(&idx) = gui_state.arena.by_name.get(name) else { return false };
    let clamped = value.clamp(0.0, 1.0);
    if gui_state.arena.nodes[idx].value != Some(clamped) {
        gui_state.arena.nodes[idx].value = Some(clamped);
        true
    } else {
        false
    }
}

pub fn set_width(gui_state: &mut GuiState, name: &str, width: f32) -> bool {
    let Some(&idx) = gui_state.arena.by_name.get(name) else { return false };
    if gui_state.arena.nodes[idx].width != Some(width) {
        gui_state.arena.nodes[idx].width = Some(width);
        true
    } else {
        false
    }
}

pub fn reload(gui_state: &mut GuiState) {
    let arena = gui_state.arena.clone();
    let screen = gui_state.screen;
    gui_state.load(arena, screen);
}
