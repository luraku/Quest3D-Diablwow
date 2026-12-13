//! Rendu de l'interface FrameXML du joueur 2 (TSK-991, etape 7 de la conception, decision 5 du
//! 2026-12-02 : `quest3d-gui` n'est pas modifie).
//!
//! **Copie** de `quest3d-gui/src/render.rs` (lignes 1-1182 : `spawn_gui_entities_system` ligne 459,
//! `decouper_les_entites_system` ligne 1068 et leurs fonctions privees), a trois differences pres :
//! - les entites portent [`WidgetDuJoueur2`] au lieu de `quest3d_gui::GuiWidgetEntity`. Le rendu de
//!   `quest3d-gui` (joueur 1) prend toutes les entites `GuiWidgetEntity` **sans filtre**
//!   (`render.rs:470`, `Query<(Entity, &mut GuiWidgetEntity)>`, et `Added<GuiWidgetEntity>` ligne 1073) :
//!   il ne voit donc jamais celles du joueur 2, et celui-ci (requetes sur `WidgetDuJoueur2`) ne voit
//!   jamais celles du joueur 1. Aucune des deux interfaces ne peut detruire l'autre, sans filtre ajoute
//!   a `quest3d-gui` ;
//! - chaque entite porte la couche [`COUCHE_INTERFACE_2`] : seule la camera d'interface du joueur 2
//!   ([`super::joueur_2::CameraInterfaceJoueur2`], moitie droite) la dessine ; la `GuiCamera` du
//!   joueur 1 (couche 0 par defaut) ne la voit pas ;
//! - le survol (calque `HIGHLIGHT`) vient de [`EntreesInterface2`] (curseur virtuel de la manette du
//!   joueur 2), les widgets `Model` n'ont pas de texture (`GuiModelTargets` est au joueur 1), et des
//!   entites retirees de l'exterieur ([`retirer_l_interface_2`]) font tout redessiner au passage suivant.
//!
//! Les fonctions publiques de `quest3d-gui` sont reprises telles quelles (`couche_affichee`,
//! `chemin_de_police`, `morceaux_de_bordure`, `rectangle_du_fond`, `segments_colores`, `icone_en_tete`,
//! `additif`, `layout::intersection`) ; les privees sont dupliquees ci-dessous sans changement. Les
//! textures decodees vont au meme `GuiTextureCache` que celles du joueur 1 (memes fichiers du client).
//!
//! Ces systemes lisent `GuiState` : ils tournent dans la pile du joueur 2 (`PileJoueur2`), ou le
//! `GuiState` en place est celui du contexte du joueur 2. Leurs `Local` (empreintes) leur sont propres.
//! Toute correction de `quest3d-gui/src/render.rs` est a reporter ici.

use std::collections::HashMap;

use bevy::camera::visibility::RenderLayers;
use bevy::prelude::*;
use quest3d_gui::widget::{icone_en_tete, morceaux_de_bordure, rectangle_du_fond, segments_colores, Anchor, Backdrop, Rect, WidgetArena, WidgetKind, WidgetNode};
use quest3d_gui::{chemin_de_police, couche_affichee, GuiFileSource, GuiInputState, GuiModelTargets, GuiState, GuiTextureCache};

/// Couche de rendu de l'interface du joueur 2 (libre : 0 monde, 1-2 mode `Dual`, 3 eau, 7 voile de
/// cinematique, 10 carte du joueur 2, 16 et plus portraits et apercus).
pub const COUCHE_INTERFACE_2: usize = 11;

/// Marque l'entite Bevy d'un widget de l'arene du joueur 2 (pendant de `quest3d_gui::GuiWidgetEntity`).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct WidgetDuJoueur2(pub usize);

/// Etat des entrees de l'interface du joueur 2 (survol, appui, glisser), tenu a part de
/// `quest3d_gui::GuiInputState` du joueur 1 ; les boutons du curseur virtuel de sa manette.
#[derive(Resource, Default)]
pub struct EntreesInterface2 {
    pub etat: GuiInputState,
    pub boutons: ButtonInput<MouseButton>,
}

fn couche() -> RenderLayers {
    RenderLayers::layer(COUCHE_INTERFACE_2)
}

/// Retire toutes les entites de l'interface du joueur 2 (fin de l'ecran partage).
pub fn retirer_l_interface_2(commands: &mut Commands, entites: &Query<Entity, With<WidgetDuJoueur2>>) -> usize {
    let mut n = 0;
    for e in entites {
        if let Ok(mut c) = commands.get_entity(e) {
            c.try_despawn();
            n += 1;
        }
    }
    n
}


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
fn draw_z(strata: quest3d_gui::widget::FrameStrata, level: i32, draw_layer: i32) -> f32 {
    (strata as i32 as f32) * 10.0 + (level as f32) * 0.1 + (draw_layer.clamp(0, 4) as f32) * 0.02 + 1.0
}

