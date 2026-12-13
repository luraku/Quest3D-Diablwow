//! Parseur FrameXML/GlueXML : lit un document `<Ui>...</Ui>` officiel Blizzard,
//! résout l'héritage de templates virtuels (`virtual="true"`, `inherits="..."`) et
//! la substitution `$parent`, puis peuple une `WidgetArena` prête pour le solveur
//! d'ancres (`layout::solve_layout`).

use std::collections::HashMap;
use std::io::BufRead;

use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;

use crate::widget::{Anchor, AnchorPoint, FrameStrata, WidgetArena, WidgetKind, WidgetNode};

/// Représentation intermédiaire brute d'un élément XML, avant résolution des templates.
#[derive(Debug, Clone, Default)]
struct RawNode {
    tag: String,
    name: Option<String>,
    inherits: Vec<String>,
    is_virtual: bool,
    width: Option<f32>,
    height: Option<f32>,
    strata: Option<FrameStrata>,
    level: Option<i32>,
    /// Calque `<Layer level="BACKGROUND|BORDER|...">` de la région, distinct du
    /// `frameLevel` du cadre qui la porte (TSK-587).
    draw_layer: Option<i32>,
    hidden: bool,
    movable: bool,
    texture_file: Option<String>,
    tex_coords: Option<(f32, f32, f32, f32)>,
    slice_border: Option<f32>,
    font_size: Option<f32>,
    text: Option<String>,
    anchors: Vec<RawAnchor>,
    scripts: HashMap<String, String>,
    children: Vec<RawNode>,
    password: bool,
    color: Option<(f32, f32, f32, f32)>,
    justify_h: Option<String>,
    justify_v: Option<String>,
}

#[derive(Debug, Clone)]
struct RawAnchor {
    point: String,
    relative_to: Option<String>,
    relative_point: Option<String>,
    offset_x: f32,
    offset_y: f32,
}

/// Tags dont les enfants doivent être remontés directement dans le widget parent
/// (conteneurs de mise en page FrameXML sans signification hiérarchique propre).
const FLATTENING_CONTAINERS: &[&str] = &["Layers", "Layer", "Frames"];

/// Tags "slot" nommant un sous-élément texture/texte inline (hors balise `Texture`/`FontString`
/// directe) -- mappés vers le WidgetKind approprié pour rester dans le sous-ensemble TSK-440.
fn slot_kind(tag: &str) -> Option<WidgetKind> {
    if tag.ends_with("Texture") {
        Some(WidgetKind::Texture)
    } else if tag == "ButtonText" || tag.ends_with("FontString") {
        Some(WidgetKind::FontString)
    } else {
        None
    }
}

fn attr(e: &BytesStart, name: &str) -> Option<String> {
    e.attributes().flatten().find_map(|a| {
        if a.key.as_ref() == name.as_bytes() {
            a.unescape_value().ok().map(|c| c.into_owned())
        } else {
            None
        }
    })
}

fn attr_f32(e: &BytesStart, name: &str) -> Option<f32> {
    attr(e, name).and_then(|s| s.parse().ok())
}

/// Parse un document FrameXML complet et retourne l'arène de widgets résolue
/// (templates inlinés, `$parent` substitué). Les éléments `virtual="true"`
/// (déclarations de template) ne sont pas instanciés comme widgets réels.
pub fn parse_framexml(xml: &str) -> WidgetArena {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let top_level = read_children_until_eof(&mut reader);

    let mut registry: HashMap<String, RawNode> = HashMap::new();
    for node in &top_level {
        collect_virtual_templates(node, &mut registry);
    }

    let mut arena = WidgetArena::default();
    for node in &top_level {
        if node.is_virtual {
            continue;
        }
        let inlined = inline_templates(node, &registry);
        instantiate(&inlined, "", None, &mut arena);
    }
    arena
}

fn collect_virtual_templates(node: &RawNode, registry: &mut HashMap<String, RawNode>) {
    if node.is_virtual {
        if let Some(name) = &node.name {
            registry.insert(name.clone(), node.clone());
        }
    }
    for child in &node.children {
        collect_virtual_templates(child, registry);
    }
}

