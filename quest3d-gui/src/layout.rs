//! Solveur d'ancres 2D topologique : résout la géométrie (`Rect`) de chaque widget
//! de l'arène à partir de ses `Anchor`, par passes successives (un widget n'est
//! résolu qu'une fois sa cible d'ancrage -- parent ou widget nommé -- déjà résolue).

use std::collections::HashMap;

use crate::widget::{Rect, WidgetArena};

/// Résout la géométrie de tous les widgets d'une arène. `screen` est le rectangle
/// racine implicite (`UIParent`/`WorldFrame`) servant de référence aux widgets
/// sans ancre explicite vers un widget nommé.
pub fn solve_layout(arena: &WidgetArena, screen: Rect) -> HashMap<usize, Rect> {
    solve_layout_partiel(arena, screen, HashMap::new())
}

/// Comme `solve_layout`, mais part de rectangles deja connus (`deja`, par index
/// de l'arene) et ne resout que les noeuds absents : la fusion d'une famille
/// ne recalcule ainsi que les noeuds qu'elle vient d'injecter.
pub fn solve_layout_partiel(arena: &WidgetArena, screen: Rect, deja: HashMap<usize, Rect>) -> HashMap<usize, Rect> {
    let mut resolved: HashMap<usize, Rect> = deja;

    // Les racines de l'arbre (sans parent) sont ancrées par défaut sur l'écran :
    // toute racine dont les ancres ne référencent aucun autre widget nommé pourra
    // donc être résolue dès la première passe.
    // TSK-1061 : chaque passe ne revoit que les noeuds encore en attente, dans l'ordre de l'arene
    // (meme resultat qu'un parcours complet qui saute les noeuds resolus) ; republier une famille
    // ne parcourt plus les dizaines de milliers de noeuds deja places a chaque passe.
    let mut en_attente: Vec<usize> = (0..arena.nodes.len()).filter(|i| !resolved.contains_key(i)).collect();
    for _pass in 0..arena.nodes.len().max(1) + 1 {
        if en_attente.is_empty() {
            break;
        }
        let mut progressed = false;
        let mut restants = Vec::with_capacity(en_attente.len());
        for &idx in &en_attente {
            let node = &arena.nodes[idx];
            let Some(mut rect) = try_resolve_node(arena, node, screen, &resolved) else {
                restants.push(idx);
                continue;
            };
            {
                // TSK-544 : l'enfant defilant remonte du defilement de son
                // `ScrollFrame` ; ce qui s'ancre sur lui suit.
                if node.enfant_defilant {
                    if let Some(p) = node.parent {
                        rect.y += arena.nodes[p].defilement_vertical;
                    }
                }
                // TSK-544 : le curseur d'une glissiere suit sa valeur, comme
                // chez WoWee (`widget_tree.cpp`) : centre en largeur, 0 en haut.
                if let (Some(f), Some(p)) = (node.fraction_curseur, node.parent) {
                    if let Some(g) = resolved.get(&p) {
                        let f = f.clamp(0.0, 1.0);
                        if g.w >= g.h {
                            // Horizontale (reglages) : minimum a gauche.
                            rect.x = g.x + (g.w - rect.w).max(0.0) * f;
                            rect.y = g.y + (g.h - rect.h) * 0.5;
                        } else {
                            // Verticale (defilement) : minimum en haut.
                            rect.x = g.x + (g.w - rect.w) * 0.5;
                            rect.y = g.y + (g.h - rect.h).max(0.0) * (1.0 - f);
                        }
                    }
                }
                resolved.insert(idx, rect);
                progressed = true;
            }
        }
        en_attente = restants;
        if !progressed {
            break;
        }
    }

    // TSK-929 : ce que le solveur n'a pas pu placer est dit une fois, avec
    // l'ancre et sa cible (cycle, cible inconnue ou d'un autre sous-arbre),
    // au lieu d'etre abandonne en silence.
    if resolved.len() < arena.nodes.len() {
        signaler_les_noeuds_non_resolus(arena, &resolved);
    }

    resolved
}

