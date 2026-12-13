//! TSK-1322 : la meteo sur le GPU. Un emetteur `bevy_hanabi` par effet actif (pluie, pluie battante,
//! orage, neige, tempete de neige, tempete de sable, tornade), au lieu d'une entite par goutte creee a
//! chaque image par le processeur. L'emetteur suit la camera (sauf la tornade, posee devant elle a son
//! apparition) ; son debit suit l'intensite (`EffectSpawner`). Un effet qui s'arrete cesse d'emettre et
//! est retire quand ses dernieres particules sont mortes. Le brouillard et le voile des tempetes passent
//! par le brouillard de distance (`sky::brouillard_de_la_meteo`).
//! `QUEST3D_METEO_PROCESSEUR=1` garde l'ancien chemin processeur (comparaison).

use bevy::prelude::*;
use bevy_hanabi::prelude::{EffectMaterial, EffectSpawner, ParticleEffect};
use quest3d_vfx::meteo::{EffetMeteo, MeteoGpuAssets};

use crate::sky::{effet_de_la_meteo, WeatherSettings, WeatherState};

/// Le chemin processeur est-il demande ?
pub fn meteo_par_le_processeur() -> bool {
    static P: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| quest3d_plateforme::env::var("QUEST3D_METEO_PROCESSEUR").is_ok_and(|v| v == "1"));
    *P
}

/// Emetteur d'un effet de meteo ; `extinction` : temps ecoule depuis l'arret de l'emission.
#[derive(Component, Debug)]
pub struct EmetteurMeteo {
    pub effet: EffetMeteo,
    pub extinction: Option<f32>,
}

/// Intensite en dessous de laquelle rien n'est emis (comme l'ancien chemin).
pub const INTENSITE_MINIMALE: f32 = 0.02;
/// Distance (m) a laquelle la tornade apparait devant la camera.
pub const DISTANCE_DE_LA_TORNADE: f32 = 90.0;

/// L'effet voulu pour l'etat de la meteo, s'il y en a un.
pub fn effet_voulu(meteo: &WeatherState, reglages: &WeatherSettings) -> Option<(EffetMeteo, f32)> {
    if !reglages.particles_enabled || meteo.current_grade <= INTENSITE_MINIMALE {
        return None;
    }
    effet_de_la_meteo(meteo.weather_type).map(|e| (e, meteo.current_grade.clamp(0.0, 1.0)))
}

/// TSK-991 (decision 17) : emetteur de la meteo du joueur 2 (suit sa camera, sur la couche de son ciel) ;
/// ignore par `meteo_gpu_system`, pilote par `ciel_joueur_2`.
#[derive(Component, Debug)]
pub struct MeteoDuJoueur2;

/// Les emetteurs d'un joueur pour l'effet `voulu` : celui qui le joue suit la `camera` et regle son
/// debit, les autres cessent d'emettre et sont retires quand leurs dernieres particules sont mortes.
/// Rend l'emetteur a creer (position, effet) s'il manque.
pub fn piloter_les_emetteurs<'a>(
    commands: &mut Commands,
    dt: f32,
    voulu: Option<(EffetMeteo, f32)>,
    camera: Option<&GlobalTransform>,
    emetteurs: impl Iterator<Item = (Entity, Mut<'a, EmetteurMeteo>, Mut<'a, Transform>, Option<Mut<'a, EffectSpawner>>)>,
) -> Option<(Vec3, EffetMeteo)> {
    let mut deja_la = false;
    for (e, mut emetteur, mut t, spawner) in emetteurs {
        let actif = voulu.is_some_and(|(v, _)| v == emetteur.effet) && emetteur.extinction.is_none();
        if actif {
            deja_la = true;
            let intensite = voulu.map_or(0.0, |(_, i)| i);
            if let Some(mut s) = spawner {
                // TSK-700 : `particleDensity` du client.
                s.settings.set_count((emetteur.effet.debit_max() * intensite * crate::cvars_moteur::densite_particules()).into());
                s.active = true;
            }
            if emetteur.effet.suit_la_camera() {
                if let Some(c) = camera {
                    t.translation = c.translation();
                }
            }
        } else {
            // Arret : plus d'emission ; retrait quand les dernieres particules ont fini leur vie.
            if let Some(mut s) = spawner {
                s.active = false;
            }
            let ecoule = emetteur.extinction.unwrap_or(0.0) + dt;
            emetteur.extinction = Some(ecoule);
            if ecoule > emetteur.effet.vie_max() + 0.5 {
                commands.entity(e).despawn();
            }
        }
    }
    let (Some((effet, _)), false, Some(c)) = (voulu, deja_la, camera) else { return None };
    let position = if effet.suit_la_camera() {
        c.translation()
    } else {
        let avant = c.forward().as_vec3().with_y(0.0).normalize_or_zero();
        c.translation() + avant * DISTANCE_DE_LA_TORNADE - Vec3::Y * 2.0
    };
    Some((position, effet))
}

