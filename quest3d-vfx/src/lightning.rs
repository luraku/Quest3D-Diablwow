//! TSK-434 -- Système d'éclairs volumétriques 3D (Midpoint Displacement Ribbon Mesh)
//! et chaîne d'éclairs (Chain Lightning) pour sorts Chaman et sorts de foudre.

use bevy::prelude::*;
use bevy::asset::RenderAssetUsages;
use bevy::render::mesh::{Indices, PrimitiveTopology};
use crate::particles::{ParticleInstance, ParticleVfxAssets};

/// Composant représentant un arc d'éclair 3D volumétrique (ruban dynamique face caméra)
#[derive(Component, Debug, Clone)]
pub struct LightningArc {
    pub start_pos: Vec3,
    pub start_entity: Option<Entity>,
    pub target_pos: Vec3,
    pub target_entity: Option<Entity>,
    pub subdivisions: u32,
    pub jitter_amplitude: f32,
    pub thickness: f32,
    pub lifetime_timer: Timer,
    pub flicker_timer: Timer,
    pub spell_id: u32,
    pub caster_guid: Option<u64>,
    pub is_chain: bool,
    pub chain_targets: Vec<(Vec3, Option<Entity>)>,
    pub chain_delay_timer: Timer,
    pub light_entity: Option<Entity>,
    pub seed: u64,
}

/// Algorithme de Midpoint Displacement (Subdivision successive 3D)
pub fn generate_lightning_points(
    start: Vec3,
    end: Vec3,
    subdivisions: u32,
    jitter: f32,
    seed: u64,
) -> Vec<Vec3> {
    let mut points = vec![start, end];
    let mut rng_state = seed ^ 0x9E3779B97F4A7C15;

    let mut next_f32 = |min: f32, max: f32| -> f32 {
        rng_state ^= rng_state << 13;
        rng_state ^= rng_state >> 7;
        rng_state ^= rng_state << 17;
        let unit = ((rng_state & 0x00FF_FFFF) as f32) / (0x00FF_FFFF as f32);
        min + (max - min) * unit
    };

    let mut current_jitter = jitter;
    for _ in 0..subdivisions {
        let mut new_points = Vec::with_capacity(points.len() * 2);
        for i in 0..points.len() - 1 {
            let p1 = points[i];
            let p2 = points[i + 1];
            let mid = (p1 + p2) * 0.5;
            let dir = (p2 - p1).normalize_or_zero();

            let (u, v) = if dir.dot(Vec3::Y).abs() < 0.9 {
                let u = dir.cross(Vec3::Y).normalize_or_zero();
                let v = dir.cross(u).normalize_or_zero();
                (u, v)
            } else {
                let u = dir.cross(Vec3::X).normalize_or_zero();
                let v = dir.cross(u).normalize_or_zero();
                (u, v)
            };

            let offset = u * next_f32(-current_jitter, current_jitter)
                + v * next_f32(-current_jitter, current_jitter);

            new_points.push(p1);
            new_points.push(mid + offset);
        }
        new_points.push(*points.last().unwrap());
        points = new_points;
        current_jitter *= 0.55;
    }
    points
}

