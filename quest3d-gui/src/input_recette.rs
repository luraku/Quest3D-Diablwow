//! TSK-1423 : recette de `gui_input_system`, posée AVANT son découpage.
//!
//! Chaque test rejoue une séquence d'événements souris (position du curseur,
//! appuis et relâchements, temps) dans une application Bevy sans fenêtre réelle
//! — une entité `Window` dont on pose le curseur — et fige la suite exacte des
//! `GuiInputEvent` produits, image par image, ainsi que les effets de bord
//! (focus, survol, `GuiState` modifié ou non, ancre d'un cadre déplacé).
//!
//! Ces tests passent sur la fonction d'origine (225 lignes) et doivent passer
//! à l'identique après le découpage en survol / glisser / clic.

use super::*;
use crate::widget::{FrameStrata, Rect, WidgetArena, WidgetKind, WidgetNode};
use std::time::Duration;

/// Fenêtre 4:3 de 768 px de haut : une unité d'interface vaut un pixel et
/// aucune bande latérale n'est retirée, quel que soit le format borné.
const LARGEUR: f32 = 1024.0;
const HAUTEUR: f32 = 768.0;

#[derive(Resource, Default)]
struct Journal {
    evenements: Vec<String>,
    etat_modifie: bool,
}

fn collecter(mut lus: MessageReader<GuiInputEvent>, state: Res<GuiState>, mut journal: ResMut<Journal>) {
    for ev in lus.read() {
        let mut ligne = format!("{}@{}", ev.script, ev.widget_name);
        if let Some(b) = &ev.button {
            ligne.push_str(&format!("[{b}]"));
        }
        if let Some(d) = ev.delta {
            ligne.push_str(&format!("={d:.2}"));
        }
        if ev.position.is_some() {
            ligne.push_str("+pos");
        }
        journal.evenements.push(ligne);
    }
    journal.etat_modifie = state.is_changed();
}

/// Arène de la recette, rectangles posés à la main (repère WoW, origine bas-gauche).
///
/// - `Sac` : cadre déplaçable (100,100)-(400,300), contient deux cases glissables
///   `ContainerFrame1Item1` (110,110) et `ContainerFrame1Item2` (160,110), 40x40 ;
///   `ContainerFrame1Item1Icone` est la texture (décor) de la première case.
/// - `Bouton` : bouton ordinaire (500,100) 80x30.
/// - `Saisie` : champ texte (500,200) 100x20.
/// - `Glissiere` : glissière horizontale (500,300) 200x20.
/// - Le reste de l'écran est vide.
fn arene() -> GuiState {
    let mut arena = WidgetArena::default();
    let mut rects = std::collections::HashMap::new();
    let mut ajouter = |arena: &mut WidgetArena, mut n: WidgetNode, parent: Option<usize>, r: Rect| {
        n.parent = parent;
        n.strata = FrameStrata::Medium;
        let i = arena.push(n);
        if let Some(p) = parent {
            arena.nodes[p].children.push(i);
        }
        rects.insert(i, r);
        i
    };
    let mut sac = WidgetNode::new("Sac", Some(WidgetKind::Frame));
    sac.movable = true;
    sac.mouse_enabled = true;
    let s = ajouter(&mut arena, sac, None, Rect { x: 100.0, y: 100.0, w: 300.0, h: 200.0 });
    let mut c1 = WidgetNode::new("ContainerFrame1Item1", Some(WidgetKind::Button));
    c1.scripts.insert("OnDragStart".into(), String::new());
    c1.scripts.insert("OnReceiveDrag".into(), String::new());
    let c1 = ajouter(&mut arena, c1, Some(s), Rect { x: 110.0, y: 110.0, w: 40.0, h: 40.0 });
    ajouter(&mut arena, WidgetNode::new("ContainerFrame1Item1Icone", Some(WidgetKind::Texture)), Some(c1), Rect { x: 112.0, y: 112.0, w: 36.0, h: 36.0 });
    let mut c2 = WidgetNode::new("ContainerFrame1Item2", Some(WidgetKind::Button));
    c2.scripts.insert("OnDragStart".into(), String::new());
    c2.scripts.insert("OnReceiveDrag".into(), String::new());
    ajouter(&mut arena, c2, Some(s), Rect { x: 160.0, y: 110.0, w: 40.0, h: 40.0 });
    ajouter(&mut arena, WidgetNode::new("Bouton", Some(WidgetKind::Button)), None, Rect { x: 500.0, y: 100.0, w: 80.0, h: 30.0 });
    ajouter(&mut arena, WidgetNode::new("Saisie", Some(WidgetKind::EditBox)), None, Rect { x: 500.0, y: 200.0, w: 100.0, h: 20.0 });
    ajouter(&mut arena, WidgetNode::new("Glissiere", Some(WidgetKind::Slider)), None, Rect { x: 500.0, y: 300.0, w: 200.0, h: 20.0 });
    GuiState { arena, rects, screen: Rect { x: 0.0, y: 0.0, w: LARGEUR, h: HAUTEUR }, ..Default::default() }
}

