//! Gestionnaire d'interactions : raycasting 2D sur la hiérarchie de widgets selon
//! `FrameStrata`/`FrameLevel`, et dispatch générique d'événements d'interface.
//!
//! `quest3d-gui` ne connaît pas le runtime Lua (`quest3d-lua`, TSK-439) : il se
//! contente d'émettre des `GuiInputEvent` génériques (nom du widget + nom du script
//! FrameXML concerné, ex. `"OnClick"`) que le binaire consommateur (`Quest3D/src`)
//! relaie vers le dispatcher d'événements Lua -- frontière posée en réponse à la
//! question d'architecture soulevée sur TSK-436.

use bevy::prelude::*;

use crate::focus::GuiFocusState;
use crate::render::GuiState;
use crate::widget::WidgetKind;

/// Événement d'interface généré par le hit-test, à charge du consommateur de le
/// router vers le script FrameXML/Lua correspondant.
#[derive(Message, Debug, Clone)]
pub struct GuiInputEvent {
    pub widget: usize,
    pub widget_name: String,
    pub script: &'static str,
    pub button: Option<String>,
    /// TSK-929 : position du curseur (unites d'interface, origine bas-gauche) pour les clics,
    /// afin de retrouver un lien `|H...|h` dans une ligne de chat.
    pub position: Option<Vec2>,
    /// Cran de molette, pour le seul `OnMouseWheel` : `1` vers le haut, `-1`
    /// vers le bas, comme le premier argument que le client passe au script.
    pub delta: Option<f32>,
}

/// Distance en pixels écran au-delà de laquelle une pression maintenue sur un widget
/// déplaçable (cadre ou emplacement glissable) devient un glisser plutôt qu'un simple clic.
const DRAG_THRESHOLD: f32 = 8.0;

/// TSK-623/624 -- delai en dessous duquel deux clics gauches sur le meme widget
/// comptent pour un double-clic.
///
/// Aucune mesure ne fixe cette valeur : le double-clic n'existe pas dans le
/// FrameXML de 3.3.5a, ou ces gestes passent par le clic droit. C'est donc un
/// choix de ce client, pas une constante retrouvee dans l'original.
const DELAI_DOUBLE_CLIC: f32 = 0.4;

/// État du survol/pression courant, pour détecter les transitions Enter/Leave/Down/Up,
/// ainsi que le glisser-déposer (TSK-454 : `OnDragStart`/`OnDragStop`/`OnReceiveDrag`).
#[derive(Resource, Default)]
pub struct GuiInputState {
    pub hovered: Option<usize>,
    /// TSK-1034 : nom du widget survole. Une fusion d'arene renumerote les
    /// widgets ; l'indice seul designait alors un autre noeud, d'ou un
    /// `OnLeave` envoye au mauvais widget et un `OnEnter` repete sur le bon.
    pub hovered_nom: Option<String>,
    pub pressed: Option<usize>,
    /// Nom du widget appuye. Une arene reexportee entre l'appui et le
    /// relachement renumerote ses widgets : comparer les seuls indices
    /// perdait le clic (onglet « Champs de bataille », TSK-656).
    pub pressed_nom: Option<String>,
    /// Position écran (repère WoW) au moment du `OnMouseDown`, pour mesurer le
    /// déclenchement du glisser une fois `DRAG_THRESHOLD` dépassé.
    pub press_pos: Option<Vec2>,
    /// Widget source d'un glisser en cours, une fois le seuil dépassé.
    pub dragging: Option<usize>,
    /// Nature du glisser en cours, figée au franchissement du seuil.
    pub drag_kind: Option<DragKind>,
    /// Dernière position curseur enregistrée pendant le glisser.
    pub last_drag_pos: Option<Vec2>,
    /// TSK-623/624 : dernier clic gauche abouti — le widget et l'instant — pour
    /// reconnaitre le second clic d'un double.
    pub dernier_clic: Option<(usize, f32)>,
    /// TSK-652 : glissiere (`Slider`) tenue par le bouton gauche, et derniere
    /// position annoncee (fraction 0..1).
    pub glissiere: Option<(usize, f32)>,
}

/// Nature exclusive d'un glisser en cours : soit on déplace le contenu d'un
/// emplacement (objet, sort), soit on déplace un cadre `movable="true"`.
/// Les deux ne peuvent jamais coexister, sinon sortir un objet de son
/// emplacement embarque la fenêtre entière avec lui.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragKind {
    /// Glisser du contenu d'un emplacement : émet `OnDragStart`/`OnDragStop`/`OnReceiveDrag`.
    Item,
    /// Déplacement du cadre `movable` d'index donné.
    Window(usize),
}

/// Indique si un type de widget est un contrôle interactif (bouton, champ texte, etc.)
pub fn is_interactive_kind(kind: Option<WidgetKind>) -> bool {
    matches!(
        kind,
        Some(WidgetKind::Button | WidgetKind::CheckButton | WidgetKind::EditBox | WidgetKind::Slider)
    )
}

/// Remonte la hiérarchie pour trouver le widget interactif parent si l'élément
/// cliqué est un enfant purement décoratif ou structurel (ex: FontString ou Texture d'un Button/EditBox).
fn find_interactive_widget(arena: &crate::widget::WidgetArena, idx: usize) -> usize {
    let Some(node) = arena.nodes.get(idx) else { return idx };
    if !is_interactive_kind(node.kind) && node.scripts.is_empty() {
        let mut curr = idx;
        while let Some(p) = arena.nodes.get(curr).and_then(|n| n.parent) {
            if let Some(parent_node) = arena.nodes.get(p) {
                if is_interactive_kind(parent_node.kind) {
                    return p;
                }
            }
            curr = p;
        }
    }
    idx
}

/// Vérifie si le widget ou l'un de ses ancêtres est un contrôle interactif.
fn has_interactive_ancestor(arena: &crate::widget::WidgetArena, idx: usize) -> bool {
    let mut curr = Some(idx);
    while let Some(i) = curr {
        if let Some(node) = arena.nodes.get(i) {
            if is_interactive_kind(node.kind) && !node.sans_clic_gauche {
                return true;
            }
            curr = node.parent;
        } else {
            break;
        }
    }
    false
}

/// Cherche le cadre ancêtre déplaçable (`movable="true"`), à condition que le clic
/// n'ait pas démarré sur un contrôle interactif (bouton, onglet, etc.).
fn find_movable_ancestor(arena: &crate::widget::WidgetArena, idx: usize) -> Option<usize> {
    if has_interactive_ancestor(arena, idx) {
        return None;
    }
    let mut curr = Some(idx);
    while let Some(i) = curr {
        if let Some(node) = arena.nodes.get(i) {
            if node.movable {
                return Some(i);
            }
            curr = node.parent;
        } else {
            break;
        }
    }
    None
}

