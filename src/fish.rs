//! Module `fish` (TSK-445) : animation et simulation des bancs de poissons
//! dans les volumes d'eau (`WaterVolumes`, `WaterBox`).
//!
//! Spécifications :
//! - Trajectoires ondulatoires douces (flocking 3D + nage sinusoïdale).
//! - Confinement sous la surface de l'eau [fond, surface - 0.2m].
//! - Réaction de fuite / dispersion lors de la nage de l'avatar.
//! - Modèle 3D optimisé avec oscillation de queue (yaw wiggle).

use bevy::asset::RenderAssetUsages;
use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use bevy::render::mesh::PrimitiveTopology;
use rand::RngExt;


use crate::camera_follow::Avatar;
use crate::water::{WaterBox, WaterVolumes};

/// Composant marquant un banc de poissons coordonné
#[derive(Component)]
#[allow(dead_code)]
pub struct FishSchool {
    pub center: Vec3,
    pub velocity: Vec3,
    pub target_point: Vec3,
    pub water_box: WaterBox,
    pub bounds_min: Vec3,
    pub bounds_max: Vec3,
    pub speed: f32,
    pub school_radius: f32,
    pub waypoint_timer: f32,
}

/// Composant marquant un poisson individuel membre d'un banc
#[derive(Component)]
#[allow(dead_code)]
pub struct FishMember {
    pub local_offset: Vec3,
    pub target_offset: Vec3,
    pub base_speed: f32,
    pub wiggle_freq: f32,
    pub wiggle_phase: f32,
    pub scared_timer: f32,
}

/// Queue du poisson pour l'animation d'ondulation latérale
#[derive(Component)]
pub struct FishTail;

/// Ressource partagée contenant les assets (mesh et matériau) des poissons
#[derive(Resource)]
pub struct FishAssets {
    pub body_mesh: Handle<Mesh>,
    pub tail_mesh: Handle<Mesh>,
    pub material_silver: Handle<StandardMaterial>,
    pub material_golden: Handle<StandardMaterial>,
}

impl FromWorld for FishAssets {
    fn from_world(world: &mut World) -> Self {
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        let body_mesh = meshes.add(create_fish_body_mesh());
        let tail_mesh = meshes.add(create_fish_tail_mesh());

        let mut materials = world.resource_mut::<Assets<StandardMaterial>>();
        let material_silver = materials.add(StandardMaterial {
            base_color: Color::srgba(0.35, 0.70, 0.85, 0.95),
            metallic: 0.85,
            perceptual_roughness: 0.25,
            reflectance: 0.8,
            cull_mode: None,
            ..default()
        });

        let material_golden = materials.add(StandardMaterial {
            base_color: Color::srgba(0.95, 0.75, 0.25, 0.95),
            metallic: 0.90,
            perceptual_roughness: 0.20,
            reflectance: 0.9,
            cull_mode: None,
            ..default()
        });

        Self {
            body_mesh,
            tail_mesh,
            material_silver,
            material_golden,
        }
    }
}

/// Crée le mesh 3D fusiforme du corps du poisson (losange / ellipsoïde hydrodynamique)
pub fn create_fish_body_mesh() -> Mesh {
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());

    // Sommets du corps : museau (avant), flancs, dos, ventre, pédoncule caudal
    let positions = vec![
        [0.0, 0.0, -0.45],   // 0 : Museau avant (-Z)
        [-0.08, 0.0, -0.10], // 1 : Flanc gauche
        [0.08, 0.0, -0.10],  // 2 : Flanc droit
        [0.0, 0.10, -0.15],  // 3 : Nageoire dorsale / Dos
        [0.0, -0.07, -0.15], // 4 : Ventre
        [0.0, 0.0, 0.20],    // 5 : Pédoncule arrière (+Z)
    ];

    let normals = vec![
        [0.0, 0.0, -1.0],
        [-1.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, -1.0, 0.0],
        [0.0, 0.0, 1.0],
    ];

    let uvs = vec![
        [0.5, 0.0],
        [0.0, 0.5],
        [1.0, 0.5],
        [0.5, 0.2],
        [0.5, 0.8],
        [0.5, 1.0],
    ];

    let indices = vec![
        // Avant
        0, 3, 1,
        0, 2, 3,
        0, 1, 4,
        0, 4, 2,
        // Arrière
        3, 5, 1,
        2, 5, 3,
        1, 5, 4,
        4, 5, 2,
    ];

    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(bevy::render::mesh::Indices::U32(indices));
    mesh
}