const SUR_CASE1: Vec2 = Vec2::new(130.0, 130.0);
const SUR_CASE2: Vec2 = Vec2::new(180.0, 130.0);
const SUR_FOND_DU_SAC: Vec2 = Vec2::new(300.0, 250.0);
const SUR_BOUTON: Vec2 = Vec2::new(540.0, 115.0);
const SUR_SAISIE: Vec2 = Vec2::new(550.0, 210.0);
const DANS_LE_VIDE: Vec2 = Vec2::new(900.0, 700.0);

struct Banc {
    app: App,
}

impl Banc {
    fn new(state: GuiState) -> Self {
        let mut app = App::new();
        app.add_message::<GuiInputEvent>();
        app.init_resource::<Time>();
        app.init_resource::<ButtonInput<MouseButton>>();
        app.insert_resource(state);
        app.init_resource::<GuiInputState>();
        app.init_resource::<GuiFocusState>();
        app.init_resource::<Journal>();
        let mut fenetre = Window::default();
        fenetre.resolution.set(LARGEUR, HAUTEUR);
        fenetre.resolution.set_scale_factor_override(Some(1.0));
        app.world_mut().spawn(fenetre);
        app.add_systems(Update, (gui_input_system, collecter.after(gui_input_system)));
        Self { app }
    }

    fn curseur(&mut self, point: Option<Vec2>) {
        let pos = point.map(|p| screen_to_window(p, LARGEUR, HAUTEUR));
        let mut q = self.app.world_mut().query::<&mut Window>();
        let mut w = q.single_mut(self.app.world_mut()).unwrap();
        w.set_cursor_position(pos);
    }

    fn souris(&mut self) -> Mut<'_, ButtonInput<MouseButton>> {
        self.app.world_mut().resource_mut::<ButtonInput<MouseButton>>()
    }

    fn avancer(&mut self, secondes: f32) {
        self.app.world_mut().resource_mut::<Time>().advance_by(Duration::from_secs_f32(secondes));
    }

    /// Une image : rend les événements produits, puis efface les fronts
    /// (`just_pressed`/`just_released`) comme le ferait `InputPlugin`.
    fn image(&mut self) -> Vec<String> {
        self.app.update();
        self.souris().clear();
        std::mem::take(&mut self.app.world_mut().resource_mut::<Journal>().evenements)
    }

    fn a(&mut self, point: Vec2) -> Vec<String> {
        self.curseur(Some(point));
        self.image()
    }

    fn appui(&mut self, b: MouseButton) -> Vec<String> {
        self.souris().press(b);
        self.image()
    }

    fn relache(&mut self, b: MouseButton) -> Vec<String> {
        self.souris().release(b);
        self.image()
    }

    fn etat_modifie(&self) -> bool {
        self.app.world().resource::<Journal>().etat_modifie
    }

    fn entree(&self) -> &GuiInputState {
        self.app.world().resource::<GuiInputState>()
    }

    fn gui(&self) -> &GuiState {
        self.app.world().resource::<GuiState>()
    }

    fn focus(&self) -> Option<String> {
        let f = self.app.world().resource::<GuiFocusState>().focused?;
        Some(self.gui().arena.nodes[f].name.clone())
    }
}