/// Indique si un widget supporte le glisser d'éléments (sorts, objets, etc.).
fn is_draggable_widget(arena: &crate::widget::WidgetArena, idx: usize) -> bool {
    let Some(node) = arena.nodes.get(idx) else { return false };
    if node.scripts.contains_key("OnDragStart") {
        return true;
    }
    if node.name.starts_with("ContainerSlot")
        || node.name.starts_with("EquipSlot")
        || node.name.starts_with("SpellBookSlot")
        || node.name.starts_with("SpellButton")
        || node.name.starts_with("ActionButton")
        || node.name.starts_with("BonusActionButton")
        || (node.name.starts_with("ContainerFrame") && node.name.contains("Item"))
    {
        return true;
    }
    false
}

/// Décide la nature d'un glisser au franchissement du seuil. Le glisser d'un
/// emplacement prime sur le déplacement du cadre qui le contient : sans cette
/// priorité, extraire un objet d'un sac déplacerait le sac entier dès que le
/// curseur quitte la case.
fn decide_drag_kind(arena: &crate::widget::WidgetArena, source: usize) -> Option<DragKind> {
    let target = find_interactive_widget(arena, source);
    if is_draggable_widget(arena, target) {
        return Some(DragKind::Item);
    }
    find_movable_ancestor(arena, source).map(DragKind::Window)
}

fn node_depth(arena: &crate::widget::WidgetArena, mut idx: usize) -> usize {
    let mut depth = 0;
    while let Some(node) = arena.nodes.get(idx) {
        if let Some(p) = node.parent {
            depth += 1;
            idx = p;
        } else {
            break;
        }
    }
    depth
}

/// TSK-615 : dans le client, un cadre ne reçoit la souris que s'il est un
/// contrôle, s'il porte un script de souris, ou s'il l'a demandée par
/// `EnableMouse`. Sans cette règle, tout cadre visible recouvrant un bouton
/// captait son clic : `MainMenuBarOverlayFrame`, simple décor de 1024x53 monté
/// avec `MainMenuBar.xml`, avalait ainsi les douze boutons d'action, les sacs
/// et le micro-menu. Un `OnLoad` ne compte pas : il ne parle pas de la souris.
///
/// TSK-627 : `OnMouseWheel` **n'en fait pas partie**. Dans le client, la
/// molette est gouvernée par `EnableMouseWheel` et le clic par `EnableMouse` :
/// un cadre qui n'écoute que la molette laisse passer les clics. Le compter ici
/// donnait la souris à `SkillListScrollFrame` — 296x220 posés par-dessus la
/// liste des compétences par `UIPanelScrollFrameTemplate` — qui avalait le clic
/// des en-têtes de catégorie, mesuré en jeu : « OnMouseDown sur
/// 'SkillListScrollFrame' script=<aucun> » alors que le clic visait
/// `SkillTypeLabel1`. Rien ne route encore la molette vers l'interface : cette
/// entrée ne servait donc qu'à voler des clics.
fn prend_la_souris(node: &crate::widget::WidgetNode) -> bool {
    const SCRIPTS_SOURIS: [&str; 7] = [
        "OnClick", "OnMouseDown", "OnMouseUp",
        "OnEnter", "OnLeave", "OnDragStart", "OnReceiveDrag",
    ];
    is_interactive_kind(node.kind)
        || node.mouse_enabled
        || SCRIPTS_SOURIS.iter().any(|s| node.scripts.contains_key(*s))
}

/// TSK-929 : le lien `|H...|h` sous `point` dans les lignes de message du cadre `cadre`
/// (les `FontString` nommees `<cadre>MessageLine<n>`), par estimation de la colonne a partir
/// de la largeur moyenne des caracteres. `None` hors d'un lien.
pub fn lien_sous_le_curseur(state: &GuiState, cadre: usize, point: Vec2) -> Option<crate::widget::LienDuTexte> {
    let nom_cadre = &state.arena.nodes.get(cadre)?.name;
    let prefixe = format!("{nom_cadre}MessageLine");
    for (idx, node) in state.arena.nodes.iter().enumerate() {
        if !node.name.starts_with(&prefixe) || node.kind != Some(WidgetKind::FontString) {
            continue;
        }
        let Some(rect) = state.rects.get(&idx) else { continue };
        if !state.arena.is_visible(idx) || !state.contient_visible(idx, point.x, point.y) {
            continue;
        }
        let Some(brut) = node.text.as_deref() else { continue };
        let largeur_car = node.largeur_par_caractere().max(1.0);
        let hauteur_ligne = (node.resolved_font_size() * 1.1).max(1.0);
        let par_rangee = ((rect.w / largeur_car).floor() as usize).max(1);
        let rangee = (((rect.y + rect.h - point.y) / hauteur_ligne).floor() as usize).min(64);
        let colonne = ((point.x - rect.x) / largeur_car).floor().max(0.0) as usize;
        let index = rangee * par_rangee + colonne;
        return crate::widget::lien_a_l_index_visible(brut, index);
    }
    None
}

#[cfg(test)]
mod tests_tsk929_liens {
    use super::*;
    use crate::widget::{Rect, WidgetArena, WidgetKind, WidgetNode};

    /// Une fenetre de chat avec une ligne portant un lien : le clic sur le texte du lien le
    /// rend, un clic a cote non.
    #[test]
    fn le_lien_sous_le_curseur_est_celui_de_la_colonne_cliquee() {
        let mut arena = WidgetArena::default();
        let cadre = arena.push(WidgetNode::new("ChatFrame1", Some(WidgetKind::ScrollingMessageFrame)));
        let mut ligne = WidgetNode::new("ChatFrame1MessageLine1", Some(WidgetKind::FontString));
        ligne.parent = Some(cadre);
        ligne.text = Some("Aria: |Hitem:2589:0|h[Linen Cloth]|h ok".into());
        let ligne = arena.push(ligne);
        let mut state = GuiState { arena, ..Default::default() };
        state.rects.insert(cadre, Rect { x: 0.0, y: 0.0, w: 400.0, h: 100.0 });
        state.rects.insert(ligne, Rect { x: 0.0, y: 0.0, w: 400.0, h: 14.0 });
        let largeur_car = state.arena.nodes[ligne].largeur_par_caractere();
        // "Aria: " fait 6 caracteres visibles ; le lien couvre les 13 suivants.
        let dans_le_lien = Vec2::new(largeur_car * 8.5, 7.0);
        let avant = Vec2::new(largeur_car * 2.5, 7.0);
        let lien = lien_sous_le_curseur(&state, cadre, dans_le_lien).expect("lien");
        assert_eq!((lien.cible.as_str(), lien.texte.as_str()), ("item:2589:0", "[Linen Cloth]"));
        assert!(lien_sous_le_curseur(&state, cadre, avant).is_none());
        assert!(lien_sous_le_curseur(&state, cadre, Vec2::new(10.0, 50.0)).is_none(), "hors de la ligne");
    }
}

