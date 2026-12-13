//! TSK-447 : Portage des `ParticleEffectKind` (CPU, `particles.rs`) vers des
//! effets `bevy_hanabi` simulés sur GPU (compute shaders), en conservant les
//! paramètres visuels d'origine (gradients de couleur/taille, gravité,
//! turbulence, durée de vie) comme référence de non-régression.
//!
//! Les émetteurs Smoke/Steam/Explosion en flipbook texturé (`FlipbookModifier` et
//! `ParticleTextureModifier`, natifs à bevy_hanabi) sont un complément
//! ultérieur de ce module une fois les textures extraites des clients WoW
//! (cf. section §3 du ticket TSK-447) -- ils utilisent ici les mêmes
//! paramètres de gradient/taille que la version CPU, sans texture, en
//! attendant ce câblage.

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy_hanabi::prelude::*;

use crate::particles::ParticleEffectKind;

/// Capacité GPU (nombre max de particules vivantes simultanément) pour un
/// kind donné, dérivée de `rate * lifetime_max` avec une marge de sécurité.
pub(crate) fn capacity_for(rate: f32, max_lifetime: f32) -> u32 {
    ((rate * max_lifetime * 1.5).ceil() as u32).max(128)
}

/// Génère une texture procédurale de disque doux (dégradé radial, plein au
/// centre, tombant à 0 sur les bords) -- corrige le rendu par défaut de
/// bevy_hanabi qui, sans texture, dessine des quads opaques à bords francs
/// (aspect "carré plat" constaté visuellement via `vfx_preview.rs`, cf.
/// audit TSK-447 du 2026-09-06). Format R8Unorm : le seul canal (R) sert de
/// masque d'opacité via `ImageSampleMapping::ModulateOpacityFromR`, sans
/// affecter la couleur (gérée par `ColorOverLifetimeModifier`).
fn make_soft_dot_image(size: u32) -> Image {
    let half = size as f32 / 2.0;
    let mut data = vec![0u8; (size * size) as usize];
    for y in 0..size {
        for x in 0..size {
            let dx = (x as f32 + 0.5) - half;
            let dy = (y as f32 + 0.5) - half;
            let dist = (dx * dx + dy * dy).sqrt() / half;
            // Chute douce type "smoothstep" plutôt qu'un cercle à bord dur.
            let t = (1.0 - dist).clamp(0.0, 1.0);
            let falloff = t * t * (3.0 - 2.0 * t);
            data[(y * size + x) as usize] = (falloff * 255.0) as u8;
        }
    }
    Image::new(
        Extent3d { width: size, height: size, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::R8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    )
}

/// Nom du slot de texture partagé par tous les `EffectAsset` de ce module
/// pour le masque rond -- doit correspondre entre `module.add_texture_slot`
/// (dans chaque builder) et l'ordre du `Vec<Handle<Image>>` d'`EffectMaterial`
/// posé par `spawn_hanabi_effect`.
pub(crate) const ROUND_MASK_SLOT: &str = "round_mask";

/// Émetteur en forme de disque horizontal (rayon `radius`), avec une
/// hauteur de spawn aléatoire dans `height` ajoutée à la position -- couvre
/// la majorité des `ParticleEffectKind` d'origine (chute, jaillissement,
/// ondes au sol).
#[allow(clippy::too_many_arguments)]
fn effect_disk(
    name: &str,
    radius: f32,
    height: (f32, f32),
    vel_x: (f32, f32),
    vel_y: (f32, f32),
    vel_z: (f32, f32),
    lifetime: (f32, f32),
    color_keys: &[(f32, Vec4)],
    size_keys: &[(f32, f32)],
    gravity: Vec3,
    turbulence: f32,
    rate: f32,
    alpha_mode: bevy_hanabi::AlphaMode,
) -> EffectAsset {
    let writer = ExprWriter::new();

    // Position : disque XZ de rayon `radius` (échantillonnage en volume, donc
    // pas uniquement sur le bord), puis décalage vertical aléatoire dans
    // `height` ajouté par-dessus (les deux modificateurs d'init s'appliquent
    // dans l'ordre sur le même buffer d'attribut POSITION).
    let init_pos_disk = SetPositionCircleModifier {
        center: writer.lit(Vec3::ZERO).expr(),
        axis: writer.lit(Vec3::Y).expr(),
        radius: writer.lit(radius.max(0.01)).expr(),
        dimension: ShapeDimension::Volume,
    };
    let y_offset = writer.lit(height.0).uniform(writer.lit(height.1));
    let offset_vec = writer.lit(0.).vec3(y_offset, writer.lit(0.));
    let pos_with_height = (writer.attr(Attribute::POSITION) + offset_vec).expr();
    let init_pos_height = SetAttributeModifier::new(Attribute::POSITION, pos_with_height);

    // Vélocité : plage indépendante par axe, comme `particles.rs` d'origine.
    let vx = writer.lit(vel_x.0).uniform(writer.lit(vel_x.1));
    let vy = writer.lit(vel_y.0).uniform(writer.lit(vel_y.1));
    let vz = writer.lit(vel_z.0).uniform(writer.lit(vel_z.1));
    let vel = vx.vec3(vy, vz).expr();
    let init_vel = SetAttributeModifier::new(Attribute::VELOCITY, vel);

    let age = writer.lit(0.).expr();
    let init_age = SetAttributeModifier::new(Attribute::AGE, age);

    let lifetime_expr = writer.lit(lifetime.0).uniform(writer.lit(lifetime.1)).expr();
    let init_lifetime = SetAttributeModifier::new(Attribute::LIFETIME, lifetime_expr);

    // Phase aléatoire par particule (équivalent de `phase_offset` dans
    // `particles.rs`) pour désynchroniser l'ondulation de turbulence.
    let phase = (writer.rand(ScalarType::Float) * writer.lit(10.)).expr();
    let init_phase = SetAttributeModifier::new(Attribute::F32_0, phase);

    let update_accel = AccelModifier::new(writer.lit(gravity).expr());

    // Turbulence : même formule que `update_particles_system` (CPU) --
    // ondulation sinusoïdale X/Z ajoutée directement à la position, à
    // l'amplitude `turbulence * dt`, déphasée de 1.5 rad entre X et Z.
    let update_turbulence = if turbulence > 0.0 {
        let t = writer.time();
        let dt = writer.delta_time();
        let phase_attr = writer.attr(Attribute::F32_0);
        let wave_x = (t.clone() * writer.lit(4.) + phase_attr.clone()).sin() * writer.lit(turbulence) * dt.clone();
        let wave_z = (t * writer.lit(4.) + phase_attr + writer.lit(1.5)).cos() * writer.lit(turbulence) * dt;
        let wave = wave_x.vec3(writer.lit(0.), wave_z);
        let new_pos = (writer.attr(Attribute::POSITION) + wave).expr();
        Some(SetAttributeModifier::new(Attribute::POSITION, new_pos))
    } else {
        None
    };

    let mut gradient_color = bevy_hanabi::Gradient::new();
    for &(t, c) in color_keys {
        gradient_color.add_key(t, c);
    }

    let mut gradient_size = bevy_hanabi::Gradient::new();
    for &(t, s) in size_keys {
        gradient_size.add_key(t, Vec3::splat(s));
    }

    let round_mask_slot = 0u32; // hanabi 0.20 : index du slot dans le module (TSK-1014)
    let mut module = writer.finish();
    module.add_texture_slot(ROUND_MASK_SLOT, bevy_hanabi::SlotDimension::D2);

    let mut asset = EffectAsset::new(
        capacity_for(rate, lifetime.1),
        SpawnerSettings::rate(rate.into()),
        module,
    )
    .with_name(name)
    .with_alpha_mode(alpha_mode)
    .init(init_pos_disk)
    .init(init_pos_height)
    .init(init_vel)
    .init(init_age)
    .init(init_lifetime)
    .init(init_phase)
    .update(update_accel);

    if let Some(m) = update_turbulence {
        asset = asset.update(m);
    }

    asset
        .render(ColorOverLifetimeModifier::new(gradient_color))
        .render(ParticleTextureModifier {
            texture_slot: round_mask_slot,
            sample_mapping: ImageSampleMapping::ModulateOpacityFromR,
        })
        .render(SizeOverLifetimeModifier { gradient: gradient_size, screen_space_size: false })
}

/// Émetteur en volume sphérique compact (traînées d'ombre, micro-étincelles
/// électriques) -- couvre les kinds d'origine centrés sur un petit rayon
/// autour de l'émetteur plutôt que sur un disque au sol.
#[allow(clippy::too_many_arguments)]
fn effect_sphere(
    name: &str,
    spawn_radius: f32,
    vel_x: (f32, f32),
    vel_y: (f32, f32),
    vel_z: (f32, f32),
    lifetime: (f32, f32),
    color_keys: &[(f32, Vec4)],
    size_keys: &[(f32, f32)],
    gravity: Vec3,
    rate: f32,
    alpha_mode: bevy_hanabi::AlphaMode,
) -> EffectAsset {
    let writer = ExprWriter::new();

    let init_pos = SetPositionSphereModifier {
        center: writer.lit(Vec3::ZERO).expr(),
        radius: writer.lit(spawn_radius.max(0.01)).expr(),
        dimension: ShapeDimension::Volume,
    };

    let vx = writer.lit(vel_x.0).uniform(writer.lit(vel_x.1));
    let vy = writer.lit(vel_y.0).uniform(writer.lit(vel_y.1));
    let vz = writer.lit(vel_z.0).uniform(writer.lit(vel_z.1));
    let init_vel = SetAttributeModifier::new(Attribute::VELOCITY, vx.vec3(vy, vz).expr());

    let init_age = SetAttributeModifier::new(Attribute::AGE, writer.lit(0.).expr());
    let init_lifetime = SetAttributeModifier::new(
        Attribute::LIFETIME,
        writer.lit(lifetime.0).uniform(writer.lit(lifetime.1)).expr(),
    );

    let update_accel = AccelModifier::new(writer.lit(gravity).expr());

    let mut gradient_color = bevy_hanabi::Gradient::new();
    for &(t, c) in color_keys {
        gradient_color.add_key(t, c);
    }

    let mut gradient_size = bevy_hanabi::Gradient::new();
    for &(t, s) in size_keys {
        gradient_size.add_key(t, Vec3::splat(s));
    }

    let round_mask_slot = 0u32; // hanabi 0.20 : index du slot dans le module (TSK-1014)
    let mut module = writer.finish();
    module.add_texture_slot(ROUND_MASK_SLOT, bevy_hanabi::SlotDimension::D2);

    EffectAsset::new(
        capacity_for(rate, lifetime.1),
        SpawnerSettings::rate(rate.into()),
        module,
    )
    .with_name(name)
    .with_alpha_mode(alpha_mode)
    .init(init_pos)
    .init(init_vel)
    .init(init_age)
    .init(init_lifetime)
    .update(update_accel)
    .render(ColorOverLifetimeModifier::new(gradient_color))
    .render(ParticleTextureModifier {
        texture_slot: round_mask_slot,
        sample_mapping: ImageSampleMapping::ModulateOpacityFromR,
    })
    .render(SizeOverLifetimeModifier { gradient: gradient_size, screen_space_size: false })
}

/// Émetteur en spirale montante (`WaterSpiral`/`ArcaneSpiral` d'origine) :
/// vélocité tangentielle autour de l'axe Y via `SetVelocityCircleModifier`
/// (natif bevy_hanabi) + composante ascendante ajoutée par-dessus.
#[allow(clippy::too_many_arguments)]
fn effect_spiral(
    name: &str,
    radius: f32,
    height: (f32, f32),
    tangential_speed: f32,
    upward: (f32, f32),
    lifetime: (f32, f32),
    color_keys: &[(f32, Vec4)],
    size_keys: &[(f32, f32)],
    gravity: Vec3,
    rate: f32,
    alpha_mode: bevy_hanabi::AlphaMode,
) -> EffectAsset {
    let writer = ExprWriter::new();

    let init_pos_circle = SetPositionCircleModifier {
        center: writer.lit(Vec3::ZERO).expr(),
        axis: writer.lit(Vec3::Y).expr(),
        radius: writer.lit(radius.max(0.01)).expr(),
        dimension: ShapeDimension::Volume,
    };
    let y_offset = writer.lit(height.0).uniform(writer.lit(height.1));
    let offset_vec = writer.lit(0.).vec3(y_offset, writer.lit(0.));
    let pos_with_height = (writer.attr(Attribute::POSITION) + offset_vec).expr();
    let init_pos_height = SetAttributeModifier::new(Attribute::POSITION, pos_with_height);

    let init_vel_tangent = SetVelocityCircleModifier {
        center: writer.lit(Vec3::ZERO).expr(),
        axis: writer.lit(Vec3::Y).expr(),
        speed: writer.lit(tangential_speed).expr(),
    };
    let vy = writer.lit(upward.0).uniform(writer.lit(upward.1));
    let vel_with_upward =
        (writer.attr(Attribute::VELOCITY) + writer.lit(0.).vec3(vy, writer.lit(0.))).expr();
    let init_vel_upward = SetAttributeModifier::new(Attribute::VELOCITY, vel_with_upward);

    let init_age = SetAttributeModifier::new(Attribute::AGE, writer.lit(0.).expr());
    let init_lifetime = SetAttributeModifier::new(
        Attribute::LIFETIME,
        writer.lit(lifetime.0).uniform(writer.lit(lifetime.1)).expr(),
    );

    let update_accel = AccelModifier::new(writer.lit(gravity).expr());

    let mut gradient_color = bevy_hanabi::Gradient::new();
    for &(t, c) in color_keys {
        gradient_color.add_key(t, c);
    }

    let mut gradient_size = bevy_hanabi::Gradient::new();
    for &(t, s) in size_keys {
        gradient_size.add_key(t, Vec3::splat(s));
    }

    let round_mask_slot = 0u32; // hanabi 0.20 : index du slot dans le module (TSK-1014)
    let mut module = writer.finish();
    module.add_texture_slot(ROUND_MASK_SLOT, bevy_hanabi::SlotDimension::D2);

    EffectAsset::new(
        capacity_for(rate, lifetime.1),
        SpawnerSettings::rate(rate.into()),
        module,
    )
    .with_name(name)
    .with_alpha_mode(alpha_mode)
    .init(init_pos_circle)
    .init(init_pos_height)
    .init(init_vel_tangent)
    .init(init_vel_upward)
    .init(init_age)
    .init(init_lifetime)
    .update(update_accel)
    .render(ColorOverLifetimeModifier::new(gradient_color))
    .render(ParticleTextureModifier {
        texture_slot: round_mask_slot,
        sample_mapping: ImageSampleMapping::ModulateOpacityFromR,
    })
    .render(SizeOverLifetimeModifier { gradient: gradient_size, screen_space_size: false })
}

/// Construit l'`EffectAsset` bevy_hanabi correspondant à un `ParticleEffectKind`,
/// avec les mêmes paramètres visuels que le système CPU d'origine
/// (`particles.rs::update_particle_emitters_system`), tableau §2.1 de TSK-447.
pub fn build_effect_asset(kind: ParticleEffectKind) -> EffectAsset {
    use bevy_hanabi::AlphaMode as HanabiAlpha;
    match kind {
        ParticleEffectKind::Blizzard => effect_disk(
            "blizzard",
            2.0,
            (6.0, 10.0),
            (-1.0, 1.0),
            (-7.0, -4.0),
            (-1.0, 1.0),
            (1.2, 1.8),
            &[(0.0, Vec4::new(0.9, 0.95, 1.0, 1.0) * 2.0), (1.0, Vec4::new(0.3, 0.6, 1.0, 1.0) * 2.0)],
            &[(0.0, 0.16), (1.0, 0.04)],
            Vec3::new(0.0, -4.0, 0.0),
            2.5,
            150.0,
            HanabiAlpha::Add,
        ),
        ParticleEffectKind::RainOfFire => effect_disk(
            "rain_of_fire",
            2.0,
            (7.0, 12.0),
            (-0.5, 0.5),
            (-11.0, -7.0),
            (-0.5, 0.5),
            (0.9, 1.4),
            &[(0.0, Vec4::new(1.0, 0.7, 0.1, 1.0) * 2.0), (1.0, Vec4::new(0.8, 0.1, 0.0, 1.0) * 2.0)],
            &[(0.0, 0.22), (1.0, 0.06)],
            Vec3::new(0.0, -8.0, 0.0),
            1.2,
            125.0,
            HanabiAlpha::Add,
        ),
        ParticleEffectKind::Consecration => effect_disk(
            "consecration",
            2.0,
            (0.05, 0.05),
            (-0.3, 0.3),
            (1.5, 3.5),
            (-0.3, 0.3),
            (1.0, 1.6),
            &[(0.0, Vec4::new(1.0, 0.9, 0.3, 1.0) * 2.0), (1.0, Vec4::new(1.0, 0.5, 0.0, 1.0) * 2.0)],
            &[(0.0, 0.14), (1.0, 0.02)],
            Vec3::new(0.0, 0.5, 0.0),
            1.8,
            100.0,
            HanabiAlpha::Add,
        ),
        ParticleEffectKind::Flamestrike => effect_disk(
            "flamestrike",
            2.0,
            (0.1, 0.1),
            (-0.8, 0.8),
            (4.0, 8.0),
            (-0.8, 0.8),
            (0.6, 1.1),
            &[(0.0, Vec4::new(1.0, 0.9, 0.2, 1.0) * 2.0), (1.0, Vec4::new(0.9, 0.15, 0.0, 1.0) * 2.0)],
            &[(0.0, 0.28), (1.0, 0.05)],
            Vec3::new(0.0, 1.0, 0.0),
            3.0,
            200.0,
            HanabiAlpha::Add,
        ),
        ParticleEffectKind::ShadowTrail => effect_sphere(
            "shadow_trail",
            0.15,
            (-0.4, 0.4),
            (0.2, 0.8),
            (-0.4, 0.4),
            (0.5, 0.9),
            &[(0.0, Vec4::new(0.7, 0.1, 0.9, 1.0) * 2.0), (1.0, Vec4::new(0.1, 0.0, 0.2, 1.0) * 2.0)],
            &[(0.0, 0.18), (1.0, 0.02)],
            Vec3::ZERO,
            50.0,
            HanabiAlpha::Add,
        ),
        ParticleEffectKind::HealSparkles => effect_disk(
            "heal_sparkles",
            1.0,
            (0.2, 1.8),
            (-0.2, 0.2),
            (1.2, 2.2),
            (-0.2, 0.2),
            (0.8, 1.4),
            &[(0.0, Vec4::new(1.0, 0.95, 0.4, 1.0) * 2.0), (1.0, Vec4::new(0.5, 0.9, 0.2, 1.0) * 2.0)],
            &[(0.0, 0.12), (1.0, 0.02)],
            Vec3::new(0.0, 0.8, 0.0),
            2.0,
            100.0,
            HanabiAlpha::Add,
        ),
        ParticleEffectKind::WaterSpiral => effect_spiral(
            "water_spiral",
            0.8,
            (0.0, 0.8),
            2.5,
            (2.0, 4.0),
            (0.9, 1.5),
            &[(0.0, Vec4::new(0.3, 0.8, 1.0, 1.0) * 2.0), (1.0, Vec4::new(0.1, 0.4, 0.9, 1.0) * 2.0)],
            &[(0.0, 0.18), (1.0, 0.04)],
            Vec3::new(0.0, 0.5, 0.0),
            100.0,
            HanabiAlpha::Add,
        ),
        ParticleEffectKind::ArcaneSpiral => effect_spiral(
            "arcane_spiral",
            0.6,
            (0.1, 1.5),
            2.0,
            (1.5, 3.0),
            (0.7, 1.2),
            &[(0.0, Vec4::new(0.3, 0.8, 1.0, 1.0) * 2.0), (1.0, Vec4::new(0.8, 0.2, 1.0, 1.0) * 2.0)],
            &[(0.0, 0.14), (1.0, 0.03)],
            Vec3::new(0.0, 0.4, 0.0),
            75.0,
            HanabiAlpha::Add,
        ),
        ParticleEffectKind::EarthShock => effect_disk(
            "earth_shock",
            2.0,
            (0.05, 0.05),
            (-1.2, 1.2),
            (1.5, 4.0),
            (-1.2, 1.2),
            (0.6, 1.0),
            &[(0.0, Vec4::new(0.8, 0.6, 0.3, 1.0) * 2.0), (1.0, Vec4::new(0.4, 0.25, 0.1, 1.0) * 2.0)],
            &[(0.0, 0.18), (1.0, 0.03)],
            Vec3::new(0.0, -5.0, 0.0),
            2.0,
            125.0,
            HanabiAlpha::Add,
        ),
        ParticleEffectKind::LightningSpark => effect_sphere(
            "lightning_spark",
            0.25,
            (-3.5, 3.5),
            (-3.5, 3.5),
            (-3.5, 3.5),
            (0.15, 0.30),
            &[(0.0, Vec4::new(0.6, 0.95, 1.0, 1.0) * 2.0), (1.0, Vec4::new(0.1, 0.2, 0.9, 1.0) * 2.0)],
            &[(0.0, 0.14), (1.0, 0.02)],
            Vec3::ZERO,
            150.0,
            HanabiAlpha::Add,
        ),
        // Smoke/Steam : mêmes gradients/tailles que la version CPU d'origine
        // (`particles.rs`), sans texture pour l'instant -- le rendu en
        // flipbook animé (FlipbookModifier + ParticleTextureModifier natifs
        // bevy_hanabi) est un complément de ce builder une fois les textures
        // extraites (cf. §3/§4 du ticket TSK-447), pas un remplacement.
        ParticleEffectKind::Smoke => effect_disk(
            "smoke",
            1.2,
            (0.0, 0.4),
            (-0.35, 0.35),
            (1.8, 3.2),
            (-0.35, 0.35),
            (2.5, 4.2),
            &[(0.0, Vec4::new(0.35, 0.35, 0.38, 0.65)), (1.0, Vec4::new(0.70, 0.70, 0.75, 0.0))],
            &[(0.0, 3.5), (1.0, 16.0)],
            Vec3::new(0.0, 0.4, 0.0),
            1.5,
            75.0,
            HanabiAlpha::Blend,
        ),
        ParticleEffectKind::Steam => effect_disk(
            "steam",
            1.2,
            (0.0, 0.4),
            (-0.4, 0.4),
            (2.0, 3.8),
            (-0.4, 0.4),
            (1.8, 3.0),
            &[(0.0, Vec4::new(0.85, 0.90, 0.95, 0.55)), (1.0, Vec4::new(1.0, 1.0, 1.0, 0.0))],
            &[(0.0, 3.0), (1.0, 12.0)],
            Vec3::new(0.0, 0.5, 0.0),
            2.0,
            75.0,
            HanabiAlpha::Blend,
        ),
        // TSK-447 §4 étape 5 : nouveau kind, calqué visuellement sur
        // Flamestrike en attendant le flipbook `T_VFX_EXPLOSION_ANIM02`
        // (client Ascension, cf. §3.3bis) -- burst court et dense plutôt que
        // continu, cohérent avec un impact ponctuel plutôt qu'un DoT au sol.
        ParticleEffectKind::Explosion => effect_disk(
            "explosion",
            1.5,
            (0.0, 0.6),
            (-3.0, 3.0),
            (2.0, 6.0),
            (-3.0, 3.0),
            (0.4, 0.8),
            &[(0.0, Vec4::new(1.0, 0.85, 0.3, 1.0) * 3.0), (1.0, Vec4::new(0.6, 0.05, 0.0, 1.0) * 2.0)],
            &[(0.0, 0.35), (1.0, 0.05)],
            Vec3::new(0.0, -2.0, 0.0),
            4.0,
            600.0,
            HanabiAlpha::Add,
        ),
    }
}

/// Les sortes d'effets portees sur le GPU (une `EffectAsset` chacune ; prechauffees au chargement, TSK-1326).
pub const ALL_KINDS: &[ParticleEffectKind] = &[
    ParticleEffectKind::Blizzard,
    ParticleEffectKind::RainOfFire,
    ParticleEffectKind::Consecration,
    ParticleEffectKind::Flamestrike,
    ParticleEffectKind::ShadowTrail,
    ParticleEffectKind::HealSparkles,
    ParticleEffectKind::WaterSpiral,
    ParticleEffectKind::ArcaneSpiral,
    ParticleEffectKind::EarthShock,
    ParticleEffectKind::LightningSpark,
    ParticleEffectKind::Smoke,
    ParticleEffectKind::Steam,
    ParticleEffectKind::Explosion,
];

/// Ressource GPU : un `Handle<EffectAsset>` bevy_hanabi par `ParticleEffectKind`,
/// construits une fois au démarrage (`FromWorld`) à partir de `build_effect_asset`.
#[derive(Resource)]
pub struct HanabiVfxAssets {
    handles: bevy::platform::collections::HashMap<ParticleEffectKind, Handle<EffectAsset>>,
    round_mask: Handle<Image>,
    /// TSK-1318 : fumee et vapeur des decors (cheminees, forges, braseros).
    fumee_de_decor: Handle<EffectAsset>,
    vapeur_de_decor: Handle<EffectAsset>,
}

/// TSK-1318 : effet d'un decor fumant (une entite par emetteur, simulee sur le GPU, au lieu d'une
/// entite par particule simulee sur le processeur). Memes gradients, tailles, vitesses et durees que
/// la version processeur des decors ; rayon et debit de leurs emetteurs (`placements.rs` : 3
/// particules toutes les 0,18 s, rayon 0,6 x 0,6 pour la fumee ; toutes les 0,14 s, 0,5 x 0,6 pour la
/// vapeur).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct EffetDeDecor(pub ParticleEffectKind);

/// Debit et rayon d'un emetteur de decor processeur, repris pour son effet GPU.
pub fn debit_et_rayon_de_decor(kind: ParticleEffectKind) -> Option<(f32, f32)> {
    match kind {
        ParticleEffectKind::Smoke => Some((3.0 / 0.18, 0.6 * 0.6)),
        ParticleEffectKind::Steam => Some((3.0 / 0.14, 0.5 * 0.6)),
        _ => None,
    }
}

fn build_effet_de_decor(kind: ParticleEffectKind) -> EffectAsset {
    use bevy_hanabi::AlphaMode as HanabiAlpha;
    let (debit, rayon) = debit_et_rayon_de_decor(kind).expect("fumee ou vapeur");
    match kind {
        ParticleEffectKind::Smoke => effect_disk(
            "fumee_de_decor",
            rayon,
            (0.0, 0.4),
            (-0.35, 0.35),
            (1.8, 3.2),
            (-0.35, 0.35),
            (2.5, 4.2),
            &[(0.0, Vec4::new(0.35, 0.35, 0.38, 0.65)), (1.0, Vec4::new(0.70, 0.70, 0.75, 0.0))],
            &[(0.0, 3.5), (1.0, 16.0)],
            Vec3::new(0.0, 0.4, 0.0),
            1.5,
            debit,
            HanabiAlpha::Blend,
        ),
        _ => effect_disk(
            "vapeur_de_decor",
            rayon,
            (0.0, 0.4),
            (-0.4, 0.4),
            (2.0, 3.8),
            (-0.4, 0.4),
            (1.8, 3.0),
            &[(0.0, Vec4::new(0.85, 0.90, 0.95, 0.55)), (1.0, Vec4::new(1.0, 1.0, 1.0, 0.0))],
            &[(0.0, 3.0), (1.0, 12.0)],
            Vec3::new(0.0, 0.5, 0.0),
            2.0,
            debit,
            HanabiAlpha::Blend,
        ),
    }
}

impl HanabiVfxAssets {
    pub fn handle(&self, kind: ParticleEffectKind) -> Handle<EffectAsset> {
        self.handles
            .get(&kind)
            .cloned()
            .expect("HanabiVfxAssets: tous les ParticleEffectKind doivent avoir un EffectAsset enregistré")
    }

    /// Texture de masque rond partagée par tous les effets (slot `ROUND_MASK_SLOT`),
    /// utilisée par `spawn_hanabi_effect` pour peupler `EffectMaterial`.
    pub fn round_mask(&self) -> Handle<Image> {
        self.round_mask.clone()
    }

    /// TSK-1318 : effet GPU d'un decor fumant (`Smoke`, `Steam`), `None` pour les autres sortes.
    pub fn effet_de_decor(&self, kind: ParticleEffectKind) -> Option<Handle<EffectAsset>> {
        match kind {
            ParticleEffectKind::Smoke => Some(self.fumee_de_decor.clone()),
            ParticleEffectKind::Steam => Some(self.vapeur_de_decor.clone()),
            _ => None,
        }
    }

    /// TSK-1318 : les composants d'un effet de decor, a poser en enfant du decor (`decalage` local).
    pub fn composants_d_effet_de_decor(&self, kind: ParticleEffectKind, decalage: Vec3) -> Option<impl Bundle> {
        let effet = self.effet_de_decor(kind)?;
        Some((Transform::from_translation(decalage), ParticleEffect::new(effet), EffectMaterial { images: vec![self.round_mask()] }, EffetDeDecor(kind)))
    }
}

impl FromWorld for HanabiVfxAssets {
    fn from_world(world: &mut World) -> Self {


        let round_mask = {
            let mut images = world.resource_mut::<Assets<Image>>();
            images.add(make_soft_dot_image(32))
        };

        let mut effects = world.resource_mut::<Assets<EffectAsset>>();
        let mut handles = bevy::platform::collections::HashMap::new();
        for &kind in ALL_KINDS {
            handles.insert(kind, effects.add(build_effect_asset(kind)));
        }

        let fumee_de_decor = effects.add(build_effet_de_decor(ParticleEffectKind::Smoke));
        let vapeur_de_decor = effects.add(build_effet_de_decor(ParticleEffectKind::Steam));
        Self { handles, round_mask, fumee_de_decor, vapeur_de_decor }
    }
}

/// Spawne une entité `ParticleEffect` bevy_hanabi pour un `ParticleEffectKind`
/// donné, au point `center` -- équivalent GPU de
/// `particles::spawn_aoe_particle_emitter` (qui reste utilisé pour les kinds
/// pas encore migrés d'un point d'appel donné, le temps de la bascule
/// progressive prévue par TSK-447 §4). Attache `EffectMaterial` avec la
/// texture de masque rond (slot 0 = `ROUND_MASK_SLOT`) pour éviter le rendu
/// en quads à bords francs (cf. audit TSK-447 du 2026-09-06).
pub fn spawn_hanabi_effect(
    commands: &mut Commands,
    hanabi_assets: &HanabiVfxAssets,
    center: Vec3,
    kind: ParticleEffectKind,
) -> Entity {
    commands
        .spawn((
            Transform::from_translation(center),
            ParticleEffect::new(hanabi_assets.handle(kind)),
            EffectMaterial { images: vec![hanabi_assets.round_mask()] },
        ))
        .id()
}
