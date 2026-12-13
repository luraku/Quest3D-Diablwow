//! TSK-1002 / TSK-1104 / TSK-1106 -- le doigt et le clavier sous Android.
//!
//! Toute l'interface lit la souris (`Window::cursor_position`, `ButtonInput<MouseButton>`) et le
//! jeu lit des actions (`keybindings::action_pressed`, que la manette alimente deja). Cette couche
//! traduit les doigts vers ces deux voies, sans toucher aux systemes existants :
//! - chaque doigt prend un role a sa pose (`tactile_logique::role_de`) : bouton virtuel, souris
//!   sur un cadre de l'interface, joystick flottant (moitie gauche), camera (moitie droite) ;
//! - le joystick et les boutons posent les actions tenues (`manette::poser_les_actions`), le
//!   glisser tourne la camera (`CameraManette`), deux doigts de camera pincent le zoom ;
//! - un tap de camera est un clic gauche (cibler), un double tap un clic droit (interagir,
//!   attaquer), a la position du doigt ;
//! - un `EditBox` qui prend le focus ouvre le clavier Android, le referme en le perdant ; le texte
//!   passe par le canal de `GameActivity` (`TextInputState`), que winit 0.30 ignore.

use std::collections::{HashMap, HashSet};

use bevy::android::android_activity::input::{ImeOptions, InputType, TextInputAction, TextInputState, TextSpan};
use bevy::input::mouse::MouseButtonInput;
use bevy::input::touch::{TouchInput, TouchPhase};
use bevy::input::{ButtonState, InputSystems};
use bevy::prelude::*;
use quest3d_lua::mlua::{self, ObjectLike as _, Table as LuaTable};

use crate::keybindings::Action;
use crate::tactile_logique::{self as regles, Bouton, Effet, Geste, Role};

pub struct TactilePlugin;

impl Plugin for TactilePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Tactile>()
            .add_systems(PreUpdate, doigts_system.before(InputSystems))
            .add_systems(PreUpdate, commandes_system.after(crate::manette::lire_la_manette_system).after(crate::vue_dessus_commandes::lire_les_sticks_system))
            .add_systems(Update, (clavier_android_system, dessin_system, echelle_des_barres_system));
        // TSK-1430 : les doigts passent par la souris émulée (`doigts_system`), ramenés dans la fenêtre réduite. Le
        // pointeur tactile du picking lirait leur position brute (en pixels de l'écran) et toucherait à côté.
        app.insert_resource(bevy::picking::input::PointerInputSettings { is_touch_enabled: false, is_mouse_enabled: true });
    }
}

struct Doigt {
    role: Role,
    depart: Vec2,
    debut: f64,
    dernier: Vec2,
}

#[derive(Resource, Default)]
struct Tactile {
    doigts: HashMap<u64, Doigt>,
    /// Le doigt qui fait la souris, s'il y en a un.
    souris: Option<u64>,
    page_tournee: bool,
    tap: regles::DetecteurDeTap,
    /// Glisser et pincement accumules depuis la derniere image (pixels, metres).
    glisser: Vec2,
    zoom: f32,
    precedentes: HashSet<Action>,
    boutons: Vec<Bouton>,
    taille: Vec2,
    /// TSK-1430 : appui et relâché de la souris émulée, écrits une image après le `CursorMoved` du doigt : le picking
    /// de Bevy doit d'abord placer son pointeur au-dessus du bouton, sinon l'appui ne touche rien.
    differes: Vec<MouseButtonInput>,
}

fn en_jeu(etat: &Option<Res<State<crate::AppState>>>) -> bool {
    etat.as_ref().is_some_and(|e| *e.get() == crate::AppState::InGame)
}

/// Un cadre de l'interface prend-il ce point ? Un cadre plus grand que la moitie de l'ecran
/// (fond plein ecran qui accepte la souris) ne compte pas : il mangerait joystick et camera.
/// TSK-991 : en ecran partage, le point et l'aire sont ceux de la moitie du joueur 1 ; un doigt
/// dans la moitie droite n'est pas sur son interface.
fn sur_interface(gui: &quest3d_gui::GuiState, fenetre: &Window, point: Vec2, moitie: &crate::souris_du_joueur_1::MoitieDuJoueur1) -> bool {
    let Some(p) = crate::souris_du_joueur_1::point_d_interface_de(point, fenetre, moitie) else { return false };
    let Some(idx) = quest3d_gui::input::topmost_widget_at(gui, p) else { return false };
    let ecran = crate::souris_du_joueur_1::aire_de_l_interface(fenetre, moitie);
    gui.rects.get(&idx).is_none_or(|r| r.w * r.h < ecran * 0.5)
}