/// Fusionne récursivement les templates hérités (`inherits`) dans `node`, retourne
/// un `RawNode` équivalent sans `inherits` restant (entièrement "inliné").
fn inline_templates(node: &RawNode, registry: &HashMap<String, RawNode>) -> RawNode {
    let mut merged = RawNode {
        tag: node.tag.clone(),
        name: node.name.clone(),
        strata: node.strata,
        ..Default::default()
    };

    for template_name in &node.inherits {
        if let Some(template) = registry.get(template_name) {
            let inlined_template = inline_templates(template, registry);
            merge_fields(&mut merged, &inlined_template);
            merge_children(&mut merged, &inlined_template.children, registry);
        }
    }
    merge_fields(&mut merged, node);
    merge_children(&mut merged, &node.children, registry);

    merged
}

fn merge_fields(dst: &mut RawNode, src: &RawNode) {
    if src.width.is_some() {
        dst.width = src.width;
    }
    if src.height.is_some() {
        dst.height = src.height;
    }
    if src.strata.is_some() {
        dst.strata = src.strata;
    }
    if src.level.is_some() {
        dst.level = src.level;
    }
    if src.draw_layer.is_some() {
        dst.draw_layer = src.draw_layer;
    }
    if src.hidden {
        dst.hidden = true;
    }
    if src.password {
        dst.password = true;
    }
    if src.texture_file.is_some() {
        dst.texture_file = src.texture_file.clone();
    }
    if src.tex_coords.is_some() {
        dst.tex_coords = src.tex_coords;
    }
    if src.slice_border.is_some() {
        dst.slice_border = src.slice_border;
    }
    if src.text.is_some() {
        dst.text = src.text.clone();
    }
    if src.color.is_some() {
        dst.color = src.color;
    }
    if src.font_size.is_some() { dst.font_size = src.font_size; }
    if src.justify_h.is_some() {
        dst.justify_h = src.justify_h.clone();
    }
    if src.justify_v.is_some() {
        dst.justify_v = src.justify_v.clone();
    }
    if !src.anchors.is_empty() {
        dst.anchors = src.anchors.clone();
    }
    for (k, v) in &src.scripts {
        dst.scripts.insert(k.clone(), v.clone());
    }
}

/// Fusionne les enfants d'un template dans `dst.children` : un enfant du template
/// dont le `name` littéral (ex: `"$parentLeft"`) est redéfini par un enfant portant
/// le même nom est fusionné (override), sinon il est simplement ajouté.
fn merge_children(dst: &mut RawNode, incoming: &[RawNode], registry: &HashMap<String, RawNode>) {
    for child in incoming {
        let inlined_child = inline_templates(child, registry);
        let existing = inlined_child
            .name
            .as_ref()
            .and_then(|n| dst.children.iter().position(|c| c.name.as_deref() == Some(n)));
        match existing {
            Some(pos) => {
                let existing_node = dst.children[pos].clone();
                let mut replacement = existing_node;
                merge_fields(&mut replacement, &inlined_child);
                merge_children(&mut replacement, &inlined_child.children, registry);
                dst.children[pos] = replacement;
            }
            None => dst.children.push(inlined_child),
        }
    }
}

fn substitute_parent(s: &str, parent_ctx: &str) -> String {
    s.replace("$parent", parent_ctx)
}

