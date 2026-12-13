//! TSK-284 -- eclairage volumetrique et rayons solaires (Bevy 0.19) ; TSK-967 -- brouillard en
//! volume : un `FogVolume` suit la camera, sa densite vient de la portee du brouillard de la zone
//! (`Light.dbc`, lu par `sky.rs` dans `DistanceFog`), de la meteo (pluie et neige l'epaississent)
//! et du reglage `quest3dVolumetricDensity` ; coupe de lui-meme sous 60 i/s pendant cinq secondes
//! quand `quest3dVolumetricAuto` est actif.

use bevy::asset::RenderAssetUsages;
use bevy::diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin};
use bevy::light::{FogVolume, VolumetricFog, VolumetricLight};
use bevy::pbr::{DistanceFog, FogFalloff};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

/// Paramètres configurables de l'éclairage volumétrique
#[derive(Resource, Clone, PartialEq)]
pub struct VolumetricSettings {
    pub enabled: bool,
    pub ambient_intensity: f32,
    pub jitter: f32,
    /// TSK-967 : multiplicateur de densite du volume (0 = pas de volume, seuls les rayons).
    pub densite: f32,
    /// TSK-967 : coupe automatiquement sous 60 i/s.
    pub auto: bool,
    /// TSK-967 : coupe par la cadence (reactive par `enabled`).
    pub coupe_par_la_cadence: bool,
    /// TSK-967 (fin) : nuages volumetriques (texture de densite 3D au-dessus du joueur).
    pub nuages: bool,
    /// Couverture nuageuse 0..1 (la meteo l'augmente).
    pub couverture: f32,
    /// TSK-743 : nombre de lumieres de flamme (pool `light_fx`) les plus proches qui eclairent le
    /// brouillard en volume (`VolumetricLight`) ; 0 = aucune (defaut, rendu inchange).
    pub lumieres: u8,
    /// TSK-743 : ces lumieres portent aussi une carte d'ombre (cube, 6 faces) : faisceaux decoupes
    /// par le decor, au prix de six rendus d'ombre par lumiere.
    pub ombres_des_lumieres: bool,
}

impl Default for VolumetricSettings {
    fn default() -> Self {
        Self { enabled: true, ambient_intensity: 0.15, jitter: 0.5, densite: 1.0, auto: true, coupe_par_la_cadence: false, nuages: true, couverture: 0.5, lumieres: 0, ombres_des_lumieres: false }
    }
}

/// Texture de densite 3D des nuages, creee une fois.
#[derive(Resource, Default)]
pub struct TextureDeNuages(pub Option<Handle<Image>>);

#[derive(Component)]
pub struct VolumeDeNuages;

/// Dimensions de la texture de densite (x, y, z).
pub const TAILLE_DES_NUAGES: UVec3 = UVec3::new(48, 12, 48);

fn hachage(x: i32, y: i32, z: i32, graine: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (y as u32).wrapping_mul(0xd816_3841) ^ (z as u32).wrapping_mul(0xcb1a_b31f) ^ graine.wrapping_mul(0x9e37_79b9);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    (h & 0xFFFF) as f32 / 65535.0
}

/// Bruit de valeur trilineaire periodique sur une grille de `periode` cellules.
fn bruit(p: Vec3, periode: IVec3, graine: u32) -> f32 {
    let base = p.floor();
    let f = p - base;
    let lisse = f * f * (Vec3::splat(3.0) - 2.0 * f);
    let coin = |dx: i32, dy: i32, dz: i32| {
        let c = base.as_ivec3() + IVec3::new(dx, dy, dz);
        hachage(c.x.rem_euclid(periode.x), c.y.rem_euclid(periode.y), c.z.rem_euclid(periode.z), graine)
    };
    let x0 = coin(0, 0, 0) + (coin(1, 0, 0) - coin(0, 0, 0)) * lisse.x;
    let x1 = coin(0, 1, 0) + (coin(1, 1, 0) - coin(0, 1, 0)) * lisse.x;
    let x2 = coin(0, 0, 1) + (coin(1, 0, 1) - coin(0, 0, 1)) * lisse.x;
    let x3 = coin(0, 1, 1) + (coin(1, 1, 1) - coin(0, 1, 1)) * lisse.x;
    let y0 = x0 + (x1 - x0) * lisse.y;
    let y1 = x2 + (x3 - x2) * lisse.y;
    y0 + (y1 - y0) * lisse.z
}

