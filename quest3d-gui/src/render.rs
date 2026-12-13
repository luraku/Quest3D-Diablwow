//! Pipeline de rendu 2D Bevy : matérialise les widgets résolus (`layout::solve_layout`)
//! en entités Bevy (`Sprite` pour Texture, `Text2d` pour FontString), sur une caméra
//! orthographique dédiée à l'overlay d'interface, superposée à la vue 3D du monde.

use std::collections::HashMap;
use std::sync::Arc;

use bevy::prelude::*;

use crate::layout::solve_layout;
use crate::widget::{icone_en_tete, morceaux_de_bordure, rectangle_du_fond, segments_colores, Anchor, Backdrop, Rect, WidgetArena, WidgetKind, WidgetNode};

/// Fraction (0, 0.5 ou 1) du bord par lequel un widget est tenu sur un axe, lue
/// sur ses `<Anchor>`. Deux ancres opposées (`LEFT` et `RIGHT`) donnent une
/// largeur, donc une tenue centrée. Sans ancre, on retombe au centre.
fn prise_sur_l_axe(anchors: &[Anchor], horizontal: bool) -> f32 {
    let fraction = |a: &Anchor| {
        let (fx, fy) = a.point.fraction();
        if horizontal { fx } else { fy }
    };
    let min = anchors.iter().map(fraction).fold(f32::INFINITY, f32::min);
    let max = anchors.iter().map(fraction).fold(f32::NEG_INFINITY, f32::max);
    if !min.is_finite() || min != max {
        0.5
    } else {
        min
    }
}

/// `justifyH`/`justifyV` ne répartissent du jeu que dans une largeur imposée.
/// Sans dimension explicite, la FontString prend l'étendue de son texte : c'est
/// alors son point d'ancrage qui décide de quel côté le texte s'étend, exactement
/// comme dans le client. Confondre les deux fait déborder un libellé ancré à
/// gauche de part et d'autre de son ancre (TSK-620 C04).
fn cote_effectif(justify: &str, a_une_dimension: bool, prise: f32, cotes: [&'static str; 3]) -> &'static str {
    if a_une_dimension {
        return match justify {
            j if j == cotes[0] => cotes[0],
            j if j == cotes[2] => cotes[2],
            _ => cotes[1],
        };
    }
    match prise {
        f if f <= 0.25 => cotes[0],
        f if f >= 0.75 => cotes[2],
        _ => cotes[1],
    }
}

/// Fournit les octets bruts d'un fichier client (BLP, TTF...) par chemin interne
/// (`Interface\...`), quelle que soit la source réelle (MPQ, CASC, dossier extrait).
/// Injecté par le consommateur (`Quest3D/src`) pour ne pas coupler `quest3d-gui`
/// à une implémentation particulière d'accès aux données client.
#[derive(Resource, Clone)]
#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
pub struct GuiFileSource(pub Arc<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>);

/// Document FrameXML actif et sa géométrie résolue -- source de vérité pour le
/// rendu et le hit-test d'input.
#[derive(Resource, Default)]
pub struct GuiState {
    pub arena: WidgetArena,
    pub rects: HashMap<usize, Rect>,
    pub screen: Rect,
    pub dirty: bool,
    /// TSK-544 : borne de chaque widget decoupe par un `ScrollFrame`
    /// (`crate::layout::rectangles_de_decoupe`) ; absent = non decoupe.
    pub decoupes: HashMap<usize, Rect>,
    /// TSK-1061 : racines des sous-arbres modifies sans toucher au reste (une plaque deplacee,
    /// une barre de vie) : seuls ceux-la sont redessines, au lieu des ~60 000 noeuds.
    pub sales: Vec<usize>,
    /// TSK-1061 : memes racines, pour la recopie de la geometrie vers le Lua.
    pub a_publier: Vec<usize>,
    /// TSK-1061 : compte les redessins complets (`dirty`).
    pub revision_complete: u64,
}

impl GuiState {
    /// TSK-1061 : le sous-arbre de `idx` a change (position, valeur, texture), le reste non.
    pub fn marquer_sale(&mut self, idx: usize) {
        self.sales.push(idx);
        self.a_publier.push(idx);
    }

    /// Le point est-il dans la partie visible du widget (hors decoupe) ?
    pub fn contient_visible(&self, idx: usize, x: f32, y: f32) -> bool {
        let dans = |r: &Rect| x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h;
        self.rects.get(&idx).is_some_and(dans) && self.decoupes.get(&idx).is_none_or(dans)
    }

    pub fn load(&mut self, arena: WidgetArena, screen: Rect) {
        self.rects = solve_layout(&arena, screen);
        self.decoupes = crate::layout::rectangles_de_decoupe(&arena, &self.rects);
        self.arena = arena;
        self.screen = screen;
        self.dirty = true;
    }
}

/// Cache des textures BLP déjà décodées en `Handle<Image>` Bevy, par chemin client.
#[derive(Resource, Default)]
pub struct GuiTextureCache(pub HashMap<String, Handle<Image>>);

/// TSK-454 étape 1.2 : textures de rendu 3D associées aux widgets `WidgetKind::Model`
/// (nom du widget -> texture cible d'une caméra secondaire), alimenté par le
/// consommateur (`Quest3D/src`, qui seul sait spawner une scène 3D -- `quest3d-gui`
/// ne fait qu'afficher la texture résultante comme un `Sprite` classique).
#[derive(Resource, Default)]
pub struct GuiModelTargets(pub HashMap<String, Handle<Image>>);

/// Marque l'entité Bevy correspondant à un widget de l'arène `GuiState`.
#[derive(Component)]
pub struct GuiWidgetEntity(pub usize);

/// Marque la caméra 2D dédiée à l'overlay d'interface (distincte de la caméra 3D monde).
#[derive(Component)]
pub struct GuiCamera;

fn to_world(rect: Rect, screen: Rect) -> (Vec3, Vec2) {
    let cx = rect.x + rect.w * 0.5 - screen.w * 0.5;
    let cy = rect.y + rect.h * 0.5 - screen.h * 0.5;
    (Vec3::new(cx, cy, 0.0), Vec2::new(rect.w.max(1.0), rect.h.max(1.0)))
}

/// Profondeur de dessin dérivée de `(FrameStrata, FrameLevel, DrawLayer)` :
/// plus haut = dessiné au-dessus. Le calque vaut au plus 4 (HIGHLIGHT) et pèse
/// 0,02, donc au plus 0,08 : les régions s'ordonnent entre elles à l'intérieur
/// de leur cadre sans jamais atteindre le niveau suivant (pas de 0,1), qui
/// reste réservé aux cadres enfants (TSK-587).
fn draw_z(strata: crate::widget::FrameStrata, level: i32, draw_layer: i32) -> f32 {
    (strata as i32 as f32) * 10.0 + (level as f32) * 0.1 + (draw_layer.clamp(0, 4) as f32) * 0.02 + 1.0
}

/// TSK-1016 : Z d'un noeud, departage compris. A strate, niveau et calque egaux, l'ordre de
/// declaration dans le cadre parent decide (le dernier declare est dessus, comme dans WoW).
/// Sans ce departage, l'ordre dependait du tri de Bevy, que la 0.20 a change : le halo de
/// l'onglet coche du grimoire passait de sous l'icone (0.19) a dessus (0.20). Pas de 0,0005,
/// borne a 30 freres (0,015), sous l'ecart de 0,02 entre deux calques.
fn z_du_noeud(arena: &crate::widget::WidgetArena, idx: usize) -> f32 {
    let node = &arena.nodes[idx];
    let rang = node
        .parent
        .and_then(|p| arena.nodes.get(p))
        .and_then(|p| p.children.iter().position(|&c| c == idx))
        .unwrap_or(0)
        .min(30);
    draw_z(node.strata, node.level, node.draw_layer) + rang as f32 * 0.0005
}

/// Calcule la taille et la translation (centre, en espace monde) de la portion remplie
/// d'un `WidgetKind::StatusBar`, qui se remplit horizontalement de gauche à droite
/// (orientation par défaut Blizzard) en gardant son bord gauche fixe à mesure que
/// `value` diminue. `full_translation`/`full_size` sont ceux du rectangle complet
/// de la barre (déjà résolus par `solve_layout`/`to_world`).
fn statusbar_fill_rect(full_translation: Vec3, full_size: Vec2, value: f32) -> (Vec3, Vec2) {
    let value = value.clamp(0.0, 1.0);
    let filled_w = full_size.x * value;
    let center_x = full_translation.x - (full_size.x - filled_w) * 0.5;
    (
        Vec3::new(center_x, full_translation.y, full_translation.z),
        Vec2::new(filled_w.max(0.0), full_size.y),
    )
}

/// Le motif de noms a tracer au spawn, lu une fois dans l'environnement.
fn motif_de_trace() -> Option<&'static str> {
    static MOTIF: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    MOTIF.get_or_init(|| quest3d_plateforme::env::var("QUEST3D_TRACE_GUI_WIDGET").ok()).as_deref()
}

/// Les fichiers deja signales, pour ne pas repeter l'avertissement a chaque
/// frame qui redessine le meme widget.
fn textures_deja_signalees() -> std::sync::MutexGuard<'static, std::collections::HashSet<String>> {
    static SIGNALEES: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    SIGNALEES.get_or_init(Default::default).lock().expect("verrou des textures signalees")
}