/// Les noeuds deja signales (nom + description des ancres), pour ne pas
/// repeter l'avertissement a chaque frame.
fn noeuds_deja_signales() -> std::sync::MutexGuard<'static, std::collections::HashSet<String>> {
    static SIGNALES: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    SIGNALES.get_or_init(Default::default).lock().expect("verrou des noeuds signales")
}

/// TSK-929 : decrit pourquoi un noeud n'est pas resolu : chaque ancre avec sa
/// cible et l'etat de celle-ci (inconnue, elle-meme non resolue, ou resolue).
pub fn diagnostic_du_noeud(arena: &WidgetArena, idx: usize, resolved: &HashMap<usize, Rect>) -> String {
    let node = &arena.nodes[idx];
    let etat = |cible: Option<usize>| match cible {
        None => "introuvable".to_string(),
        Some(c) if resolved.contains_key(&c) => "resolue".to_string(),
        Some(c) => format!("non resolue elle-meme ({})", arena.nodes[c].name),
    };
    let ancres: Vec<String> = node
        .anchors
        .iter()
        .map(|a| {
            let (nom, cible) = match &a.relative_to {
                Some(n) => (n.clone(), arena.find(n)),
                None => ("<parent>".to_string(), node.parent),
            };
            format!("{:?} -> {nom}.{:?} [{}]", a.point, a.relative_point, etat(cible))
        })
        .collect();
    let parent = match node.parent {
        Some(p) => format!("{} [{}]", arena.nodes[p].name, etat(Some(p))),
        None => "<aucun>".to_string(),
    };
    format!("'{}' (parent {parent}) : {}", node.name, if ancres.is_empty() { "sans ancre".to_string() } else { ancres.join(" ; ") })
}

fn signaler_les_noeuds_non_resolus(arena: &WidgetArena, resolved: &HashMap<usize, Rect>) {
    let mut deja = noeuds_deja_signales();
    for idx in 0..arena.nodes.len() {
        if resolved.contains_key(&idx) {
            continue;
        }
        // Un cadre sans ancre volontairement non place (ou sous un tel cadre) n'est pas une anomalie.
        let mut n = Some(idx);
        let mut volontaire = false;
        while let Some(i) = n {
            if cadre_sans_ancre_cache(arena, &arena.nodes[i]) {
                volontaire = true;
                break;
            }
            n = arena.nodes[i].parent;
        }
        if volontaire {
            continue;
        }
        let diagnostic = diagnostic_du_noeud(arena, idx, resolved);
        if deja.insert(diagnostic.clone()) {
            bevy::log::warn!(target: "gui", "layout : noeud non resolu {diagnostic}");
        }
    }
}

/// TSK-1352 : regle du client 4.4 : un cadre (pas une region) sans ancre n'est pas place, donc pas dessine (ses enfants
/// non plus). Les cadres de mesure du dialogue (`GossipFrameSharedMixin:Update`, crees sous `GossipFrame` sans ancre)
/// s'affichaient en fantome au coin du parent. Activee pour l'interface Cata seulement : l'hote WotLK s'appuie encore
/// sur le placement par defaut (TSK-642).
static CADRES_SANS_ANCRE_INVISIBLES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn cacher_les_cadres_sans_ancre(oui: bool) {
    CADRES_SANS_ANCRE_INVISIBLES.store(oui, std::sync::atomic::Ordering::Relaxed);
}

/// Cadre sans ancre a ne pas placer (regle 4.4) : pas une region, a un parent qui n'est pas un `ScrollFrame` (dont
/// l'enfant defile sans ancre).
fn cadre_sans_ancre_cache(arena: &WidgetArena, node: &crate::widget::WidgetNode) -> bool {
    use crate::widget::WidgetKind as K;
    if !node.anchors.is_empty() || !CADRES_SANS_ANCRE_INVISIBLES.load(std::sync::atomic::Ordering::Relaxed) {
        return false;
    }
    if matches!(node.kind, Some(K::Texture) | Some(K::FontString) | None) {
        return false;
    }
    match node.parent.and_then(|p| arena.nodes.get(p)) {
        Some(parent) => !matches!(parent.kind, Some(K::ScrollFrame)),
        None => false,
    }
}