fn v(lignes: &[&str]) -> Vec<String> {
    lignes.iter().map(|s| s.to_string()).collect()
}

/// Survol : entrée, passage d'un widget à l'autre, décor qui remonte à son
/// bouton, sortie dans le vide, curseur hors de la fenêtre.
#[test]
fn recette_survol() {
    let mut b = Banc::new(arene());
    b.image();
    assert_eq!(b.a(SUR_BOUTON), v(&["OnEnter@Bouton"]));
    assert!(b.etat_modifie(), "un changement de survol marque l'interface (couche HIGHLIGHT)");
    assert!(b.gui().dirty);
    assert_eq!(b.entree().hovered_nom.as_deref(), Some("Bouton"));
    assert_eq!(b.a(SUR_BOUTON + Vec2::new(5.0, 0.0)), v(&[]));
    assert!(!b.etat_modifie(), "sans changement de survol, l'interface n'est pas touchée");
    // L'icône (texture) remonte au bouton qui la porte.
    assert_eq!(b.a(SUR_CASE1), v(&["OnLeave@Bouton", "OnEnter@ContainerFrame1Item1"]));
    assert_eq!(b.a(SUR_CASE2), v(&["OnLeave@ContainerFrame1Item1", "OnEnter@ContainerFrame1Item2"]));
    assert_eq!(b.a(SUR_FOND_DU_SAC), v(&["OnLeave@ContainerFrame1Item2", "OnEnter@Sac"]));
    assert_eq!(b.a(DANS_LE_VIDE), v(&["OnLeave@Sac"]));
    assert_eq!(b.entree().hovered, None);
    assert_eq!(b.a(SUR_BOUTON), v(&["OnEnter@Bouton"]));
    b.curseur(None);
    assert_eq!(b.image(), v(&["OnLeave@Bouton"]), "curseur sorti de la fenêtre");
    assert_eq!(b.image(), v(&[]));
}

/// Clic gauche et droit sur un bouton, double-clic, clic lent, clic dans le vide.
#[test]
fn recette_clic() {
    let mut b = Banc::new(arene());
    b.a(SUR_BOUTON);
    assert_eq!(b.appui(MouseButton::Left), v(&["OnMouseDown@Bouton[LeftButton]+pos"]));
    assert!(!b.etat_modifie(), "un appui ne touche pas l'interface");
    assert_eq!(b.entree().pressed_nom.as_deref(), Some("Bouton"));
    assert_eq!(b.relache(MouseButton::Left), v(&["OnMouseUp@Bouton[LeftButton]+pos", "OnClick@Bouton[LeftButton]+pos"]));
    assert_eq!((b.entree().pressed, b.entree().press_pos), (None, None));
    // Second clic rapide : double-clic.
    b.avancer(0.2);
    b.appui(MouseButton::Left);
    assert_eq!(
        b.relache(MouseButton::Left),
        v(&["OnMouseUp@Bouton[LeftButton]+pos", "OnClick@Bouton[LeftButton]+pos", "OnDoubleClick@Bouton[LeftButton]+pos"])
    );
    // Troisième clic rapide : pas de second double.
    b.avancer(0.1);
    b.appui(MouseButton::Left);
    assert_eq!(b.relache(MouseButton::Left), v(&["OnMouseUp@Bouton[LeftButton]+pos", "OnClick@Bouton[LeftButton]+pos"]));
    // Clic lent : pas de double.
    b.avancer(1.0);
    b.appui(MouseButton::Left);
    assert_eq!(b.relache(MouseButton::Left), v(&["OnMouseUp@Bouton[LeftButton]+pos", "OnClick@Bouton[LeftButton]+pos"]));
    // Clic droit : jamais de double.
    assert_eq!(b.appui(MouseButton::Right), v(&["OnMouseDown@Bouton[RightButton]+pos"]));
    assert_eq!(b.relache(MouseButton::Right), v(&["OnMouseUp@Bouton[RightButton]+pos", "OnClick@Bouton[RightButton]+pos"]));
    b.appui(MouseButton::Right);
    assert_eq!(b.relache(MouseButton::Right), v(&["OnMouseUp@Bouton[RightButton]+pos", "OnClick@Bouton[RightButton]+pos"]));
    // Dans le vide : rien.
    b.a(DANS_LE_VIDE);
    assert_eq!(b.appui(MouseButton::Left), v(&[]));
    assert_eq!(b.relache(MouseButton::Left), v(&[]));
}

