//! TSK-961 -- camera de cinema. `CameraMode::Cinema` detache la camera de l'avatar (qui reste
//! ou il est, rien ne part au serveur) : vol libre (deplacement, saut / descente, souris quand
//! elle est capturee, molette pour la vitesse), rail de points de passage interpole
//! (Catmull-Rom sur les positions, slerp sur les orientations), orbite autour de l'avatar.
//! Commandes `/cam` (via `Quest3D_Command("cam", ...)`) ; rails dans
//! `WTF/SavedVariables/cameras.json` ; `Quest3D_GetCamera` / `Quest3D_SetCamera` pour les addons.

use std::collections::HashMap;

use bevy::input::mouse::{MouseMotion, MouseWheel};
use bevy::prelude::*;

use crate::camera_follow::Avatar;
use crate::keybindings::{action_pressed, Action, KeyBindings};
use crate::tiles::WorldOrigin;
use crate::{CameraMode, CursorCaptured};

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PointDeCamera {
    pub position: [f32; 3],
    pub rotation: [f32; 4],
}

#[derive(Resource)]
pub struct Cinema {
    pub mode_de_retour: CameraMode,
    pub vitesse: f32,
    pub yaw: f32,
    pub pitch: f32,
    pub points: Vec<PointDeCamera>,
    /// (temps ecoule, duree totale) d'une lecture de rail.
    pub lecture: Option<(f32, f32)>,
    /// (rayon, tours par minute, angle courant) d'une orbite autour de l'avatar.
    pub orbite: Option<(f32, f32, f32)>,
}

impl Default for Cinema {
    fn default() -> Self {
        Self { mode_de_retour: CameraMode::Follow, vitesse: 20.0, yaw: 0.0, pitch: 0.0, points: Vec::new(), lecture: None, orbite: None }
    }
}

fn fichier_des_rails() -> std::path::PathBuf {
    crate::chemins::dossier_des_saved_variables().join("cameras.json")
}

/// Catmull-Rom uniforme sur `p` (au moins deux points), `t` dans [0, 1] sur tout le rail.
pub fn position_sur_le_rail(p: &[Vec3], t: f32) -> Vec3 {
    match p.len() {
        0 => Vec3::ZERO,
        1 => p[0],
        n => {
            let segments = (n - 1) as f32;
            let u = (t.clamp(0.0, 1.0) * segments).min(segments - 1e-4);
            let i = u.floor() as usize;
            let f = u - i as f32;
            let p0 = p[i.saturating_sub(1)];
            let p1 = p[i];
            let p2 = p[(i + 1).min(n - 1)];
            let p3 = p[(i + 2).min(n - 1)];
            0.5 * ((2.0 * p1) + (-p0 + p2) * f + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * f * f + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * f * f * f)
        }
    }
}

pub fn rotation_sur_le_rail(r: &[Quat], t: f32) -> Quat {
    match r.len() {
        0 => Quat::IDENTITY,
        1 => r[0],
        n => {
            let segments = (n - 1) as f32;
            let u = (t.clamp(0.0, 1.0) * segments).min(segments - 1e-4);
            let i = u.floor() as usize;
            r[i].slerp(r[(i + 1).min(n - 1)], u - i as f32)
        }
    }
}