/// Les composants d'un emetteur de meteo.
pub fn emetteur(position: Vec3, effet: EffetMeteo, assets: &MeteoGpuAssets, vfx: &crate::particle_vfx::HanabiVfxAssets) -> impl Bundle {
    (
        Transform::from_translation(position),
        ParticleEffect::new(assets.effet(effet)),
        EffectMaterial { images: vec![vfx.round_mask()] },
        EmetteurMeteo { effet, extinction: None },
        Name::new(format!("meteo_{effet:?}")),
    )
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn meteo_gpu_system(
    mut commands: Commands,
    temps: Res<Time>,
    meteo: Option<Res<WeatherState>>,
    reglages: Option<Res<WeatherSettings>>,
    assets: Option<Res<MeteoGpuAssets>>,
    vfx: Option<Res<crate::particle_vfx::HanabiVfxAssets>>,
    camera: Query<&GlobalTransform, With<crate::split_screen::PrimaryCamera>>,
    mut emetteurs: Query<(Entity, &mut EmetteurMeteo, &mut Transform, Option<&mut EffectSpawner>), Without<MeteoDuJoueur2>>,
) {
    if meteo_par_le_processeur() {
        return;
    }
    let (Some(meteo), Some(reglages), Some(assets), Some(vfx)) = (meteo, reglages, assets, vfx) else { return };
    let voulu = effet_voulu(&meteo, &reglages);
    let camera = camera.single().ok();
    if let Some((position, effet)) = piloter_les_emetteurs(&mut commands, temps.delta_secs(), voulu, camera, emetteurs.iter_mut()) {
        commands.spawn(emetteur(position, effet, &assets, &vfx));
    }
}

pub struct MeteoGpuPlugin;

impl Plugin for MeteoGpuPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MeteoGpuAssets>().add_systems(Update, meteo_gpu_system.after(crate::sky::update_day_night_and_weather_system));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sky::*;

    fn etat(t: u32, g: f32) -> WeatherState {
        WeatherState { weather_type: t, current_grade: g, target_grade: g }
    }

    #[test]
    fn chaque_meteo_a_son_effet_gpu() {
        let r = WeatherSettings::default();
        let cas = [
            (WEATHER_TYPE_RAIN, Some(EffetMeteo::Pluie)),
            (WEATHER_TYPE_HEAVY_RAIN, Some(EffetMeteo::PluieBattante)),
            (WEATHER_TYPE_STORM, Some(EffetMeteo::Orage)),
            (WEATHER_TYPE_SNOW, Some(EffetMeteo::Neige)),
            (WEATHER_TYPE_BLIZZARD, Some(EffetMeteo::TempeteDeNeige)),
            (WEATHER_TYPE_SANDSTORM, Some(EffetMeteo::TempeteDeSable)),
            (WEATHER_TYPE_TORNADO, Some(EffetMeteo::Tornade)),
            (WEATHER_TYPE_WHITEOUT, Some(EffetMeteo::TempeteBlanche)),
            (WEATHER_TYPE_FOG, None),
            (WEATHER_TYPE_FINE, None),
        ];
        for (t, attendu) in cas {
            assert_eq!(effet_voulu(&etat(t, 0.8), &r).map(|(e, _)| e), attendu, "type {t}");
        }
        assert!(effet_voulu(&etat(WEATHER_TYPE_RAIN, 0.01), &r).is_none(), "trop faible");
        let coupe = WeatherSettings { particles_enabled: false, ..WeatherSettings::default() };
        assert!(effet_voulu(&etat(WEATHER_TYPE_RAIN, 1.0), &coupe).is_none(), "option meteo coupee");
    }

    #[test]
    fn le_brouillard_et_les_tempetes_ferment_la_vue_sans_cumul() {
        assert_eq!(brouillard_de_la_meteo(WEATHER_TYPE_RAIN, 1.0).0, 1.0);
        let (p, t) = brouillard_de_la_meteo(WEATHER_TYPE_FOG, 1.0);
        assert!((p - 0.18).abs() < 1e-5 && t.is_some());
        assert!(brouillard_de_la_meteo(WEATHER_TYPE_SANDSTORM, 1.0).0 < 0.3);
        assert_eq!(brouillard_de_la_meteo(WEATHER_TYPE_FOG, 0.0).0, 1.0, "sans intensite : rien");
        // TSK-1341 : tempete blanche : vue fermee a ~30 m (33 yards) quelle que soit la portee de base.
        assert_eq!(brouillard_absolu(WEATHER_TYPE_WHITEOUT, 1.0, 720.0, 1800.0), PORTEE_TEMPETE_BLANCHE);
        let (d, f) = brouillard_absolu(WEATHER_TYPE_WHITEOUT, 0.5, 720.0, 1800.0);
        assert!(d < 720.0 && f < 1800.0 && f > 33.0, "progressive avec l'intensite");
        assert_eq!(brouillard_absolu(WEATHER_TYPE_SNOW, 1.0, 720.0, 1800.0), (720.0, 1800.0), "les autres meteos : inchangees");
    }

    #[test]
    fn un_emetteur_suit_la_camera_change_d_effet_et_s_eteint() {
        let mut app = App::new();
        app.add_plugins((bevy::asset::AssetPlugin::default(), bevy::image::ImagePlugin::default()))
            .init_asset::<bevy_hanabi::EffectAsset>()
            .insert_resource(Time::<()>::default())
            .init_resource::<crate::particle_vfx::HanabiVfxAssets>()
            .init_resource::<MeteoGpuAssets>()
            .insert_resource(WeatherSettings::default())
            .insert_resource(etat(WEATHER_TYPE_RAIN, 1.0))
            .add_systems(Update, meteo_gpu_system);
        let cam = app.world_mut().spawn((crate::split_screen::PrimaryCamera, GlobalTransform::from_translation(Vec3::new(10.0, 5.0, 0.0)))).id();
        app.update();
        app.update();
        let mut q = app.world_mut().query::<(&EmetteurMeteo, &Transform)>();
        let v: Vec<(EffetMeteo, Vec3, bool)> = q.iter(app.world()).map(|(e, t)| (e.effet, t.translation, e.extinction.is_none())).collect();
        assert_eq!(v, vec![(EffetMeteo::Pluie, Vec3::new(10.0, 5.0, 0.0), true)], "une pluie, a la camera");
        // La camera bouge : l'emetteur la suit.
        *app.world_mut().get_mut::<GlobalTransform>(cam).unwrap() = GlobalTransform::from_translation(Vec3::new(50.0, 5.0, 0.0));
        app.update();
        assert_eq!(q.iter(app.world()).next().unwrap().1.translation, Vec3::new(50.0, 5.0, 0.0));
        // La neige remplace la pluie : la pluie s'eteint, la neige apparait.
        app.insert_resource(etat(WEATHER_TYPE_SNOW, 1.0));
        app.update();
        let mut effets: Vec<(EffetMeteo, bool)> = q.iter(app.world()).map(|(e, _)| (e.effet, e.extinction.is_none())).collect();
        effets.sort_by_key(|(e, _)| format!("{e:?}"));
        assert_eq!(effets, vec![(EffetMeteo::Neige, true), (EffetMeteo::Pluie, false)]);
    }
}
