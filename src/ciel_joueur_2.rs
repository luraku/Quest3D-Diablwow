//! TSK-991 (decision 17 du 2026-12-03) : ciel, lumiere du jour, brouillard et meteo propres a chaque
//! joueur.
//!
//! A un joueur, rien de ce module n'existe (ajoute seulement si l'ecran partage est demande au
//! lancement) ni n'agit (ecran partage inactif ou sans camera 2) : le ciel reste celui de `sky.rs`,
//! sur la couche 0.
//!
//! En ecran partage :
//! - **Joueur 1** : `sky.rs`, `orage.rs` et `meteo_gpu.rs` continuent de calculer son ciel (zone de sa
//!   camera, `SMSG_WEATHER` de sa session). Son dome, son soleil, sa lumiere directionnelle et ses
//!   emetteurs de meteo passent sur `COUCHE_CIEL_1`, que seule la camera 1 voit
//!   ([`ciel_du_joueur_1_system`]) ; ils reviennent a leurs couches d'avant a la sortie.
//! - **Joueur 2** ([`ciel_du_joueur_2_system`]) : sa propre ambiance (`Light.dbc` de sa carte, a la
//!   position de sa camera, meme heure serveur), sa meteo (`SMSG_WEATHER` de sa session, rangee dans
//!   `DonneesJoueur2::meteo`), ses nuages (couverture, vent), son orage (eclairs et tonnerre, calendrier
//!   propre), avec les memes fonctions que le joueur 1 (`sky::couleurs_du_ciel`, `brouillard_du_ciel`,
//!   `orage::Orage`...). Ils vont a un dome (materiau propre), un soleil et une lumiere directionnelle
//!   sur `COUCHE_CIEL_2`, a l'ambiante de la camera 2 (`AmbientLight`, qui surcharge
//!   `GlobalAmbientLight`) et a son brouillard (`DistanceFog`, recopie de la camera 1 puis recalcule).
//!   Ses emetteurs de meteo suivent sa camera sur sa couche ([`meteo_du_joueur_2_system`]).
//! - **Terrain et eau** (shaders maison, lumiere dans le materiau et non par vue) : ceux de la carte 2
//!   prennent la lumiere du joueur 2 ([`lumiere_de_la_carte_2_system`], exclus de
//!   `sky::appliquer_la_lumiere_du_monde_system`) ; sur une meme carte, le terrain et l'eau sont communs
//!   et gardent la lumiere du joueur 1 (limite documentee).
//!
//! Volume de nuages et brouillard en volume (TSK-967) : ceux du joueur 1 seulement. Le preregleur de
//! l'ecran partage les coupe (`quest3dVolumetric`, `quest3dVolumetricClouds` a 0, reimposes) ; un second
//! volume doublerait la marche de rayons pour une vue deja divisee par deux.

use bevy::camera::visibility::RenderLayers;
use bevy::ecs::system::SystemParam;
use bevy::light::{AmbientLight, NotShadowCaster};
use bevy::pbr::{DistanceFog, FogFalloff};
use bevy::prelude::*;
use bevy_hanabi::prelude::EffectSpawner;
use quest3d_multi::ciel::{camera_1_voit_son_ciel, carte_du_ciel_2, couches_de_la_camera_1, couches_du_ciel, COUCHE_CIEL_1};

use crate::ecran_partage::{CameraJoueur2, DonneesJoueur2, EcranPartage};
use crate::meteo_gpu::{EmetteurMeteo, MeteoDuJoueur2};
use crate::orage::{appliquer_le_flash, ciel_eclaire, eclairer_le_ciel, Eclairage, Orage, SON_DU_TONNERRE};
use crate::sky::{
    assombrissement_de_la_meteo, avancer_la_meteo, brouillard_du_ciel, couleur_ambiante, couleurs_du_ciel, direction_du_soleil, ecrire_le_ciel, lisser_le_vent, lumiere_du_terrain,
    nuages_de_la_meteo, portee_du_brouillard, rotation_du_soleil, AmbianceCourante, AmbianceDbc, CloudSettings, GameTimeState, LumiereDuMonde, SkyDome, SkyMaterial, Sun, WeatherSettings,
    SUN_DISTANCE,
};

/// Un element du ciel du joueur 1 (dome, soleil, lumiere directionnelle, emetteur de meteo) pose sur
/// `COUCHE_CIEL_1` ; ses couches d'avant, rendues a la sortie de l'ecran partage.
#[derive(Component, Debug)]
pub struct CielDuJoueur1(pub Option<RenderLayers>);

/// La camera 1 a recu la couche de son ciel (retiree a la sortie).
#[derive(Component, Debug)]
pub struct CameraAvecSonCiel;

/// Un element du ciel du joueur 2.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub enum CielDuJoueur2 {
    Dome,
    Soleil,
    Lumiere,
}

/// L'etat du ciel du joueur 2 (sa meteo recue est dans `DonneesJoueur2::meteo`).
#[derive(Resource)]
pub struct EtatDuCielDuJoueur2 {
    /// Ambiance de sa zone (`Light.dbc`), recalculee chaque seconde ; `None` : quatre phases codees.
    pub ambiance: Option<quest3d_formats::light::Ambiance>,
    /// Carte dont l'ambiance est lue.
    pub carte: u32,
    prochain_calcul: f32,
    /// Multiplicateur de vent de sa meteo (lisse) et decalage des nuages de son dome.
    pub vent: f32,
    pub decalage_du_vent: f32,
    /// Son orage : calendrier propre (une autre graine que celui du joueur 1).
    pub orage: Orage,
    /// Flash de l'image (0 hors eclair).
    pub flash: f32,
    /// Lumiere du terrain et de l'eau de sa carte.
    pub lumiere: LumiereDuMonde,
    /// Le materiau de son dome (copie de celui du joueur 1 a la creation).
    pub materiau: Option<Handle<SkyMaterial>>,
}