/// Vol libre, rail ou orbite, selon l'etat.
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn camera_cinema_system(
    mode: Res<CameraMode>,
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Option<Res<KeyBindings>>,
    captured: Res<CursorCaptured>,
    mut motion: MessageReader<MouseMotion>,
    mut molette: MessageReader<MouseWheel>,
    mut cinema: ResMut<Cinema>,
    mut camera: Query<&mut Transform, (With<Camera3d>, With<crate::split_screen::PrimaryCamera>, Without<Avatar>)>,
    avatar: Query<&Transform, With<Avatar>>,
) {
    if *mode != CameraMode::Cinema {
        motion.clear();
        molette.clear();
        return;
    }
    let Ok(mut t) = camera.single_mut() else { return };
    let dt = time.delta_secs();
    if let Some((ecoule, duree)) = cinema.lecture {
        let positions: Vec<Vec3> = cinema.points.iter().map(|p| Vec3::from(p.position)).collect();
        let rotations: Vec<Quat> = cinema.points.iter().map(|p| Quat::from_array(p.rotation)).collect();
        let u = (ecoule / duree.max(0.01)).min(1.0);
        t.translation = position_sur_le_rail(&positions, u);
        t.rotation = rotation_sur_le_rail(&rotations, u);
        cinema.lecture = if u >= 1.0 { None } else { Some((ecoule + dt, duree)) };
        motion.clear();
        molette.clear();
        return;
    }
    if let Some((rayon, tours, angle)) = cinema.orbite {
        let centre = avatar.single().map(|a| a.translation + Vec3::Y * 1.2).unwrap_or(t.translation);
        let a = angle + tours * std::f32::consts::TAU / 60.0 * dt;
        cinema.orbite = Some((rayon, tours, a));
        t.translation = centre + Vec3::new(a.cos() * rayon, rayon * 0.35, a.sin() * rayon);
        t.look_at(centre, Vec3::Y);
        motion.clear();
        molette.clear();
        return;
    }
    for e in molette.read() {
        cinema.vitesse = (cinema.vitesse * if e.y > 0.0 { 1.25 } else { 0.8 }).clamp(0.5, 400.0);
    }
    if captured.0 {
        for ev in motion.read() {
            cinema.yaw -= ev.delta.x * 0.003;
            cinema.pitch = (cinema.pitch - ev.delta.y * 0.003).clamp(-1.55, 1.55);
        }
    } else {
        motion.clear();
    }
    t.rotation = Quat::from_axis_angle(Vec3::Y, cinema.yaw) * Quat::from_axis_angle(Vec3::X, cinema.pitch);
    let Some(b) = bindings.as_ref() else { return };
    let pas = cinema.vitesse * dt * if action_pressed(b, &keys, Action::WalkModifier) { 0.25 } else { 1.0 };
    let (forward, right) = (t.forward().as_vec3(), t.right().as_vec3());
    let mut d = Vec3::ZERO;
    if action_pressed(b, &keys, Action::MoveForward) {
        d += forward;
    }
    if action_pressed(b, &keys, Action::MoveBackward) {
        d -= forward;
    }
    if action_pressed(b, &keys, Action::StrafeLeft) {
        d -= right;
    }
    if action_pressed(b, &keys, Action::StrafeRight) {
        d += right;
    }
    if action_pressed(b, &keys, Action::Jump) {
        d += Vec3::Y;
    }
    if action_pressed(b, &keys, Action::Descend) {
        d -= Vec3::Y;
    }
    t.translation += d * pas;
}

