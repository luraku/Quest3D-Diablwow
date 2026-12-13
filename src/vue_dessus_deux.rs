//! TSK-1447 (etape E7 de TSK-1439, decision 7 de DEC-050) : vue du dessus a deux joueurs en ecran partage,
//! camera commune facon Diablo III sur console (`quest3d_vue_dessus::deux`).
//!
//! - `commune_system` decide de la camera commune (vue du dessus en vigueur, ecran partage, joueur 2 en jeu sur
//!   la meme carte, ecart sous le repli), retient le joueur 1 a la laisse et pose le centre lu par
//!   `vue_dessus::camera_system` ;
//! - `laisse_du_joueur_2_system` rend le stick du joueur 2 relatif a l'ecran (lacet du dessus) et le retient a la
//!   laisse ;
//! - `cameras_communes_system` pose la camera du joueur 2 sur celle du joueur 1 et donne a chacune la moitie de
//!   l'image commune (`SubCameraView`) ; les viewports et les interfaces de l'ecran partage ne bougent pas ;
//! - `format_commun_system` (PostUpdate) donne aux deux projections le format de la fenetre entiere, pour que le
//!   tri par frustum et les cascades d'ombres couvrent toute la moitie (Bevy les calcule sans la sous-vue).
//!
//! Hors camera commune, aucun de ces systemes ne touche a rien : l'ecran partage normal reste sans laisse.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use quest3d_vue_dessus::camera::LACET;
use quest3d_vue_dessus::deux::{self, VueCommune};
use quest3d_vue_dessus::VueDessus;

use crate::camera_follow::{follow_camera_system, Avatar, FollowCamera};
use crate::ecran_partage::{CameraJoueur2, EcranPartage, EntreesJoueur2, VueCouranteDuJoueur2, VueJoueur2};
use crate::sessions::AvatarSecondaire;

pub struct DeuxJoueursDuDessusPlugin;

impl Plugin for DeuxJoueursDuDessusPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<VueCommune>()
            .add_systems(
                Update,
                (
                    commune_system.after(follow_camera_system).before(crate::vue_dessus::camera_system),
                    laisse_du_joueur_2_system
                        .after(crate::ecran_partage::suivre_l_avatar_2_system)
                        .before(crate::ecran_partage::deplacer_l_avatar_2_system),
                    cameras_communes_system.after(crate::vue_dessus::camera_system).after(crate::ecran_partage::suivre_l_avatar_2_system),
                )
                    .run_if(in_state(crate::AppState::InGame)),
            )
            .add_systems(
                PostUpdate,
                format_commun_system
                    .after(bevy::camera::CameraUpdateSystems)
                    .before(bevy::camera::visibility::VisibilitySystems::UpdateFrusta)
                    .before(bevy::light::SimulationLightSystems::UpdateDirectionalLightCascades),
            )
            .add_systems(OnExit(crate::AppState::InGame), |mut c: ResMut<VueCommune>| *c = VueCommune::default());
    }
}

/// Camera commune voulue a cette image ; le joueur 1 est retenu a la laisse.
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // systeme Bevy (parametres et filtres)
pub(crate) fn commune_system(
    vue: Res<VueDessus>,
    ecran: Option<Res<EcranPartage>>,
    vue_2: Option<Res<VueCouranteDuJoueur2>>,
    carte_2: Option<Res<crate::carte_2::CarteDuJoueur2>>,
    cameras_2: Query<(), With<CameraJoueur2>>,
    mut avatar_1: Query<&mut Transform, (With<Avatar>, Without<AvatarSecondaire>)>,
    avatar_2: Query<&Transform, (With<AvatarSecondaire>, Without<Avatar>)>,
    mut commune: ResMut<VueCommune>,
) {
    let possible = vue.en_vigueur()
        && ecran.is_some_and(|e| e.actif)
        && !cameras_2.is_empty()
        && vue_2.is_some_and(|v| v.0 == Some(VueJoueur2::Jeu))
        && carte_2.is_none_or(|c| c.carte().is_none());
    let paire = avatar_1.single_mut().ok().zip(avatar_2.iter().next());
    let (Some((mut a1, a2)), true) = (paire, possible) else {
        if commune.active {
            info!("[vue dessus] camera commune quittee (ecran partage normal)");
            *commune = VueCommune::default();
        }
        return;
    };
    let ecart = deux::ecart(a1.translation, a2.translation);
    let active = deux::commune_voulue(commune.active, true, ecart);
    if active != commune.active {
        info!("[vue dessus] camera commune {} (ecart {ecart:.1} yd)", if active { "posee" } else { "quittee, ecart de repli" });
    }
    if !active {
        if commune.active {
            *commune = VueCommune::default();
        }
        return;
    }
    let retenu = deux::retenir(a1.translation, a2.translation);
    if retenu != a1.translation {
        a1.translation = retenu;
    }
    *commune = VueCommune { active: true, centre: deux::centre(a1.translation, a2.translation), ecart: deux::ecart(a1.translation, a2.translation) };
}