impl Default for EtatDuCielDuJoueur2 {
    fn default() -> Self {
        Self {
            ambiance: None,
            carte: 0,
            prochain_calcul: 0.0,
            vent: 1.0,
            decalage_du_vent: 0.0,
            orage: Orage::new(0x2E78_0C15),
            flash: 0.0,
            lumiere: LumiereDuMonde::default(),
            materiau: None,
        }
    }
}

/// Les materiaux de terrain et d'eau de la carte 2 (lumiere du joueur 2) : `appliquer_la_lumiere_du_monde_system`
/// ne les touche pas. Absente a un joueur.
#[derive(Resource, Default)]
pub struct MateriauxDeLaCarte2 {
    pub terrains: std::collections::HashSet<AssetId<quest3d_monde::TerrainMaterial>>,
    pub eaux: std::collections::HashSet<AssetId<crate::water::WaterMaterial>>,
    derniere: Option<LumiereDuMonde>,
}

/// L'ecran partage montre-t-il deux vues (un ciel par joueur) ?
fn deux_ciels(ecran: Option<&EcranPartage>, cameras_2: usize) -> bool {
    ecran.is_some_and(|e| e.actif) && cameras_2 > 0
}

/// Une lumiere directionnelle du monde (couche 0), pas celle d'un portrait ou d'un apercu.
fn du_monde(couches: Option<&RenderLayers>) -> bool {
    couches.is_none_or(|l| l.intersects(&RenderLayers::layer(0)))
}

/// Le ciel du joueur 1 sur sa couche pendant l'ecran partage (dome, soleil, lumieres du monde,
/// emetteurs de meteo, et la couche sur la camera 1) ; rendu tel quel a la sortie.
#[allow(clippy::type_complexity)] // systeme Bevy (filtres de requetes)
pub fn ciel_du_joueur_1_system(
    mut commands: Commands,
    ecran: Option<Res<EcranPartage>>,
    cameras_2: Query<(), (With<CameraJoueur2>, With<Camera3d>)>,
    camera_1: Query<(Entity, Option<&RenderLayers>, Has<CameraAvecSonCiel>), (With<crate::split_screen::PrimaryCamera>, With<Camera3d>, Without<CameraJoueur2>)>,
    elements: Query<
        (Entity, Option<&RenderLayers>, Has<DirectionalLight>),
        (Or<(With<SkyDome>, With<Sun>, With<DirectionalLight>, With<EmetteurMeteo>)>, Without<CielDuJoueur1>, Without<CielDuJoueur2>, Without<MeteoDuJoueur2>, Without<Camera>),
    >,
    deplaces: Query<(Entity, &CielDuJoueur1)>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:ciel_du_joueur_1");
    if deux_ciels(ecran.as_deref(), cameras_2.iter().len()) {
        for (e, couches, avec) in &camera_1 {
            if !camera_1_voit_son_ciel(couches) {
                commands.entity(e).try_insert((couches_de_la_camera_1(couches), CameraAvecSonCiel));
            } else if !avec {
                commands.entity(e).try_insert(CameraAvecSonCiel);
            }
        }
        for (e, couches, lumiere) in &elements {
            if lumiere && !du_monde(couches) {
                continue;
            }
            commands.entity(e).try_insert((couches_du_ciel(0), CielDuJoueur1(couches.cloned())));
        }
        return;
    }
    for (e, CielDuJoueur1(avant)) in &deplaces {
        let mut cmd = commands.entity(e);
        cmd.try_remove::<CielDuJoueur1>();
        match avant {
            Some(l) => cmd.try_insert(l.clone()),
            None => cmd.try_remove::<RenderLayers>(),
        };
    }
    for (e, couches, avec) in &camera_1 {
        if avec {
            let mut cmd = commands.entity(e);
            cmd.try_remove::<CameraAvecSonCiel>();
            if let Some(l) = couches {
                cmd.try_insert(l.clone().without(COUCHE_CIEL_1));
            }
        }
    }
}

/// Ce que lit le ciel du joueur 2 (heure, reglages, tables de lumiere, cartes, eau, distance de vue).
#[derive(SystemParam)]
pub struct SourcesDuCiel2<'w> {
    game_time: Res<'w, GameTimeState>,
    reglages_meteo: Option<Res<'w, WeatherSettings>>,
    nuages: Option<Res<'w, CloudSettings>>,
    dbc: Option<Res<'w, AmbianceDbc>>,
    courante: Option<Res<'w, AmbianceCourante>>,
    carte_2: Option<Res<'w, crate::carte_2::CarteDuJoueur2>>,
    origine_1: Option<Res<'w, crate::tiles::WorldOrigin>>,
    eau: Option<Res<'w, crate::water::WaterVolumes>>,
    distance_de_vue: Option<Res<'w, crate::tiles::ViewDistance>>,
    ambiante_globale: Option<Res<'w, GlobalAmbientLight>>,
}

/// Les modeles du ciel du joueur 1 (maillages, materiaux, lumiere) copies pour le joueur 2.
#[derive(SystemParam)]
#[allow(clippy::type_complexity)] // filtres de requetes
pub struct ModelesDuCiel1<'w, 's> {
    dome_1: Query<'w, 's, (&'static Mesh3d, &'static MeshMaterial3d<SkyMaterial>), (With<SkyDome>, Without<CielDuJoueur2>)>,
    soleil_1: Query<'w, 's, (&'static Mesh3d, &'static MeshMaterial3d<StandardMaterial>), (With<Sun>, Without<CielDuJoueur2>)>,
    lumiere_1: Query<'w, 's, (&'static DirectionalLight, Option<&'static RenderLayers>), (Without<CielDuJoueur2>, Without<Camera>)>,
}