/// Commandes `/cam` et `Quest3D_SetCamera`, lecture de la camera pour `Quest3D_GetCamera`.
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn commandes_cinema_system(
    mut mode: ResMut<CameraMode>,
    mut cinema: ResMut<Cinema>,
    origin: Res<WorldOrigin>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut chat: Option<ResMut<crate::chat_ui::ChatLog>>,
    mut camera: Query<&mut Transform, (With<Camera3d>, With<crate::split_screen::PrimaryCamera>, Without<Avatar>)>,
) {
    let Some(rt) = lua_runtime.as_ref() else { return };
    let Ok(engine) = rt.0.read() else { return };
    let Ok(mut t) = camera.single_mut() else { return };
    let mut ordres = Vec::new();
    {
        let mut st = engine.state.write();
        st.intentions_quest3d.retain(|(c, a)| {
            if c == "cam" {
                ordres.push(a.clone());
                false
            } else {
                true
            }
        });
        let (wx, wy) = crate::coords::to_world(t.translation.x, t.translation.z, origin.x, origin.y);
        let (yaw, pitch) = if *mode == CameraMode::Cinema { (cinema.yaw, cinema.pitch) } else { lacet_et_tangage(t.rotation) };
        st.camera_lue = (wx, wy, t.translation.y, yaw, pitch);
    }
    for ordre in ordres {
        let mots: Vec<&str> = ordre.split_whitespace().collect();
        let nombre = |i: usize| mots.get(i).and_then(|v| v.parse::<f32>().ok());
        let message = match mots.first().copied().unwrap_or("") {
            "on" => {
                if *mode != CameraMode::Cinema {
                    cinema.mode_de_retour = *mode;
                    let (yaw, pitch) = lacet_et_tangage(t.rotation);
                    cinema.yaw = yaw;
                    cinema.pitch = pitch;
                    *mode = CameraMode::Cinema;
                }
                "camera de cinema : vol libre (molette : vitesse, Tab ou /cam off : retour)".to_string()
            }
            "off" => {
                cinema.lecture = None;
                cinema.orbite = None;
                if *mode == CameraMode::Cinema {
                    *mode = cinema.mode_de_retour;
                }
                "camera rendue au jeu".to_string()
            }
            "add" => {
                cinema.points.push(PointDeCamera { position: t.translation.to_array(), rotation: t.rotation.to_array() });
                format!("point {} ajoute", cinema.points.len())
            }
            "clear" => {
                cinema.points.clear();
                cinema.lecture = None;
                "rail efface".to_string()
            }
            "list" => format!("{} point(s) ; vitesse {:.1}", cinema.points.len(), cinema.vitesse),
            "play" => {
                if cinema.points.len() < 2 {
                    "il faut au moins deux points (/cam add)".to_string()
                } else {
                    let duree = nombre(1).unwrap_or(cinema.points.len() as f32 * 3.0).max(0.5);
                    if *mode != CameraMode::Cinema {
                        cinema.mode_de_retour = *mode;
                        *mode = CameraMode::Cinema;
                    }
                    cinema.orbite = None;
                    cinema.lecture = Some((0.0, duree));
                    format!("rail de {} points en {duree:.1} s", cinema.points.len())
                }
            }
            "stop" => {
                cinema.lecture = None;
                cinema.orbite = None;
                "lecture arretee".to_string()
            }
            "orbit" => {
                let rayon = nombre(1).unwrap_or(8.0).clamp(1.0, 200.0);
                let tours = nombre(2).unwrap_or(2.0);
                if *mode != CameraMode::Cinema {
                    cinema.mode_de_retour = *mode;
                    *mode = CameraMode::Cinema;
                }
                cinema.lecture = None;
                cinema.orbite = Some((rayon, tours, 0.0));
                format!("orbite : rayon {rayon:.1}, {tours:.1} tour(s) par minute")
            }
            "speed" => {
                cinema.vitesse = nombre(1).unwrap_or(20.0).clamp(0.5, 400.0);
                format!("vitesse {:.1}", cinema.vitesse)
            }
            "set" => {
                // x y z monde serveur, lacet, tangage.
                if let (Some(x), Some(y), Some(z)) = (nombre(1), nombre(2), nombre(3)) {
                    if *mode != CameraMode::Cinema {
                        cinema.mode_de_retour = *mode;
                        *mode = CameraMode::Cinema;
                    }
                    cinema.lecture = None;
                    cinema.orbite = None;
                    cinema.yaw = nombre(4).unwrap_or(cinema.yaw);
                    cinema.pitch = nombre(5).unwrap_or(cinema.pitch).clamp(-1.55, 1.55);
                    t.translation = crate::coords::to_scene(x, y, z, origin.x, origin.y);
                    t.rotation = Quat::from_axis_angle(Vec3::Y, cinema.yaw) * Quat::from_axis_angle(Vec3::X, cinema.pitch);
                    format!("camera placee en ({x:.1}, {y:.1}, {z:.1})")
                } else {
                    "set attend x y z [lacet] [tangage]".to_string()
                }
            }
            "save" | "load" => {
                let nom = mots.get(1).copied().unwrap_or("defaut").to_string();
                let chemin = fichier_des_rails();
                let mut rails: HashMap<String, Vec<PointDeCamera>> = quest3d_plateforme::fs::read_to_string(&chemin).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
                if mots[0] == "save" {
                    rails.insert(nom.clone(), cinema.points.clone());
                    let _ = quest3d_plateforme::fs::create_dir_all(chemin.parent().unwrap_or(std::path::Path::new(".")));
                    match quest3d_plateforme::fs::write(&chemin, serde_json::to_string_pretty(&rails).unwrap_or_default()) {
                        Ok(()) => format!("rail « {nom} » enregistre ({} points)", cinema.points.len()),
                        Err(e) => format!("enregistrement impossible : {e}"),
                    }
                } else {
                    match rails.remove(&nom) {
                        Some(p) => {
                            let n = p.len();
                            cinema.points = p;
                            format!("rail « {nom} » charge ({n} points)")
                        }
                        None => format!("rail « {nom} » inconnu ({} disponibles)", rails.len()),
                    }
                }
            }
            "hud" => "interface ".to_string() + if mots.get(1) == Some(&"off") { "masquee" } else { "affichee" },
            autre => format!("commande inconnue : {autre}"),
        };
        info!("[cinema] {message}");
        if let Some(chat) = chat.as_deref_mut() {
            chat.push_system(&format!("Camera : {message}"));
        }
    }
}

/// Lacet et tangage d'une rotation de camera (convention de `FpsCamera`).
pub fn lacet_et_tangage(r: Quat) -> (f32, f32) {
    let f = r * Vec3::NEG_Z;
    ((-f.x).atan2(-f.z), f.y.clamp(-1.0, 1.0).asin())
}

pub struct CameraCinemaPlugin;

impl Plugin for CameraCinemaPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Cinema>().add_systems(Update, (commandes_cinema_system.run_if(resource_exists::<WorldOrigin>), camera_cinema_system).chain());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_rail_passe_par_ses_points() {
        let p = vec![Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 10.0)];
        assert!((position_sur_le_rail(&p, 0.0) - p[0]).length() < 1e-3);
        assert!((position_sur_le_rail(&p, 0.5) - p[1]).length() < 1e-3);
        assert!((position_sur_le_rail(&p, 1.0) - p[2]).length() < 1e-2);
        let r = vec![Quat::IDENTITY, Quat::from_rotation_y(1.0)];
        let m = rotation_sur_le_rail(&r, 0.5);
        assert!((m.to_euler(EulerRot::YXZ).0 - 0.5).abs() < 1e-3);
    }

    #[test]
    fn lacet_et_tangage_aller_retour() {
        let q = Quat::from_axis_angle(Vec3::Y, 0.7) * Quat::from_axis_angle(Vec3::X, -0.3);
        let (yaw, pitch) = lacet_et_tangage(q);
        assert!((yaw - 0.7).abs() < 1e-3 && (pitch + 0.3).abs() < 1e-3, "{yaw} {pitch}");
    }
}