/// TSK-1182 : TGA (sans signature) ou PNG, en RGBA 8 bits.
fn decoder_tga_ou_png(bytes: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    let extension = if bytes.starts_with(b"\x89PNG") { "png" } else { "tga" };
    let image = Image::from_buffer(
        bytes,
        bevy::image::ImageType::Extension(extension),
        bevy::image::CompressedImageFormats::NONE,
        true,
        bevy::image::ImageSampler::Default,
        bevy::asset::RenderAssetUsages::default(),
    )
    .ok()?
    .convert(bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb)?;
    let taille = image.size();
    Some((image.data?, taille.x, taille.y))
}

pub(crate) fn load_texture(
    file: &str,
    source: &GuiFileSource,
    images: &mut Assets<Image>,
    cache: &mut GuiTextureCache,
) -> Option<Handle<Image>> {
    charger_la_texture(file, source, images, cache, false)
}

/// TSK-1358 : `load_texture`, l'image decoupee en disque si `ronde` (`SetPortraitToTexture`) : une copie a part en
/// cache (`<fichier>#rond`), coins transparents, bord adouci d'un pixel.
pub(crate) fn charger_la_texture(
    file: &str,
    source: &GuiFileSource,
    images: &mut Assets<Image>,
    cache: &mut GuiTextureCache,
    ronde: bool,
) -> Option<Handle<Image>> {
    let cle = if ronde { format!("{file}#rond") } else { file.to_string() };
    if let Some(handle) = cache.0.get(&cle) {
        return Some(handle.clone());
    }
    // Une texture introuvable ou illisible ne laissait aucune trace : le cadre
    // s'affichait vide et rien ne distinguait « fichier absent du client » de
    // « geometrie fausse ». Un avertissement par fichier, pas par image.
    let Some(bytes) = (source.0)(file) else {
        if textures_deja_signalees().insert(file.to_string()) {
            warn!("texture d'interface introuvable dans le client : {file}");
        }
        return None;
    };
    let (rgba, width, height) = match quest3d_formats::blp::decode_blp(&bytes) {
        Ok(image) => image,
        // TSK-1182 : les addons tiers livrent du TGA ou du PNG (Spoken : bande et filet des sous-titres).
        Err(_) if !bytes.starts_with(b"BLP") => match decoder_tga_ou_png(&bytes) {
            Some(image) => image,
            None => {
                if textures_deja_signalees().insert(file.to_string()) {
                    warn!("texture d'interface illisible ({file}) : ni BLP, ni TGA, ni PNG");
                }
                return None;
            }
        },
        Err(e) => {
            if textures_deja_signalees().insert(file.to_string()) {
                warn!("texture d'interface illisible ({file}) : {e}");
            }
            return None;
        }
    };
    let mut rgba = rgba;
    if ronde {
        decouper_en_disque(&mut rgba, width, height);
    }
    let image = Image::new(
        bevy::render::render_resource::Extent3d { width, height, depth_or_array_layers: 1 },
        bevy::render::render_resource::TextureDimension::D2,
        rgba,
        bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
        bevy::asset::RenderAssetUsages::default(),
    );
    let handle = images.add(image);
    cache.0.insert(cle, handle.clone());
    Some(handle)
}

/// TSK-1358 : rend transparent ce qui sort du disque inscrit dans l'image (pixels RGBA), avec un pixel de transition.
fn decouper_en_disque(rgba: &mut [u8], largeur: u32, hauteur: u32) {
    let (l, h) = (largeur as f32, hauteur as f32);
    let (cx, cy, r) = (l / 2.0, h / 2.0, l.min(h) / 2.0);
    for y in 0..hauteur {
        for x in 0..largeur {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let couverture = (r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
            if couverture < 1.0 {
                let i = ((y * largeur + x) * 4 + 3) as usize;
                if let Some(a) = rgba.get_mut(i) {
                    *a = (f32::from(*a) * couverture).round() as u8;
                }
            }
        }
    }
}

/// TSK-630 -- dessine le fond bordé d'un cadre : le fond rentré de ses marges,
/// puis la bordure découpée dans sa bande de huit tuiles.
///
/// La bande n'est pas une image de bordure mais huit carrés côte à côte, dont
/// les deux bords horizontaux sont rangés sur le flanc (cf. `morceaux_de_bordure`).
/// Chaque tuile part donc avec sa découpe dans l'atlas, et les horizontales avec
/// un quart de tour et un retournement : composées, les deux échangent les axes
/// de la texture, ce qu'une rotation seule ne fait pas.
#[allow(clippy::too_many_arguments)]
fn dessiner_le_fond(
    commands: &mut Commands,
    backdrop: &Backdrop,
    translation: Vec3,
    size: Vec2,
    idx: usize,
    source: &Option<Res<GuiFileSource>>,
    images: &mut Assets<Image>,
    cache: &mut GuiTextureCache,
) {
    let Some(source) = source.as_ref() else { return };

    if let Some(fichier) = &backdrop.bg_file {
        if let Some(handle) = load_texture(fichier, source, images, cache) {
            if let Some(((cx, cy), (l, h))) = rectangle_du_fond((size.x, size.y), backdrop.insets) {
                let mut sprite = Sprite::from_image(handle.clone());
                sprite.custom_size = Some(Vec2::new(l, h));
                // Carrelé, le fond se répète à sa taille d'origine ; étiré, un
                // mur de pierre devient une traînée.
                if backdrop.tile && backdrop.tile_size > 0.0 {
                    if let Some(image) = images.get(&handle) {
                        let cote = image.width().max(1) as f32;
                        sprite.image_mode = SpriteImageMode::Tiled {
                            tile_x: true,
                            tile_y: true,
                            stretch_value: backdrop.tile_size / cote,
                        };
                    }
                }
                if let Some((r, g, b, a)) = backdrop.color {
                    sprite.color = Color::srgba(r, g, b, a);
                }
                commands.spawn((
                    sprite,
                    Transform::from_translation(Vec3::new(
                        translation.x + cx,
                        translation.y + cy,
                        translation.z,
                    )),
                    GuiWidgetEntity(idx),
                ));
            }
        }
    }

    let Some(fichier) = &backdrop.edge_file else { return };
    let Some(handle) = load_texture(fichier, source, images, cache) else { return };
    let Some((largeur_atlas, hauteur_atlas)) = images
        .get(&handle)
        .map(|image| (image.width() as f32, image.height() as f32))
    else {
        return;
    };
    let huitieme = largeur_atlas / 8.0;

    for morceau in morceaux_de_bordure((size.x, size.y), backdrop.edge_size) {
        let mut sprite = Sprite::from_image(handle.clone());
        sprite.rect = Some(bevy::math::Rect::new(
            morceau.tuile as f32 * huitieme,
            0.0,
            (morceau.tuile + 1) as f32 * huitieme,
            hauteur_atlas,
        ));
        let (l, h) = morceau.taille;
        let mut transform = Transform::from_translation(Vec3::new(
            translation.x + morceau.centre.0,
            translation.y + morceau.centre.1,
            // La bordure passe par-dessus le fond qu'elle borde.
            translation.z + 0.005,
        ));
        if morceau.quart_de_tour {
            // Le quart de tour échange les deux axes de la tuile, donc aussi
            // les deux côtés du rectangle : la hauteur à l'écran devient la
            // largeur du sprite.
            sprite.custom_size = Some(Vec2::new(h, l));
            sprite.flip_x = true;
            transform.rotation = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        } else {
            sprite.custom_size = Some(Vec2::new(l, h));
        }
        if let Some((r, g, b, a)) = backdrop.border_color {
            sprite.color = Color::srgba(r, g, b, a);
        }
        commands.spawn((sprite, transform, GuiWidgetEntity(idx)));
    }
}

/// (Re)spawn les entités de rendu quand `GuiState` a été rechargé (`dirty`).
/// Calque `HIGHLIGHT` d'un FrameXML (`DrawLayer` 4).
const CALQUE_HIGHLIGHT: i32 = 4;

/// TSK-701 -- comme le client, une region de la couche `HIGHLIGHT` ne se
/// dessine que pendant le survol du cadre qui la porte (ou d'un de ses
/// enfants). Dessinee en permanence, elle faisait le halo blanc des onglets
/// du chat.
pub fn couche_affichee(arena: &crate::widget::WidgetArena, idx: usize, survole: Option<usize>) -> bool {
    let node = &arena.nodes[idx];
    if node.draw_layer != CALQUE_HIGHLIGHT || !matches!(node.kind, Some(WidgetKind::Texture) | Some(WidgetKind::FontString)) {
        return true;
    }
    let (Some(proprietaire), Some(mut courant)) = (node.parent, survole) else { return false };
    loop {
        if courant == proprietaire {
            return true;
        }
        match arena.nodes.get(courant).and_then(|n| n.parent) {
            Some(p) => courant = p,
            None => return false,
        }
    }
}

/// TSK-575 -- tout ce dont depend le dessin d'un noeud : ses proprietes, son
/// rectangle, sa decoupe, l'ecran, la cible d'un widget `Model` et la presence
/// de textures enfants (fond d'une `EditBox`). Deux passages de meme empreinte
/// dessinent la meme chose.
/// TSK-1124 : chemin d'asset a charger pour une police `fonts/<nom>` : celle du depot, ou, quand le client
/// a calcule ses polices au lancement (zero extraction, `QUEST3D_POLICES_DIR`), le fichier du cache par la
/// source `file://` (TSK-304).
pub fn chemin_de_police(chemin: &str) -> String {
    chemin_de_police_dans(quest3d_plateforme::env::var_os("QUEST3D_POLICES_DIR").as_deref(), chemin)
}

fn chemin_de_police_dans(polices: Option<&std::ffi::OsStr>, chemin: &str) -> String {
    match polices {
        Some(d) => format!("file://{}", std::path::Path::new(d).join(chemin.trim_start_matches("fonts/")).display()),
        None => chemin.to_string(),
    }
}

/// TSK-706 (C) : fichier `assets/fonts/` d'une police du client. Les cinq
/// polices de `Fonts\\` sont extraites en minuscules ; une police inconnue
/// retombe sur Friz Quadrata (police par defaut du client).
fn police_embarquee(fichier: Option<&str>) -> &'static str {
    let nom = fichier
        .map(|f| f.rsplit(['\\', '/']).next().unwrap_or(f).to_ascii_lowercase())
        .unwrap_or_default();
    match nom.as_str() {
        "arialn.ttf" => "fonts/arialn.ttf",
        "friends.ttf" => "fonts/friends.ttf",
        "morpheus.ttf" => "fonts/morpheus.ttf",
        "skurri.ttf" => "fonts/skurri.ttf",
        _ => "fonts/frizqt__.ttf",
    }
}