fn clic(boutons: &mut MessageWriter<MouseButtonInput>, fenetre: &mut Window, entite: Entity, position: Vec2, bouton: MouseButton) {
    fenetre.set_cursor_position(Some(position));
    boutons.write(MouseButtonInput { button: bouton, state: ButtonState::Pressed, window: entite });
    boutons.write(MouseButtonInput { button: bouton, state: ButtonState::Released, window: entite });
}

/// TSK-1430 : chaque position de la souris émulée part aussi en `CursorMoved`, seul message que lit le picking de
/// Bevy (boutons de l'interface Bevy, pages de la survie) ; `set_cursor_position` ne suffit pas sous Android.
/// Avant `InputSystems` : roles des doigts, souris, taps ; accumule glisser et pincement.
#[allow(clippy::too_many_arguments)] // systeme Bevy, un parametre par ressource ou requete
fn doigts_system(
    mut doigts: MessageReader<TouchInput>,
    mut fenetres: Query<&mut Window>,
    mut boutons_souris: MessageWriter<MouseButtonInput>,
    mut curseur: MessageWriter<CursorMoved>,
    mut t: ResMut<Tactile>,
    temps: Res<Time<Real>>,
    etat: Option<Res<State<crate::AppState>>>,
    gui: Res<quest3d_gui::GuiState>,
    mut survie: Option<ResMut<crate::survie_ui::Survie>>,
    pages_survie: Query<(), With<crate::survie_ui::PageSurvie>>,
    mut toucher_survie: ResMut<crate::survie_ui::ToucherDeSurvie>,
    moitie: crate::souris_du_joueur_1::MoitieDuJoueur1,
    mut vue: ResMut<quest3d_vue_dessus::VueDessus>,
) {
    let jeu = en_jeu(&etat);
    let maintenant = temps.elapsed_secs_f64();
    let echelle = crate::echelle_rendu::echelle_rendu();
    for b in std::mem::take(&mut t.differes) {
        boutons_souris.write(b);
    }
    for ev in doigts.read() {
        let Ok(mut fenetre) = fenetres.get_mut(ev.window) else { continue };
        // TSK-1107 : surface reduite, doigts en pixels de l'ecran ; ramenes dans la fenetre logique.
        let ev = TouchInput { position: crate::echelle_rendu::position_du_toucher(ev.position, echelle), ..*ev };
        let taille = Vec2::new(fenetre.width(), fenetre.height());
        if taille != t.taille {
            t.taille = taille;
            t.boutons = regles::disposition(taille.x, taille.y);
            info!(
                "[tactile] fenetre {:.0}x{:.0} logique, {}x{} rendus, facteur {}, echelle de rendu {echelle}",
                taille.x,
                taille.y,
                fenetre.physical_width(),
                fenetre.physical_height(),
                fenetre.scale_factor()
            );
        }
        match ev.phase {
            TouchPhase::Started => {
                // TSK-1430 : une page de la survie (interface Bevy, hors arène Lua) couvre l'écran : le doigt y clique.
                let interface = sur_interface(&gui, &fenetre, ev.position, &moitie) || !pages_survie.is_empty();
                let mut role = regles::role_de(ev.position, taille.x, &t.boutons, interface, jeu);
                // Un seul doigt fait la souris ; un second sur l'interface est ignore.
                if role == Role::Souris && t.souris.is_some() {
                    continue;
                }
                if let Role::Bouton(i) = role {
                    match t.boutons.get(i).map(|b| b.effet) {
                        Some(Effet::Page) => t.page_tournee = !t.page_tournee,
                        // TSK-1110 : le bouton dit la commande au serveur, comme si on la tapait.
                        // TSK-1157 : le bouton ouvre le choix de l'archetype, ou abandonne la partie en cours.
                        Some(Effet::Survie) => {
                            if let Some(s) = survie.as_deref_mut() {
                                s.basculer();
                                info!("[tactile] bouton Survie (partie en cours : {})", s.en_cours);
                            }
                        }
                        // TSK-1448 : comme `F6`, le choix du contexte (survie ou jeu libre).
                        Some(Effet::VueDessus) => {
                            let choix = vue.choix_mut(survie.as_deref().is_some_and(|s| s.en_cours));
                            *choix = !*choix;
                            info!("[tactile] bouton Vue : vue du dessus {}", if *choix { "activee" } else { "coupee" });
                        }
                        _ => {}
                    }
                }
                if role == Role::Souris {
                    t.souris = Some(ev.id);
                    fenetre.set_cursor_position(Some(ev.position));
                    curseur.write(CursorMoved { window: ev.window, position: ev.position, delta: None });
                    t.differes.push(MouseButtonInput { button: MouseButton::Left, state: ButtonState::Pressed, window: ev.window });
                }
                if let Role::Joystick { .. } = role {
                    // Un seul joystick : le second doigt a gauche devient camera.
                    if t.doigts.values().any(|d| matches!(d.role, Role::Joystick { .. })) {
                        role = Role::Camera;
                    }
                }
                info!("[tactile] doigt {} pose en ({:.0},{:.0}) : {role:?}", ev.id, ev.position.x, ev.position.y);
                t.doigts.insert(ev.id, Doigt { role, depart: ev.position, debut: maintenant, dernier: ev.position });
            }
            TouchPhase::Moved => {
                let cameras: Vec<(u64, Vec2)> = t.doigts.iter().filter(|(_, d)| d.role == Role::Camera).map(|(i, d)| (*i, d.dernier)).collect();
                let Some(d) = t.doigts.get_mut(&ev.id) else { continue };
                let avant = d.dernier;
                d.dernier = ev.position;
                match d.role {
                    Role::Souris => {
                        fenetre.set_cursor_position(Some(ev.position));
                        curseur.write(CursorMoved { window: ev.window, position: ev.position, delta: None });
                    }
                    Role::Camera if cameras.len() >= 2 => {
                        // Pincement : l'ecart au premier autre doigt de camera.
                        if let Some((_, autre)) = cameras.iter().find(|(i, _)| *i != ev.id) {
                            t.zoom += regles::zoom_du_pincement(avant.distance(*autre), ev.position.distance(*autre));
                        }
                    }
                    Role::Camera => t.glisser += ev.position - avant,
                    _ => {}
                }
            }
            TouchPhase::Ended | TouchPhase::Canceled => {
                let Some(d) = t.doigts.remove(&ev.id) else { continue };
                match d.role {
                    Role::Souris => {
                        t.souris = None;
                        fenetre.set_cursor_position(Some(ev.position));
                        curseur.write(CursorMoved { window: ev.window, position: ev.position, delta: None });
                        t.differes.push(MouseButtonInput { button: MouseButton::Left, state: ButtonState::Released, window: ev.window });
                        if ev.phase == TouchPhase::Ended && !pages_survie.is_empty() {
                            toucher_survie.0 = Some(ev.position);
                        }
                    }
                    // TSK-1448 : en vue du dessus, un tap a gauche (joystick pose et leve sans bouger) clique aussi.
                    Role::Camera | Role::Joystick { .. } if ev.phase == TouchPhase::Ended && (d.role == Role::Camera || vue.en_vigueur()) => match t.tap.leve(d.debut, maintenant, d.depart, ev.position) {
                        Some(Geste::Tap(p)) => {
                            info!("[tactile] tap en ({:.0},{:.0}) : clic gauche", p.x, p.y);
                            clic(&mut boutons_souris, &mut fenetre, ev.window, p, MouseButton::Left);
                        }
                        Some(Geste::DoubleTap(p)) => {
                            info!("[tactile] double tap en ({:.0},{:.0}) : clic droit", p.x, p.y);
                            clic(&mut boutons_souris, &mut fenetre, ev.window, p, MouseButton::Right);
                        }
                        None => {}
                    },
                    _ => {}
                }
            }
        }
    }
}

