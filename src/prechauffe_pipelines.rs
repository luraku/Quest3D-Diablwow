//! TSK-906 -- prechauffe des pipelines de rendu. Bevy compile un pipeline a la premiere
//! apparition d'une combinaison (materiau, mode alpha, eclairage, faces) : le premier M2 additif
//! ou le premier vitrail multiplicatif d'une zone coute un a-coup. Pendant l'ecran de chargement,
//! un petit cube par variante de `StandardMaterial` est pose devant la camera principale (les
//! ombres comprises) : les pipelines existent avant le jeu.
//!
//! TSK-1326 : la prechauffe couvre aussi les materiaux maison (feuillage, flammes, UV animees) dans
//! leurs modes alpha, et les effets GPU qui n'apparaissent qu'en cours de partie (meteo, fumee des
//! decors, sorts de `HanabiVfxAssets`) ; tout reste pose jusqu'a la fin du chargement (la compilation
//! des pipelines est asynchrone : quatre trames ne suffisaient pas toujours), cache sous l'ecran de
//! chargement, puis retire a la sortie de `Loading`.

use bevy::prelude::*;
use bevy::render::render_resource::Face;

use crate::AppState;

#[derive(Component)]
pub struct TemoinDePrechauffe;

#[derive(Resource, Default)]
pub struct Prechauffe {
    pub posee: bool,
    pub trames_restantes: u8,
}

/// Les variantes que `build_standard_material_with_flags` (M2) et `get_or_create_material` (WMO)
/// produisent : mode alpha x eclairage x faces.
pub fn variantes() -> Vec<StandardMaterial> {
    let mut v = Vec::new();
    for alpha_mode in [AlphaMode::Opaque, AlphaMode::Mask(0.5), AlphaMode::Blend, AlphaMode::Add, AlphaMode::Multiply] {
        for unlit in [false, true] {
            for cull_mode in [Some(Face::Back), None] {
                v.push(StandardMaterial {
                    base_color: Color::WHITE,
                    perceptual_roughness: 0.85,
                    reflectance: 0.15,
                    alpha_mode,
                    unlit,
                    cull_mode,
                    double_sided: cull_mode.is_none(),
                    ..Default::default()
                });
            }
        }
    }
    v
}

/// TSK-1326 : modes alpha des materiaux maison prechauffes (ceux que produisent les decors).
pub fn modes_des_materiaux_maison() -> [AlphaMode; 4] {
    [AlphaMode::Opaque, AlphaMode::Mask(0.5), AlphaMode::Blend, AlphaMode::Add]
}

/// Les materiaux de la prechauffe, rangees par sorte.
#[derive(bevy::ecs::system::SystemParam)]
pub struct MateriauxDePrechauffe<'w> {
    standards: ResMut<'w, Assets<StandardMaterial>>,
    feuillages: ResMut<'w, Assets<crate::foliage::FoliageMaterial>>,
    flammes: ResMut<'w, Assets<crate::light_fx::FlameMaterial>>,
    uv: ResMut<'w, Assets<crate::uv_animees::MateriauUvAnime>>,
}

