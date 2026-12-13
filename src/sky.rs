//! TSK-288 / TSK-435 — Cycle dynamique Jour / Nuit & Système météorologique réseau & Nuages procéduraux & Oiseaux ambiants.
//!
//! Gère l'atmosphère dynamique du monde :
//! - Trajectoire orbitale du Soleil / Lune (rotation de la `DirectionalLight`).
//! - Gradients de dôme céleste animés (`SkyMaterial` : Zénith, Mi-ciel, Horizon, Nadir).
//! - Nuages procéduraux (cumulus deformes et cirrus, `sky.wesl`) défilant avec le vent (TSK-1451 : composition propre à Quest3D).
//! - Oiseaux ambiants en vol plané/battement au-dessus des zones ouvertes.
//! - Modulation dynamique du brouillard atmosphérique (`DistanceFog`) et de l'éclairage ambiant (`AmbientLight`).
//! - Système météo réactif aux paquets réseau `SMSG_WEATHER` (Pluie, Neige, Tempête, Ciel clair).

use bevy::asset::{Asset, RenderAssetUsages};
use bevy::light::NotShadowCaster;
use bevy::pbr::{FogFalloff, Material, MaterialPipeline, MaterialPipelineKey};
use bevy::prelude::*;
use bevy::reflect::TypePath;
use bevy::render::mesh::MeshVertexBufferLayoutRef;
use bevy::render::render_resource::{AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError};
use bevy::shader::ShaderRef;

pub const SKY_COLOR: Color = Color::srgb(0.55, 0.75, 0.92);
const SKY_RADIUS: f32 = 3000.0;
pub(crate) const SUN_DISTANCE: f32 = 2500.0;

pub const WEATHER_TYPE_FINE: u32 = 0;
pub const WEATHER_TYPE_RAIN: u32 = 1;
pub const WEATHER_TYPE_SNOW: u32 = 2;
pub const WEATHER_TYPE_STORM: u32 = 3;
/// TSK-1322 : types ajoutes (meteo sur le GPU). Les valeurs 0 a 3 sont inchangees.
pub const WEATHER_TYPE_FOG: u32 = 4;
pub const WEATHER_TYPE_SANDSTORM: u32 = 5;
pub const WEATHER_TYPE_HEAVY_RAIN: u32 = 6;
pub const WEATHER_TYPE_BLIZZARD: u32 = 7;
/// Pas d'etat serveur en 3.3.5 : forcee seulement (option, `Quest3D_Weather`).
pub const WEATHER_TYPE_TORNADO: u32 = 8;
/// TSK-1341 : tempete blanche (neige abondante, brume a ~30 m). Forcee seulement (option, `Quest3D_Weather`).
pub const WEATHER_TYPE_WHITEOUT: u32 = 9;
/// Portee de vue de la tempete blanche a pleine intensite (yards, ~30 m) et debut du brouillard.
pub const PORTEE_TEMPETE_BLANCHE: (f32, f32) = (3.0, 33.0);

/// `SMSG_WEATHER` porte l'etat du serveur (`WeatherState` de TrinityCore/AzerothCore), pas le type affiche :
/// 1 brouillard, 3/4 pluie faible/moyenne, 5 pluie forte, 6/7 neige, 8 neige forte, 22/41/42 tempete de sable,
/// 86 orage, 90 pluie noire, 106 neige noire. Sans cette conversion, la pluie forte (5) ne donnait rien.
pub fn type_depuis_etat_du_serveur(etat: u32) -> u32 {
    match etat {
        1 => WEATHER_TYPE_FOG,
        2..=4 | 90 => WEATHER_TYPE_RAIN,
        5 => WEATHER_TYPE_HEAVY_RAIN,
        6 | 7 | 106 => WEATHER_TYPE_SNOW,
        8 => WEATHER_TYPE_BLIZZARD,
        22 | 41 | 42 => WEATHER_TYPE_SANDSTORM,
        86 => WEATHER_TYPE_STORM,
        _ => WEATHER_TYPE_FINE,
    }
}

/// TSK-1322 : effet de particules (GPU) d'un type de meteo ; le brouillard n'en a pas (brouillard de distance).
pub fn effet_de_la_meteo(weather_type: u32) -> Option<quest3d_vfx::meteo::EffetMeteo> {
    use quest3d_vfx::meteo::EffetMeteo as E;
    match weather_type {
        WEATHER_TYPE_RAIN => Some(E::Pluie),
        WEATHER_TYPE_HEAVY_RAIN => Some(E::PluieBattante),
        WEATHER_TYPE_STORM => Some(E::Orage),
        WEATHER_TYPE_SNOW => Some(E::Neige),
        WEATHER_TYPE_BLIZZARD => Some(E::TempeteDeNeige),
        WEATHER_TYPE_SANDSTORM => Some(E::TempeteDeSable),
        WEATHER_TYPE_TORNADO => Some(E::Tornade),
        WEATHER_TYPE_WHITEOUT => Some(E::TempeteBlanche),
        _ => None,
    }
}

/// TSK-1322 : ce que la meteo fait au brouillard de distance : facteur de portee (fin et debut multiplies)
/// et teinte melangee (couleur, poids). Brouillard : la vue se ferme jusqu'a 18 % ; tempete de sable :
/// jusqu'a 25 %, voile ocre ; tempete de neige : jusqu'a 40 %, voile blanc. Rien pour les autres.
pub fn brouillard_de_la_meteo(weather_type: u32, grade: f32) -> (f32, Option<(Color, f32)>) {
    let g = grade.clamp(0.0, 1.0);
    match weather_type {
        WEATHER_TYPE_FOG => (1.0 - 0.82 * g, Some((Color::srgb(0.70, 0.72, 0.74), 0.5 * g))),
        WEATHER_TYPE_SANDSTORM => (1.0 - 0.75 * g, Some((Color::srgb(0.76, 0.62, 0.42), 0.75 * g))),
        WEATHER_TYPE_BLIZZARD => (1.0 - 0.6 * g, Some((Color::srgb(0.88, 0.90, 0.94), 0.6 * g))),
        // TSK-1341 : la portee de la tempete blanche est absolue (`brouillard_absolu`) ; ici, le voile blanc seul.
        WEATHER_TYPE_WHITEOUT => (1.0, Some((Color::srgb(0.90, 0.92, 0.95), 0.92 * g))),
        _ => (1.0, None),
    }
}

/// TSK-1341 : bornes du brouillard (debut, fin) apres la meteo. La tempete blanche ferme la vue a une distance
/// absolue (`PORTEE_TEMPETE_BLANCHE`) quelle que soit la portee de base, progressivement avec l'intensite.
pub fn brouillard_absolu(weather_type: u32, grade: f32, debut: f32, fin: f32) -> (f32, f32) {
    if weather_type != WEATHER_TYPE_WHITEOUT {
        return (debut, fin);
    }
    let g = grade.clamp(0.0, 1.0);
    let (d, f) = PORTEE_TEMPETE_BLANCHE;
    (debut + (d - debut) * g, fin + (f - fin) * g)
}

/// TSK-782 : ce que la meteo fait aux nuages du dome. `couverture` : densite visee a pleine intensite
/// (jamais sous la densite de base) ; `vent` : multiplicateur de la vitesse de defilement ; `sombre` :
/// assombrissement de la couleur des nuages (0 a 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NuagesDeLaMeteo {
    pub couverture: f32,
    pub vent: f32,
    pub sombre: f32,
}

/// TSK-782 : nuages selon le type et l'intensite de la meteo, interpoles depuis le beau temps
/// (`densite_de_base`, vent x1, couleur inchangee) : par beau temps ils derivent lentement, en tempete
/// ils couvrent le ciel, filent six fois plus vite et s'assombrissent.
pub fn nuages_de_la_meteo(weather_type: u32, grade: f32, densite_de_base: f32) -> NuagesDeLaMeteo {
    let g = grade.clamp(0.0, 1.0);
    // (couverture visee, vent, assombrissement) a pleine intensite.
    let (couverture, vent, sombre) = match weather_type {
        WEATHER_TYPE_RAIN => (0.85, 2.5, 0.35),
        WEATHER_TYPE_HEAVY_RAIN => (0.95, 4.0, 0.5),
        WEATHER_TYPE_STORM => (1.0, 6.0, 0.65),
        WEATHER_TYPE_SNOW => (0.85, 1.5, 0.2),
        WEATHER_TYPE_BLIZZARD | WEATHER_TYPE_WHITEOUT => (1.0, 5.0, 0.3),
        WEATHER_TYPE_SANDSTORM => (0.7, 6.0, 0.3),
        WEATHER_TYPE_TORNADO => (0.9, 7.0, 0.5),
        WEATHER_TYPE_FOG => (0.8, 0.5, 0.15),
        _ => (densite_de_base, 1.0, 0.0),
    };
    NuagesDeLaMeteo {
        couverture: (densite_de_base + (couverture - densite_de_base).max(0.0) * g).clamp(0.0, 1.0),
        vent: 1.0 + (vent - 1.0) * g,
        sombre: sombre * g,
    }
}

