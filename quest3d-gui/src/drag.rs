//! Curseur de glisser-déposer (TSK-454 étape 1) : une fois `OnDragStart` émis par
//! `gui_input_system`, une icône flottante suit la souris jusqu'à `OnDragStop`.
//! L'icône par défaut est celle du premier widget `Texture` trouvé sous le widget
//! glissé (comportement suffisant pour les boutons de sort/objet, dont l'icône est
//! systématiquement un `Texture` enfant) ; un binding Lua pourra la surcharger plus
//! tard via `CursorState.icon` si un cas d'usage l'exige.

use bevy::prelude::*;

use crate::input::GuiInputEvent;
use crate::render::{load_texture, GuiFileSource, GuiState, GuiTextureCache};
use crate::widget::{Rect, WidgetKind};

/// Icône actuellement "tenue" par le curseur pendant un glisser en cours.
#[derive(Resource, Default)]
pub struct CursorState {
    pub icon: Option<Handle<Image>>,
    pub dragging_widget: Option<usize>,
}

/// Marque l'entité Bevy de l'icône flottant sous le curseur pendant un glisser.
#[derive(Component)]
pub struct CursorIconEntity;

/// Cherche le fichier de texture le plus approprié pour l'icône de glisser sous `idx` (priorité aux textures "Icon").
fn find_icon_texture(state: &GuiState, idx: usize) -> Option<String> {
    fn collect(state: &GuiState, idx: usize, out: &mut Vec<(String, String)>) {
        let Some(node) = state.arena.nodes.get(idx) else { return };
        if node.kind == Some(WidgetKind::Texture) {
            if let Some(file) = &node.texture_file {
                out.push((node.name.clone(), file.clone()));
            }
        }
        for &child in &node.children {
            collect(state, child, out);
        }
    }

    let mut textures = Vec::new();
    collect(state, idx, &mut textures);

    // 1. Privilégier un widget dont le nom contient "Icon"
    if let Some((_, file)) = textures.iter().find(|(name, _)| name.contains("Icon")) {
        return Some(file.clone());
    }
    // 2. Sinon privilégier une texture qui n'est ni un fond ni une bordure ni une surbrillance
    if let Some((_, file)) = textures.iter().find(|(name, _)| {
        !name.contains("Background")
            && !name.contains("Border")
            && !name.contains("Highlight")
            && !name.contains("Checked")
    }) {
        return Some(file.clone());
    }
    // 3. Repli sur la première texture trouvée
    textures.into_iter().next().map(|(_, file)| file)
}

/// `cursor` est attendu en unités d'interface (TSK-594), pas en pixels : la
/// conversion depuis la position fenêtre a lieu chez l'appelant.
fn cursor_to_world(cursor: Vec2, screen: Rect) -> Vec3 {
    Vec3::new(cursor.x - screen.w * 0.5, screen.h * 0.5 - cursor.y, 0.0)
}

/// Met à jour `CursorState` sur `OnDragStart`/`OnDragStop`, puis fait suivre l'icône
/// flottante (s'il y en a une) à la position courante du curseur.
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn update_drag_cursor_system(
    windows: Query<&Window>,
    state: Res<GuiState>,
    mut cursor: ResMut<CursorState>,
    mut events: MessageReader<GuiInputEvent>,
    mut images: ResMut<Assets<Image>>,
    mut cache: ResMut<GuiTextureCache>,
    source: Option<Res<GuiFileSource>>,
    mut commands: Commands,
    mut icon_q: Query<(Entity, &mut Transform, &mut Sprite), With<CursorIconEntity>>,
) {
    for ev in events.read() {
        match ev.script {
            "OnDragStart" => {
                cursor.dragging_widget = Some(ev.widget);
                let icon_file = find_icon_texture(&state, ev.widget);
                cursor.icon = match (icon_file, &source) {
                    (Some(file), Some(source)) => load_texture(&file, source, &mut images, &mut cache),
                    _ => None,
                };
            }
            "OnDragStop" => {
                cursor.dragging_widget = None;
                cursor.icon = None;
            }
            _ => {}
        }
    }

    let Ok(window) = windows.single() else { return };
    let cursor_pos = window.cursor_position();

    match (&cursor.icon, cursor_pos) {
        (Some(handle), Some(pos)) => {
            let world = cursor_to_world(pos * crate::ui_scale::pixels_vers_unites(window.height()), state.screen);
            if let Ok((_, mut transform, mut sprite)) = icon_q.single_mut() {
                transform.translation = world.with_z(1000.0);
                if sprite.image != *handle {
                    sprite.image = handle.clone();
                }
            } else {
                for (entity, _, _) in &icon_q {
                    if let Ok(mut cmd) = commands.get_entity(entity) {
                        cmd.try_despawn();
                    }
                }
                let mut sprite = Sprite::from_image(handle.clone());
                sprite.custom_size = Some(Vec2::splat(32.0));
                commands.spawn((sprite, Transform::from_translation(world.with_z(1000.0)), CursorIconEntity));
            }
        }
        _ => {
            for (entity, _, _) in &icon_q {
                if let Ok(mut cmd) = commands.get_entity(entity) {
                    cmd.try_despawn();
                }
            }
        }
    }
}