/// Apres la manette : actions tenues, rotation et zoom de la camera.
fn commandes_system(
    mut t: ResMut<Tactile>,
    mut camera: ResMut<crate::manette::CameraManette>,
    mut suivi: Query<&mut crate::camera_follow::FollowCamera>,
    vue: Res<quest3d_vue_dessus::VueDessus>,
    mut sticks: ResMut<crate::vue_dessus_commandes::SticksDuDessus>,
) {
    let rayon = regles::RAYON_JOYSTICK * t.taille.y;
    let mut actions = HashSet::new();
    for d in t.doigts.values() {
        match d.role {
            // TSK-1448 : en vue du dessus, le joystick passe en analogique par le stick du mode (relatif a l'ecran).
            Role::Joystick { origine } if vue.en_vigueur() => sticks.gauche = regles::stick_du_dessus(regles::deflexion(origine, d.dernier, rayon)),
            Role::Joystick { origine } => actions.extend(regles::actions_du_joystick(regles::deflexion(origine, d.dernier, rayon))),
            Role::Bouton(i) => {
                if let Some(a) = t.boutons.get(i).and_then(|b| regles::action_du_bouton(b.effet, t.page_tournee)) {
                    actions.insert(a);
                }
            }
            _ => {}
        }
    }
    if actions != t.precedentes || !actions.is_empty() {
        crate::manette::poser_les_actions(actions.clone(), &t.precedentes);
        t.precedentes = actions;
    }
    if t.glisser != Vec2::ZERO {
        camera.0 += regles::rotation_du_glisser(t.glisser);
        t.glisser = Vec2::ZERO;
    }
    if t.zoom != 0.0 {
        for mut f in &mut suivi {
            f.distance = (f.distance + t.zoom).clamp(3.0, 30.0);
        }
        t.zoom = 0.0;
    }
}

