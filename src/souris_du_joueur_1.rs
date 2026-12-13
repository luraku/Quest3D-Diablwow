//! TSK-991 (decision 3 du 2026-12-02) : fonctions d'acces a la position de la souris du joueur 1
//! pour les lecteurs du binaire qui supposaient l'interface ou la vue sur toute la fenetre.
//!
//! Hors ecran partage (pas de viewport sur la `GuiCamera`), chaque fonction rend exactement ce que le
//! lecteur calculait avant (`window_to_screen`, `screen_to_window`, position brute). En ecran
//! partage, le point est rapporte a la moitie gauche du joueur 1, et un point de la moitie droite
//! rend `None` : la souris du joueur 1 n'agit pas depuis la moitie du joueur 2. La conversion vit
//! dans `quest3d-multi` (`interface::souris`) ; ce module ne fait que la brancher.
//!
//! Lecteurs : `minimap_lua::curseur_lua_system` (`GetCursorPosition`), `lacher_monde`,
//! `disposition` (redimensionnement), `trainer_native` (molette), `tactile::sur_interface`
//! (Android), le harnais (`test_harness`, `harnais_etapes::centre_en_fenetre`) ; rayon du monde :
//! `combat_target::mouse_target_picking_system`, `spell_mechanics::ground_targeting_system` et
//! `portal_interaction_system`, `gossip_ui::interact_system`, `noeuds_recolte::infobulle_noeud_system`.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

pub use quest3d_multi::interface::souris::MoitieDuJoueur1;
use quest3d_multi::interface::souris as conversion;

/// Les fenetres et la moitie du joueur 1, en un parametre (les systemes au plafond de parametres
/// de Bevy remplacent leur `Query<&Window>` par celui-ci).
#[derive(SystemParam)]
pub struct Souris<'w, 's> {
    pub fenetres: Query<'w, 's, &'static Window>,
    pub moitie: MoitieDuJoueur1<'w, 's>,
}

impl Souris<'_, '_> {
    pub fn curseur_du_monde(&self, fenetre: &Window) -> Option<Vec2> {
        curseur_du_monde(fenetre, &self.moitie)
    }
}

/// Le point d'interface sous la souris (unites, origine bas-gauche). Hors ecran partage :
/// `window_to_screen(cursor_position)`, comme avant ; en ecran partage : `None` hors de la moitie
/// du joueur 1.
pub fn point_d_interface(fenetre: &Window, moitie: &MoitieDuJoueur1) -> Option<Vec2> {
    point_d_interface_de(fenetre.cursor_position()?, fenetre, moitie)
}

/// Comme [`point_d_interface`] pour un point de la fenetre donne (doigt sous Android).
pub fn point_d_interface_de(point: Vec2, fenetre: &Window, moitie: &MoitieDuJoueur1) -> Option<Vec2> {
    conversion::point_d_interface(point, fenetre.width(), fenetre.height(), moitie.zone(fenetre))
}

/// L'aire de l'interface du joueur 1 (unites carrees) : toute la fenetre hors ecran partage.
#[cfg_attr(not(target_os = "android"), allow(dead_code))] // seul `tactile` (Android) s'en sert
pub fn aire_de_l_interface(fenetre: &Window, moitie: &MoitieDuJoueur1) -> f32 {
    conversion::aire_de_l_interface(fenetre.width(), fenetre.height(), moitie.zone(fenetre))
}

/// La position de la souris a donner a `viewport_to_world` de la camera 3D du joueur 1 : brute hors
/// ecran partage, `None` dans la moitie droite en ecran partage.
pub fn curseur_du_monde(fenetre: &Window, moitie: &MoitieDuJoueur1) -> Option<Vec2> {
    conversion::curseur_du_monde(fenetre.cursor_position()?, moitie.zone(fenetre))
}