/// Appui sur un bouton, relâché ailleurs : `OnMouseUp` revient au bouton
/// appuyé, pas d'`OnClick` ; relâché dans le vide : idem.
#[test]
fn recette_relachement_ailleurs() {
    let mut b = Banc::new(arene());
    b.a(SUR_BOUTON);
    b.appui(MouseButton::Left);
    // Le bouton n'est ni glissable ni dans un cadre déplaçable : aucun glisser.
    assert_eq!(b.a(SUR_SAISIE), v(&["OnLeave@Bouton", "OnEnter@Saisie"]));
    assert_eq!(b.entree().dragging, None);
    assert_eq!(b.relache(MouseButton::Left), v(&["OnMouseUp@Bouton[LeftButton]+pos"]));
    b.a(SUR_BOUTON);
    b.appui(MouseButton::Left);
    b.a(DANS_LE_VIDE);
    assert_eq!(b.relache(MouseButton::Left), v(&["OnMouseUp@Bouton[LeftButton]+pos"]));
    // Relâché sans appui préalable dans le vide : rien.
    assert_eq!(b.relache(MouseButton::Left), v(&[]));
}

/// Focus : un appui gauche sur un champ texte le prend, sur un bouton ou dans
/// le vide le rend ; l'appui droit agit pareil.
#[test]
fn recette_focus() {
    let mut b = Banc::new(arene());
    b.a(SUR_SAISIE);
    b.appui(MouseButton::Left);
    assert_eq!(b.focus().as_deref(), Some("Saisie"));
    b.relache(MouseButton::Left);
    assert_eq!(b.focus().as_deref(), Some("Saisie"));
    b.a(SUR_BOUTON);
    b.appui(MouseButton::Left);
    assert_eq!(b.focus(), None);
    b.relache(MouseButton::Left);
    b.a(SUR_SAISIE);
    b.appui(MouseButton::Right);
    assert_eq!(b.focus().as_deref(), Some("Saisie"));
    b.relache(MouseButton::Right);
    b.a(DANS_LE_VIDE);
    b.appui(MouseButton::Left);
    assert_eq!(b.focus(), None);
}

/// Glisser d'objet : sous le seuil rien ne part ; au-delà, `OnDragStart` sur
/// la case (et non sur son icône), puis au relâché `OnDragStop` sur la source
/// et `OnReceiveDrag` sur la cible, sans `OnMouseUp` ni `OnClick`.
#[test]
fn recette_glisser_d_objet() {
    let mut b = Banc::new(arene());
    b.a(SUR_CASE1);
    assert_eq!(b.appui(MouseButton::Left), v(&["OnMouseDown@ContainerFrame1Item1[LeftButton]+pos"]));
    // 6 unités : sous le seuil de 8.
    assert_eq!(b.a(SUR_CASE1 + Vec2::new(6.0, 0.0)), v(&[]));
    assert_eq!(b.entree().dragging, None);
    // 12 unités : glisser d'objet, la fenêtre ne bouge pas.
    assert_eq!(b.a(SUR_CASE1 + Vec2::new(12.0, 0.0)), v(&["OnDragStart@ContainerFrame1Item1[LeftButton]"]));
    assert_eq!(b.entree().drag_kind, Some(DragKind::Item));
    assert!(!b.etat_modifie(), "un glisser d'objet ne touche pas l'arène");
    // Une seule fois.
    assert_eq!(b.a(SUR_CASE1 + Vec2::new(20.0, 0.0)), v(&[]));
    assert_eq!(b.a(SUR_CASE2), v(&["OnLeave@ContainerFrame1Item1", "OnEnter@ContainerFrame1Item2"]));
    assert_eq!(
        b.relache(MouseButton::Left),
        v(&["OnDragStop@ContainerFrame1Item1[LeftButton]", "OnReceiveDrag@ContainerFrame1Item2[LeftButton]"])
    );
    let e = b.entree();
    assert_eq!((e.dragging, e.drag_kind, e.pressed, e.press_pos, e.last_drag_pos), (None, None, None, None, None));
    assert!(!b.gui().arena.nodes[0].anchors.iter().any(|a| a.offset_x != 0.0), "le sac n'a pas bougé");
}