/// TSK-1016 : Z d'un noeud, departage compris. A strate, niveau et calque egaux, l'ordre de
/// declaration dans le cadre parent decide (le dernier declare est dessus, comme dans WoW).
/// Sans ce departage, l'ordre dependait du tri de Bevy, que la 0.20 a change : le halo de
/// l'onglet coche du grimoire passait de sous l'icone (0.19) a dessus (0.20). Pas de 0,0005,
/// borne a 30 freres (0,015), sous l'ecart de 0,02 entre deux calques.
fn z_du_noeud(arena: &quest3d_gui::widget::WidgetArena, idx: usize) -> f32 {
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
    MOTIF.get_or_init(|| std::env::var("QUEST3D_TRACE_GUI_WIDGET").ok()).as_deref()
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

fn load_texture(
    file: &str,
    source: &GuiFileSource,
    images: &mut Assets<Image>,
    cache: &mut GuiTextureCache,
) -> Option<Handle<Image>> {
    charger_la_texture(file, source, images, cache, false)
}

/// TSK-1358 : `load_texture`, l'image decoupee en disque si `ronde` (`SetPortraitToTexture`) : une copie a part en
/// cache (`<fichier>#rond`), coins transparents, bord adouci d'un pixel.
fn charger_la_texture(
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
                    WidgetDuJoueur2(idx), couche(),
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
        commands.spawn((sprite, transform, WidgetDuJoueur2(idx), couche()));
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
pub fn dessiner_l_interface_2_system(
    mut commands: Commands,
    mut state: ResMut<GuiState>,
    mut images: ResMut<Assets<Image>>,
    mut cache: ResMut<GuiTextureCache>,
    asset_server: Option<Res<AssetServer>>,
    source: Option<Res<GuiFileSource>>,
    input: Option<Res<EntreesInterface2>>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut materiaux_additifs: Option<ResMut<Assets<quest3d_gui::additif::MateriauAdditif>>>,
    mut existing: Query<(Entity, &mut WidgetDuJoueur2)>,
    mut empreintes: Local<HashMap<String, (u64, usize)>>,
) {
    // Difference avec l'original : entites retirees de l'exterieur (fin de l'ecran partage,
    // `retirer_l_interface_2`) alors que les empreintes les croient la : tout est redessine, sinon les
    // noeuds inchanges seraient « repris » sans entite et ne reviendraient jamais.
    if existing.is_empty() && !empreintes.is_empty() {
        empreintes.clear();
        state.dirty = true;
    }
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
    let survole = input.as_ref().and_then(|i| i.etat.hovered);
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
        let Some(empreinte) = empreinte_de_rendu(&state, idx, None) else { continue };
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
                        WidgetDuJoueur2(idx), couche(),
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
                        WidgetDuJoueur2(idx), couche(),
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
                        WidgetDuJoueur2(idx), couche(),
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
                    (handle.clone(), quest3d_gui::additif::est_additif(node.blend_mode.as_deref()), meshes.as_mut(), materiaux_additifs.as_mut())
                {
                    let couleur = node.color.map(|(r, g, b, a)| Color::srgba(r, g, b, a)).unwrap_or(Color::WHITE);
                    commands.spawn((
                        bevy::mesh::Mesh2d(meshes.add(Rectangle::new(size.x, size.y))),
                        bevy::sprite_render::MeshMaterial2d(materiaux.add(quest3d_gui::additif::MateriauAdditif {
                            couleur: couleur.to_linear(),
                            uv: quest3d_gui::additif::portion_uv(node.tex_coords),
                            texture: handle,
                        })),
                        Transform::from_translation(translation.with_z(z)),
                        WidgetDuJoueur2(idx), couche(),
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
                        WidgetDuJoueur2(idx), couche(),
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
                        WidgetDuJoueur2(idx), couche(),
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
                                        WidgetDuJoueur2(idx), couche(),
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
                            WidgetDuJoueur2(idx), couche(),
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
                        WidgetDuJoueur2(idx), couche(),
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
                    WidgetDuJoueur2(idx), couche(),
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
                            WidgetDuJoueur2(idx), couche(),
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
                            WidgetDuJoueur2(idx), couche(),
                        ));
                    }
                }
            }
            Some(WidgetKind::Model) | Some(WidgetKind::PlayerModel) | Some(WidgetKind::DressUpModel) | Some(WidgetKind::Minimap) => {
                // Joueur 2 : aucun widget `Model` n'a de texture (pas de scene 3D d'apercu dans sa VM reduite) ;
                // celles de `GuiModelTargets` sont au joueur 1 et ne doivent pas apparaitre chez lui.
                let handle: Option<Handle<Image>> = None;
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
                        WidgetDuJoueur2(idx), couche(),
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
                        WidgetDuJoueur2(idx), couche(),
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
                    WidgetDuJoueur2(idx), couche(),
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
pub fn decouper_l_interface_2_system(
    state: Res<GuiState>,
    images: Res<Assets<Image>>,
    mut nouvelles: Query<
        (&WidgetDuJoueur2, &mut Transform, Option<&mut Sprite>, Has<Text2d>, &mut Visibility),
        Added<WidgetDuJoueur2>,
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
            if quest3d_gui::layout::intersection(*r, borne).is_none_or(|i| i.h < r.h * 0.5) {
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
        let Some(i) = quest3d_gui::layout::intersection(zone, fenetre) else {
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
    use bevy::ecs::schedule::ScheduleLabel;
    use bevy::MinimalPlugins;
    use quest3d_gui::{decouper_les_entites_system, spawn_gui_entities_system, GuiWidgetEntity};

    /// La pile du joueur 2 du test : le rendu du joueur 2 sous son `GuiState`, comme `PileJoueur2`.
    #[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
    struct Pile2;

    /// Le `GuiState` du joueur 2 hors de sa pile (le contexte 2 du binaire).
    #[derive(Resource, Default)]
    struct GuiDuJoueur2(GuiState);

    fn executer_la_pile_2(world: &mut World) {
        let mut g2 = std::mem::take(&mut world.resource_mut::<GuiDuJoueur2>().0);
        std::mem::swap(&mut *world.resource_mut::<GuiState>(), &mut g2);
        world.run_schedule(Pile2);
        std::mem::swap(&mut *world.resource_mut::<GuiState>(), &mut g2);
        world.resource_mut::<GuiDuJoueur2>().0 = g2;
    }

    /// Deux cadres colores, aux memes noms dans les deux arenes (les deux VM montent les memes
    /// familles : `PlayerFrame` existe deux fois).
    fn arene(couleur: (f32, f32, f32, f32)) -> GuiState {
        let mut arena = WidgetArena::default();
        let mut ids = Vec::new();
        for nom in ["PlayerFrame", "TargetFrame"] {
            let mut n = WidgetNode::new(nom, Some(WidgetKind::Frame));
            n.color = Some(couleur);
            ids.push(arena.push(n));
        }
        let mut s = GuiState { arena, screen: Rect { x: 0.0, y: 0.0, w: 1000.0, h: 768.0 }, dirty: true, ..Default::default() };
        s.rects.insert(ids[0], Rect { x: 10.0, y: 10.0, w: 100.0, h: 40.0 });
        s.rects.insert(ids[1], Rect { x: 200.0, y: 10.0, w: 100.0, h: 40.0 });
        s
    }

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<Assets<Image>>()
            .init_resource::<GuiTextureCache>()
            .insert_resource(arene((1.0, 0.0, 0.0, 1.0)))
            .insert_resource(GuiDuJoueur2(arene((0.0, 0.0, 1.0, 1.0))))
            .init_resource::<EntreesInterface2>()
            .add_schedule(Schedule::new(Pile2))
            .add_systems(Update, (spawn_gui_entities_system, decouper_les_entites_system).chain())
            .add_systems(Pile2, (dessiner_l_interface_2_system, decouper_l_interface_2_system).chain())
            .add_systems(Last, executer_la_pile_2)
            // Retrait apres la pile, comme au demontage (la pile ne tourne plus apres).
            .add_systems(Last, (|mut c: Commands, q: Query<Entity, With<Retirer>>, w: Query<Entity, With<WidgetDuJoueur2>>| {
                for e in &q {
                    retirer_l_interface_2(&mut c, &w);
                    c.entity(e).despawn();
                }
            })
            .after(executer_la_pile_2));
        app
    }

    #[derive(Component)]
    struct Retirer;

    fn du_joueur_1(app: &mut App) -> Vec<Entity> {
        let w = app.world_mut();
        let mut v: Vec<Entity> = w.query_filtered::<Entity, (With<GuiWidgetEntity>, Without<WidgetDuJoueur2>, Without<RenderLayers>)>().iter(w).collect();
        v.sort();
        v
    }

    fn du_joueur_2(app: &mut App) -> Vec<Entity> {
        let w = app.world_mut();
        let mut v: Vec<Entity> = w
            .query_filtered::<(Entity, &RenderLayers), (With<WidgetDuJoueur2>, Without<GuiWidgetEntity>)>()
            .iter(w)
            .filter(|(_, l)| **l == RenderLayers::layer(COUCHE_INTERFACE_2))
            .map(|(e, _)| e)
            .collect();
        v.sort();
        v
    }

    fn couleur_du_joueur_2(app: &mut App) -> Vec<Color> {
        let w = app.world_mut();
        w.query_filtered::<&Sprite, With<WidgetDuJoueur2>>().iter(w).map(|s| s.color).collect()
    }

    /// TSK-991 etape 7 (conception § 3) : deux interfaces dans une `App` (rendu d'origine de
    /// `quest3d-gui` pour le joueur 1, copie pour le joueur 2 sous son `GuiState`) : entites
    /// separees, couche du joueur 2 sur les siennes seulement, et aucun redessin complet, masquage ou
    /// retrait de l'une ne detruit les entites de l'autre.
    #[test]
    fn tsk991_7_deux_interfaces_sans_destruction_croisee() {
        let mut app = app();
        app.update();
        let (j1, j2) = (du_joueur_1(&mut app), du_joueur_2(&mut app));
        assert_eq!((j1.len(), j2.len()), (2, 2), "deux cadres chacun, chacun avec son marqueur");
        assert!(couleur_du_joueur_2(&mut app).iter().all(|c| *c == Color::srgba(0.0, 0.0, 1.0, 1.0)), "le joueur 2 dessine son arene");

        // Redessin complet du joueur 1 (reexport) : celles du joueur 2 restent, les memes.
        app.world_mut().resource_mut::<GuiState>().arena.nodes[0].color = Some((0.0, 1.0, 0.0, 1.0));
        app.world_mut().resource_mut::<GuiState>().dirty = true;
        app.update();
        assert_eq!(du_joueur_2(&mut app), j2, "le rendu du joueur 1 ne touche pas aux entites du joueur 2");
        assert_eq!(du_joueur_1(&mut app).len(), 2);
        let j1 = du_joueur_1(&mut app);

        // Redessin complet du joueur 2 : celles du joueur 1 restent.
        app.world_mut().resource_mut::<GuiDuJoueur2>().0.arena.nodes[1].color = Some((1.0, 1.0, 0.0, 1.0));
        app.world_mut().resource_mut::<GuiDuJoueur2>().0.dirty = true;
        app.update();
        assert_eq!(du_joueur_1(&mut app), j1, "le rendu du joueur 2 ne touche pas aux entites du joueur 1");
        let j2 = du_joueur_2(&mut app);
        assert_eq!(j2.len(), 2);

        // Le joueur 1 cache tout : le joueur 2 garde les siennes.
        {
            let mut g = app.world_mut().resource_mut::<GuiState>();
            for n in &mut g.arena.nodes {
                n.visible = false;
            }
            g.dirty = true;
        }
        app.update();
        assert!(du_joueur_1(&mut app).is_empty());
        assert_eq!(du_joueur_2(&mut app), j2);

        // Fin de l'ecran partage : l'interface 2 est retiree ; au remontage, tout revient (les
        // empreintes du rendu 2 ne gardent pas des entites disparues).
        app.world_mut().spawn(Retirer);
        app.update();
        assert!(du_joueur_2(&mut app).is_empty(), "retiree");
        app.update();
        assert_eq!(du_joueur_2(&mut app).len(), 2, "redessinee au passage suivant");
    }

    /// Le survol du joueur 2 (calque HIGHLIGHT) vient de son etat d'entree, pas de celui du joueur 1.
    #[test]
    fn tsk991_7_le_survol_du_joueur_2_est_le_sien() {
        let mut app = app();
        {
            let mut g = app.world_mut().resource_mut::<GuiDuJoueur2>();
            let mut lueur = WidgetNode::new("Lueur", Some(WidgetKind::Texture));
            lueur.draw_layer = 4;
            lueur.parent = Some(0);
            lueur.color = Some((1.0, 1.0, 1.0, 1.0));
            let i = g.0.arena.push(lueur);
            g.0.arena.nodes[0].children.push(i);
            g.0.rects.insert(i, Rect { x: 10.0, y: 10.0, w: 100.0, h: 40.0 });
        }
        app.update();
        assert_eq!(du_joueur_2(&mut app).len(), 2, "sans survol, la lueur n'est pas dessinee");
        app.world_mut().resource_mut::<EntreesInterface2>().etat.hovered = Some(0);
        app.world_mut().resource_mut::<GuiDuJoueur2>().0.dirty = true;
        app.update();
        assert_eq!(du_joueur_2(&mut app).len(), 3, "survol du joueur 2 : lueur dessinee");
    }
}
