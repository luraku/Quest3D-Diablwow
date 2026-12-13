use bevy::prelude::*;

/// Types d'effets de particules spécialisés
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ParticleEffectKind {

    /// Tempête de neige et cristaux de givre descendants tourbillonnants (Mage Blizzard)
    Blizzard,
    /// Chute de braises ardentes et météores enflammés (Démoniste Pluie de feu)
    RainOfFire,
    /// Gerbes et piliers de lumière sacrée dorée ascendants (Paladin Consécration)
    Consecration,
    /// Colonne et étincelles de flammes explosives (Mage Choc de flammes)
    Flamestrike,
    /// Traînée de particules d'ombre spectrales violettes (Démoniste Trait de l'ombre)
    ShadowTrail,
    /// Étincelles dorées et lueurs de guérison ascendantes (Prêtre Soins)
    HealSparkles,
    /// Spirale d'eau montante et bulles scintillantes (Chaman Vague de soins)
    WaterSpiral,
    /// Spirale d'arcanes cyan / bleutée (Mage Téléportation & Projectiles des arcanes)
    ArcaneSpiral,
    /// Ondes de choc telluriques et poussières (Totems Terre / Impact physique)
    EarthShock,
    /// Étincelles et micro-arcs de foudre électrique cyan / bleutée (Éclair, Chaîne d'éclairs)
    LightningSpark,
    /// Volutes de fumée grise/cendrée montantes (Doodads de forge, cheminées, feux)
    Smoke,
    /// Vapeur et brume blanche ascendantes (Geysers, cascades, fumerolles)
    Steam,
    /// Boule de feu et souffle explosif bref (impact direct de sort Feu) -- TSK-447
    Explosion,
}

/// Composant pour un émetteur de particules actif dans le monde
#[derive(Component)]
pub struct ParticleEmitter {
    pub kind: ParticleEffectKind,
    pub spawn_timer: Timer,
    pub emitter_lifetime: Option<Timer>,
    pub radius: f32,
    pub active: bool,
}

/// Composant représentant une particule individuelle simulée
#[derive(Component)]
pub struct ParticleInstance {
    pub velocity: Vec3,
    pub lifetime: f32,
    pub max_lifetime: f32,
    pub color_start: LinearRgba,
    pub color_end: LinearRgba,
    pub size_start: f32,
    pub size_end: f32,
    pub gravity: Vec3,
    pub turbulence: f32,
    pub phase_offset: f32,
}

/// Cache des ressources partagées pour le rendu rapide des particules
#[derive(Resource)]
pub struct ParticleVfxAssets {
    pub quad_mesh: Handle<Mesh>,
    pub sphere_mesh: Handle<Mesh>,
    pub blizzard_material: Handle<StandardMaterial>,
    pub fire_material: Handle<StandardMaterial>,
    pub holy_material: Handle<StandardMaterial>,
    pub shadow_material: Handle<StandardMaterial>,
    pub arcane_material: Handle<StandardMaterial>,
    pub water_material: Handle<StandardMaterial>,
    pub earth_material: Handle<StandardMaterial>,
    pub rain_material: Handle<StandardMaterial>,
    pub snow_material: Handle<StandardMaterial>,
    pub storm_material: Handle<StandardMaterial>,
    pub lightning_material: Handle<StandardMaterial>,
    pub smoke_material: Handle<StandardMaterial>,
    pub steam_material: Handle<StandardMaterial>,
}