fn try_resolve_node(
    arena: &WidgetArena,
    node: &crate::widget::WidgetNode,
    screen: Rect,
    resolved: &HashMap<usize, Rect>,
) -> Option<Rect> {
    if cadre_sans_ancre_cache(arena, node) {
        return None;
    }
    if node.anchors.is_empty() {
        // Aucune ancre : dimensionné explicitement (ou hérite du rectangle parent).
        // La dimension intrinsèque ne s'applique pas ici : un libellé de bouton sans
        // ancre ni taille doit couvrir tout le bouton pour y être centré (TSK-642).
        // En l'absence d'ancre, le coin supérieur gauche du widget s'aligne sur le
        // coin supérieur gauche du parent (convention WoW / ScrollChild).
        let parent_rect = match node.parent {
            Some(p) => *resolved.get(&p)?,
            None => screen,
        };
        let w = node.width.unwrap_or(parent_rect.w);
        let h = node.height.unwrap_or(parent_rect.h);
        return Some(Rect {
            x: parent_rect.x,
            y: parent_rect.y + parent_rect.h - h,
            w,
            h,
        });
    }

    let (intrinsic_w, intrinsic_h) = node
        .intrinsic_text_size()
        .map(|(w, h)| (Some(w), Some(h)))
        .unwrap_or((None, None));
    let effective_width = node.width.or(intrinsic_w);
    // TSK-653 : une largeur explicite sans hauteur, c'est un texte qu'on enroule ;
    // sa hauteur se compte en lignes, pas en une seule.
    let hauteur_enroulee = node.width.and_then(|w| node.hauteur_enroulee(w));
    let effective_height = node.height.or(hauteur_enroulee).or(intrinsic_h);

    // Résout la position absolue (en espace écran) de chaque contrainte d'ancre.
    // Chaque contrainte fixe le point `anchor.point` de CE widget à une position donnée.
    let mut constraints: Vec<((f32, f32), (f32, f32))> = Vec::new(); // (fraction_du_point, position_absolue)
    for anchor in &node.anchors {
        let target_rect = match &anchor.relative_to {
            Some(name) if name.eq_ignore_ascii_case("UIParent") || name.eq_ignore_ascii_case("WorldFrame") => screen,
            Some(name) => match arena.find(name) {
                Some(target_idx) => *resolved.get(&target_idx)?,
                None => match node.parent {
                    Some(p) => *resolved.get(&p)?,
                    None => screen,
                },
            },
            None => match node.parent {
                Some(p) => *resolved.get(&p)?,
                None => screen,
            },
        };
        let (tx, ty) = target_rect.point_at(anchor.relative_point);
        let abs_pos = (tx + anchor.offset_x, ty + anchor.offset_y);
        constraints.push((anchor.point.fraction(), abs_pos));
    }

    Some(resolve_rect_from_constraints(&constraints, effective_width, effective_height))
}


