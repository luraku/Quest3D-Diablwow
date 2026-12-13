//! TSK-123 / TSK-461 : Icônes !/? 3D billboards au-dessus des PNJ donneurs de quête.

use bevy::prelude::*;

use quest3d_net::world::WorldCommand;
use crate::net_entities::{QuestgiverStatuses, RemoteEntity};
use crate::net_movement::WorldConnection;

/// Valeurs WotLK `DIALOG_STATUS_*` (`QuestGiverStatus`, WoWee
/// `quest_giver_status.hpp`) -- 11 valeurs au total.
const STATUS_NONE: u8 = 0;
const STATUS_UNAVAILABLE: u8 = 1;
const STATUS_LOW_LEVEL_AVAILABLE: u8 = 2;
const STATUS_LOW_LEVEL_REWARD_REP: u8 = 3;
const STATUS_LOW_LEVEL_AVAILABLE_REP: u8 = 4;
const STATUS_INCOMPLETE: u8 = 5;
const STATUS_REWARD_REP: u8 = 6;
const STATUS_AVAILABLE_REP: u8 = 7;
const STATUS_AVAILABLE: u8 = 8;
const STATUS_REWARD2: u8 = 9;
const STATUS_REWARD: u8 = 10;

pub(crate) const STATUS_QUERY_INTERVAL_SECS: f32 = 3.0;

#[derive(Resource)]
pub struct QuestgiverStatusQueryTimer(pub Timer);

impl Default for QuestgiverStatusQueryTimer {
    fn default() -> Self {
        Self(Timer::from_seconds(STATUS_QUERY_INTERVAL_SECS, TimerMode::Repeating))
    }
}

pub fn send_questgiver_status_queries_system(
    time: Res<Time>,
    mut timer: ResMut<QuestgiverStatusQueryTimer>,
    world_conn: Res<WorldConnection>,
    remote_q: Query<&RemoteEntity>,
) {
    if !timer.0.tick(time.delta()).just_finished() {
        return;
    }
    let Ok(guard) = world_conn.handle.lock() else {
        return;
    };
    let Some(handle) = guard.as_ref() else {
        return;
    };
    for remote in &remote_q {
        let _ = handle.commands_tx.send(WorldCommand::QuestgiverStatusQuery(remote.guid));
    }
}

pub(crate) fn status_label(status: u8) -> Option<(&'static str, Color)> {
    const GOLD: Color = Color::srgb(1.0, 0.85, 0.0);
    const GREY: Color = Color::srgb(0.6, 0.6, 0.6);
    match status {
        STATUS_AVAILABLE | STATUS_AVAILABLE_REP => Some(("!", GOLD)),
        STATUS_LOW_LEVEL_AVAILABLE | STATUS_LOW_LEVEL_AVAILABLE_REP => Some(("!", GREY)),
        STATUS_REWARD | STATUS_REWARD_REP | STATUS_REWARD2 => Some(("?", GOLD)),
        STATUS_LOW_LEVEL_REWARD_REP | STATUS_INCOMPLETE => Some(("?", GREY)),
        STATUS_NONE | STATUS_UNAVAILABLE => None,
        _ => None,
    }
}

/// Position écran (pixels, origine en haut à gauche) -> coordonnées de la
/// caméra 2D de l'interface, qui montre toujours `HAUTEUR_VIRTUELLE` unités de
/// haut (TSK-594) : sans cette conversion, hors d'une fenêtre de 768 px de haut,
/// les marqueurs sortent de l'écran.
/// TSK-991 (decision du 2026-12-02) : `moitie` est la zone du joueur 1 en ecran partage ; le `!`/`?`
/// est alors rapporte au centre de sa moitie, `None` (masque) hors d'elle. Sans zone : le calcul
/// d'avant (`quest3d_multi::interface::projection::au_dessus_en_unites`).
fn position_marqueur(
    viewport_pos: Vec2,
    screen_w: f32,
    screen_h: f32,
    moitie: Option<crate::role_icons::ZoneDeLInterface>,
) -> Option<Vec3> {
    quest3d_multi::interface::projection::au_dessus_en_unites(viewport_pos, screen_w, screen_h, moitie).map(|p| p.extend(121.0))
}