/// Le ciel du joueur 2 : ambiance de sa zone, sa meteo, ses nuages, son orage ; dome, soleil et lumiere
/// sur sa couche, ambiante et brouillard de sa camera. Tourne apres le ciel du joueur 1 (`sky.rs`,
/// `orage.rs`) et la recopie des reglages de la camera 1 (brouillard).
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // systeme Bevy, un parametre par ressource ou requete
pub fn ciel_du_joueur_2_system(
    mut commands: Commands,
    time: Res<Time>,
    ecran: Option<Res<EcranPartage>>,
    sources: SourcesDuCiel2,
    mut etat: ResMut<EtatDuCielDuJoueur2>,
    mut donnees: ResMut<DonneesJoueur2>,
    mut ciels: ResMut<Assets<SkyMaterial>>,
    mut sons: MessageWriter<crate::sound_system::SoundEvent>,
    mut camera_2: Query<(Entity, &Transform, Option<&mut DistanceFog>, Option<&mut AmbientLight>), (With<CameraJoueur2>, With<Camera3d>)>,
    modeles: ModelesDuCiel1,
    mut elements: Query<(Entity, &CielDuJoueur2, &mut Transform, Option<&mut DirectionalLight>), Without<CameraJoueur2>>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:ciel_du_joueur_2");
    let SourcesDuCiel2 { game_time, reglages_meteo, nuages, dbc, courante, carte_2, origine_1, eau, distance_de_vue, ambiante_globale } = sources;
    let ModelesDuCiel1 { dome_1, soleil_1, lumiere_1 } = modeles;
    if !deux_ciels(ecran.as_deref(), camera_2.iter().len()) {
        for (e, ..) in &elements {
            commands.entity(e).try_despawn();
        }
        etat.materiau = None;
        return;
    }
    let Some((entite_2, transform_2, brouillard, ambiante)) = camera_2.iter_mut().next() else { return };
    let ici = transform_2.translation;
    let dt = time.delta_secs();

    // Ambiance de sa zone, une fois par seconde.
    let maintenant = time.elapsed_secs();
    if maintenant >= etat.prochain_calcul {
        etat.prochain_calcul = maintenant + 1.0;
        let carte_1 = courante.as_ref().map_or(0, |c| c.carte);
        let separee = carte_2.as_ref().and_then(|c| c.carte());
        etat.carte = carte_du_ciel_2(separee, carte_1);
        let origine = crate::carte_2::origine_du_joueur_2(carte_2.as_deref(), origine_1.as_deref());
        let tables = dbc.as_ref().and_then(|d| d.tables.clone()).filter(|_| crate::sky::ambiance_dbc_activee());
        etat.ambiance = match (tables, origine) {
            (Some(t), Some((ox, oy))) => {
                let (wx, wy) = crate::coords::to_world(ici.x, ici.z, ox, oy);
                // Sous l'eau : seulement sur la carte du joueur 1 (les volumes d'eau de la carte 2 sont ranges a part).
                let sous_l_eau = separee.is_none() && eau.as_ref().and_then(|v| v.get_water_at(ici)).is_some_and(|h| h.water_y > ici.y + 0.2);
                let instant = (game_time.time_of_day_secs / 30.0) as u32;
                crate::sky::ambiance_a(&t, None, etat.carte, [wx, wy, ici.y], instant, if sous_l_eau { 1 } else { 0 })
            }
            _ => None,
        };
    }

    // Sa meteo (forcee par le reglage de test comme celle du joueur 1), ses nuages.
    let meteo = &mut donnees.meteo;
    if let Some(r) = reglages_meteo.as_ref().filter(|r| r.manual_override) {
        meteo.weather_type = r.manual_type;
        meteo.target_grade = r.manual_grade;
    }
    let (densite, vitesse, actifs) = nuages.as_ref().map_or((0.65, 1.0, false), |n| (n.density, n.wind_speed, n.enabled));
    let n = nuages_de_la_meteo(meteo.weather_type, meteo.current_grade, densite);
    etat.vent = lisser_le_vent(etat.vent, n.vent, dt);
    if actifs {
        etat.decalage_du_vent += dt * vitesse * etat.vent * 0.015;
    }
    let (couverture, sombre) = if nuages.is_some() { (n.couverture, n.sombre) } else { (0.65, 0.0) };
    avancer_la_meteo(meteo, dt);
    let (type_meteo, intensite) = (meteo.weather_type, meteo.current_grade);

    // Couleurs de son ciel.
    let c = couleurs_du_ciel(game_time.time_of_day_secs / 3600.0, etat.ambiance.as_ref());
    let sombre_meteo = assombrissement_de_la_meteo(type_meteo, intensite);
    let sun_vec = direction_du_soleil(game_time.time_of_day_secs);

    // Son orage.
    let orage = etat.orage.avancer(dt, type_meteo == crate::sky::WEATHER_TYPE_STORM, intensite.clamp(0.0, 1.0), crate::accessibilite::clignotement_reduit());
    if let Some(volume) = orage.tonnerre {
        sons.write(crate::sound_system::SoundEvent::EntreeAttenuee { id: SON_DU_TONNERRE, volume });
    }
    etat.flash = orage.flash;

    // Lumiere du terrain et de l'eau de sa carte (`lumiere_de_la_carte_2_system`).
    let mut lumiere = lumiere_du_terrain(&c, sombre_meteo);
    if orage.flash > 0.0 {
        lumiere.couleur = ciel_eclaire(lumiere.couleur, orage.flash, 0.9);
        lumiere.ambiance += 0.2 * orage.flash;
    }
    etat.lumiere = lumiere;

    // Ambiante et brouillard de sa camera.
    let base = Eclairage { illuminance: c.illuminance * sombre_meteo, couleur: { let l = c.light_col.to_linear(); [l.red, l.green, l.blue] }, ambiance: c.amb_brightness * sombre_meteo };
    let eclaire = appliquer_le_flash(base, orage.flash);
    let couleur_globale = ambiante_globale.as_ref().map_or(Color::WHITE, |g| g.color);
    let teinte = couleur_ambiante(etat.ambiance.as_ref(), couleur_globale);
    match ambiante {
        Some(mut a) => {
            a.brightness = eclaire.ambiance;
            a.color = teinte;
        }
        None => {
            commands.entity(entite_2).try_insert(AmbientLight { color: teinte, brightness: eclaire.ambiance, ..default() });
        }
    }
    if let Some(mut fog) = brouillard {
        let (debut, fin, couleur) = brouillard_du_ciel(&c, etat.ambiance.as_ref(), portee_du_brouillard(distance_de_vue.as_deref()), type_meteo, intensite, sombre_meteo);
        fog.falloff = FogFalloff::Linear { start: debut, end: fin };
        fog.color = couleur;
    }

    // Son dome (materiau propre), son soleil, sa lumiere.
    if let Some(h) = etat.materiau.as_ref() {
        if let Some(mut m) = ciels.get_mut(h) {
            ecrire_le_ciel(&mut m, &c, sombre_meteo, sun_vec, couverture, etat.decalage_du_vent, sombre);
            if orage.flash > 0.0 || orage.trait_visible > 0.0 {
                eclairer_le_ciel(&mut m, &orage);
            } else {
                m.eclair = Vec4::ZERO;
            }
        }
    }
    let mut presents = [false; 3];
    for (_, genre, mut t, lumiere) in &mut elements {
        match genre {
            // TSK-991 (2026-12-04) : ecrit seulement si la valeur change (pas de `Changed<Transform>` a
            // chaque image sans mouvement).
            CielDuJoueur2::Dome => {
                presents[0] = true;
                if t.translation != ici {
                    t.translation = ici;
                }
            }
            CielDuJoueur2::Soleil => {
                presents[1] = true;
                let voulu = ici + sun_vec * SUN_DISTANCE;
                if t.translation != voulu {
                    t.translation = voulu;
                }
            }
            CielDuJoueur2::Lumiere => {
                presents[2] = true;
                let voulu = rotation_du_soleil(sun_vec);
                if t.rotation != voulu {
                    t.rotation = voulu;
                }
                if let Some(mut l) = lumiere {
                    l.illuminance = eclaire.illuminance;
                    l.color = Color::linear_rgb(eclaire.couleur[0], eclaire.couleur[1], eclaire.couleur[2]);
                }
            }
        }
    }
    if !presents[0] {
        if let Some((mesh, materiau)) = dome_1.iter().next() {
            let copie = ciels.get(&materiau.0).cloned();
            if let Some(copie) = copie {
                let h = ciels.add(copie);
                etat.materiau = Some(h.clone());
                commands.spawn((mesh.clone(), MeshMaterial3d(h), Transform::from_translation(ici), NotShadowCaster, couches_du_ciel(1), CielDuJoueur2::Dome, Name::new("ciel du joueur 2")));
            }
        }
    }
    if !presents[1] {
        if let Some((mesh, materiau)) = soleil_1.iter().next() {
            commands.spawn((
                mesh.clone(),
                materiau.clone(),
                Transform::from_translation(ici + sun_vec * SUN_DISTANCE),
                NotShadowCaster,
                couches_du_ciel(1),
                CielDuJoueur2::Soleil,
                Name::new("soleil du joueur 2"),
            ));
        }
    }
    if !presents[2] {
        let modele = lumiere_1.iter().find(|(_, couches)| du_monde(*couches) || couches.is_some_and(|l| l.intersects(&couches_du_ciel(0)))).map(|(l, _)| *l);
        if let Some(modele) = modele {
            commands.spawn((
                DirectionalLight {
                    illuminance: eclaire.illuminance,
                    color: Color::linear_rgb(eclaire.couleur[0], eclaire.couleur[1], eclaire.couleur[2]),
                    // Aucun maillage sur sa couche : pas de carte d'ombre (l'ecran partage coupe les ombres).
                    shadow_maps_enabled: false,
                    ..modele
                },
                Transform::from_rotation(rotation_du_soleil(sun_vec)),
                couches_du_ciel(1),
                CielDuJoueur2::Lumiere,
                Name::new("lumiere du joueur 2"),
            ));
        }
    }
}