/// Reconstruit un `Rect` à partir d'un ensemble de contraintes `(fraction_du_point, position_absolue)`.
/// Reproduit la sémantique `SetPoint` : deux contraintes aux bords opposés déterminent
/// directement la dimension ; une seule contrainte nécessite une dimension explicite.
#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
fn resolve_rect_from_constraints(
    constraints: &[((f32, f32), (f32, f32))],
    width: Option<f32>,
    height: Option<f32>,
) -> Rect {
    // Axe X : cherche une contrainte à gauche (fx=0) et une à droite (fx=1).
    let left = constraints.iter().find(|(f, _)| f.0 == 0.0).map(|(_, p)| p.0);
    let right = constraints.iter().find(|(f, _)| f.0 == 1.0).map(|(_, p)| p.0);
    let (x, w) = match (left, right, width) {
        (Some(l), Some(r), _) => (l, r - l),
        (Some(l), None, Some(w)) => (l, w),
        (None, Some(r), Some(w)) => (r - w, w),
        _ => {
            // Repli : première contrainte disponible + fraction, avec largeur explicite ou 0.
            let w = width.unwrap_or(0.0);
            let (fx, px) = constraints.first().map(|(f, p)| (f.0, p.0)).unwrap_or((0.0, 0.0));
            (px - fx * w, w)
        }
    };

    // Axe Y : cherche une contrainte en bas (fy=0) et une en haut (fy=1).
    let bottom = constraints.iter().find(|(f, _)| f.1 == 0.0).map(|(_, p)| p.1);
    let top = constraints.iter().find(|(f, _)| f.1 == 1.0).map(|(_, p)| p.1);
    let (y, h) = match (bottom, top, height) {
        (Some(b), Some(t), _) => (b, t - b),
        (Some(b), None, Some(h)) => (b, h),
        (None, Some(t), Some(h)) => (t - h, h),
        _ => {
            let h = height.unwrap_or(0.0);
            let (fy, py) = constraints.first().map(|(f, p)| (f.1, p.1)).unwrap_or((0.0, 0.0));
            (py - fy * h, h)
        }
    };

    Rect { x, y, w, h }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widget::{Anchor, AnchorPoint, WidgetKind, WidgetNode};

    fn screen() -> Rect {
        Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 }
    }

    #[test]
    fn single_anchor_topleft_with_explicit_size_positions_from_parent_corner() {
        let mut arena = WidgetArena::default();
        let mut node = WidgetNode::new("CharacterFrame", Some(WidgetKind::Frame));
        node.width = Some(384.0);
        node.height = Some(512.0);
        node.anchors.push(Anchor {
            point: AnchorPoint::TopLeft,
            relative_to: None,
            relative_point: AnchorPoint::TopLeft,
            offset_x: 10.0,
            offset_y: -20.0,
        });
        arena.push(node);

        let resolved = solve_layout(&arena, screen());
        let rect = resolved[&0];
        // TOPLEFT du parent (0, 768) + offset (10, -20) = (10, 748) = coin haut-gauche du widget.
        assert_eq!(rect.w, 384.0);
        assert_eq!(rect.h, 512.0);
        assert_eq!(rect.x, 10.0);
        assert_eq!(rect.y, 748.0 - 512.0);
    }

    #[test]
    fn set_all_points_style_two_opposite_anchors_derive_size() {
        let mut arena = WidgetArena::default();
        let mut node = WidgetNode::new("Backdrop", Some(WidgetKind::Frame));
        node.anchors.push(Anchor {
            point: AnchorPoint::TopLeft,
            relative_to: None,
            relative_point: AnchorPoint::TopLeft,
            offset_x: 0.0,
            offset_y: 0.0,
        });
        node.anchors.push(Anchor {
            point: AnchorPoint::BottomRight,
            relative_to: None,
            relative_point: AnchorPoint::BottomRight,
            offset_x: 0.0,
            offset_y: 0.0,
        });
        arena.push(node);

        let resolved = solve_layout(&arena, screen());
        let rect = resolved[&0];
        assert_eq!(rect, screen());
    }

    #[test]
    fn anchor_relative_to_named_sibling_resolved_after_it() {
        let mut arena = WidgetArena::default();
        let mut left = WidgetNode::new("ParentLeft", Some(WidgetKind::Texture));
        left.width = Some(12.0);
        left.height = Some(22.0);
        left.anchors.push(Anchor {
            point: AnchorPoint::TopLeft,
            relative_to: None,
            relative_point: AnchorPoint::TopLeft,
            offset_x: 0.0,
            offset_y: 0.0,
        });
        arena.push(left);

        let mut middle = WidgetNode::new("ParentMiddle", Some(WidgetKind::Texture));
        middle.height = Some(22.0);
        middle.anchors.push(Anchor {
            point: AnchorPoint::TopLeft,
            relative_to: Some("ParentLeft".to_string()),
            relative_point: AnchorPoint::TopRight,
            offset_x: 0.0,
            offset_y: 0.0,
        });
        middle.anchors.push(Anchor {
            point: AnchorPoint::BottomRight,
            relative_to: None,
            relative_point: AnchorPoint::BottomRight,
            offset_x: 0.0,
            offset_y: 0.0,
        });
        arena.push(middle);

        let resolved = solve_layout(&arena, screen());
        let left_rect = resolved[&0];
        let middle_rect = resolved[&1];
        assert_eq!(left_rect.x, 0.0);
        assert_eq!(left_rect.w, 12.0);
        // ParentMiddle démarre exactement où ParentLeft finit (TOPRIGHT).
        assert_eq!(middle_rect.x, left_rect.x + left_rect.w);
        assert_eq!(middle_rect.w, screen().w - middle_rect.x);
    }

    #[test]
    fn un_libelle_de_bouton_sans_ancre_couvre_tout_le_bouton() {
        // TSK-642 : la dimension intrinsèque du texte (TSK-640) ne doit pas rétrécir
        // un FontString sans ancre ni taille, sinon le libellé quitte le centre du bouton.
        let mut arena = WidgetArena::default();
        let mut bouton = WidgetNode::new("AccountLoginTestButton", Some(WidgetKind::Button));
        bouton.width = Some(110.0);
        bouton.height = Some(34.0);
        bouton.anchors.push(Anchor {
            point: AnchorPoint::TopLeft,
            relative_to: None,
            relative_point: AnchorPoint::TopLeft,
            offset_x: 0.0,
            offset_y: 0.0,
        });
        arena.push(bouton);

        let mut libelle = WidgetNode::new("AccountLoginTestButtonText", Some(WidgetKind::FontString));
        libelle.parent = Some(0);
        libelle.text = Some("Tester".to_string());
        arena.push(libelle);

        let resolved = solve_layout(&arena, screen());
        assert_eq!(resolved[&1], resolved[&0]);
    }

    #[test]
    fn un_texte_a_largeur_imposee_compte_ses_lignes_en_hauteur() {
        // TSK-653 : `<AbsDimension x="280" y="0"/>` veut dire « enroule a 280 ».
        // La hauteur suit alors le nombre de lignes. Ce test borne la regle avec
        // celle de TSK-642 juste au-dessus : elle ne vaut *que* pour un
        // FontString de largeur explicite, jamais pour un libelle sans taille.
        let mut arena = WidgetArena::default();
        let mut texte = WidgetNode::new("Description", Some(WidgetKind::FontString));
        texte.width = Some(100.0);
        texte.font_size = Some(10.0);
        // A 10 de fonte, un caractere vaut 5,5 : 40 caracteres font 220, soit
        // trois lignes de 100.
        texte.text = Some("x".repeat(40));
        texte.anchors.push(Anchor {
            point: AnchorPoint::TopLeft,
            relative_to: None,
            relative_point: AnchorPoint::TopLeft,
            offset_x: 0.0,
            offset_y: 0.0,
        });
        arena.push(texte);

        let resolved = solve_layout(&arena, screen());
        let rect = resolved[&0];
        assert_eq!(rect.w, 100.0);
        assert!(
            (rect.h - 3.0 * 11.0).abs() < 0.01,
            "hauteur {} pour trois lignes de 11",
            rect.h
        );
    }

    #[test]
    fn unresolvable_cycle_is_skipped_without_panicking() {
        let mut arena = WidgetArena::default();
        let mut a = WidgetNode::new("A", Some(WidgetKind::Frame));
        a.anchors.push(Anchor {
            point: AnchorPoint::TopLeft,
            relative_to: Some("B".to_string()),
            relative_point: AnchorPoint::TopLeft,
            offset_x: 0.0,
            offset_y: 0.0,
        });
        arena.push(a);
        let mut b = WidgetNode::new("B", Some(WidgetKind::Frame));
        b.anchors.push(Anchor {
            point: AnchorPoint::TopLeft,
            relative_to: Some("A".to_string()),
            relative_point: AnchorPoint::TopLeft,
            offset_x: 0.0,
            offset_y: 0.0,
        });
        arena.push(b);

        let resolved = solve_layout(&arena, screen());
        assert!(resolved.is_empty());
    }

    #[test]
    fn unanchored_child_with_explicit_height_aligns_to_parent_top_left() {
        let mut arena = WidgetArena::default();
        let mut container = WidgetNode::new("Container", Some(WidgetKind::Frame));
        container.width = Some(300.0);
        container.height = Some(200.0);
        container.anchors.push(Anchor {
            point: AnchorPoint::TopLeft,
            relative_to: None,
            relative_point: AnchorPoint::TopLeft,
            offset_x: 10.0,
            offset_y: -20.0,
        });
        arena.push(container);

        let mut scroll_child = WidgetNode::new("ScrollChild", Some(WidgetKind::Frame));
        scroll_child.parent = Some(0);
        scroll_child.width = Some(300.0);
        scroll_child.height = Some(400.0); // plus haut que le conteneur
        arena.push(scroll_child);

        let resolved = solve_layout(&arena, screen());
        let c_rect = resolved[&0];
        let sc_rect = resolved[&1];
        // Le haut du ScrollChild (sc_rect.y + sc_rect.h) doit correspondre au haut du conteneur (c_rect.y + c_rect.h)
        assert_eq!(sc_rect.y + sc_rect.h, c_rect.y + c_rect.h);
        assert_eq!(sc_rect.x, c_rect.x);
    }
}