/// Joueur 2 sous la camera commune : stick gauche relatif a l'ecran (lacet du dessus, le stick droit ne tourne
/// plus rien) et retenu a la laisse du joueur 1.
fn laisse_du_joueur_2_system(
    commune: Res<VueCommune>,
    entrees: Option<ResMut<EntreesJoueur2>>,
    mut cameras: Query<&mut CameraJoueur2>,
    avatar_1: Query<&Transform, (With<Avatar>, Without<AvatarSecondaire>)>,
    avatar_2: Query<&Transform, (With<AvatarSecondaire>, Without<Avatar>)>,
) {
    if !commune.active {
        return;
    }
    for mut c in &mut cameras {
        if c.yaw != LACET {
            c.yaw = LACET;
        }
    }
    let (Some(mut entrees), Ok(a1), Some(a2)) = (entrees, avatar_1.single(), avatar_2.iter().next()) else { return };
    let stick = entrees.stick_gauche;
    let retenu = stick_retenu(stick, a2.translation, a1.translation);
    if retenu != stick {
        entrees.stick_gauche = retenu;
    }
}

/// Le stick (relatif a l'ecran, lacet du dessus) prive de sa part qui eloigne `pos` de `autre` a la laisse.
fn stick_retenu(stick: Vec2, pos: Vec3, autre: Vec3) -> Vec2 {
    let avant = Vec3::new(-LACET.sin(), 0.0, -LACET.cos());
    let droite = Vec3::new(LACET.cos(), 0.0, -LACET.sin());
    let pas = deux::pas_retenu(avant * stick.y + droite * stick.x, pos, autre);
    Vec2::new(pas.dot(droite), pas.dot(avant))
}

/// Camera commune : la camera du joueur 2 prend la pose de celle du joueur 1, et chacune rend sa moitie de
/// l'image commune. Hors camera commune, les sous-vues sont retirees (une fois).
#[allow(clippy::type_complexity)] // systeme Bevy (filtres)
pub(crate) fn cameras_communes_system(
    commune: Res<VueCommune>,
    vue: Res<VueDessus>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut camera_1: Query<(&mut Camera, &Transform), (With<FollowCamera>, Without<CameraJoueur2>)>,
    mut camera_2: Query<(&mut Camera, &mut Transform), (With<CameraJoueur2>, Without<FollowCamera>)>,
) {
    let fenetre = windows.single().ok().map(|w| UVec2::new(w.physical_width(), w.physical_height())).filter(|t| t.x > 0 && t.y > 0);
    let actif = commune.active && vue.en_effet();
    let (Ok((mut c1, t1)), Ok((mut c2, mut t2)), Some(fenetre), true) = (camera_1.single_mut(), camera_2.single_mut(), fenetre, actif) else {
        for mut c in camera_1.iter_mut().map(|(c, _)| c).chain(camera_2.iter_mut().map(|(c, _)| c)) {
            if c.sub_camera_view.is_some() {
                c.sub_camera_view = None;
            }
        }
        return;
    };
    *t2 = *t1;
    let (p1, s1) = crate::ecran_partage::viewport_de(0, fenetre);
    let (p2, s2) = crate::ecran_partage::viewport_de(1, fenetre);
    for (c, p, s) in [(&mut c1, p1, s1), (&mut c2, p2, s2)] {
        let voulu = Some(deux::sous_vue(fenetre, p, s));
        if c.sub_camera_view != voulu {
            c.sub_camera_view = voulu;
        }
    }
}

