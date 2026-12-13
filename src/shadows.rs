//! TSK-223 / TSK-281 -- Gestion avancée des ombres : Ombres au sol douces (WoW Blob Shadows),
//! Cascades CSM (4 cascades logarithmiques), Stabilisation par Texel Snapping (constructeur de cascades de Bevy) et Biais Proportionnel.

use avian3d::prelude::*;
use bevy::light::{CascadeShadowConfig, CascadeShadowConfigBuilder};
use bevy::prelude::*;
use bevy::asset::RenderAssetUsages;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

use crate::camera_follow::Avatar;
use crate::net_entities::{NameplateStats, RemoteEntity};

/// TSK-281 : Paramètres et réglages avancés du système d'ombres
#[derive(Resource, Clone)]
pub struct ShadowSettings {
    pub directional_shadows_enabled: bool,
    pub blob_shadows_enabled: bool,
    pub shadow_distance: f32,
    pub num_cascades: usize,
    pub first_cascade_far_bound: f32,
    pub depth_bias: f32,
    pub normal_bias: f32,
    pub texel_snapping_enabled: bool,
}

/// TSK-909 : nombre de cascades CSM (1 a 4), `QUEST3D_OMBRES_CASCADES` pour comparer ; 3 par defaut,
/// chaque cascade etant une passe complete de la scene dans son frustum.
pub fn nombre_de_cascades() -> usize {
    quest3d_plateforme::env::var("QUEST3D_OMBRES_CASCADES")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .map(|n| n.clamp(1, 4))
        .unwrap_or(3)
}

/// TSK-909 : rayon englobant (x echelle, en yards) sous lequel un doodad ne projette pas d'ombre
/// (`NotShadowCaster`) ; `QUEST3D_OMBRES_RAYON_MIN`, 2 yd par defaut (buissons, caisses, panneaux).
pub fn rayon_min_projetant_une_ombre() -> f32 {
    static CACHE: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *CACHE.get_or_init(|| {
        quest3d_plateforme::env::var("QUEST3D_OMBRES_RAYON_MIN")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(2.0)
    })
}

impl Default for ShadowSettings {
    fn default() -> Self {
        Self {
            directional_shadows_enabled: true,
            blob_shadows_enabled: false,
            shadow_distance: 120.0,
            num_cascades: nombre_de_cascades(),
            first_cascade_far_bound: 10.0,
            // TSK-298 / TSK-432 : Biais équilibré pour éliminer l'acné d'ombre tout en conservant des ombres nettes
            depth_bias: 0.04, // 2026-11-05 : acne d'ombre en trame sur le terrain eclaire (PC)
            normal_bias: 2.0,
            texel_snapping_enabled: true,
        }
    }
}

/// Composant marquant l'entité ombre au sol attachée à un personnage ou un monstre
#[derive(Component)]
pub struct BlobShadow {
    pub parent_entity: Entity,
    pub base_radius: f32,
}

/// Cache des ressources partagées pour le rendu des ombres au sol
#[derive(Resource)]
pub struct BlobShadowAssets {
    pub mesh: Handle<Mesh>,
    pub material: Handle<StandardMaterial>,
    pub small_material: Handle<StandardMaterial>,
    pub large_material: Handle<StandardMaterial>,
}

