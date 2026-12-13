//! La souris du joueur 1 sur son interface FrameXML en ecran partage (TSK-991, decisions 5 et 8
//! du 2026-12-02).
//!
//! L'interface du joueur 1 est dessinee dans la moitie gauche (viewport de sa `GuiCamera`, pose
//! par `ecran_partage::viewports_system` du binaire). `quest3d_gui::input::gui_input_system` et
//! `gui_mouse_wheel_system` convertissent le curseur comme si elle occupait toute la fenetre : en
//! ecran partage, clics, survol et molette tombaient un quart de fenetre a cote.
//!
//! Sans toucher `quest3d-gui`, ce module :
//! - duplique ces deux systemes ([`entrees_du_joueur_1_system`], [`molette_du_joueur_1_system`]) en
//!   ne changeant que la conversion du curseur ([`super::curseur`], origine et taille du viewport) ;
//!   hors de la moitie gauche, le curseur est tenu pour absent (survol quitte, clics ignores) ;
//! - les branche a la place des originaux par [`brancher_la_souris_du_joueur_1`] : la premiere fois
//!   que l'interface du joueur 1 est dans un viewport, les originaux sont retires du programme
//!   `Update` puis remis, chacun sous la condition « interface sur toute la fenetre », a cote de
//!   leur double sous la condition inverse, a la meme place dans la chaine de `GuiPlugin`
//!   (apres `decouper_les_entites_system`, avant `keyboard_text_input_system`), chaque double juste
//!   avant son original pour que ce qui suit l'original (cameras apres la molette, TSK-670) suive
//!   aussi le double.
//!
//! Hors ecran partage, rien de ce module ne s'execute : le plugin n'est ajoute par le binaire que
//! si l'ecran partage est demande, et tant que l'interface n'a pas de viewport le programme
//! `Update` n'est pas touche. Apres l'ecran partage, ce sont les systemes d'origine qui tournent.

use bevy::ecs::schedule::ScheduleCleanupPolicy;
use bevy::input::mouse::MouseWheel;
use bevy::prelude::*;
use quest3d_gui::input::{
    appuyer, commencer_le_glisser, deplacement_du_cadre, deplacer_le_cadre, gui_input_system, gui_mouse_wheel_system, purger_les_indices,
    quitter_la_fenetre, relacher, suivre_la_glissiere, survoler, topmost_widget_at, widget_molette_at, widgets_at, GuiInputEvent,
    GuiInputState, MoletteInterface, SourisDeLImage,
};
use quest3d_gui::{decouper_les_entites_system, keyboard_text_input_system, GuiCamera, GuiFocusState, GuiState};

use super::curseur::{curseur_dans_la_zone, ZoneDeLInterface};

/// Etat du branchement : vrai une fois les systemes du joueur 1 en place (une seule fois par
/// execution).
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourisDuJoueur1 {
    pub branchee: bool,
}

/// Condition : l'interface du joueur 1 est dessinee dans un viewport (ecran partage).
pub fn interface_dans_un_viewport(cameras: Query<&Camera, With<GuiCamera>>) -> bool {
    cameras.iter().any(|c| c.viewport.is_some())
}

/// La zone de la fenetre ou l'interface du joueur 1 est dessinee : le viewport de sa `GuiCamera`.
pub fn zone_du_joueur_1(cameras: &Query<&Camera, With<GuiCamera>>, window: &Window) -> Option<ZoneDeLInterface> {
    cameras.iter().find_map(|c| c.viewport.as_ref()).map(|v| ZoneDeLInterface::du_viewport(v, window.scale_factor()))
}