/// Les emetteurs de meteo du joueur 2 : son effet, autour de sa camera, sur la couche de son ciel.
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // systeme Bevy
pub fn meteo_du_joueur_2_system(
    mut commands: Commands,
    temps: Res<Time>,
    ecran: Option<Res<EcranPartage>>,
    donnees: Res<DonneesJoueur2>,
    reglages: Option<Res<WeatherSettings>>,
    assets: Option<Res<quest3d_vfx::meteo::MeteoGpuAssets>>,
    vfx: Option<Res<crate::particle_vfx::HanabiVfxAssets>>,
    camera: Query<&GlobalTransform, (With<CameraJoueur2>, With<Camera3d>)>,
    mut emetteurs: Query<(Entity, &mut EmetteurMeteo, &mut Transform, Option<&mut EffectSpawner>), With<MeteoDuJoueur2>>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:meteo_du_joueur_2");
    if crate::meteo_gpu::meteo_par_le_processeur() {
        return;
    }
    let camera = camera.iter().next();
    let actif = deux_ciels(ecran.as_deref(), camera.iter().len());
    let voulu = match (actif, reglages.as_ref()) {
        (true, Some(r)) => crate::meteo_gpu::effet_voulu(&donnees.meteo, r),
        _ => None,
    };
    let (Some(assets), Some(vfx)) = (assets, vfx) else { return };
    if let Some((position, effet)) = crate::meteo_gpu::piloter_les_emetteurs(&mut commands, temps.delta_secs(), voulu, camera, emetteurs.iter_mut()) {
        commands.spawn((crate::meteo_gpu::emetteur(position, effet, &assets, &vfx), MeteoDuJoueur2, couches_du_ciel(1)));
    }
}