/// Widget le plus haut (plus grand `FrameStrata`, puis `FrameLevel`, puis profondeur dans l'arbre, puis ordre d'insertion) contenant `point`.
pub fn topmost_widget_at(state: &GuiState, point: Vec2) -> Option<usize> {
    let raw_idx = state
        .arena
        .nodes
        .iter()
        .enumerate()
        .filter(|(idx, node)| {
            state.arena.is_visible(*idx)
                && prend_la_souris(node)
                && state.contient_visible(*idx, point.x, point.y)
        })
        .max_by_key(|(idx, node)| (node.strata, node.level, node_depth(&state.arena, *idx), *idx))
        .map(|(idx, _)| idx)?;

    Some(find_interactive_widget(&state.arena, raw_idx))
}

/// Convertit la position curseur fenêtre (origine haut-gauche, Y vers le bas,
/// en pixels) en coordonnées écran WoW (origine bas-gauche, Y vers le haut, en
/// unités d'interface) utilisées par `GuiState`.
///
/// TSK-594 : la mise à l'échelle est indispensable depuis que l'interface est
/// composée dans un espace virtuel de hauteur fixe. Sans elle le survol
/// viserait des pixels dans une arène qui raisonne en unités, et l'écart
/// grandirait à mesure que la fenêtre s'éloigne de cette hauteur.
pub fn window_to_screen(cursor: Vec2, window_width: f32, window_height: f32) -> Vec2 {
    let echelle = crate::ui_scale::pixels_vers_unites(window_height);
    // TSK-970 : quand le format est borne, l'interface est centree ; la bande de gauche est retiree.
    let decalage = crate::ui_scale::decalage_horizontal(window_width, window_height);
    Vec2::new((cursor.x - decalage) * echelle, (window_height - cursor.y) * echelle)
}

/// TSK-1315 : inverse de [`window_to_screen`] : position fenêtre (pixels,
/// origine haut-gauche) d'un point écran WoW. Sert au harnais pour poser le
/// curseur sur un widget. La bande de gauche du format borné (TSK-970) y est
/// rajoutée : sans elle, en 16:9 borné sur une fenêtre 21:9 ou plus large, le
/// clic tombait à gauche du bouton visé (3096x1296 : 396 px, plus que la
/// demi-largeur de `GameMenuButtonOptions`, 121 px).
pub fn screen_to_window(point: Vec2, window_width: f32, window_height: f32) -> Vec2 {
    let echelle = crate::ui_scale::unites_vers_pixels(window_height);
    let decalage = crate::ui_scale::decalage_horizontal(window_width, window_height);
    Vec2::new(point.x * echelle + decalage, window_height - point.y * echelle)
}

#[cfg(test)]
mod tests_tsk1315 {
    use super::*;

    /// Le point rendu par `screen_to_window` retombe sur le même point écran, que le format
    /// soit borné ou non (la borne est un état global : on vérifie l'aller-retour).
    #[test]
    fn screen_to_window_est_l_inverse_de_window_to_screen() {
        for (w, h) in [(3096.0, 1296.0), (1920.0, 1080.0), (1024.0, 768.0), (3440.0, 1440.0)] {
            let p = Vec2::new(853.33, 563.0);
            let fenetre = screen_to_window(p, w, h);
            let retour = window_to_screen(fenetre, w, h);
            assert!((retour - p).length() < 0.01, "{w}x{h} : {p:?} -> {fenetre:?} -> {retour:?}");
        }
    }
}

/// TSK-565 : pile des widgets contenant `point`, du plus haut au plus bas selon
/// le même ordre que `topmost_widget_at`, et **sans** remontée vers un ancêtre
/// interactif. C'est ce que le hit-test voit réellement avant d'arbitrer.
///
/// Sert au diagnostic d'un clic resté sans effet : tant qu'on ne sait pas quel
/// widget a capté le clic, un clic perdu et un clic jamais reçu produisent la
/// même absence de trace, et l'on ne peut rien conclure.
pub fn widgets_at(state: &GuiState, point: Vec2) -> Vec<(usize, String, Option<WidgetKind>)> {
    let mut hits: Vec<usize> = state
        .arena
        .nodes
        .iter()
        .enumerate()
        .filter(|(idx, _)| state.arena.is_visible(*idx) && state.contient_visible(*idx, point.x, point.y))
        .map(|(idx, _)| idx)
        .collect();
    hits.sort_by_key(|idx| {
        let node = &state.arena.nodes[*idx];
        std::cmp::Reverse((node.strata, node.level, node_depth(&state.arena, *idx), *idx))
    });
    hits.into_iter()
        .map(|idx| {
            let node = &state.arena.nodes[idx];
            (idx, node.name.clone(), node.kind)
        })
        .collect()
}

/// TSK-1034 : recale l'indice survole sur son nom apres une renumerotation de l'arene.
/// Un widget sans nom garde son indice (rien ne permet de le retrouver).
pub fn suivre_le_survol(arena: &crate::widget::WidgetArena, input_state: &mut GuiInputState) {
    let (Some(idx), Some(nom)) = (input_state.hovered, input_state.hovered_nom.as_deref()) else { return };
    if arena.nodes.get(idx).is_some_and(|n| n.name == nom) {
        return;
    }
    input_state.hovered = arena.by_name.get(nom).copied();
    if input_state.hovered.is_none() {
        input_state.hovered_nom = None;
    }
}

/// TSK-1423 : état des boutons de la souris pour une image, lu une fois dans
/// `ButtonInput` : fronts d'appui et de relâché, bouton gauche tenu, et
/// l'instant (`Time::elapsed_secs`) pour le double-clic.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SourisDeLImage {
    pub gauche_appuye: bool,
    pub droit_appuye: bool,
    pub gauche_tenu: bool,
    pub gauche_relache: bool,
    pub droit_relache: bool,
    pub maintenant: f32,
}

impl SourisDeLImage {
    pub fn lire(mouse: &ButtonInput<MouseButton>, maintenant: f32) -> Self {
        Self {
            gauche_appuye: mouse.just_pressed(MouseButton::Left),
            droit_appuye: mouse.just_pressed(MouseButton::Right),
            gauche_tenu: mouse.pressed(MouseButton::Left),
            gauche_relache: mouse.just_released(MouseButton::Left),
            droit_relache: mouse.just_released(MouseButton::Right),
            maintenant,
        }
    }
}

