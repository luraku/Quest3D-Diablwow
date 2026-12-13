//! TSK-1439 (DEC-050, decision 1), etape E4 : la souris facon Diablo en vue du dessus.
//!
//! - Clic gauche hors de l'interface : capte par la vue (efface de `ButtonInput<MouseButton>` pour le reste du
//!   jeu : ni rotation de la camera au clic tenu, ni deselection au clic dans le vide).
//!   - sur le sol : le heros y va ; bouton tenu, il suit le curseur ;
//!   - sur un ennemi : il le cible, s'en approche puis attaque (`CMSG_ATTACKSWING`) ;
//!   - sur un PNJ, un objet ou un cadavre a piller : il le cible, s'en approche puis interagit (action
//!     `Interact` posee une image, comme la touche : `gossip_ui::interact_system` choisit dialogue, butin, objet) ;
//!   - sur un autre joueur : il le cible seulement.
//! - Clic droit : comportement actuel (interaction sous le curseur) ; le bouton tenu est efface apres l'image
//!   de l'appui, la camera ne tourne plus.
//! - Le deplacement passe par `SuiviDUnite::direction`, comme le stick gauche (E2). Ligne droite, arret a
//!   l'arrivee ou sur blocage ; une touche de deplacement, le stick ou un `/follow` annulent l'ordre.
//!
//! Sans vue du dessus en vigueur, rien n'est capte ni ecrit.

use avian3d::prelude::*;
use bevy::input::mouse::MouseButtonInput;
use bevy::prelude::*;
use quest3d_net::world::WorldCommand;
use quest3d_vue_dessus::clic::{point_au_sol, unite_sous_le_rayon, BoutonCapte, But, Geste, Ordre, Pas};
use quest3d_vue_dessus::VueDessus;

use crate::camera_follow::{follow_camera_system, Avatar};
use crate::keybindings::Action;
use crate::net_entities::{NameplateStats, RemoteEntity};
use crate::vue_dessus_commandes::{est_ennemi, reecrire_les_actions, SticksDuDessus, DEPLACEMENTS};

/// Distance (depuis la camera) jusqu'a laquelle une unite se clique : la camera du dessus est a 36..50 yd.
const PORTEE_DU_CLIC: f32 = 150.0;

/// Etat de la souris en vue du dessus.
#[derive(Resource, Default)]
pub struct SourisDuDessus {
    bouton: BoutonCapte,
    /// Bouton gauche physiquement tenu (evenements bruts : le bouton efface n'est plus vu enfonce).
    brut_tenu: bool,
    ordre: Option<Ordre>,
    /// Interaction a l'arrivee : 1 a poser a la prochaine image, 2 posee (a retirer).
    interagir: u8,
    /// Ennemi sur lequel `ATTACKSWING` est parti : le heros le poursuit tant que l'auto-attaque dure.
    attaque: Option<u64>,
}

pub struct SourisDuDessusPlugin;

impl Plugin for SourisDuDessusPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SourisDuDessus>()
            .add_systems(PreUpdate, capter_la_souris_system.after(crate::vue_dessus_commandes::lire_les_sticks_system))
            .add_systems(
                Update,
                clic_system
                    .after(crate::suivi_d_unite::suivre_une_unite_system)
                    .before(follow_camera_system)
                    .run_if(in_state(crate::AppState::InGame)),
            );
    }
}