/// Glisser d'objet relâché sur sa source, puis dans le vide : `OnDragStop` seul.
/// Le relâché droit pendant un glisser gauche le termine aussi.
#[test]
fn recette_glisser_sans_cible() {
    let mut b = Banc::new(arene());
    b.a(SUR_CASE1);
    b.appui(MouseButton::Left);
    assert_eq!(b.a(SUR_CASE1 + Vec2::new(10.0, 10.0)), v(&["OnDragStart@ContainerFrame1Item1[LeftButton]"]));
    assert_eq!(b.relache(MouseButton::Left), v(&["OnDragStop@ContainerFrame1Item1[LeftButton]"]));

    b.a(SUR_CASE1);
    b.appui(MouseButton::Left);
    b.a(SUR_CASE1 + Vec2::new(10.0, 10.0));
    assert_eq!(b.a(DANS_LE_VIDE), v(&["OnLeave@ContainerFrame1Item1"]));
    assert_eq!(b.relache(MouseButton::Left), v(&["OnDragStop@ContainerFrame1Item1[LeftButton]"]));

    // Glisser entamé depuis l'icône (décor) : la source est la case.
    b.a(Vec2::new(115.0, 115.0));
    b.appui(MouseButton::Left);
    assert_eq!(b.a(Vec2::new(135.0, 115.0)), v(&["OnDragStart@ContainerFrame1Item1[LeftButton]"]));
    // Clic droit pendant le glisser gauche : l'appui droit est vu, son
    // relâché clôt le glisser sous le nom du bouton droit.
    assert_eq!(b.appui(MouseButton::Right), v(&["OnMouseDown@ContainerFrame1Item1[RightButton]+pos"]));
    assert_eq!(b.relache(MouseButton::Right), v(&["OnDragStop@ContainerFrame1Item1[RightButton]"]));
    // Le bouton gauche est toujours tenu mais le glisser est clos : il ne repart pas
    // (plus de point d'appui).
    assert_eq!(b.a(Vec2::new(160.0, 160.0)), v(&["OnLeave@ContainerFrame1Item1", "OnEnter@Sac"]));
    assert_eq!(b.entree().dragging, None);
}

/// Un appui droit ne glisse jamais.
#[test]
fn recette_appui_droit_ne_glisse_pas() {
    let mut b = Banc::new(arene());
    b.a(SUR_CASE1);
    b.appui(MouseButton::Right);
    assert_eq!(b.a(SUR_CASE1 + Vec2::new(15.0, 0.0)), v(&[]));
    assert_eq!(b.entree().dragging, None);
    assert_eq!(b.relache(MouseButton::Right), v(&["OnMouseUp@ContainerFrame1Item1[RightButton]+pos", "OnClick@ContainerFrame1Item1[RightButton]+pos"]));
}

