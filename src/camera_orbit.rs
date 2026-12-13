use bevy::input::mouse::{MouseMotion, MouseWheel};
use bevy::prelude::*;

use crate::CameraMode;

#[derive(Component)]
pub struct OrbitCamera {
    pub target: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        Self {
            target: Vec3::ZERO,
            yaw: 0.0,
            pitch: -0.5,
            distance: 200.0,
        }
    }
}

/// Drag to orbit, wheel to zoom, WASD to pan the orbit target, space/C to
/// raise/lower it — mirrors the web viewer's orbit controls.
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn orbit_camera_system(
    mode: Res<CameraMode>,
    mut motion: MessageReader<MouseMotion>,
    mut wheel: MessageReader<MouseWheel>,
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<crate::keybindings::KeyBindings>,
    time: Res<Time>,
    mut query: Query<(&mut OrbitCamera, &mut Transform), Without<crate::camera_follow::Avatar>>,
    avatar: Query<&Transform, With<crate::camera_follow::Avatar>>,
) {
    if *mode != CameraMode::Orbit {
        motion.clear();
        wheel.clear();
        return;
    }
    let Ok((mut orbit, mut transform)) = query.single_mut() else { return; };

    if mouse_buttons.pressed(MouseButton::Left) {
        let k = 0.005 * crate::cvars_moteur::vitesse_souris(); // TSK-700 : `mouseSpeed`.
        for ev in motion.read() {
            orbit.yaw -= ev.delta.x * k;
            orbit.pitch = (orbit.pitch + ev.delta.y * k).clamp(-1.5, 1.5);
        }
    } else {
        motion.clear();
    }
    for ev in wheel.read() {
        orbit.distance = (orbit.distance - ev.y * 20.0).clamp(10.0, 2000.0);
    }

    // TSK-1125 : en jeu, l'orbite reste centree sur le personnage (decision de l'utilisateur, 2026-11-09) :
    // la cible suit l'avatar et le clavier ne la deplace plus. Sans avatar (visualiseur), deplacement libre.
    if let Ok(a) = avatar.single() {
        orbit.target = a.translation;
    } else {
        let speed = if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::WalkModifier) { 400.0 } else { 150.0 } * time.delta_secs();
        // Same yaw-quat convention as the FPS camera (Quat::from_rotation_y(yaw) *
        // NEG_Z) so W/S/A/D feel consistent switching between modes.
        let yaw_rot = Quat::from_rotation_y(orbit.yaw);
        let forward = yaw_rot * Vec3::NEG_Z;
        let right = yaw_rot * Vec3::X;
        if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::MoveForward) {
            orbit.target += forward * speed;
        }
        if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::MoveBackward) {
            orbit.target -= forward * speed;
        }
        if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::StrafeLeft) {
            orbit.target -= right * speed;
        }
        if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::StrafeRight) {
            orbit.target += right * speed;
        }
        if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::Jump) {
            orbit.target.y += speed;
        }
        if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::Descend) {
            orbit.target.y -= speed;
        }
    }

    transform.translation = position_d_orbite(&orbit);
    *transform = transform.looking_at(orbit.target, Vec3::Y);
}

/// Position de la camera : un `pitch` positif la place au-dessus de la cible.
pub fn position_d_orbite(orbit: &OrbitCamera) -> Vec3 {
    orbit.target
        + Vec3::new(
            orbit.distance * orbit.pitch.cos() * orbit.yaw.sin(),
            orbit.distance * orbit.pitch.sin(),
            orbit.distance * orbit.pitch.cos() * orbit.yaw.cos(),
        )
}

/// TSK-1125 : en jeu, l'orbite part de l'avatar, a 30 m, vue plongeante. Le `pitch` de -0,5 repris du
/// visualiseur placait la camera sous l'avatar, donc sous le sol (ciel et blocs flottants).
pub fn orbite_autour_de(avatar: Vec3, yaw: f32) -> OrbitCamera {
    OrbitCamera { target: avatar, yaw, pitch: 0.5, distance: 30.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_orbite_en_jeu_commence_au_dessus_de_l_avatar() {
        let avatar = Vec3::new(10.0, 50.0, -3.0);
        let p = position_d_orbite(&orbite_autour_de(avatar, 1.0));
        assert!(p.y > avatar.y + 10.0, "{p:?}");
        assert!((p.distance(avatar) - 30.0).abs() < 1e-3);
    }
}