/// Densite des nuages (R8, un octet par voxel) : bruit fractal periodique (la texture se repete
/// sans couture), bords haut et bas vides, seuil pour des nuages separes.
pub fn texture_de_densite(taille: UVec3, graine: u32) -> Vec<u8> {
    let mut sortie = Vec::with_capacity((taille.x * taille.y * taille.z) as usize);
    for z in 0..taille.z {
        for y in 0..taille.y {
            for x in 0..taille.x {
                let p = Vec3::new(x as f32 / taille.x as f32, y as f32 / taille.y as f32, z as f32 / taille.z as f32);
                let mut d = 0.0;
                let mut amplitude = 0.5;
                let mut cellules = IVec3::new(4, 2, 4);
                for octave in 0..4u32 {
                    d += bruit(p * cellules.as_vec3(), cellules, graine + octave) * amplitude;
                    amplitude *= 0.5;
                    cellules *= 2;
                }
                let hauteur = (y as f32 + 0.5) / taille.y as f32;
                // Enveloppe verticale nulle sur les couches du bord (le volume se fond dans le ciel).
                let enveloppe = ((1.0 - ((hauteur - 0.5) * 2.0).abs()) - 0.15).max(0.0) / 0.85;
                let densite = ((d - 0.42) * 3.0).clamp(0.0, 1.0) * enveloppe;
                sortie.push((densite * 255.0) as u8);
            }
        }
    }
    sortie
}

/// Densite globale du volume de nuages d'apres la couverture et la meteo.
pub fn densite_des_nuages(couverture: f32, meteo: f32, reglage: f32) -> f32 {
    (couverture.clamp(0.0, 1.0) * 0.12 + meteo.clamp(0.0, 1.0) * 0.18) * reglage.max(0.0)
}

/// TSK-967 (fin) : un `FogVolume` a texture de densite, 220 yards au-dessus de la camera, qui
/// derive avec le vent ; sa densite suit la couverture et la meteo.
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn nuages_system(
    settings: Res<VolumetricSettings>,
    mut texture: ResMut<TextureDeNuages>,
    mut images: ResMut<Assets<Image>>,
    mut commands: Commands,
    time: Res<Time>,
    camera: Query<&GlobalTransform, With<crate::split_screen::PrimaryCamera>>,
    meteo: Option<Res<crate::sky::WeatherState>>,
    nuages_du_ciel: Option<Res<crate::sky::CloudSettings>>,
    mut volume: Query<(Entity, &mut Transform, &mut FogVolume), With<VolumeDeNuages>>,
) {
    let actif = settings.enabled && settings.nuages && !settings.coupe_par_la_cadence && settings.couverture > 0.0;
    let Ok(cam) = camera.single() else { return };
    if !actif {
        for (e, _, _) in volume.iter() {
            commands.entity(e).despawn();
        }
        return;
    }
    if texture.0.is_none() {
        let donnees = texture_de_densite(TAILLE_DES_NUAGES, 7);
        let mut image = Image::new(
            Extent3d { width: TAILLE_DES_NUAGES.x, height: TAILLE_DES_NUAGES.y, depth_or_array_layers: TAILLE_DES_NUAGES.z },
            TextureDimension::D3,
            donnees,
            TextureFormat::R8Unorm,
            RenderAssetUsages::RENDER_WORLD,
        );
        image.sampler = crate::texture_sampler::tiled_image_sampler();
        texture.0 = Some(images.add(image));
        info!("[volumetrique] texture de nuages {}x{}x{}", TAILLE_DES_NUAGES.x, TAILLE_DES_NUAGES.y, TAILLE_DES_NUAGES.z);
    }
    let intensite_meteo = meteo.as_ref().map(|m| if m.weather_type == crate::sky::WEATHER_TYPE_FINE { 0.0 } else { m.current_grade.clamp(0.0, 1.0) }).unwrap_or(0.0);
    let densite = densite_des_nuages(settings.couverture, intensite_meteo, settings.densite);
    let position = cam.translation();
    // TSK-782 : le volume derive a la vitesse des nuages du dome (vent de la meteo, lisse).
    let vent_de_la_meteo = nuages_du_ciel.as_ref().map_or(1.0, |c| c.vent_de_la_meteo);
    let vent = Vec3::new(0.006, 0.0, 0.0025) * time.delta_secs() * vent_de_la_meteo;
    match volume.iter_mut().next() {
        Some((_, mut t, mut v)) => {
            t.translation = Vec3::new(position.x, position.y + 220.0, position.z);
            v.density_factor = densite;
            v.density_texture_offset += vent;
        }
        None => {
            commands.spawn((
                FogVolume { fog_color: Color::srgb(0.92, 0.94, 0.98), density_factor: densite, density_texture: texture.0.clone(), ..default() },
                Transform::from_translation(Vec3::new(position.x, position.y + 220.0, position.z)).with_scale(Vec3::new(2400.0, 180.0, 2400.0)),
                VolumeDeNuages,
            ));
        }
    }
}