/// Déplacement d'un cadre `movable` : l'ancre suit le curseur, l'interface est
/// marquée, et le relâché annonce `__cadre_deplace` (pas d'`OnClick`).
#[test]
fn recette_deplacement_de_cadre() {
    let mut b = Banc::new(arene());
    b.a(SUR_FOND_DU_SAC);
    assert_eq!(b.appui(MouseButton::Left), v(&["OnMouseDown@Sac[LeftButton]+pos"]));
    // Franchissement du seuil : le cadre est pris mais ne bouge pas encore.
    assert_eq!(b.a(SUR_FOND_DU_SAC + Vec2::new(10.0, 0.0)), v(&[]));
    assert_eq!(b.entree().drag_kind, Some(DragKind::Window(0)));
    assert!(b.gui().arena.nodes[0].anchors.is_empty());
    assert!(!b.etat_modifie());
    // Mouvement suivant : ancre créée au décalage.
    assert_eq!(b.a(SUR_FOND_DU_SAC + Vec2::new(30.0, -5.0)), v(&[]));
    assert!(b.etat_modifie());
    let a = &b.gui().arena.nodes[0].anchors[0];
    assert_eq!((a.offset_x, a.offset_y), (20.0, -5.0));
    assert!(b.gui().dirty);
    // Immobile : rien ne bouge, l'interface n'est pas touchée.
    // Immobile : l'ancre ne bouge pas. (Le survol, lui, change : la remise en
    // page d'une arène sans ancres a déplacé les autres widgets sous le curseur.)
    b.image();
    let a = &b.gui().arena.nodes[0].anchors[0];
    assert_eq!((a.offset_x, a.offset_y), (20.0, -5.0));
    // Mouvement suivant : l'ancre existante se décale.
    b.a(SUR_FOND_DU_SAC + Vec2::new(40.0, 5.0));
    let a = &b.gui().arena.nodes[0].anchors[0];
    assert_eq!((a.offset_x, a.offset_y), (30.0, 5.0));
    let evs = b.relache(MouseButton::Left);
    assert_eq!(evs, v(&["__cadre_deplace@Sac"]), "ni OnMouseUp ni OnClick");
    assert_eq!((b.entree().dragging, b.entree().drag_kind), (None, None));
}

/// Glissière : l'appui annonce la position, le glisser la suit, une position
/// identique ne se répète pas, le relâché libère.
#[test]
fn recette_glissiere() {
    let mut b = Banc::new(arene());
    b.a(Vec2::new(550.0, 310.0));
    assert_eq!(
        b.appui(MouseButton::Left),
        v(&["OnMouseDown@Glissiere[LeftButton]+pos", "__glissiere@Glissiere=0.25"])
    );
    assert_eq!(b.a(Vec2::new(650.0, 310.0)), v(&["__glissiere@Glissiere=0.75"]));
    assert_eq!(b.a(Vec2::new(650.0, 315.0)), v(&[]));
    // Hors de la glissière, la valeur reste bornée.
    assert_eq!(b.a(Vec2::new(900.0, 310.0)), v(&["OnLeave@Glissiere", "__glissiere@Glissiere=1.00"]));
    assert_eq!(b.relache(MouseButton::Left), v(&["OnMouseUp@Glissiere[LeftButton]+pos"]));
    assert_eq!(b.entree().glissiere, None, "relâchée à l'image du relâché");
    assert_eq!(b.a(Vec2::new(550.0, 310.0)), v(&["OnEnter@Glissiere"]));
}

/// Une arène rechargée plus petite purge les indices devenus invalides, sans
/// `OnLeave` vers un widget disparu.
#[test]
fn recette_arene_rechargee() {
    let mut b = Banc::new(arene());
    b.a(SUR_CASE1);
    b.appui(MouseButton::Left);
    b.a(SUR_CASE1 + Vec2::new(12.0, 0.0));
    assert!(b.entree().dragging.is_some());
    // Arène réduite au seul bouton.
    {
        let mut arena = WidgetArena::default();
        let i = arena.push(WidgetNode::new("Bouton", Some(WidgetKind::Button)));
        let mut rects = std::collections::HashMap::new();
        rects.insert(i, Rect { x: 500.0, y: 100.0, w: 80.0, h: 30.0 });
        let mut g = b.app.world_mut().resource_mut::<GuiState>();
        g.arena = arena;
        g.rects = rects;
    }
    // Le survol (case 1, indice 1) n'existe plus par son nom : effacé sans OnLeave.
    assert_eq!(b.a(DANS_LE_VIDE), v(&[]));
    let e = b.entree();
    assert_eq!((e.hovered, e.pressed, e.pressed_nom.as_deref(), e.press_pos), (None, None, None, None));
    assert_eq!((e.dragging, e.drag_kind), (None, None));
    assert_eq!(b.relache(MouseButton::Left), v(&[]));
    assert_eq!(b.a(SUR_BOUTON), v(&["OnEnter@Bouton"]));
}

// --- Tests par fonction (après découpage) -----------------------------------
//
// Chaque responsabilité se teste seule, sans application Bevy, sur l'arène de
// la recette : la cible est donnée par `topmost_widget_at`, la souris par une
// `SourisDeLImage` construite à la main.

