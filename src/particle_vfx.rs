//! TSK-282 / TSK-415 / DEC-022 -- Moteur de Particules & VFX
//! Réexporte directement la crate modulaire `quest3d-vfx`.

use bevy::prelude::*;
pub use quest3d_vfx::*;

/// Système générant les particules météo (pluie, neige, tempête) autour de la caméra du joueur
pub fn update_weather_particles_system(
    mut commands: Commands,
    time: Res<Time>,
    vfx_assets: Option<Res<ParticleVfxAssets>>,
    weather: Option<Res<crate::sky::WeatherState>>,
    weather_settings: Option<Res<crate::sky::WeatherSettings>>,
    camera_q: Query<&Transform, With<Camera3d>>,
) {
    // TSK-1322 : la meteo passe par le GPU (`meteo_gpu`) ; ce chemin ne sert plus qu'a la comparaison.
    if !crate::meteo_gpu::meteo_par_le_processeur() {
        return;
    }
    let Some(vfx) = vfx_assets else { return; };
    let Some(weather) = weather else { return; };
    let Some(settings) = weather_settings else { return; };
    if !settings.particles_enabled {
        return;
    }

    let (weather_type, grade) = if settings.manual_override {
        (settings.manual_type, settings.manual_grade)
    } else {
        (weather.weather_type, weather.current_grade)
    };

    if weather_type == crate::sky::WEATHER_TYPE_FINE || grade <= 0.02 {
        return;
    }

    let Some(cam_tf) = camera_q.iter().next() else { return; };
    let cam_pos = cam_tf.translation;

    struct FastRng(u64);
    impl FastRng {
        fn next_u32(&mut self) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 & 0xFFFF_FFFF) as u32
        }
        fn gen_range(&mut self, min: f32, max: f32) -> f32 {
            min + (max - min) * ((self.next_u32() as f32) / (u32::MAX as f32))
        }
    }
    let mut rng = FastRng((time.elapsed_secs_wrapped() * 1000.0) as u64 ^ 0xDEADBEEF);

    let count = match weather_type {
        crate::sky::WEATHER_TYPE_RAIN => (grade * 22.0) as usize,
        crate::sky::WEATHER_TYPE_SNOW => (grade * 12.0) as usize,
        crate::sky::WEATHER_TYPE_STORM => (grade * 35.0) as usize,
        _ => 0,
    };

    for _ in 0..count {
        let radius = 22.0;
        let angle = rng.gen_range(0.0, std::f32::consts::TAU);
        let dist = rng.gen_range(0.0, radius);
        let offset_x = angle.cos() * dist;
        let offset_z = angle.sin() * dist;

        let spawn_pos = cam_pos + Vec3::new(offset_x, rng.gen_range(6.0, 16.0), offset_z);

        let (vel, max_lt, s_start, s_end, grav, turb, mat_handle) = match weather_type {
            crate::sky::WEATHER_TYPE_RAIN => (
                Vec3::new(rng.gen_range(-1.0, 1.0), rng.gen_range(-22.0, -18.0), rng.gen_range(-1.0, 1.0)),
                rng.gen_range(0.6, 0.9),
                0.08,
                0.06,
                Vec3::new(0.0, -15.0, 0.0),
                0.5,
                vfx.rain_material.clone(),
            ),
            crate::sky::WEATHER_TYPE_SNOW => (
                Vec3::new(rng.gen_range(-1.5, 1.5), rng.gen_range(-3.5, -2.0), rng.gen_range(-1.5, 1.5)),
                rng.gen_range(2.5, 4.0),
                0.12,
                0.08,
                Vec3::new(0.0, -0.5, 0.0),
                2.2,
                vfx.snow_material.clone(),
            ),
            crate::sky::WEATHER_TYPE_STORM => (
                Vec3::new(rng.gen_range(-15.0, -10.0), rng.gen_range(-32.0, -26.0), rng.gen_range(-8.0, -4.0)),
                rng.gen_range(0.4, 0.7),
                0.10,
                0.07,
                Vec3::new(-10.0, -20.0, -5.0),
                1.8,
                vfx.storm_material.clone(),
            ),
            _ => continue,
        };

        commands.spawn((
            Mesh3d(vfx.sphere_mesh.clone()),
            MeshMaterial3d(mat_handle),
            Transform::from_translation(spawn_pos).with_scale(Vec3::splat(s_start)),
            ParticleInstance {
                velocity: vel,
                lifetime: 0.0,
                max_lifetime: max_lt,
                color_start: LinearRgba::WHITE,
                color_end: LinearRgba::WHITE,
                size_start: s_start,
                size_end: s_end,
                gravity: grav,
                turbulence: turb,
                phase_offset: rng.gen_range(0.0, 10.0),
            },
        ));
    }
}