/// Convertit un `RawNode` déjà inliné en `WidgetNode`(s) réels dans l'arène, en
/// substituant `$parent` avec le nom effectif du parent en cours de résolution.
fn instantiate(
    raw: &RawNode,
    parent_ctx: &str,
    parent_idx: Option<usize>,
    arena: &mut WidgetArena,
) -> Option<usize> {
    if raw.tag == "__flatten__" {
        for child in &raw.children {
            instantiate(child, parent_ctx, parent_idx, arena);
        }
        return None;
    }

    let kind = WidgetKind::from_tag(&raw.tag).or_else(|| slot_kind(&raw.tag))?;

    let eff_name = raw
        .name
        .as_ref()
        .map(|n| substitute_parent(n, parent_ctx))
        .unwrap_or_default();

    let parent_strata = parent_idx.map(|p| arena.nodes[p].strata);
    let parent_level = parent_idx.map(|p| arena.nodes[p].level);

    let mut widget = WidgetNode::new(eff_name, Some(kind));
    widget.parent = parent_idx;
    widget.width = raw.width;
    widget.height = raw.height;
    widget.strata = raw.strata.or(parent_strata).unwrap_or_default();
    widget.level = raw.level.or_else(|| parent_level.map(|l| l + 1)).unwrap_or(0);
    // Les textures d'état d'un bouton ne sont pas dans un `<Layer>` : Blizzard
    // leur donne un calque implicite (TSK-587).
    widget.draw_layer = raw.draw_layer.unwrap_or(match raw.tag.as_str() {
        "NormalTexture" | "PushedTexture" | "DisabledTexture" => 2,
        "HighlightTexture" => 4,
        _ => 0,
    });
    // `PushedTexture`/`HighlightTexture`/`DisabledTexture` ne sont montrées par
    // Blizzard que pendant l'état d'interaction correspondant (souris enfoncée,
    // survol, bouton désactivé) -- géré côté moteur, jamais via `hidden` dans le
    // XML. Ce parseur n'implémente pas ces états d'interaction : les masquer par
    // défaut évite qu'elles ne recouvrent en permanence la `NormalTexture`/l'icône
    // (ex. `ButtonHilight-Square` est opaque noir au centre, censé être combiné en
    // mode `ADD` uniquement au survol).
    let is_interaction_state_texture = matches!(raw.tag.as_str(), "PushedTexture" | "HighlightTexture" | "DisabledTexture");
    widget.visible = !raw.hidden && !is_interaction_state_texture;
    widget.movable = raw.movable;
    widget.texture_file = raw.texture_file.clone();
    widget.tex_coords = raw.tex_coords;
    widget.slice_border = raw.slice_border;
    widget.text = raw.text.clone();
    widget.font_size = raw.font_size;
    widget.scripts = raw.scripts.clone();
    widget.is_password = raw.password;
    widget.color = raw.color;
    widget.justify_h = raw.justify_h.clone();
    widget.justify_v = raw.justify_v.clone();
    widget.anchors = raw
        .anchors
        .iter()
        .filter_map(|a| {
            let point = AnchorPoint::from_str(&a.point)?;
            let relative_point = a
                .relative_point
                .as_deref()
                .and_then(AnchorPoint::from_str)
                .unwrap_or(point);
            let relative_to = a.relative_to.as_ref().map(|r| substitute_parent(r, parent_ctx));
            Some(Anchor {
                point,
                relative_to,
                relative_point,
                offset_x: a.offset_x,
                offset_y: a.offset_y,
            })
        })
        .collect();

    let idx = arena.push(widget);
    if let Some(p) = parent_idx {
        arena.nodes[p].children.push(idx);
    } else {
        arena.roots.push(idx);
    }

    let own_ctx = arena.nodes[idx].name.clone();
    for child in &raw.children {
        instantiate(child, &own_ctx, Some(idx), arena);
    }

    Some(idx)
}

// --- Lecture XML brute (quick-xml event loop) -----------------------------------

fn read_children_until_eof<R: BufRead>(reader: &mut Reader<R>) -> Vec<RawNode> {
    let mut out = Vec::new();
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if tag == "Ui" {
                    out.extend(read_children_until_end(reader, "Ui"));
                } else {
                    if let Some(node) = read_element(reader, &e, false) {
                        out.push(node);
                    }
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        buf.clear();
    }
    out
}

fn read_children_until_end<R: BufRead>(reader: &mut Reader<R>, end_tag: &str) -> Vec<RawNode> {
    let mut out = Vec::new();
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                if let Some(node) = read_element(reader, &e, false) {
                    if node.tag == "__flatten__" {
                        out.extend(node.children);
                    } else {
                        out.push(node);
                    }
                }
            }
            Ok(Event::Empty(e)) => {
                if let Some(node) = read_element(reader, &e, true) {
                    out.push(node);
                }
            }
            Ok(Event::End(e)) if e.name().as_ref() == end_tag.as_bytes() => break,
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        buf.clear();
    }
    out
}