fn noms(sortie: &[GuiInputEvent]) -> Vec<String> {
    sortie.iter().map(|e| format!("{}@{}", e.script, e.widget_name)).collect()
}

fn idx(state: &GuiState, nom: &str) -> usize {
    state.arena.find(nom).unwrap()
}

#[test]
fn survoler_n_emet_qu_aux_changements() {
    let state = arene();
    let mut entree = GuiInputState::default();
    let mut sortie = Vec::new();
    let bouton = topmost_widget_at(&state, SUR_BOUTON);
    assert!(survoler(&state, &mut entree, bouton, &mut sortie));
    assert!(!survoler(&state, &mut entree, bouton, &mut sortie));
    assert!(survoler(&state, &mut entree, None, &mut sortie));
    assert_eq!(noms(&sortie), v(&["OnEnter@Bouton", "OnLeave@Bouton"]));
    assert_eq!((entree.hovered, entree.hovered_nom.as_deref()), (None, None));
    entree.hovered = bouton;
    quitter_la_fenetre(&state, &mut entree, &mut sortie);
    assert_eq!(noms(&sortie).last().map(String::as_str), Some("OnLeave@Bouton"));
}

#[test]
fn appuyer_memorise_l_appui_et_rend_le_focus() {
    let state = arene();
    let mut entree = GuiInputState::default();
    let mut sortie = Vec::new();
    let gauche = SourisDeLImage { gauche_appuye: true, gauche_tenu: true, ..Default::default() };
    let rien = SourisDeLImage::default();
    let saisie = Some(idx(&state, "Saisie"));
    assert_eq!(appuyer(&state, &mut entree, rien, saisie, SUR_SAISIE, &mut sortie), None, "sans appui, rien");
    assert_eq!(appuyer(&state, &mut entree, gauche, saisie, SUR_SAISIE, &mut sortie), Some(saisie));
    assert_eq!((entree.pressed, entree.press_pos), (saisie, Some(SUR_SAISIE)));
    assert_eq!(appuyer(&state, &mut entree, gauche, None, DANS_LE_VIDE, &mut sortie), Some(None), "le vide rend le focus");
    assert_eq!(entree.pressed, saisie, "un appui dans le vide ne remplace pas l'appui mémorisé");
    assert_eq!(noms(&sortie), v(&["OnMouseDown@Saisie"]));
}

#[test]
fn commencer_le_glisser_respecte_le_seuil_et_la_nature() {
    let state = arene();
    let tenu = SourisDeLImage { gauche_tenu: true, ..Default::default() };
    let case = idx(&state, "ContainerFrame1Item1");
    let mut entree = GuiInputState { pressed: Some(case), press_pos: Some(SUR_CASE1), ..Default::default() };
    let mut sortie = Vec::new();
    commencer_le_glisser(&state, &mut entree, tenu, SUR_CASE1 + Vec2::new(DRAG_THRESHOLD, 0.0), &mut sortie);
    assert_eq!(entree.dragging, None, "au seuil exact, pas encore");
    commencer_le_glisser(&state, &mut entree, SourisDeLImage::default(), SUR_CASE1 + Vec2::new(20.0, 0.0), &mut sortie);
    assert_eq!(entree.dragging, None, "bouton gauche relâché : pas de glisser");
    commencer_le_glisser(&state, &mut entree, tenu, SUR_CASE1 + Vec2::new(20.0, 0.0), &mut sortie);
    assert_eq!((entree.dragging, entree.drag_kind), (Some(case), Some(DragKind::Item)));
    commencer_le_glisser(&state, &mut entree, tenu, SUR_CASE1 + Vec2::new(40.0, 0.0), &mut sortie);
    assert_eq!(noms(&sortie), v(&["OnDragStart@ContainerFrame1Item1"]), "une seule fois");

    let sac = idx(&state, "Sac");
    let mut entree = GuiInputState { pressed: Some(sac), press_pos: Some(SUR_FOND_DU_SAC), ..Default::default() };
    let mut sortie = Vec::new();
    commencer_le_glisser(&state, &mut entree, tenu, SUR_FOND_DU_SAC + Vec2::new(0.0, 9.0), &mut sortie);
    assert_eq!(entree.drag_kind, Some(DragKind::Window(sac)));
    assert!(sortie.is_empty(), "un cadre déplacé n'émet pas OnDragStart");
}