fn empreinte_de_rendu(state: &GuiState, idx: usize, model_targets: Option<&GuiModelTargets>) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let rect = state.rects.get(&idx)?;
    // Les scripts ne se dessinent pas, et leur table n'a pas d'ordre stable
    // d'une arene reexportee a l'autre : ils fausseraient la comparaison.
    let mut node = state.arena.nodes.get(idx)?.clone();
    node.scripts.clear();
    // Les indices de parente changent a chaque reexport ; le rectangle
    // resolu, lui, dit deja ou le noeud se dessine.
    node.parent = None;
    node.children.clear();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    format!(
        "{node:?}|{rect:?}|{:?}|{:?}|{:?}|{}",
        state.decoupes.get(&idx),
        state.screen,
        model_targets.and_then(|t| t.0.get(&node.name)).map(|h| h.id()),
        a_des_textures(&state.arena, idx),
    )
    .hash(&mut h);
    Some(h.finish())
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn spawn_gui_entities_system(
    mut commands: Commands,
    mut state: ResMut<GuiState>,
    mut images: ResMut<Assets<Image>>,
    mut cache: ResMut<GuiTextureCache>,
    asset_server: Option<Res<AssetServer>>,
    source: Option<Res<GuiFileSource>>,
    model_targets: Option<Res<GuiModelTargets>>,
    input: Option<Res<crate::GuiInputState>>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut materiaux_additifs: Option<ResMut<Assets<crate::additif::MateriauAdditif>>>,
    mut existing: Query<(Entity, &mut GuiWidgetEntity)>,
    mut empreintes: Local<HashMap<String, (u64, usize)>>,
) {
    // TSK-1061 : redessin complet si `dirty`, sinon seulement les sous-arbres marques sales.
    let partiel: Option<std::collections::BTreeSet<usize>> = if state.dirty {
        state.sales.clear();
        state.revision_complete += 1;
        None
    } else if state.sales.is_empty() {
        return;
    } else {
        let racines = std::mem::take(&mut state.sales);
        let mut ensemble = std::collections::BTreeSet::new();
        let mut pile = racines;
        while let Some(i) = pile.pop() {
            if i < state.arena.nodes.len() && ensemble.insert(i) {
                pile.extend(state.arena.nodes[i].children.iter().copied());
            }
        }
        Some(ensemble)
    };
    state.dirty = false;

    debug!(
        target: "gui",
        "spawn_gui_entities_system: spawning {} visible widgets (arena total: {})",
        state.arena.nodes.iter().filter(|n| n.visible).count(),
        state.arena.nodes.len()
    );

    // TSK-575 : seuls les noeuds dont le rendu change sont detruits puis
    // recrees. Detruire toute l'interface pour une ligne de chat ou une
    // pastille deplacee coutait ~640 entites a chaque fois (cinq fois par
    // commande tapee dans le chat). Un reexport de famille remet ses noeuds
    // sous d'autres indices : la reprise se fait par nom, et les entites
    // reprises suivent le nouvel indice.
    let mut par_noeud: HashMap<usize, Vec<Entity>> = HashMap::new();
    for (entity, widget) in &existing {
        par_noeud.entry(widget.0).or_default().push(entity);
    }
    // En redessin partiel, les empreintes des autres noeuds restent en place.
    let mut anciennes = if partiel.is_none() { std::mem::take(&mut *empreintes) } else { HashMap::new() };
    let mut gardees = std::collections::HashSet::new();
    let mut a_dessiner = std::collections::HashSet::new();
    let survole = input.as_ref().and_then(|i| i.hovered);
    let indices: Vec<usize> = match &partiel {
        None => (0..state.arena.nodes.len()).collect(),
        Some(e) => e.iter().copied().collect(),
    };
    for idx in indices {
        if !state.arena.is_visible(idx) || !couche_affichee(&state.arena, idx, survole) {
            if partiel.is_some() {
                let nom = &state.arena.nodes[idx].name;
                if empreintes.get(nom).is_some_and(|(_, i)| *i == idx) {
                    empreintes.remove(nom);
                }
            }
            continue;
        }
        let Some(empreinte) = empreinte_de_rendu(&state, idx, model_targets.as_deref()) else { continue };
        let nom = &state.arena.nodes[idx].name;
        let reprise = if nom.is_empty() {
            None
        } else if partiel.is_some() {
            empreintes.get(nom).filter(|(e, i)| *e == empreinte && *i == idx).map(|(_, ancien)| *ancien)
        } else {
            anciennes.remove(nom).filter(|(e, _)| *e == empreinte).map(|(_, ancien)| ancien)
        };
        match reprise {
            Some(ancien) => {
                for entity in par_noeud.get(&ancien).into_iter().flatten() {
                    gardees.insert(*entity);
                    if ancien != idx {
                        if let Ok((_, mut widget)) = existing.get_mut(*entity) {
                            widget.0 = idx;
                        }
                    }
                }
            }
            None => {
                a_dessiner.insert(idx);
            }
        }
        if !nom.is_empty() {
            empreintes.insert(nom.clone(), (empreinte, idx));
        }
    }
    for (noeud, entites) in &par_noeud {
        if partiel.as_ref().is_some_and(|e| !e.contains(noeud)) {
            continue;
        }
        for entity in entites {
        if !gardees.contains(entity) {
            if let Ok(mut cmd) = commands.get_entity(*entity) {
                cmd.try_despawn();
            }
        }
        }
    }
    debug!(target: "gui", "spawn_gui_entities_system: {} noeuds redessines", a_dessiner.len());

    let mut ordre: Vec<usize> = a_dessiner.iter().copied().collect();
    ordre.sort_unstable();
    for idx in ordre {
        let node = &state.arena.nodes[idx];
        let Some(rect) = state.rects.get(&idx).copied() else { continue };
        let (translation, size) = to_world(rect, state.screen);

        let z = z_du_noeud(&state.arena, idx);

        // Une sonde d'arene dit ou un widget *devrait* etre ; seul le spawn dit
        // avec quoi il est reellement dessine. `QUEST3D_TRACE_GUI_WIDGET=<motif>`
        // rapproche les deux sans noyer le journal.
        if let Some(motif) = motif_de_trace() {
            if node.name.contains(motif) {
                info!(
                    "trace gui : '{}' idx={idx} genre={:?} rect={rect:?} z={z} calque={} niveau={} strate={:?}",
                    node.name, node.kind, node.draw_layer, node.level, node.strata
                );
            }
        }

        trace!(
            target: "gui",
            "spawn_gui: idx={} name='{}' kind={:?} size={:?} pos={:?} color={:?}",
            idx, node.name, node.kind, size, translation, node.color
        );

        // TSK-630 : le fond borde vient avant tout le reste du cadre, et un
        // demi-cran sous lui : il doit passer sous ses propres regions, sans
        // remonter au-dessus du cadre precedent.
        if let Some(backdrop) = &node.backdrop {
            dessiner_le_fond(
                &mut commands,
                backdrop,
                translation.with_z(z - 0.01),
                size,
                idx,
                &source,
                &mut images,
                &mut cache,
            );
        }

        match node.kind {
            Some(WidgetKind::Frame) => {
                if let Some((r, g, b, a)) = node.color {
                    let sprite = Sprite {
                        color: Color::srgba(r, g, b, a),
                        custom_size: Some(size),
                        ..default()
                    };
                    commands.spawn((
                        sprite,
                        Transform::from_translation(translation.with_z(z)),
                        GuiWidgetEntity(idx),
                    ));
                }
            }
            Some(WidgetKind::Button) | Some(WidgetKind::CheckButton) => {
                let handle = match (&node.texture_file, &source) {
                    (Some(file), Some(source)) => load_texture(file, source, &mut images, &mut cache),
                    _ => None,
                };
                if let Some(handle) = handle {
                    let mut sprite = Sprite::from_image(handle.clone());
                    sprite.custom_size = Some(size);
                    if let Some((left, right, top, bottom)) = node.tex_coords {
                        if let Some(image) = images.get(&handle) {
                            let (w, h) = (image.width() as f32, image.height() as f32);
                            let min_x = left.min(right);
                            let max_x = left.max(right);
                            let min_y = top.min(bottom);
                            let max_y = top.max(bottom);
                            sprite.rect = Some(bevy::math::Rect::new(min_x * w, min_y * h, max_x * w, max_y * h));
                            if left > right {
                                sprite.flip_x = true;
                            }
                            if top > bottom {
                                sprite.flip_y = true;
                            }
                        }
                    }
                    if let Some(border_px) = node.slice_border {
                        sprite.image_mode = SpriteImageMode::Sliced(TextureSlicer {
                            border: BorderRect::all(border_px),
                            center_scale_mode: SliceScaleMode::Stretch,
                            sides_scale_mode: SliceScaleMode::Stretch,
                            max_corner_scale: 1.0,
                        });
                    }
                    if let Some((r, g, b, a)) = node.color {
                        sprite.color = Color::srgba(r, g, b, a);
                    }
                    commands.spawn((
                        sprite,
                        Transform::from_translation(translation.with_z(z)),
                        GuiWidgetEntity(idx),
                    ));
                } else if let Some((r, g, b, a)) = node.color {
                    let sprite = Sprite {
                        color: Color::srgba(r, g, b, a),
                        custom_size: Some(size),
                        ..default()
                    };
                    commands.spawn((
                        sprite,
                        Transform::from_translation(translation.with_z(z)),
                        GuiWidgetEntity(idx),
                    ));
                }
            }
            Some(WidgetKind::Texture) => {
                let handle = match (&node.texture_file, &source) {
                    (Some(file), Some(source)) => charger_la_texture(file, source, &mut images, &mut cache, node.portrait_rond),
                    _ => None,
                };
                // Lueurs et surbrillances : fusion additive (voir `additif`).
                if let (Some(handle), true, Some(meshes), Some(materiaux)) =
                    (handle.clone(), crate::additif::est_additif(node.blend_mode.as_deref()), meshes.as_mut(), materiaux_additifs.as_mut())
                {
                    let couleur = node.color.map(|(r, g, b, a)| Color::srgba(r, g, b, a)).unwrap_or(Color::WHITE);
                    commands.spawn((
                        bevy::mesh::Mesh2d(meshes.add(Rectangle::new(size.x, size.y))),
                        bevy::sprite_render::MeshMaterial2d(materiaux.add(crate::additif::MateriauAdditif {
                            couleur: couleur.to_linear(),
                            uv: crate::additif::portion_uv(node.tex_coords),
                            texture: handle,
                        })),
                        Transform::from_translation(translation.with_z(z)),
                        GuiWidgetEntity(idx),
                    ));
                } else if let Some(handle) = handle {
                    let mut sprite = Sprite::from_image(handle.clone());
                    // TSK-1291 : decoupe transposee, dessinee tournee d'un quart de tour horaire (taille echangee).
                    sprite.custom_size = Some(if node.tex_rot90 { Vec2::new(size.y, size.x) } else { size });
                    if let Some((left, right, top, bottom)) = node.tex_coords {
                        if let Some(image) = images.get(&handle) {
                            let (w, h) = (image.width() as f32, image.height() as f32);
                            // shortcut: pas de repetition (`tile`) ; une decoupe au-dela de [0, 1] (bords et fond d'un
                            // backdrop 4.4) est etiree sur la texture, au lieu de lire hors de l'image.
                            let (left, right, top, bottom) = (left.clamp(0.0, 1.0), right.clamp(0.0, 1.0), top.clamp(0.0, 1.0), bottom.clamp(0.0, 1.0));
                            let min_x = left.min(right);
                            let max_x = left.max(right);
                            let min_y = top.min(bottom);
                            let max_y = top.max(bottom);
                            sprite.rect = Some(bevy::math::Rect::new(min_x * w, min_y * h, max_x * w, max_y * h));
                            if left > right {
                                sprite.flip_x = true;
                            }
                            if top > bottom {
                                sprite.flip_y = true;
                            }
                        }
                    }
                    if let Some(border_px) = node.slice_border {
                        sprite.image_mode = SpriteImageMode::Sliced(TextureSlicer {
                            border: BorderRect::all(border_px),
                            center_scale_mode: SliceScaleMode::Stretch,
                            sides_scale_mode: SliceScaleMode::Stretch,
                            max_corner_scale: 1.0,
                        });
                    }
                    if let Some((r, g, b, a)) = node.color {
                        sprite.color = Color::srgba(r, g, b, a);
                    }
                    commands.spawn((
                        sprite,
                        Transform::from_translation(translation.with_z(z)).with_rotation(if node.tex_rot90 {
                            Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2)
                        } else {
                            Quat::IDENTITY
                        }),
                        GuiWidgetEntity(idx),
                    ));
                } else if let Some(fichier) = &node.texture_file {
                    // Le fichier a été demandé mais n'a pas pu être chargé.
                    // `node.color` est la teinte de la texture (`SetVertexColor`),
                    // pas un fond : la peindre seule remplit le rectangle d'un
                    // aplat, blanc le plus souvent puisque c'est la teinte neutre.
                    // C'est ce qui déguisait les six emplacements d'équipement mal
                    // nommés de TSK-542 en carrés blancs, au lieu de les laisser
                    // visiblement vides et de le dire.
                    warn!(
                        target: "gui",
                        "texture absente pour '{}' : {fichier}", node.name
                    );
                } else if let Some((r, g, b, a)) = node.color {
                    let sprite = Sprite {
                        color: Color::srgba(r, g, b, a),
                        custom_size: Some(size),
                        ..default()
                    };
                    commands.spawn((
                        sprite,
                        Transform::from_translation(translation.with_z(z)),
                        GuiWidgetEntity(idx),
                    ));
                }
            }
            Some(WidgetKind::FontString) => {
                if let Some(text) = &node.text {
                    // TSK-1356 : texte d'une seule ligne de haut qui deborde : tronque avec « ... ».
                    let tronque = ligne_tronquee(node, size.x);
                    let text: &String = tronque.as_ref().unwrap_or(text);
                    let text_color = if let Some((r, g, b, a)) = node.color {
                        Color::srgba(r, g, b, a)
                    } else {
                        Color::srgb(0.95, 0.90, 0.75)
                    };
                    let font_size = node.resolved_font_size();
                    let mut text_font = TextFont::from_font_size(font_size);
                    if let Some(ref server) = asset_server {
                        text_font.font = server.load(chemin_de_police(police_embarquee(node.font_file.as_deref()))).into();
                    }
                    let justify_h = cote_effectif(
                        node.justify_h.as_deref().unwrap_or("CENTER"),
                        size.x > 1.0,
                        prise_sur_l_axe(&node.anchors, true),
                        ["LEFT", "CENTER", "RIGHT"],
                    );
                    let justify_v = cote_effectif(
                        node.justify_v.as_deref().unwrap_or("MIDDLE"),
                        size.y > 1.0,
                        prise_sur_l_axe(&node.anchors, false),
                        ["BOTTOM", "MIDDLE", "TOP"],
                    );
                    let (justify, anchor, x_off, y_off) = match (justify_h, justify_v) {
                        ("LEFT", "TOP") => (
                            bevy::text::Justify::Left,
                            bevy::sprite::Anchor::TOP_LEFT,
                            if size.x > 1.0 { -size.x * 0.5 } else { 0.0 },
                            if size.y > 1.0 { size.y * 0.5 } else { 0.0 },
                        ),
                        ("LEFT", "BOTTOM") => (
                            bevy::text::Justify::Left,
                            bevy::sprite::Anchor::BOTTOM_LEFT,
                            if size.x > 1.0 { -size.x * 0.5 } else { 0.0 },
                            if size.y > 1.0 { -size.y * 0.5 } else { 0.0 },
                        ),
                        ("LEFT", _) => (
                            bevy::text::Justify::Left,
                            bevy::sprite::Anchor::CENTER_LEFT,
                            if size.x > 1.0 { -size.x * 0.5 } else { 0.0 },
                            0.0,
                        ),
                        ("RIGHT", "TOP") => (
                            bevy::text::Justify::Right,
                            bevy::sprite::Anchor::TOP_RIGHT,
                            if size.x > 1.0 { size.x * 0.5 } else { 0.0 },
                            if size.y > 1.0 { size.y * 0.5 } else { 0.0 },
                        ),
                        ("RIGHT", "BOTTOM") => (
                            bevy::text::Justify::Right,
                            bevy::sprite::Anchor::BOTTOM_RIGHT,
                            if size.x > 1.0 { size.x * 0.5 } else { 0.0 },
                            if size.y > 1.0 { -size.y * 0.5 } else { 0.0 },
                        ),
                        ("RIGHT", _) => (
                            bevy::text::Justify::Right,
                            bevy::sprite::Anchor::CENTER_RIGHT,
                            if size.x > 1.0 { size.x * 0.5 } else { 0.0 },
                            0.0,
                        ),
                        (_, "TOP") => (
                            bevy::text::Justify::Center,
                            bevy::sprite::Anchor::TOP_CENTER,
                            0.0,
                            if size.y > 1.0 { size.y * 0.5 } else { 0.0 },
                        ),
                        (_, "BOTTOM") => (
                            bevy::text::Justify::Center,
                            bevy::sprite::Anchor::BOTTOM_CENTER,
                            0.0,
                            if size.y > 1.0 { -size.y * 0.5 } else { 0.0 },
                        ),
                        _ => (
                            bevy::text::Justify::Center,
                            bevy::sprite::Anchor::CENTER,
                            0.0,
                            0.0,
                        ),
                    };

                    let bounds = if tronque.is_none() && enroule_a(node, size.x) {
                        bevy::text::TextBounds::new_horizontal(size.x)
                    } else {
                        bevy::text::TextBounds::UNBOUNDED
                    };

                    // TSK-929 : une icone `|T...|t` en tete d'un texte aligne a gauche (chat,
                    // infobulles) est dessinee a gauche du texte, qui se decale d'autant.
                    let mut decalage_icone = 0.0;
                    if justify_h == "LEFT" {
                        if let Some((fichier, w, h)) = icone_en_tete(text) {
                            if let Some(src) = source.as_ref() {
                                if let Some(handle) = load_texture(&fichier, src, &mut images, &mut cache) {
                                    let mut sprite = Sprite::from_image(handle);
                                    sprite.custom_size = Some(Vec2::new(w, h));
                                    let gauche = translation.x + x_off;
                                    commands.spawn((
                                        sprite,
                                        Transform::from_translation(Vec3::new(gauche + w * 0.5, translation.y + y_off, z + 0.1)),
                                        GuiWidgetEntity(idx),
                                    ));
                                    decalage_icone = w + 2.0;
                                }
                            }
                        }
                    }
                    let x_off = x_off + decalage_icone;

                    // TSK-929 : `|cAARRGGBB...|r` devient une suite de `TextSpan`
                    // colores (noms de classe dans le chat, qualite des objets) ;
                    // le premier segment porte le `Text2d`, les suivants sont ses
                    // enfants. `|T...|t` reste retire (pas d'icone incrustee).
                    let mut segments = segments_colores(text);
                    let couleur = |c: Option<[f32; 4]>| match c {
                        Some([r, g, b, a]) => Color::srgba(r, g, b, a),
                        None => text_color,
                    };
                    let (premier, premiere_couleur) = if segments.is_empty() {
                        (String::new(), None)
                    } else {
                        segments.remove(0)
                    };
                    let police = text_font.clone();
                    commands
                        .spawn((
                            Text2d::new(premier),
                            TextColor(couleur(premiere_couleur)),
                            text_font,
                            TextLayout::new(justify, bevy::text::LineBreak::WordBoundary),
                            bounds,
                            anchor,
                            Transform::from_translation(translation.with_x(translation.x + x_off).with_y(translation.y + y_off).with_z(z + 0.1)),
                            GuiWidgetEntity(idx),
                        ))
                        .with_children(|parent| {
                            for (texte, c) in segments {
                                parent.spawn((TextSpan::new(texte), TextColor(couleur(c)), police.clone()));
                            }
                        });

                }
            }
            Some(WidgetKind::EditBox) => {
                // TSK-675 : `node.color` est la couleur du texte
                // (`SetTextColor`), pas celle d'un fond. La prendre pour fond
                // dessinait la saisie du chat en rectangle blanc plein. Une
                // `EditBox` du FrameXML n'a pas de fond propre : ce sont ses
                // textures qui le dessinent. Le fond sombre ne reste que pour
                // les champs sans texture (ecran de connexion natif).
                let text_color = node
                    .color
                    .map(|(r, g, b, a)| Color::srgba(r, g, b, a))
                    .unwrap_or(Color::WHITE);
                if !a_des_textures(&state.arena, idx) {
                    let sprite = Sprite {
                        color: Color::srgba(0.02, 0.02, 0.04, 0.95),
                        custom_size: Some(size),
                        ..default()
                    };
                    commands.spawn((
                        sprite,
                        Transform::from_translation(translation.with_z(z)),
                        GuiWidgetEntity(idx),
                    ));
                }

                let display = match &node.text {
                    Some(text) if node.is_password => "*".repeat(text.chars().count()),
                    Some(text) => text.clone(),
                    None => String::new(),
                };
                let mut text_font = TextFont::from_font_size(13.0);
                if let Some(ref server) = asset_server {
                    text_font.font = server.load(chemin_de_police("fonts/frizqt__.ttf")).into();
                }
                commands.spawn((
                    Text2d::new(display),
                    TextColor(text_color),
                    text_font,
                    Transform::from_translation(translation.with_z(z + 0.2)),
                    GuiWidgetEntity(idx),
                ));
            }
            Some(WidgetKind::StatusBar) => {
                let value = node.value.unwrap_or(1.0);
                if value > 0.0 {
                    let (fill_translation, fill_size) = statusbar_fill_rect(translation, size, value);
                    let handle = match (&node.texture_file, &source) {
                        (Some(file), Some(source)) => load_texture(file, source, &mut images, &mut cache),
                        _ => None,
                    };
                    if let Some(handle) = handle {
                        let mut sprite = Sprite::from_image(handle.clone());
                        sprite.custom_size = Some(fill_size);
                        if let Some((left, right, top, bottom)) = node.tex_coords {
                            if let Some(image) = images.get(&handle) {
                                let (w, h) = (image.width() as f32, image.height() as f32);
                                let right = left + (right - left) * value;
                                let min_x = left.min(right);
                                let max_x = left.max(right);
                                let min_y = top.min(bottom);
                                let max_y = top.max(bottom);
                                sprite.rect = Some(bevy::math::Rect::new(min_x * w, min_y * h, max_x * w, max_y * h));
                                if left > right {
                                    sprite.flip_x = true;
                                }
                                if top > bottom {
                                    sprite.flip_y = true;
                                }
                            }
                        }
                        if let Some((r, g, b, a)) = node.color {
                            sprite.color = Color::srgba(r, g, b, a);
                        }
                        commands.spawn((
                            sprite,
                            Transform::from_translation(fill_translation.with_z(z)),
                            GuiWidgetEntity(idx),
                        ));
                    } else if let Some((r, g, b, a)) = node.color {
                        let sprite = Sprite {
                            color: Color::srgba(r, g, b, a),
                            custom_size: Some(fill_size),
                            ..default()
                        };
                        commands.spawn((
                            sprite,
                            Transform::from_translation(fill_translation.with_z(z)),
                            GuiWidgetEntity(idx),
                        ));
                    }
                }
            }
            Some(WidgetKind::Model) | Some(WidgetKind::PlayerModel) | Some(WidgetKind::DressUpModel) | Some(WidgetKind::Minimap) => {
                let handle = model_targets.as_ref().and_then(|t| t.0.get(&node.name).cloned());
                debug!(
                    target: "gui",
                    "[model] widget '{}' texture={} z={z} translation={translation:?} taille={size:?}",
                    node.name,
                    handle.is_some()
                );
                if let Some(handle) = handle {
                    let mut sprite = Sprite::from_image(handle);
                    sprite.custom_size = Some(size);
                    commands.spawn((
                        sprite,
                        Transform::from_translation(translation.with_z(z)),
                        GuiWidgetEntity(idx),
                    ));
                } else if let Some((r, g, b, a)) = node.color {
                    let sprite = Sprite {
                        color: Color::srgba(r, g, b, a),
                        custom_size: Some(size),
                        ..default()
                    };
                    commands.spawn((
                        sprite,
                        Transform::from_translation(translation.with_z(z)),
                        GuiWidgetEntity(idx),
                    ));
                }
            }
            Some(WidgetKind::Cooldown) => {
                let overlay_color = if let Some((r, g, b, a)) = node.color {
                    Color::srgba(r, g, b, a)
                } else {
                    Color::srgba(0.0, 0.0, 0.0, 0.65)
                };
                let sprite = Sprite {
                    color: overlay_color,
                    custom_size: Some(size),
                    ..default()
                };
                commands.spawn((
                    sprite,
                    Transform::from_translation(translation.with_z(z + 0.15)),
                    GuiWidgetEntity(idx),
                ));
            }
            _ => {}
        }
    }
}