#[derive(Component)]
struct CoucheTactile;

#[derive(Component)]
struct BoutonDessine(usize);

/// TSK-1110 : le texte du bouton « Survie », qui devient « Stop » pendant une partie.
#[derive(Component)]
struct LibelleSurvie;

#[derive(Component)]
struct Anneau;

#[derive(Component)]
struct Manche;

const FOND: Color = Color::srgba(0.05, 0.05, 0.08, 0.40);
const FOND_TENU: Color = Color::srgba(0.85, 0.7, 0.25, 0.55);

fn rond(zone: Rect) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(zone.min.x),
        top: Val::Px(zone.min.y),
        width: Val::Px(zone.width()),
        height: Val::Px(zone.height()),
        border: UiRect::all(Val::Px(2.0)),
        border_radius: BorderRadius::MAX,
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        ..default()
    }
}

/// Boutons et joystick, semi-transparents, en jeu seulement.
fn dessin_system(
    mut commands: Commands,
    t: Res<Tactile>,
    etat: Option<Res<State<crate::AppState>>>,
    fenetres: Query<&Window>,
    couche: Query<Entity, With<CoucheTactile>>,
    mut dessines: Query<(&BoutonDessine, &mut BackgroundColor), Without<Anneau>>,
    mut anneau: Query<(&mut Node, &mut Visibility), (With<Anneau>, Without<Manche>)>,
    mut manche: Query<(&mut Node, &mut Visibility), (With<Manche>, Without<Anneau>)>,
    mut libelles_survie: Query<&mut Text, With<LibelleSurvie>>,
    survie: Option<Res<crate::survie_ui::Survie>>,
    vue: Res<quest3d_vue_dessus::VueDessus>,
) {
    let survie_en_cours = survie.as_ref().is_some_and(|s| s.en_cours);
    let vue_en_vigueur = vue.en_vigueur();
    let jeu = en_jeu(&etat);
    let existante = couche.single().ok();
    if !jeu {
        if let Some(e) = existante {
            commands.entity(e).despawn();
        }
        return;
    }
    let Some(fenetre) = fenetres.iter().next() else { return };
    let boutons = if t.boutons.is_empty() { regles::disposition(fenetre.width(), fenetre.height()) } else { t.boutons.clone() };
    if existante.is_none() {
        commands
            .spawn((Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() }, GlobalZIndex(900), CoucheTactile))
            .with_children(|c| {
                for (i, b) in boutons.iter().enumerate() {
                    let texte = (Text::new(b.libelle), TextFont { font_size: bevy::text::FontSize::Px(b.zone.height() * 0.3), ..default() }, TextColor(Color::srgba(1.0, 1.0, 1.0, 0.85)));
                    let mut bouton = c.spawn((rond(b.zone), BackgroundColor(FOND), BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.45)), BoutonDessine(i)));
                    if b.effet == Effet::Survie {
                        bouton.with_child((texte, LibelleSurvie));
                    } else {
                        bouton.with_child(texte);
                    }
                }
                c.spawn((rond(Rect::new(0.0, 0.0, 1.0, 1.0)), BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.20)), BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.35)), Visibility::Hidden, Anneau));
                c.spawn((rond(Rect::new(0.0, 0.0, 1.0, 1.0)), BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.45)), Visibility::Hidden, Manche));
            });
        return;
    }
    let tenus: HashSet<usize> = t.doigts.values().filter_map(|d| if let Role::Bouton(i) = d.role { Some(i) } else { None }).collect();
    for (b, mut fond) in &mut dessines {
        let allume = match boutons.get(b.0).map(|x| x.effet) {
            Some(Effet::Page) => t.page_tournee,
            Some(Effet::Survie) => survie_en_cours,
            Some(Effet::VueDessus) => vue_en_vigueur,
            _ => false,
        };
        let voulu = if tenus.contains(&b.0) || allume { FOND_TENU } else { FOND };
        if fond.0 != voulu {
            fond.0 = voulu;
        }
    }
    let libelle = if survie_en_cours { "Stop" } else { "Survie" };
    for mut texte in &mut libelles_survie {
        if texte.0 != libelle {
            texte.0 = libelle.to_string();
        }
    }
    let rayon = regles::RAYON_JOYSTICK * fenetre.height();
    let joystick = t.doigts.values().find_map(|d| if let Role::Joystick { origine } = d.role { Some((origine, d.dernier)) } else { None });
    if let (Ok((mut na, mut va)), Ok((mut nm, mut vm))) = (anneau.single_mut(), manche.single_mut()) {
        match joystick {
            Some((origine, point)) => {
                let d = regles::deflexion(origine, point, rayon);
                let centre = origine + Vec2::new(d.x, -d.y) * rayon;
                *na = rond(Rect::from_center_half_size(origine, Vec2::splat(rayon)));
                *nm = rond(Rect::from_center_half_size(centre, Vec2::splat(rayon * 0.4)));
                *va = Visibility::Visible;
                *vm = Visibility::Visible;
            }
            None => {
                *va = Visibility::Hidden;
                *vm = Visibility::Hidden;
            }
        }
    }
}