fn layer_level_from_str(s: &str) -> i32 {
    match s.to_ascii_uppercase().as_str() {
        "BACKGROUND" => 0,
        "BORDER" => 1,
        "ARTWORK" => 2,
        "OVERLAY" => 3,
        "HIGHLIGHT" => 4,
        _ => s.parse().unwrap_or(0),
    }
}

/// Lit un élément complet (attributs + descendants) en tenant compte des conteneurs
/// de mise en page transparents (`Layers`, `Layer`, `Frames`) qui remontent leurs
/// enfants directement au niveau du widget englobant.
fn read_element<R: BufRead>(reader: &mut Reader<R>, start: &BytesStart, is_empty: bool) -> Option<RawNode> {
    let tag = String::from_utf8_lossy(start.name().as_ref()).to_string();

    if FLATTENING_CONTAINERS.contains(&tag.as_str()) {
        if is_empty {
            return None;
        }
        let layer_lvl = if tag == "Layer" {
            attr(start, "level").map(|l| layer_level_from_str(&l))
        } else {
            None
        };
        let mut flattened = read_children_until_end(reader, &tag);
        if let Some(lvl) = layer_lvl {
            for child in &mut flattened {
                // TSK-587 : le calque alimente `draw_layer`, pas `level`. Écrit
                // dans `level`, il écrasait le niveau du cadre porteur — une
                // région BACKGROUND d'un cadre de niveau 5 retombait au niveau
                // 0 et passait sous tout l'écran.
                if child.draw_layer.is_none() {
                    child.draw_layer = Some(lvl);
                }
            }
        }
        // Remonte les enfants au parent via un nœud "transparent" fusionné plus haut.
        return Some(RawNode {
            tag: "__flatten__".to_string(),
            children: flattened,
            ..Default::default()
        });
    }

    let mut node = RawNode {
        tag: tag.clone(),
        name: attr(start, "name"),
        is_virtual: attr(start, "virtual").as_deref() == Some("true"),
        inherits: attr(start, "inherits")
            .map(|s| s.split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect())
            .unwrap_or_default(),
        strata: attr(start, "frameStrata").as_deref().and_then(FrameStrata::from_str),
        level: attr(start, "frameLevel").and_then(|s| s.parse().ok()),
        hidden: attr(start, "hidden").as_deref() == Some("true"),
        movable: attr(start, "movable").as_deref() == Some("true"),
        texture_file: attr(start, "file"),
        slice_border: attr(start, "sliceBorder").and_then(|s| s.parse().ok()),
        font_size: attr(start, "fontHeight").and_then(|s| s.parse().ok()),
        text: attr(start, "text"),
        password: attr(start, "password").as_deref() == Some("true"),
        justify_h: attr(start, "justifyH").or_else(|| attr(start, "justifyh")).map(|s| s.to_uppercase()),
        justify_v: attr(start, "justifyV").or_else(|| attr(start, "justifyv")).map(|s| s.to_uppercase()),
        ..Default::default()
    };

    if is_empty {
        return Some(finish_flatten(node));
    }

    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let child_tag = String::from_utf8_lossy(e.name().as_ref()).to_string();
                handle_child_start(reader, &mut node, &child_tag, &e);
            }
            Ok(Event::Empty(e)) => {
                let child_tag = String::from_utf8_lossy(e.name().as_ref()).to_string();
                handle_child_empty(&mut node, &child_tag, &e);
            }
            Ok(Event::Text(t)) => {
                if let Ok(txt) = t.unescape() {
                    let txt = txt.trim();
                    if !txt.is_empty() {
                        if is_script_tag(&node.tag) {
                            // géré via handle_child_start pour les balises <On*> ; ignoré ici.
                        } else if node.text.is_none() {
                            node.text = Some(txt.to_string());
                        }
                    }
                }
            }
            Ok(Event::End(e)) if e.name().as_ref() == tag.as_bytes() => break,
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        buf.clear();
    }

    Some(finish_flatten(node))
}