/// La lumiere du joueur 2 sur le terrain et l'eau de sa carte (deux cartes) : materiaux des entites de
/// la couche de la carte 2, a leur arrivee et quand sa lumiere change d'au moins 0,5 % (comme
/// `appliquer_la_lumiere_du_monde_system` pour le joueur 1, qui les laisse de cote).
#[allow(clippy::type_complexity)] // systeme Bevy (filtres de requetes)
pub fn lumiere_de_la_carte_2_system(
    etat: Res<EtatDuCielDuJoueur2>,
    carte_2: Option<Res<crate::carte_2::CarteDuJoueur2>>,
    mut materiaux: ResMut<MateriauxDeLaCarte2>,
    mut terrains: ResMut<Assets<quest3d_monde::TerrainMaterial>>,
    mut eaux: ResMut<Assets<crate::water::WaterMaterial>>,
    nouveaux_terrains: Query<(&MeshMaterial3d<quest3d_monde::TerrainMaterial>, &RenderLayers), Or<(Added<MeshMaterial3d<quest3d_monde::TerrainMaterial>>, Changed<RenderLayers>)>>,
    nouvelles_eaux: Query<(&MeshMaterial3d<crate::water::WaterMaterial>, &RenderLayers), Or<(Added<MeshMaterial3d<crate::water::WaterMaterial>>, Changed<RenderLayers>)>>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:lumiere_de_la_carte_2");
    if !carte_2.is_some_and(|c| c.chargee()) {
        if !materiaux.terrains.is_empty() || !materiaux.eaux.is_empty() || materiaux.derniere.is_some() {
            *materiaux = MateriauxDeLaCarte2::default();
        }
        return;
    }
    let de_la_carte_2 = |l: &RenderLayers| l.intersects(&crate::carte_2::couches_de_la_carte_2());
    let lumiere = etat.lumiere;
    let ambiance = Vec4::new(lumiere.ambiance, 0.0, 0.0, 0.0);
    let changee = materiaux.derniere.is_none_or(|d| (d.couleur - lumiere.couleur).abs().max_element() > 0.005 || (d.ambiance - lumiere.ambiance).abs() > 0.0015);
    let mut a_poser_t = Vec::new();
    for (m, l) in &nouveaux_terrains {
        if de_la_carte_2(l) && materiaux.terrains.insert(m.0.id()) {
            a_poser_t.push(m.0.id());
        }
    }
    let mut a_poser_e = Vec::new();
    for (m, l) in &nouvelles_eaux {
        if de_la_carte_2(l) && materiaux.eaux.insert(m.0.id()) {
            a_poser_e.push(m.0.id());
        }
    }
    if changee {
        materiaux.derniere = Some(lumiere);
        a_poser_t = materiaux.terrains.iter().copied().collect();
        a_poser_e = materiaux.eaux.iter().copied().collect();
    }
    for id in a_poser_t {
        if let Some(mut m) = terrains.get_mut(id) {
            m.light_color = lumiere.couleur;
            m.ambiance = ambiance;
        }
    }
    for id in a_poser_e {
        if let Some(mut m) = eaux.get_mut(id) {
            m.light_color = lumiere.couleur;
        }
    }
}