impl FromWorld for ParticleVfxAssets {
    fn from_world(world: &mut World) -> Self {
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        let quad_mesh = meshes.add(Plane3d::new(Vec3::Y, Vec2::splat(0.2)).mesh().build());
        let sphere_mesh = meshes.add(Sphere::new(0.09));

        let mut materials = world.resource_mut::<Assets<StandardMaterial>>();
        let blizzard_material = materials.add(StandardMaterial {
            base_color: Color::srgba(0.8, 0.95, 1.0, 0.9),
            emissive: LinearRgba::rgb(2.0, 4.0, 8.0),
            unlit: true,
            alpha_mode: AlphaMode::Add,
            ..default()
        });

        let fire_material = materials.add(StandardMaterial {
            base_color: Color::srgba(1.0, 0.45, 0.1, 0.95),
            emissive: LinearRgba::rgb(8.0, 2.5, 0.5),
            unlit: true,
            alpha_mode: AlphaMode::Add,
            ..default()
        });

        let holy_material = materials.add(StandardMaterial {
            base_color: Color::srgba(1.0, 0.9, 0.3, 0.9),
            emissive: LinearRgba::rgb(6.0, 5.0, 1.2),
            unlit: true,
            alpha_mode: AlphaMode::Add,
            ..default()
        });

        let shadow_material = materials.add(StandardMaterial {
            base_color: Color::srgba(0.6, 0.1, 0.9, 0.85),
            emissive: LinearRgba::rgb(3.5, 0.5, 6.0),
            unlit: true,
            alpha_mode: AlphaMode::Add,
            ..default()
        });

        let arcane_material = materials.add(StandardMaterial {
            base_color: Color::srgba(0.2, 0.7, 1.0, 0.9),
            emissive: LinearRgba::rgb(0.8, 4.0, 9.0),
            unlit: true,
            alpha_mode: AlphaMode::Add,
            ..default()
        });

        let water_material = materials.add(StandardMaterial {
            base_color: Color::srgba(0.2, 0.65, 1.0, 0.9),
            emissive: LinearRgba::rgb(1.5, 5.0, 8.0),
            unlit: true,
            alpha_mode: AlphaMode::Add,
            ..default()
        });

        let earth_material = materials.add(StandardMaterial {
            base_color: Color::srgba(0.65, 0.45, 0.2, 0.9),
            emissive: LinearRgba::rgb(3.0, 2.0, 0.8),
            unlit: true,
            alpha_mode: AlphaMode::Add,
            ..default()
        });

        let rain_material = materials.add(StandardMaterial {
            base_color: Color::srgba(0.7, 0.85, 1.0, 0.75),
            emissive: LinearRgba::rgb(0.5, 1.5, 3.0),
            unlit: true,
            alpha_mode: AlphaMode::Add,
            ..default()
        });

        let snow_material = materials.add(StandardMaterial {
            base_color: Color::srgba(0.95, 0.98, 1.0, 0.9),
            emissive: LinearRgba::rgb(2.5, 3.0, 4.0),
            unlit: true,
            alpha_mode: AlphaMode::Add,
            ..default()
        });

        let storm_material = materials.add(StandardMaterial {
            base_color: Color::srgba(0.5, 0.65, 0.85, 0.85),
            emissive: LinearRgba::rgb(0.8, 1.2, 2.5),
            unlit: true,
            alpha_mode: AlphaMode::Add,
            ..default()
        });

        let lightning_material = materials.add(StandardMaterial {
            base_color: Color::srgba(0.55, 0.90, 1.0, 0.95),
            emissive: LinearRgba::rgb(5.0, 12.0, 30.0),
            unlit: true,
            alpha_mode: AlphaMode::Add,
            ..default()
        });

        let smoke_material = materials.add(StandardMaterial {
            base_color: Color::srgba(0.45, 0.45, 0.48, 0.65),
            emissive: LinearRgba::rgb(0.08, 0.08, 0.10),
            unlit: true,
            alpha_mode: AlphaMode::Blend,
            ..default()
        });

        let steam_material = materials.add(StandardMaterial {
            base_color: Color::srgba(0.85, 0.90, 0.95, 0.55),
            emissive: LinearRgba::rgb(0.25, 0.30, 0.35),
            unlit: true,
            alpha_mode: AlphaMode::Blend,
            ..default()
        });

        Self {
            quad_mesh,
            sphere_mesh,
            blizzard_material,
            fire_material,
            holy_material,
            shadow_material,
            arcane_material,
            water_material,
            earth_material,
            rain_material,
            snow_material,
            storm_material,
            lightning_material,
            smoke_material,
            steam_material,
        }
    }
}