/// Système d'entrée de l'interface : une fonction qui en appelle d'autres, dans
/// un ordre fixe, sur l'état `GuiInputState` (TSK-1423, découpage de TSK-600).
///
/// 1. `purger_les_indices` : arène rechargée ou renumérotée ;
/// 2. cible : `topmost_widget_at` sous le curseur, puis `survoler`
///    (`OnEnter`/`OnLeave`) ;
/// 3. clic, appui : `appuyer` (`OnMouseDown`, focus, glissière prise) ;
/// 4. glissière tenue : `suivre_la_glissiere` ;
/// 5. glisser : `commencer_le_glisser` (seuil, `OnDragStart`) puis
///    `deplacement_du_cadre` / `deplacer_le_cadre` (cadre `movable`) ;
/// 6. clic, relâché : `relacher` (`OnDragStop`/`OnReceiveDrag`,
///    `__cadre_deplace`, `OnMouseUp`, `OnClick`, `OnDoubleClick`).
///
/// Les sous-fonctions ne touchent pas `GuiState` (elles le lisent) et
/// remplissent une file locale d'événements, écrite à la fin dans l'ordre :
/// l'interface n'est marquée modifiée que si le survol change ou qu'un cadre
/// bouge, comme avant le découpage.
pub fn gui_input_system(
    windows: Query<&Window>,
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
    let Some(cursor) = window.cursor_position() else {
        quitter_la_fenetre(&state, &mut input_state, &mut sortie);
        events.write_batch(sortie);
        return;
    };
    let point = window_to_screen(cursor, window.width(), window.height());
    let current = topmost_widget_at(&state, point);
    if survoler(&state, &mut input_state, current, &mut sortie) {
        // La couche HIGHLIGHT du cadre quitte ou gagne l'ecran (TSK-701).
        state.dirty = true;
    }

    let souris = SourisDeLImage::lire(&mouse, time.elapsed_secs());
    if souris.gauche_appuye || souris.droit_appuye {
        // TSK-565 : tracer la pression elle-même, et pas seulement son issue.
        // Un clic tombé dans le vide ne laissait aucune trace, si bien qu'on ne
        // pouvait pas distinguer « le clic n'arrive pas » de « le clic arrive et
        // se perd ». La pile sous le curseur dit lequel des deux, et qui a capté.
        debug!(
            target: "gui",
            "press {} fenetre=({:.1},{:.1}) taille_fenetre=({:.1},{:.1}) \
             ecran=({:.1},{:.1}) repere_ecran={:?} retenu={:?} pile={:?}",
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

/// Si l'arène a été rechargée ou remplacée : recale le survol sur son nom
/// (TSK-1034) et purge les indices devenus invalides.
pub fn purger_les_indices(arena: &crate::widget::WidgetArena, input_state: &mut GuiInputState) {
    let arena_len = arena.nodes.len();
    suivre_le_survol(arena, input_state);
    if input_state.hovered.is_some_and(|i| i >= arena_len) {
        input_state.hovered = None;
    }
    if input_state.pressed.is_some_and(|i| i >= arena_len) {
        input_state.pressed = None;
        input_state.pressed_nom = None;
        input_state.press_pos = None;
    }
    if input_state.dragging.is_some_and(|i| i >= arena_len) {
        input_state.dragging = None;
        input_state.drag_kind = None;
        input_state.last_drag_pos = None;
    }
}

/// Curseur hors de la fenêtre : le widget survolé reçoit `OnLeave`.
pub fn quitter_la_fenetre(state: &GuiState, input_state: &mut GuiInputState, sortie: &mut Vec<GuiInputEvent>) {
    if let Some(prev) = input_state.hovered.take() {
        pousser(sortie, state, prev, "OnLeave", None, None);
    }
}

/// Survol : `OnLeave` à l'ancien widget puis `OnEnter` au nouveau quand le
/// widget sous le curseur change. Rend vrai si le survol a changé.
pub fn survoler(state: &GuiState, input_state: &mut GuiInputState, current: Option<usize>, sortie: &mut Vec<GuiInputEvent>) -> bool {
    if current == input_state.hovered {
        return false;
    }
    if let Some(prev) = input_state.hovered {
        pousser(sortie, state, prev, "OnLeave", None, None);
    }
    if let Some(next) = current {
        pousser(sortie, state, next, "OnEnter", None, None);
    }
    input_state.hovered = current;
    input_state.hovered_nom = current.and_then(|i| state.arena.nodes.get(i)).map(|n| n.name.clone()).filter(|n| !n.is_empty());
    true
}

/// Clic, appui (gauche ou droit) : `OnMouseDown` au widget sous le curseur,
/// mémorisation de l'appui (pour le clic et le glisser), prise d'une glissière.
/// Rend le nouveau focus clavier s'il change (`Some(None)` : focus rendu), `None`
/// sans appui.
pub fn appuyer(
    state: &GuiState,
    input_state: &mut GuiInputState,
    souris: SourisDeLImage,
    current: Option<usize>,
    point: Vec2,
    sortie: &mut Vec<GuiInputEvent>,
) -> Option<Option<usize>> {
    if !(souris.gauche_appuye || souris.droit_appuye) {
        return None;
    }
    let btn_name = if souris.gauche_appuye { "LeftButton" } else { "RightButton" };
    let Some(idx) = current else { return Some(None) };
    if souris.gauche_appuye {
        input_state.glissiere = glissiere_de(&state.arena, idx).map(|g| (g, -1.0));
    }
    pousser(sortie, state, idx, "OnMouseDown", Some(btn_name), Some(point));
    input_state.pressed = Some(idx);
    input_state.pressed_nom = state.arena.nodes.get(idx).map(|n| n.name.clone()).filter(|n| !n.is_empty());
    input_state.press_pos = Some(point);
    input_state.last_drag_pos = Some(point);
    Some(state.arena.nodes.get(idx).and_then(|n| (n.kind == Some(WidgetKind::EditBox)).then_some(idx)))
}

/// TSK-652 : glissiere tenue : sa valeur suit le curseur, a l'appui comme
/// pendant le glisser, jusqu'au relachement.
pub fn suivre_la_glissiere(
    state: &GuiState,
    input_state: &mut GuiInputState,
    souris: SourisDeLImage,
    point: Vec2,
    sortie: &mut Vec<GuiInputEvent>,
) {
    let Some((g, derniere)) = input_state.glissiere else { return };
    if !souris.gauche_tenu {
        input_state.glissiere = None;
        return;
    }
    let Some(r) = state.rects.get(&g).copied() else { return };
    let f = fraction_de_glissiere(r, point);
    if (f - derniere).abs() > 0.001 {
        input_state.glissiere = Some((g, f));
        if let Some(node) = state.arena.nodes.get(g) {
            sortie.push(GuiInputEvent {
                widget: g,
                widget_name: node.name.clone(),
                script: SCRIPT_GLISSIERE,
                button: None,
                position: None,
                delta: Some(f),
            });
        }
    }
}

/// TSK-454 : une pression gauche maintenue qui dépasse `DRAG_THRESHOLD` devient
/// un glisser, uniquement pour les cadres déplaçables ou les widgets glissables
/// déclarés. Un glisser d'objet émet `OnDragStart` sur la source.
pub fn commencer_le_glisser(
    state: &GuiState,
    input_state: &mut GuiInputState,
    souris: SourisDeLImage,
    point: Vec2,
    sortie: &mut Vec<GuiInputEvent>,
) {
    if !souris.gauche_tenu || input_state.dragging.is_some() {
        return;
    }
    let (Some(origin), Some(source)) = (input_state.press_pos, input_state.pressed) else { return };
    if origin.distance(point) <= DRAG_THRESHOLD {
        return;
    }
    let target = find_interactive_widget(&state.arena, source);
    let kind = decide_drag_kind(&state.arena, target);
    if kind == Some(DragKind::Item) {
        pousser(sortie, state, target, "OnDragStart", Some("LeftButton"), None);
    }
    if kind.is_some() {
        input_state.dragging = Some(target);
        input_state.drag_kind = kind;
        input_state.last_drag_pos = Some(point);
    }
}

/// Déplacement interactif d'un cadre `movable="true"` en cours : le cadre et le
/// décalage depuis l'image précédente, s'il est non nul. Hors déplacement de
/// cadre, oublie la dernière position.
pub fn deplacement_du_cadre(input_state: &mut GuiInputState, souris: SourisDeLImage, point: Vec2) -> Option<(usize, Vec2)> {
    let Some(DragKind::Window(midx)) = input_state.drag_kind else {
        input_state.last_drag_pos = None;
        return None;
    };
    if !souris.gauche_tenu {
        return None;
    }
    let prev = input_state.last_drag_pos.unwrap_or(point);
    input_state.last_drag_pos = Some(point);
    let delta = point - prev;
    (delta != Vec2::ZERO).then_some((midx, delta))
}

/// Applique le décalage d'un cadre déplacé à sa première ancre (ou en crée une)
/// et remet l'arène en page.
pub fn deplacer_le_cadre(state: &mut GuiState, midx: usize, delta: Vec2) {
    if midx >= state.arena.nodes.len() {
        return;
    }
    let node = &mut state.arena.nodes[midx];
    if !node.anchors.is_empty() {
        node.anchors[0].offset_x += delta.x;
        node.anchors[0].offset_y += delta.y;
    } else {
        node.anchors.push(crate::widget::Anchor {
            point: crate::widget::AnchorPoint::BottomLeft,
            relative_to: None,
            relative_point: crate::widget::AnchorPoint::BottomLeft,
            offset_x: delta.x,
            offset_y: delta.y,
        });
    }
    let screen = state.screen;
    state.rects = crate::layout::solve_layout(&state.arena, screen);
    state.dirty = true;
}

/// Clic, relâché (gauche ou droit) : fin d'un glisser (`__cadre_deplace` pour un
/// cadre, `OnDragStop` puis `OnReceiveDrag` pour un objet), sinon `OnMouseUp` au
/// widget appuyé et `OnClick` (et `OnDoubleClick`) si le relâché tombe sur lui.
/// L'appui est ensuite oublié.
pub fn relacher(
    state: &GuiState,
    input_state: &mut GuiInputState,
    souris: SourisDeLImage,
    current: Option<usize>,
    point: Vec2,
    sortie: &mut Vec<GuiInputEvent>,
) {
    if !(souris.gauche_relache || souris.droit_relache) {
        return;
    }
    let btn_name = if souris.gauche_relache { "LeftButton" } else { "RightButton" };
    let drag_kind = input_state.drag_kind.take();
    if current.is_none() && input_state.dragging.is_none() {
        if let Some(cible) = cible_du_relachement(&state.arena, input_state, None) {
            pousser(sortie, state, cible, "OnMouseUp", Some(btn_name), Some(point));
        }
    }
    if let Some(dragged) = input_state.dragging.take() {
        // TSK-573 : fin du deplacement d'un cadre. Le deplacement n'a
        // touche que l'arene ; le consommateur le reporte a la source du
        // cadre (Lua), sans quoi le prochain export le remet en place.
        if let Some(DragKind::Window(deplace)) = drag_kind {
            pousser(sortie, state, deplace, SCRIPT_CADRE_DEPLACE, None, None);
        }
        if drag_kind == Some(DragKind::Item) {
            pousser(sortie, state, dragged, "OnDragStop", Some(btn_name), None);
            if let Some(target) = current {
                let target = find_interactive_widget(&state.arena, target);
                if target != dragged {
                    pousser(sortie, state, target, "OnReceiveDrag", Some(btn_name), None);
                }
            }
        }
    } else if let Some(idx) = current {
        // TSK-706 (D) : `OnMouseUp` va au widget qui a recu l'appui (le
        // client capture la souris a l'appui), meme relache ailleurs.
        if let Some(cible) = cible_du_relachement(&state.arena, input_state, Some(idx)) {
            pousser(sortie, state, cible, "OnMouseUp", Some(btn_name), Some(point));
        }
        let meme_nom = input_state.pressed_nom.is_some()
            && state.arena.nodes.get(idx).map(|n| &n.name) == input_state.pressed_nom.as_ref();
        if input_state.pressed == Some(idx) || meme_nom {
            pousser(sortie, state, idx, "OnClick", Some(btn_name), Some(point));
            if souris.gauche_relache {
                let double = input_state
                    .dernier_clic
                    .is_some_and(|(prec, quand)| prec == idx && souris.maintenant - quand <= DELAI_DOUBLE_CLIC);
                if double {
                    pousser(sortie, state, idx, "OnDoubleClick", Some(btn_name), Some(point));
                    // Un troisieme clic rapide ne doit pas faire un second
                    // double : le compteur repart de zero.
                    input_state.dernier_clic = None;
                } else {
                    input_state.dernier_clic = Some((idx, souris.maintenant));
                }
            }
        }
    }
    input_state.pressed = None;
    input_state.pressed_nom = None;
    input_state.press_pos = None;
    input_state.last_drag_pos = None;
}

/// TSK-573 : evenement de fin de deplacement d'un cadre (`movable`). Ce n'est
/// pas un script du FrameXML ; aucun cadre ne le porte.
pub const SCRIPT_CADRE_DEPLACE: &str = "__cadre_deplace";

/// TSK-706 (D) : destinataire de `OnMouseUp`. Le client le rend au widget qui
/// a recu `OnMouseDown`, ou que le bouton soit relache : c'est ce qui permet
/// au coin de redimensionnement de la discussion d'appeler
/// `StopMovingOrSizing` puis de sauver la taille, meme relache au-dessus de la
/// barre d'action. Le nom prime sur l'indice (arene renumerotee entre-temps).
pub fn cible_du_relachement(
    arena: &crate::widget::WidgetArena,
    input_state: &GuiInputState,
    sous_le_curseur: Option<usize>,
) -> Option<usize> {
    input_state
        .pressed_nom
        .as_ref()
        .and_then(|nom| arena.by_name.get(nom).copied())
        .or(input_state.pressed)
        .or(sous_le_curseur)
}

/// TSK-652 : position d'une glissiere tenue a la souris, dans `delta`
/// (fraction 0..1 de sa course, 0 = valeur minimale). Le consommateur la
/// convertit en `SetValue`, qui annonce `OnValueChanged` comme le client.
pub const SCRIPT_GLISSIERE: &str = "__glissiere";

/// La glissiere qui porte un widget (lui-meme, ou son parent pour le curseur).
fn glissiere_de(arena: &crate::widget::WidgetArena, mut idx: usize) -> Option<usize> {
    for _ in 0..3 {
        let node = arena.nodes.get(idx)?;
        if node.kind == Some(WidgetKind::Slider) {
            return Some(idx);
        }
        // TSK-682 : les fleches d'une barre de defilement sont ses enfants : leur clic n'est pas une prise
        // de la glissiere (la fleche du bas sautait en fin de liste).
        if matches!(node.kind, Some(WidgetKind::Button | WidgetKind::CheckButton)) {
            return None;
        }
        idx = node.parent?;
    }
    None
}

/// Fraction de la course d'une glissiere sous le curseur. Horizontale si
/// plus large que haute (minimum a gauche), verticale sinon (minimum en haut,
/// comme les barres de defilement).
fn fraction_de_glissiere(r: crate::widget::Rect, point: Vec2) -> f32 {
    if r.w >= r.h {
        ((point.x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0)
    } else {
        (1.0 - (point.y - r.y) / r.h.max(1.0)).clamp(0.0, 1.0)
    }
}

/// Ajoute à la file de l'image l'événement `script` du widget `idx` (rien si
/// l'indice n'existe pas), avec la position du curseur pour les clics.
fn pousser(sortie: &mut Vec<GuiInputEvent>, state: &GuiState, idx: usize, script: &'static str, button: Option<&str>, position: Option<Vec2>) {
    let Some(node) = state.arena.nodes.get(idx) else {
        return;
    };
    debug!(
        target: "gui",
        "emit: script='{}' on widget='{}' (kind={:?}) button={:?}",
        script,
        node.name,
        node.kind,
        button
    );
    sortie.push(GuiInputEvent {
        widget: idx,
        widget_name: node.name.clone(),
        script,
        button: button.map(|s| s.to_string()),
        position,
        delta: None,
    });
}

/// TSK-670 : vrai tant que la molette de la frame courante a servi à
/// l'interface.
///
/// Les caméras lisent le même flux d'événements `MouseWheel` et chaque lecteur
/// a son propre curseur : consommer la molette ici ne l'enlève pas de sous
/// leurs pieds. Sans ce drapeau, faire défiler la fenêtre de discussion
/// éloignerait aussi la caméra.
#[derive(Resource, Default)]
pub struct MoletteInterface {
    pub consommee: bool,
}

/// Widget qui reçoit la molette sous `point` : le plus haut qui porte un
/// `OnMouseWheel`.
///
/// Le client gouverne la molette par `EnableMouseWheel`, séparément du clic
/// (cf. `prend_la_souris`). Un cadre qui a posé un `OnMouseWheel` l'a forcément
/// activée -- le FrameXML fait les deux ensemble -- et se contenter du script
/// évite d'avoir à porter le drapeau jusque dans l'arène. Aucune remontée vers
/// l'ancêtre : dans le client, un cadre qui n'écoute pas la molette la laisse
/// au cadre en dessous de lui, pas à son parent.
pub fn widget_molette_at(state: &GuiState, point: Vec2) -> Option<usize> {
    state
        .arena
        .nodes
        .iter()
        .enumerate()
        .filter(|(idx, node)| {
            state.arena.is_visible(*idx)
                && node.scripts.contains_key("OnMouseWheel")
                && state.contient_visible(*idx, point.x, point.y)
        })
        .max_by_key(|(idx, node)| (node.strata, node.level, node_depth(&state.arena, *idx), *idx))
        .map(|(idx, _)| idx)
}

/// TSK-670 : porte la molette jusqu'aux scripts `OnMouseWheel`.
///
/// Rien ne la routait : le défilement des fenêtres de discussion existait côté
/// widget sans que rien ne l'actionne.
pub fn gui_mouse_wheel_system(
    windows: Query<&Window>,
    mut molette: MessageReader<bevy::input::mouse::MouseWheel>,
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
    let point = window_to_screen(cursor, window.width(), window.height());
    let Some(idx) = widget_molette_at(&state, point) else { return };
    let Some(node) = state.arena.nodes.get(idx) else { return };

    interface.consommee = true;
    events.write(GuiInputEvent {
        widget: idx,
        widget_name: node.name.clone(),
        script: "OnMouseWheel",
        button: None,
        position: Some(point),
        // Un cran, quel que soit le pas rendu par la plateforme : c'est ce que
        // le client passe, et `FloatingChatFrame_OnMouseScroll` compare `delta`
        // a 1 et -1.
        delta: Some(if crans > 0.0 { 1.0 } else { -1.0 }),
    });
}

/// TSK-1423 : recette du comportement de `gui_input_system` (survol, clic, glisser).
#[cfg(test)]
#[path = "input_recette.rs"]
mod recette;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widget::{FrameStrata, Rect, WidgetKind, WidgetNode};
    use std::collections::HashMap;

    fn state_with_two_overlapping_frames() -> GuiState {
        let mut arena = WidgetArenaBuilder::default();
        let back = arena.push_named("Back", WidgetKind::Frame, FrameStrata::Medium, 0);
        let front = arena.push_named("Front", WidgetKind::Frame, FrameStrata::Dialog, 0);
        let mut rects = HashMap::new();
        rects.insert(back, Rect { x: 0.0, y: 0.0, w: 100.0, h: 100.0 });
        rects.insert(front, Rect { x: 0.0, y: 0.0, w: 50.0, h: 50.0 });
        GuiState { arena: arena.arena, rects, screen: Rect { x: 0.0, y: 0.0, w: 800.0, h: 600.0 }, dirty: false, ..Default::default() }
    }

    #[derive(Default)]
    struct WidgetArenaBuilder {
        arena: crate::widget::WidgetArena,
    }
    impl WidgetArenaBuilder {
        fn push_named(&mut self, name: &str, kind: WidgetKind, strata: FrameStrata, level: i32) -> usize {
            let mut n = WidgetNode::new(name, Some(kind));
            n.strata = strata;
            n.level = level;
            // TSK-615 : ces cadres sont là pour arbitrer la strate, pas pour
            // décider qui prend la souris. Depuis qu'un décor ne la prend plus,
            // il faut le dire explicitement, sinon le fixture ne teste plus rien.
            n.mouse_enabled = true;
            self.arena.push(n)
        }
    }

    /// TSK-1034 : apres une fusion qui renumerote l'arene, l'indice survole suit son widget.
    #[test]
    fn tsk1034_le_survol_suit_son_widget_apres_renumerotation() {
        let mut avant = WidgetArenaBuilder::default();
        avant.push_named("Sac", WidgetKind::Frame, FrameStrata::Medium, 0);
        let bouton = avant.push_named("Bouton", WidgetKind::Button, FrameStrata::Medium, 0);
        let mut input = GuiInputState { hovered: Some(bouton), hovered_nom: Some("Bouton".into()), ..Default::default() };
        // La fusion a retire « Sac » : « Bouton » passe de 1 a 0, et 1 designe un autre noeud.
        let mut apres = WidgetArenaBuilder::default();
        let b = apres.push_named("Bouton", WidgetKind::Button, FrameStrata::Medium, 0);
        apres.push_named("Autre", WidgetKind::Frame, FrameStrata::Medium, 0);
        suivre_le_survol(&apres.arena, &mut input);
        assert_eq!(input.hovered, Some(b));
        // Disparu de l'arene : plus de survol, donc pas d'OnLeave a un inconnu.
        let vide = WidgetArenaBuilder::default();
        suivre_le_survol(&vide.arena, &mut input);
        assert_eq!((input.hovered, input.hovered_nom), (None, None));
    }

    /// TSK-670 : la molette va au cadre qui l'écoute, pas au plus haut.
    ///
    /// Dans une fenêtre de discussion, le widget le plus haut sous le curseur
    /// est une ligne de texte ou une bordure ; c'est la fenêtre elle-même qui
    /// porte `OnMouseWheel`. Prendre le plus haut sans regarder le script ne
    /// ferait jamais défiler quoi que ce soit.
    /// TSK-573 : l'en-tete du suivi n'accepte que le clic droit ; un appui
    /// gauche dessus deplace le cadre qui le porte.
    /// TSK-682 : le curseur d'une barre de defilement la prend, pas ses fleches.
    #[test]
    fn tsk682_une_fleche_ne_prend_pas_la_glissiere() {
        let mut a = WidgetArenaBuilder::default();
        let barre = a.push_named("Barre", WidgetKind::Slider, FrameStrata::Medium, 0);
        let fleche = a.push_named("BarreScrollDownButton", WidgetKind::Button, FrameStrata::Medium, 0);
        let curseur = a.push_named("BarreThumb", WidgetKind::Texture, FrameStrata::Medium, 0);
        a.arena.nodes[fleche].parent = Some(barre);
        a.arena.nodes[curseur].parent = Some(barre);
        assert_eq!(glissiere_de(&a.arena, fleche), None);
        assert_eq!(glissiere_de(&a.arena, curseur), Some(barre));
    }

    /// TSK-652 : la position sur une glissiere se lit de gauche a droite
    /// (horizontale) ou de haut en bas (verticale).
    #[test]
    fn fraction_d_une_glissiere() {
        let h = crate::widget::Rect { x: 100.0, y: 50.0, w: 200.0, h: 20.0 };
        assert_eq!(fraction_de_glissiere(h, Vec2::new(100.0, 60.0)), 0.0);
        assert_eq!(fraction_de_glissiere(h, Vec2::new(200.0, 60.0)), 0.5);
        assert_eq!(fraction_de_glissiere(h, Vec2::new(400.0, 60.0)), 1.0);
        let v = crate::widget::Rect { x: 0.0, y: 0.0, w: 16.0, h: 100.0 };
        assert_eq!(fraction_de_glissiere(v, Vec2::new(8.0, 100.0)), 0.0);
        assert_eq!(fraction_de_glissiere(v, Vec2::new(8.0, 25.0)), 0.75);
    }

    #[test]
    fn le_relachement_revient_au_widget_appuye() {
        let mut arena = crate::widget::WidgetArena::default();
        let coin = arena.push(crate::widget::WidgetNode::new("ChatFrame1ResizeButton", Some(WidgetKind::Button)));
        let autre = arena.push(crate::widget::WidgetNode::new("ActionButton10", Some(WidgetKind::Button)));
        let mut etat = GuiInputState::default();
        assert_eq!(cible_du_relachement(&arena, &etat, Some(autre)), Some(autre), "sans appui, le widget sous le curseur");
        etat.pressed = Some(coin);
        etat.pressed_nom = Some("ChatFrame1ResizeButton".into());
        assert_eq!(cible_du_relachement(&arena, &etat, Some(autre)), Some(coin));
        assert_eq!(cible_du_relachement(&arena, &etat, None), Some(coin));
    }

    #[test]
    fn un_bouton_sans_clic_gauche_laisse_deplacer_son_cadre() {
        let mut arena = crate::widget::WidgetArena::default();
        let mut cadre = WidgetNode::new("Suivi", Some(WidgetKind::Frame));
        cadre.movable = true;
        let c = arena.push(cadre);
        let mut entete = WidgetNode::new("SuiviEntete", Some(WidgetKind::Button));
        entete.parent = Some(c);
        let e = arena.push(entete);
        arena.nodes[c].children.push(e);
        assert_eq!(decide_drag_kind(&arena, e), None, "un bouton ordinaire garde son appui");
        arena.nodes[e].sans_clic_gauche = true;
        assert_eq!(decide_drag_kind(&arena, e), Some(DragKind::Window(c)));
    }

    #[test]
    fn la_molette_va_au_cadre_qui_l_ecoute() {
        let mut state = state_with_two_overlapping_frames();
        state.arena.nodes[0]
            .scripts
            .insert("OnMouseWheel".to_string(), String::new());

        assert_eq!(
            widget_molette_at(&state, Vec2::new(25.0, 25.0))
                .map(|i| state.arena.nodes[i].name.clone()),
            Some("Back".to_string()),
            "le cadre du dessus n'ecoute pas la molette : elle revient a celui qui l'ecoute"
        );
        assert_eq!(
            widget_molette_at(&state, Vec2::new(500.0, 500.0)),
            None,
            "hors de tout cadre, la molette reste a la camera"
        );
    }

    /// TSK-565 : la pile de diagnostic doit énumérer *tous* les widgets sous le
    /// curseur, du plus haut au plus bas, et sans remonter vers un ancêtre
    /// interactif — sinon elle masquerait précisément le widget qui capte le
    /// clic, qui est ce qu'on cherche à identifier.
    #[test]
    fn widgets_at_lists_the_whole_stack_topmost_first() {
        let state = state_with_two_overlapping_frames();
        let noms: Vec<String> = widgets_at(&state, Vec2::new(25.0, 25.0)).into_iter().map(|(_, n, _)| n).collect();
        assert_eq!(noms, vec!["Front", "Back"]);

        // Hors du cadre avant : seul le cadre arrière reste sous le curseur.
        let noms: Vec<String> = widgets_at(&state, Vec2::new(75.0, 75.0)).into_iter().map(|(_, n, _)| n).collect();
        assert_eq!(noms, vec!["Back"]);

        // Un point hors de tout doit donner une pile vide, et non un repli
        // silencieux : c'est la signature d'un clic tombé dans le vide.
        assert!(widgets_at(&state, Vec2::new(500.0, 500.0)).is_empty());
    }

    #[test]
    fn topmost_widget_prefers_higher_frame_strata_on_overlap() {
        let state = state_with_two_overlapping_frames();
        let idx = topmost_widget_at(&state, Vec2::new(25.0, 25.0)).unwrap();
        assert_eq!(state.arena.nodes[idx].name, "Front");
    }

    #[test]
    fn point_outside_any_rect_hits_nothing() {
        let state = state_with_two_overlapping_frames();
        assert_eq!(topmost_widget_at(&state, Vec2::new(500.0, 500.0)), None);
    }

    #[test]
    fn button_inside_movable_frame_does_not_drag_window() {
        let mut arena = crate::widget::WidgetArena::default();
        let mut win = WidgetNode::new("LootFrame", Some(WidgetKind::Frame));
        win.movable = true;
        let win_idx = arena.push(win);

        let mut btn = WidgetNode::new("LootSlot0", Some(WidgetKind::Button));
        btn.parent = Some(win_idx);
        let btn_idx = arena.push(btn);

        let mut label = WidgetNode::new("LootSlot0Text", Some(WidgetKind::FontString));
        label.parent = Some(btn_idx);
        let label_idx = arena.push(label);

        // find_interactive_widget on label returns btn
        assert_eq!(find_interactive_widget(&arena, label_idx), btn_idx);
        // find_movable_ancestor on btn returns None because it's a button
        assert_eq!(find_movable_ancestor(&arena, btn_idx), None);
        // find_movable_ancestor on label returns None because its parent is a button
        assert_eq!(find_movable_ancestor(&arena, label_idx), None);
        // find_movable_ancestor on win returns Some(win_idx)
        assert_eq!(find_movable_ancestor(&arena, win_idx), Some(win_idx));
    }

    /// Un emplacement d'objet dans un sac déplaçable doit produire un glisser
    /// d'objet, jamais un déplacement du sac : sans cette exclusivité, sortir un
    /// objet de sa case embarquait la fenêtre entière.
    #[test]
    fn item_slot_in_movable_container_drags_item_not_window() {
        let mut arena = crate::widget::WidgetArena::default();
        let mut bag = WidgetNode::new("ContainerFrame1", Some(WidgetKind::Frame));
        bag.movable = true;
        let bag_idx = arena.push(bag);

        // Emplacement d'objet purement structurel (pas de `kind` interactif ni de
        // script déclaré), comme ceux construits par le ContainerFrame Lua.
        let mut slot = WidgetNode::new("ContainerFrame1Item3", Some(WidgetKind::Frame));
        slot.parent = Some(bag_idx);
        let slot_idx = arena.push(slot);

        // L'emplacement remonte bien au sac déplaçable...
        assert_eq!(find_movable_ancestor(&arena, slot_idx), Some(bag_idx));
        // ...mais le glisser doit rester un glisser d'objet.
        assert_eq!(decide_drag_kind(&arena, slot_idx), Some(DragKind::Item));
        // Le fond du sac, lui, reste déplaçable.
        assert_eq!(decide_drag_kind(&arena, bag_idx), Some(DragKind::Window(bag_idx)));
    }

    /// TSK-705 : Un bouton de sort dans le grimoire déplaçable (SpellBookFrame)
    /// doit produire un DragKind::Item, même si le clic touche son icône ou son texte enfant.
    #[test]
    fn spell_button_in_spellbook_frame_drags_item_not_window() {
        let mut arena = crate::widget::WidgetArena::default();
        let mut book = WidgetNode::new("SpellBookFrame", Some(WidgetKind::Frame));
        book.movable = true;
        let book_idx = arena.push(book);

        let mut btn = WidgetNode::new("SpellButton2", Some(WidgetKind::CheckButton));
        btn.parent = Some(book_idx);
        let btn_idx = arena.push(btn);
        arena.nodes[book_idx].children.push(btn_idx);

        let mut icon = WidgetNode::new("SpellButton2IconTexture", Some(WidgetKind::Texture));
        icon.parent = Some(btn_idx);
        let icon_idx = arena.push(icon);
        arena.nodes[btn_idx].children.push(icon_idx);

        let mut label = WidgetNode::new("SpellButton2SpellName", Some(WidgetKind::FontString));
        label.parent = Some(btn_idx);
        let label_idx = arena.push(label);
        arena.nodes[btn_idx].children.push(label_idx);

        // find_interactive_widget remonte de l'icône/texte vers le SpellButton
        assert_eq!(find_interactive_widget(&arena, icon_idx), btn_idx);
        assert_eq!(find_interactive_widget(&arena, label_idx), btn_idx);

        // decide_drag_kind sur le bouton ou ses enfants produit DragKind::Item
        assert_eq!(decide_drag_kind(&arena, btn_idx), Some(DragKind::Item));
        assert_eq!(decide_drag_kind(&arena, icon_idx), Some(DragKind::Item));
        assert_eq!(decide_drag_kind(&arena, label_idx), Some(DragKind::Item));

        // Le fond de la fenêtre SpellBookFrame reste déplaçable
        assert_eq!(decide_drag_kind(&arena, book_idx), Some(DragKind::Window(book_idx)));
    }
}