/// Le widget porte-t-il des textures a lui ? (TSK-675, voir le rendu des
/// `EditBox`.)
/// TSK-544 : recadre a la fenetre de leur `ScrollFrame` les entites qui
/// viennent d'etre creees. La camera 2D n'a pas de ciseau par sprite : un
/// sprite est donc raccourci et sa region de texture reduite d'autant, ce qui
/// equivaut a une decoupe tant que l'image n'est pas decoupee en 9 ou en
/// tuiles (dans ce cas seule la taille est reduite). Un texte ne se coupe pas
/// en travers : il est masque des que moins de la moitie de sa hauteur est
/// dans la fenetre, garde sinon (une ligne a cheval deborde donc un peu).
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn decouper_les_entites_system(
    state: Res<GuiState>,
    images: Res<Assets<Image>>,
    mut nouvelles: Query<
        (&GuiWidgetEntity, &mut Transform, Option<&mut Sprite>, Has<Text2d>, &mut Visibility),
        Added<GuiWidgetEntity>,
    >,
) {
    if state.decoupes.is_empty() {
        return;
    }
    for (widget, mut transform, sprite, est_texte, mut visibilite) in &mut nouvelles {
        let Some(borne) = state.decoupes.get(&widget.0).copied() else { continue };
        let (centre, taille) = to_world(borne, state.screen);
        let fenetre = Rect { x: centre.x - taille.x * 0.5, y: centre.y - taille.y * 0.5, w: borne.w, h: borne.h };
        if est_texte {
            let Some(r) = state.rects.get(&widget.0) else { continue };
            if crate::layout::intersection(*r, borne).is_none_or(|i| i.h < r.h * 0.5) {
                *visibilite = Visibility::Hidden;
            }
            continue;
        }
        let Some(mut sprite) = sprite else { continue };
        let Some(dim) = sprite.custom_size else { continue };
        let zone = Rect {
            x: transform.translation.x - dim.x * 0.5,
            y: transform.translation.y - dim.y * 0.5,
            w: dim.x,
            h: dim.y,
        };
        let Some(i) = crate::layout::intersection(zone, fenetre) else {
            *visibilite = Visibility::Hidden;
            continue;
        };
        if i.w >= zone.w - 0.01 && i.h >= zone.h - 0.01 {
            continue;
        }
        if matches!(sprite.image_mode, SpriteImageMode::Auto) {
            let source = sprite.rect.or_else(|| {
                images
                    .get(&sprite.image)
                    .map(|im| bevy::math::Rect::new(0.0, 0.0, im.width() as f32, im.height() as f32))
            });
            if let Some(source) = source {
                let (mut g, mut d) = ((i.x - zone.x) / zone.w, (i.x + i.w - zone.x) / zone.w);
                // En haut de l'image : le haut de l'ecran (y monte, v descend).
                let haut = zone.y + zone.h;
                let (mut h, mut b) = ((haut - (i.y + i.h)) / zone.h, (haut - i.y) / zone.h);
                if sprite.flip_x {
                    (g, d) = (1.0 - d, 1.0 - g);
                }
                if sprite.flip_y {
                    (h, b) = (1.0 - b, 1.0 - h);
                }
                let (sw, sh) = (source.width(), source.height());
                sprite.rect = Some(bevy::math::Rect::new(
                    source.min.x + g * sw,
                    source.min.y + h * sh,
                    source.min.x + d * sw,
                    source.min.y + b * sh,
                ));
            }
        }
        sprite.custom_size = Some(Vec2::new(i.w, i.h));
        transform.translation.x = i.x + i.w * 0.5;
        transform.translation.y = i.y + i.h * 0.5;
    }
}