/// Capte le bouton gauche hors de l'interface (et le bouton droit tenu) ; pose ou retire l'interaction.
fn capter_la_souris_system(
    vue: Res<VueDessus>,
    mut boutons: ResMut<ButtonInput<MouseButton>>,
    mut brut: MessageReader<MouseButtonInput>,
    gui: Option<Res<quest3d_gui::GuiInputState>>,
    sort_au_sol: Option<Res<crate::spell_mechanics::GroundTargetingState>>,
    mut etat: ResMut<SourisDuDessus>,
) {
    for ev in brut.read() {
        if ev.button == MouseButton::Left {
            etat.brut_tenu = ev.state.is_pressed();
        }
    }
    match etat.interagir {
        1 => {
            reecrire_les_actions(|t, d| {
                t.insert(Action::Interact);
                d.insert(Action::Interact);
            });
            etat.interagir = 2;
        }
        2 => {
            reecrire_les_actions(|t, d| {
                t.remove(&Action::Interact);
                d.remove(&Action::Interact);
            });
            etat.interagir = 0;
        }
        _ => {}
    }
    // Un cadre sous le curseur, ou le reticule d'un sort au sol : le clic leur reste.
    let sur_interface = gui.is_some_and(|g| g.hovered.is_some()) || sort_au_sol.is_some_and(|s| s.is_active);
    let tenu = etat.brut_tenu;
    // TSK-1448 : un tap tactile appuie et relache dans la meme image (`just_pressed` sans `pressed`).
    let appui = boutons.pressed(MouseButton::Left) || boutons.just_pressed(MouseButton::Left);
    if etat.bouton.maj(appui, tenu, sur_interface, vue.en_vigueur()) {
        boutons.reset(MouseButton::Left);
    }
    if vue.en_vigueur() && !sur_interface && boutons.pressed(MouseButton::Right) && !boutons.just_pressed(MouseButton::Right) {
        boutons.reset(MouseButton::Right);
    }
}

/// Le geste d'un clic sur une unite : attaquer un ennemi, cibler un autre joueur, interagir avec le reste.
fn geste_sur(remote: &RemoteEntity, stats: Option<&NameplateStats>, horde: bool) -> Geste {
    if stats.is_some_and(|s| est_ennemi(remote, s, horde)) {
        Geste::Unite(remote.guid, But::Attaquer)
    } else if remote.guid >> 48 == 0 {
        Geste::Cibler(remote.guid)
    } else {
        Geste::Unite(remote.guid, But::Interagir)
    }
}