fn is_script_tag(tag: &str) -> bool {
    tag == "Scripts"
}

fn finish_flatten(node: RawNode) -> RawNode {
    node
}

fn handle_child_start<R: BufRead>(reader: &mut Reader<R>, node: &mut RawNode, child_tag: &str, e: &BytesStart) {
    match child_tag {
        "Size" => {
            let (w, h) = read_abs_dimension(reader, "Size");
            node.width = w;
            node.height = h;
        }
        "Anchors" => {
            node.anchors = read_anchors(reader);
        }
        "TexCoords" => {
            node.tex_coords = Some((
                attr_f32(e, "left").unwrap_or(0.0),
                attr_f32(e, "right").unwrap_or(1.0),
                attr_f32(e, "top").unwrap_or(0.0),
                attr_f32(e, "bottom").unwrap_or(1.0),
            ));
            skip_to_end(reader, child_tag);
        }
        "Color" => {
            node.color = Some((
                attr_f32(e, "r").unwrap_or(1.0),
                attr_f32(e, "g").unwrap_or(1.0),
                attr_f32(e, "b").unwrap_or(1.0),
                attr_f32(e, "a").unwrap_or(1.0),
            ));
            skip_to_end(reader, child_tag);
        }
        "Scripts" => {
            node.scripts = read_scripts(reader);
        }
        "Layers" | "Frames" | "Layer" => {
            let flattened = read_children_until_end(reader, child_tag);
            node.children.extend(flattened);
        }
        _ => {
            if let Some(child) = read_element(reader, e, false) {
                if child.tag == "__flatten__" {
                    node.children.extend(child.children);
                } else {
                    node.children.push(child);
                }
            }
        }
    }
}

fn handle_child_empty(node: &mut RawNode, child_tag: &str, e: &BytesStart) {
    match child_tag {
        "AbsDimension" => {
            node.width = attr_f32(e, "x");
            node.height = attr_f32(e, "y");
        }
        "TexCoords" => {
            node.tex_coords = Some((
                attr_f32(e, "left").unwrap_or(0.0),
                attr_f32(e, "right").unwrap_or(1.0),
                attr_f32(e, "top").unwrap_or(0.0),
                attr_f32(e, "bottom").unwrap_or(1.0),
            ));
        }
        "Color" => {
            node.color = Some((
                attr_f32(e, "r").unwrap_or(1.0),
                attr_f32(e, "g").unwrap_or(1.0),
                attr_f32(e, "b").unwrap_or(1.0),
                attr_f32(e, "a").unwrap_or(1.0),
            ));
        }
        // `<StatusBar>` définit sa texture/couleur de remplissage via ces balises
        // dédiées plutôt que `file=`/`<Color>` directement sur le nœud.
        "BarTexture" => {
            node.texture_file = attr(e, "file");
        }
        "BarColor" => {
            node.color = Some((
                attr_f32(e, "r").unwrap_or(1.0),
                attr_f32(e, "g").unwrap_or(1.0),
                attr_f32(e, "b").unwrap_or(1.0),
                attr_f32(e, "a").unwrap_or(1.0),
            ));
        }
        "Anchor" => {
            node.anchors.push(anchor_from_empty(e));
        }
        _ => {
            if let Some(child) = read_element_empty(e) {
                node.children.push(child);
            }
        }
    }
}