impl FromWorld for BlobShadowAssets {
    fn from_world(world: &mut World) -> Self {
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        let mesh = meshes.add(
            Plane3d::new(Vec3::Y, Vec2::splat(1.0))
                .mesh()
                .build(),
        );

        let mut images = world.resource_mut::<Assets<Image>>();
        let texture_size = 64;
        let mut data = Vec::with_capacity(texture_size * texture_size * 4);
        let center = (texture_size as f32 - 1.0) / 2.0;
        let max_r = center;

        for y in 0..texture_size {
            for x in 0..texture_size {
                let dx = x as f32 - center;
                let dy = y as f32 - center;
                let dist = (dx * dx + dy * dy).sqrt() / max_r;
                let alpha = if dist >= 1.0 {
                    0.0
                } else {
                    // Dégradé cosinusoïdal doux typique de l'ombre au sol de World of Warcraft
                    let t = (dist * std::f32::consts::PI * 0.5).cos();
                    (t * t * 0.70 * 255.0).clamp(0.0, 255.0)
                };

                // Teinte d'ombre noire/bleutée naturelle WoW
                data.push(12);  // R
                data.push(16);  // G
                data.push(24);  // B
                data.push(alpha as u8); // A
            }
        }

        let image = Image::new(
            Extent3d {
                width: texture_size as u32,
                height: texture_size as u32,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            data,
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        );
        let texture_handle = images.add(image);

        let mut materials = world.resource_mut::<Assets<StandardMaterial>>();
        let material = materials.add(StandardMaterial {
            base_color: Color::WHITE,
            base_color_texture: Some(texture_handle.clone()),
            alpha_mode: AlphaMode::Blend,
            unlit: true,
            cull_mode: None,
            depth_bias: 0.001,
            ..default()
        });

        let small_material = materials.add(StandardMaterial {
            base_color: Color::WHITE,
            base_color_texture: Some(texture_handle.clone()),
            alpha_mode: AlphaMode::Blend,
            unlit: true,
            cull_mode: None,
            depth_bias: 0.001,
            ..default()
        });

        let large_material = materials.add(StandardMaterial {
            base_color: Color::WHITE,
            base_color_texture: Some(texture_handle),
            alpha_mode: AlphaMode::Blend,
            unlit: true,
            cull_mode: None,
            depth_bias: 0.001,
            ..default()
        });

        Self {
            mesh,
            material,
            small_material,
            large_material,
        }
    }
}

/// Construit la configuration de cascades d'ombres adaptées à la caméra troisième personne
pub fn build_directional_shadow_config() -> CascadeShadowConfig {
    build_directional_shadow_config_with_distance(120.0, 10.0, nombre_de_cascades())
}

/// TSK-281 / TSK-432 : Construit la configuration CSM avec distance paramétrable et chevauchement doux.
/// TSK-909 : le nombre de cascades vient de `ShadowSettings` (il etait fixe a 4).
pub fn build_directional_shadow_config_with_distance(max_distance: f32, first_bound: f32, num_cascades: usize) -> CascadeShadowConfig {
    CascadeShadowConfigBuilder {
        num_cascades: num_cascades.clamp(1, 4),
        first_cascade_far_bound: first_bound,
        maximum_distance: max_distance,
        minimum_distance: 0.1,
        overlap_proportion: 0.25,
    }
    .build()
}

/// TSK-281 : Système de mise à jour dynamique des ombres directionnelles et CSM
pub fn update_directional_shadows_system(
    settings: Res<ShadowSettings>,
    mut sun_q: Query<(&mut DirectionalLight, &mut CascadeShadowConfig, &Transform)>,
) {
    if !settings.is_changed() {
        return;
    }

    for (mut light, mut cascade_config, _tf) in sun_q.iter_mut() {
        light.shadow_maps_enabled = settings.directional_shadows_enabled;

        // Biais dynamique proportionnel à la distance d'ombre pour éliminer l'acné d'ombre et le décollement
        // TSK-298 : plafonds relevés (0.08->0.12, 1.2->1.8) pour laisser de la
        // marge au `normal_bias` par défaut plus élevé sans être re-clampé
        // immédiatement vers la valeur d'avant la correction.
        let bias_factor = (settings.shadow_distance / 150.0).clamp(0.5, 3.0);
        light.shadow_depth_bias = (settings.depth_bias * bias_factor).clamp(0.005, 0.12);
        light.shadow_normal_bias = (settings.normal_bias * bias_factor).clamp(0.2, 1.8);

        *cascade_config = build_directional_shadow_config_with_distance(
            settings.shadow_distance,
            settings.first_cascade_far_bound,
            settings.num_cascades,
        );
    }
}

/// Système créant et mettant à jour les ombres au sol douces (Blob Shadows) sous le joueur et les monstres/PNJ
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn update_blob_shadows_system(
    mut commands: Commands,
    shadow_assets: Res<BlobShadowAssets>,
    settings: Option<Res<ShadowSettings>>,
    spatial_query: SpatialQuery,
    avatar_q: Query<(Entity, &Transform), With<Avatar>>,
    remote_q: Query<(Entity, &Transform, Option<&NameplateStats>), (With<RemoteEntity>, Without<Avatar>)>,
    mut shadow_q: Query<(Entity, &mut Transform, &mut BlobShadow), (Without<Avatar>, Without<RemoteEntity>)>,
) {
    if let Some(ref s) = settings {
        if !s.blob_shadows_enabled {
            for (shadow_e, _, _) in &shadow_q {
                commands.entity(shadow_e).despawn();
            }
            return;
        }
    }
    // 1. Mise à jour ou création de l'ombre de l'avatar local
    for (avatar_entity, avatar_transform) in &avatar_q {
        let avatar_pos = avatar_transform.translation;
        let (ground_y, ground_normal) = find_ground_elevation_and_normal(&spatial_query, avatar_pos)
            .unwrap_or((avatar_pos.y, Vec3::Y));
        let shadow_pos = Vec3::new(avatar_pos.x, ground_y, avatar_pos.z) + ground_normal * 0.03;
        let shadow_rot = Quat::from_rotation_arc(Vec3::Y, ground_normal.normalize_or_zero());
        let height_above_ground = (avatar_pos.y - ground_y).max(0.0);
        let scale_factor = (1.0 - (height_above_ground / 6.0)).clamp(0.35, 1.0);

        let mut existing_shadow = None;
        for (shadow_e, mut s_transform, s_blob) in &mut shadow_q {
            if s_blob.parent_entity == avatar_entity {
                s_transform.translation = shadow_pos;
                s_transform.rotation = shadow_rot;
                s_transform.scale = Vec3::new(0.95 * scale_factor, 1.0, 0.95 * scale_factor);
                existing_shadow = Some(shadow_e);
                break;
            }
        }

        if existing_shadow.is_none() {
            commands.spawn((
                Mesh3d(shadow_assets.mesh.clone()),
                MeshMaterial3d(shadow_assets.material.clone()),
                Transform::from_translation(shadow_pos)
                    .with_rotation(shadow_rot)
                    .with_scale(Vec3::splat(0.95)),
                bevy::light::NotShadowCaster,
                BlobShadow {
                    parent_entity: avatar_entity,
                    base_radius: 0.95,
                },
            ));
        }
    }

    // 2. Mise à jour ou création des ombres des créatures/PNJ/joueurs distants
    for (remote_entity, remote_transform, stats_opt) in &remote_q {
        let remote_pos = remote_transform.translation;
        let (ground_y, ground_normal) = find_ground_elevation_and_normal(&spatial_query, remote_pos)
            .unwrap_or((remote_pos.y, Vec3::Y));
        let shadow_pos = Vec3::new(remote_pos.x, ground_y, remote_pos.z) + ground_normal * 0.03;
        let shadow_rot = Quat::from_rotation_arc(Vec3::Y, ground_normal.normalize_or_zero());

        let base_radius = if let Some(stats) = stats_opt {
            if stats.max_health.unwrap_or(100) < 15 {
                0.45 // Petit animal (lapin, écureuil, poulet)
            } else if stats.max_health.unwrap_or(100) > 2000 {
                1.50 // Grand monstre / élite
            } else {
                0.85 // Taille standard PNJ / joueur
            }
        } else {
            0.85
        };

        let mut existing_shadow = None;
        for (shadow_e, mut s_transform, s_blob) in &mut shadow_q {
            if s_blob.parent_entity == remote_entity {
                s_transform.translation = shadow_pos;
                s_transform.rotation = shadow_rot;
                s_transform.scale = Vec3::new(s_blob.base_radius, 1.0, s_blob.base_radius);
                existing_shadow = Some(shadow_e);
                break;
            }
        }

        if existing_shadow.is_none() {
            let mat = if base_radius < 0.6 {
                shadow_assets.small_material.clone()
            } else if base_radius > 1.2 {
                shadow_assets.large_material.clone()
            } else {
                shadow_assets.material.clone()
            };

            commands.spawn((
                Mesh3d(shadow_assets.mesh.clone()),
                MeshMaterial3d(mat),
                Transform::from_translation(shadow_pos)
                    .with_rotation(shadow_rot)
                    .with_scale(Vec3::splat(base_radius)),
                bevy::light::NotShadowCaster,
                BlobShadow {
                    parent_entity: remote_entity,
                    base_radius,
                },
            ));
        }
    }

    // 3. Nettoyage des ombres orphelines (entités despawnées)
    for (shadow_e, _, s_blob) in &shadow_q {
        let avatar_exists = avatar_q.iter().any(|(e, _)| e == s_blob.parent_entity);
        let remote_exists = remote_q.iter().any(|(e, _, _)| e == s_blob.parent_entity);
        if !avatar_exists && !remote_exists {
            commands.entity(shadow_e).despawn();
        }
    }
}

/// Détermine l'altitude et la normale du sol directement sous un point donné via raycast descendant
fn find_ground_elevation_and_normal(spatial_query: &SpatialQuery, pos: Vec3) -> Option<(f32, Vec3)> {
    let origin = pos + Vec3::Y * 0.8;
    let filter = SpatialQueryFilter::default();
    let hits = spatial_query.ray_hits(origin, Dir3::NEG_Y, 8.0, 6, true, &filter);
    hits.iter()
        .filter(|h| h.normal.y >= 0.2)
        .min_by(|a, b| a.distance.total_cmp(&b.distance))
        .map(|h| (origin.y - h.distance, h.normal))
}
