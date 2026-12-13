use bevy::prelude::*;

/// Composant pour les étoiles 3D d'étourdissement en orbite au-dessus de la tête
#[derive(Component, Debug, Clone)]
pub struct StunOrbitingStarsFx {
    pub orbit_angle: f32,
}

/// Composant pour le givre d'enracinement au sol
#[derive(Component, Debug, Clone)]
pub struct RootGroundIceFx;

/// Composant visuel 3D de la monture attachée à l'avatar
#[derive(Component, Debug, Clone)]
pub struct MountVisual3d;

/// Spirale d'arcanes et particules pendant l'incantation de la Pierre de foyer
#[derive(Component, Debug, Clone)]
pub struct HearthstoneAuraFx;

/// Spirale d'eau et de brume scintillante pour les sorts de soin Chaman (Vague de soins)
#[derive(Component, Debug, Clone)]
pub struct ShamanHealSpiralFx {
    pub timer: Timer,
    pub radius: f32,
}

/// Onde torique de pulsation périodique émise par les totems Chaman
#[derive(Component, Debug, Clone)]
pub struct TotemPulseShockwave {
    pub timer: Timer,
    pub max_duration: f32,
    pub max_radius: f32,
}

/// Système animant les ondes de choc des totems
pub fn update_totem_shockwaves_system(
    mut commands: Commands,
    time: Res<Time>,
    mut shock_q: Query<(Entity, &mut Transform, &mut TotemPulseShockwave)>,
) {
    let dt = time.delta_secs();
    for (entity, mut transform, mut shock) in &mut shock_q {
        shock.timer.tick(time.delta());
        let progress = (shock.timer.elapsed_secs() / shock.max_duration).clamp(0.0, 1.0);
        if shock.timer.is_finished() {
            commands.entity(entity).despawn();
        } else {
            let current_r = shock.max_radius * progress;
            transform.scale = Vec3::new(current_r, 1.0, current_r);
            transform.rotate_y(dt * 2.0);
        }
    }
}
