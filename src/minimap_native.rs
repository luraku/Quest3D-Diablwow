//! Module `minimap_native` (TSK-459 phase 1) : remplacement natif FrameXML
//! du rendu procédural egui de `minimap::minimap_ui_system` par une caméra
//! secondaire top-down réelle (même mécanisme `RenderTarget::Image` +
//! `GuiModelTargets` que `model_widget.rs` pour l'aperçu d'avatar, mais
//! pointée sur le monde par défaut -- layer 0 -- plutôt que sur un clone de
//! mesh isolé, puisqu'il s'agit ici de capturer le vrai terrain/décor).
//!
//! Écarts assumés par rapport à l'ancien rendu egui :
//! - La carte est fixe "nord en haut" et ne tourne plus avec le heading du
//!   joueur (élimine le besoin de `MinimapHeightCache`/l'échantillonnage de
//!   hauteur ADT -- supprimés de `minimap.rs`) ; un point blanc fixe au
//!   centre représente le joueur au lieu d'une flèche orientée.
//! - Les blips (quêtes, PNJs, cadavres) sont un pool fixe de `Texture`
//!   colorées sans glyphe `?`/`!` superposé (`quest3d-gui` n'a pas de canevas
//!   de dessin libre) -- même idiome que les autres listes paginées.
//! - Pas de boussole N/E/S/W (superflue, la carte ne tournant plus).
//! - L'horloge reste statique "12:00" (limitation déjà présente avant ce
//!   portage, pas une régression introduite ici).

use bevy::camera::visibility::RenderLayers;
use bevy::camera::RenderTarget;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages};

use quest3d_gui::{GuiInputEvent, GuiModelTargets, GuiState};

use crate::camera_follow::Avatar;
use crate::combat_target::CurrentTarget;
use crate::gui_widget_sync::{reload, set_color, set_offset, set_text, set_visible};
use crate::menu::SpawnConfig;
use crate::minimap::{MinimapVisible, MinimapZoom, ZOOM_LEVELS};
use crate::net_entities::{NameplateStats, QuestgiverStatuses, RemoteEntity};

const MAX_BLIPS: usize = 24;
/// Rayon de vue en yards à `MinimapZoom::scale == 1.5` (même valeur que
/// l'ancien rendu egui), converti en mètres pour la caméra Bevy.
const BASE_VIEW_RADIUS_YD: f32 = 150.0;
const YARDS_PER_METER: f32 = 1.09361;