/// Double de `quest3d_gui::input::gui_input_system` (`quest3d-gui/src/input.rs:420`) : memes
/// etapes, dans le meme ordre, avec les fonctions publiques de `quest3d-gui` ; seul le point
/// d'interface change : il est rapporte au viewport du joueur 1, et un curseur hors de ce viewport
/// est traite comme un curseur hors de la fenetre.
#[allow(clippy::too_many_arguments)] // systeme Bevy : memes parametres que l'original, plus les cameras
pub fn entrees_du_joueur_1_system(
    windows: Query<&Window>,
    cameras: Query<&Camera, With<GuiCamera>>,
    time: Res<Time>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut state: ResMut<GuiState>,
    mut input_state: ResMut<GuiInputState>,
    mut focus: ResMut<GuiFocusState>,
    mut events: MessageWriter<GuiInputEvent>,
) {
    let mut sortie = Vec::new();
    purger_les_indices(&state.arena, &mut input_state);

    let Ok(window) = windows.single() else { return };
    let cursor = window.cursor_position();
    let point = cursor.zip(zone_du_joueur_1(&cameras, window)).and_then(|(c, zone)| curseur_dans_la_zone(c, zone));
    let (Some(cursor), Some(point)) = (cursor, point) else {
        quitter_la_fenetre(&state, &mut input_state, &mut sortie);
        events.write_batch(sortie);
        return;
    };
    let current = topmost_widget_at(&state, point);
    if survoler(&state, &mut input_state, current, &mut sortie) {
        // La couche HIGHLIGHT du cadre quitte ou gagne l'ecran (TSK-701).
        state.dirty = true;
    }

    let souris = SourisDeLImage::lire(&mouse, time.elapsed_secs());
    if souris.gauche_appuye || souris.droit_appuye {
        debug!(
            target: "gui",
            "press {} fenetre=({:.1},{:.1}) taille_fenetre=({:.1},{:.1}) \
             ecran=({:.1},{:.1}) repere_ecran={:?} retenu={:?} pile={:?} (ecran partage, joueur 1)",
            if souris.gauche_appuye { "LeftButton" } else { "RightButton" },
            cursor.x,
            cursor.y,
            window.width(),
            window.height(),
            point.x,
            point.y,
            state.screen,
            current.and_then(|i| state.arena.nodes.get(i)).map(|n| n.name.as_str()),
            widgets_at(&state, point),
        );
    }
    if let Some(nouveau_focus) = appuyer(&state, &mut input_state, souris, current, point, &mut sortie) {
        focus.focused = nouveau_focus;
    }
    suivre_la_glissiere(&state, &mut input_state, souris, point, &mut sortie);
    commencer_le_glisser(&state, &mut input_state, souris, point, &mut sortie);
    if let Some((cadre, delta)) = deplacement_du_cadre(&mut input_state, souris, point) {
        deplacer_le_cadre(&mut state, cadre, delta);
    }
    relacher(&state, &mut input_state, souris, current, point, &mut sortie);
    events.write_batch(sortie);
}

/// Double de `quest3d_gui::input::gui_mouse_wheel_system` (`quest3d-gui/src/input.rs:840`) avec
/// le point rapporte au viewport du joueur 1 ; hors de ce viewport, la molette reste a la camera.
pub fn molette_du_joueur_1_system(
    windows: Query<&Window>,
    cameras: Query<&Camera, With<GuiCamera>>,
    mut molette: MessageReader<MouseWheel>,
    state: Res<GuiState>,
    mut interface: ResMut<MoletteInterface>,
    mut events: MessageWriter<GuiInputEvent>,
) {
    interface.consommee = false;
    let crans: f32 = molette.read().map(|ev| ev.y).sum();
    if crans == 0.0 {
        return;
    }
    let Ok(window) = windows.single() else { return };
    let Some(cursor) = window.cursor_position() else { return };
    let Some(zone) = zone_du_joueur_1(&cameras, window) else { return };
    let Some(point) = curseur_dans_la_zone(cursor, zone) else { return };
    let Some(idx) = widget_molette_at(&state, point) else { return };
    let Some(node) = state.arena.nodes.get(idx) else { return };

    interface.consommee = true;
    events.write(GuiInputEvent {
        widget: idx,
        widget_name: node.name.clone(),
        script: "OnMouseWheel",
        button: None,
        position: Some(point),
        // Un cran, comme l'original (`FloatingChatFrame_OnMouseScroll` compare `delta` a 1 et -1).
        delta: Some(if crans > 0.0 { 1.0 } else { -1.0 }),
    });
}

/// Ce que le branchement a fait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Branchement {
    /// Entrees et molette remplacees.
    Fait,
    /// Seules les entrees (pas de `gui_mouse_wheel_system` dans `Update`).
    SansMolette,
    /// Rien a remplacer (`GuiPlugin` absent) : rien n'est ajoute.
    Absent,
}

