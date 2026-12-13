use avian3d::prelude::*;
use bevy::input::mouse::MouseMotion;
use bevy::prelude::*;

use crate::{CameraMode, CursorCaptured};

/// Height of the camera above the ground it's raycast onto, in FPS mode.
pub const EYE_HEIGHT: f32 = 1.8;

/// Ground-stick raycast hits are only followed onto surfaces flatter than
/// this (measured as the hit normal's Y component, `cos(70°)`) -- a
/// near-vertical wall/cliff face straight below the camera shouldn't snap
/// the view onto it (now that WMO colliders exist
/// to actually produce such hits).
const MAX_SLOPE_NORMAL_Y: f32 = 0.342;

/// Per-frame cap on how far the ground-stick can climb upward -- lets stairs
/// and curbs feel walkable while stopping an instant teleport onto a WMO
/// roof/ledge the raycast happens to catch above the camera's feet.
const MAX_STEP_UP: f32 = 0.6;

/// Player collision radius for horizontal wall-sliding, approximated as a
/// sphere -- good enough to stop walking straight through solid WMO/
/// terrain geometry (the Stormwind entrance bridge/city wall clipping bug,
/// there was previously NO horizontal collision
/// at all, only the vertical ground-stick raycast above). Not a full
/// capsule/character-controller radius match, just enough to keep the
/// camera's center a plausible body-width away from solid surfaces.
const PLAYER_RADIUS: f32 = 0.35;

/// Distance kept clear of a hit surface so next frame's cast doesn't start
/// already touching/overlapping it (which would report `distance == 0` and
/// freeze movement along that axis permanently).
const WALL_SKIN: f32 = 0.05;

/// Clamps a desired horizontal displacement against solid colliders so the
/// camera can't walk through walls. Cheap per-axis "slide": try the X
/// component alone, then the Z component alone from wherever X ended up --
/// not a true swept-capsule solver, but stops dead on a head-on collision
/// and slides along axis-aligned-ish walls (which most WMO walls are,
/// architecturally) without a full character-controller rewrite.
fn move_and_slide(spatial_query: &SpatialQuery, from: Vec3, delta: Vec3) -> Vec3 {
    let shape = Collider::capsule(PLAYER_RADIUS, 0.9);
    let filter = SpatialQueryFilter::default();
    let capsule_center = from - Vec3::new(0.0, 0.9, 0.0);
    let clamp_axis = |origin: Vec3, d: Vec3| -> Vec3 {
        let dist = d.length();
        if dist < 1e-5 {
            return Vec3::ZERO;
        }
        let Ok(dir) = Dir3::new(d / dist) else {
            return Vec3::ZERO;
        };
        let config = ShapeCastConfig::from_max_distance(dist);
        match spatial_query.cast_shape(&shape, origin, Quat::IDENTITY, dir, &config, &filter) {
            Some(hit) if hit.normal1.y < MAX_SLOPE_NORMAL_Y => {
                d.normalize() * (hit.distance - WALL_SKIN).max(0.0).min(dist)
            }
            _ => d,
        }
    };
    let step_x = clamp_axis(capsule_center, Vec3::new(delta.x, 0.0, 0.0));
    let step_z = clamp_axis(capsule_center + step_x, Vec3::new(0.0, 0.0, delta.z));
    step_x + step_z
}

#[derive(Component, Default)]
pub struct FpsCamera {
    pub yaw: f32,
    pub pitch: f32,
}