/// Crée le mesh 3D de la nageoire caudale (queue articulée)
pub fn create_fish_tail_mesh() -> Mesh {
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());

    let positions = vec![
        [0.0, 0.0, 0.0],       // 0 : Attache
        [0.0, 0.12, 0.18],     // 1 : Lobe supérieur
        [0.0, 0.0, 0.12],      // 2 : Encoche centrale
        [0.0, -0.12, 0.18],    // 3 : Lobe inférieur
    ];

    let normals = vec![
        [1.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
    ];

    let uvs = vec![
        [0.0, 0.5],
        [1.0, 1.0],
        [0.7, 0.5],
        [1.0, 0.0],
    ];

    let indices = vec![
        0, 1, 2,
        0, 2, 3,
        0, 2, 1,
        0, 3, 2,
    ];

    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(bevy::render::mesh::Indices::U32(indices));
    mesh
}

/// Système de spawn et de gestion du cycle de vie des bancs de poissons dans les volumes d'eau
/// TSK-1080 : bancs presents au plus, et distance de la camera au-dela de laquelle un banc est retire.
const BANCS_MAX: usize = 12;
const DISTANCE_DE_RETRAIT: f32 = 160.0;

pub fn spawn_ambient_fish_system(
    mut commands: Commands,
    water_volumes: Res<WaterVolumes>,
    fish_assets: Res<FishAssets>,
    camera_q: Query<&Transform, With<crate::split_screen::PrimaryCamera>>,
    existing_schools_q: Query<(Entity, &FishSchool)>,
    time: Res<Time>,
    mut attente: Local<f32>,
) {
    // TSK-1061 : chercher un volume d'eau libre parcourt toutes les boites d'eau chargees
    // (3 ms par image sur le PC) ; une fois par seconde suffit pour faire apparaitre un banc.
    *attente -= time.delta_secs();
    if *attente > 0.0 {
        return;
    }
    *attente = 1.0;
    // TSK-1080 : la camera du joueur, pas la premiere `Camera3d` venue (reflet, apercus).
    let Some(cam_pos) = camera_q.iter().next().map(|t| t.translation) else { return };
    let mut rng = rand::rng();

    // TSK-1080 : les bancs restes en arriere sont retires (ils s'accumulaient en voyageant).
    let mut school_count = 0;
    for (e, s) in &existing_schools_q {
        if s.center.distance_squared(cam_pos) > DISTANCE_DE_RETRAIT * DISTANCE_DE_RETRAIT {
            commands.entity(e).despawn();
        } else {
            school_count += 1;
        }
    }
    if school_count >= BANCS_MAX {
        return;
    }
    let mut nouveaux: Vec<Vec3> = Vec::new();

    // TSK-1080 : boites a moins de 120 m, les plus proches d'abord, pour que les bancs (12 au plus)
    // entourent le joueur au lieu de s'eparpiller dans l'ordre de la table.
    let mut proches: Vec<(f32, Vec3, &WaterBox)> = water_volumes
        .tiles
        .values()
        .flatten()
        .filter_map(|b| {
            let c = Vec3::new((b.min_x + b.max_x) * 0.5, b.water_y - 1.2, (b.min_z + b.max_z) * 0.5);
            let d = c.distance_squared(cam_pos);
            (d <= 120.0 * 120.0).then_some((d, c, b))
        })
        .collect();
    proches.sort_by(|a, b| a.0.total_cmp(&b.0));
    {
        for (_, box_center, water_box) in proches {

            // Vérifie qu'aucun banc n'est déjà présent dans ce volume précis
            let already_spawned = existing_schools_q
                .iter()
                .map(|(_, s)| s.center)
                .chain(nouveaux.iter().copied())
                .any(|c| c.distance_squared(box_center) < 15.0 * 15.0);

            if already_spawned {
                continue;
            }
            // TSK-1080 : le plafond vaut aussi dans la boucle (1 503 bancs d'un coup sur la cote).
            if school_count >= BANCS_MAX {
                return;
            }
            school_count += 1;
            nouveaux.push(box_center);

            let min_y = water_box.water_y - 3.5;
            let max_y = water_box.water_y - 0.35;
            if min_y >= max_y {
                continue;
            }

            let initial_pos = Vec3::new(
                rng.random_range(water_box.min_x + 2.0..water_box.max_x - 2.0).clamp(water_box.min_x, water_box.max_x),
                rng.random_range(min_y..max_y),
                rng.random_range(water_box.min_z + 2.0..water_box.max_z - 2.0).clamp(water_box.min_z, water_box.max_z),
            );

            let school_id = commands
                .spawn((
                    Transform::from_translation(initial_pos),
                    Visibility::default(),
                    FishSchool {
                        center: initial_pos,
                        velocity: Vec3::new(0.8, 0.0, 0.5),
                        target_point: initial_pos + Vec3::new(5.0, 0.0, 5.0),
                        water_box: water_box.clone(),
                        bounds_min: Vec3::new(water_box.min_x + 1.0, min_y, water_box.min_z + 1.0),
                        bounds_max: Vec3::new(water_box.max_x - 1.0, max_y, water_box.max_z - 1.0),
                        speed: 1.8,
                        school_radius: 2.5,
                        waypoint_timer: 4.0,
                    },
                ))
                .id();

            // Spawn des 4 à 7 membres du banc
            let num_fish = rng.random_range(4..=7);
            for i in 0..num_fish {
                let offset = Vec3::new(
                    rng.random_range(-1.5..1.5),
                    rng.random_range(-0.4..0.4),
                    rng.random_range(-1.5..1.5),
                );

                let mat = if i == 0 {
                    fish_assets.material_golden.clone()
                } else {
                    fish_assets.material_silver.clone()
                };

                let fish_ent = commands
                    .spawn((
                        Mesh3d(fish_assets.body_mesh.clone()),
                        MeshMaterial3d(mat.clone()),
                        Transform::from_translation(offset),
                        NotShadowCaster,
                        FishMember {
                            local_offset: offset,
                            target_offset: offset,
                            base_speed: rng.random_range(1.6..2.2),
                            wiggle_freq: rng.random_range(8.0..12.0),
                            wiggle_phase: rng.random_range(0.0..std::f32::consts::TAU),
                            scared_timer: 0.0,
                        },
                    ))
                    .with_children(|p| {
                        p.spawn((
                            Mesh3d(fish_assets.tail_mesh.clone()),
                            MeshMaterial3d(mat),
                            Transform::from_xyz(0.0, 0.0, 0.20),
                            NotShadowCaster,
                            FishTail,
                        ));
                    })
                    .id();

                commands.entity(school_id).add_child(fish_ent);
            }
        }
    }
}