/// Densite du volume d'apres la portee du brouillard de la zone (plus elle est courte, plus l'air
/// est charge) et la meteo (0..1 de pluie ou de neige).
pub fn densite_du_volume(portee_du_brouillard: f32, meteo: f32, reglage: f32) -> f32 {
    let base = (60.0 / portee_du_brouillard.max(60.0)).clamp(0.05, 1.0) * 0.08;
    (base * (1.0 + meteo * 2.5) * reglage).clamp(0.0, 0.5)
}

#[derive(Component)]
pub struct VolumeDeBrouillard;

/// Système de synchronisation des réglages volumétriques sur la caméra et la lumière directionnelle
pub fn update_volumetric_lighting_system(
    settings: Res<VolumetricSettings>,
    mut commands: Commands,
    cam_q: Query<(Entity, Option<&VolumetricFog>), With<Camera3d>>,
    sun_q: Query<(Entity, Option<&VolumetricLight>), With<DirectionalLight>>,
) {
    if !settings.is_changed() {
        return;
    }
    let actif = settings.enabled && !settings.coupe_par_la_cadence;
    for (cam_e, fog_opt) in cam_q.iter() {
        if actif {
            let fog_settings = VolumetricFog {
                ambient_intensity: settings.ambient_intensity,
                jitter: settings.jitter,
                ..default()
            };
            commands.entity(cam_e).insert(fog_settings);
        } else if fog_opt.is_some() {
            commands.entity(cam_e).remove::<VolumetricFog>();
        }
    }

    for (sun_e, light_opt) in sun_q.iter() {
        if actif {
            if light_opt.is_none() {
                commands.entity(sun_e).insert(VolumetricLight);
            }
        } else if light_opt.is_some() {
            commands.entity(sun_e).remove::<VolumetricLight>();
        }
    }
}