/// Format de la fenetre entiere pour les projections a sous-vue : Bevy remet celui du viewport (la moitie) et
/// calcule le frustum et les cascades d'ombres sans la sous-vue, ce qui couperait le bord exterieur de chaque
/// moitie. L'image, elle, vient de la sous-vue (format de `full_size`), inchangee.
fn format_commun_system(mut cameras: Query<(&Camera, &mut Projection)>) {
    for (c, mut p) in &mut cameras {
        let Some(sv) = c.sub_camera_view else { continue };
        let format = sv.full_size.x as f32 / sv.full_size.y.max(1) as f32;
        if let Projection::Perspective(pp) = &*p {
            if (pp.aspect_ratio - format).abs() > 1e-4 {
                if let Projection::Perspective(pp) = &mut *p {
                    pp.aspect_ratio = format;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Scene : vue du dessus en vigueur, ecran partage, joueur 2 en jeu sur la meme carte, deux cameras.
    fn app(vue_active: bool, ecran_actif: bool) -> App {
        let mut app = App::new();
        let mut vue = VueDessus::nouvelle(true);
        vue.active = vue_active;
        vue.melange = if vue_active { 1.0 } else { 0.0 };
        app.insert_resource(vue)
            .insert_resource(EcranPartage { actif: ecran_actif })
            .insert_resource(VueCouranteDuJoueur2(Some(VueJoueur2::Jeu)))
            .init_resource::<EntreesJoueur2>()
            .init_resource::<VueCommune>()
            .add_systems(Update, (commune_system, laisse_du_joueur_2_system, cameras_communes_system).chain());
        app.world_mut().spawn((Window { resolution: bevy::window::WindowResolution::new(1920, 1080), ..default() }, PrimaryWindow));
        app.world_mut().spawn((Camera::default(), FollowCamera::default(), Transform::from_xyz(1.0, 40.0, 30.0)));
        app.world_mut().spawn((Camera::default(), CameraJoueur2 { yaw: 1.0, pitch: 0.3, distance: 8.0 }, Transform::default()));
        app
    }

    fn avatars(app: &mut App, p1: Vec3, p2: Vec3) -> (Entity, Entity) {
        let a = app.world_mut().spawn((Avatar, Transform::from_translation(p1))).id();
        let b = app.world_mut().spawn((AvatarSecondaire, Transform::from_translation(p2))).id();
        (a, b)
    }

    fn sous_vues(app: &mut App) -> Vec<Option<bevy::camera::SubCameraView>> {
        let mut q = app.world_mut().query::<&Camera>();
        q.iter(app.world()).map(|c| c.sub_camera_view).collect()
    }

    /// Ecran partage normal (sans vue du dessus) : ni laisse, ni sous-vue, ni stick ou camera 2 touches.
    #[test]
    fn tsk1447_ecran_partage_normal_sans_laisse() {
        let mut app = app(false, true);
        let (a, _) = avatars(&mut app, Vec3::new(100.0, 0.0, 0.0), Vec3::ZERO);
        app.world_mut().resource_mut::<EntreesJoueur2>().stick_gauche = Vec2::new(-1.0, 0.0);
        app.update();
        assert!(!app.world().resource::<VueCommune>().active);
        assert_eq!(app.world().get::<Transform>(a).unwrap().translation.x, 100.0, "pas de laisse");
        assert_eq!(app.world().resource::<EntreesJoueur2>().stick_gauche, Vec2::new(-1.0, 0.0));
        assert!(sous_vues(&mut app).iter().all(Option::is_none));
        let mut q = app.world_mut().query::<&CameraJoueur2>();
        assert_eq!(q.single(app.world()).unwrap().yaw, 1.0, "camera 2 libre");
    }

    /// Jeu a un joueur en vue du dessus : rien de la camera commune.
    #[test]
    fn tsk1447_un_joueur_rien_de_commun() {
        let mut app = app(true, false);
        avatars(&mut app, Vec3::ZERO, Vec3::X);
        app.update();
        assert!(!app.world().resource::<VueCommune>().active);
        assert!(sous_vues(&mut app).iter().all(Option::is_none));
    }

    /// Camera commune : centre, camera 2 sur la camera 1, une moitie de l'image chacune ; laisse des deux cotes ;
    /// repli quand le joueur 2 change de carte.
    #[test]
    fn tsk1447_camera_commune_laisse_et_repli() {
        let mut app = app(true, true);
        let (a, _) = avatars(&mut app, Vec3::new(10.0, 0.0, 0.0), Vec3::ZERO);
        app.update();
        let c = *app.world().resource::<VueCommune>();
        assert!(c.active && (c.centre - Vec3::new(5.0, 0.0, 0.0)).length() < 1e-4 && (c.ecart - 10.0).abs() < 1e-4);
        let mut q = app.world_mut().query_filtered::<&Transform, With<CameraJoueur2>>();
        assert_eq!(q.single(app.world()).unwrap().translation, Vec3::new(1.0, 40.0, 30.0), "camera 2 sur la camera 1");
        let mut sv: Vec<_> = sous_vues(&mut app).into_iter().map(|s| s.unwrap().offset.x).collect();
        sv.sort_by(f32::total_cmp);
        assert_eq!(sv, vec![0.0, 960.0]);
        let mut q = app.world_mut().query::<&CameraJoueur2>();
        assert_eq!(q.single(app.world()).unwrap().yaw, LACET, "stick du joueur 2 relatif a l'ecran");

        // Laisse du joueur 1 (deja commune, ecart sous le repli) : ramene a 30 yd.
        app.world_mut().get_mut::<Transform>(a).unwrap().translation = Vec3::new(40.0, 0.0, 0.0);
        app.update();
        assert!((app.world().get::<Transform>(a).unwrap().translation.x - deux::LAISSE).abs() < 1e-3);
        // Laisse du joueur 2 : a 30 yd a l'ouest du joueur 1, le stick vers l'ouest (gauche) est retenu.
        app.world_mut().get_mut::<Transform>(a).unwrap().translation = Vec3::new(30.0, 0.0, 0.0);
        app.world_mut().resource_mut::<EntreesJoueur2>().stick_gauche = Vec2::new(-1.0, 1.0);
        app.update();
        let s = app.world().resource::<EntreesJoueur2>().stick_gauche;
        assert!(s.x.abs() < 1e-4 && (s.y - 1.0).abs() < 1e-4, "seul le nord reste : {s}");

        // Autre carte : ecran partage normal, sous-vues retirees.
        app.world_mut().resource_mut::<VueCouranteDuJoueur2>().0 = Some(VueJoueur2::AutreCarte(1));
        app.update();
        assert!(!app.world().resource::<VueCommune>().active);
        assert!(sous_vues(&mut app).iter().all(Option::is_none));
    }

    /// Teleportation : au-dela de l'ecart de repli, ecran partage normal, sans laisse ; retour a portee de laisse.
    #[test]
    fn tsk1447_repli_au_dela_de_l_ecart() {
        let mut app = app(true, true);
        let (a, b) = avatars(&mut app, Vec3::ZERO, Vec3::new(5.0, 0.0, 0.0));
        app.update();
        assert!(app.world().resource::<VueCommune>().active);
        app.world_mut().get_mut::<Transform>(b).unwrap().translation = Vec3::new(500.0, 0.0, 0.0);
        app.update();
        assert!(!app.world().resource::<VueCommune>().active);
        assert_eq!(app.world().get::<Transform>(a).unwrap().translation, Vec3::ZERO, "pas tire vers le joueur 2");
        app.world_mut().get_mut::<Transform>(b).unwrap().translation = Vec3::new(35.0, 0.0, 0.0);
        app.update();
        assert!(!app.world().resource::<VueCommune>().active, "entre laisse et repli : pas de reprise");
        app.world_mut().get_mut::<Transform>(b).unwrap().translation = Vec3::new(20.0, 0.0, 0.0);
        app.update();
        assert!(app.world().resource::<VueCommune>().active);
    }

    #[test]
    fn tsk1447_le_format_commun_couvre_la_fenetre() {
        let mut app = App::new();
        app.add_systems(Update, format_commun_system);
        let sv = deux::sous_vue(UVec2::new(1920, 1080), UVec2::ZERO, UVec2::new(960, 1080));
        let avec = app.world_mut().spawn((Camera { sub_camera_view: Some(sv), ..default() }, Projection::Perspective(PerspectiveProjection { aspect_ratio: 0.888, ..default() }))).id();
        let sans = app.world_mut().spawn((Camera::default(), Projection::Perspective(PerspectiveProjection { aspect_ratio: 0.888, ..default() }))).id();
        app.update();
        let format = |e| match app.world().get::<Projection>(e).unwrap() {
            Projection::Perspective(p) => p.aspect_ratio,
            _ => 0.0,
        };
        assert!((format(avec) - 1920.0 / 1080.0).abs() < 1e-4);
        assert_eq!(format(sans), 0.888, "camera sans sous-vue : inchangee");
    }
}
