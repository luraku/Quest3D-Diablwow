//! TSK-945 -- lumieres ponctuelles du decor d'apres les donnees des modeles : `MOLT` des WMO
//! (lampes des maisons, braseros des donjons) et pistes de lumiere des M2.
//!
//! Chaque source est une entite enfant du modele place (`SourceDeLumiere`, sans `PointLight`) ;
//! un pool de `PointLight` (`QUEST3D_LUMIERES_DECOR`, 16 par defaut) suit les sources les plus
//! proches de la camera, comme le pool des flammes de `light_fx` (une lumiere par source
//! tombait a 8 FPS en ville, TSK-767). Les lanternes reconnues par leur nom gardent leur flamme
//! (`light_fx`) et ne recoivent pas de source en double.

use bevy::prelude::*;
use quest3d_formats::m2::M2Light;
use quest3d_formats::wmo::WmoLight;

/// Une source de lumiere du decor : couleur lineaire, intensite (lumens) et portee (m).
#[derive(Component, Clone, Copy)]
pub struct SourceDeLumiere {
    pub couleur: Color,
    pub intensite: f32,
    pub portee: f32,
}

/// Lumiere du pool, deplacee sur la source qui lui est attribuee.
#[derive(Component)]
pub struct LumiereDeDecor;

/// Au-dela (m), une source ne projette plus.
const DISTANCE_MAX: f32 = 90.0;
const PERIODE_TRAMES: u32 = 8;
/// Facteur intensite WoW (0 a ~2) -> lumens Bevy.
const LUMENS_PAR_UNITE: f32 = 12_000.0;

pub fn taille_du_pool() -> usize {
    quest3d_plateforme::env::var("QUEST3D_LUMIERES_DECOR").ok().and_then(|v| v.parse().ok()).unwrap_or(16)
}

/// Les lumieres `MOLT` d'un WMO, enfants de `parent` (le modele place : ses enfants sont en
/// coordonnees locales du modele, Z en haut, comme les groupes).
pub fn attacher_lumieres_wmo(commands: &mut Commands, lights: &[WmoLight], parent: Entity) {
    for l in lights.iter().filter(|l| l.light_type == 0 && l.intensity > 0.0) {
        let [r, g, b] = l.rgb();
        let portee = if l.use_attenuation && l.attenuation_end > 0.5 { l.attenuation_end } else { 10.0 };
        let enfant = commands
            .spawn((
                Transform::from_translation(Vec3::from_array(l.position)),
                Visibility::default(),
                SourceDeLumiere { couleur: Color::linear_rgb(r, g, b), intensite: l.intensity * LUMENS_PAR_UNITE, portee },
            ))
            .id();
        commands.entity(parent).add_child(enfant);
    }
}

/// Les lumieres d'un M2 place (`loaded.lights`), enfants de `parent` ; `echelle` du placement.
pub fn attacher_lumieres_m2(commands: &mut Commands, lights: &[M2Light], parent: Entity, echelle: f32) {
    for l in lights.iter().filter(|l| l.light_type == 1 && l.diffuse_intensity > 0.0) {
        let [r, g, b] = l.diffuse_color;
        let portee = if l.attenuation_end > 0.5 { l.attenuation_end * echelle } else { 8.0 };
        let enfant = commands
            .spawn((
                Transform::from_translation(Vec3::from_array(l.position)),
                Visibility::default(),
                SourceDeLumiere { couleur: Color::linear_rgb(r, g, b), intensite: l.diffuse_intensity * LUMENS_PAR_UNITE, portee },
            ))
            .id();
        commands.entity(parent).add_child(enfant);
    }
}

/// Indices des `max` sources les plus proches parmi celles a portee.
fn sources_a_allumer(distances_carrees: &[f32], max: usize, portee_carree: f32) -> Vec<usize> {
    let mut proches: Vec<usize> = (0..distances_carrees.len()).filter(|&i| distances_carrees[i] <= portee_carree).collect();
    if proches.len() > max {
        proches.select_nth_unstable_by(max, |&a, &b| distances_carrees[a].total_cmp(&distances_carrees[b]));
        proches.truncate(max);
    }
    proches
}

/// Attribue les lumieres du pool aux sources les plus proches de la camera.
pub fn lumieres_de_decor_system(
    mut commands: Commands,
    sources: Query<(&GlobalTransform, &SourceDeLumiere, &InheritedVisibility)>,
    mut pool: Query<(&mut PointLight, &mut Transform, &mut Visibility), With<LumiereDeDecor>>,
    camera_q: Query<&GlobalTransform, (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    mut trame: Local<u32>,
    mut derniere_taille: Local<usize>,
) {
    if pool.is_empty() {
        for _ in 0..taille_du_pool() {
            commands.spawn((
                LumiereDeDecor,
                PointLight { color: Color::WHITE, intensity: 0.0, range: 10.0, shadow_maps_enabled: false, ..default() },
                Transform::default(),
                Visibility::Hidden,
            ));
        }
        return;
    }
    *trame = trame.wrapping_add(1);
    if *trame % PERIODE_TRAMES != 1 {
        return;
    }
    let Ok(camera) = camera_q.single() else { return };
    let cam = camera.translation();
    // Une source d'un groupe WMO masque (interieur hors de la camera) n'eclaire pas.
    let visibles: Vec<(Vec3, SourceDeLumiere)> = sources.iter().filter(|(_, _, v)| v.get()).map(|(gt, s, _)| (gt.translation(), *s)).collect();
    let distances: Vec<f32> = visibles.iter().map(|(p, _)| p.distance_squared(cam)).collect();
    let choisies = sources_a_allumer(&distances, pool.iter().count(), DISTANCE_MAX * DISTANCE_MAX);
    if choisies.len() != *derniere_taille {
        info!("[lumieres-decor] {} sources eclairees sur {} (pool de {})", choisies.len(), visibles.len(), pool.iter().count());
        *derniere_taille = choisies.len();
    }
    let mut slots = choisies.into_iter();
    for (mut light, mut transform, mut vis) in &mut pool {
        match slots.next() {
            Some(i) => {
                let (position, source) = visibles[i];
                transform.translation = position;
                light.color = source.couleur;
                light.intensity = source.intensite;
                light.range = source.portee;
                *vis = Visibility::Inherited;
            }
            None => *vis = Visibility::Hidden,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_sources_les_plus_proches_sont_retenues_dans_la_portee() {
        let d = [100.0, 1.0, 50.0, 10_000.0, 4.0];
        let mut c = sources_a_allumer(&d, 2, 5_000.0);
        c.sort();
        assert_eq!(c, vec![1, 4]);
        assert_eq!(sources_a_allumer(&d, 10, 5_000.0).len(), 4);
    }
}