/// Retire `gui_input_system` et `gui_mouse_wheel_system` de `schedule` et les remet, chacun sous
/// la condition « interface sur toute la fenetre », a cote de leur double sous la condition
/// inverse. `RemoveSystemsOnly` garde l'ordre de la chaine de `GuiPlugin` entre les voisins, et
/// les ensembles de type des originaux (ordonnancements `.before(gui_input_system)` d'ailleurs,
/// comme le harnais de scenarios) restent valables : l'original remis y reprend sa place.
pub fn remplacer_dans(world: &mut World, schedule: &mut Schedule) -> Result<Branchement, String> {
    let entrees = schedule
        .remove_systems_in_set(gui_input_system, world, ScheduleCleanupPolicy::RemoveSystemsOnly)
        .map_err(|e| format!("retrait de gui_input_system : {e}"))?;
    if entrees == 0 {
        return Ok(Branchement::Absent);
    }
    let molette = schedule.remove_systems_in_set(gui_mouse_wheel_system, world, ScheduleCleanupPolicy::RemoveSystemsOnly).unwrap_or(0);
    // Chaque double passe juste AVANT son original : ce qui est ordonne apres l'original (les
    // cameras, `.after(gui_mouse_wheel_system)`, TSK-670) l'est donc aussi apres le double.
    schedule.add_systems(
        (
            entrees_du_joueur_1_system.run_if(interface_dans_un_viewport).before(gui_input_system),
            gui_input_system.run_if(not(interface_dans_un_viewport)),
        )
            .after(decouper_les_entites_system)
            .before(gui_mouse_wheel_system)
            .before(keyboard_text_input_system),
    );
    if molette == 0 {
        return Ok(Branchement::SansMolette);
    }
    schedule.add_systems(
        (
            molette_du_joueur_1_system.run_if(interface_dans_un_viewport).before(gui_mouse_wheel_system),
            gui_mouse_wheel_system.run_if(not(interface_dans_un_viewport)),
        )
            .after(gui_input_system)
            .before(keyboard_text_input_system),
    );
    Ok(Branchement::Fait)
}

/// Branche les systemes du joueur 1 la premiere fois que son interface est dans un viewport
/// (systeme exclusif de `First`, entre deux passages de `Update`).
pub fn brancher_la_souris_du_joueur_1(world: &mut World) {
    if world.get_resource::<SourisDuJoueur1>().is_some_and(|s| s.branchee) {
        return;
    }
    let mut cameras = world.query_filtered::<&Camera, With<GuiCamera>>();
    if !cameras.iter(world).any(|c| c.viewport.is_some()) {
        return;
    }
    world.insert_resource(SourisDuJoueur1 { branchee: true });
    match world.try_schedule_scope(Update, remplacer_dans) {
        Ok(Ok(b)) => info!("[ecran partage] souris du joueur 1 rapportee a sa moitie de fenetre ({b:?})"),
        Ok(Err(e)) => warn!("[ecran partage] souris du joueur 1 non branchee : {e}"),
        Err(e) => warn!("[ecran partage] souris du joueur 1 non branchee : {e}"),
    }
}

fn pas_encore_branchee(souris: Res<SourisDuJoueur1>) -> bool {
    !souris.branchee
}

/// La souris du joueur 1 dans sa moitie de fenetre. A ajouter apres `GuiPlugin`, seulement quand
/// l'ecran partage est demande.
pub struct SourisDuJoueur1Plugin;