/// Spawne un émetteur de particules pour un effet de sort AOE persistant
pub fn spawn_aoe_particle_emitter(
    commands: &mut Commands,
    center: Vec3,
    radius: f32,
    kind: ParticleEffectKind,
    duration_sec: f32,
) {
    let duration = duration_sec.max(0.05);
    commands.spawn((
        Transform::from_translation(center),
        ParticleEmitter {
            kind,
            spawn_timer: Timer::from_seconds(0.04, TimerMode::Repeating),
            emitter_lifetime: Some(Timer::from_seconds(duration, TimerMode::Once)),
            radius,
            active: true,
        },
    ));
}

/// Générateur pseudo-aléatoire ultra-rapide sans dépendance externe
struct FastRng {
    state: u64,
}

impl FastRng {
    fn new(seed: u64) -> Self {
        Self { state: seed.max(1) }
    }

    fn next_u32(&mut self) -> u32 {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        (self.state & 0xFFFF_FFFF) as u32
    }

    fn gen_range(&mut self, min: f32, max: f32) -> f32 {
        let t = (self.next_u32() as f32) / (u32::MAX as f32);
        min + (max - min) * t
    }
}

/// Système de génération des particules depuis les émetteurs actifs
pub fn update_particle_emitters_system(
    mut commands: Commands,
    time: Res<Time>,
    vfx_assets: Res<ParticleVfxAssets>,
    mut emitters_q: Query<(Entity, &GlobalTransform, &mut ParticleEmitter)>,
) {
    let mut rng = FastRng::new((time.elapsed_secs_wrapped() * 1000.0) as u64 ^ 0x9E3779B9);

    for (entity, emitter_global_tf, mut emitter) in emitters_q.iter_mut() {
        if let Some(ref mut lt) = emitter.emitter_lifetime {
            lt.tick(time.delta());
            if lt.is_finished() {
                commands.entity(entity).despawn();
                continue;
            }
        }

        if !emitter.active {
            continue;
        }
        // TSK-1060 (mesure) : `QUEST3D_FUMEES=0` coupe la fumee et la vapeur des decors, pour chiffrer
        // leur cout (20 000 particules-entites a Hurlevent en distance 8). Par defaut : actives.
        static SANS_FUMEES: std::sync::LazyLock<bool> =
            std::sync::LazyLock::new(|| std::env::var("QUEST3D_FUMEES").is_ok_and(|v| v == "0"));
        if *SANS_FUMEES && matches!(emitter.kind, ParticleEffectKind::Smoke | ParticleEffectKind::Steam) {
            continue;
        }

        emitter.spawn_timer.tick(time.delta());
        if !emitter.spawn_timer.just_finished() {
            continue;
        }

        let emitter_center = emitter_global_tf.translation();
        let count = match emitter.kind {
            ParticleEffectKind::Blizzard => 6,
            ParticleEffectKind::RainOfFire => 5,
            ParticleEffectKind::Consecration => 4,
            ParticleEffectKind::Flamestrike => 8,
            ParticleEffectKind::ShadowTrail => 2,
            ParticleEffectKind::HealSparkles => 4,
            ParticleEffectKind::WaterSpiral => 4,
            ParticleEffectKind::ArcaneSpiral => 3,
            ParticleEffectKind::EarthShock => 5,
            ParticleEffectKind::LightningSpark => 6,
            ParticleEffectKind::Smoke => 3,
            ParticleEffectKind::Steam => 3,
            ParticleEffectKind::Explosion => 10,
        };

        for _ in 0..count {
            let angle = rng.gen_range(0.0, std::f32::consts::TAU);
            let dist = rng.gen_range(0.0, emitter.radius);
            let offset_x = angle.cos() * dist;
            let offset_z = angle.sin() * dist;

            let (spawn_pos, vel, max_lt, c_start, c_end, s_start, s_end, grav, turb, mat_handle) = match emitter.kind {
                ParticleEffectKind::Blizzard => {
                    let spawn = emitter_center + Vec3::new(offset_x, rng.gen_range(6.0, 10.0), offset_z);
                    let vel = Vec3::new(rng.gen_range(-1.0, 1.0), rng.gen_range(-7.0, -4.0), rng.gen_range(-1.0, 1.0));
                    (
                        spawn,
                        vel,
                        rng.gen_range(1.2, 1.8),
                        LinearRgba::rgb(0.9, 0.95, 1.0),
                        LinearRgba::rgb(0.3, 0.6, 1.0),
                        0.16,
                        0.04,
                        Vec3::new(0.0, -4.0, 0.0),
                        2.5,
                        vfx_assets.blizzard_material.clone(),
                    )
                }
                ParticleEffectKind::RainOfFire => {
                    let spawn = emitter_center + Vec3::new(offset_x, rng.gen_range(7.0, 12.0), offset_z);
                    let vel = Vec3::new(rng.gen_range(-0.5, 0.5), rng.gen_range(-11.0, -7.0), rng.gen_range(-0.5, 0.5));
                    (
                        spawn,
                        vel,
                        rng.gen_range(0.9, 1.4),
                        LinearRgba::rgb(1.0, 0.7, 0.1),
                        LinearRgba::rgb(0.8, 0.1, 0.0),
                        0.22,
                        0.06,
                        Vec3::new(0.0, -8.0, 0.0),
                        1.2,
                        vfx_assets.fire_material.clone(),
                    )
                }
                ParticleEffectKind::Consecration => {
                    let spawn = emitter_center + Vec3::new(offset_x, 0.05, offset_z);
                    let vel = Vec3::new(rng.gen_range(-0.3, 0.3), rng.gen_range(1.5, 3.5), rng.gen_range(-0.3, 0.3));
                    (
                        spawn,
                        vel,
                        rng.gen_range(1.0, 1.6),
                        LinearRgba::rgb(1.0, 0.9, 0.3),
                        LinearRgba::rgb(1.0, 0.5, 0.0),
                        0.14,
                        0.02,
                        Vec3::new(0.0, 0.5, 0.0),
                        1.8,
                        vfx_assets.holy_material.clone(),
                    )
                }
                ParticleEffectKind::Flamestrike => {
                    let spawn = emitter_center + Vec3::new(offset_x, 0.1, offset_z);
                    let vel = Vec3::new(rng.gen_range(-0.8, 0.8), rng.gen_range(4.0, 8.0), rng.gen_range(-0.8, 0.8));
                    (
                        spawn,
                        vel,
                        rng.gen_range(0.6, 1.1),
                        LinearRgba::rgb(1.0, 0.9, 0.2),
                        LinearRgba::rgb(0.9, 0.15, 0.0),
                        0.28,
                        0.05,
                        Vec3::new(0.0, 1.0, 0.0),
                        3.0,
                        vfx_assets.fire_material.clone(),
                    )
                }
                ParticleEffectKind::ShadowTrail => {
                    let spawn = emitter_center + Vec3::new(rng.gen_range(-0.15, 0.15), rng.gen_range(-0.15, 0.15), rng.gen_range(-0.15, 0.15));
                    let vel = Vec3::new(rng.gen_range(-0.4, 0.4), rng.gen_range(0.2, 0.8), rng.gen_range(-0.4, 0.4));
                    (
                        spawn,
                        vel,
                        rng.gen_range(0.5, 0.9),
                        LinearRgba::rgb(0.7, 0.1, 0.9),
                        LinearRgba::rgb(0.1, 0.0, 0.2),
                        0.18,
                        0.02,
                        Vec3::ZERO,
                        1.5,
                        vfx_assets.shadow_material.clone(),
                    )
                }
                ParticleEffectKind::HealSparkles => {
                    let spawn = emitter_center + Vec3::new(offset_x * 0.5, rng.gen_range(0.2, 1.8), offset_z * 0.5);
                    let vel = Vec3::new(rng.gen_range(-0.2, 0.2), rng.gen_range(1.2, 2.2), rng.gen_range(-0.2, 0.2));
                    (
                        spawn,
                        vel,
                        rng.gen_range(0.8, 1.4),
                        LinearRgba::rgb(1.0, 0.95, 0.4),
                        LinearRgba::rgb(0.5, 0.9, 0.2),
                        0.12,
                        0.02,
                        Vec3::new(0.0, 0.8, 0.0),
                        2.0,
                        vfx_assets.holy_material.clone(),
                    )
                }
                ParticleEffectKind::WaterSpiral => {
                    let phase = rng.gen_range(0.0, std::f32::consts::TAU);
                    let r = rng.gen_range(0.5, 1.1);
                    let spawn = emitter_center + Vec3::new(phase.cos() * r, rng.gen_range(0.0, 0.8), phase.sin() * r);
                    let vel = Vec3::new(-phase.sin() * 2.5, rng.gen_range(2.0, 4.0), phase.cos() * 2.5);
                    (
                        spawn,
                        vel,
                        rng.gen_range(0.9, 1.5),
                        LinearRgba::rgb(0.3, 0.8, 1.0),
                        LinearRgba::rgb(0.1, 0.4, 0.9),
                        0.18,
                        0.04,
                        Vec3::new(0.0, 0.5, 0.0),
                        2.8,
                        vfx_assets.water_material.clone(),
                    )
                }
                ParticleEffectKind::ArcaneSpiral => {
                    let phase = rng.gen_range(0.0, std::f32::consts::TAU);
                    let r = rng.gen_range(0.4, 0.8);
                    let spawn = emitter_center + Vec3::new(phase.cos() * r, rng.gen_range(0.1, 1.5), phase.sin() * r);
                    let vel = Vec3::new(-phase.sin() * 2.0, rng.gen_range(1.5, 3.0), phase.cos() * 2.0);
                    (
                        spawn,
                        vel,
                        rng.gen_range(0.7, 1.2),
                        LinearRgba::rgb(0.3, 0.8, 1.0),
                        LinearRgba::rgb(0.8, 0.2, 1.0),
                        0.14,
                        0.03,
                        Vec3::new(0.0, 0.4, 0.0),
                        2.2,
                        vfx_assets.arcane_material.clone(),
                    )
                }
                ParticleEffectKind::EarthShock => {
                    let spawn = emitter_center + Vec3::new(offset_x, 0.05, offset_z);
                    let vel = Vec3::new(rng.gen_range(-1.2, 1.2), rng.gen_range(1.5, 4.0), rng.gen_range(-1.2, 1.2));
                    (
                        spawn,
                        vel,
                        rng.gen_range(0.6, 1.0),
                        LinearRgba::rgb(0.8, 0.6, 0.3),
                        LinearRgba::rgb(0.4, 0.25, 0.1),
                        0.18,
                        0.03,
                        Vec3::new(0.0, -5.0, 0.0),
                        2.0,
                        vfx_assets.earth_material.clone(),
                    )
                }
                ParticleEffectKind::LightningSpark => {
                    let spawn = emitter_center + Vec3::new(rng.gen_range(-0.25, 0.25), rng.gen_range(-0.25, 0.25), rng.gen_range(-0.25, 0.25));
                    let vel = Vec3::new(rng.gen_range(-3.5, 3.5), rng.gen_range(-3.5, 3.5), rng.gen_range(-3.5, 3.5));
                    (
                        spawn,
                        vel,
                        rng.gen_range(0.15, 0.30),
                        LinearRgba::rgb(0.6, 0.95, 1.0),
                        LinearRgba::rgb(0.1, 0.2, 0.9),
                        0.14,
                        0.02,
                        Vec3::ZERO,
                        6.0,
                        vfx_assets.lightning_material.clone(),
                    )
                }
                ParticleEffectKind::Smoke => {
                    let spawn = emitter_center + Vec3::new(offset_x * 0.6, rng.gen_range(0.0, 0.4), offset_z * 0.6);
                    let vel = Vec3::new(rng.gen_range(-0.35, 0.35), rng.gen_range(1.8, 3.2), rng.gen_range(-0.35, 0.35));
                    (
                        spawn,
                        vel,
                        rng.gen_range(2.5, 4.2),
                        LinearRgba::rgb(0.35, 0.35, 0.38),
                        LinearRgba::rgb(0.70, 0.70, 0.75),
                        3.5,
                        16.0,
                        Vec3::new(0.0, 0.4, 0.0),
                        1.5,
                        vfx_assets.smoke_material.clone(),
                    )
                }
                ParticleEffectKind::Steam => {
                    let spawn = emitter_center + Vec3::new(offset_x * 0.6, rng.gen_range(0.0, 0.4), offset_z * 0.6);
                    let vel = Vec3::new(rng.gen_range(-0.4, 0.4), rng.gen_range(2.0, 3.8), rng.gen_range(-0.4, 0.4));
                    (
                        spawn,
                        vel,
                        rng.gen_range(1.8, 3.0),
                        LinearRgba::rgb(0.85, 0.90, 0.95),
                        LinearRgba::rgb(1.0, 1.0, 1.0),
                        3.0,
                        12.0,
                        Vec3::new(0.0, 0.5, 0.0),
                        2.0,
                        vfx_assets.steam_material.clone(),
                    )
                }
                ParticleEffectKind::Explosion => {
                    let spawn = emitter_center + Vec3::new(offset_x * 0.2, rng.gen_range(0.0, 0.2), offset_z * 0.2);
                    let vel = Vec3::new(rng.gen_range(-4.0, 4.0), rng.gen_range(2.0, 7.0), rng.gen_range(-4.0, 4.0));
                    (
                        spawn,
                        vel,
                        rng.gen_range(0.5, 1.0),
                        LinearRgba::rgb(1.0, 0.8, 0.2),
                        LinearRgba::rgb(0.8, 0.1, 0.0),
                        0.4,
                        1.2,
                        Vec3::new(0.0, -2.0, 0.0),
                        3.0,
                        vfx_assets.fire_material.clone(),
                    )
                }
            };



            commands.spawn((
                Mesh3d(vfx_assets.sphere_mesh.clone()),
                MeshMaterial3d(mat_handle),
                bevy::camera::visibility::RenderLayers::from_layers(&[0, 1, 2]),
                Transform::from_translation(spawn_pos).with_scale(Vec3::splat(s_start)),
                ParticleInstance {
                    velocity: vel,
                    lifetime: 0.0,
                    max_lifetime: max_lt,
                    color_start: c_start,
                    color_end: c_end,
                    size_start: s_start,
                    size_end: s_end,
                    gravity: grav,
                    turbulence: turb,
                    phase_offset: rng.gen_range(0.0, 10.0),
                },
            ));
        }
    }
}