/// Texte d'un `EditBox` : sur sa table Lua s'il en a une (FrameXML), sinon dans l'arene (champs
/// natifs).
fn lire(gui: &quest3d_gui::GuiState, lua: Option<&mlua::Lua>, idx: usize) -> String {
    let Some(noeud) = gui.arena.nodes.get(idx) else { return String::new() };
    if let Some(cadre) = lua.and_then(|l| l.globals().get::<LuaTable>(noeud.name.as_str()).ok()) {
        return quest3d_lua::clavier::lire_texte(&cadre);
    }
    noeud.text.clone().unwrap_or_default()
}

fn ecrire(gui: &mut quest3d_gui::GuiState, lua: Option<&mlua::Lua>, idx: usize, texte: &str) {
    let Some(noeud) = gui.arena.nodes.get_mut(idx) else { return };
    if let Some(l) = lua {
        if l.globals().get::<LuaTable>(noeud.name.as_str()).is_ok() {
            let _ = l.load("local b = _G[select(1, ...)]; b:SetText(select(2, ...))").call::<()>((noeud.name.clone(), texte.to_string()));
        }
    }
    noeud.text = Some(texte.to_string());
    gui.dirty = true;
}

fn etat(texte: &str) -> TextInputState {
    let fin = texte.len();
    TextInputState { text: texte.to_string(), selection: TextSpan { start: fin, end: fin }, compose_region: None }
}