/// TSK-544 : rectangle de decoupe de chaque widget decoupe, a la maniere de
/// WoWee (`clipTo`) : un enfant defilant est borne par la fenetre de son
/// `ScrollFrame` (elle-meme bornee par une decoupe englobante), et toute sa
/// descendance herite de la meme borne. Les widgets absents ne sont pas
/// decoupes.
pub fn rectangles_de_decoupe(arena: &WidgetArena, rects: &HashMap<usize, Rect>) -> HashMap<usize, Rect> {
    rectangles_de_decoupe_depuis(arena, rects, 0)
}

/// Comme `rectangles_de_decoupe`, mais seulement pour les noeuds d'index
/// `>= depuis` (les ascendants decoupes sont remontes au besoin).
pub fn rectangles_de_decoupe_depuis(arena: &WidgetArena, rects: &HashMap<usize, Rect>, depuis: usize) -> HashMap<usize, Rect> {
    fn decoupe(
        arena: &WidgetArena,
        rects: &HashMap<usize, Rect>,
        idx: usize,
        memo: &mut HashMap<usize, Option<Rect>>,
    ) -> Option<Rect> {
        if let Some(d) = memo.get(&idx) {
            return *d;
        }
        memo.insert(idx, None); // garde contre un cycle de parents
        let node = &arena.nodes[idx];
        let d = node.parent.and_then(|p| {
            let heritee = decoupe(arena, rects, p, memo);
            // TSK-1408 : un parent qui decoupe ses enfants (`clipChildren`) agit comme la fenetre d'un `ScrollFrame`.
            if node.enfant_defilant || arena.nodes[p].decoupe_ses_enfants {
                let fenetre = rects.get(&p).copied()?;
                Some(match heritee {
                    Some(h) => intersection(fenetre, h).unwrap_or(Rect { x: fenetre.x, y: fenetre.y, w: 0.0, h: 0.0 }),
                    None => fenetre,
                })
            } else {
                heritee
            }
        });
        memo.insert(idx, d);
        d
    }
    let mut memo = HashMap::new();
    let mut sortie = HashMap::new();
    for idx in depuis..arena.nodes.len() {
        if let Some(d) = decoupe(arena, rects, idx, &mut memo) {
            sortie.insert(idx, d);
        }
    }
    sortie
}