/// TSK-967 : le volume de brouillard qui suit la camera (boite de 1 200 x 300 x 1 200 yd),
/// densite et couleur de la zone et de la meteo.
pub fn volume_de_brouillard_system(
    settings: Res<VolumetricSettings>,
    mut commands: Commands,
    camera: Query<(&GlobalTransform, &DistanceFog), With<crate::split_screen::PrimaryCamera>>,
    meteo: Option<Res<crate::sky::WeatherState>>,
    mut volume: Query<(Entity, &mut Transform, &mut FogVolume), With<VolumeDeBrouillard>>,
) {
    let actif = settings.enabled && !settings.coupe_par_la_cadence && settings.densite > 0.0;
    let Ok((cam, fog)) = camera.single() else { return };
    if !actif {
        for (e, _, _) in volume.iter() {
            commands.entity(e).despawn();
        }
        return;
    }
    let portee = match fog.falloff {
        FogFalloff::Linear { end, .. } => end,
        FogFalloff::Exponential { density } | FogFalloff::ExponentialSquared { density } => (1.0 / density.max(1e-4)).min(5000.0),
        _ => 1000.0,
    };
    let intensite_meteo = meteo.as_ref().map(|m| if m.weather_type == crate::sky::WEATHER_TYPE_FINE { 0.0 } else { m.current_grade.clamp(0.0, 1.0) }).unwrap_or(0.0);
    let densite = densite_du_volume(portee, intensite_meteo, settings.densite);
    let position = cam.translation();
    match volume.iter_mut().next() {
        Some((_, mut t, mut v)) => {
            t.translation = Vec3::new(position.x, position.y - 40.0, position.z);
            v.density_factor = densite;
            v.fog_color = fog.color;
        }
        None => {
            commands.spawn((
                FogVolume { fog_color: fog.color, density_factor: densite, ..default() },
                Transform::from_translation(Vec3::new(position.x, position.y - 40.0, position.z)).with_scale(Vec3::new(1200.0, 300.0, 1200.0)),
                VolumeDeBrouillard,
            ));
        }
    }
}

/// TSK-743 : plafond du nombre de lumieres locales volumetriques selon la plateforme. Android : aucune
/// (passe volumetrique et cartes d'ombre cubiques trop cheres pour un telephone, preregleur mobile
/// deja sans volumetrique) ; Web (WebGPU) : 2 ; bureau : 6.
pub const fn plafond_des_lumieres_volumetriques() -> u8 {
    if cfg!(target_os = "android") {
        0
    } else if cfg!(target_arch = "wasm32") {
        2
    } else {
        6
    }
}

/// TSK-743 : au-dela de cette distance de la camera (yards), une flamme n'eclaire plus le volume.
pub const PORTEE_DES_LUMIERES_VOLUMETRIQUES: f32 = 20.0;

/// TSK-743 : avec ombre, la carte ignore ce qui est a moins de cette distance de la flamme : la cage
/// de la lanterne ou le fut de la torche n'occultent pas toute la lumiere.
pub const PROCHE_DES_OMBRES_DE_FLAMME: f32 = 0.6;

/// TSK-743 : nombre de lumieres volumetriques voulues, plafonnees ; 0 si le volumetrique est coupe.
pub fn nombre_de_lumieres_volumetriques(settings: &VolumetricSettings) -> usize {
    if !settings.enabled || settings.coupe_par_la_cadence {
        return 0;
    }
    settings.lumieres.min(plafond_des_lumieres_volumetriques()) as usize
}

/// TSK-743 : les flammes allumees du pool (`light_fx`) les plus proches de la camera, dans la limite
/// du reglage et de la plateforme, recoivent `VolumetricLight` (et une ombre si demande) ; les autres
/// le perdent. Le reste du pool ne change pas (lumiere diffuse sans ombre, TSK-767).
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn lumieres_volumetriques_system(
    settings: Res<VolumetricSettings>,
    mut commands: Commands,
    camera: Query<&GlobalTransform, With<crate::split_screen::PrimaryCamera>>,
    mut pool: Query<(Entity, &GlobalTransform, &Visibility, &mut PointLight, Has<VolumetricLight>), With<crate::light_fx::LumierePool>>,
) {
    let Ok(cam) = camera.single() else { return };
    let max = nombre_de_lumieres_volumetriques(&settings);
    let cam = cam.translation();
    let mut entites = Vec::new();
    let mut distances = Vec::new();
    for (e, gt, vis, _, _) in pool.iter() {
        entites.push(e);
        // Une lumiere eteinte (sans lanterne attribuee) est hors course.
        distances.push(if *vis == Visibility::Hidden { f32::INFINITY } else { gt.translation().distance_squared(cam) });
    }
    let choisies = crate::light_fx::lumieres_a_allumer(&distances, max, PORTEE_DES_LUMIERES_VOLUMETRIQUES * PORTEE_DES_LUMIERES_VOLUMETRIQUES);
    for (i, e) in entites.into_iter().enumerate() {
        let Ok((_, _, _, mut lumiere, volumetrique)) = pool.get_mut(e) else { continue };
        let voulue = choisies.contains(&i);
        let ombre = voulue && settings.ombres_des_lumieres;
        if lumiere.shadow_maps_enabled != ombre {
            lumiere.shadow_maps_enabled = ombre;
            lumiere.shadow_map_near_z = if ombre { PROCHE_DES_OMBRES_DE_FLAMME } else { bevy::light::PointLight::default().shadow_map_near_z };
        }
        if voulue && !volumetrique {
            commands.entity(e).insert(VolumetricLight);
        } else if !voulue && volumetrique {
            commands.entity(e).remove::<VolumetricLight>();
        }
    }
}