/// Pose les temoins devant la camera principale des qu'elle existe, pendant `Loading`.
pub fn poser_les_temoins_system(
    mut commands: Commands,
    mut etat: ResMut<Prechauffe>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materiaux: MateriauxDePrechauffe,
    effets: Option<Res<crate::particle_vfx::HanabiVfxAssets>>,
    meteo: Option<Res<quest3d_vfx::meteo::MeteoGpuAssets>>,
    camera: Query<Entity, (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
) {
    if etat.posee {
        return;
    }
    let Ok(camera) = camera.single() else { return };
    let maillage = meshes.add(Cuboid::new(0.02, 0.02, 0.02));
    let mut n = 0usize;
    let poser = |commands: &mut Commands, composants: (Mesh3d, Transform)| -> Entity {
        let e = commands.spawn((composants, TemoinDePrechauffe)).id();
        commands.entity(camera).add_child(e);
        e
    };
    let place = |i: usize, rangee: f32| Transform::from_xyz((i as f32 - 10.0) * 0.03, rangee, -2.0);
    // Materiaux standard (TSK-906).
    for (i, m) in variantes().into_iter().enumerate() {
        let e = poser(&mut commands, (Mesh3d(maillage.clone()), place(i, -0.30)));
        commands.entity(e).insert(MeshMaterial3d(materiaux.standards.add(m)));
        n += 1;
    }
    // TSK-1326 : materiaux maison (feuillage au vent, flammes, UV animees), par mode alpha.
    for (i, alpha_mode) in modes_des_materiaux_maison().into_iter().enumerate() {
        let base = StandardMaterial { alpha_mode, perceptual_roughness: 0.85, reflectance: 0.15, ..default() };
        let e = poser(&mut commands, (Mesh3d(maillage.clone()), place(i, -0.33)));
        commands.entity(e).insert(MeshMaterial3d(materiaux.feuillages.add(crate::foliage::FoliageMaterial { base: base.clone(), extension: crate::foliage::FoliageWindExtension {} })));
        let e = poser(&mut commands, (Mesh3d(maillage.clone()), place(i + 4, -0.33)));
        commands.entity(e).insert((
            MeshMaterial3d(materiaux.flammes.add(crate::light_fx::FlameMaterial { base: StandardMaterial { unlit: true, ..base.clone() }, extension: crate::light_fx::FlameFlickerExtension { scintillement: 1 } })),
            bevy::mesh::MeshTag::new(0),
        ));
        let mut uv = base.clone();
        uv.opaque_render_method = bevy::material::OpaqueRendererMethod::Forward;
        let e = poser(&mut commands, (Mesh3d(maillage.clone()), place(i + 8, -0.33)));
        commands.entity(e).insert(MeshMaterial3d(materiaux.uv.add(crate::uv_animees::MateriauUvAnime { base: uv, extension: crate::uv_animees::UvAnimeExtension { pistes: Default::default() } })));
        n += 3;
    }
    // TSK-1326 : effets GPU (sorts, fumee des decors, meteo), simules et dessines sous l'ecran de chargement.
    let mut effets_poses = 0usize;
    if let Some(fx) = effets.as_deref().filter(|_| prechauffer_les_effets_gpu()) {
        let effet = |commands: &mut Commands, h: Handle<bevy_hanabi::EffectAsset>, i: usize| {
            let e = commands
                .spawn((Transform::from_xyz((i as f32 - 12.0) * 0.5, -1.0, -6.0), bevy_hanabi::ParticleEffect::new(h), bevy_hanabi::EffectMaterial { images: vec![fx.round_mask()] }, TemoinDePrechauffe))
                .id();
            commands.entity(camera).add_child(e);
        };
        for (i, kind) in crate::particle_vfx::ALL_KINDS.iter().enumerate() {
            effet(&mut commands, fx.handle(*kind), i);
            effets_poses += 1;
        }
        for (i, kind) in [crate::particle_vfx::ParticleEffectKind::Smoke, crate::particle_vfx::ParticleEffectKind::Steam].into_iter().enumerate() {
            if let Some(h) = fx.effet_de_decor(kind) {
                effet(&mut commands, h, 13 + i);
                effets_poses += 1;
            }
        }
        if let Some(m) = meteo.as_deref() {
            for (i, e) in quest3d_vfx::meteo::EffetMeteo::TOUS.into_iter().enumerate() {
                effet(&mut commands, m.effet(e), 15 + i);
                effets_poses += 1;
            }
        }
    }
    etat.posee = true;
    etat.trames_restantes = 4;
    info!("[prechauffe] {n} materiaux et {effets_poses} effets GPU poses devant la camera (retires a la fin du chargement)");
}

/// TSK-1107 : les effets GPU (23 effets Hanabi : tampons de particules, simulation et compilation des
/// pipelines de calcul) sont-ils prechauffes pendant le chargement ? Non sous Android, ou ils s'ajoutent
/// au pic de memoire du chargement du monde (le premier sort d'un genre coute alors un a-coup) ; oui
/// ailleurs. `QUEST3D_PRECHAUFFE_EFFETS=1` ou `0` l'impose.
pub fn prechauffer_les_effets_gpu() -> bool {
    effets_gpu_depuis(quest3d_plateforme::env::var("QUEST3D_PRECHAUFFE_EFFETS").ok().as_deref(), cfg!(target_os = "android"))
}

fn effets_gpu_depuis(variable: Option<&str>, mobile: bool) -> bool {
    match variable {
        Some("0") => false,
        Some(_) => true,
        None => !mobile,
    }
}

/// TSK-1326 : retire les temoins a la sortie du chargement (avant : apres quatre trames, parfois avant que
/// la compilation asynchrone des pipelines ne soit finie).
pub fn retirer_les_temoins_system(mut commands: Commands, temoins: Query<Entity, With<TemoinDePrechauffe>>) {
    let n = temoins.iter().count();
    for e in &temoins {
        commands.entity(e).despawn();
    }
    if n > 0 {
        info!("[prechauffe] {n} temoins retires (fin du chargement)");
    }
}

pub struct PrechauffePipelinesPlugin;

impl Plugin for PrechauffePipelinesPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Prechauffe>()
            .add_systems(OnEnter(AppState::Loading), |mut e: ResMut<Prechauffe>| *e = Prechauffe::default())
            .add_systems(Update, poser_les_temoins_system.run_if(in_state(AppState::Loading)))
            .add_systems(OnExit(AppState::Loading), retirer_les_temoins_system);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-1326 : les modes alpha des materiaux maison sont distincts et couvrent opaque, masque, melange,
    /// additif ; chaque effet GPU connu (sorts, decors, meteo) a sa place dans la prechauffe.
    #[test]
    fn la_prechauffe_couvre_les_materiaux_maison_et_les_effets_gpu() {
        let modes = modes_des_materiaux_maison();
        let mut cles: Vec<String> = modes.iter().map(|m| format!("{m:?}")).collect();
        cles.dedup();
        assert_eq!(cles.len(), 4);
        assert_eq!(crate::particle_vfx::ALL_KINDS.len(), 13);
        assert_eq!(quest3d_vfx::meteo::EffetMeteo::TOUS.len(), 8);
    }

    #[test]
    fn tsk1107_pas_d_effets_gpu_prechauffes_sous_android_sauf_demande() {
        assert!(effets_gpu_depuis(None, false));
        assert!(!effets_gpu_depuis(None, true));
        assert!(effets_gpu_depuis(Some("1"), true));
        assert!(!effets_gpu_depuis(Some("0"), false));
    }

    /// TSK-1326 : les temoins restent jusqu'a la sortie du chargement, puis disparaissent tous.
    #[test]
    fn les_temoins_restent_jusqu_a_la_fin_du_chargement() {
        let mut app = App::new();
        app.add_plugins((bevy::asset::AssetPlugin::default(), bevy::state::app::StatesPlugin))
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_asset::<crate::foliage::FoliageMaterial>()
            .init_asset::<crate::light_fx::FlameMaterial>()
            .init_asset::<crate::uv_animees::MateriauUvAnime>()
            .init_state::<AppState>()
            .add_plugins(PrechauffePipelinesPlugin);
        app.world_mut().resource_mut::<NextState<AppState>>().set(AppState::Loading);
        app.update();
        let a = app.world_mut().spawn(TemoinDePrechauffe).id();
        for _ in 0..10 {
            app.update();
        }
        assert!(app.world().get_entity(a).is_ok(), "pendant le chargement : encore la");
        app.world_mut().resource_mut::<NextState<AppState>>().set(AppState::InGame);
        app.update();
        assert!(app.world().get_entity(a).is_err(), "sortie du chargement : retire");
    }

    #[test]
    fn vingt_variantes_distinctes() {
        let v = variantes();
        assert_eq!(v.len(), 20);
        let mut cles: Vec<String> = v.iter().map(|m| format!("{:?}/{}/{:?}", m.alpha_mode, m.unlit, m.cull_mode)).collect();
        cles.sort();
        cles.dedup();
        assert_eq!(cles.len(), 20);
    }
}