/// Intersection de deux rectangles, `None` si elle est vide.
pub fn intersection(a: Rect, b: Rect) -> Option<Rect> {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = (a.x + a.w).min(b.x + b.w);
    let y1 = (a.y + a.h).min(b.y + b.h);
    (x1 > x0 && y1 > y0).then_some(Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 })
}

#[cfg(test)]
mod tsk544_decoupe {
    use super::*;
    use crate::widget::{WidgetKind, WidgetNode};

    /// Fenetre 100x50 en (10, 100) ; enfant defilant 100x200 ; un texte au
    /// fond de l'enfant, une barre de defilement a cote de la fenetre.
    fn arene(defilement: f32) -> WidgetArena {
        let mut arena = WidgetArena::default();
        let mut fenetre = WidgetNode::new("Fenetre", Some(WidgetKind::ScrollFrame));
        fenetre.anchors = vec![crate::widget::Anchor {
            point: crate::widget::AnchorPoint::BottomLeft,
            relative_to: None,
            relative_point: crate::widget::AnchorPoint::BottomLeft,
            offset_x: 10.0,
            offset_y: 100.0,
        }];
        fenetre.width = Some(100.0);
        fenetre.height = Some(50.0);
        fenetre.defilement_vertical = defilement;
        let f = arena.push(fenetre);
        let mut enfant = WidgetNode::new("Enfant", Some(WidgetKind::Frame));
        enfant.parent = Some(f);
        enfant.width = Some(100.0);
        enfant.height = Some(200.0);
        enfant.enfant_defilant = true;
        let e = arena.push(enfant);
        arena.nodes[f].children.push(e);
        let mut texte = WidgetNode::new("Texte", Some(WidgetKind::FontString));
        texte.parent = Some(e);
        texte.anchors = vec![crate::widget::Anchor {
            point: crate::widget::AnchorPoint::BottomLeft,
            relative_to: None,
            relative_point: crate::widget::AnchorPoint::BottomLeft,
            offset_x: 0.0,
            offset_y: 0.0,
        }];
        texte.width = Some(100.0);
        texte.height = Some(20.0);
        let t = arena.push(texte);
        arena.nodes[e].children.push(t);
        let mut barre = WidgetNode::new("Barre", Some(WidgetKind::Slider));
        barre.parent = Some(f);
        barre.anchors = vec![crate::widget::Anchor {
            point: crate::widget::AnchorPoint::TopLeft,
            relative_to: None,
            relative_point: crate::widget::AnchorPoint::TopRight,
            offset_x: 6.0,
            offset_y: 0.0,
        }];
        barre.width = Some(16.0);
        barre.height = Some(50.0);
        let b = arena.push(barre);
        arena.nodes[f].children.push(b);
        arena
    }