/// TSK-967 : sous 60 i/s pendant cinq secondes, le volumetrique se coupe.
/// TSK-1118 : il reste coupe pour la session. Le remettre au-dessus de 75 i/s faisait osciller l'image :
/// coupe, la cadence remonte, il revient, elle retombe, coupe 5 s plus tard -- un « flash » clair/sombre
/// toutes les quelques secondes (signale par l'utilisateur, captures a 5 s d'ecart).
pub fn garde_fou_de_cadence_system(mut settings: ResMut<VolumetricSettings>, diagnostics: Res<DiagnosticsStore>, time: Res<Time<Real>>, mut lent_depuis: Local<Option<f64>>) {
    if !settings.auto || !settings.enabled || settings.coupe_par_la_cadence {
        return;
    }
    let Some(fps) = diagnostics.get(&FrameTimeDiagnosticsPlugin::FPS).and_then(|d| d.smoothed()) else { return };
    let maintenant = time.elapsed_secs_f64();
    if let Some(debut) = decision_de_coupe(fps, maintenant, &mut lent_depuis) {
        settings.coupe_par_la_cadence = true;
        info!("[volumetrique] coupe pour la session : {fps:.0} i/s depuis {:.0} s", maintenant - debut);
    }
}

/// Vrai (debut de la lenteur) si la cadence est sous 60 i/s depuis plus de 5 s.
fn decision_de_coupe(fps: f64, maintenant: f64, lent_depuis: &mut Option<f64>) -> Option<f64> {
    if fps >= 60.0 {
        *lent_depuis = None;
        return None;
    }
    let debut = *lent_depuis.get_or_insert(maintenant);
    (maintenant - debut > 5.0).then_some(debut)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-1118 : une fois coupe, aucun retour automatique (plus d'oscillation) ; 5 s de lenteur continue avant.
    #[test]
    fn tsk1118_la_coupe_attend_cinq_secondes_de_lenteur_continue() {
        let mut lent = None;
        assert_eq!(decision_de_coupe(40.0, 0.0, &mut lent), None);
        assert_eq!(decision_de_coupe(40.0, 4.0, &mut lent), None);
        assert_eq!(decision_de_coupe(80.0, 4.5, &mut lent), None, "une image rapide remet le compteur");
        assert_eq!(decision_de_coupe(40.0, 5.0, &mut lent), None);
        assert_eq!(decision_de_coupe(40.0, 10.5, &mut lent), Some(5.0));
    }

    #[test]
    fn la_texture_de_nuages_a_des_trous_et_des_bords_vides() {
        let taille = UVec3::new(16, 8, 16);
        let d = texture_de_densite(taille, 3);
        assert_eq!(d.len(), 16 * 8 * 16);
        let pleins = d.iter().filter(|v| **v > 0).count();
        assert!(pleins > 0 && pleins < d.len(), "{pleins} voxels pleins");
        assert!(d[..16].iter().all(|v| *v == 0), "couche du bas vide");
        assert_eq!(texture_de_densite(taille, 3), d, "deterministe");
        assert!(densite_des_nuages(1.0, 1.0, 1.0) > densite_des_nuages(0.2, 0.0, 1.0));
        assert_eq!(densite_des_nuages(0.0, 0.0, 1.0), 0.0);
    }

    /// TSK-743 : aucune lumiere volumetrique par defaut ni volumetrique coupe ; plafond de plateforme.
    #[test]
    fn tsk743_nombre_de_lumieres_volumetriques() {
        let mut s = VolumetricSettings::default();
        assert_eq!(nombre_de_lumieres_volumetriques(&s), 0, "defaut : rendu inchange");
        s.lumieres = 4;
        assert_eq!(nombre_de_lumieres_volumetriques(&s), 4.min(plafond_des_lumieres_volumetriques() as usize));
        s.lumieres = 50;
        assert_eq!(nombre_de_lumieres_volumetriques(&s), plafond_des_lumieres_volumetriques() as usize);
        assert!(plafond_des_lumieres_volumetriques() <= 6);
        s.coupe_par_la_cadence = true;
        assert_eq!(nombre_de_lumieres_volumetriques(&s), 0, "coupe par la cadence");
        s.coupe_par_la_cadence = false;
        s.enabled = false;
        assert_eq!(nombre_de_lumieres_volumetriques(&s), 0, "volumetrique coupe (preregleur classique)");
    }

    /// TSK-743 : dans une App sans fenetre, seules les N flammes allumees les plus proches et a portee
    /// deviennent volumetriques (avec ombre si demande), et le perdent quand le reglage revient a 0.
    #[test]
    fn tsk743_seules_les_flammes_proches_sont_volumetriques() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.insert_resource(VolumetricSettings { lumieres: 2, ombres_des_lumieres: true, ..Default::default() });
        app.world_mut().spawn((GlobalTransform::IDENTITY, crate::split_screen::PrimaryCamera));
        let mut lumiere = |x: f32, vis: Visibility| {
            app.world_mut().spawn((crate::light_fx::LumierePool, PointLight::default(), GlobalTransform::from_translation(Vec3::new(x, 0.0, 0.0)), vis)).id()
        };
        let pres = lumiere(3.0, Visibility::Inherited);
        let moyen = lumiere(8.0, Visibility::Inherited);
        let loin = lumiere(12.0, Visibility::Inherited);
        let eteinte = lumiere(1.0, Visibility::Hidden);
        let hors_portee = lumiere(PORTEE_DES_LUMIERES_VOLUMETRIQUES + 5.0, Visibility::Inherited);
        app.add_systems(Update, lumieres_volumetriques_system);
        app.update();
        let etat = |app: &App, e: Entity| (app.world().entity(e).contains::<VolumetricLight>(), app.world().entity(e).get::<PointLight>().unwrap().shadow_maps_enabled);
        assert_eq!(etat(&app, pres), (true, true));
        assert_eq!(etat(&app, moyen), (true, true));
        assert_eq!(etat(&app, loin), (false, false), "au-dela du nombre voulu");
        assert_eq!(etat(&app, eteinte), (false, false), "lumiere sans lanterne");
        assert_eq!(etat(&app, hors_portee), (false, false));
        assert_eq!(app.world().entity(pres).get::<PointLight>().unwrap().shadow_map_near_z, PROCHE_DES_OMBRES_DE_FLAMME);
        app.world_mut().resource_mut::<VolumetricSettings>().lumieres = 0;
        app.update();
        for e in [pres, moyen] {
            assert_eq!(etat(&app, e), (false, false), "reglage a 0 : tout est retire");
        }
    }

    #[test]
    fn densite_selon_zone_et_meteo() {
        let claire = densite_du_volume(1200.0, 0.0, 1.0);
        let brumeuse = densite_du_volume(150.0, 0.0, 1.0);
        let pluie = densite_du_volume(1200.0, 1.0, 1.0);
        assert!(brumeuse > claire && pluie > claire, "{claire} {brumeuse} {pluie}");
        assert_eq!(densite_du_volume(1200.0, 0.0, 0.0), 0.0);
        assert!(densite_du_volume(10.0, 1.0, 5.0) <= 0.5);
    }
}