/// TSK-782 : la vitesse du vent rejoint sa cible a 95 % en 3 s (exponentielle, constante 1 s) : un
/// changement de type de meteo accelere les nuages sans a-coup.
pub fn lisser_le_vent(courante: f32, cible: f32, dt: f32) -> f32 {
    courante + (cible - courante) * (1.0 - (-dt.max(0.0)).exp())
}

/// TSK-923 : terme d'ambiance du terrain de jour (valeur historique du shader).
pub const AMBIANCE_DU_TERRAIN_DE_JOUR: f32 = 0.28;

/// TSK-923 : lumiere du monde telle que le terrain et l'eau doivent la recevoir -- les M2 et WMO
/// (`StandardMaterial`) la prennent de la `DirectionalLight` et de l'`AmbientLight`, les shaders
/// maison ne la voyaient pas et restaient en plein jour la nuit.
#[derive(Resource, Clone, Copy, PartialEq)]
pub struct LumiereDuMonde {
    /// Couleur du soleil (ou de la lune) x intensite relative au plein jour, en lineaire.
    pub couleur: Vec4,
    /// Terme d'ambiance du terrain (0,28 de jour).
    pub ambiance: f32,
}

impl Default for LumiereDuMonde {
    fn default() -> Self {
        Self { couleur: Vec4::ONE, ambiance: AMBIANCE_DU_TERRAIN_DE_JOUR }
    }
}

/// TSK-923 : pousse `LumiereDuMonde` dans tous les materiaux de terrain et d'eau quand elle change
/// (d'au moins 0,5 %), et dans ceux qui viennent d'etre crees (tuiles posees de nuit).
pub fn appliquer_la_lumiere_du_monde_system(
    lumiere: Res<LumiereDuMonde>,
    mut terrains: ResMut<Assets<quest3d_monde::TerrainMaterial>>,
    mut eaux: ResMut<Assets<crate::water::WaterMaterial>>,
    mut ajouts_terrain: MessageReader<AssetEvent<quest3d_monde::TerrainMaterial>>,
    mut ajouts_eau: MessageReader<AssetEvent<crate::water::WaterMaterial>>,
    mut derniere: Local<Option<LumiereDuMonde>>,
    carte_2: Option<Res<crate::ciel_joueur_2::MateriauxDeLaCarte2>>,
) {
    // TSK-991 decision 17 : les materiaux de la carte du joueur 2 prennent sa lumiere
    // (`ciel_joueur_2::lumiere_de_la_carte_2_system`). Ressource absente a un joueur : rien n'est exclu.
    let exclu_t = |id: &AssetId<quest3d_monde::TerrainMaterial>| carte_2.as_ref().is_some_and(|c| c.terrains.contains(id));
    let exclu_e = |id: &AssetId<crate::water::WaterMaterial>| carte_2.as_ref().is_some_and(|c| c.eaux.contains(id));
    let ambiance = Vec4::new(lumiere.ambiance, 0.0, 0.0, 0.0);
    let changee = derniere.is_none_or(|d| {
        (d.couleur - lumiere.couleur).abs().max_element() > 0.005 || (d.ambiance - lumiere.ambiance).abs() > 0.0015
    });
    let nouveaux_terrains: Vec<_> = ajouts_terrain
        .read()
        .filter_map(|e| if let AssetEvent::Added { id } = e { Some(*id) } else { None })
        .collect();
    let nouvelles_eaux: Vec<_> = ajouts_eau
        .read()
        .filter_map(|e| if let AssetEvent::Added { id } = e { Some(*id) } else { None })
        .collect();
    if changee {
        *derniere = Some(*lumiere);
        for (id, m) in terrains.iter_mut() {
            if exclu_t(&id) {
                continue;
            }
            m.light_color = lumiere.couleur;
            m.ambiance = ambiance;
        }
        for (id, m) in eaux.iter_mut() {
            if exclu_e(&id) {
                continue;
            }
            m.light_color = lumiere.couleur;
        }
        return;
    }
    for id in nouveaux_terrains {
        if exclu_t(&id) {
            continue;
        }
        if let Some(mut m) = terrains.get_mut(id) {
            m.light_color = lumiere.couleur;
            m.ambiance = ambiance;
        }
    }
    for id in nouvelles_eaux {
        if exclu_e(&id) {
            continue;
        }
        if let Some(mut m) = eaux.get_mut(id) {
            m.light_color = lumiere.couleur;
        }
    }
}

/// État de l'horloge mondiale pour le cycle jour / nuit
#[derive(Resource)]
pub struct GameTimeState {
    /// Indique si le défilement dynamique du temps est actif
    pub enabled: bool,
    /// Heure actuelle en secondes (0.0 à 86400.0 = 0h à 24h)
    pub time_of_day_secs: f32,
    /// Vitesse d'écoulement du temps (1.0 = temps réel, 60.0 = 1 min/sec pour démo rapide)
    pub time_speed: f32,
    pub paused: bool,
}

impl Default for GameTimeState {
    fn default() -> Self {
        Self {
            enabled: true,
            time_of_day_secs: 14.0 * 3600.0, // 14h00 par défaut (bel après-midi)
            time_speed: 1.0,
            paused: false,
        }
    }
}

/// Options et réglages configurables pour le système météorologique
#[derive(Resource)]
pub struct WeatherSettings {
    /// Activation des effets visuels et particules de météo
    pub particles_enabled: bool,
    /// Mode forçage manuel (ignore le paquet réseau SMSG_WEATHER pour tester)
    pub manual_override: bool,
    /// Type forcé (0 = Ciel clair, 1 = Pluie, 2 = Neige, 3 = Tempête)
    pub manual_type: u32,
    /// Intensité forcée (0.0 à 1.0)
    pub manual_grade: f32,
}

impl Default for WeatherSettings {
    fn default() -> Self {
        Self {
            particles_enabled: true,
            manual_override: false,
            manual_type: WEATHER_TYPE_FINE,
            manual_grade: 0.0,
        }
    }
}

/// Configuration des nuages procéduraux (`sky.wesl`) : couverture de base, vitesse et dérive du vent.
#[derive(Resource)]
pub struct CloudSettings {
    pub enabled: bool,
    pub density: f32,
    pub wind_speed: f32,
    pub wind_offset: f32,
    /// TSK-782 : multiplicateur de vent de la meteo, lisse (`lisser_le_vent`).
    pub vent_de_la_meteo: f32,
}

impl Default for CloudSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            density: 0.65,
            wind_speed: 1.0,
            wind_offset: 0.0,
            vent_de_la_meteo: 1.0,
        }
    }
}

/// État météorologique global reçu du serveur ou local
#[derive(Resource)]
pub struct WeatherState {
    pub weather_type: u32,
    pub current_grade: f32,
    pub target_grade: f32,
}

impl Default for WeatherState {
    fn default() -> Self {
        Self {
            weather_type: WEATHER_TYPE_FINE,
            current_grade: 0.0,
            target_grade: 0.0,
        }
    }
}

/// Gradient-sky & multi-layer clouds material: fragment shader WGSL
#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct SkyMaterial {
    #[uniform(0)]
    pub zenith_color: Vec4,
    #[uniform(0)]
    pub mid_color: Vec4,
    #[uniform(0)]
    pub horizon_color: Vec4,
    #[uniform(0)]
    pub nadir_color: Vec4,
    #[uniform(0)]
    pub sun_direction: Vec4,
    #[uniform(0)]
    pub sun_color: Vec4,
    #[uniform(0)]
    pub cloud_color: Vec4,
    #[uniform(0)]
    pub cloud_params: Vec4, // x: density, y: wind_offset, z: ambient, w: sun_intensity
    /// TSK-782 : eclair d'orage (`orage.rs`) : x intensite du trait, y azimut, z graine de forme, w flash.
    #[uniform(0)]
    pub eclair: Vec4,
}