fn make_render_target(width: u32, height: u32, images: &mut Assets<Image>) -> Handle<Image> {
    let size = Extent3d { width: width.max(1), height: height.max(1), depth_or_array_layers: 1 };
    let mut image = Image::new_fill(
        size,
        TextureDimension::D2,
        &vec![0; (size.width * size.height * 4) as usize],
        TextureFormat::Rgba8UnormSrgb,
        bevy::asset::RenderAssetUsages::default(),
    );
    image.texture_descriptor.usage = TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | TextureUsages::RENDER_ATTACHMENT;
    images.add(image)
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn minimap_native_ui_system(
    mut gui_state: ResMut<GuiState>,
    visible: Res<MinimapVisible>,
    mut zoom: ResMut<MinimapZoom>,
    spawn_config: Res<SpawnConfig>,
    avatar_q: Query<&Transform, With<Avatar>>,
    tracked_q: Query<(&RemoteEntity, &Transform, Option<&NameplateStats>)>,
    questgiver_statuses: Res<QuestgiverStatuses>,
    target: Res<CurrentTarget>,
    mut gui_events: MessageReader<GuiInputEvent>,
    // TSK-928 : ne tourne qu'en famille `Minimap` native (`famille_native`, main.rs).
) {
    if !gui_state.arena.by_name.contains_key("MinimapCluster") {
        gui_events.clear();
        return;
    }

    let clicks: Vec<String> = gui_events.read().filter(|e| e.script == "OnClick").map(|e| e.widget_name.clone()).collect();
    for click in &clicks {
        if click == "MinimapZoomIn" && zoom.level < ZOOM_LEVELS.len() - 1 {
            zoom.level += 1;
            zoom.scale = ZOOM_LEVELS[zoom.level];
        } else if click == "MinimapZoomOut" && zoom.level > 0 {
            zoom.level -= 1;
            zoom.scale = ZOOM_LEVELS[zoom.level];
        }
    }

    let mut modified = set_visible(&mut gui_state, "MinimapCluster", visible.0);
    if !visible.0 {
        if modified {
            reload(&mut gui_state);
        }
        return;
    }

    let zone_name = match spawn_config.continent {
        "0" | "azeroth" => "Royaumes de l'Est",
        "1" | "kalimdor" => "Kalimdor",
        "530" | "expansion01" => "Outreterre",
        "571" | "northrend" => "Norfendre",
        "madeira" | "1000" => "Île de Madère",
        other if !other.is_empty() => other,
        _ => "Azeroth",
    };
    modified |= set_text(&mut gui_state, "MinimapZoneText", zone_name);
    modified |= set_visible(&mut gui_state, "MinimapPlayerDot", true);

    let Ok(avatar_tf) = avatar_q.single() else {
        if modified {
            reload(&mut gui_state);
        }
        return;
    };

    let view_radius_yd = BASE_VIEW_RADIUS_YD / zoom.scale;
    let half_view_m = view_radius_yd / YARDS_PER_METER;
    let half_widget_px = gui_state
        .arena
        .by_name
        .get("MinimapView")
        .and_then(|&idx| gui_state.rects.get(&idx))
        .map(|r| r.w.min(r.h) / 2.0)
        .unwrap_or(70.0);
    let max_blip_radius = (half_widget_px - 4.0).min(68.0);
    let px_per_meter = half_widget_px / half_view_m;

    let mut tracked: Vec<_> = tracked_q.iter().collect();
    tracked.truncate(MAX_BLIPS);

    for i in 0..MAX_BLIPS {
        let name = format!("MinimapBlip{i}");
        let Some((remote_ent, r_tf, stats)) = tracked.get(i).copied() else {
            modified |= set_visible(&mut gui_state, &name, false);
            continue;
        };

        let dx_m = r_tf.translation.x - avatar_tf.translation.x;
        let dz_m = r_tf.translation.z - avatar_tf.translation.z;
        let dist_m = (dx_m * dx_m + dz_m * dz_m).sqrt();

        if dist_m > half_view_m {
            modified |= set_visible(&mut gui_state, &name, false);
            continue;
        }

        let offset_x = dx_m * px_per_meter;
        let offset_y = -dz_m * px_per_meter;

        // Confinement strict à l'intérieur du disque de la Minimap
        if (offset_x * offset_x + offset_y * offset_y).sqrt() > max_blip_radius {
            modified |= set_visible(&mut gui_state, &name, false);
            continue;
        }

        let is_dead = stats.and_then(|s| s.health).map(|h| h == 0).unwrap_or(false);
        let q_status = questgiver_statuses.0.get(&remote_ent.guid).copied();
        let is_target = target.0 == Some(remote_ent.guid);

        let color = if matches!(q_status, Some(5 | 6 | 10)) {
            (1.0, 0.84, 0.0, 1.0) // ? prête à rendre (or)
        } else if matches!(q_status, Some(1..=4)) {
            (1.0, 0.9, 0.0, 1.0) // ! disponible (jaune)
        } else if is_dead {
            (0.75, 0.75, 0.75, 1.0) // cadavre
        } else if is_target {
            (1.0, 0.2, 0.2, 1.0) // cible actuelle
        } else {
            (0.94, 0.78, 0.16, 1.0) // monstre/PNJ neutre
        };

        modified |= set_visible(&mut gui_state, &name, true);
        modified |= set_offset(&mut gui_state, &name, offset_x, offset_y);
        modified |= set_color(&mut gui_state, &name, color);
    }

    if modified {
        reload(&mut gui_state);
    }
}

/// TSK-482 : État de la caméra drone tactique 3D temps réel (repositionnable et commutable).
#[derive(Resource)]
#[allow(dead_code)]
pub struct TacticalDroneState {
    pub open: bool,
    pub altitude: f32,
    pub zoom_level: usize,
}

impl Default for TacticalDroneState {
    fn default() -> Self {
        Self {
            open: false,
            altitude: 120.0,
            zoom_level: 1,
        }
    }
}

#[derive(Component)]
pub(crate) struct TacticalDroneCamera;

/// Initialise la caméra drone tactique dès que le widget `TacticalDroneView` est prêt.
pub fn setup_tactical_drone_camera_system(
    mut commands: Commands,
    mut gui_state: ResMut<GuiState>,
    mut targets: ResMut<GuiModelTargets>,
    mut images: ResMut<Assets<Image>>,
    avatar_q: Query<&Transform, With<Avatar>>,
    existing: Query<(), With<TacticalDroneCamera>>,
) {
    if !existing.is_empty() {
        return;
    }
    let Some(&idx) = gui_state.arena.by_name.get("TacticalDroneView") else { return };
    let Some(rect) = gui_state.rects.get(&idx).copied() else { return };

    let avatar_pos = avatar_q.iter().next().map(|t| t.translation).unwrap_or(Vec3::ZERO);
    let image_handle = make_render_target(rect.w as u32, rect.h as u32, &mut images);

    let drone_offset = Vec3::new(0.0, 95.0, 25.0);
    commands.spawn((
        Camera3d::default(),
        Camera {
            clear_color: ClearColorConfig::Custom(Color::srgb(0.04, 0.08, 0.04)),
            order: -1,
            is_active: false,
            ..default()
        },
        Msaa::Off,
        Projection::Perspective(PerspectiveProjection {
            fov: std::f32::consts::PI / 4.0,
            near: 0.5,
            far: 2000.0,
            ..default()
        }),
        RenderTarget::Image(image_handle.clone().into()),
        Transform::from_translation(avatar_pos + drone_offset)
            .looking_at(avatar_pos, Vec3::NEG_Z),
        RenderLayers::from_layers(&[0, 1, 2, 3]),
        TacticalDroneCamera,
    ));

    targets.0.insert("TacticalDroneView".to_string(), image_handle);
    gui_state.dirty = true;
}

/// Met à jour la position, altitude et activation de la caméra drone en vue orbitale 3D aérienne.
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn update_tactical_drone_camera_system(
    state: Res<TacticalDroneState>,
    avatar_q: Query<&Transform, With<Avatar>>,
    mut cam_q: Query<(&mut Transform, &mut Camera), (With<TacticalDroneCamera>, Without<Avatar>)>,
) {
    let Ok(avatar_tf) = avatar_q.single() else { return };
    let Ok((mut cam_tf, mut cam)) = cam_q.single_mut() else { return };

    cam.is_active = state.open;
    if !state.open {
        return;
    }

    let dist_h = state.altitude * 0.25;
    let dist_v = state.altitude * 0.95;
    let drone_offset = Vec3::new(0.0, dist_v, dist_h);
    cam_tf.translation = avatar_tf.translation + drone_offset;
    cam_tf.look_at(avatar_tf.translation, Vec3::NEG_Z);
}

/// Système UI du panneau de caméra drone tactique (touches, fermeture, boutons d'altitude).
pub fn tactical_drone_native_ui_system(
    mut gui_state: ResMut<GuiState>,
    mut state: ResMut<TacticalDroneState>,
    bindings: Res<crate::keybindings::KeyBindings>,
    keys: Res<ButtonInput<KeyCode>>,
    avatar_q: Query<&Transform, With<Avatar>>,
    mut gui_events: MessageReader<GuiInputEvent>,
) {
    if !gui_state.arena.by_name.contains_key("TacticalDroneFrame") {
        gui_events.clear();
        return;
    }

    if crate::keybindings::action_just_pressed(&bindings, &keys, crate::keybindings::Action::ToggleTacticalDrone) {
        state.open = !state.open;
    }

    let clicks: Vec<String> = gui_events.read().filter(|e| e.script == "OnClick").map(|e| e.widget_name.clone()).collect();
    for click in &clicks {
        if click == "TacticalDroneCloseButton" {
            state.open = false;
        } else if click == "TacticalDroneAltUpButton" {
            state.altitude = (state.altitude + 20.0).min(300.0);
        } else if click == "TacticalDroneAltDownButton" {
            state.altitude = (state.altitude - 20.0).max(40.0);
        }
    }

    let mut modified = set_visible(&mut gui_state, "TacticalDroneFrame", state.open);
    if !state.open {
        if modified {
            reload(&mut gui_state);
        }
        return;
    }

    if let Ok(avatar_tf) = avatar_q.single() {
        let stats_text = format!("Alt: {:.0}m | X: {:.1} Y: {:.1} Z: {:.1}", state.altitude, avatar_tf.translation.x, avatar_tf.translation.y, avatar_tf.translation.z);
        modified |= set_text(&mut gui_state, "TacticalDroneStats", &stats_text);
    }

    if modified {
        reload(&mut gui_state);
    }
}