fn a_des_textures(arena: &WidgetArena, idx: usize) -> bool {
    arena
        .nodes
        .iter()
        .any(|n| n.parent == Some(idx) && n.kind == Some(WidgetKind::Texture))
}

/// TSK-1356 : un texte dont le XML fixe la hauteur a une seule ligne (`<Size x="0" y="16"/>`, noms de la liste des
/// donjons) ne passe pas a la ligne dans le client : ce qui depasse sa largeur est remplace par « ... ». Enroule, il
/// debordait sur la ligne suivante de la liste. `None` : texte laisse tel quel (il tient, plusieurs lignes permises,
/// largeur seulement estimee, ou codes de couleur qu'on ne coupe pas). La largeur des caracteres est estimee.
fn ligne_tronquee(node: &WidgetNode, largeur: f32) -> Option<String> {
    let texte = node.text.as_deref()?;
    let hauteur = node.height?;
    let ligne = node.resolved_font_size() * 1.1;
    if hauteur >= 2.0 * ligne || texte.contains('|') || texte.contains('\n') || !enroule_a(node, largeur) {
        return None;
    }
    let par_caractere = node.largeur_par_caractere();
    let n = texte.chars().count();
    if par_caractere <= 0.0 || n as f32 * par_caractere <= largeur {
        return None;
    }
    let garde = ((largeur / par_caractere).floor() as usize).saturating_sub(3);
    let debut: String = texte.chars().take(garde).collect();
    Some(format!("{}...", debut.trim_end()))
}