    fn ecran() -> Rect {
        Rect { x: 0.0, y: 0.0, w: 800.0, h: 600.0 }
    }

    #[test]
    fn le_contenu_sous_la_fenetre_est_decoupe_et_la_barre_ne_l_est_pas() {
        let arena = arene(0.0);
        let rects = solve_layout(&arena, ecran());
        let decoupes = rectangles_de_decoupe(&arena, &rects);
        let fenetre = rects[&arena.find("Fenetre").unwrap()];
        let texte = arena.find("Texte").unwrap();
        assert_eq!(decoupes.get(&texte).copied(), Some(fenetre), "descendance bornee a la fenetre");
        assert!(intersection(rects[&texte], fenetre).is_none(), "le texte du fond est hors fenetre");
        assert!(!decoupes.contains_key(&arena.find("Barre").unwrap()), "la barre n'est pas decoupee");
        assert!(!decoupes.contains_key(&arena.find("Fenetre").unwrap()));
    }

    #[test]
    fn le_curseur_suit_la_valeur_de_sa_glissiere() {
        let place = |f: f32| {
            let mut arena = arene(0.0);
            let barre = arena.find("Barre").unwrap();
            let mut curseur = WidgetNode::new("Curseur", Some(WidgetKind::Texture));
            curseur.parent = Some(barre);
            curseur.width = Some(16.0);
            curseur.height = Some(10.0);
            curseur.fraction_curseur = Some(f);
            let c = arena.push(curseur);
            arena.nodes[barre].children.push(c);
            let rects = solve_layout(&arena, ecran());
            (rects[&barre], rects[&c])
        };
        let (barre, haut) = place(0.0);
        assert_eq!(haut.y + haut.h, barre.y + barre.h, "valeur minimale : en haut");
        let (_, bas) = place(1.0);
        assert_eq!(bas.y, barre.y, "valeur maximale : en bas");
    }

