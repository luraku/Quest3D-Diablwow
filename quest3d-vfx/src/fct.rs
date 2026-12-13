use bevy::prelude::*;
use quest3d_combat::SpellSchool;
use crate::color_ext::SpellSchoolColorExt;

/// Événement de création d'un texte de combat flottant
#[derive(Debug, Clone)]
pub struct FloatingTextSpawnEvent {
    pub text: String,
    pub color: Color,
    pub world_pos: Vec3,
    pub max_age: f32,
    pub is_crit: bool,
    pub offset_x: f32,
}

/// Marqueur pour l'entité 3D de texte flottant
#[derive(Component)]
pub struct FloatingCombatTextMarker {
    pub age: f32,
    pub max_age: f32,
    pub start_pos: Vec3,
    pub offset_x: f32,
    pub is_crit: bool,
    pub base_color: Color,
}

/// Gestionnaire des textes de combat flottants
#[derive(Resource, Default)]
pub struct FloatingTextManager {
    pub pending: Vec<FloatingTextSpawnEvent>,
}

impl FloatingTextManager {
    pub fn spawn_damage(&mut self, pos: Vec3, amount: i32, is_crit: bool, school: SpellSchool, is_player_victim: bool) {
        let (text, color) = if is_player_victim {
            (format!("-{amount}"), Color::srgb(1.0, 0.25, 0.25))
        } else if is_crit {
            (format!("-{amount}!"), school.bevy_color())
        } else {
            (format!("-{amount}"), school.bevy_color())
        };

        let offset_x = (rand_hash(pos.x, pos.z, self.pending.len() as f32) - 0.5) * 1.2;

        self.pending.push(FloatingTextSpawnEvent {
            text,
            color,
            world_pos: pos + Vec3::Y * 1.8,
            max_age: if is_crit { 1.4 } else { 1.1 },
            is_crit,
            offset_x,
        });
    }

    pub fn spawn_miss(&mut self, pos: Vec3, text: &str) {
        self.pending.push(FloatingTextSpawnEvent {
            text: text.to_string(),
            color: Color::srgb(0.7, 0.7, 0.75),
            world_pos: pos + Vec3::Y * 1.8,
            max_age: 1.0,
            is_crit: false,
            offset_x: 0.0,
        });
    }

    pub fn spawn_heal(&mut self, pos: Vec3, amount: i32) {
        self.pending.push(FloatingTextSpawnEvent {
            text: format!("+{amount}"),
            color: SpellSchool::Heal.bevy_color(),
            world_pos: pos + Vec3::Y * 1.8,
            max_age: 1.2,
            is_crit: false,
            offset_x: 0.0,
        });
    }
}

fn rand_hash(x: f32, z: f32, count: f32) -> f32 {
    let n = (x * 12.9898 + z * 78.233 + count * 37.719).sin() * 43_758.547;
    n.fract().abs()
}

/// Système Bevy matérialisant et animant les textes flottants 3D billboards
pub fn floating_combat_text_ui_system(
    mut commands: Commands,
    mut fct: ResMut<FloatingTextManager>,
    time: Res<Time>,
    camera_q: Query<&GlobalTransform, With<Camera3d>>,
    mut text_q: Query<(Entity, &mut Transform, &mut TextColor, &mut FloatingCombatTextMarker), Without<Camera3d>>,
) {
    let cam_rotation = camera_q.single().map(|gt| gt.rotation()).unwrap_or(Quat::IDENTITY);

    // 1. Spawning des nouveaux textes
    for spawn in fct.pending.drain(..) {
        let font_size = if spawn.is_crit { 20.0 } else { 14.0 };
        commands.spawn((
            Text2d::new(spawn.text),
            TextColor(spawn.color),
            TextFont::from_font_size(font_size),
            Transform::from_translation(spawn.world_pos).with_rotation(cam_rotation),
            FloatingCombatTextMarker {
                age: 0.0,
                max_age: spawn.max_age,
                start_pos: spawn.world_pos,
                offset_x: spawn.offset_x,
                is_crit: spawn.is_crit,
                base_color: spawn.color,
            },
        ));
    }

    // 2. Animation des textes actifs
    let dt = time.delta_secs();
    for (entity, mut transform, mut text_color, mut marker) in &mut text_q {
        marker.age += dt;
        if marker.age >= marker.max_age {
            commands.entity(entity).despawn();
            continue;
        }

        let progress = (marker.age / marker.max_age).clamp(0.0, 1.0);
        let y_lift = (progress * (2.0 - progress)) * 2.2;
        let pos = marker.start_pos + Vec3::new(marker.offset_x * (1.0 - progress * 0.3), y_lift, 0.0);

        transform.translation = pos;
        transform.rotation = cam_rotation;

        let alpha = if progress > 0.65 {
            ((1.0 - progress) / 0.35).clamp(0.0, 1.0)
        } else {
            (progress / 0.15).clamp(0.0, 1.0)
        };

        let linear = marker.base_color.to_linear();
        text_color.0 = Color::srgba(linear.red, linear.green, linear.blue, alpha);
    }
}