/// Ouvre l'ordre au clic, suit le curseur bouton tenu, fait avancer le heros et agit a l'arrivee.
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // systeme Bevy (parametres et filtres)
fn clic_system(
    time: Res<Time>,
    vue: Res<VueDessus>,
    (sticks, keys, bindings): (Res<SticksDuDessus>, Res<ButtonInput<KeyCode>>, Res<crate::keybindings::KeyBindings>),
    souris: crate::souris_du_joueur_1::Souris,
    camera_q: Query<(&Camera, &GlobalTransform), (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    spatial: SpatialQuery,
    avatar_q: Query<&Transform, With<Avatar>>,
    remote_q: Query<(&RemoteEntity, Option<&NameplateStats>, &GlobalTransform)>,
    (appearance, world_conn): (Res<crate::net_movement::LocalPlayerAppearance>, Res<crate::net_movement::WorldConnection>),
    (mut cible, mut auto): (ResMut<crate::combat_target::CurrentTarget>, ResMut<crate::combat_target::AutoAttacking>),
    mut suivi: ResMut<crate::suivi_d_unite::SuiviDUnite>,
    mut etat: ResMut<SourisDuDessus>,
) {
    if !vue.en_vigueur() {
        if etat.ordre.is_some() {
            etat.ordre = None;
        }
        return;
    }
    let Ok(avatar) = avatar_q.single() else { return };
    let pieds = avatar.translation;
    let rayon = || {
        let fenetre = souris.fenetres.iter().next()?;
        let (camera, global) = camera_q.single().ok()?;
        camera.viewport_to_world(global, souris.curseur_du_monde(fenetre)?).ok()
    };
    let sol = |r: Ray3d| {
        let impact = spatial.cast_ray(r.origin, r.direction, 400.0, true, &SpatialQueryFilter::default()).map(|h| h.distance);
        point_au_sol(r.origin, r.direction.as_vec3(), impact, pieds.y)
    };
    if etat.bouton.nouveau {
        if let Some(r) = rayon() {
            let horde = crate::net_entities::race_is_horde(appearance.race);
            // Une unite morte ne se clique que si elle a du butin.
            let cliquables: Vec<(u64, Vec3)> =
                remote_q.iter().filter(|(_, s, _)| s.is_none_or(|s| s.is_lootable || (!s.is_dead && s.health != Some(0)))).map(|(re, _, t)| (re.guid, t.translation())).collect();
            // TSK-1445 : un objet du monde (coffre de survie) sous le curseur passe avant les ennemis qui l'entourent.
            let objets = cliquables.iter().copied().filter(|(g, _)| g >> 48 == 0xF110);
            let sous = unite_sous_le_rayon(r.origin, r.direction.as_vec3(), objets, PORTEE_DU_CLIC)
                .or_else(|| unite_sous_le_rayon(r.origin, r.direction.as_vec3(), cliquables.iter().copied(), PORTEE_DU_CLIC));
            let geste = match sous.and_then(|g| remote_q.iter().find(|(re, _, _)| re.guid == g)) {
                Some((re, s, _)) => {
                    if cible.0 != Some(re.guid) {
                        cible.0 = Some(re.guid);
                        world_conn.send(WorldCommand::SetSelection(re.guid));
                    }
                    Some(geste_sur(re, s, horde))
                }
                None => sol(r).map(Geste::Sol),
            };
            info!("[vue dessus] clic : {geste:?}");
            etat.ordre = geste.and_then(Ordre::nouveau);
            etat.attaque = None;
        }
    } else if etat.bouton.capte && matches!(etat.ordre.map(|o| o.geste), Some(Geste::Sol(_))) {
        if let Some(p) = rayon().and_then(sol) {
            if let Some(o) = etat.ordre.as_mut() {
                o.viser_le_sol(p);
            }
        }
    }
    let touche = DEPLACEMENTS.iter().any(|a| crate::keybindings::action_pressed(&bindings, &keys, *a));
    if touche || sticks.gauche != Vec2::ZERO || suivi.guid.is_some() {
        if etat.ordre.take().is_some() {
            info!("[vue dessus] ordre annule (touche, stick ou /follow)");
        }
        return;
    }
    let Some(mut ordre) = etat.ordre else { return };
    // Combat fini (cible morte, auto-attaque coupee) : la poursuite s'arrete.
    if etat.attaque.is_some() && !auto.0 {
        etat.ordre = None;
        etat.attaque = None;
        return;
    }
    let unite = match ordre.geste {
        Geste::Unite(g, _) => remote_q.iter().find(|(re, _, _)| re.guid == g).map(|(_, _, t)| t.translation()),
        _ => None,
    };
    let pas = ordre.pas(pieds, unite, time.delta_secs());
    etat.ordre = None;
    match pas {
        Pas::Avancer(d) => {
            suivi.direction = Some(d);
            etat.ordre = Some(ordre);
        }
        Pas::Arrive(Some(But::Attaquer)) => {
            // Au contact : l'attaque part une fois ; l'ordre reste pour poursuivre l'ennemi s'il s'eloigne.
            if let Geste::Unite(g, _) = ordre.geste {
                if etat.attaque != Some(g) {
                    info!("[vue dessus] arrive : attaque 0x{g:X}");
                    world_conn.send(WorldCommand::AttackSwing(g));
                    auto.0 = true;
                    etat.attaque = Some(g);
                }
            }
            etat.ordre = Some(ordre);
        }
        Pas::Arrive(Some(But::Interagir)) => {
            info!("[vue dessus] arrive : interaction");
            etat.interagir = 1;
        }
        p => info!("[vue dessus] ordre fini : {p:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net_entities::NameKey;
    use std::sync::mpsc::{channel, Receiver};
    use std::sync::Mutex;

    fn vue(active: bool) -> VueDessus {
        let mut v = VueDessus::nouvelle(true);
        v.active = active;
        v.melange = if active { 1.0 } else { 0.0 };
        v
    }

    fn connexion() -> (crate::net_movement::WorldConnection, Receiver<WorldCommand>) {
        let (commands_tx, commandes) = channel();
        let (_tx, events_rx) = channel();
        (crate::net_movement::WorldConnection { handle: Mutex::new(Some(quest3d_net::world::WorldHandle { events_rx, commands_tx })) }, commandes)
    }

    /// Le bouton gauche appuye (comme le harnais) : capte et efface en vue du dessus, laisse sinon ; sur un cadre
    /// d'interface, laisse a l'interface.
    #[test]
    fn tsk1439_le_clic_gauche_est_capte_hors_interface_en_vue_du_dessus() {
        let lancer_tap = |active: bool, survol: bool, tap: bool| {
            let mut app = App::new();
            app.insert_resource(vue(active))
                .init_resource::<ButtonInput<MouseButton>>()
                .add_message::<MouseButtonInput>()
                .insert_resource(quest3d_gui::GuiInputState { hovered: survol.then_some(3), ..default() })
                .init_resource::<SourisDuDessus>()
                .add_systems(Update, capter_la_souris_system);
            app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Left);
            if tap {
                app.world_mut().resource_mut::<ButtonInput<MouseButton>>().release(MouseButton::Left);
            }
            app.update();
            (app.world().resource::<ButtonInput<MouseButton>>().pressed(MouseButton::Left), app.world().resource::<SourisDuDessus>().bouton)
        };
        let lancer = |active: bool, survol: bool| lancer_tap(active, survol, false);
        let (presse, b) = lancer(true, false);
        assert!(!presse && b.capte && b.nouveau, "vue du dessus : capte, efface pour le reste du jeu");
        assert_eq!(lancer(false, false), (true, BoutonCapte::default()), "mode normal : identique");
        assert!(lancer(true, true).0, "sur un cadre : a l'interface");
        // TSK-1448 : tap tactile (appui et relache dans la meme image) : un geste s'ouvre (le bouton relache le ferme
        // a l'image suivante, comme un clic).
        let (_, b) = lancer_tap(true, false, true);
        assert!(b.nouveau, "{b:?}");
        assert_eq!(lancer_tap(false, false, true).1, BoutonCapte::default(), "mode normal : identique");
    }

    /// Scene : joueur a l'origine, camera du dessus au sud ; un ennemi au nord-est (12, 0, -12), un vendeur a
    /// l'ouest (-10, 0, 0). Le curseur est remplace par un rayon pose a la main (`viser`).
    fn scene(active: bool) -> (App, Receiver<WorldCommand>) {
        let (conn, rx) = connexion();
        let mut app = App::new();
        app.insert_resource(vue(active))
            .init_resource::<Time>()
            .init_resource::<SticksDuDessus>()
            .init_resource::<ButtonInput<KeyCode>>()
            .insert_resource(crate::keybindings::KeyBindings::default())
            .init_resource::<crate::net_movement::LocalPlayerAppearance>()
            .insert_resource(conn)
            .init_resource::<crate::combat_target::CurrentTarget>()
            .init_resource::<crate::combat_target::AutoAttacking>()
            .init_resource::<crate::suivi_d_unite::SuiviDUnite>()
            .init_resource::<SourisDuDessus>()
            .init_resource::<avian3d::collider_tree::ColliderTrees>()
            .add_systems(Update, clic_system);
        app.world_mut().spawn((Avatar, Transform::default()));
        let unite = |guid: u64, p: Vec3, flags: u32| {
            (RemoteEntity { guid, base_color: Color::WHITE, name_key: Some(NameKey::Creature(1)) }, NameplateStats { health: Some(10), npc_flags: Some(flags), ..default() }, GlobalTransform::from_translation(p))
        };
        app.world_mut().spawn(unite(0xF130_0000_0000_0001, Vec3::new(12.0, 0.0, -12.0), 0));
        app.world_mut().spawn(unite(0xF130_0000_0000_0002, Vec3::new(-10.0, 0.0, 0.0), 0x80));
        (app, rx)
    }

    /// Simule le clic : l'ordre est ouvert depuis un geste choisi (le rayon du curseur demande une fenetre).
    fn cliquer(app: &mut App, geste: Geste) {
        app.world_mut().resource_mut::<SourisDuDessus>().ordre = Ordre::nouveau(geste);
    }

    fn avancer(app: &mut App, images: u32) {
        for _ in 0..images {
            app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_millis(50));
            app.update();
            // Le suivi applique la direction : 7 yd/s, comme une course.
            let d = std::mem::take(&mut app.world_mut().resource_mut::<crate::suivi_d_unite::SuiviDUnite>().direction);
            let mut q = app.world_mut().query_filtered::<&mut Transform, With<Avatar>>();
            if let (Some(d), Ok(mut t)) = (d, q.single_mut(app.world_mut())) {
                t.translation += d * 0.35;
            }
        }
    }

    fn pieds(app: &mut App) -> Vec3 {
        let mut q = app.world_mut().query_filtered::<&Transform, With<Avatar>>();
        q.single(app.world()).unwrap().translation
    }

    /// Clic sur le sol : le heros y va puis s'arrete. Clic sur l'ennemi : il s'approche puis attaque.
    /// Clic sur le vendeur : il s'approche puis pose l'interaction. Une touche de deplacement annule.
    #[test]
    fn tsk1439_suivre_approcher_attaquer_interagir() {
        let (mut app, rx) = scene(true);
        cliquer(&mut app, Geste::Sol(Vec3::new(0.0, 0.0, -5.0)));
        avancer(&mut app, 30);
        assert!(pieds(&mut app).distance(Vec3::new(0.0, 0.0, -5.0)) <= 0.5 && app.world().resource::<SourisDuDessus>().ordre.is_none(), "arrive au point");

        cliquer(&mut app, Geste::Unite(0xF130_0000_0000_0001, But::Attaquer));
        avancer(&mut app, 60);
        let p = pieds(&mut app);
        assert!(Vec2::new(12.0 - p.x, -12.0 - p.z).length() <= 3.0, "au contact : {p}");
        let envoyes: Vec<WorldCommand> = rx.try_iter().collect();
        assert!(matches!(envoyes.as_slice(), [WorldCommand::AttackSwing(0xF130_0000_0000_0001)]), "{} commandes", envoyes.len());
        assert!(app.world().resource::<crate::combat_target::AutoAttacking>().0);
        // L'ennemi s'eloigne : le heros le poursuit sans renvoyer d'ATTACKSWING ; combat fini : il s'arrete.
        let mut q = app.world_mut().query::<(&RemoteEntity, &mut GlobalTransform)>();
        for (r, mut t) in q.iter_mut(app.world_mut()) {
            if r.guid == 0xF130_0000_0000_0001 {
                *t = GlobalTransform::from_translation(Vec3::new(20.0, 0.0, -12.0));
            }
        }
        avancer(&mut app, 40);
        let p = pieds(&mut app);
        assert!(Vec2::new(20.0 - p.x, -12.0 - p.z).length() <= 3.0, "poursuite : {p}");
        assert_eq!(rx.try_iter().count(), 0, "une seule attaque");
        app.world_mut().resource_mut::<crate::combat_target::AutoAttacking>().0 = false;
        avancer(&mut app, 1);
        assert!(app.world().resource::<SourisDuDessus>().ordre.is_none(), "combat fini : plus d'ordre");

        cliquer(&mut app, Geste::Unite(0xF130_0000_0000_0002, But::Interagir));
        avancer(&mut app, 120);
        assert_eq!(app.world().resource::<SourisDuDessus>().interagir, 1, "interaction posee pour la prochaine image");

        cliquer(&mut app, Geste::Sol(Vec3::new(50.0, 0.0, 0.0)));
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyW);
        avancer(&mut app, 1);
        assert!(app.world().resource::<SourisDuDessus>().ordre.is_none(), "touche : ordre annule");
    }

    /// Hors de la vue du dessus : l'ordre (reste d'une vue coupee) est jete, rien ne bouge ni ne part.
    #[test]
    fn tsk1439_hors_vue_le_clic_ne_deplace_rien() {
        let (mut app, rx) = scene(false);
        cliquer(&mut app, Geste::Unite(0xF130_0000_0000_0001, But::Attaquer));
        avancer(&mut app, 20);
        assert_eq!(pieds(&mut app), Vec3::ZERO);
        assert!(app.world().resource::<SourisDuDessus>().ordre.is_none());
        assert_eq!(rx.try_iter().count(), 0);
    }

    /// Classement du clic : ennemi, vendeur, autre joueur.
    #[test]
    fn tsk1439_le_geste_depend_de_l_unite() {
        let r = |guid: u64| RemoteEntity { guid, base_color: Color::WHITE, name_key: Some(NameKey::Creature(1)) };
        let s = |flags: u32| NameplateStats { health: Some(10), npc_flags: Some(flags), ..default() };
        assert_eq!(geste_sur(&r(0xF130_0000_0000_0001), Some(&s(0)), false), Geste::Unite(0xF130_0000_0000_0001, But::Attaquer));
        assert_eq!(geste_sur(&r(0xF130_0000_0000_0002), Some(&s(0x80)), false), Geste::Unite(0xF130_0000_0000_0002, But::Interagir));
        assert_eq!(geste_sur(&r(0xF110_0000_0000_0003), None, false), Geste::Unite(0xF110_0000_0000_0003, But::Interagir), "objet du monde");
        let joueur = RemoteEntity { guid: 7, base_color: Color::WHITE, name_key: Some(NameKey::Player(7)) };
        assert_eq!(geste_sur(&joueur, Some(&s(0)), false), Geste::Cibler(7));
    }
}