impl Material for SkyMaterial {
    fn fragment_shader() -> ShaderRef {
        "shaders/sky.wesl".into()
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

#[derive(Resource, Clone, Copy)]
pub struct SunDirection(pub Dir3);

#[derive(Component)]
pub struct SkyDome;

#[derive(Component)]
pub struct Sun {
    pub direction: Dir3,
}

/// Composant pour les oiseaux d'ambiance qui planent dans le ciel
#[derive(Component)]
pub struct AmbientBird {
    pub center: Vec3,
    pub orbit_radius: f32,
    pub orbit_speed: f32,
    pub current_angle: f32,
    pub altitude_offset: f32,
    pub flap_speed: f32,
    pub flap_phase: f32,
    pub glide_timer: f32,
    pub is_gliding: bool,
}

/// Aile d'oiseau articulée pour le battement
#[derive(Component)]
pub struct BirdWing {
    pub is_left: bool,
}

fn create_wing_mesh(is_left: bool) -> Mesh {
    let mut mesh = Mesh::new(
        bevy::render::mesh::PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    let span = if is_left { -1.35 } else { 1.35 };
    let inner = if is_left { -0.35 } else { 0.35 };
    let positions = vec![
        [0.0, 0.0, 0.0],
        [span, 0.0, 0.25],
        [inner, 0.0, -0.45],
        [0.0, 0.0, 0.0],
        [inner, 0.0, -0.45],
        [span, 0.0, 0.25],
    ];
    let normals = vec![[0.0, 1.0, 0.0]; 6];
    let uvs = vec![[0.0, 0.0]; 6];
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh
}

fn create_bird_body_mesh() -> Mesh {
    let mut mesh = Mesh::new(
        bevy::render::mesh::PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    let positions = vec![
        [0.0, 0.0, 0.45],
        [-0.15, 0.0, -0.45],
        [0.15, 0.0, -0.45],
        [0.0, 0.0, 0.45],
        [0.15, 0.0, -0.45],
        [-0.15, 0.0, -0.45],
    ];
    let normals = vec![[0.0, 1.0, 0.0]; 6];
    let uvs = vec![[0.0, 0.0]; 6];
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh
}

pub fn setup_sky(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut sky_materials: ResMut<Assets<SkyMaterial>>,
    light_q: Query<&Transform, With<DirectionalLight>>,
) {
    commands.insert_resource(ClearColor(SKY_COLOR));
    commands.init_resource::<CloudSettings>();

    let direction = light_q
        .iter()
        .next()
        .map(|t| Dir3::new(-t.forward().as_vec3()).unwrap_or(Dir3::Y))
        .unwrap_or(Dir3::Y);
    commands.insert_resource(SunDirection(direction));

    // Dôme céleste avec shader de ciel et nuages FBM
    commands.spawn((
        Mesh3d(meshes.add(Sphere::new(SKY_RADIUS))),
        MeshMaterial3d(sky_materials.add(SkyMaterial {
            zenith_color: Vec4::new(0.5, 0.7, 1.0, 1.0),
            mid_color: Vec4::new(0.7, 0.85, 1.0, 1.0),
            horizon_color: Vec4::new(1.0, 0.98, 0.9, 1.0),
            nadir_color: Vec4::new(0.15, 0.15, 0.2, 1.0),
            sun_direction: Vec4::new(direction.x, direction.y, direction.z, 0.0),
            sun_color: Vec4::new(1.0, 0.95, 0.8, 1.0),
            cloud_color: Vec4::new(0.95, 0.96, 1.0, 1.0),
            cloud_params: Vec4::new(0.65, 0.0, 0.5, 1.0),
            eclair: Vec4::ZERO,
        })),
        Transform::IDENTITY,
        NotShadowCaster,
        SkyDome,
    ));

    // Disque solaire émissif
    commands.spawn((
        Mesh3d(meshes.add(Sphere::new(120.0))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(1.0, 0.95, 0.75),
            emissive: LinearRgba::rgb(6.0, 5.2, 3.4),
            unlit: true,
            fog_enabled: false,
            ..default()
        })),
        Transform::IDENTITY,
        NotShadowCaster,
        // TSK-764 (diagnostic) : `QUEST3D_SANS_DISQUE_SOLAIRE=1` masque la sphere du soleil pour voir si
        // c'est elle, la « surface beige » / « dome » qui masque le monde.
        if quest3d_plateforme::env::var_os("QUEST3D_SANS_DISQUE_SOLAIRE").is_some() { Visibility::Hidden } else { Visibility::Inherited },
        Sun { direction },
    ));

    // Nuée d'oiseaux ambiants (TSK-435)
    let bird_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.12, 0.13, 0.15),
        unlit: true,
        cull_mode: None,
        ..default()
    });
    let body_mesh = meshes.add(create_bird_body_mesh());
    let left_wing_mesh = meshes.add(create_wing_mesh(true));
    let right_wing_mesh = meshes.add(create_wing_mesh(false));

    let bird_configs = [
        (45.0, 0.35, 0.0, 75.0, 8.0, 0.0),
        (55.0, 0.28, 1.2, 85.0, 7.5, 1.5),
        (65.0, 0.32, 2.5, 70.0, 8.2, 3.0),
        (75.0, 0.22, 3.8, 95.0, 7.0, 4.2),
        (85.0, 0.26, 5.0, 80.0, 7.8, 5.5),
        (50.0, -0.30, 0.8, 90.0, 8.0, 2.1),
        (60.0, -0.25, 2.2, 65.0, 7.2, 0.9),
        (70.0, -0.33, 4.1, 100.0, 8.5, 3.7),
    ];

    for (radius, speed, angle, alt, flap_spd, phase) in bird_configs {
        commands
            .spawn((
                Mesh3d(body_mesh.clone()),
                MeshMaterial3d(bird_mat.clone()),
                Transform::from_xyz(0.0, alt, 0.0),
                NotShadowCaster,
                AmbientBird {
                    center: Vec3::new(0.0, alt, 0.0),
                    orbit_radius: radius,
                    orbit_speed: speed,
                    current_angle: angle,
                    altitude_offset: alt,
                    flap_speed: flap_spd,
                    flap_phase: phase,
                    glide_timer: 3.0 + phase,
                    is_gliding: false,
                },
            ))
            .with_children(|parent| {
                parent.spawn((
                    Mesh3d(left_wing_mesh.clone()),
                    MeshMaterial3d(bird_mat.clone()),
                    Transform::IDENTITY,
                    NotShadowCaster,
                    BirdWing { is_left: true },
                ));
                parent.spawn((
                    Mesh3d(right_wing_mesh.clone()),
                    MeshMaterial3d(bird_mat.clone()),
                    Transform::IDENTITY,
                    NotShadowCaster,
                    BirdWing { is_left: false },
                ));
            });
    }
}