/// Branche le ciel par joueur (appele seulement si l'ecran partage est demande au lancement).
pub fn ajouter(app: &mut App) {
    app.init_resource::<EtatDuCielDuJoueur2>().init_resource::<MateriauxDeLaCarte2>();
    app.add_systems(
        Update,
        (
            ciel_du_joueur_1_system.after(crate::meteo_gpu::meteo_gpu_system),
            ciel_du_joueur_2_system
                .after(crate::sky::update_day_night_and_weather_system)
                .after(crate::orage::eclairs_system)
                .after(crate::sky::follow_camera_sky_system)
                .after(crate::ecran_partage::recopier_le_reglage_system::<DistanceFog>)
                .after(crate::routage_joueur_2::gestionnaire_du_joueur_2_system),
            meteo_du_joueur_2_system.after(ciel_du_joueur_2_system),
            lumiere_de_la_carte_2_system.after(ciel_du_joueur_2_system).after(crate::sky::appliquer_la_lumiere_du_monde_system),
        )
            .run_if(in_state(crate::AppState::InGame)),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_formats::light::{Bande, Lumiere, ParametresDeLumiere, TableDesLumieres};
    use std::time::Duration;

    /// Un jeu de parametres d'une seule couleur (toutes les bandes) et d'une portee de brouillard.
    fn parametres(id: u32, couleur: [f32; 3], portee: f32) -> ParametresDeLumiere {
        ParametresDeLumiere {
            id,
            bandes_int: vec![Bande { points: vec![(0, couleur)] }; quest3d_formats::light::bande_int::NOMBRE],
            bandes_float: vec![Bande { points: vec![(0, portee * 36.0)] }, Bande { points: vec![(0, 0.25)] }, Bande::default(), Bande::default(), Bande::default(), Bande::default()],
            ..Default::default()
        }
    }

    const BLEU: [f32; 3] = [0.1, 0.2, 0.9];
    const ROUGE: [f32; 3] = [0.9, 0.2, 0.1];
    /// Positions de scene des deux cameras (meme carte, deux zones a 1 200 yd l'une de l'autre).
    const ICI_1: Vec3 = Vec3::new(0.0, 30.0, 0.0);
    const ICI_2: Vec3 = Vec3::new(1200.0, 30.0, 0.0);

    /// Carte 0 : lumiere globale bleue ; une lumiere locale rouge (rayon 300 yd) autour de la camera 2.
    fn tables() -> TableDesLumieres {
        let (wx, wy) = crate::coords::to_world(ICI_2.x, ICI_2.z, 0.0, 0.0);
        let lumiere = |id, position: [f32; 3], fin, p| Lumiere { id, carte: 0, position, debut_de_fondu: fin * 0.5, fin_de_fondu: fin, parametres: [p; 8] };
        TableDesLumieres {
            lumieres: vec![lumiere(1, [0.0; 3], 0.0, 10), lumiere(2, [wx, wy, ICI_2.y], 300.0, 20)],
            parametres: [(10, parametres(10, BLEU, 900.0)), (20, parametres(20, ROUGE, 300.0))].into_iter().collect(),
        }
    }

    fn terrain() -> quest3d_monde::TerrainMaterial {
        quest3d_monde::TerrainMaterial {
            light_dir: Vec4::ZERO,
            light_color: Vec4::ZERO,
            ambiance: Vec4::ZERO,
            params: Vec4::ZERO,
            rive: Vec4::ZERO,
            eau: [Vec4::ZERO; 64],
            atlas_texture: Handle::default(),
            alpha_texture: Handle::default(),
            layer_index_texture: Handle::default(),
        }
    }

    fn materiau_du_ciel() -> SkyMaterial {
        SkyMaterial {
            zenith_color: Vec4::ZERO,
            mid_color: Vec4::ZERO,
            horizon_color: Vec4::ZERO,
            nadir_color: Vec4::ZERO,
            sun_direction: Vec4::Y,
            sun_color: Vec4::ONE,
            cloud_color: Vec4::ONE,
            cloud_params: Vec4::ZERO,
            eclair: Vec4::ZERO,
        }
    }

    /// Une `App` sans rendu : ciel du joueur 1 (`sky.rs`, `orage.rs`), camera 1, et si `partage` la camera 2,
    /// la session 2 et le ciel par joueur. `avec_le_module` : `ajouter` appele (lancement en ecran partage).
    fn app(partage: bool, avec_le_module: bool) -> App {
        let mut app = App::new();
        app.add_plugins((bevy::state::app::StatesPlugin, bevy::time::TimePlugin)).insert_state(crate::AppState::InGame);
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(Duration::from_millis(100)));
        app.init_resource::<Assets<SkyMaterial>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<quest3d_monde::TerrainMaterial>>()
            .init_resource::<Assets<crate::water::WaterMaterial>>()
            .add_message::<crate::sound_system::SoundEvent>()
            .add_message::<AssetEvent<quest3d_monde::TerrainMaterial>>()
            .add_message::<AssetEvent<crate::water::WaterMaterial>>();
        app.insert_resource(GameTimeState { time_of_day_secs: 14.0 * 3600.0, time_speed: 0.0, ..default() })
            .init_resource::<crate::sky::WeatherState>()
            .init_resource::<WeatherSettings>()
            .init_resource::<CloudSettings>()
            .insert_resource(crate::sky::SunDirection(Dir3::Y))
            .init_resource::<LumiereDuMonde>()
            .insert_resource(GlobalAmbientLight { color: Color::WHITE, brightness: 110.0, ..default() })
            .init_resource::<AmbianceCourante>()
            .init_resource::<Orage>()
            .insert_resource(crate::tiles::WorldOrigin { x: 0.0, y: 0.0 })
            .insert_resource(EcranPartage { actif: partage })
            .init_resource::<DonneesJoueur2>();
        let mut dbc = AmbianceDbc::default();
        dbc.tables = Some(std::sync::Arc::new(tables()));
        app.insert_resource(dbc);
        let dome = {
            let w = app.world_mut();
            let mesh = w.resource_mut::<Assets<Mesh>>().add(Sphere::new(1.0));
            let materiau = w.resource_mut::<Assets<SkyMaterial>>().add(materiau_du_ciel());
            let soleil = w.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
            w.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(soleil), Transform::default(), Sun { direction: Dir3::Y }));
            w.spawn((DirectionalLight::default(), Transform::default()));
            w.spawn((Camera3d::default(), Camera::default(), crate::split_screen::PrimaryCamera, Transform::from_translation(ICI_1), DistanceFog::default(), crate::split_screen::primary_render_layers()));
            w.spawn((Mesh3d(mesh), MeshMaterial3d(materiau), Transform::default(), SkyDome)).id()
        };
        let _ = dome;
        if partage {
            app.world_mut().spawn((Camera3d::default(), Camera::default(), CameraJoueur2::default(), Transform::from_translation(ICI_2), DistanceFog::default()));
        }
        app.add_systems(
            Update,
            (
                crate::sky::calculer_l_ambiance_dbc_system,
                crate::sky::update_day_night_and_weather_system,
                crate::orage::eclairs_system,
                crate::sky::follow_camera_sky_system,
                crate::sky::appliquer_la_lumiere_du_monde_system,
            )
                .chain(),
        );
        if avec_le_module {
            app.add_systems(Update, crate::carte_2::couches_de_la_camera_2_system);
            ajouter(&mut app);
        }
        app
    }

    fn dome_1(app: &mut App) -> SkyMaterial {
        let h = app.world_mut().query_filtered::<&MeshMaterial3d<SkyMaterial>, With<SkyDome>>().single(app.world()).unwrap().0.clone();
        app.world().resource::<Assets<SkyMaterial>>().get(&h).unwrap().clone()
    }

    fn dome_2(app: &App) -> Option<SkyMaterial> {
        let h = app.world().resource::<EtatDuCielDuJoueur2>().materiau.clone()?;
        app.world().resource::<Assets<SkyMaterial>>().get(&h).cloned()
    }

    fn brouillard<F: bevy::ecs::query::QueryFilter>(app: &mut App) -> DistanceFog {
        app.world_mut().query_filtered::<&DistanceFog, F>().single(app.world()).unwrap().clone()
    }

    fn couches_de<F: bevy::ecs::query::QueryFilter>(app: &mut App) -> Vec<Option<RenderLayers>> {
        app.world_mut().query_filtered::<Option<&RenderLayers>, F>().iter(app.world()).map(|l| l.cloned()).collect()
    }

    fn proche(a: Color, b: [f32; 3]) -> bool {
        let s = a.to_srgba();
        (s.red - b[0]).abs() < 0.02 && (s.green - b[1]).abs() < 0.02 && (s.blue - b[2]).abs() < 0.02
    }

    /// Decision 17 : chaque joueur a le ciel, le brouillard et l'ambiante de sa zone (meme carte, deux
    /// zones) ; chaque camera ne voit que son ciel.
    #[test]
    fn tsk991_17_deux_ciels_selon_la_zone_de_chaque_joueur() {
        let mut app = app(true, true);
        for _ in 0..5 {
            app.update();
        }
        // Brouillard par camera : bleu (zone du joueur 1), rouge (zone du joueur 2), portees distinctes.
        let f1 = brouillard::<(With<crate::split_screen::PrimaryCamera>, Without<CameraJoueur2>)>(&mut app);
        let f2 = brouillard::<With<CameraJoueur2>>(&mut app);
        assert!(proche(f1.color, BLEU), "brouillard 1 {:?}", f1.color);
        assert!(proche(f2.color, ROUGE), "brouillard 2 {:?}", f2.color);
        let (FogFalloff::Linear { end: fin_1, .. }, FogFalloff::Linear { end: fin_2, .. }) = (f1.falloff, f2.falloff) else { panic!("brouillard lineaire attendu") };
        assert!((fin_1 - 900.0).abs() < 1.0 && (fin_2 - 300.0).abs() < 1.0, "portees {fin_1} et {fin_2}");
        // Domes : deux materiaux, les couleurs de chaque zone.
        let (d1, d2) = (dome_1(&mut app), dome_2(&app).expect("dome du joueur 2"));
        assert!((d1.zenith_color.z - BLEU[2]).abs() < 0.01 && (d2.zenith_color.x - ROUGE[0]).abs() < 0.01, "{:?} / {:?}", d1.zenith_color, d2.zenith_color);
        // Ambiante : globale pour la camera 1, surcharge par camera pour la 2 (teinte de sa zone).
        let a2 = app.world_mut().query_filtered::<&AmbientLight, With<CameraJoueur2>>().single(app.world()).unwrap().clone();
        assert!(a2.color.to_srgba().red > a2.color.to_srgba().blue);
        let g = app.world().resource::<GlobalAmbientLight>();
        assert!(g.color.to_srgba().blue > g.color.to_srgba().red);
        // Couches : le ciel du joueur 1 (dome, soleil, lumiere) sur 12, celui du joueur 2 sur 13 ; la camera
        // 1 voit 12 et pas 13, la camera 2 l'inverse.
        let (c1, c2) = (couches_du_ciel(0), couches_du_ciel(1));
        for couches in couches_de::<(Or<(With<SkyDome>, With<Sun>, With<DirectionalLight>)>, Without<CielDuJoueur2>)>(&mut app) {
            assert_eq!(couches, Some(c1.clone()));
        }
        let elements: Vec<(CielDuJoueur2, Option<RenderLayers>)> = app.world_mut().query::<(&CielDuJoueur2, Option<&RenderLayers>)>().iter(app.world()).map(|(g, l)| (*g, l.cloned())).collect();
        assert_eq!(elements.len(), 3, "dome, soleil et lumiere du joueur 2 : {elements:?}");
        assert!(elements.iter().all(|(_, l)| l.as_ref() == Some(&c2)));
        let cam_1 = couches_de::<(With<crate::split_screen::PrimaryCamera>, Without<CameraJoueur2>)>(&mut app)[0].clone().unwrap();
        let cam_2 = couches_de::<With<CameraJoueur2>>(&mut app)[0].clone().unwrap();
        assert!(cam_1.intersects(&c1) && !cam_1.intersects(&c2));
        assert!(cam_2.intersects(&c2) && !cam_2.intersects(&c1));
        assert!(cam_1.intersects(&RenderLayers::layer(0)) && cam_2.intersects(&RenderLayers::layer(0)), "meme carte : le monde commun");
        // Le dome du joueur 2 suit sa camera.
        let t = app.world_mut().query::<(&CielDuJoueur2, &Transform)>().iter(app.world()).find(|(g, _)| **g == CielDuJoueur2::Dome).unwrap().1.translation;
        assert_eq!(t, ICI_2);
        // Sa meteo : la neige recue par sa session ne touche pas le joueur 1.
        let mut d = app.world_mut().resource_mut::<DonneesJoueur2>();
        d.meteo.weather_type = crate::sky::WEATHER_TYPE_SNOW;
        d.meteo.target_grade = 1.0;
        d.meteo.current_grade = 1.0;
        app.update();
        let (d1, d2) = (dome_1(&mut app), dome_2(&app).unwrap());
        assert!(d2.cloud_params.x > d1.cloud_params.x, "nuages du joueur 2 plus couvrants");
        assert!(d2.zenith_color.x < ROUGE[0] - 0.1, "ciel du joueur 2 assombri par sa neige");
        assert!((d1.zenith_color.z - BLEU[2]).abs() < 0.01, "ciel du joueur 1 inchange");
        assert_eq!(app.world().resource::<crate::sky::WeatherState>().weather_type, crate::sky::WEATHER_TYPE_FINE);
    }

    /// Fait tourner jusqu'a `n` images ; rend le plus grand flash vu sur chaque dome et l'ambiante maximale
    /// de chaque vue (globale pour la 1, celle de la camera 2 pour la 2).
    fn orage(app: &mut App, n: usize) -> ([f32; 2], [f32; 2]) {
        let (mut flash, mut ambiante) = ([0.0f32; 2], [0.0f32; 2]);
        for _ in 0..n {
            app.update();
            flash[0] = flash[0].max(dome_1(app).eclair.w);
            flash[1] = flash[1].max(dome_2(app).map_or(0.0, |m| m.eclair.w));
            ambiante[0] = ambiante[0].max(app.world().resource::<GlobalAmbientLight>().brightness);
            let a2 = app.world_mut().query_filtered::<&AmbientLight, With<CameraJoueur2>>().iter(app.world()).next().map_or(0.0, |a| a.brightness);
            ambiante[1] = ambiante[1].max(a2);
        }
        (flash, ambiante)
    }

    /// Decision 17 : un orage du joueur 2 n'eclaire pas la vue 1, et inversement.
    #[test]
    fn tsk991_17_l_orage_d_un_joueur_n_eclaire_pas_l_autre_vue() {
        // Orage du joueur 2 seulement.
        let mut a = app(true, true);
        {
            let mut d = a.world_mut().resource_mut::<DonneesJoueur2>();
            d.meteo = crate::sky::WeatherState { weather_type: crate::sky::WEATHER_TYPE_STORM, current_grade: 1.0, target_grade: 1.0 };
        }
        let (_, sans) = orage(&mut app(true, true), 3);
        let (flash, ambiante) = orage(&mut a, 400);
        assert!(flash[1] > 0.0, "le joueur 2 voit ses eclairs");
        assert!(ambiante[1] > sans[1] + 1.0, "son ambiante est flashee : {} / {}", ambiante[1], sans[1]);
        assert_eq!(flash[0], 0.0, "aucun eclair dans le ciel du joueur 1");
        assert!(ambiante[0] <= sans[0] + 1e-3, "l'ambiante du joueur 1 n'est pas flashee : {} / {}", ambiante[0], sans[0]);
        // Orage du joueur 1 seulement.
        let mut b = app(true, true);
        b.world_mut().insert_resource(crate::sky::WeatherState { weather_type: crate::sky::WEATHER_TYPE_STORM, current_grade: 1.0, target_grade: 1.0 });
        let (flash, ambiante) = orage(&mut b, 400);
        assert!(flash[0] > 0.0, "le joueur 1 voit ses eclairs");
        assert!(ambiante[0] > sans[0] + 1.0, "son ambiante est flashee");
        assert_eq!(flash[1], 0.0, "aucun eclair dans le ciel du joueur 2");
        assert!(ambiante[1] <= sans[1] + 1e-3, "l'ambiante de la camera 2 n'est pas flashee : {} > {}", ambiante[1], sans[1]);
        // La lumiere du joueur 2 n'est pas flashee non plus (sa lumiere est recalculee apres `eclairs_system`).
        let l2 = b.world_mut().query::<(&CielDuJoueur2, &DirectionalLight)>().iter(b.world()).map(|(_, l)| l.illuminance).fold(0.0, f32::max);
        assert!(l2 <= 3200.0 + 1e-3, "lumiere du joueur 2 : {l2}");
    }

    /// A un joueur : strictement identique (module branche mais ecran partage inactif, ou sans module).
    #[test]
    fn tsk991_17_a_un_joueur_rien_ne_change() {
        let mut sans = app(false, false);
        let mut avec = app(false, true);
        for _ in 0..20 {
            sans.update();
            avec.update();
        }
        let (m1, m2) = (dome_1(&mut sans), dome_1(&mut avec));
        assert_eq!((m1.zenith_color, m1.horizon_color, m1.cloud_params, m1.eclair), (m2.zenith_color, m2.horizon_color, m2.cloud_params, m2.eclair));
        let (f1, f2) = (brouillard::<With<crate::split_screen::PrimaryCamera>>(&mut sans), brouillard::<With<crate::split_screen::PrimaryCamera>>(&mut avec));
        assert_eq!((f1.color, format!("{:?}", f1.falloff)), (f2.color, format!("{:?}", f2.falloff)));
        assert_eq!(sans.world().resource::<GlobalAmbientLight>().brightness, avec.world().resource::<GlobalAmbientLight>().brightness);
        assert!(couches_de::<Or<(With<SkyDome>, With<Sun>, With<DirectionalLight>)>>(&mut avec).iter().all(Option::is_none), "le ciel reste sur la couche 0");
        assert_eq!(couches_de::<With<crate::split_screen::PrimaryCamera>>(&mut avec), vec![Some(crate::split_screen::primary_render_layers())]);
        assert_eq!(avec.world_mut().query::<&CielDuJoueur2>().iter(avec.world()).count(), 0);
        assert!(avec.world().resource::<EtatDuCielDuJoueur2>().materiau.is_none());
    }

    /// La sortie de l'ecran partage rend le ciel du joueur 1 a la couche 0 et retire celui du joueur 2.
    #[test]
    fn tsk991_17_la_sortie_rend_le_ciel_du_joueur_1() {
        let mut app = app(true, true);
        for _ in 0..3 {
            app.update();
        }
        app.world_mut().resource_mut::<EcranPartage>().actif = false;
        app.update();
        app.update();
        assert!(couches_de::<(Or<(With<SkyDome>, With<Sun>, With<DirectionalLight>)>, Without<CielDuJoueur2>)>(&mut app).iter().all(Option::is_none));
        assert_eq!(app.world_mut().query::<&CielDuJoueur2>().iter(app.world()).count(), 0);
        let cam_1 = couches_de::<(With<crate::split_screen::PrimaryCamera>, Without<CameraJoueur2>)>(&mut app)[0].clone().unwrap();
        assert_eq!(cam_1, crate::split_screen::primary_render_layers());
    }

    /// Deux cartes : le terrain de la carte 2 prend la lumiere du joueur 2, celui de la carte 1 celle du joueur 1.
    #[test]
    fn tsk991_17_le_terrain_de_chaque_carte_a_la_lumiere_de_son_joueur() {
        let mut app = app(true, true);
        let mut carte = crate::carte_2::CarteDuJoueur2::default();
        carte.monde = Some(crate::carte_2::MondeDeLaCarte2::nouveau(571, Some("wotlk/Northrend")));
        app.insert_resource(carte);
        let (t1, t2) = {
            let w = app.world_mut();
            let mut assets = w.resource_mut::<Assets<quest3d_monde::TerrainMaterial>>();
            (assets.add(terrain()), assets.add(terrain()))
        };
        app.world_mut().spawn((MeshMaterial3d(t1.clone()), RenderLayers::layer(0)));
        app.world_mut().spawn((MeshMaterial3d(t2.clone()), crate::carte_2::couches_de_la_carte_2()));
        // Nuit noire de tempete pour le joueur 2 seulement.
        app.world_mut().resource_mut::<DonneesJoueur2>().meteo = crate::sky::WeatherState { weather_type: crate::sky::WEATHER_TYPE_SNOW, current_grade: 1.0, target_grade: 1.0 };
        for _ in 0..3 {
            app.update();
        }
        let lumiere_1 = *app.world().resource::<LumiereDuMonde>();
        let lumiere_2 = app.world().resource::<EtatDuCielDuJoueur2>().lumiere;
        assert!(lumiere_1 != lumiere_2);
        let assets = app.world().resource::<Assets<quest3d_monde::TerrainMaterial>>();
        assert_eq!(assets.get(&t1).unwrap().light_color, lumiere_1.couleur);
        assert_eq!(assets.get(&t2).unwrap().light_color, lumiere_2.couleur);
    }
}