#[derive(Component)]
pub struct QuestgiverMarker {
    pub guid: u64,
}

/// Rendu des marqueurs !/? au-dessus des donneurs de quête, projetés du monde 3D
/// vers l'écran 2D (même méthode que `nameplates.rs::nameplate_ui_system`,
/// TSK-487) -- un `Text2d` n'est pas un billboard 3D, il doit être positionné
/// en coordonnées écran, pas en coordonnées monde brutes.
/// Cadres plein ecran qui cachent le monde : les marques dessinees par-dessus le monde (`!`/`?`,
/// icones de role) ne doivent pas les traverser (TSK-761 la carte, TSK-1032 l'armurerie).
pub const CADRES_PLEIN_ECRAN: [&str; 2] = ["WorldMapFrame", "Quest3DArmoryFrame"];

pub fn ecran_plein_ouvert(g: &quest3d_gui::GuiState) -> bool {
    CADRES_PLEIN_ECRAN.iter().any(|nom| g.arena.by_name.get(*nom).is_some_and(|&i| g.arena.is_visible(i)))
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn render_questgiver_status_system(
    mut commands: Commands,
    statuses: Res<QuestgiverStatuses>,
    asset_server: Option<Res<AssetServer>>,
    windows: Query<&Window>,
    camera_q: Query<(&Camera, &GlobalTransform), (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    // TSK-991 etape 9 : pas d'entite de la carte du joueur 2 (a un joueur, aucune n'existe).
    remote_q: Query<(&RemoteEntity, &GlobalTransform), Without<quest3d_multi::cartes::DeLaCarte2>>,
    mut markers_q: Query<(Entity, &mut Transform, &mut Text2d, &mut TextColor, &QuestgiverMarker), (Without<Camera3d>, Without<Camera2d>)>,
    gui: Option<Res<quest3d_gui::GuiState>>,
    moitie: crate::souris_du_joueur_1::MoitieDuJoueur1,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("marqueurs_de_quete");
    // TSK-761 : pas de marques du monde par-dessus la carte du monde (ni l'armurerie, TSK-1032).
    let carte_ouverte = gui.as_deref().is_some_and(ecran_plein_ouvert);
    // TSK-1132 : sans camera du monde (deconnexion, avant-jeu), plus aucun `!`/`?`.
    let (Some(window), Ok((camera, cam_global))) = (windows.iter().next(), camera_q.single()) else {
        for (entity, ..) in &markers_q {
            commands.entity(entity).despawn();
        }
        return;
    };
    let (screen_w, screen_h) = (window.width(), window.height());
    let zone = moitie.zone(window);

    let mut text_font = TextFont::from_font_size(30.0);
    if let Some(ref server) = asset_server {
        text_font.font = server.load(quest3d_gui::render::chemin_de_police("fonts/frizqt__.ttf")).into();
    }

    let mut active_guids = std::collections::HashSet::new();

    for (remote, transform) in remote_q.iter().filter(|_| !carte_ouverte) {
        let Some(status) = statuses.0.get(&remote.guid) else {
            continue;
        };
        let Some((label, color)) = status_label(*status) else {
            continue;
        };

        let above_head = transform.translation() + Vec3::Y * 3.1;
        let Ok(viewport_pos) = camera.world_to_viewport(cam_global, above_head) else {
            continue;
        };

        let Some(pos_2d) = position_marqueur(viewport_pos, screen_w, screen_h, zone) else {
            continue;
        };

        active_guids.insert(remote.guid);

        let existing = markers_q.iter_mut().find(|(_, _, _, _, m)| m.guid == remote.guid);

        if let Some((_, mut tf, mut txt, mut col, _)) = existing {
            tf.translation = pos_2d;
            tf.rotation = Quat::IDENTITY;
            txt.0 = label.to_string();
            col.0 = color;
        } else {
            commands.spawn((
                Text2d::new(label),
                TextColor(color),
                text_font.clone(),
                Transform::from_translation(pos_2d),
                QuestgiverMarker { guid: remote.guid },
            ));
        }
    }

    for (entity, _, _, _, marker) in &markers_q {
        if !active_guids.contains(&marker.guid) {
            commands.entity(entity).despawn();
        }
    }
}

/// TSK-216 / TSK-222 -- Fil d'Ariane lumineux 3D reliant le joueur au PNJ à qui rendre une quête terminée
pub fn render_quest_turnin_trail_system(
    mut gizmos: Gizmos,
    time: Res<Time>,
    quest_log: Res<crate::net_entities::QuestLog>,
    statuses: Res<QuestgiverStatuses>,
    trail_option: Res<crate::settings::QuestTrailOption>,
    avatar_q: Query<&Transform, With<crate::camera_follow::Avatar>>,
    remote_q: Query<(&RemoteEntity, &Transform), Without<crate::camera_follow::Avatar>>,
) {
    if !trail_option.0 {
        return;
    }
    let has_completed_unturned_quest = quest_log
        .entries
        .iter()
        .flatten()
        .any(|q| q.quest_id > 0 && q.complete);

    if !has_completed_unturned_quest {
        return;
    }

    let Ok(avatar_tf) = avatar_q.single() else {
        return;
    };

    let start_pos = avatar_tf.translation + Vec3::Y * 1.0;

    for (remote, r_tf) in &remote_q {
        let Some(status) = statuses.0.get(&remote.guid) else {
            continue;
        };
        if matches!(*status, STATUS_REWARD | STATUS_REWARD_REP | STATUS_REWARD2) {
            let target_pos = r_tf.translation + Vec3::Y * 1.0;
            let dist = start_pos.distance(target_pos);
            if dist > 120.0 || dist < 1.0 {
                continue;
            }

            let segments = 24;
            let t_now = time.elapsed_secs() * 3.0;

            for i in 0..segments {
                let f0 = i as f32 / segments as f32;
                let f1 = (i + 1) as f32 / segments as f32;

                let p0 = start_pos.lerp(target_pos, f0) + Vec3::Y * ((f0 * std::f32::consts::PI).sin() * 0.8);
                let p1 = start_pos.lerp(target_pos, f1) + Vec3::Y * ((f1 * std::f32::consts::PI).sin() * 0.8);

                let pulse = ((f0 * 12.0 - t_now).sin() * 0.5 + 0.5).clamp(0.2, 1.0);
                let color = Color::srgba(1.0, 0.84, 0.0, pulse * 0.8);

                gizmos.line(p0, p1, color);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_marqueur_suit_l_espace_virtuel_de_l_interface() {
        // Fenêtre de 1920x1080 : le haut de l'écran est à +384 unités, pas à +540.
        let haut = position_marqueur(Vec2::new(960.0, 0.0), 1920.0, 1080.0, None).unwrap();
        assert!((haut.y - 384.0).abs() < 1e-3, "y = {}", haut.y);
        assert!(haut.x.abs() < 1e-3);
    }

    /// TSK-991 : en ecran partage, le haut du milieu de la moitie gauche est le haut du repere du
    /// joueur 1 ; un `!` projete dans la moitie droite est masque.
    #[test]
    fn en_ecran_partage_le_marqueur_suit_la_moitie_du_joueur_1() {
        let zone = Some(crate::role_icons::ZoneDeLInterface { origine: Vec2::ZERO, taille: Vec2::new(960.0, 1080.0) });
        let haut = position_marqueur(Vec2::new(480.0, 0.0), 1920.0, 1080.0, zone).unwrap();
        assert!((haut.y - 384.0).abs() < 1e-3 && haut.x.abs() < 1e-3, "{haut}");
        assert_eq!(position_marqueur(Vec2::new(1440.0, 540.0), 1920.0, 1080.0, zone), None);
    }
}