/// Système de mise à jour des oiseaux ambiants (trajectoire, battement d'ailes et vol plané)
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn update_ambient_birds_system(
    time: Res<Time>,
    camera_q: Query<&Transform, (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    mut bird_q: Query<(&mut Transform, &mut AmbientBird, &Children), Without<Camera3d>>,
    mut wing_q: Query<(&mut Transform, &BirdWing), (Without<AmbientBird>, Without<Camera3d>)>,
) {
    let delta = time.delta_secs();
    let cam_pos = camera_q.iter().next().map(|t| t.translation).unwrap_or(Vec3::ZERO);

    for (mut transform, mut bird, children) in &mut bird_q {
        // Le centre du vol suit doucement le joueur à haute altitude
        bird.center.x += (cam_pos.x - bird.center.x) * (delta * 0.15);
        bird.center.z += (cam_pos.z - bird.center.z) * (delta * 0.15);
        bird.center.y = cam_pos.y + bird.altitude_offset;

        // Mise à jour de l'orbite
        bird.current_angle += bird.orbit_speed * delta;
        let x = bird.current_angle.cos() * bird.orbit_radius;
        let z = (bird.current_angle * 0.85).sin() * (bird.orbit_radius * 0.9);
        let y = (bird.current_angle * 1.5).sin() * 3.5;

        let target_pos = bird.center + Vec3::new(x, y, z);
        transform.translation = target_pos;

        // Orientation vers la direction du vol + roulis en virage
        let forward = Vec3::new(
            -(bird.current_angle.sin()) * bird.orbit_radius,
            (bird.current_angle * 1.5).cos() * 3.5 * 1.5,
            (bird.current_angle * 0.85).cos() * (bird.orbit_radius * 0.9 * 0.85),
        ).normalize_or_zero();

        if forward.length_squared() > 0.01 {
            let roll = bird.orbit_speed.signum() * 0.22;
            let yaw_pitch = Quat::from_rotation_arc(Vec3::NEG_Z, forward);
            transform.rotation = yaw_pitch * Quat::from_rotation_z(roll);
        }

        // Cycle de battement vs plané (gliding)
        bird.glide_timer -= delta;
        if bird.glide_timer <= 0.0 {
            bird.is_gliding = !bird.is_gliding;
            bird.glide_timer = if bird.is_gliding {
                4.0 + (bird.flap_phase.sin() * 2.0).abs() // Plané pendant 4-6s
            } else {
                2.5 + (bird.flap_phase.cos() * 1.5).abs() // Battement pendant 2.5-4s
            };
        }

        let wing_angle = if bird.is_gliding {
            0.08 // Ailes légèrement en dièdre stable
        } else {
            (time.elapsed_secs() * bird.flap_speed + bird.flap_phase).sin() * 0.45
        };

        // Animation des ailes
        for child in children.iter() {
            if let Ok((mut wing_transform, wing)) = wing_q.get_mut(child) {
                let rot_z = if wing.is_left { wing_angle } else { -wing_angle };
                wing_transform.rotation = Quat::from_rotation_z(rot_z);
            }
        }
    }
}

// -- TSK-927 : ambiance par zone depuis Light.dbc / LightParams / LightIntBand / LightFloatBand --

/// Les quatre tables, lues une fois dans les MPQ de l'`IconCache` (le service MPQ partage).
#[derive(Resource, Default)]
pub struct AmbianceDbc {
    pub tables: Option<std::sync::Arc<quest3d_formats::light::TableDesLumieres>>,
    tentee: bool,
}

/// L'ambiance composee pour la position et l'heure courantes, recalculee chaque seconde.
#[derive(Resource, Default)]
pub struct AmbianceCourante {
    pub valeur: Option<quest3d_formats::light::Ambiance>,
    pub carte: u32,
    prochain_calcul: f32,
    /// TSK-942 : lumiere imposee par le serveur (`SMSG_OVERRIDE_LIGHT`, id de `Light.dbc`) ;
    /// elle remplace le melange par position tant qu'elle est posee. Le fondu n'est pas joue.
    forcee: Option<u32>,
}

impl AmbianceCourante {
    /// Pose ou retire la lumiere forcee et recalcule au prochain passage.
    pub fn forcer(&mut self, lumiere: Option<u32>) {
        self.forcee = lumiere;
        self.prochain_calcul = 0.0;
    }
}

/// `QUEST3D_AMBIANCE_DBC=0` revient aux quatre phases codees en dur.
pub fn ambiance_dbc_activee() -> bool {
    quest3d_plateforme::env::var("QUEST3D_AMBIANCE_DBC").map(|v| v != "0").unwrap_or(true)
}

/// Carte WoW du continent choisi au menu (hors connexion), inverse de
/// `net_movement::continent_dir_for_map_id`.
fn carte_du_continent(continent: &str) -> Option<u32> {
    match continent {
        "Azeroth" => Some(0),
        "Kalimdor" => Some(1),
        "wotlk/Expansion01" => Some(530),
        "wotlk/Northrend" => Some(571),
        _ => None,
    }
}

/// Charge les tables au premier passage ou le MPQ est pret, puis recalcule l'ambiance une
/// fois par seconde a la position de la camera (coordonnees monde) et a l'heure du jeu.
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn calculer_l_ambiance_dbc_system(
    time: Res<Time>,
    mut dbc: ResMut<AmbianceDbc>,
    icones: Option<Res<crate::icon_cache::IconCache>>,
    mut courante: ResMut<AmbianceCourante>,
    game_time: Res<GameTimeState>,
    camera_q: Query<&Transform, (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    origine: Option<Res<crate::tiles::WorldOrigin>>,
    statut: Option<Res<crate::net_shared::WorldStatusRes>>,
    depart: Option<Res<crate::menu::SpawnConfig>>,
    volumes_d_eau: Option<Res<crate::water::WaterVolumes>>,
) {
    if !ambiance_dbc_activee() {
        return;
    }
    if dbc.tables.is_none() && !dbc.tentee {
        let Some(mpq) = icones.as_ref().and_then(|c| c.mpq()) else { return };
        dbc.tentee = true;
        let lire = |nom: &str| mpq.read(&format!(r"DBFilesClient\{nom}.dbc"));
        match (lire("Light"), lire("LightIntBand"), lire("LightFloatBand")) {
            (Some(l), Some(i), Some(f)) => match quest3d_formats::light::TableDesLumieres::parse(&l, lire("LightParams").as_deref(), &i, &f) {
                Ok(t) => {
                    info!("TSK-927: Light.dbc : {} lumieres, {} jeux de parametres", t.lumieres.len(), t.parametres.len());
                    dbc.tables = Some(std::sync::Arc::new(t));
                }
                Err(e) => warn!("TSK-927: tables de lumiere illisibles : {e}"),
            },
            _ => warn!("TSK-927: Light.dbc / LightIntBand.dbc / LightFloatBand.dbc absents des MPQ"),
        }
    }
    let Some(tables) = dbc.tables.as_ref() else { return };
    let maintenant = time.elapsed_secs();
    if maintenant < courante.prochain_calcul {
        return;
    }
    courante.prochain_calcul = maintenant + 1.0;
    let carte = match statut.as_ref().map(|s| &s.0) {
        Some(crate::net_shared::WorldStatus::InWorld { map_id, .. }) => *map_id,
        _ => depart.as_ref().and_then(|d| carte_du_continent(d.continent)).unwrap_or(0),
    };
    let position = match (camera_q.iter().next(), origine.as_ref()) {
        (Some(cam), Some(o)) => {
            let (wx, wy) = crate::coords::to_world(cam.translation.x, cam.translation.z, o.x, o.y);
            [wx, wy, cam.translation.y]
        }
        _ => [0.0; 3],
    };
    let instant = (game_time.time_of_day_secs / 30.0) as u32;
    // Jeu de parametres 1 (« sous l'eau ») quand la camera est sous une surface d'eau.
    let sous_l_eau = camera_q
        .iter()
        .next()
        .zip(volumes_d_eau.as_ref())
        .and_then(|(cam, v)| v.get_water_at(cam.translation).map(|h| h.water_y > cam.translation.y + 0.2))
        .unwrap_or(false);
    courante.carte = carte;
    let jeu = if sous_l_eau { 1 } else { 0 };
    courante.valeur = ambiance_a(tables, courante.forcee, carte, position, instant, jeu);
}

/// TSK-991 (decision 17) : l'ambiance d'une carte a une position (monde) et un instant (demi-minutes),
/// jeu de parametres `jeu` (1 sous l'eau) ; la lumiere `forcee` par le serveur (TSK-942) l'emporte.
pub fn ambiance_a(
    tables: &quest3d_formats::light::TableDesLumieres,
    forcee: Option<u32>,
    carte: u32,
    position: [f32; 3],
    instant: u32,
    jeu: usize,
) -> Option<quest3d_formats::light::Ambiance> {
    match forcee {
        Some(id) => tables.ambiance_de_la_lumiere(id, instant, jeu).or_else(|| {
            warn!("TSK-942: lumiere forcee {id} absente de Light.dbc, melange par position");
            tables.ambiance(carte, position, instant, jeu)
        }),
        None => tables.ambiance(carte, position, instant, jeu),
    }
}

/// Luminance relative d'une couleur lineaire.
fn luminance(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// Système principal mettant à jour le cycle jour/nuit, la météo et les nuages
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn update_day_night_and_weather_system(
    time: Res<Time>,
    mut game_time: ResMut<GameTimeState>,
    mut weather: ResMut<WeatherState>,
    weather_settings: Option<Res<WeatherSettings>>,
    mut cloud_settings: Option<ResMut<CloudSettings>>,
    mut sun_dir_res: ResMut<SunDirection>,
    mut sky_materials: ResMut<Assets<SkyMaterial>>,
    sky_q: Query<&MeshMaterial3d<SkyMaterial>, With<SkyDome>>,
    mut sun_mesh_q: Query<&mut Sun>,
    mut light_q: Query<(&mut Transform, &mut DirectionalLight), (With<DirectionalLight>, Without<Camera3d>)>,
    mut ambient: Option<ResMut<GlobalAmbientLight>>,
    mut fog_q: Query<&mut DistanceFog, (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    mut lumiere_du_monde: Option<ResMut<LumiereDuMonde>>,
    ambiance_dbc: Option<Res<AmbianceCourante>>,
    distance_de_vue: Option<Res<crate::tiles::ViewDistance>>,
) {
    if game_time.enabled && !game_time.paused {
        game_time.time_of_day_secs = (game_time.time_of_day_secs + time.delta_secs() * game_time.time_speed) % 86400.0;
    }

    if let Some(ref ws) = weather_settings {
        if ws.manual_override {
            weather.weather_type = ws.manual_type;
            weather.target_grade = ws.manual_grade;
        }
    }

    // Dérive continue du vent pour les nuages. TSK-782 : couverture, vitesse et teinte suivent la météo.
    let (cloud_density, wind_offset, nuages_sombres) = if let Some(ref mut cs) = cloud_settings {
        let n = nuages_de_la_meteo(weather.weather_type, weather.current_grade, cs.density);
        cs.vent_de_la_meteo = lisser_le_vent(cs.vent_de_la_meteo, n.vent, time.delta_secs());
        if cs.enabled {
            cs.wind_offset += time.delta_secs() * cs.wind_speed * cs.vent_de_la_meteo * 0.015;
        }
        (n.couverture, cs.wind_offset, n.sombre)
    } else {
        (0.65, 0.0, 0.0)
    };

    // Transition fluide de la météo vers son grade cible
    avancer_la_meteo(&mut weather, time.delta_secs());

    let hour = game_time.time_of_day_secs / 3600.0;

    // Calcul de la position orbitale du soleil / lune
    let sun_vec = direction_du_soleil(game_time.time_of_day_secs);
    let sun_dir = Dir3::new(sun_vec).unwrap_or(Dir3::Y);
    sun_dir_res.0 = sun_dir;

    for mut sun in &mut sun_mesh_q {
        sun.direction = sun_dir;
    }

    // TSK-927 : quand les tables de lumiere du client ont une reponse pour la zone, elles
    // remplacent les couleurs des quatre phases (`couleurs_du_ciel`).
    let dbc = ambiance_dbc.as_ref().and_then(|a| a.valeur);
    let c = couleurs_du_ciel(hour, dbc.as_ref());

    // Assombrissement en cas de mauvais temps (pluie/tempête)
    let weather_darkening = assombrissement_de_la_meteo(weather.weather_type, weather.current_grade);

    // TSK-923 : lumiere du monde pour le terrain et l'eau.
    if let Some(ref mut lumiere) = lumiere_du_monde {
        **lumiere = lumiere_du_terrain(&c, weather_darkening);
    }

    // Mise à jour de la lumière directionnelle
    for (mut light_trans, mut light) in &mut light_q {
        light_trans.rotation = rotation_du_soleil(sun_vec);
        light.color = c.light_col;
        light.illuminance = c.illuminance * weather_darkening;
    }

    // Mise à jour de l'éclairage ambiant
    if let Some(ref mut amb) = ambient {
        amb.brightness = c.amb_brightness * weather_darkening;
        amb.color = couleur_ambiante(dbc.as_ref(), amb.color);
    }

    // Mise à jour du shader de ciel (SkyMaterial) avec les nuages
    for handle in &sky_q {
        if let Some(mut mat) = sky_materials.get_mut(&handle.0) {
            ecrire_le_ciel(&mut mat, &c, weather_darkening, sun_vec, cloud_density, wind_offset, nuages_sombres);
        }
    }

    // Teinte du brouillard atmosphérique
    let portee = portee_du_brouillard(distance_de_vue.as_deref());
    for mut fog in &mut fog_q {
        let (debut, fin, couleur) = brouillard_du_ciel(&c, dbc.as_ref(), portee, weather.weather_type, weather.current_grade, weather_darkening);
        fog.falloff = FogFalloff::Linear { start: debut, end: fin };
        fog.color = couleur;
    }
}

/// TSK-991 (decision 17) : couleurs et intensites du ciel pour une heure et l'ambiance d'une zone, extraites
/// de `update_day_night_and_weather_system` sans changement de calcul, pour servir aussi au ciel du joueur 2.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CouleursDuCiel {
    pub zenith: Vec4,
    pub mid: Vec4,
    pub horizon: Vec4,
    pub nadir: Vec4,
    pub sun_col: Vec4,
    pub light_col: Color,
    pub illuminance: f32,
    pub amb_brightness: f32,
}

/// Direction du soleil (ou de la lune) a l'heure `secondes` (0 a 86 400).
pub fn direction_du_soleil(secondes: f32) -> Vec3 {
    let t = secondes / 86400.0; // 0.0 = minuit, 0.5 = midi
    let orbit_angle = (t * std::f32::consts::TAU) - std::f32::consts::FRAC_PI_2;
    Vec3::new(orbit_angle.cos() * 0.85, orbit_angle.sin(), orbit_angle.cos() * 0.35).normalize()
}

/// Orientation de la lumiere directionnelle pour le soleil en `sun_vec`.
pub fn rotation_du_soleil(sun_vec: Vec3) -> Quat {
    Quat::from_rotation_arc(Vec3::NEG_Z, -sun_vec)
}

/// Transition de l'intensite de la meteo vers sa cible.
pub fn avancer_la_meteo(weather: &mut WeatherState, dt: f32) {
    weather.current_grade += (weather.target_grade - weather.current_grade) * (dt * 1.5).min(1.0);
}

/// Assombrissement du mauvais temps (1 par beau temps).
pub fn assombrissement_de_la_meteo(weather_type: u32, grade: f32) -> f32 {
    if weather_type != WEATHER_TYPE_FINE {
        1.0 - grade * 0.4
    } else {
        1.0
    }
}

/// Couleurs des quatre phases de la journee, remplacees par celles des tables de lumiere de la zone
/// (TSK-927) quand elles en donnent ; l'eclairement du soleil garde sa courbe horaire (les DBC ne
/// donnent que des couleurs), teinte par la diffuse de la zone.
pub fn couleurs_du_ciel(hour: f32, dbc: Option<&quest3d_formats::light::Ambiance>) -> CouleursDuCiel {
    let is_day = (6.0..=18.0).contains(&hour);
    let is_dawn = (5.0..7.0).contains(&hour);
    let is_dusk = hour > 17.0 && hour <= 20.0;

    let (zenith, mid, horizon, nadir, sun_col, light_col, illuminance, amb_brightness) = if is_dawn {
        let factor = (hour - 5.0) / 2.0;
        (
            Vec4::new(0.2 + factor * 0.3, 0.15 + factor * 0.5, 0.4 + factor * 0.5, 1.0),
            Vec4::new(0.6 + factor * 0.1, 0.4 + factor * 0.4, 0.5 + factor * 0.4, 1.0),
            Vec4::new(1.0, 0.6 + factor * 0.35, 0.4 + factor * 0.4, 1.0),
            Vec4::new(0.1, 0.08, 0.12, 1.0),
            Vec4::new(1.0, 0.8, 0.5, 1.0),
            Color::srgb(1.0, 0.85, 0.65),
            1500.0 + factor * 1700.0,
            75.0 + factor * 35.0,
        )
    } else if is_dusk {
        let factor = (hour - 17.0) / 3.0;
        (
            Vec4::new(0.5 - factor * 0.35, 0.65 - factor * 0.5, 0.9 - factor * 0.6, 1.0),
            Vec4::new(0.7 - factor * 0.2, 0.45 - factor * 0.2, 0.6 - factor * 0.3, 1.0),
            Vec4::new(1.0 - factor * 0.3, 0.5 - factor * 0.25, 0.3 + factor * 0.2, 1.0),
            Vec4::new(0.15 - factor * 0.08, 0.12 - factor * 0.06, 0.18 - factor * 0.08, 1.0),
            Vec4::new(1.0, 0.6, 0.3, 1.0),
            Color::srgb(1.0, 0.65, 0.45),
            3200.0 - factor * 2600.0,
            110.0 - factor * 65.0,
        )
    } else if is_day {
        (
            Vec4::new(0.45, 0.65, 0.95, 1.0),
            Vec4::new(0.65, 0.82, 0.98, 1.0),
            Vec4::new(0.95, 0.96, 0.92, 1.0),
            Vec4::new(0.15, 0.15, 0.2, 1.0),
            Vec4::new(1.0, 0.95, 0.85, 1.0),
            Color::WHITE,
            3200.0,
            110.0,
        )
    } else {
        // Nuit / Nuit étoilée
        (
            Vec4::new(0.04, 0.05, 0.12, 1.0),
            Vec4::new(0.08, 0.1, 0.2, 1.0),
            Vec4::new(0.12, 0.15, 0.28, 1.0),
            Vec4::new(0.02, 0.02, 0.04, 1.0),
            Vec4::new(0.7, 0.8, 1.0, 1.0),
            Color::srgb(0.6, 0.75, 1.0),
            600.0,
            45.0,
        )
    };

    let (zenith, mid, horizon, nadir, sun_col, light_col, amb_brightness) = match dbc {
        Some(a) => {
            let v = |c: [f32; 3]| Vec4::new(c[0], c[1], c[2], 1.0);
            // TSK-1008 : la diffuse du client est un orange franc (1,0,5,0) toute la journee ; posee telle
            // quelle sur un soleil PBR, elle ote tout le bleu des surfaces eclairees (le client y ajoute
            // l'ambiante, plus forte qu'ici). Moitie chemin vers le blanc.
            let teinte = |c: f32| 0.5 + 0.5 * c;
            let diffuse = Color::srgb(teinte(a.diffuse[0]), teinte(a.diffuse[1]), teinte(a.diffuse[2]));
            (
                v(a.ciel_haut),
                v(a.ciel_milieu),
                v(a.horizon),
                Vec4::new(a.brouillard[0] * 0.5, a.brouillard[1] * 0.5, a.brouillard[2] * 0.5, 1.0),
                v(a.soleil),
                diffuse,
                (luminance(a.ambiante) * 240.0).clamp(15.0, 140.0),
            )
        }
        None => (zenith, mid, horizon, nadir, sun_col, light_col, amb_brightness),
    };
    CouleursDuCiel { zenith, mid, horizon, nadir, sun_col, light_col, illuminance, amb_brightness }
}

/// TSK-923 : lumiere du monde pour le terrain et l'eau. L'intensite relative au plein jour est adoucie
/// (racine) : le shader du terrain multiplie directement l'albedo, sans l'exposition du PBR, et une nuit
/// a 600 lux ecraserait tout.
pub fn lumiere_du_terrain(c: &CouleursDuCiel, weather_darkening: f32) -> LumiereDuMonde {
    let lin = c.light_col.to_linear();
    let intensite = ((c.illuminance * weather_darkening) / 3200.0).clamp(0.02, 1.0).sqrt();
    LumiereDuMonde {
        couleur: Vec4::new(lin.red * intensite, lin.green * intensite, lin.blue * intensite, 1.0),
        ambiance: AMBIANCE_DU_TERRAIN_DE_JOUR * ((c.amb_brightness * weather_darkening) / 110.0).clamp(0.3, 1.2),
    }
}

/// TSK-1008 : l'ambiante de la zone donne la teinte des ombres (normalisee, la luminosite reste a
/// `brightness`) ; sans tables, la couleur `actuelle` est gardee.
pub fn couleur_ambiante(dbc: Option<&quest3d_formats::light::Ambiance>, actuelle: Color) -> Color {
    match dbc {
        Some(a) => {
            let m = a.ambiante.iter().cloned().fold(0.05_f32, f32::max);
            Color::srgb(a.ambiante[0] / m, a.ambiante[1] / m, a.ambiante[2] / m)
        }
        None => actuelle,
    }
}

/// Le materiau du dome : degrade assombri par la meteo, soleil, nuages (couverture, vent, teinte).
pub fn ecrire_le_ciel(mat: &mut SkyMaterial, c: &CouleursDuCiel, weather_darkening: f32, sun_vec: Vec3, cloud_density: f32, wind_offset: f32, nuages_sombres: f32) {
    mat.zenith_color = c.zenith * weather_darkening;
    mat.mid_color = c.mid * weather_darkening;
    mat.horizon_color = c.horizon * weather_darkening;
    mat.nadir_color = c.nadir * weather_darkening;
    mat.sun_direction = Vec4::new(sun_vec.x, sun_vec.y, sun_vec.z, 0.0);
    mat.sun_color = c.sun_col;
    let teinte = 1.05 * (1.0 - nuages_sombres);
    mat.cloud_color = Vec4::new(c.horizon.x * teinte, c.horizon.y * teinte, c.horizon.z * teinte, 1.0);
    mat.cloud_params = Vec4::new(
        cloud_density,
        wind_offset,
        (c.amb_brightness / 120.0).clamp(0.2, 1.0),
        (c.illuminance / 3200.0).clamp(0.1, 1.0),
    );
}

/// Portee de base du brouillard (yards) : celle des tuiles chargees, 1 800 sans reglage.
pub fn portee_du_brouillard(distance_de_vue: Option<&crate::tiles::ViewDistance>) -> f32 {
    distance_de_vue.map_or(1800.0, |v| (v.radius as f32 - 0.5) * crate::coords::ADT_TILE_YD)
}

/// Brouillard de distance (debut, fin, couleur) : TSK-927, couleur et portee du brouillard de la zone
/// (fin = distance, debut = distance x multiplicateur), bornees pour ne jamais noyer la scene ; sans
/// tables, TSK-1322, portee de base (pour que le facteur de la meteo s'applique a une base et ne se
/// cumule pas d'une image a l'autre) et teinte de l'horizon ; puis la meteo (TSK-1322, TSK-1341).
pub fn brouillard_du_ciel(
    c: &CouleursDuCiel,
    dbc: Option<&quest3d_formats::light::Ambiance>,
    portee: f32,
    weather_type: u32,
    grade: f32,
    weather_darkening: f32,
) -> (f32, f32, Color) {
    let (debut, fin, fog_color) = match dbc {
        Some(a) => {
            let fin = a.distance_de_brouillard.clamp(80.0, portee.max(80.0));
            let debut = (fin * a.multiplicateur_de_brouillard.clamp(0.0, 0.95)).min(fin - 10.0);
            (debut, fin, Color::srgb(a.brouillard[0] * weather_darkening, a.brouillard[1] * weather_darkening, a.brouillard[2] * weather_darkening))
        }
        None => (
            portee * 0.4,
            portee,
            Color::srgb(c.horizon.x * weather_darkening * 0.85, c.horizon.y * weather_darkening * 0.85, c.horizon.z * weather_darkening * 0.85),
        ),
    };
    let (facteur, teinte) = brouillard_de_la_meteo(weather_type, grade);
    let (start, end) = (debut * facteur, (fin * facteur).max(40.0));
    let (start, end) = brouillard_absolu(weather_type, grade, start, end);
    let couleur = match teinte {
        Some((t, poids)) => fog_color.mix(&t, poids),
        None => fog_color,
    };
    (start, end, couleur)
}

/// Re-centre le dôme céleste et le soleil sur la caméra
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn follow_camera_sky_system(
    camera_q: Query<&Transform, (With<Camera3d>, With<crate::split_screen::PrimaryCamera>, Without<SkyDome>, Without<Sun>)>,
    mut dome_q: Query<&mut Transform, (With<SkyDome>, Without<Sun>, Without<Camera3d>)>,
    mut sun_q: Query<(&mut Transform, &Sun), (Without<SkyDome>, Without<Camera3d>)>,
) {
    let Some(cam_transform) = camera_q.iter().next() else {
        return;
    };
    if let Some(mut dome_transform) = dome_q.iter_mut().next() {
        dome_transform.translation = cam_transform.translation;
    }
    if let Some((mut sun_transform, sun)) = sun_q.iter_mut().next() {
        sun_transform.translation = cam_transform.translation + sun.direction * SUN_DISTANCE;
    }
}

/// TSK-764 (diagnostic, `QUEST3D_DIAG_GROS_MAILLAGES=1`) : journalise toutes les 3 s les entites a maillage dont
/// l'emprise monde depasse 60 unites (la « sphere » / « dome » signalee aux points d'arrivee), avec leur
/// position, leur taille, leur type de materiau et leurs ancetres, pour identifier l'objet.
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn diag_gros_maillages_system(
    time: Res<Time>,
    mut dernier: Local<f32>,
    q: Query<(Entity, &GlobalTransform, &bevy::camera::primitives::Aabb, Option<&Name>, Option<&ChildOf>, Has<SkyDome>, Has<Sun>, Has<MeshMaterial3d<StandardMaterial>>, &Mesh3d, &InheritedVisibility), With<Mesh3d>>,
    cam: Query<&GlobalTransform, (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
) {
    if quest3d_plateforme::env::var_os("QUEST3D_DIAG_GROS_MAILLAGES").is_none() {
        return;
    }
    if time.elapsed_secs() - *dernier < 3.0 {
        return;
    }
    *dernier = time.elapsed_secs();
    let cam_pos = cam.iter().next().map(|c| c.translation()).unwrap_or(Vec3::ZERO);
    for (e, gt, aabb, nom, parent, ciel, soleil, standard, maillage, visible) in &q {
        let (scale, _, pos) = gt.to_scale_rotation_translation();
        let demi = Vec3::from(aabb.half_extents) * scale;
        let taille = demi.max_element() * 2.0;
        if taille < 60.0 || ciel || !visible.get() {
            continue;
        }
        info!(
            "[diag-gros] {e:?} nom={:?} taille={taille:.0} pos=({:.0},{:.0},{:.0}) dist_camera={:.0} soleil={soleil} materiau_standard={standard} maillage={:?} parent={:?}",
            nom.map(|n| n.as_str()), pos.x, pos.y, pos.z, pos.distance(cam_pos), maillage.0.id(), parent.map(|p| p.parent())
        );
    }
}


/// TSK-764 (diagnostic, meme variable) : position de l'avatar et premieres surfaces touchees par un rayon
/// vertical vers le bas, pour savoir si le joueur est sur un sol de WMO ou sur le terrain sous la ville.
pub fn diag_sol_avatar_system(
    time: Res<Time>,
    mut dernier: Local<f32>,
    avatar: Query<&GlobalTransform, With<crate::camera_follow::Avatar>>,
    spatial: avian3d::prelude::SpatialQuery,
    noms: Query<(Option<&Name>, Option<&ChildOf>)>,
) {
    if quest3d_plateforme::env::var_os("QUEST3D_DIAG_GROS_MAILLAGES").is_none() || time.elapsed_secs() - *dernier < 2.0 {
        return;
    }
    *dernier = time.elapsed_secs();
    let Some(gt) = avatar.iter().next() else { return };
    let p = gt.translation();
    let mut origine = p + Vec3::Y * 0.5;
    let mut hits = Vec::new();
    for _ in 0..5 {
        let Some(h) = spatial.cast_ray(origine, Dir3::NEG_Y, 2000.0, true, &avian3d::prelude::SpatialQueryFilter::default()) else { break };
        let y = origine.y - h.distance;
        let (n, parent) = noms.get(h.entity).map(|(n, p)| (n.map(|n| n.to_string()), p.map(|p| p.parent()))).unwrap_or((None, None));
        hits.push(format!("y={y:.1} {:?} nom={n:?} parent={parent:?}", h.entity));
        origine = Vec3::new(origine.x, y - 0.05, origine.z);
    }
    info!("[diag-sol] avatar y(bevy)={:.1} x={:.1} z={:.1} ; rayons vers le bas: {}", p.y, p.x, p.z, hits.join(" | "));
}

/// TSK-764 (diagnostic, meme variable) : maillages visibles a moins de 40 unites de la camera, quelle que soit
/// leur taille, avec le WMO et le groupe d'origine (ancetres `WmoInstance` / `WmoGroupEntity`).
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn diag_proches_system(
    time: Res<Time>,
    mut dernier: Local<f32>,
    cam: Query<&GlobalTransform, (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    q: Query<(&GlobalTransform, &bevy::camera::primitives::Aabb, &InheritedVisibility, Option<&MeshMaterial3d<StandardMaterial>>, Entity), With<Mesh3d>>,
    materiaux: Res<Assets<StandardMaterial>>,
    images: Res<Assets<Image>>,
    parents: Query<&ChildOf>,
    instances: Query<&crate::wmo_loader::WmoInstance>,
    groupes: Query<&crate::wmo_loader::WmoGroupEntity>,
    noms: Query<&Name>,
) {
    // TSK-1265 : la valeur de la variable, si c'est un nombre, est la taille minimale (4 par defaut).
    let Some(seuil) = quest3d_plateforme::env::var("QUEST3D_DIAG_GROS_MAILLAGES").ok().map(|v| v.parse::<f32>().unwrap_or(4.0)) else { return };
    if time.elapsed_secs() - *dernier < 3.0 {
        return;
    }
    *dernier = time.elapsed_secs();
    let Some(c) = cam.iter().next().map(|c| c.translation()) else { return };
    for (gt, aabb, vis, standard, e) in &q {
        if !vis.get() {
            continue;
        }
        let centre = gt.transform_point(Vec3::from(aabb.center));
        let d = centre.distance(c);
        let (scale, _, _) = gt.to_scale_rotation_translation();
        let taille = (Vec3::from(aabb.half_extents) * scale).max_element() * 2.0;
        if d > 200.0 || taille < seuil {
            continue;
        }
        let (mut wmo, mut groupe) = (None, None);
        let mut cur = e;
        let mut m2 = noms.get(e).ok().map(|n| n.to_string());
        while let Ok(p) = parents.get(cur) {
            cur = p.parent();
            if m2.is_none() { m2 = noms.get(cur).ok().map(|n| n.to_string()); }
            if wmo.is_none() { wmo = instances.get(cur).ok().map(|i| i.model_path.clone()); }
            if groupe.is_none() { groupe = groupes.get(cur).ok().map(|g| format!("{}#{}", g.name, g.group_index)); }
        }
        let mat = standard.and_then(|m| materiaux.get(&m.0)).map(|m| {
            let tex = m.base_color_texture.as_ref().map(|h| (h.id(), images.get(h).map(|i| (i.width(), i.height()))));
            format!("texture={tex:?} couleur={:?} unlit={} cull={:?} alpha={:?}", m.base_color.to_srgba().to_f32_array(), m.unlit, m.cull_mode, m.alpha_mode)
        });
        info!("[diag-proche] {e:?} d={d:.0} taille={taille:.0} centre=({:.0},{:.0},{:.0}) m2={m2:?} wmo={wmo:?} groupe={groupe:?} mat={mat:?}", centre.x, centre.y, centre.z);
    }
}

/// TSK-764 (diagnostic, meme variable) : autour de la flamme (`FlamePart`) la plus proche de la camera,
/// liste tous les maillages a moins de 25 unites (visibles ou non), avec taille, materiau et origine.
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn diag_autour_du_feu_system(
    time: Res<Time>,
    mut dernier: Local<f32>,
    cam: Query<&GlobalTransform, (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    feux: Query<(Entity, &GlobalTransform), With<crate::light_fx::FlamePart>>,
    q: Query<(Entity, &GlobalTransform, &bevy::camera::primitives::Aabb, &InheritedVisibility, Has<MeshMaterial3d<StandardMaterial>>, Has<crate::light_fx::FlamePart>), With<Mesh3d>>,
    parents: Query<&ChildOf>,
    instances: Query<&crate::wmo_loader::WmoInstance>,
    groupes: Query<&crate::wmo_loader::WmoGroupEntity>,
    noms: Query<&Name>,
) {
    if quest3d_plateforme::env::var_os("QUEST3D_DIAG_GROS_MAILLAGES").is_none() || time.elapsed_secs() - *dernier < 5.0 {
        return;
    }
    let Some(c) = cam.iter().next().map(|c| c.translation()) else { return };
    let Some((fe, fgt)) = feux.iter().min_by(|a, b| a.1.translation().distance(c).total_cmp(&b.1.translation().distance(c))) else { return };
    *dernier = time.elapsed_secs();
    let fp = fgt.translation();
    info!("[diag-feu] feu {fe:?} en ({:.0},{:.0},{:.0}) a {:.0} de la camera", fp.x, fp.y, fp.z, fp.distance(c));
    for (e, gt, aabb, vis, standard, flamme) in &q {
        let centre = gt.transform_point(Vec3::from(aabb.center));
        if centre.distance(fp) > 25.0 {
            continue;
        }
        let (scale, _, _) = gt.to_scale_rotation_translation();
        let taille = (Vec3::from(aabb.half_extents) * scale).max_element() * 2.0;
        let (mut wmo, mut groupe, mut cur) = (None, None, e);
        let mut m2 = noms.get(e).ok().map(|n| n.to_string());
        while let Ok(p) = parents.get(cur) {
            cur = p.parent();
            if m2.is_none() { m2 = noms.get(cur).ok().map(|n| n.to_string()); }
            if wmo.is_none() { wmo = instances.get(cur).ok().map(|i| i.model_path.clone()); }
            if groupe.is_none() { groupe = groupes.get(cur).ok().map(|g| format!("{}#{}", g.name, g.group_index)); }
        }
        info!("[diag-feu]   {e:?} d_feu={:.1} taille={taille:.1} visible={} standard={standard} flamme={flamme} m2={m2:?} wmo={wmo:?} groupe={groupe:?}", centre.distance(fp), vis.get());
    }
}

/// TSK-764 (essai) : `QUEST3D_MASQUER=terrain` cache les maillages de terrain ; `QUEST3D_MASQUER=m2` cache tous les
/// maillages hors terrain, WMO, eau, ciel et soleil (doodads M2, personnages, creatures).
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn diag_masquer_system(
    mut trame: Local<u32>,
    mut q: Query<(Entity, &mut Visibility, Has<MeshMaterial3d<quest3d_monde::TerrainMaterial>>, Has<MeshMaterial3d<crate::water::WaterMaterial>>, Has<SkyDome>, Has<Sun>), With<Mesh3d>>,
    parents: Query<&ChildOf>,
    instances: Query<(), With<crate::wmo_loader::WmoInstance>>,
    noms: Query<&Name>,
) {
    let Ok(mode) = quest3d_plateforme::env::var("QUEST3D_MASQUER") else { return };
    *trame += 1;
    if !(*trame).is_multiple_of(10) {
        return;
    }
    for (e, mut vis, terrain, eau, ciel, soleil) in &mut q {
        let cacher = match mode.as_str() {
            "terrain" => terrain,
            // Emetteurs de particules rendus en maillage plein (necessite QUEST3D_DIAG_GROS_MAILLAGES=1 pour les noms).
            "emetteurs" => {
                let (mut cur, mut trouve) = (e, false);
                while let Ok(p) = parents.get(cur) {
                    cur = p.parent();
                    if let Ok(n) = noms.get(cur) {
                        let n = n.as_str().to_ascii_uppercase();
                        trouve = n.contains("SMOKEEMITTER") || n.contains("FLOATINGEMBERS");
                        break;
                    }
                }
                trouve
            }
            "m2" => {
                if terrain || eau || ciel || soleil {
                    false
                } else {
                    let (mut cur, mut dans_wmo) = (e, false);
                    while let Ok(p) = parents.get(cur) {
                        cur = p.parent();
                        if instances.contains(cur) { dans_wmo = true; break; }
                    }
                    !dans_wmo
                }
            }
            _ => false,
        };
        if cacher && *vis != Visibility::Hidden {
            *vis = Visibility::Hidden;
        }
    }
}

/// TSK-764 (diagnostic, meme variable) : position MONDE du de du ciel contre celle de la camera, chaque seconde.
/// Une distance non nulle (ou un de cache/decale a l'arrivee) expliquerait une « sphere » vue de l'exterieur.
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn diag_de_ciel_system(
    time: Res<Time>,
    mut dernier: Local<f32>,
    de: Query<(&GlobalTransform, &Transform, &InheritedVisibility, Option<&ChildOf>), With<SkyDome>>,
    cam: Query<(&GlobalTransform, &Transform), (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
) {
    if quest3d_plateforme::env::var_os("QUEST3D_DIAG_GROS_MAILLAGES").is_none() || time.elapsed_secs() - *dernier < 1.0 {
        return;
    }
    *dernier = time.elapsed_secs();
    let (Some((dg, dl, vis, parent)), Some((cg, cl))) = (de.iter().next(), cam.iter().next()) else { return };
    let (d, c) = (dg.translation(), cg.translation());
    info!(
        "[diag-de] distance_de_camera={:.1} de_monde=({:.0},{:.0},{:.0}) camera_monde=({:.0},{:.0},{:.0}) de_local=({:.0},{:.0},{:.0}) camera_locale=({:.0},{:.0},{:.0}) visible={} parent_de={}",
        d.distance(c), d.x, d.y, d.z, c.x, c.y, c.z, dl.translation.x, dl.translation.y, dl.translation.z,
        cl.translation.x, cl.translation.y, cl.translation.z, vis.get(), parent.is_some()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_game_time_state_defaults() {
        let gt = GameTimeState::default();
        assert!(gt.enabled);
        assert!(!gt.paused);
        assert_eq!(gt.time_speed, 1.0);
        assert_eq!(gt.time_of_day_secs, 14.0 * 3600.0);
    }

    #[test]
    fn test_weather_settings_defaults_and_override() {
        let ws = WeatherSettings::default();
        assert!(ws.particles_enabled);
        assert!(!ws.manual_override);
        assert_eq!(ws.manual_type, WEATHER_TYPE_FINE);
        assert_eq!(ws.manual_grade, 0.0);
    }

    #[test]
    fn l_etat_meteo_du_serveur_donne_le_type_affiche() {
        assert_eq!(type_depuis_etat_du_serveur(0), WEATHER_TYPE_FINE);
        assert_eq!(type_depuis_etat_du_serveur(5), WEATHER_TYPE_HEAVY_RAIN); // `.wchange 1 1` sur TrinityCore 4.4 (TSK-1322 : pluie battante)
        assert_eq!(type_depuis_etat_du_serveur(4), WEATHER_TYPE_RAIN);
        assert_eq!(type_depuis_etat_du_serveur(8), WEATHER_TYPE_BLIZZARD);
        assert_eq!(type_depuis_etat_du_serveur(41), WEATHER_TYPE_SANDSTORM);
        assert_eq!(type_depuis_etat_du_serveur(7), WEATHER_TYPE_SNOW);
        assert_eq!(type_depuis_etat_du_serveur(86), WEATHER_TYPE_STORM);
        assert_eq!(type_depuis_etat_du_serveur(1), WEATHER_TYPE_FOG);
        assert_eq!(type_depuis_etat_du_serveur(0), WEATHER_TYPE_FINE);
    }

    #[test]
    fn test_cloud_settings_defaults() {
        let cs = CloudSettings::default();
        assert!(cs.enabled);
        assert_eq!(cs.density, 0.65);
        assert_eq!(cs.wind_speed, 1.0);
        assert_eq!(cs.wind_offset, 0.0);
        assert_eq!(cs.vent_de_la_meteo, 1.0);
    }

    /// TSK-782 : beau temps = nuages de base qui derivent lentement ; orage = ciel couvert, sombre, vent x6 ;
    /// a intensite nulle, tout type de meteo rend le beau temps.
    #[test]
    fn tsk782_nuages_pilotes_par_la_meteo() {
        let beau = nuages_de_la_meteo(WEATHER_TYPE_FINE, 1.0, 0.65);
        assert_eq!(beau, NuagesDeLaMeteo { couverture: 0.65, vent: 1.0, sombre: 0.0 });
        let orage = nuages_de_la_meteo(WEATHER_TYPE_STORM, 1.0, 0.65);
        assert_eq!(orage.couverture, 1.0);
        assert_eq!(orage.vent, 6.0);
        assert!(orage.sombre > 0.5);
        let pluie = nuages_de_la_meteo(WEATHER_TYPE_RAIN, 1.0, 0.65);
        assert!(pluie.vent > 1.0 && pluie.vent < orage.vent && pluie.couverture > 0.65);
        for t in [WEATHER_TYPE_RAIN, WEATHER_TYPE_STORM, WEATHER_TYPE_SNOW, WEATHER_TYPE_FOG, WEATHER_TYPE_SANDSTORM] {
            assert_eq!(nuages_de_la_meteo(t, 0.0, 0.65), beau, "type {t} a intensite nulle");
            let mi = nuages_de_la_meteo(t, 0.5, 0.65);
            let plein = nuages_de_la_meteo(t, 1.0, 0.65);
            assert!(mi.couverture <= plein.couverture && mi.sombre <= plein.sombre, "type {t} monotone");
        }
        // Une couverture de base deja forte n'est jamais reduite par la meteo.
        assert_eq!(nuages_de_la_meteo(WEATHER_TYPE_SANDSTORM, 1.0, 0.9).couverture, 0.9);
    }

    /// TSK-782 : `sky.wesl` se valide (naga, WGSL) une fois les imports Bevy remplaces par des
    /// equivalents minimaux ; l'uniforme a la meme taille que `SkyMaterial` (9 vec4).
    #[test]
    fn tsk782_le_shader_du_ciel_se_valide() {
        let source = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/shaders/sky.wesl")).unwrap();
        let corps: String = source
            .lines()
            .filter(|l| !l.trim_start().starts_with("import "))
            .collect::<Vec<_>>()
            .join("\n")
            .replace("constants::MATERIAL_BIND_GROUP", "3");
        let wgsl = format!(
            "struct VertexOutput {{ @builtin(position) position: vec4<f32>, @location(0) world_position: vec4<f32> }}\n\
             struct View {{ world_position: vec3<f32> }}\n\
             @group(0) @binding(0) var<uniform> view: View;\n{corps}"
        );
        let module = naga::front::wgsl::parse_str(&wgsl).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&wgsl)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{e:?}"));
        let (_, t) = module.types.iter().find(|(_, t)| t.name.as_deref() == Some("SkyMaterial")).expect("SkyMaterial");
        match &t.inner {
            naga::TypeInner::Struct { members, span } => {
                assert_eq!(members.len(), 9);
                assert_eq!(*span as usize, std::mem::size_of::<Vec4>() * 9);
            }
            autre => panic!("{autre:?}"),
        }
    }

    /// TSK-782 : le vent rejoint sa cible sans saut et sans la depasser.
    #[test]
    fn tsk782_le_vent_se_lisse() {
        let mut v = 1.0;
        let mut precedente = v;
        for _ in 0..600 {
            v = lisser_le_vent(v, 6.0, 1.0 / 60.0);
            assert!(v >= precedente && v <= 6.0 && v - precedente < 0.1);
            precedente = v;
        }
        assert!((v - 6.0).abs() < 0.01, "apres 10 s : {v}");
        assert_eq!(lisser_le_vent(2.0, 2.0, 0.1), 2.0);
    }

    #[test]
    fn test_wing_mesh_generation() {
        let left_wing = create_wing_mesh(true);
        assert_eq!(left_wing.count_vertices(), 6);
        let right_wing = create_wing_mesh(false);
        assert_eq!(right_wing.count_vertices(), 6);
        let body = create_bird_body_mesh();
        assert_eq!(body.count_vertices(), 6);
    }
}