fn read_element_empty(e: &BytesStart) -> Option<RawNode> {
    let tag = String::from_utf8_lossy(e.name().as_ref()).to_string();
    Some(RawNode {
        tag: tag.clone(),
        name: attr(e, "name"),
        is_virtual: attr(e, "virtual").as_deref() == Some("true"),
        inherits: attr(e, "inherits")
            .map(|s| s.split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect())
            .unwrap_or_default(),
        strata: attr(e, "frameStrata").as_deref().and_then(FrameStrata::from_str),
        level: attr(e, "frameLevel").and_then(|s| s.parse().ok()),
        texture_file: attr(e, "file"),
        slice_border: attr(e, "sliceBorder").and_then(|s| s.parse().ok()),
        font_size: attr(e, "fontHeight").and_then(|s| s.parse().ok()),
        text: attr(e, "text"),
        hidden: attr(e, "hidden").as_deref() == Some("true"),
        password: attr(e, "password").as_deref() == Some("true"),
        justify_h: attr(e, "justifyH").or_else(|| attr(e, "justifyh")).map(|s| s.to_uppercase()),
        justify_v: attr(e, "justifyV").or_else(|| attr(e, "justifyv")).map(|s| s.to_uppercase()),
        ..Default::default()
    })
}

fn anchor_from_empty(e: &BytesStart) -> RawAnchor {
    RawAnchor {
        point: attr(e, "point").unwrap_or_default(),
        relative_to: attr(e, "relativeTo"),
        relative_point: attr(e, "relativePoint"),
        offset_x: attr_f32(e, "x").unwrap_or(0.0),
        offset_y: attr_f32(e, "y").unwrap_or(0.0),
    }
}

/// Lit un conteneur `<Size>`/`<Offset>` ne contenant qu'un `<AbsDimension x= y=/>`.
fn read_abs_dimension<R: BufRead>(reader: &mut Reader<R>, end_tag: &str) -> (Option<f32>, Option<f32>) {
    let mut w = None;
    let mut h = None;
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Empty(e)) | Ok(Event::Start(e)) if e.name().as_ref() == b"AbsDimension" => {
                w = attr_f32(&e, "x");
                h = attr_f32(&e, "y");
            }
            Ok(Event::End(e)) if e.name().as_ref() == end_tag.as_bytes() => break,
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        buf.clear();
    }
    (w, h)
}

fn read_anchors<R: BufRead>(reader: &mut Reader<R>) -> Vec<RawAnchor> {
    let mut anchors = Vec::new();
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Empty(e)) if e.name().as_ref() == b"Anchor" => {
                anchors.push(anchor_from_empty(&e));
            }
            Ok(Event::Start(e)) if e.name().as_ref() == b"Anchor" => {
                let mut anchor = anchor_from_empty(&e);
                // Anchor avec enfant <Offset><AbsDimension x= y=/></Offset> plutôt que x/y directs.
                let mut inner_buf = Vec::new();
                loop {
                    match reader.read_event_into(&mut inner_buf) {
                        Ok(Event::Start(o)) if o.name().as_ref() == b"Offset" => {
                            let mut offset_buf = Vec::new();
                            loop {
                                match reader.read_event_into(&mut offset_buf) {
                                    Ok(Event::Empty(d)) | Ok(Event::Start(d))
                                        if d.name().as_ref() == b"AbsDimension" =>
                                    {
                                        anchor.offset_x = attr_f32(&d, "x").unwrap_or(0.0);
                                        anchor.offset_y = attr_f32(&d, "y").unwrap_or(0.0);
                                    }
                                    Ok(Event::End(x)) if x.name().as_ref() == b"Offset" => break,
                                    Ok(Event::Eof) => break,
                                    Ok(_) => {}
                                    Err(_) => break,
                                }
                                offset_buf.clear();
                            }
                        }
                        Ok(Event::End(x)) if x.name().as_ref() == b"Anchor" => break,
                        Ok(Event::Eof) => break,
                        Ok(_) => {}
                        Err(_) => break,
                    }
                    inner_buf.clear();
                }
                anchors.push(anchor);
            }
            Ok(Event::End(e)) if e.name().as_ref() == b"Anchors" => break,
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        buf.clear();
    }
    anchors
}