/// TSK-675 : faut-il enrouler un texte a la largeur de son rectangle ?
///
/// Non quand cette largeur n'est que l'estimation `intrinsic_text_size`
/// (texte sans largeur, ni imposee ni tiree de deux ancres) : dans le client,
/// un tel texte prend la place qu'il lui faut. L'estimation sous-evalue la
/// police reelle, et l'enrouler coupait « Combat Log » en deux lignes.
fn enroule_a(node: &WidgetNode, largeur: f32) -> bool {
    if largeur <= 1.0 || node.sans_retour_a_la_ligne {
        return false;
    }
    if node.width.is_some() {
        return true;
    }
    !node
        .intrinsic_text_size()
        .is_some_and(|(estimee, _)| (estimee - largeur).abs() < 0.5)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-1358 : le disque garde le centre, efface les coins.
    #[test]
    fn tsk1358_le_portrait_est_decoupe_en_disque() {
        let mut rgba = vec![255u8; 8 * 8 * 4];
        decouper_en_disque(&mut rgba, 8, 8);
        let alpha = |x: u32, y: u32| rgba[((y * 8 + x) * 4 + 3) as usize];
        assert_eq!((alpha(0, 0), alpha(7, 7), alpha(4, 4), alpha(4, 1)), (0, 0, 255, 255));
    }

    /// TSK-1356 : un nom de donjon trop long, d'une ligne de haut, est tronque ; deux lignes permises : intact.
    #[test]
    fn tsk1356_un_texte_d_une_ligne_qui_deborde_est_tronque() {
        let mut n = WidgetNode::new("Nom", Some(WidgetKind::FontString));
        n.text = Some("Maraudon - Chutes de Chanteterre".into());
        n.height = Some(16.0);
        n.width = Some(200.0);
        let court = ligne_tronquee(&n, 200.0).expect("tronque");
        assert!(court.ends_with("...") && court.chars().count() < 32, "{court}");
        assert!(court.chars().count() as f32 * n.largeur_par_caractere() <= 200.0 + 3.0 * n.largeur_par_caractere(), "{court}");
        n.height = Some(60.0);
        assert!(ligne_tronquee(&n, 200.0).is_none(), "plusieurs lignes permises");
        n.height = Some(16.0);
        n.text = Some("Gnomeregan".into());
        assert!(ligne_tronquee(&n, 200.0).is_none(), "tient sur la ligne");
        n.text = Some("|cffff0000Maraudon - Chutes de Chanteterre|r".into());
        assert!(ligne_tronquee(&n, 200.0).is_none(), "codes de couleur : intact");
    }

    /// TSK-1016 C02 : deux regions du meme cadre et du meme calque ne partagent plus le meme Z.
    /// Bevy ne garantit pas l'ordre de dessin de sprites a Z egal (et la 0.20 l'a change) : l'ordre
    /// suit maintenant la declaration, comme dans WoW (l'onglet coche du grimoire montre son halo).
    #[test]
    fn tsk1016_regions_du_meme_calque_ordonnees_par_declaration() {
        use crate::widget::{WidgetArena, WidgetKind, WidgetNode};
        let mut arena = WidgetArena::default();
        let cadre = arena.push(WidgetNode::new("Onglet", Some(WidgetKind::Button)));
        let mut enfants = Vec::new();
        for nom in ["OngletNormal", "OngletSurvol", "OngletCoche"] {
            let mut n = WidgetNode::new(nom, Some(WidgetKind::Texture));
            n.parent = Some(cadre);
            n.level = 3;
            n.draw_layer = 2;
            let i = arena.push(n);
            arena.nodes[cadre].children.push(i);
            enfants.push(i);
        }
        let z: Vec<f32> = enfants.iter().map(|&i| z_du_noeud(&arena, i)).collect();
        assert!(z[0] < z[1] && z[1] < z[2], "ordre de declaration : {z:?}");
        // Le departage reste sous l'ecart entre deux calques (0,02) : le calque superieur gagne toujours.
        let mut dessus = WidgetNode::new("OngletTexte", Some(WidgetKind::Texture));
        dessus.parent = Some(cadre);
        dessus.level = 3;
        dessus.draw_layer = 3;
        let d = arena.push(dessus);
        arena.nodes[cadre].children.insert(0, d);
        assert!(z_du_noeud(&arena, d) > z[2], "OVERLAY declare en premier reste au-dessus de l'ARTWORK");
        // Beaucoup de freres : borne, jamais au-dela du calque suivant.
        for k in 0..200 {
            let mut n = WidgetNode::new(format!("F{k}"), Some(WidgetKind::Texture));
            n.parent = Some(cadre);
            n.level = 3;
            n.draw_layer = 2;
            let i = arena.push(n);
            arena.nodes[cadre].children.push(i);
        }
        let dernier = *arena.nodes[cadre].children.last().unwrap();
        assert!(z_du_noeud(&arena, dernier) < z_du_noeud(&arena, d));
    }

    #[test]
    fn statusbar_fill_rect_full_value_matches_full_rect() {
        let (translation, size) = statusbar_fill_rect(Vec3::new(10.0, 20.0, 5.0), Vec2::new(200.0, 20.0), 1.0);
        assert_eq!(translation, Vec3::new(10.0, 20.0, 5.0));
        assert_eq!(size, Vec2::new(200.0, 20.0));
    }

    #[test]
    fn statusbar_fill_rect_half_value_keeps_left_edge_fixed() {
        let full_translation = Vec3::new(0.0, 0.0, 0.0);
        let full_size = Vec2::new(200.0, 20.0);
        let (translation, size) = statusbar_fill_rect(full_translation, full_size, 0.5);
        assert_eq!(size, Vec2::new(100.0, 20.0));
        // Bord gauche du rectangle plein : 0 - 200/2 = -100. Bord gauche du remplissage
        // doit rester à -100, donc son centre est à -100 + 100/2 = -50.
        assert_eq!(translation.x, -50.0);
    }

    #[test]
    fn statusbar_fill_rect_clamps_out_of_range_values() {
        let (_, size_over) = statusbar_fill_rect(Vec3::ZERO, Vec2::new(200.0, 20.0), 1.5);
        assert_eq!(size_over.x, 200.0);
        let (_, size_under) = statusbar_fill_rect(Vec3::ZERO, Vec2::new(200.0, 20.0), -0.5);
        assert_eq!(size_under.x, 0.0);
    }
}