/// TSK-1106 C01 : le clavier selon le champ. Mot de passe : saisie masquee, sans suggestions (une
/// suggestion acceptee ajoutait un espace final, refuse par le serveur) ; port : chiffres ; le
/// reste sans suggestions non plus (comptes, serveurs). Sans `IME_FLAG_NO_FULLSCREEN`, le clavier
/// en paysage affiche le texte saisi au-dessus de ses touches (TSK-1106 C03).
fn type_de_saisie(noeud: &quest3d_gui::WidgetNode) -> InputType {
    if noeud.is_password {
        InputType::TYPE_CLASS_TEXT | InputType::TYPE_TEXT_VARIATION_PASSWORD | InputType::TYPE_TEXT_FLAG_NO_SUGGESTIONS
    } else if noeud.name.contains("Port") {
        InputType::TYPE_CLASS_NUMBER
    } else {
        InputType::TYPE_CLASS_TEXT | InputType::TYPE_TEXT_FLAG_NO_SUGGESTIONS
    }
}

/// `suivi` : le champ focalise et le dernier texte connu des deux cotes.
/// TSK-1430 : échelle des barres d'action du bas sous Android (dessin et zone de toucher, qui suivent l'échelle du
/// cadre). `QUEST3D_ECHELLE_BARRES`, 1,3 par défaut : plus grand, la barre passerait sous les boutons du pouce.
const BARRES_DU_BAS: [&str; 3] = ["MainMenuBar", "MultiBarBottomLeft", "MultiBarBottomRight"];

fn echelle_des_barres_system(etat: Option<Res<State<crate::AppState>>>, runtime: Option<Res<crate::gui_bridge::LuaRuntime>>, mut posee: Local<bool>) {
    if !en_jeu(&etat) {
        *posee = false;
        return;
    }
    let (false, Some(runtime)) = (*posee, runtime) else { return };
    let Ok(moteur) = runtime.0.read() else { return };
    let echelle: f32 = quest3d_plateforme::env::var("QUEST3D_ECHELLE_BARRES").ok().and_then(|v| v.parse().ok()).unwrap_or(1.3);
    let mut faites = 0;
    for nom in BARRES_DU_BAS {
        if let Ok(cadre) = moteur.lua.globals().get::<LuaTable>(nom) {
            faites += usize::from(cadre.call_method::<()>("SetScale", echelle).is_ok());
        }
    }
    // La barre principale vient du FrameXML, monté peu après l'entrée en jeu : on réessaie jusqu'à elle.
    if faites > 0 && moteur.lua.globals().get::<LuaTable>("MainMenuBar").is_ok() {
        info!("[tactile] barres du bas a l'echelle {echelle} ({faites} cadres)");
        *posee = true;
    }
}

fn clavier_android_system(
    focus: Res<quest3d_gui::GuiFocusState>,
    mut gui: ResMut<quest3d_gui::GuiState>,
    runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut suivi: Local<Option<(usize, String)>>,
) {
    let Some(app) = bevy::android::ANDROID_APP.get() else { return };
    let moteur = runtime.as_ref().and_then(|r| r.0.read().ok());
    let lua = moteur.as_ref().map(|m| &m.lua);
    let champ = focus.focused.filter(|&i| gui.arena.nodes.get(i).is_some_and(|n| n.kind == Some(quest3d_gui::WidgetKind::EditBox)));

    if champ != suivi.as_ref().map(|(i, _)| *i) {
        match champ {
            Some(idx) => {
                let texte = lire(&gui, lua, idx);
                let noeud = &gui.arena.nodes[idx];
                info!("[tactile] focus -> {} (mot de passe : {})", noeud.name, noeud.is_password);
                app.set_ime_editor_info(type_de_saisie(noeud), TextInputAction::Done, ImeOptions::empty());
                app.set_text_input_state(etat(&texte));
                app.show_soft_input(true);
                *suivi = Some((idx, texte));
            }
            None => {
                info!("[tactile] focus perdu");
                app.hide_soft_input(false);
                *suivi = None;
            }
        }
        return;
    }
    let Some((idx, connu)) = suivi.as_mut() else { return };
    let du_clavier = app.text_input_state().text;
    if du_clavier != *connu {
        // Frappe au clavier Android (lettres, correction, effacement d'un texte non vide).
        ecrire(&mut gui, lua, *idx, &du_clavier);
        *connu = du_clavier;
    } else {
        // Le champ a change par ailleurs (clavier physique, DeX, Retour arriere sur un texte vide).
        let du_champ = lire(&gui, lua, *idx);
        if du_champ != *connu {
            app.set_text_input_state(etat(&du_champ));
            *connu = du_champ;
        }
    }
}