fn read_scripts<R: BufRead>(reader: &mut Reader<R>) -> HashMap<String, String> {
    let mut scripts = HashMap::new();
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let script_name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                let mut body = String::new();
                let mut inner_buf = Vec::new();
                loop {
                    match reader.read_event_into(&mut inner_buf) {
                        Ok(Event::Text(t)) => {
                            if let Ok(txt) = t.unescape() {
                                body.push_str(&txt);
                            }
                        }
                        Ok(Event::End(e2)) if e2.name().as_ref() == script_name.as_bytes() => break,
                        Ok(Event::Eof) => break,
                        Ok(_) => {}
                        Err(_) => break,
                    }
                    inner_buf.clear();
                }
                scripts.insert(script_name, body.trim().to_string());
            }
            Ok(Event::End(e)) if e.name().as_ref() == b"Scripts" => break,
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        buf.clear();
    }
    scripts
}

fn skip_to_end<R: BufRead>(reader: &mut Reader<R>, tag: &str) {
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::End(e)) if e.name().as_ref() == tag.as_bytes() => break,
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        buf.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_simple_frame_with_size_and_anchor() {
        let xml = r#"<Ui>
            <Frame name="TestFrame">
                <Size><AbsDimension x="384" y="512"/></Size>
                <Anchors>
                    <Anchor point="TOPLEFT" x="10" y="-20"/>
                </Anchors>
            </Frame>
        </Ui>"#;
        let arena = parse_framexml(xml);
        assert_eq!(arena.nodes.len(), 1);
        let node = &arena.nodes[arena.find("TestFrame").unwrap()];
        assert_eq!(node.width, Some(384.0));
        assert_eq!(node.height, Some(512.0));
        assert_eq!(node.anchors.len(), 1);
        assert_eq!(node.anchors[0].point, AnchorPoint::TopLeft);
        assert_eq!(node.anchors[0].offset_y, -20.0);
    }

    #[test]
    fn virtual_templates_are_not_instantiated_directly() {
        let xml = r#"<Ui>
            <Texture name="MyTemplate" virtual="true" file="Interface\Test"/>
            <Frame name="RealFrame">
                <Layers><Layer level="BACKGROUND">
                    <Texture name="$parentIcon" inherits="MyTemplate"/>
                </Layer></Layers>
            </Frame>
        </Ui>"#;
        let arena = parse_framexml(xml);
        assert!(arena.find("MyTemplate").is_none());
        let frame_idx = arena.find("RealFrame").unwrap();
        let icon_idx = arena.find("RealFrameIcon").unwrap();
        assert_eq!(arena.nodes[icon_idx].texture_file.as_deref(), Some("Interface\\Test"));
        assert_eq!(arena.nodes[icon_idx].parent, Some(frame_idx));
    }

    #[test]
    fn inherits_merges_button_template_with_named_texture_slots() {
        let xml = r#"<Ui>
            <Texture name="UpTex" virtual="true" file="Interface\Buttons\Up">
                <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
            </Texture>
            <Button name="TemplateButton" virtual="true">
                <NormalTexture inherits="UpTex"/>
            </Button>
            <Button name="OkButton" inherits="TemplateButton">
                <Size><AbsDimension x="80" y="22"/></Size>
            </Button>
        </Ui>"#;
        let arena = parse_framexml(xml);
        let button_idx = arena.find("OkButton").unwrap();
        assert_eq!(arena.nodes[button_idx].width, Some(80.0));
        let child_idx = arena.nodes[button_idx].children[0];
        assert_eq!(arena.nodes[child_idx].texture_file.as_deref(), Some("Interface\\Buttons\\Up"));
        assert_eq!(arena.nodes[child_idx].tex_coords, Some((0.0, 0.625, 0.0, 0.6875)));
    }

    #[test]
    fn scripts_are_captured_as_raw_lua_source() {
        let xml = r#"<Ui>
            <Button name="Btn">
                <Scripts>
                    <OnClick>
                        DoStuff();
                    </OnClick>
                </Scripts>
            </Button>
        </Ui>"#;
        let arena = parse_framexml(xml);
        let idx = arena.find("Btn").unwrap();
        assert_eq!(arena.nodes[idx].scripts.get("OnClick").map(String::as_str), Some("DoStuff();"));
    }
    #[test]
    fn nested_layers_layer_fontstrings_are_instantiated() {
        let xml = r#"<Ui>
            <Frame name="MyFrame">
                <Layers>
                    <Layer level="ARTWORK">
                        <FontString name="MyLabel" text="Hello World"/>
                    </Layer>
                </Layers>
            </Frame>
        </Ui>"#;
        let arena = parse_framexml(xml);
        assert!(arena.find("MyFrame").is_some());
        let label_idx = arena.find("MyLabel").expect("MyLabel inside Layers/Layer must be instantiated");
        assert_eq!(arena.nodes[label_idx].text.as_deref(), Some("Hello World"));
    }
}