#[cfg(test)]
mod tsk675_texte_a_largeur_estimee {
    use super::*;

    /// La saisie du chat porte ses bordures : pas de fond de secours, que
    /// sa couleur de texte blanche transformait en bandeau blanc.
    #[test]
    fn une_saisie_habillee_de_textures_n_a_pas_de_fond_de_secours() {
        let mut arena = WidgetArena::default();
        let boite = arena.push(WidgetNode::new("Saisie", Some(WidgetKind::EditBox)));
        assert!(!a_des_textures(&arena, boite), "champ nu : fond de secours");
        let mut bord = WidgetNode::new("SaisieLeft", Some(WidgetKind::Texture));
        bord.parent = Some(boite);
        arena.push(bord);
        assert!(a_des_textures(&arena, boite));
    }

    fn texte(largeur: Option<f32>) -> WidgetNode {
        let mut n = WidgetNode::new("T", Some(WidgetKind::FontString));
        n.text = Some("Combat Log".into());
        n.width = largeur;
        n
    }

    /// L'onglet « Combat Log » : `PanelTemplates_TabResize` pose
    /// `SetWidth(0)`, donc aucune largeur ; le rectangle ne vient que de
    /// l'estimation, et le rendu l'enroulait sur deux lignes.
    #[test]
    fn un_texte_dont_la_largeur_n_est_qu_estimee_ne_s_enroule_pas() {
        let n = texte(None);
        let (estimee, _) = n.intrinsic_text_size().unwrap();
        assert!(!enroule_a(&n, estimee));
    }

    #[test]
    fn un_texte_a_largeur_imposee_s_enroule() {
        assert!(enroule_a(&texte(Some(40.0)), 40.0));
    }

    /// Etire entre deux ancres, la largeur n'est pas l'estimation : on enroule.
    #[test]
    fn un_texte_etire_par_ses_ancres_s_enroule() {
        assert!(enroule_a(&texte(None), 300.0));
    }
}

#[cfg(test)]
mod tsk620_geometrie_des_fontstrings_sans_largeur {
    use super::*;
    use crate::widget::AnchorPoint;

    fn ancree(points: &[AnchorPoint]) -> Vec<Anchor> {
        points
            .iter()
            .map(|p| Anchor {
                point: *p,
                relative_to: None,
                relative_point: *p,
                offset_x: 0.0,
                offset_y: 0.0,
            })
            .collect()
    }

    /// Le cas exact de la fiche de personnage, lu dans `PaperDollFrame.xml` :
    /// `StatFrameTemplate` porte `$parentLabel` (herite de `GameFontNormalSmall`,
    /// donc **centre**) ancre par son seul point `LEFT`, sans largeur. Le tenir
    /// pour centre le fait deborder a gauche de son ancre, par-dessus la colonne
    /// voisine -- c'est le chevauchement « Strength: 2Damage: 9 - 12 ».
    #[test]
    fn un_libelle_ancre_a_gauche_s_etend_vers_la_droite_meme_si_son_style_est_centre() {
        let cote = cote_effectif(
            "CENTER",
            false,
            prise_sur_l_axe(&ancree(&[AnchorPoint::Left]), true),
            ["LEFT", "CENTER", "RIGHT"],
        );
        assert_eq!(cote, "LEFT", "ancre par son bord gauche, le texte part vers la droite");
    }

    /// Le voisin immediat dans le meme gabarit : `$parentStat`/`$parentText`,
    /// `justifyH="RIGHT"` et ancre `RIGHT`. Les deux disent la meme chose, et le
    /// resultat ne doit pas changer -- sans quoi la correction deplacerait le
    /// probleme au lieu de le resoudre.
    #[test]
    fn une_valeur_ancree_a_droite_reste_a_droite() {
        let cote = cote_effectif(
            "RIGHT",
            false,
            prise_sur_l_axe(&ancree(&[AnchorPoint::Right]), true),
            ["LEFT", "CENTER", "RIGHT"],
        );
        assert_eq!(cote, "RIGHT");
    }