#[test]
fn deplacement_du_cadre_rend_le_decalage() {
    let tenu = SourisDeLImage { gauche_tenu: true, ..Default::default() };
    let mut entree = GuiInputState { drag_kind: Some(DragKind::Window(0)), last_drag_pos: Some(Vec2::new(10.0, 10.0)), ..Default::default() };
    assert_eq!(deplacement_du_cadre(&mut entree, tenu, Vec2::new(13.0, 8.0)), Some((0, Vec2::new(3.0, -2.0))));
    assert_eq!(deplacement_du_cadre(&mut entree, tenu, Vec2::new(13.0, 8.0)), None, "immobile");
    let mut state = arene();
    deplacer_le_cadre(&mut state, 0, Vec2::new(3.0, -2.0));
    deplacer_le_cadre(&mut state, 0, Vec2::new(1.0, 1.0));
    let a = &state.arena.nodes[0].anchors[0];
    assert_eq!((a.offset_x, a.offset_y, state.dirty), (4.0, -1.0, true));
    deplacer_le_cadre(&mut state, 999, Vec2::ONE);
    let mut objet = GuiInputState { drag_kind: Some(DragKind::Item), last_drag_pos: Some(Vec2::ONE), ..Default::default() };
    assert_eq!(deplacement_du_cadre(&mut objet, tenu, Vec2::ZERO), None);
    assert_eq!(objet.last_drag_pos, None, "hors déplacement de cadre, la position est oubliée");
}

#[test]
fn relacher_depose_ou_clique() {
    let state = arene();
    let gauche = SourisDeLImage { gauche_relache: true, maintenant: 5.0, ..Default::default() };
    let c1 = idx(&state, "ContainerFrame1Item1");
    let c2 = idx(&state, "ContainerFrame1Item2");
    let mut entree = GuiInputState { pressed: Some(c1), dragging: Some(c1), drag_kind: Some(DragKind::Item), ..Default::default() };
    let mut sortie = Vec::new();
    relacher(&state, &mut entree, gauche, Some(c2), SUR_CASE2, &mut sortie);
    assert_eq!(noms(&sortie), v(&["OnDragStop@ContainerFrame1Item1", "OnReceiveDrag@ContainerFrame1Item2"]));
    assert_eq!((entree.pressed, entree.dragging, entree.drag_kind), (None, None, None));

    let bouton = idx(&state, "Bouton");
    let mut entree = GuiInputState { pressed: Some(bouton), pressed_nom: Some("Bouton".into()), ..Default::default() };
    let mut sortie = Vec::new();
    relacher(&state, &mut entree, gauche, Some(bouton), SUR_BOUTON, &mut sortie);
    assert_eq!(noms(&sortie), v(&["OnMouseUp@Bouton", "OnClick@Bouton"]));
    assert_eq!(entree.dernier_clic, Some((bouton, 5.0)));
    relacher(&state, &mut entree, SourisDeLImage::default(), Some(bouton), SUR_BOUTON, &mut sortie);
    assert_eq!(sortie.len(), 2, "sans relâché, rien");
}

#[test]
fn la_glissiere_suit_puis_se_libere() {
    let state = arene();
    let g = idx(&state, "Glissiere");
    let mut entree = GuiInputState { glissiere: Some((g, -1.0)), ..Default::default() };
    let mut sortie = Vec::new();
    let tenu = SourisDeLImage { gauche_tenu: true, ..Default::default() };
    suivre_la_glissiere(&state, &mut entree, tenu, Vec2::new(600.0, 310.0), &mut sortie);
    suivre_la_glissiere(&state, &mut entree, tenu, Vec2::new(600.0, 305.0), &mut sortie);
    assert_eq!(sortie.iter().map(|e| e.delta).collect::<Vec<_>>(), vec![Some(0.5)]);
    suivre_la_glissiere(&state, &mut entree, SourisDeLImage::default(), Vec2::new(600.0, 310.0), &mut sortie);
    assert_eq!(entree.glissiere, None);
}