/// Met à jour la trajectoire des bancs de poissons et l'animation de nage ondulatoire
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn update_ambient_fish_system(
    time: Res<Time>,
    avatar_q: Query<&Transform, (With<Avatar>, Without<FishSchool>, Without<FishMember>)>,
    mut school_q: Query<(&mut Transform, &mut FishSchool, &Children)>,
    mut member_q: Query<(&mut Transform, &mut FishMember, &Children), (Without<FishSchool>, Without<FishTail>, Without<Avatar>)>,
    mut tail_q: Query<&mut Transform, (With<FishTail>, Without<FishSchool>, Without<FishMember>, Without<Avatar>)>,
) {
    let delta = time.delta_secs();
    let total_time = time.elapsed_secs();
    let avatar_pos = avatar_q.iter().next().map(|t| t.translation);
    let mut rng = rand::rng();

    for (mut school_tf, mut school, children) in &mut school_q {
        school.waypoint_timer -= delta;

        // 1. Réaction d'effarouchement (avatar proche dans l'eau)
        let mut scared_boost = 1.0;
        if let Some(pos) = avatar_pos {
            let dist_to_avatar = school.center.distance(pos);
            if dist_to_avatar < 6.0 {
                scared_boost = 2.4;
                let away_dir = (school.center - pos).normalize_or_zero();
                school.target_point = school.center + away_dir * 10.0;
                school.target_point = school.target_point.clamp(school.bounds_min, school.bounds_max);
                school.waypoint_timer = 2.5;
            }
        }

        // 2. Nouveau waypoint aléatoire si le timer expire
        if school.waypoint_timer <= 0.0 || school.center.distance_squared(school.target_point) < 1.0 {
            school.target_point = Vec3::new(
                rng.random_range(school.bounds_min.x..school.bounds_max.x),
                rng.random_range(school.bounds_min.y..school.bounds_max.y),
                rng.random_range(school.bounds_min.z..school.bounds_max.z),
            );
            school.waypoint_timer = rng.random_range(4.0..8.0);
        }

        // 3. Déplacement fluide vers le waypoint
        let dir_to_target = (school.target_point - school.center).normalize_or_zero();
        school.velocity = school.velocity.lerp(dir_to_target * (school.speed * scared_boost), delta * 2.0);
        let step = school.velocity * delta;
        school.center += step;
        school.center = school.center.clamp(school.bounds_min, school.bounds_max);
        school_tf.translation = school.center;


        // 4. Orientation du banc selon la vitesse
        if school.velocity.length_squared() > 0.05 {
            let forward = school.velocity.normalize();
            let yaw_pitch = Quat::from_rotation_arc(Vec3::NEG_Z, forward);
            school_tf.rotation = school_tf.rotation.slerp(yaw_pitch, delta * 3.5);
        }

        // 5. Mise à jour individuelle des membres et de l'ondulation de nage
        for child in children.iter() {
            if let Ok((mut member_tf, member, fish_children)) = member_q.get_mut(child) {
                // Petite variation locale de position
                let wiggle = (total_time * member.wiggle_freq * scared_boost + member.wiggle_phase).sin();
                let lateral_offset = wiggle * 0.08;
                
                member_tf.translation = member.local_offset + Vec3::new(lateral_offset, 0.0, 0.0);

                // Roulis et lacet en nage
                let body_yaw = Quat::from_rotation_y(wiggle * 0.12);
                member_tf.rotation = body_yaw;

                // Ondulation de la queue
                for tail_child in fish_children.iter() {
                    if let Ok(mut tail_tf) = tail_q.get_mut(tail_child) {
                        let tail_wiggle = (total_time * member.wiggle_freq * scared_boost + member.wiggle_phase - 0.6).sin();
                        tail_tf.rotation = Quat::from_rotation_y(tail_wiggle * 0.35);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_create_fish_body_mesh_topology() {
        let mesh = create_fish_body_mesh();
        assert_eq!(mesh.primitive_topology(), PrimitiveTopology::TriangleList);
        assert!(mesh.attribute(Mesh::ATTRIBUTE_POSITION).is_some());
        assert!(mesh.attribute(Mesh::ATTRIBUTE_NORMAL).is_some());
        assert!(mesh.attribute(Mesh::ATTRIBUTE_UV_0).is_some());
    }

    #[test]
    fn test_create_fish_tail_mesh_topology() {
        let mesh = create_fish_tail_mesh();
        assert_eq!(mesh.primitive_topology(), PrimitiveTopology::TriangleList);
        assert!(mesh.attribute(Mesh::ATTRIBUTE_POSITION).is_some());
        assert!(mesh.indices().is_some());
    }

    /// TSK-1080 : sur une cote (une boite d'eau par case), 12 bancs au plus, centres a plus de 15 m
    /// les uns des autres ; la camera partie au loin, ils sont retires. Avant : un banc par boite
    /// (1 503 en jeu), jamais retire.
    #[test]
    fn les_bancs_sont_plafonnes_et_retires_au_loin() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins).init_resource::<Assets<Mesh>>().init_resource::<Assets<StandardMaterial>>().init_resource::<FishAssets>();
        let mut eau = WaterVolumes::default();
        let boites = (0..400).map(|i| {
            let (x, z) = ((i % 20) as f32 * 5.0, (i / 20) as f32 * 5.0);
            WaterBox { min_x: x, max_x: x + 5.0, min_z: z, max_z: z + 5.0, water_y: 0.0, kind: "ocean".into(), quad: None }
        });
        eau.insert_tile((0, 0), boites.collect());
        app.insert_resource(eau).add_systems(Update, spawn_ambient_fish_system);
        // Une seconde par image : la recherche de bancs n'a lieu qu'une fois par seconde.
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(quest3d_plateforme::time::Duration::from_millis(200)));
        let camera = app.world_mut().spawn((Transform::from_xyz(50.0, 5.0, 50.0), crate::split_screen::PrimaryCamera)).id();
        let bancs = |app: &mut App| app.world_mut().query::<&FishSchool>().iter(app.world()).count();
        app.update();
        let n = bancs(&mut app);
        assert!((1..=BANCS_MAX).contains(&n), "{n} bancs");
        // Les plus proches de la camera d'abord : tous a moins de 40 m.
        let loin = app.world_mut().query::<&FishSchool>().iter(app.world()).map(|s| s.center.xz().distance(Vec2::new(50.0, 50.0))).fold(0.0, f32::max);
        assert!(loin < 40.0, "banc a {loin} m");
        app.world_mut().entity_mut(camera).insert(Transform::from_xyz(5000.0, 5.0, 5000.0));
        for _ in 0..8 {
            app.update();
        }
        assert_eq!(bancs(&mut app), 0);
    }

    #[test]
    fn test_fish_school_bounds_confinement() {
        let water_box = WaterBox {
            min_x: 10.0,
            max_x: 50.0,
            min_z: 20.0,
            max_z: 60.0,
            water_y: 100.0,
            kind: "ocean".into(),
            quad: None,
        };

        let min_bounds = Vec3::new(water_box.min_x + 1.0, water_box.water_y - 3.5, water_box.min_z + 1.0);
        let max_bounds = Vec3::new(water_box.max_x - 1.0, water_box.water_y - 0.35, water_box.max_z - 1.0);

        let out_of_bounds_pos = Vec3::new(5.0, 105.0, 70.0);
        let clamped = out_of_bounds_pos.clamp(min_bounds, max_bounds);

        assert!(clamped.x >= min_bounds.x && clamped.x <= max_bounds.x);
        assert!(clamped.y <= water_box.water_y - 0.35); // Toujours sous l'eau
        assert!(clamped.z >= min_bounds.z && clamped.z <= max_bounds.z);
    }
}