impl Plugin for SourisDuJoueur1Plugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SourisDuJoueur1>().add_systems(First, brancher_la_souris_du_joueur_1.run_if(pas_encore_branchee));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::camera::Viewport;
    use bevy::input::mouse::MouseScrollUnit;
    use bevy::input::touch::TouchPhase;
    use quest3d_gui::ui_scale;
    use quest3d_gui::widget::{FrameStrata, Rect, WidgetArena, WidgetKind, WidgetNode};

    const L: f32 = 1920.0;
    const H: f32 = 1080.0;

    #[derive(Resource, Default)]
    struct Journal(Vec<String>);

    fn collecter(mut lus: MessageReader<GuiInputEvent>, mut journal: ResMut<Journal>) {
        for ev in lus.read() {
            journal.0.push(format!("{}@{}", ev.script, ev.widget_name));
        }
    }

    /// Un bouton (qui ecoute aussi la molette) au centre de l'interface de `ecran`.
    fn arene(ecran: Rect) -> GuiState {
        let mut arena = WidgetArena::default();
        let mut n = WidgetNode::new("Bouton", Some(WidgetKind::Button));
        n.strata = FrameStrata::Medium;
        n.scripts.insert("OnMouseWheel".into(), String::new());
        let i = arena.push(n);
        let mut rects = std::collections::HashMap::new();
        rects.insert(i, Rect { x: ecran.w * 0.5 - 40.0, y: ecran.h * 0.5 - 15.0, w: 80.0, h: 30.0 });
        GuiState { arena, rects, screen: ecran, ..Default::default() }
    }

    /// Une application sans rendu : fenetre 1920x1080, `GuiCamera`, la chaine d'entrees de
    /// `GuiPlugin` (sans le rendu) et le plugin du joueur 1.
    fn app(ecran: Rect) -> App {
        let mut app = App::new();
        app.add_message::<GuiInputEvent>()
            .add_message::<MouseWheel>()
            .init_resource::<Time>()
            .init_resource::<ButtonInput<MouseButton>>()
            .insert_resource(arene(ecran))
            .init_resource::<GuiInputState>()
            .init_resource::<GuiFocusState>()
            .init_resource::<MoletteInterface>()
            .init_resource::<Journal>()
            .add_systems(Update, ((gui_input_system, gui_mouse_wheel_system).chain(), collecter.after(gui_mouse_wheel_system)))
            .add_plugins(SourisDuJoueur1Plugin);
        let mut fenetre = Window::default();
        fenetre.resolution.set(L, H);
        fenetre.resolution.set_scale_factor_override(Some(1.0));
        app.world_mut().spawn(fenetre);
        app.world_mut().spawn((Camera2d, Camera { order: 1, ..default() }, GuiCamera));
        app
    }

    fn viewport(app: &mut App, vp: Option<(UVec2, UVec2)>) {
        let w = app.world_mut();
        let mut c = w.query_filtered::<&mut Camera, With<GuiCamera>>().single_mut(w).unwrap();
        c.viewport = vp.map(|(p, t)| Viewport { physical_position: p, physical_size: t, ..default() });
    }

    fn image(app: &mut App, curseur: Vec2, clic: bool, molette: bool) -> Vec<String> {
        let w = app.world_mut();
        w.query::<&mut Window>().single_mut(w).unwrap().set_cursor_position(Some(curseur));
        if clic {
            app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Left);
        }
        if molette {
            let fenetre = app.world_mut().query_filtered::<Entity, With<Window>>().single(app.world()).unwrap();
            app.world_mut().write_message(MouseWheel { unit: MouseScrollUnit::Line, x: 0.0, y: 1.0, window: fenetre, phase: TouchPhase::Moved });
        }
        app.update();
        // Fronts effaces entre deux images, comme le ferait `InputPlugin`.
        let mut souris = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
        souris.clear();
        if clic {
            souris.release(MouseButton::Left);
        }
        app.update();
        app.world_mut().resource_mut::<ButtonInput<MouseButton>>().clear();
        std::mem::take(&mut app.world_mut().resource_mut::<Journal>().0)
    }

    /// Hors ecran partage : pas de branchement, les systemes d'origine tournent (survol et clic au
    /// centre de la fenetre, comme `window_to_screen`).
    #[test]
    fn hors_ecran_partage_rien_ne_change() {
        let _g = crate::interface::curseur::tests::GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        ui_scale::borner_le_format(None);
        let mut app = app(ui_scale::ecran_virtuel(L, H));
        let evenements = image(&mut app, Vec2::new(L * 0.5, H * 0.5), true, true);
        assert!(!app.world().resource::<SourisDuJoueur1>().branchee);
        assert_eq!(evenements, ["OnEnter@Bouton", "OnMouseDown@Bouton", "OnMouseWheel@Bouton", "OnMouseUp@Bouton", "OnClick@Bouton"]);
    }

    /// Ecran partage : interface du joueur 1 dans la moitie gauche, au format de sa moitie. Le
    /// bouton du centre de l'interface est au centre de la moitie gauche : survol, clic et molette
    /// l'atteignent ; depuis la moitie droite, le survol le quitte et le clic n'y fait rien. A la fin
    /// de l'ecran partage, les systemes d'origine reprennent.
    #[test]
    fn en_ecran_partage_le_clic_et_le_survol_tombent_sous_le_curseur() {
        let _g = crate::interface::curseur::tests::GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        ui_scale::borner_le_format(Some(960.0 / H));
        let mut app = app(ui_scale::ecran_virtuel(L, H));
        // Avant le branchement, l'original rate le bouton (un quart de fenetre a gauche).
        assert!(image(&mut app, Vec2::new(480.0, 540.0), true, false).is_empty(), "defaut d'origine reproduit");
        viewport(&mut app, Some((UVec2::ZERO, UVec2::new(960, 1080))));
        let evenements = image(&mut app, Vec2::new(480.0, 540.0), true, true);
        assert!(app.world().resource::<SourisDuJoueur1>().branchee);
        assert_eq!(evenements, ["OnEnter@Bouton", "OnMouseDown@Bouton", "OnMouseWheel@Bouton", "OnMouseUp@Bouton", "OnClick@Bouton"]);
        // Moitie droite (joueur 2) : le survol quitte le bouton, clic et molette ne font rien.
        assert_eq!(image(&mut app, Vec2::new(1440.0, 540.0), true, true), ["OnLeave@Bouton"]);
        // L'ancien point (centre de la fenetre, x = 960) est deja la moitie droite.
        assert!(image(&mut app, Vec2::new(960.0, 540.0), true, false).is_empty());
        // Fin de l'ecran partage : toute la fenetre, systemes d'origine.
        ui_scale::borner_le_format(None);
        viewport(&mut app, None);
        let ecran = ui_scale::ecran_virtuel(L, H);
        app.insert_resource(arene(ecran));
        app.insert_resource(GuiInputState::default());
        assert_eq!(image(&mut app, Vec2::new(L * 0.5, H * 0.5), true, false), ["OnEnter@Bouton", "OnMouseDown@Bouton", "OnMouseUp@Bouton", "OnClick@Bouton"]);
    }

    /// TSK-670 : ce qui est ordonne apres `gui_mouse_wheel_system` (les cameras) lit dans la meme
    /// image la molette prise par le double du joueur 1.
    #[test]
    fn la_camera_voit_la_molette_du_joueur_1_dans_la_meme_image() {
        #[derive(Resource, Default)]
        struct Lu(Vec<bool>);
        let _g = crate::interface::curseur::tests::GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        ui_scale::borner_le_format(Some(960.0 / H));
        let mut app = app(ui_scale::ecran_virtuel(L, H));
        app.init_resource::<Lu>()
            .add_systems(Update, (|m: Res<MoletteInterface>, mut lu: ResMut<Lu>| lu.0.push(m.consommee)).after(gui_mouse_wheel_system));
        viewport(&mut app, Some((UVec2::ZERO, UVec2::new(960, 1080))));
        let w = app.world_mut();
        w.query::<&mut Window>().single_mut(w).unwrap().set_cursor_position(Some(Vec2::new(480.0, 540.0)));
        let fenetre = app.world_mut().query_filtered::<Entity, With<Window>>().single(app.world()).unwrap();
        app.world_mut().write_message(MouseWheel { unit: MouseScrollUnit::Line, x: 0.0, y: -1.0, window: fenetre, phase: TouchPhase::Moved });
        app.update();
        ui_scale::borner_le_format(None);
        assert_eq!(app.world().resource::<Lu>().0, [true]);
    }

    /// Sans `gui_input_system` dans `Update` (pas de `GuiPlugin`), le branchement n'ajoute rien.
    #[test]
    fn sans_gui_plugin_rien_n_est_ajoute() {
        let mut app = App::new();
        app.add_plugins(SourisDuJoueur1Plugin);
        app.world_mut().spawn((Camera2d, Camera { viewport: Some(Viewport::default()), ..default() }, GuiCamera));
        app.update();
        app.update();
        assert!(app.world().resource::<SourisDuJoueur1>().branchee);
    }
}