/// Construit un maillage de ruban 3D face à la caméra à partir des points de l'éclair
pub fn build_billboard_ribbon_mesh(points: &[Vec3], camera_pos: Vec3, thickness: f32) -> Mesh {
    let n = points.len();
    if n < 2 {
        return Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    }

    let mut positions = Vec::with_capacity(n * 2);
    let mut normals = Vec::with_capacity(n * 2);
    let mut uvs = Vec::with_capacity(n * 2);
    let mut indices = Vec::with_capacity((n - 1) * 6);

    for i in 0..n {
        let p = points[i];
        let dir = if i + 1 < n {
            (points[i + 1] - p).normalize_or_zero()
        } else {
            (p - points[i - 1]).normalize_or_zero()
        };

        let to_cam = (camera_pos - p).normalize_or_zero();
        let side = dir.cross(to_cam).normalize_or_zero() * (thickness * 0.5);
        let normal = to_cam;
        let v_frac = i as f32 / (n - 1) as f32;

        positions.push((p - side).to_array());
        positions.push((p + side).to_array());

        normals.push(normal.to_array());
        normals.push(normal.to_array());

        uvs.push([0.0, v_frac]);
        uvs.push([1.0, v_frac]);

        if i + 1 < n {
            let base = (i * 2) as u32;
            indices.push(base);
            indices.push(base + 1);
            indices.push(base + 2);

            indices.push(base + 1);
            indices.push(base + 3);
            indices.push(base + 2);
        }
    }

    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

/// Spawne un arc d'éclair 3D (Lightning Bolt ou Chain Lightning)
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn spawn_lightning_arc(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    origin: Vec3,
    start_entity: Option<Entity>,
    target_pos: Vec3,
    target_entity: Option<Entity>,
    spell_id: u32,
    chain_targets: Vec<(Vec3, Option<Entity>)>,
    caster_guid: Option<u64>,
) -> Entity {
    let is_chain = quest3d_combat::is_chain_lightning_spell(spell_id) || !chain_targets.is_empty();
    let seed = (origin.x * 1000.0 + origin.z * 100.0) as u64 ^ 0xABCD_EF12;
    let subdivisions = 4;
    let jitter_amplitude = if is_chain { 0.45 } else { 0.35 };
    let thickness = if is_chain { 0.12 } else { 0.09 };

    let points = generate_lightning_points(origin, target_pos, subdivisions, jitter_amplitude, seed);
    let camera_pos = origin + Vec3::new(0.0, 5.0, 10.0);
    let mesh = build_billboard_ribbon_mesh(&points, camera_pos, thickness);

    let color = Color::srgba(0.65, 0.95, 1.0, 0.95);
    let emissive = LinearRgba::rgb(8.0, 20.0, 50.0); // Bloom intense HDR

    let material = materials.add(StandardMaterial {
        base_color: color,
        emissive,
        unlit: true,
        alpha_mode: AlphaMode::Add,
        cull_mode: None,
        ..default()
    });

    let mid_point = (origin + target_pos) * 0.5;
    let light_entity = commands
        .spawn((
            PointLight {
                color,
                intensity: 45_000.0,
                range: 8.0,
                shadow_maps_enabled: false,
                ..default()
            },
            crate::spell_visual::VfxDynamicLight {
                initial_intensity: 45_000.0,
                max_duration: 0.26,
                pulsation: crate::art_recipes::LightPulsation::Pulse,
            },
            Transform::from_translation(mid_point),
        ))
        .id();

    commands
        .spawn((
            Mesh3d(meshes.add(mesh)),
            MeshMaterial3d(material),
            Transform::IDENTITY,
            bevy::light::NotShadowCaster,
            LightningArc {
                start_pos: origin,
                start_entity,
                target_pos,
                target_entity,
                subdivisions,
                jitter_amplitude,
                thickness,
                lifetime_timer: Timer::from_seconds(0.26, TimerMode::Once),
                flicker_timer: Timer::from_seconds(0.035, TimerMode::Repeating),
                spell_id,
                caster_guid,
                is_chain,
                chain_targets,
                chain_delay_timer: Timer::from_seconds(0.065, TimerMode::Once),
                light_entity: Some(light_entity),
                seed,
            },
        ))
        .id()
}

/// Système mettant à jour les éclairs, le scintillement nerveux, le billboarding et la chaîne d'éclairs
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn update_lightning_arcs_system(
    mut commands: Commands,
    time: Res<Time>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    camera_q: Query<&Transform, With<Camera3d>>,
    transforms_q: Query<&Transform, Without<Camera3d>>,
    mut arc_q: Query<(Entity, &Mesh3d, &mut LightningArc)>,
    vfx_assets: Option<Res<ParticleVfxAssets>>,
    mut impact_events: Option<MessageWriter<crate::projectiles::SpellImpactArrivalEvent>>,
) {
    let camera_pos = camera_q.iter().next().map(|t| t.translation).unwrap_or(Vec3::ZERO);

    for (entity, mesh_handle, mut arc) in &mut arc_q {
        arc.lifetime_timer.tick(time.delta());
        arc.flicker_timer.tick(time.delta());
        arc.chain_delay_timer.tick(time.delta());

        // Résolution dynamique des positions de départ et d'arrivée si entités présentes
        let start = arc
            .start_entity
            .and_then(|e| transforms_q.get(e).ok().map(|t| t.translation + Vec3::Y * 1.2))
            .unwrap_or(arc.start_pos);

        let end = arc
            .target_entity
            .and_then(|e| transforms_q.get(e).ok().map(|t| t.translation + Vec3::Y * 1.0))
            .unwrap_or(arc.target_pos);

        // Déclenchement du saut de chaîne vers la cible suivante si prêt
        if arc.is_chain && arc.chain_delay_timer.just_finished() && !arc.chain_targets.is_empty() {
            let next_target = arc.chain_targets.remove(0);
            let next_chain = arc.chain_targets.clone();
            arc.chain_targets.clear();

            spawn_lightning_arc(
                &mut commands,
                &mut meshes,
                &mut materials,
                end,
                arc.target_entity,
                next_target.0,
                next_target.1,
                arc.spell_id,
                next_chain,
                arc.caster_guid,
            );
        }

        if arc.lifetime_timer.is_finished() {
            // Émission de l'événement d'arrivée d'impact pour synchronisation audio/visuelle
            if let Some(ref mut writer) = impact_events {
                writer.write(crate::projectiles::SpellImpactArrivalEvent {
                    spell_id: arc.spell_id,
                    position: end,
                    caster_guid: arc.caster_guid,
                });
            }

            // Fin de vie de l'éclair : destruction de l'entité et de la PointLight associée
            if let Some(light) = arc.light_entity {
                commands.entity(light).despawn();
            }
            commands.entity(entity).despawn();

            // Éclatement d'étincelles électriques à l'impact
            if let Some(ref assets) = vfx_assets {
                for i in 0..7 {
                    let angle = (i as f32) * (std::f32::consts::TAU / 7.0);
                    let vel = Vec3::new(angle.cos() * 5.0, (i as f32 * 1.7).sin() * 4.0, angle.sin() * 5.0);
                    commands.spawn((
                        Mesh3d(assets.sphere_mesh.clone()),
                        MeshMaterial3d(assets.lightning_material.clone()),
                        Transform::from_translation(end).with_scale(Vec3::splat(0.14)),
                        ParticleInstance {
                            velocity: vel,
                            lifetime: 0.0,
                            max_lifetime: 0.22,
                            color_start: LinearRgba::rgb(0.7, 0.98, 1.0),
                            color_end: LinearRgba::rgb(0.1, 0.3, 0.9),
                            size_start: 0.14,
                            size_end: 0.02,
                            gravity: Vec3::new(0.0, -3.0, 0.0),
                            turbulence: 3.5,
                            phase_offset: i as f32,
                        },
                    ));
                }
            }
        } else if arc.flicker_timer.just_finished() {
            // Recalcul du ruban face caméra avec un nouveau jitter aléatoire
            arc.seed = arc.seed.wrapping_add(0x1337);
            let points = generate_lightning_points(start, end, arc.subdivisions, arc.jitter_amplitude, arc.seed);
            let new_mesh = build_billboard_ribbon_mesh(&points, camera_pos, arc.thickness);

            if let Some(mut mesh) = meshes.get_mut(&mesh_handle.0) {
                *mesh = new_mesh;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_lightning_points() {
        let p1 = Vec3::new(0.0, 0.0, 0.0);
        let p2 = Vec3::new(10.0, 0.0, 0.0);
        let points = generate_lightning_points(p1, p2, 3, 0.5, 12345);
        assert_eq!(points.len(), 9); // 2^3 + 1 = 9
        assert_eq!(points[0], p1);
        assert_eq!(*points.last().unwrap(), p2);
    }

    #[test]
    fn test_build_billboard_ribbon_mesh() {
        let points = vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(5.0, 1.0, 0.0),
            Vec3::new(10.0, 0.0, 0.0),
        ];
        let cam = Vec3::new(5.0, 5.0, 10.0);
        let mesh = build_billboard_ribbon_mesh(&points, cam, 0.1);
        assert_eq!(mesh.count_vertices(), 6);
    }
}