/// Harnais : la position de la fenetre ou poser le curseur pour viser `point` de l'interface du
/// joueur 1. Hors ecran partage : `screen_to_window`, comme avant.
pub fn point_en_fenetre(point: Vec2, fenetre: &Window, moitie: &MoitieDuJoueur1) -> Vec2 {
    conversion::point_en_fenetre(point, fenetre.width(), fenetre.height(), moitie.zone(fenetre))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::camera::{RenderTarget, Viewport};
    use bevy::ecs::system::SystemState;
    use bevy::window::{PrimaryWindow, WindowRef, WindowResolution};

    type Camera1<'w, 's> = Query<'w, 's, (&'static Camera, &'static GlobalTransform), With<crate::split_screen::PrimaryCamera>>;

    const L: f32 = 1920.0;
    const H: f32 = 1080.0;

    /// Une fenetre 1920x1080 et la camera d'interface du joueur 1, en ecran partage ou non
    /// (viewports poses comme `ecran_partage::viewports_system`).
    fn monde(partage: bool) -> World {
        let mut w = World::new();
        let mut fenetre = Window { resolution: WindowResolution::new(1920, 1080), ..default() };
        fenetre.resolution.set_scale_factor_override(Some(1.0));
        w.spawn((fenetre, PrimaryWindow));
        let viewport = partage.then(|| {
            let (p, t) = crate::ecran_partage::viewport_de(0, UVec2::new(1920, 1080));
            Viewport { physical_position: p, physical_size: t, ..default() }
        });
        w.spawn((Camera { order: 1, viewport, ..default() }, quest3d_gui::GuiCamera));
        w
    }

    /// Ce que rendent les fonctions d'acces pour un curseur pose en `curseur`.
    struct Lu {
        interface: Option<Vec2>,
        monde: Option<Vec2>,
        harnais: Vec2,
        aire: f32,
    }

    fn lire(w: &mut World, curseur: Vec2, vise: Vec2) -> Lu {
        w.query::<&mut Window>().single_mut(w).unwrap().set_cursor_position(Some(curseur));
        let mut etat: SystemState<Souris> = SystemState::new(w);
        let souris = etat.get(w).unwrap();
        let fenetre = souris.fenetres.single().unwrap();
        Lu {
            interface: point_d_interface(fenetre, &souris.moitie),
            monde: souris.curseur_du_monde(fenetre),
            harnais: point_en_fenetre(vise, fenetre, &souris.moitie),
            aire: aire_de_l_interface(fenetre, &souris.moitie),
        }
    }

    fn proche(a: Vec2, b: Vec2) -> bool {
        (a - b).length() < 1e-3
    }

    /// La moitie gauche (pixels logiques) telle que `quest3d-multi` la tire du viewport.
    fn moitie_gauche() -> quest3d_multi::interface::curseur::ZoneDeLInterface {
        quest3d_multi::interface::curseur::ZoneDeLInterface { origine: Vec2::ZERO, taille: Vec2::new(960.0, H) }
    }

    // Le format borne de `quest3d_gui::ui_scale` est global au processus : les tests du binaire ne le
    // posent pas (d'autres tests lisent la conversion en parallele). Les cas bornes (bande retiree,
    // format de la moitie) sont couverts par `quest3d_multi::interface::souris::tests` et
    // `curseur::tests`, qui le posent sous verrou.

    /// Hors ecran partage, tous les lecteurs (minicarte `GetCursorPosition`, lacher dans le monde,
    /// redimensionnement, molette du formateur, doigt, harnais, rayon du monde) lisent exactement ce
    /// qu'ils lisaient avant, partout dans la fenetre.
    #[test]
    fn hors_ecran_partage_chaque_lecteur_lit_comme_avant() {
        let mut w = monde(false);
        for p in [Vec2::ZERO, Vec2::new(480.0, 540.0), Vec2::new(1500.0, 20.0), Vec2::new(1919.0, 1079.0)] {
            let lu = lire(&mut w, p, p);
            assert_eq!(lu.interface, Some(quest3d_gui::window_to_screen(p, L, H)), "{p}");
            assert_eq!(lu.monde, Some(p));
            assert_eq!(lu.harnais, quest3d_gui::input::screen_to_window(p, L, H));
            let coin = quest3d_gui::input::window_to_screen(Vec2::new(L, 0.0), L, H);
            let origine = quest3d_gui::input::window_to_screen(Vec2::new(0.0, H), L, H);
            assert_eq!(lu.aire, ((coin.x - origine.x) * (coin.y - origine.y)).abs().max(1.0));
        }
        // Sans curseur dans la fenetre : rien, comme avant.
        w.query::<&mut Window>().single_mut(&mut w).unwrap().set_cursor_position(None);
        let mut etat: SystemState<Souris> = SystemState::new(&mut w);
        let souris = etat.get(&w).unwrap();
        let fenetre = souris.fenetres.single().unwrap();
        assert_eq!((point_d_interface(fenetre, &souris.moitie), souris.curseur_du_monde(fenetre)), (None, None));
    }

    /// En ecran partage, chaque lecteur lit le point rapporte a la moitie gauche du joueur 1 (la
    /// zone vient du viewport de la `GuiCamera`) ; la moitie droite n'est lue par aucun ; le harnais
    /// pose le curseur dans la moitie gauche, sur le point vise.
    #[test]
    fn en_ecran_partage_chaque_lecteur_lit_la_moitie_du_joueur_1() {
        let mut w = monde(true);
        let zone = moitie_gauche();
        for p in [Vec2::ZERO, Vec2::new(480.0, 540.0), Vec2::new(959.0, 1079.0), Vec2::new(100.0, 900.0)] {
            let vise = quest3d_multi::interface::curseur::zone_vers_interface(p, zone);
            let lu = lire(&mut w, p, vise);
            assert_eq!(lu.interface, Some(vise), "{p}");
            assert_eq!(lu.monde, Some(p), "le rayon du monde part de la position de la fenetre (Bevy 0.20 retire l'origine du viewport)");
            assert!(proche(lu.harnais, p), "harnais {p} -> {}", lu.harnais);
        }
        let coin = quest3d_multi::interface::curseur::zone_vers_interface(Vec2::new(960.0, 0.0), zone);
        let origine = quest3d_multi::interface::curseur::zone_vers_interface(Vec2::new(0.0, H), zone);
        let lu = lire(&mut w, Vec2::ZERO, Vec2::ZERO);
        assert!((lu.aire - (coin.x - origine.x) * (coin.y - origine.y)).abs() < 1e-2, "aire de l'interface de la moitie : {}", lu.aire);
        for droite in [Vec2::new(960.0, 540.0), Vec2::new(1440.0, 540.0), Vec2::new(1919.0, 0.0)] {
            let lu = lire(&mut w, droite, Vec2::ZERO);
            assert_eq!((lu.interface, lu.monde), (None, None), "{droite}");
        }
        // Ecran partage termine (viewport retire par `demonter_l_ecran_partage_system`) : comme avant.
        let mut g = w.query_filtered::<&mut Camera, With<quest3d_gui::GuiCamera>>().single_mut(&mut w).unwrap();
        g.viewport = None;
        let lu = lire(&mut w, Vec2::new(1440.0, 540.0), Vec2::ZERO);
        assert_eq!(lu.interface, Some(quest3d_gui::window_to_screen(Vec2::new(1440.0, 540.0), L, H)));
        assert_eq!(lu.monde, Some(Vec2::new(1440.0, 540.0)));
    }

    /// Molette du formateur (`trainer_native`) et lacher dans le monde (`lacher_monde`) : le test
    /// « curseur sur le cadre » se fait sur le point rendu ; un cadre de l'interface du joueur 1
    /// n'est jamais vise depuis la moitie droite, meme si l'ancien calcul y tombait.
    #[test]
    fn un_cadre_du_joueur_1_n_est_pas_vise_depuis_la_moitie_droite() {
        let mut w = monde(true);
        let zone = moitie_gauche();
        let cadre = quest3d_gui::Rect { x: 16.0, y: 300.0, w: 340.0, h: 420.0 };
        let dedans = |p: Option<Vec2>| p.is_some_and(|p| p.x >= cadre.x && p.x <= cadre.x + cadre.w && p.y >= cadre.y && p.y <= cadre.y + cadre.h);
        let sur_le_cadre = quest3d_multi::interface::souris::interface_vers_zone(Vec2::new(cadre.x + 20.0, cadre.y + 200.0), zone);
        assert!(dedans(lire(&mut w, sur_le_cadre, Vec2::ZERO).interface));
        // Le meme point decale dans la moitie droite : l'ancien calcul (toute la fenetre) le lisait
        // ailleurs dans l'interface, le nouveau ne le lit pas.
        let a_droite = sur_le_cadre + Vec2::new(960.0, 0.0);
        assert_eq!(lire(&mut w, a_droite, Vec2::ZERO).interface, None);
    }

    /// Picking du monde : le rayon de la camera 3D du joueur 1 (viewport gauche pose par
    /// `ecran_partage::viewports_system`) lance depuis la position rendue par [`curseur_du_monde`]
    /// part juste : le centre de la moitie gauche donne l'axe de la camera, le bord gauche et le
    /// bord droit de la moitie les bords du champ ; un point de la moitie droite n'est pas lu.
    #[test]
    fn le_rayon_de_la_camera_1_part_du_point_de_la_moitie_gauche() {
        let mut app = App::new();
        app.add_plugins((bevy::asset::AssetPlugin::default(), bevy::image::ImagePlugin::default()))
            .init_resource::<bevy::render::texture::ManualTextureViews>()
            .add_message::<bevy::window::WindowResized>()
            .add_message::<bevy::window::WindowCreated>()
            .add_message::<bevy::window::WindowScaleFactorChanged>()
            .add_systems(Update, bevy::render::camera::camera_system);
        let mut fenetre = Window { resolution: WindowResolution::new(1920, 1080), ..default() };
        fenetre.resolution.set_scale_factor_override(Some(1.0));
        app.world_mut().spawn((fenetre, PrimaryWindow));
        let (p, t) = crate::ecran_partage::viewport_de(0, UVec2::new(1920, 1080));
        let viewport = Some(Viewport { physical_position: p, physical_size: t, ..default() });
        let fov = std::f32::consts::FRAC_PI_4;
        app.world_mut().spawn((
            Camera { viewport: viewport.clone(), ..default() },
            RenderTarget::Window(WindowRef::Primary),
            Projection::Perspective(PerspectiveProjection { fov, ..default() }),
            GlobalTransform::default(),
            crate::split_screen::PrimaryCamera,
        ));
        app.world_mut().spawn((Camera { order: 1, viewport, ..default() }, quest3d_gui::GuiCamera));
        app.update();

        let w = app.world_mut();
        let rayon = |w: &mut World, curseur: Vec2| -> Option<Vec3> {
            w.query::<&mut Window>().single_mut(w).unwrap().set_cursor_position(Some(curseur));
            let mut etat: SystemState<(Souris, Camera1)> = SystemState::new(w);
            let (souris, cameras) = etat.get(w).unwrap();
            let fenetre = souris.fenetres.single().unwrap();
            let point = souris.curseur_du_monde(fenetre)?;
            let (camera, global) = cameras.single().unwrap();
            Some(camera.viewport_to_world(global, point).unwrap().direction.as_vec3())
        };
        // Centre de la moitie gauche : l'axe de la camera (-Z).
        let axe = rayon(w, Vec2::new(480.0, 540.0)).unwrap();
        assert!(axe.abs_diff_eq(Vec3::NEG_Z, 1e-4), "{axe}");
        // Bords de la moitie (format 960/1080) : demi-angle horizontal atan(tan(fov/2) * 960/1080).
        let demi = ((fov * 0.5).tan() * 960.0 / 1080.0).atan();
        for (x, signe) in [(0.0, -1.0), (960.0, 1.0)] {
            let d = rayon(w, Vec2::new(x, 540.0)).unwrap_or_else(|| rayon(w, Vec2::new(959.999, 540.0)).unwrap());
            let angle = d.x.atan2(-d.z);
            assert!((angle - signe * demi).abs() < 1e-2, "x={x} angle={angle} attendu={}", signe * demi);
        }
        // Moitie droite : aucun rayon pour le joueur 1 (le rayon brut sortait du champ de la camera 1).
        assert_eq!(rayon(w, Vec2::new(1440.0, 540.0)), None);
        let mut etat: SystemState<Camera1> = SystemState::new(w);
        let cameras = etat.get(w).unwrap();
        let (camera, global) = cameras.single().unwrap();
        let brut = camera.viewport_to_world(global, Vec2::new(1440.0, 540.0)).unwrap().direction.as_vec3();
        assert!(brut.x.atan2(-brut.z) > demi * 1.5, "sans filtre, le clic a droite visait hors du champ du joueur 1");
    }

    /// Chaque lecteur modifie garde un acces aux donnees sans conflit (la lecture des cameras
    /// d'interface s'ajoute a ses parametres) : un conflit ferait paniquer Bevy au demarrage.
    #[test]
    fn les_lecteurs_modifies_s_initialisent_sans_conflit() {
        let mut w = World::new();
        let mut programme = bevy::ecs::schedule::Schedule::default();
        programme.add_systems((
            crate::minimap_lua::curseur_lua_system,
            crate::lacher_monde::lacher_dans_le_monde_system,
            crate::disposition::redimension_souris_system,
            crate::trainer_native::trainer_native_ui_system,
            crate::combat_target::mouse_target_picking_system,
            crate::spell_mechanics::ground_targeting_system,
            crate::spell_mechanics::portal_interaction_system,
            crate::gossip_ui::interact_system,
            crate::noeuds_recolte::infobulle_noeud_system,
            crate::harnais_etapes::derouler_les_etapes_system,
        ));
        programme.initialize(&mut w).expect("programme initialise");
    }

    /// TSK-991 etape 9 : aucun picking souris n'agit sur la vue du joueur 2. Le vrai
    /// `combat_target::mouse_target_picking_system` : un clic au centre de la moitie gauche cible la
    /// creature devant la camera 1 ; un clic au centre de la moitie droite, sur une creature pile devant
    /// la camera 2, ne cible rien et ne retire pas la cible (le joueur 2 cible a sa manette, B).
    #[test]
    fn tsk991_9_aucun_picking_souris_sur_la_vue_du_joueur_2() {
        use crate::net_entities::{NameKey, RemoteEntity};
        let mut app = App::new();
        app.add_plugins((bevy::asset::AssetPlugin::default(), bevy::image::ImagePlugin::default()))
            .init_resource::<bevy::render::texture::ManualTextureViews>()
            .add_message::<bevy::window::WindowResized>()
            .add_message::<bevy::window::WindowCreated>()
            .add_message::<bevy::window::WindowScaleFactorChanged>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<crate::net_entities::NameCache>()
            .init_resource::<crate::net_shared::WorldConnection>()
            .init_resource::<crate::combat_target::CurrentTarget>()
            .init_resource::<crate::net_entities::CombatLog>()
            .init_resource::<quest3d_gui::GuiInputState>()
            .add_systems(First, bevy::render::camera::camera_system)
            .add_systems(Update, crate::combat_target::mouse_target_picking_system);
        let mut fenetre = Window { resolution: WindowResolution::new(1920, 1080), ..default() };
        fenetre.resolution.set_scale_factor_override(Some(1.0));
        app.world_mut().spawn((fenetre, PrimaryWindow));
        let vp = |i| {
            let (p, t) = crate::ecran_partage::viewport_de(i, UVec2::new(1920, 1080));
            Some(Viewport { physical_position: p, physical_size: t, ..default() })
        };
        app.world_mut().spawn((
            Camera3d::default(),
            Camera { viewport: vp(0), ..default() },
            RenderTarget::Window(WindowRef::Primary),
            GlobalTransform::default(),
            crate::split_screen::PrimaryCamera,
        ));
        app.world_mut().spawn((Camera2d, Camera { order: 1, viewport: vp(0), ..default() }, quest3d_gui::GuiCamera));
        app.world_mut().spawn((
            Camera3d::default(),
            Camera { order: quest3d_multi::vues::ORDRE_CAMERA_2, viewport: vp(1), ..default() },
            RenderTarget::Window(WindowRef::Primary),
            GlobalTransform::from_translation(Vec3::new(500.0, 0.0, 0.0)),
            crate::ecran_partage::CameraJoueur2::default(),
        ));
        let creature = |guid: u64| RemoteEntity { guid, base_color: Color::WHITE, name_key: Some(NameKey::Creature(guid as u32)) };
        app.world_mut().spawn((creature(1), Transform::from_xyz(0.0, -1.0, -15.0)));
        app.world_mut().spawn((creature(2), Transform::from_xyz(500.0, -1.0, -15.0)));
        let cliquer = |app: &mut App, p: Vec2| {
            app.world_mut().query::<&mut Window>().single_mut(app.world_mut()).unwrap().set_cursor_position(Some(p));
            app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Left);
            app.update();
            let mut b = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
            b.clear();
            b.release(MouseButton::Left);
            app.update();
            app.world_mut().resource_mut::<ButtonInput<MouseButton>>().clear();
        };
        app.update();
        cliquer(&mut app, Vec2::new(480.0, 540.0));
        assert_eq!(app.world().resource::<crate::combat_target::CurrentTarget>().0, Some(1), "le joueur 1 cible dans sa moitie");
        cliquer(&mut app, Vec2::new(1440.0, 540.0));
        assert_eq!(app.world().resource::<crate::combat_target::CurrentTarget>().0, Some(1), "clic dans la moitie du joueur 2 : ni cible 2, ni deselection");
    }
}