    /// TSK-652 : sur une glissiere horizontale, le curseur va de gauche a droite.
    #[test]
    fn le_curseur_d_une_glissiere_horizontale_va_de_gauche_a_droite() {
        let place = |f: f32| {
            let mut arena = WidgetArena::default();
            let mut g = WidgetNode::new("Reglage", Some(WidgetKind::Slider));
            g.width = Some(200.0);
            g.height = Some(20.0);
            let gi = arena.push(g);
            let mut c = WidgetNode::new("Poignee", Some(WidgetKind::Texture));
            c.parent = Some(gi);
            c.width = Some(20.0);
            c.height = Some(20.0);
            c.fraction_curseur = Some(f);
            let ci = arena.push(c);
            arena.nodes[gi].children.push(ci);
            let rects = solve_layout(&arena, ecran());
            (rects[&gi], rects[&ci])
        };
        let (g, gauche) = place(0.0);
        assert_eq!(gauche.x, g.x);
        let (_, droite) = place(1.0);
        assert_eq!(droite.x + droite.w, g.x + g.w);
    }

    #[test]
    fn defiler_jusqu_en_bas_fait_entrer_le_fond_dans_la_fenetre() {
        let arena = arene(150.0);
        let rects = solve_layout(&arena, ecran());
        let fenetre = rects[&arena.find("Fenetre").unwrap()];
        let texte = rects[&arena.find("Texte").unwrap()];
        assert_eq!(texte.y, fenetre.y, "le bas de l'enfant rejoint le bas de la fenetre");
        assert!(intersection(texte, fenetre).is_some());
    }
}

/// TSK-1408 : un cadre qui decoupe ses enfants (`clipChildren`) coupe aussi ses petits-enfants a son rectangle.
#[cfg(test)]
mod tsk1408_decoupe_des_enfants {
    use super::*;
    use crate::widget::{WidgetArena, WidgetKind, WidgetNode};

    #[test]
    fn un_cadre_qui_decoupe_coupe_ses_descendants() {
        let mut arena = WidgetArena::default();
        let mut boite = WidgetNode::new("Boite", Some(WidgetKind::Frame));
        boite.width = Some(100.0);
        boite.height = Some(50.0);
        boite.decoupe_ses_enfants = true;
        let b = arena.push(boite);
        arena.roots.push(b);
        let mut contenu = WidgetNode::new("Contenu", Some(WidgetKind::Frame));
        contenu.parent = Some(b);
        contenu.width = Some(100.0);
        contenu.height = Some(300.0);
        let c = arena.push(contenu);
        arena.nodes[b].children.push(c);
        let mut ligne = WidgetNode::new("Ligne", Some(WidgetKind::Frame));
        ligne.parent = Some(c);
        ligne.width = Some(100.0);
        ligne.height = Some(20.0);
        let l = arena.push(ligne);
        arena.nodes[c].children.push(l);
        let rects = solve_layout(&arena, Rect { x: 0.0, y: 0.0, w: 800.0, h: 600.0 });
        let decoupes = rectangles_de_decoupe(&arena, &rects);
        let cadre = rects[&b];
        assert_eq!(decoupes.get(&c).copied(), Some(cadre), "enfant coupe au cadre");
        assert_eq!(decoupes.get(&l).copied(), Some(cadre), "petit-enfant coupe au cadre");
        assert!(!decoupes.contains_key(&b), "le cadre lui-meme n'est pas coupe");
    }
}