/// Mouse-look + WASD walk, space/C up/down, shift to run — mirrors the web
/// viewer's FPS/immersion mode.
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
#[allow(clippy::if_same_then_else)] // TSK-1417 : un cas par situation (descente, petite marche), lisibilite
pub fn fps_camera_system(
    mode: Res<CameraMode>,
    mut motion: MessageReader<MouseMotion>,
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<crate::keybindings::KeyBindings>,
    captured: Res<CursorCaptured>,
    time: Res<Time>,
    spatial_query: SpatialQuery,
    move_speed: Option<Res<crate::settings::PlayerMovementSpeed>>,
    player_control: Option<Res<crate::settings::ControleDuJoueur>>,
    mut query: Query<(&mut FpsCamera, &mut Transform)>,
    _spawn_queue: Option<Res<crate::tiles::PlacementSpawnQueue>>,
    mut spawn_stab: Option<ResMut<crate::camera_follow::SpawnStabilization>>,
) {
    if *mode != CameraMode::Fps {
        motion.clear();
        return;
    }
    // TSK-119 -- souris relâchée (touche `$`) : laisse les clics passer
    // à l'UI egui (menu, dialogue PNJ) sans faire tourner la caméra.
    if !captured.0 {
        motion.clear();
        return;
    }
    let Ok((mut fps, mut transform)) = query.single_mut() else { return; };

    for ev in motion.read() {
        fps.yaw -= ev.delta.x * 0.003;
        fps.pitch = (fps.pitch - ev.delta.y * 0.003).clamp(-1.5, 1.5);
    }
    transform.rotation = Quat::from_axis_angle(Vec3::Y, fps.yaw) * Quat::from_axis_angle(Vec3::X, fps.pitch);

    let (run_spd, walk_spd) = move_speed.as_ref().map(|s| (s.run_speed, s.walk_speed)).unwrap_or((40.0, 12.0));
    let speed = if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::WalkModifier) { walk_spd } else { run_spd } * time.delta_secs();
    let forward = transform.forward();
    let right = transform.right();
    let mut move_delta = Vec3::ZERO;
    if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::MoveForward) {
        move_delta += forward * speed;
    }
    if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::MoveBackward) {
        move_delta -= forward * speed;
    }
    if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::StrafeLeft) {
        move_delta -= right * speed;
    }
    if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::StrafeRight) {
        move_delta += right * speed;
    }
    // TSK-762 C05 : contrôle retiré par le serveur, aucun déplacement voulu.
    if player_control.as_ref().is_some_and(|c| !c.peut_bouger()) {
        move_delta = Vec3::ZERO;
    }
    // Horizontal-only: vertical movement is Space/C below plus the
    // ground-stick raycast further down, never part of the wall-slide.
    move_delta.y = 0.0;
    let from = transform.translation;
    transform.translation = from + move_and_slide(&spatial_query, from, move_delta);

    if move_delta.length_squared() > 1e-6 {
        if let Some(ref mut s) = spawn_stab {
            s.settled = true;
        }
    }

    if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::Jump) {
        transform.translation.y += speed;
    }
    if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::Descend) {
        transform.translation.y -= speed;
    }

    // Stick to the ground: reproject onto the terrain below (found via a
    // straight-down raycast) rather than letting the camera walk through
    // slopes/hills. Multi-hit instead of a single nearest hit: a thin
    // foliage/tree-canopy collider directly above the real ground otherwise
    // catches the ray first and strands the camera standing on the canopy
    // (TSK-110) -- take the deepest walkable hit among a bounded sample
    // instead, so a canopy hit gets skipped in favor of the terrain/WMO
    // floor beneath it. If nothing walkable is hit (e.g. an unloaded tile
    // below, or the camera got stuck embedded under the mesh), retry once
    // from well above to find the ground and always fully recover in that
    // case -- see `RECOVERY_PROBE_HEIGHT`.
    const MAX_GROUND_HITS: u32 = 12;
    let filter = SpatialQueryFilter::default();
    let probe_height = 0.5;
    let origin = transform.translation + Vec3::Y * probe_height;
    let hits = spatial_query.ray_hits(origin, Dir3::NEG_Y, f32::MAX, MAX_GROUND_HITS, true, &filter);

    // TSK-219: Sélectionne la surface praticable la plus haute sous les pieds (min_by distance)
    // pour ne jamais traverser les escaliers, ponts et rampes.
    let hit = hits
        .iter()
        .filter(|h| h.normal.y >= MAX_SLOPE_NORMAL_Y)
        .filter(|h| origin.y - h.distance <= transform.translation.y - EYE_HEIGHT + MAX_STEP_UP + 0.3)
        .min_by(|a, b| a.distance.total_cmp(&b.distance))
        .copied();

    let is_stabilizing = spawn_stab
        .as_ref()
        .map(|s| !s.settled && !s.timer.is_finished())
        .unwrap_or(false);

    if let Some(hit) = hit {
        let target_y = origin.y - hit.distance + EYE_HEIGHT;
        let spawn_y_opt = spawn_stab.as_ref().and_then(|s| s.spawn_scene_y).map(|y| y + EYE_HEIGHT);

        if is_stabilizing {
            if let Some(spawn_eye_y) = spawn_y_opt {
                if target_y >= spawn_eye_y - 0.6 {
                    transform.translation.y = target_y;
                    if let Some(ref mut s) = spawn_stab {
                        s.settled = true;
                    }
                } else {
                    transform.translation.y = spawn_eye_y;
                }
            } else {
                transform.translation.y = target_y;
            }
        } else if (target_y - transform.translation.y).abs() < 1e-4 {
            // Déjà à niveau
        } else if target_y <= transform.translation.y {
            transform.translation.y = target_y;
        } else if target_y - transform.translation.y <= MAX_STEP_UP {
            transform.translation.y = target_y;
        } else {
            transform.translation.y += MAX_STEP_UP;
        }
    } else if is_stabilizing {
        if let Some(spawn_eye_y) = spawn_stab.as_ref().and_then(|s| s.spawn_scene_y).map(|y| y + EYE_HEIGHT) {
            transform.translation.y = spawn_eye_y;
        }
    }
}