#[cfg(test)]
mod real_data_tests {
    use super::*;

    #[test]
    fn parses_real_uipaneltemplates_xml_without_panicking() {
        let path = &quest3d_mpq::wow("ascension-extract/extracted/interface/Interface/FrameXML/UIPanelTemplates.xml");
        let Ok(xml) = quest3d_plateforme::fs::read_to_string(path) else {
            eprintln!("skip: {path} indisponible dans cet environnement");
            return;
        };
        let arena = parse_framexml(&xml);
        assert!(arena.nodes.is_empty(), "UIPanelTemplates.xml ne définit que des templates virtual=true (aucune instance réelle)");
    }

    /// TSK-476 : valide que le parseur digère un vrai widget HUD (pas seulement
    /// un fichier de templates) -- `PlayerFrame` et ses `StatusBar` de vie/mana.
    #[test]
    fn parses_real_playerframe_xml_and_finds_statusbars() {
        let path = &quest3d_mpq::wow("ascension-extract/extracted/interface/Interface/FrameXML/PlayerFrame.xml");
        let Ok(xml) = quest3d_plateforme::fs::read_to_string(path) else {
            eprintln!("skip: {path} indisponible dans cet environnement");
            return;
        };
        let arena = parse_framexml(&xml);
        assert!(arena.find("PlayerFrame").is_some(), "le cadre racine PlayerFrame doit être instancié");
        let health_idx = arena.find("PlayerFrameHealthBar").expect("PlayerFrameHealthBar doit être instancié");
        assert_eq!(arena.nodes[health_idx].kind, Some(WidgetKind::StatusBar));
        assert_eq!(
            arena.nodes[health_idx].texture_file.as_deref(),
            Some("Interface\\TargetingFrame\\UI-StatusBar"),
            "<BarTexture file=.../> doit peupler texture_file du StatusBar"
        );
        let mana_idx = arena.find("PlayerFrameManaBar").expect("PlayerFrameManaBar doit être instancié");
        assert_eq!(arena.nodes[mana_idx].kind, Some(WidgetKind::StatusBar));
        assert_eq!(
            arena.nodes[mana_idx].color,
            Some((0.0, 0.0, 1.0, 1.0)),
            "<BarColor r= g= b=/> doit peupler color du StatusBar"
        );
    }

    /// TSK-476 : idem pour `TargetFrame`, qui utilise la substitution `$parent`
    /// (`$parentHealthBar`/`$parentManaBar`) plutôt que des noms en dur.
    #[test]
    fn parses_real_targetframe_xml_and_resolves_parent_name_substitution() {
        let path = &quest3d_mpq::wow("ascension-extract/extracted/interface/Interface/FrameXML/TargetFrame.xml");
        let Ok(xml) = quest3d_plateforme::fs::read_to_string(path) else {
            eprintln!("skip: {path} indisponible dans cet environnement");
            return;
        };
        let arena = parse_framexml(&xml);
        assert!(arena.find("TargetFrame").is_some(), "le cadre racine TargetFrame doit être instancié");
        let health_idx = arena.find("TargetFrameHealthBar")
            .expect("$parentHealthBar doit être résolu en TargetFrameHealthBar");
        assert_eq!(arena.nodes[health_idx].kind, Some(WidgetKind::StatusBar));
        assert!(arena.find("TargetFrameManaBar").is_some(), "$parentManaBar doit être résolu en TargetFrameManaBar");
    }
}