    /// Avec une largeur imposee, `justifyH` reprend la main : c'est son seul
    /// role, repartir le jeu entre le texte et le rectangle.
    #[test]
    fn avec_une_largeur_explicite_justifyh_commande_a_nouveau() {
        let prise = prise_sur_l_axe(&ancree(&[AnchorPoint::Left]), true);
        assert_eq!(
            cote_effectif("RIGHT", true, prise, ["LEFT", "CENTER", "RIGHT"]),
            "RIGHT",
            "la largeur vient du XML, l'alignement interne aussi"
        );
        assert_eq!(
            cote_effectif("CENTER", true, prise, ["LEFT", "CENTER", "RIGHT"]),
            "CENTER"
        );
    }

    /// Deux ancres opposees donnent une largeur au rectangle : la prise n'a plus
    /// de cote, et ne doit pas se laisser lire comme « a gauche » sous pretexte
    /// que la premiere ancre l'est.
    #[test]
    fn deux_ancres_opposees_ne_donnent_pas_de_cote() {
        assert_eq!(
            prise_sur_l_axe(&ancree(&[AnchorPoint::Left, AnchorPoint::Right]), true),
            0.5
        );
        assert_eq!(prise_sur_l_axe(&[], true), 0.5, "sans ancre, centre");
    }

    /// L'axe vertical suit la meme regle, avec ses propres libelles.
    #[test]
    fn l_axe_vertical_suit_la_meme_regle() {
        let haut = prise_sur_l_axe(&ancree(&[AnchorPoint::TopLeft]), false);
        assert_eq!(
            cote_effectif("MIDDLE", false, haut, ["BOTTOM", "MIDDLE", "TOP"]),
            "TOP"
        );
        let bas = prise_sur_l_axe(&ancree(&[AnchorPoint::Bottom]), false);
        assert_eq!(
            cote_effectif("MIDDLE", false, bas, ["BOTTOM", "MIDDLE", "TOP"]),
            "BOTTOM"
        );
    }
}

#[cfg(test)]
mod tsk706_polices {
    use super::{chemin_de_police_dans, police_embarquee};

    #[test]
    fn tsk1124_une_police_du_cache_passe_par_la_source_file() {
        assert_eq!(chemin_de_police_dans(None, "fonts/arialn.ttf"), "fonts/arialn.ttf");
        let cache = std::ffi::OsStr::new("/c/client-1/polices/fonts");
        assert_eq!(chemin_de_police_dans(Some(cache), "fonts/arialn.ttf"), "file:///c/client-1/polices/fonts/arialn.ttf");
    }

    #[test]
    fn la_police_du_client_choisit_le_fichier_embarque() {
        assert_eq!(police_embarquee(Some("Fonts\\ARIALN.TTF")), "fonts/arialn.ttf");
        assert_eq!(police_embarquee(Some("Fonts/MORPHEUS.ttf")), "fonts/morpheus.ttf");
        assert_eq!(police_embarquee(Some("Fonts\\FRIZQT__.TTF")), "fonts/frizqt__.ttf");
        assert_eq!(police_embarquee(Some("Fonts\\INCONNUE.TTF")), "fonts/frizqt__.ttf");
        assert_eq!(police_embarquee(None), "fonts/frizqt__.ttf");
    }
}

#[cfg(test)]
mod tsk575_redessin_local {
    use super::*;
    use crate::widget::{WidgetArena, WidgetKind, WidgetNode};
    use bevy::MinimalPlugins;

    fn entites_de(app: &mut App, idx: usize) -> Vec<Entity> {
        let mut q = app.world_mut().query::<(Entity, &GuiWidgetEntity)>();
        q.iter(app.world()).filter(|(_, w)| w.0 == idx).map(|(e, _)| e).collect()
    }

    /// TSK-575 C02 : changer la couleur d'un cadre ne recree pas l'entite de
    /// son voisin ; le cadre change, lui, bien d'entite.
    #[test]
    fn une_modification_locale_ne_recree_que_son_noeud() {
        let mut arena = WidgetArena::default();
        let mut a = WidgetNode::new("A", Some(WidgetKind::Frame));
        a.color = Some((1.0, 0.0, 0.0, 1.0));
        let mut b = WidgetNode::new("B", Some(WidgetKind::Frame));
        b.color = Some((0.0, 1.0, 0.0, 1.0));
        let (ia, ib) = (arena.push(a), arena.push(b));
        let screen = Rect { x: 0.0, y: 0.0, w: 100.0, h: 100.0 };
        let mut state = GuiState {
            arena,
            screen,
            ..Default::default()
        };
        state.rects.insert(ia, Rect { x: 0.0, y: 0.0, w: 10.0, h: 10.0 });
        state.rects.insert(ib, Rect { x: 20.0, y: 0.0, w: 10.0, h: 10.0 });
        state.dirty = true;

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<Assets<Image>>();
        app.init_resource::<GuiTextureCache>();
        app.insert_resource(state);
        app.add_systems(Update, spawn_gui_entities_system);
        app.update();
        let (a1, b1) = (entites_de(&mut app, ia), entites_de(&mut app, ib));
        assert_eq!((a1.len(), b1.len()), (1, 1));

        {
            let mut st = app.world_mut().resource_mut::<GuiState>();
            st.arena.nodes[ia].color = Some((0.0, 0.0, 1.0, 1.0));
            st.dirty = true;
        }
        app.update();
        let (a2, b2) = (entites_de(&mut app, ia), entites_de(&mut app, ib));
        assert_eq!(b2, b1, "le voisin garde son entite");
        assert_eq!(a2.len(), 1);
        assert_ne!(a2, a1, "le noeud modifie est redessine");

        // Reexport d'une famille : memes noeuds, autres indices. Les entites
        // sont reprises et suivent leur nouvel indice.
        {
            let mut st = app.world_mut().resource_mut::<GuiState>();
            let (a, b) = (st.arena.nodes[ia].clone(), st.arena.nodes[ib].clone());
            let (ra, rb) = (st.rects[&ia], st.rects[&ib]);
            let mut arena = WidgetArena::default();
            let nb = arena.push(b);
            let na = arena.push(a);
            st.arena = arena;
            st.rects.clear();
            st.rects.insert(na, ra);
            st.rects.insert(nb, rb);
            st.dirty = true;
        }
        app.update();
        assert_eq!(entites_de(&mut app, 1), a2, "A repris a son nouvel indice");
        assert_eq!(entites_de(&mut app, 0), b1, "B repris a son nouvel indice");
        let ib = 0;

        // S05 : masquer un noeud retire son entite.
        {
            let mut st = app.world_mut().resource_mut::<GuiState>();
            st.arena.nodes[ib].visible = false;
            st.dirty = true;
        }
        app.update();
        assert!(entites_de(&mut app, ib).is_empty());
    }
}

#[cfg(test)]
mod tsk701_couche_highlight {
    use super::couche_affichee;
    use crate::widget::{WidgetArena, WidgetKind, WidgetNode};

    #[test]
    fn la_couche_highlight_ne_suit_que_le_survol_de_son_cadre() {
        let mut arena = WidgetArena::default();
        let onglet = arena.push(WidgetNode::new("Onglet", Some(WidgetKind::Button)));
        let mut lueur = WidgetNode::new("OngletHighlight", Some(WidgetKind::Texture));
        lueur.draw_layer = 4;
        lueur.parent = Some(onglet);
        let lueur = arena.push(lueur);
        let mut fond = WidgetNode::new("OngletFond", Some(WidgetKind::Texture));
        fond.parent = Some(onglet);
        let fond = arena.push(fond);
        let autre = arena.push(WidgetNode::new("Autre", Some(WidgetKind::Button)));
        assert!(!couche_affichee(&arena, lueur, None));
        assert!(!couche_affichee(&arena, lueur, Some(autre)));
        assert!(couche_affichee(&arena, lueur, Some(onglet)));
        assert!(couche_affichee(&arena, fond, None), "les autres calques ne dependent pas du survol");
    }
}

#[cfg(test)]
mod tsk1182_textures_d_addons {
    /// Un TGA 1x1 32 bits (type 2, sans compression) se decode en RGBA.
    #[test]
    fn un_tga_se_decode() {
        let mut tga = vec![0u8, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 32, 8];
        tga.extend_from_slice(&[10, 20, 30, 255]); // BGRA
        let (rgba, l, h) = super::decoder_tga_ou_png(&tga).expect("TGA illisible");
        assert_eq!((l, h), (1, 1));
        assert_eq!(rgba, vec![30, 20, 10, 255]);
    }
}