/// Système de simulation physique et de mise à jour des particules individuelles
pub fn update_particles_system(
    mut commands: Commands,
    time: Res<Time>,
    mut particles_q: Query<(Entity, &mut Transform, &mut ParticleInstance)>,
) {
    let dt = time.delta_secs();
    let elapsed = time.elapsed_secs();

    for (entity, mut tf, mut p) in particles_q.iter_mut() {
        p.lifetime += dt;
        if p.lifetime >= p.max_lifetime {
            commands.entity(entity).despawn();
            continue;
        }

        let progress = (p.lifetime / p.max_lifetime).clamp(0.0, 1.0);

        // Application de la vitesse et de la gravité
        let grav = p.gravity;
        p.velocity += grav * dt;
        let mut delta_pos = p.velocity * dt;

        // Turbulence ondulatoire
        if p.turbulence > 0.0 {
            let wave_x = ((elapsed * 4.0 + p.phase_offset).sin()) * (p.turbulence * dt);
            let wave_z = ((elapsed * 4.0 + p.phase_offset + 1.5).cos()) * (p.turbulence * dt);
            delta_pos.x += wave_x;
            delta_pos.z += wave_z;
        }

        tf.translation += delta_pos;

        // Évolution de la taille (rétrécissement / dispersion)
        let current_size = p.size_start + (p.size_end - p.size_start) * progress;
        tf.scale = Vec3::splat(current_size.max(0.01));
    }
}
