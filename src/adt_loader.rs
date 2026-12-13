//! Module de chargement et de conversion des tuiles ADT (Azeroth Data Tile) natives MPQ pour Quest3D.
//! TSK-249 : Triangulation 16x16 chunks, génération de Bevy Mesh, génération de Collider trimesh Avian3D
//! et extraction des placements d'objets MDDF (M2) et MODF (WMO).

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::collections::HashMap;

use avian3d::prelude::Collider;
use bevy::asset::RenderAssetUsages;
use bevy::log::{info, warn};
use bevy::math::{Quat, Vec3};
use bevy::render::mesh::{Indices, Mesh, PrimitiveTopology};
use bevy::transform::components::Transform;
use quest3d_monde::{NativeGroundLayers, ATLAS_TILE_SIZE};
// TSK-373 Lot E : AdtTile vit dans quest3d-mpq (couche 1, formats bas-niveau) et est
// réexporté tel quel par quest3d-world (couche 2, logique métier pure) -- on importe via
// quest3d-world pour que ce module cible la même façade que le reste du câblage "monde".
use quest3d_world::AdtTile;
use quest3d_formats::wmo::WmoRoot;
use quest3d_mpq::MpqSet;
#[cfg(test)]
use quest3d_mpq::MpqArchive;

/// Placement d'objet M2 (doodad) extrait du chunk MDDF d'une tuile ADT
#[derive(Debug, Clone, PartialEq)]
pub struct AdtDoodadPlacement {
    pub name: String,
    pub name_id: u32,
    pub unique_id: u32,
    pub position: [f32; 3], // WoW XYZ (X: Nord, Y: Ouest, Z: Haut) -- déjà convertie depuis l'espace ADT brut, cf. `adt_placement_to_world`.
    pub rotation: [f32; 3], // Degrés (Pitch X, Yaw Y, Roll Z)
    pub scale: f32,         // Facteur d'échelle flottant (1.0 = 100%)
    pub flags: u16,
    /// TSK-767 : `unique_id` du WMO dont ce doodad est issu (expansion MODS/MODD), `None` pour un
    /// doodad MDDF de la tuile.
    pub wmo_unique_id: Option<u32>,
}

impl AdtDoodadPlacement {
    pub fn to_placement(&self) -> crate::placements::Placement {
        crate::placements::Placement {
            hash: self.name.clone(),
            kind: "m2".to_string(),
            model: self.name.clone(),
            pos: self.position,
            rot: self.rotation,
            scale: self.scale,
            wmo_unique_id: self.wmo_unique_id,
            name_set: 0,
        }
    }
}

/// Placement de bâtiment WMO extrait du chunk MODF d'une tuile ADT
#[derive(Debug, Clone, PartialEq)]
pub struct AdtWmoPlacement {
    pub name: String,
    pub name_id: u32,
    pub unique_id: u32,
    pub position: [f32; 3],     // WoW XYZ (X: Nord, Y: Ouest, Z: Haut) -- déjà convertie depuis l'espace ADT brut, cf. `adt_placement_to_world`.
    pub rotation: [f32; 3],     // Degrés (Pitch X, Yaw Y, Roll Z)
    pub extent_lower: [f32; 3], // Bounding Box Min
    pub extent_upper: [f32; 3], // Bounding Box Max
    pub flags: u16,
    pub doodad_set: u16,
    pub name_set: u16,
    pub scale: f32,             // Facteur d'échelle flottant (1.0 = 100%)
}

impl AdtWmoPlacement {
    pub fn to_placement(&self) -> crate::placements::Placement {
        crate::placements::Placement {
            hash: self.name.clone(),
            kind: "wmo".to_string(),
            model: self.name.clone(),
            pos: self.position,
            rot: self.rotation,
            scale: self.scale,
            // 0 = pas d'identifiant : pas de partage entre tuiles.
            wmo_unique_id: (self.unique_id != 0).then_some(self.unique_id),
            name_set: self.name_set,
        }
    }
}

/// Convertit une position brute MDDF/MODF (espace fichier ADT, origine au
/// coin de la grille 64x64 de la carte) en coordonnées monde WoW canoniques,
/// dans la MÊME convention (wx,wy) attendue par `coords::to_scene`. Les trois
/// flottants stockés dans le fichier ne sont *pas* directement (X, Y, Z)
/// monde : il faut les recentrer sur `ZEROPOINT` (le centre de la grille) et
/// permuter les axes horizontaux.
///
/// TSK-319 (portage Quest3Debug, ex-TSK-007/DEC-013) : la formule précédente
/// (`wow_x = ZP - adt[0], wow_y = ZP - adt[2]`) était alignée sur la lecture
/// directe de la référence WoWee (`adtToWorld`, `core/coordinates.hpp`) --
/// mais une comparaison empirique contre le bake (POC Quest3Debug/
/// `diff_compare`) a montré un écart systématique (782 placements sur 789
/// appariés par modèle+proximité ne coïncidaient qu'après permutation X<->Y,
/// 0 sans permutation) -- même famille d'écart de convention d'axe que celui
/// déjà trouvé côté terrain (`quest3d-mpq/src/adt.rs::triangulate`), mais sur
/// un chemin de code différent. WoWee étant une implémentation indépendante
/// avec ses propres choix de nommage d'axes, la référence de vérité pour ce
/// projet reste le bake -- formule inversée ici, validée empiriquement.
pub(crate) fn adt_placement_to_world(adt_pos: [f32; 3]) -> [f32; 3] {
    const ZEROPOINT: f32 = 32.0 * crate::coords::ADT_TILE_YD;
    [ZEROPOINT - adt_pos[2], ZEROPOINT - adt_pos[0], adt_pos[1]]
}

/// Lit les octets bruts d'un fichier MPQ en tolérant les deux séparateurs de
/// chemin (`/` et `\`) -- même tolérance que `wmo_loader::read_mpq_file`,
/// dupliquée ici pour ne pas coupler ce module (pur données, pas d'`Assets`
/// Bevy) à `wmo_loader`.
fn read_mpq_file_lenient(mpq_set: &MpqSet, path: &str) -> Option<Vec<u8>> {
    let clean = path.trim();
    if clean.is_empty() {
        return None;
    }
    let backslash = clean.replace('/', "\\");
    let slash = clean.replace('\\', "/");
    mpq_set
        .read(&backslash)
        .or_else(|| mpq_set.read(&slash))
        .or_else(|| mpq_set.read(clean))
}

/// TSK-319 (portage Quest3Debug, ex-TSK-006/DEC-013) : expanse les doodads
/// embarqués dans le doodad set d'un WMO (chunks `MODS`/`MODD` du fichier
/// `.wmo`) pour un placement MODF donné. Ces doodads (mobilier, torches,
/// objets d'intérieur...) ne sont PAS dans le MDDF de la tuile ADT -- le
/// pipeline bake les résout déjà, mais ce loader natif ne lisait jusqu'ici
/// QUE le MDDF, d'où jusqu'à ~90 % des TYPES de modèles manquants côté MPQ
/// natif dans les intérieurs WMO (Ironforge, Gnomeregan...).
///
/// Référence WoWee (`src/rendering/terrain_manager.cpp`, ~L760-940) :
/// `wmoMatrix = T(pos) * Rz(rot.z) * Ry(rot.y) * Rx(rot.x)`,
/// `doodadLocal = T(doodad.position) * Quat(doodad.rotation) * S(doodad.scale)`,
/// `worldMatrix = wmoMatrix * doodadLocal`, sets chargés = `{0}` (toujours)
/// + `MODF.doodadSet` si différent de 0.
///
/// Simplification assumée et documentée : seul le LACET (yaw) du WMO est
/// composé avec la position locale du doodad -- ni le WMO ni le doodad ne
/// sont supposés avoir de tangage/roulis significatif en usage réel.
/// TSK-925 : `placement_rotation` compose desormais pitch/roll pour les M2
/// aussi ; les angles exportes ici (`to_euler`) sont donc appliques en entier.
///
/// Best-effort : un WMO root illisible/introuvable/invalide ne doit JAMAIS
/// faire échouer le chargement de la tuile -- log `warn!`, retourne une
/// liste vide.
pub(crate) fn expand_wmo_doodads(mpq_set: &MpqSet, wmo: &AdtWmoPlacement) -> Vec<AdtDoodadPlacement> {
    let Some(root_bytes) = read_mpq_file_lenient(mpq_set, &wmo.name) else {
        warn!("adt_loader: WMO '{}' introuvable dans les MPQ -- pas d'expansion de doodads internes", wmo.name);
        return Vec::new();
    };
    let root = match WmoRoot::parse(&root_bytes) {
        Ok(r) => r,
        Err(e) => {
            warn!("adt_loader: WMO '{}' illisible pour l'expansion des doodads internes -- {e}", wmo.name);
            return Vec::new();
        }
    };
    if root.doodad_sets.is_empty() {
        return Vec::new();
    }

    // Set 0 (par défaut, toujours inclus) + le set spécifique choisi par ce
    // placement MODF, s'il diffère -- même logique que WoWee (`doodadSet`).
    let mut set_indices = vec![0usize];
    let requested = wmo.doodad_set as usize;
    if requested > 0 && requested < root.doodad_sets.len() {
        set_indices.push(requested);
    }

    let wmo_trans = crate::coords::to_scene(wmo.position[0], wmo.position[1], wmo.position[2], 0.0, 0.0);
    let wmo_rot = crate::coords::placement_rotation(wmo.rotation, "wmo");
    let wmo_scale = if wmo.scale > 0.0 { wmo.scale } else { 1.0 };
    let wmo_transform = Transform {
        translation: wmo_trans,
        rotation: wmo_rot,
        scale: Vec3::splat(wmo_scale),
    };

    // Dedoublonnage par INDEX de doodad (comme WoWee, `loadedDoodadIndices`) : seules les
    // entrees partagees par deux sets qui se recouvrent sont ignorees. Dedoublonner par nom de
    // modele ne gardait qu'une instance par modele et par WMO (poteaux de panneau manquants).
    let mut seen_indices = std::collections::HashSet::new();
    let mut out = Vec::new();
    for &set_idx in &set_indices {
        let debut = root.doodad_sets[set_idx].start_index as usize;
        for (i, doodad) in root.get_doodads_for_set(set_idx).iter().enumerate() {
            if !seen_indices.insert(debut + i) {
                continue;
            }
            if doodad.model_path.is_empty() {
                continue;
            }

            let local_pt = Vec3::new(doodad.position[0], doodad.position[1], doodad.position[2]);
            let scene_pt = wmo_transform.transform_point(local_pt);
            let world_pos = [
                -scene_pt.z,
                -scene_pt.x,
                scene_pt.y,
            ];

            let doodad_quat = Quat::from_xyzw(
                doodad.rotation[0],
                doodad.rotation[1],
                doodad.rotation[2],
                doodad.rotation[3],
            )
            .normalize();
            // TSK-1062 : rotation complete du doodad (WMO puis doodad), rendue en degres de
            // placement par l'inverse exact de `placement_rotation`. L'ancienne conversion supposait
            // la formule « lacet seul » : colonnes de l'abbaye de Northshire couchees.
            let degres = crate::coords::degres_de_placement(wmo_rot * doodad_quat);

            out.push(AdtDoodadPlacement {
                name: doodad.model_path.clone(),
                name_id: 0,
                unique_id: 0,
                position: world_pos,
                rotation: degres,
                scale: doodad.scale * wmo_scale,
                flags: 0,
                wmo_unique_id: (wmo.unique_id != 0).then_some(wmo.unique_id),
            });
        }
    }
    out
}

/// Données complètes d'une tuile ADT chargée et convertie pour Quest3D
pub struct AdtLoadedData {
    pub terrain_mesh: Mesh,
    /// `None` au niveau grossier (TSK-913) : le terrain lointain n'a pas de collider.
    pub terrain_collider: Option<Collider>,
    pub mddf_placements: Vec<AdtDoodadPlacement>,
    pub modf_placements: Vec<AdtWmoPlacement>,
    /// TSK-316 : layers de textures de sol assemblés depuis les MPQ (`None`
    /// seulement pour les chemins de test sans `MpqSet`, cf.
    /// `load_adt_tile_from_set`).
    pub ground_layers: Option<NativeGroundLayers>,
    /// TSK-731 : végétation du sol semée par couche de terrain.
    pub ground_clutter: Vec<quest3d_monde::GroundClutterInstance>,
}

/// TSK-316 -- Résolution native d'une alpha map MCAL (64x64) x 16 chunks par tuile.
const CHUNK_ALPHA_PX: u32 = 64;
pub const ALPHA_CANVAS_SIZE: u32 = CHUNK_ALPHA_PX * 16;

/// Résout et décode une texture de tileset (`Tileset\...\....blp`) en RGBA8,
/// puis la redimensionne (plus proche voisin) en carré `ATLAS_TILE_SIZE`.
fn decode_atlas_texture(mpq_set: &MpqSet, path: &str) -> Option<Vec<u8>> {
    let candidates = [path.to_string(), path.replace('/', "\\"), path.replace('\\', "/")];
    let bytes = candidates.iter().find_map(|c| mpq_set.read(c))?;
    let (rgba, width, height) = quest3d_formats::blp::decode_blp(&bytes).ok()?;
    if width == 0 || height == 0 {
        return None;
    }
    if quest3d_plateforme::env::var_os("QUEST3D_DEBUG_SOL").is_some() {
        let moyenne = rgba.as_chunks::<4>().0.iter().map(|p| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2])).sum::<u64>() / (3 * (rgba.len() as u64 / 4).max(1));
        info!("[sol-debug] {path} : {width}x{height}, luminance moyenne {moyenne}");
    }
    Some(resize_nearest_rgba(&rgba, width, height, ATLAS_TILE_SIZE, ATLAS_TILE_SIZE))
}

/// Redimensionnement plus proche voisin d'un buffer RGBA8 -- suffisant pour
/// des textures de tileset déjà proches de la taille cible (le bake offline
/// utilise un rééchantillonnage bilinéaire, mais l'écart visuel est
/// négligeable pour ce cas d'usage).
fn resize_nearest_rgba(src: &[u8], src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Vec<u8> {
    let mut dst = vec![0u8; (dst_w * dst_h * 4) as usize];
    for dy in 0..dst_h {
        let sy = (dy * src_h / dst_h).min(src_h - 1);
        for dx in 0..dst_w {
            let sx = (dx * src_w / dst_w).min(src_w - 1);
            let src_off = ((sy * src_w + sx) * 4) as usize;
            let dst_off = ((dy * dst_w + dx) * 4) as usize;
            dst[dst_off..dst_off + 4].copy_from_slice(&src[src_off..src_off + 4]);
        }
    }
    dst
}

/// Construit les layers de textures de sol d'une tuile ADT depuis les MPQ
/// montés (TSK-316). `None` si la tuile ne référence aucune texture (MTEX
/// vide) -- l'appelant retombe alors sur le matériau uni historique.
pub fn build_native_ground_layers(mpq_set: &MpqSet, adt: &AdtTile) -> Option<NativeGroundLayers> {
    if adt.textures.is_empty() {
        return None;
    }

    // Ordre d'apparition des textures distinctes -> slot d'atlas (0-based),
    // identique à `atlas_slot`/`atlas_order` de `build_turtle_ground.py`.
    let mut atlas_order: Vec<u32> = Vec::new();
    let mut atlas_slot: HashMap<u32, u8> = HashMap::new();
    for chunk in &adt.chunks {
        for layer in &chunk.layers {
            atlas_slot.entry(layer.texture_id).or_insert_with(|| {
                let slot = atlas_order.len() as u8;
                atlas_order.push(layer.texture_id);
                slot
            });
        }
    }
    if atlas_order.is_empty() {
        return None;
    }

    let atlas_count = atlas_order.len() as u32;
    info!("adt_loader: atlas de sol : {atlas_count} texture(s) distincte(s) (hauteur {} px, limite GPU courante 16384)", atlas_count * ATLAS_TILE_SIZE);
    let slot_bytes = (ATLAS_TILE_SIZE * ATLAS_TILE_SIZE * 4) as usize;
    let mut atlas_rgba = vec![0u8; slot_bytes * atlas_count as usize];
    for (slot, &tex_idx) in atlas_order.iter().enumerate() {
        let Some(path) = adt.textures.get(tex_idx as usize) else {
            continue;
        };
        let rgba = decode_atlas_texture(mpq_set, path).unwrap_or_else(|| {
            warn!("adt_loader: texture de sol introuvable/illisible dans les MPQ : {path}");
            vec![200u8; slot_bytes]
        });
        let start = slot * slot_bytes;
        atlas_rgba[start..start + slot_bytes.min(rgba.len())].copy_from_slice(&rgba[..slot_bytes.min(rgba.len())]);
    }

    let mut chunk_layers = [[0u8; 4]; 256];
    let mut alpha_rgb = vec![0u8; (ALPHA_CANVAS_SIZE * ALPHA_CANVAS_SIZE * 3) as usize];
    for chunk in &adt.chunks {
        let ix = chunk.index_x as usize;
        let iy = chunk.index_y as usize;
        if ix >= 16 || iy >= 16 || chunk.layers.is_empty() {
            continue;
        }

        let mut idxs: Vec<u8> = chunk
            .layers
            .iter()
            .take(4)
            .map(|l| *atlas_slot.get(&l.texture_id).unwrap_or(&0))
            .collect();
        while idxs.len() < 4 {
            idxs.push(*idxs.last().unwrap());
        }
        chunk_layers[iy * 16 + ix] = [idxs[0], idxs[1], idxs[2], idxs[3]];

        // Correspond à `AdtTile::triangulate` : `tile_u = (index_x + u)/16`,
        // `tile_v = (index_y + v)/16`. En Blizzard MCAL, les octets 64x64 sont ordonnés
        // en scanline (row * 64 + col) correspondant aux axes UV (row -> Y/V, col -> X/U).
        let y0 = iy * CHUNK_ALPHA_PX as usize;
        let x0 = ix * CHUNK_ALPHA_PX as usize;
        for (channel, alpha_map) in chunk.alpha_maps.iter().take(3).enumerate() {
            for row in 0..CHUNK_ALPHA_PX as usize {
                for col in 0..CHUNK_ALPHA_PX as usize {
                    let value = alpha_map.get(row * CHUNK_ALPHA_PX as usize + col).copied().unwrap_or(0);
                    let px = (y0 + row) * ALPHA_CANVAS_SIZE as usize + (x0 + col);
                    alpha_rgb[px * 3 + channel] = value;
                }
            }
        }
    }

    Some(NativeGroundLayers {
        atlas_count,
        atlas_rgba,
        alpha_rgb,
        alpha_canvas_size: ALPHA_CANVAS_SIZE,
        chunk_layers,
        niveaux_d_eau: [quest3d_monde::SANS_EAU; 256],
    })
}

/// TSK-1415 : niveau d'eau de chaque chunk (`iy * 16 + ix`) pour le sable mouille des rives du
/// shader du terrain : le plus haut des liquides `water`/`ocean` du chunk (lave et slime exclus).
/// Un chunk sans eau voisin d'un chunk qui en a prend le niveau le plus haut de ses voisins (huit
/// directions) : la bande de rive deborde ainsi sur la berge qui tombe dans le chunk d'a cote, au
/// lieu d'etre coupee net au bord du chunk. Les autres restent `SANS_EAU` (aucun effet).
pub fn niveaux_d_eau_par_chunk(couches: &[quest3d_formats::adt_water::CoucheEau]) -> [f32; 256] {
    use quest3d_monde::SANS_EAU;
    let mut propres = [SANS_EAU; 256];
    for c in couches {
        if c.ix < 16 && c.iy < 16 && matches!(c.kind, "water" | "ocean") && c.height.is_finite() && c.mask != 0 {
            let k = c.iy * 16 + c.ix;
            propres[k] = propres[k].max(c.height);
        }
    }
    let mut niveaux = propres;
    for iy in 0..16i32 {
        for ix in 0..16i32 {
            if propres[(iy * 16 + ix) as usize] > SANS_EAU {
                continue;
            }
            let mut voisin = SANS_EAU;
            for (dx, dy) in [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
                let (x, y) = (ix + dx, iy + dy);
                if (0..16).contains(&x) && (0..16).contains(&y) {
                    voisin = voisin.max(propres[(y * 16 + x) as usize]);
                }
            }
            niveaux[(iy * 16 + ix) as usize] = voisin;
        }
    }
    niveaux
}

#[cfg(test)]
/// Parse et convertit les données binaires d'un fichier ADT en `AdtLoadedData`
pub fn parse_adt_loaded_data(
    adt_bytes: &[u8],
    tx: u32,
    ty: u32,
    origin_x: f32,
    origin_y: f32,
) -> Option<AdtLoadedData> {
    let adt = AdtTile::parse(adt_bytes).ok()?;
    Some(adt_tile_to_loaded_data(&adt, tx, ty, origin_x, origin_y, false))
}

/// TSK-913 : maillage et collider du terrain seuls, pour le niveau demande. Le collider n'existe
/// qu'au niveau fin.
pub fn maillage_du_terrain(adt: &AdtTile, tx: u32, ty: u32, origin_x: f32, origin_y: f32, grossier: bool) -> (Mesh, Option<Collider>) {
    // TSK-371 : `include_holes = false` -- respecte le masque officiel des trous
    // MCNK (`is_hole(r, c)`) pour déboucher proprement les entrées de grottes
    // et bâtiments WMO souterrains (ex. The Den dans la Vallée des Épreuves),
    // évitant qu'une butte de terrain solide ne traverse et bloque l'entrée.
    let terrain_mesh_data = adt.triangulate_niveau(tx as i32, ty as i32, origin_x, origin_y, false, grossier);

    let mut terrain_mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    terrain_mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, terrain_mesh_data.positions.clone());
    terrain_mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, terrain_mesh_data.normals);
    terrain_mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, terrain_mesh_data.uvs);
    // TSK-1386 : couleurs de sommet MCCV en Retail (WotLK et Cata inchanges).
    if crate::personnages_hd::retail_actif() && terrain_mesh_data.couleurs.len() == terrain_mesh_data.positions.len() {
        terrain_mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, terrain_mesh_data.couleurs);
    }
    terrain_mesh.insert_indices(Indices::U32(terrain_mesh_data.indices.clone()));

    let terrain_collider = (!grossier).then(|| {
        let verts: Vec<Vec3> = terrain_mesh_data.positions.iter().map(|p| Vec3::from_array(*p)).collect();
        let tris: Vec<[u32; 3]> = terrain_mesh_data.indices.as_chunks::<3>().0.iter().map(|c| [c[0], c[1], c[2]]).collect();
        Collider::trimesh(verts, tris)
    });
    (terrain_mesh, terrain_collider)
}

/// TSK-913 : relit l'ADT et ne reconstruit que son terrain au niveau demande (reclassement d'une
/// tuile deja posee). `tx`/`ty` en convention interne (`world_to_tile`), comme `load_tile`.
pub fn charger_le_terrain_seul(
    mpq_set: &MpqSet,
    continent: &str,
    tx: i32,
    ty: i32,
    origin_x: f32,
    origin_y: f32,
    grossier: bool,
) -> Option<(Mesh, Option<Collider>)> {
    let adt_bytes = read_adt_bytes(mpq_set, continent, ty as u32, tx as u32)?;
    let adt = AdtTile::parse_avec(&adt_bytes, grand_alpha_du_continent(mpq_set, continent)).ok()?;
    Some(maillage_du_terrain(&adt, tx as u32, ty as u32, origin_x, origin_y, grossier))
}

/// TSK-336 : variante de [`parse_adt_loaded_data`] prenant directement une
/// `AdtTile` déjà parsée (et, le cas échéant, déjà fusionnée avec ses
/// fichiers `_tex0`/`_obj0` scindés via `AdtTile::merge_split`) -- évite de
/// reparser les octets bruts une seconde fois côté appelant.
pub fn adt_tile_to_loaded_data(
    adt: &AdtTile,
    tx: u32,
    ty: u32,
    origin_x: f32,
    origin_y: f32,
    grossier: bool,
) -> AdtLoadedData {
    // 1-2. Mesh Bevy et collider trimesh Avian3D (collider au niveau fin seulement, TSK-913)
    let (terrain_mesh, terrain_collider) = maillage_du_terrain(adt, tx, ty, origin_x, origin_y, grossier);

    // 3. Extraction et résolution des placements MDDF (Doodads M2)
    let mddf_placements = adt
        .doodad_placements
        .iter()
        .map(|d| {
            let name = adt
                .doodad_names
                .get(d.name_id as usize)
                .cloned()
                .unwrap_or_default();
            let scale = if d.scale > 0 {
                d.scale as f32 / 1024.0
            } else {
                1.0
            };
            AdtDoodadPlacement {
                name,
                name_id: d.name_id,
                unique_id: d.unique_id,
                position: adt_placement_to_world(d.position),
                rotation: d.rotation,
                scale,
                flags: d.flags,
                wmo_unique_id: None,
            }
        })
        .collect();

    // 4. Extraction et résolution des placements MODF (Bâtiments WMO)
    let modf_placements = adt
        .wmo_placements
        .iter()
        .map(|w| {
            let name = adt
                .wmo_names
                .get(w.name_id as usize)
                .cloned()
                .unwrap_or_default();
            let scale = if w.scale > 0 {
                w.scale as f32 / 1024.0
            } else {
                1.0
            };
            AdtWmoPlacement {
                name,
                name_id: w.name_id,
                unique_id: w.unique_id,
                position: adt_placement_to_world(w.position),
                rotation: w.rotation,
                extent_lower: w.extent_lower,
                extent_upper: w.extent_upper,
                flags: w.flags,
                doodad_set: w.doodad_set,
                name_set: w.name_set,
                scale,
            }
        })
        .collect();

    AdtLoadedData {
        terrain_mesh,
        terrain_collider,
        mddf_placements,
        modf_placements,
        ground_layers: None,
        ground_clutter: Vec::new(),
    }
}

/// TSK-774 : les dossiers du bake d'Outreterre et de Norfendre s'appellent `wotlk/Expansion01` et
/// `wotlk/Northrend` ; dans les MPQ, le dossier et le prefixe du fichier sont `Expansion01` et
/// `Northrend`. Sans cette coupe, le chemin devenait `World\Maps\wotlk/Expansion01\wotlk/Expansion01_43_12.adt`
/// et aucune tuile ne se chargeait (monde absent a l'arrivee d'un elfe de sang).
pub fn nom_wdt_mpq(continent: &str) -> &str {
    continent.strip_prefix("wotlk/").unwrap_or(continent)
}

/// TSK-956 : le drapeau « grand alpha » du WDT du continent (`MPHD` 0x4 ou 0x80), lu une fois par
/// continent ; `None` sans WDT lisible (la taille des couches MCAL decide alors, comme avant).
pub fn grand_alpha_du_continent(mpq_set: &MpqSet, continent: &str) -> Option<bool> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, Option<bool>>>> = std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let nom = nom_wdt_mpq(continent).to_string();
    if let Some(v) = cache.lock().ok().and_then(|c| c.get(&nom).copied()) {
        return v;
    }
    let valeur = mpq_set
        .read(&format!(r"World\Maps\{nom}\{nom}.wdt"))
        .or_else(|| mpq_set.read(&format!("World/Maps/{nom}/{nom}.wdt")))
        .map(|octets| crate::wdt_instance::lire_wdt(&octets).drapeaux_mphd & 0x84 != 0);
    if let Ok(mut c) = cache.lock() {
        c.insert(nom, valeur);
    }
    valeur
}

#[cfg(test)]
/// Charge une tuile ADT depuis une archive MPQ unique (`MpqArchive`).
pub fn load_adt_tile(
    archive: &MpqArchive,
    continent: &str,
    tx: u32,
    ty: u32,
    origin_x: f32,
    origin_y: f32,
) -> Option<AdtLoadedData> {
    let continent = nom_wdt_mpq(continent);
    let filename1 = format!(r"World\Maps\{continent}\{continent}_{tx}_{ty}.adt");
    let filename2 = format!("World/Maps/{continent}/{continent}_{tx}_{ty}.adt");
    let filename3 = format!(r"world\maps\{continent}\{continent}_{tx}_{ty}.adt");
    let filename4 = format!("world/maps/{continent}/{continent}_{tx}_{ty}.adt");

    let adt_bytes = archive
        .read_file(&filename1)
        .ok()
        .flatten()
        .or_else(|| archive.read_file(&filename2).ok().flatten())
        .or_else(|| archive.read_file(&filename3).ok().flatten())
        .or_else(|| archive.read_file(&filename4).ok().flatten())?;

    parse_adt_loaded_data(&adt_bytes, tx, ty, origin_x, origin_y)
}

/// Résout et lit les octets bruts d'une tuile ADT depuis un `MpqSet`, en
/// essayant les variantes de chemin/casse connues. Partagé par
/// `load_adt_tile_from_set` (mesh + placements) et `zone_music` (lecture de
/// l'`area_id` seul, sans reconstruire le mesh).
pub fn read_adt_bytes(mpq_set: &MpqSet, continent: &str, tx: u32, ty: u32) -> Option<Vec<u8>> {
    let continent = nom_wdt_mpq(continent);
    // TSK-1353 : carte de remplacement de terrain (phase Cata) qui possede cette tuile.
    let base = continent;
    let continent = crate::phases_cata::dossier_de_la_tuile(base, tx, ty, |c| mpq_set.has_file(c));
    if continent != base {
        info!("[phases] tuile {base}_{tx}_{ty} lue dans la carte de remplacement {continent}");
    }
    let filename1 = format!(r"World\Maps\{continent}\{continent}_{tx}_{ty}.adt");
    let filename2 = format!("World/Maps/{continent}/{continent}_{tx}_{ty}.adt");
    let filename3 = format!(r"world\maps\{continent}\{continent}_{tx}_{ty}.adt");
    let filename4 = format!("world/maps/{continent}/{continent}_{tx}_{ty}.adt");

    let bytes = mpq_set
        .read(&filename1)
        .or_else(|| mpq_set.read(&filename2))
        .or_else(|| mpq_set.read(&filename3))
        .or_else(|| mpq_set.read(&filename4));

    if bytes.is_none() {
        // Échec silencieux auparavant : impossible de distinguer "tuile hors
        // monde" (normal, bord de continent) d'un continent dont les MPQ ne
        // sont tout simplement pas montés (ex. Azeroth/Eastern Kingdoms
        // absent des archives chargées alors que Kalimdor l'est) -- ce log
        // permet de trancher immédiatement à l'exécution.
        warn!(
            "adt_loader: introuvable dans les MPQ montés : {filename1} (continent={continent}, tx={tx}, ty={ty})"
        );
        crate::tiles_log::log_tile(&format!(
            "ADT-MISS continent={continent} tx={tx} ty={ty} file={filename1}"
        ));
    }
    bytes
}

/// TSK-336 : lit les octets bruts d'un fichier ADT scindé (`_tex0.adt` ou
/// `_obj0.adt`, format Cataclysm+/MoP -- cf. `AdtTile::is_split_root`),
/// en essayant les mêmes variantes de casse/séparateur que `read_adt_bytes`.
/// Retourne `None` silencieusement : absent sur les clients non scindés
/// (vanilla/WotLK), ce n'est pas une erreur.
fn read_adt_split_bytes(
    mpq_set: &MpqSet,
    continent: &str,
    tx: u32,
    ty: u32,
    suffix: &str,
) -> Option<Vec<u8>> {
    let continent = nom_wdt_mpq(continent);
    let continent = crate::phases_cata::dossier_de_la_tuile(continent, tx, ty, |c| mpq_set.has_file(c));
    let filename1 = format!(r"World\Maps\{continent}\{continent}_{tx}_{ty}{suffix}.adt");
    let filename2 = format!("World/Maps/{continent}/{continent}_{tx}_{ty}{suffix}.adt");
    let filename3 = format!(r"world\maps\{continent}\{continent}_{tx}_{ty}{suffix}.adt");
    let filename4 = format!("world/maps/{continent}/{continent}_{tx}_{ty}{suffix}.adt");

    mpq_set
        .read(&filename1)
        .or_else(|| mpq_set.read(&filename2))
        .or_else(|| mpq_set.read(&filename3))
        .or_else(|| mpq_set.read(&filename4))
}

/// Charge une tuile ADT depuis un ensemble d'archives MPQ prioritaires
/// (`MpqSet`). `tx`/`ty` sont dans l'ordre du nom de fichier réel Blizzard
/// (voir `read_adt_bytes`) ; pour le positionnement du mesh (`triangulate`,
/// cohérent avec `coords::world_to_tile`/`tile_center_world`), on ré-inverse
/// les deux composantes -- le nom de fichier et l'axe monde ne partagent pas
/// le même ordre.
pub fn load_adt_tile_from_set(
    mpq_set: &MpqSet,
    continent: &str,
    tx: u32,
    ty: u32,
    origin_x: f32,
    origin_y: f32,
) -> Option<AdtLoadedData> {
    let adt_bytes = read_adt_bytes(mpq_set, continent, tx, ty)?;
    load_adt_tile_from_bytes(mpq_set, &adt_bytes, continent, tx, ty, origin_x, origin_y, false).map(|(data, _)| data)
}

/// Coeur de [`load_adt_tile_from_set`] sur des octets deja lus : l'appelant qui a aussi besoin
/// de l'eau (MH2O) ou de l'`AdtTile` parsee les obtient sans relire ni reparser le fichier.
#[allow(clippy::too_many_arguments)] // TSK-1417 : signature conservee, la regrouper serait un refactor hors perimetre
pub fn load_adt_tile_from_bytes(
    mpq_set: &MpqSet,
    adt_bytes: &[u8],
    continent: &str,
    tx: u32,
    ty: u32,
    origin_x: f32,
    origin_y: f32,
    grossier: bool,
) -> Option<(AdtLoadedData, AdtTile)> {
    let mut adt = match AdtTile::parse_avec(adt_bytes, grand_alpha_du_continent(mpq_set, continent)) {
        Ok(adt) => adt,
        Err(_) => {
            warn!("adt_loader: tuile lue depuis les MPQ mais échec du parsing (continent={continent}, tx={tx}, ty={ty})");
            crate::tiles_log::log_tile(&format!(
                "ADT-PARSE-FAIL continent={continent} tx={tx} ty={ty}"
            ));
            return None;
        }
    };

    // TSK-336 : fichier root scindé (Cataclysm+/MoP) -- les couches de
    // textures et les placements d'objets sont dans des fichiers séparés,
    // absents des clients vanilla/WotLK (pas de régression sur ces derniers,
    // `merge_split` est un no-op si `tex0`/`obj0` sont `None`).
    if adt.is_split_root() {
        let tex0 = read_adt_split_bytes(mpq_set, continent, tx, ty, "_tex0")
            .and_then(|b| AdtTile::parse(&b).ok());
        let obj0 = read_adt_split_bytes(mpq_set, continent, tx, ty, "_obj0")
            .and_then(|b| AdtTile::parse(&b).ok());
        adt.merge_split(tex0.as_ref(), obj0.as_ref());
    }

    let mut loaded = adt_tile_to_loaded_data(&adt, ty, tx, origin_x, origin_y, grossier);

    // TSK-731 : `adt_tile_to_loaded_data` a trianguleé avec (ty, tx) inverses
    // (cf. l'appel ci-dessus) ; la meme paire sert ici pour retrouver le sol.
    // TSK-913 : pas de fouillis au niveau grossier (hors de `groundEffectDist` de toute facon).
    if let Some(tables) = crate::ground_clutter::tables(mpq_set).filter(|_| !grossier) {
        loaded.ground_clutter = crate::ground_clutter::semer(
            &adt, ty as i32, tx as i32, origin_x, origin_y, &tables, 1.0, // pleine densite : la CVar masque des tranches (ground_clutter)
        );
    }

    loaded.ground_layers = build_native_ground_layers(mpq_set, &adt);
    // TSK-1415 : niveaux d'eau par chunk pour le sable mouille (une eau illisible : aucun effet).
    if let Some(couches) = loaded.ground_layers.as_mut() {
        if let Ok(eau) = quest3d_formats::adt_water::parse_eau(adt_bytes) {
            couches.niveaux_d_eau = niveaux_d_eau_par_chunk(&eau);
        }
    }
    if loaded.ground_layers.is_none() {
        warn!("adt_loader: aucune texture de sol pour la tuile (continent={continent}, tx={tx}, ty={ty}) -- matériau uni de repli");
    }

    // TSK-319 (portage Quest3Debug, ex-TSK-006/DEC-013) : expansion
    // des doodads embarqués dans les WMO placés sur cette tuile
    // (MODS/MODD) -- best-effort, ne fait jamais échouer le
    // chargement de la tuile.
    let mut extra_doodads = Vec::new();
    for wmo in &loaded.modf_placements {
        extra_doodads.extend(expand_wmo_doodads(mpq_set, wmo));
    }
    if !extra_doodads.is_empty() {
        info!(
            "adt_loader: +{} doodads internes WMO expansés (continent={continent}, tx={tx}, ty={ty})",
            extra_doodads.len()
        );
        loaded.mddf_placements.extend(extra_doodads);
    }

    Some((loaded, adt))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// Régression : les positions MDDF/MODF stockées dans le fichier ADT ne
    /// sont pas directement des coordonnées monde WoW -- elles doivent être
    /// recentrées sur `ZEROPOINT` et permutées, cf. la référence WoWee
    /// (`adtToWorld`, `core/coordinates.hpp`).
    /// Régression : les positions MDDF/MODF stockées dans le fichier ADT ne
    /// sont pas directement des coordonnées monde WoW -- elles doivent être
    /// recentrées sur `ZEROPOINT` et permutées. TSK-319 (portage
    /// Quest3Debug, ex-TSK-007) : formule inversée par rapport à la lecture
    /// directe de WoWee -- validée empiriquement contre le bake (782/789
    /// placements appariés uniquement après cette permutation, 0 sans).
    #[test]
    fn test_adt_placement_to_world_matches_bake_convention() {
        const ZEROPOINT: f32 = 32.0 * crate::coords::ADT_TILE_YD;
        let raw = [100.0, 200.0, 50.0];
        let world = adt_placement_to_world(raw);
        assert_eq!(world, [ZEROPOINT - raw[2], ZEROPOINT - raw[0], raw[1]]);
    }

    /// Régression : le nom de fichier ADT réel de Blizzard
    /// (`Continent_{depuis_wy}_{depuis_wx}.adt`) inverse les deux composantes
    /// par rapport à `coords::world_to_tile`/`tile_center_world`
    /// (`Continent_{depuis_wx}_{depuis_wy}.adt`) -- bug découvert car il
    /// rendait le terrain/arbres/bâtiments quasi invisibles en mode `mpq`
    /// forcé (tuile quasi toujours introuvable), sans affecter le mode bake
    /// (fichiers nommés avec la même convention interne des deux côtés).
    /// `load_adt_tile_from_set` doit recevoir `tx`/`ty` dans l'ordre du nom
    /// de fichier réel (voir son ré-inversion interne pour le positionnement)
    /// -- les appelants (`world_source::MpqDataSource`) doivent donc inverser
    /// la sortie de `world_to_tile` avant de l'appeler.
    #[test]
    fn test_load_adt_tile_from_set_requires_real_filename_order() {
        let candidates = [
            quest3d_mpq::chemin_du_client_de_test(),
            &quest3d_mpq::wow("Data"),
        ];
        let Some(main_dir) = candidates.iter().map(Path::new).find(|p| p.est_dossier()) else {
            eprintln!("Répertoire Data introuvable, test ignoré");
            return;
        };
        let mut extra_dirs = Vec::new();
        for loc in &["enUS", "frFR", "deDE", "esES", "ruRU"] {
            let loc_dir = main_dir.join(loc);
            if loc_dir.est_dossier() {
                extra_dirs.push(loc_dir);
            }
        }
        let mpq_set = MpqSet::open(main_dir, &extra_dirs).expect("open MpqSet");

        // Position joueur réelle à Hurlevent (wx=-8800.0, wy=266.7) ; la
        // tuile réelle correspondante est `Azeroth_31_48.adt`.
        let (app_tx, app_ty) = crate::coords::world_to_tile(-8800.0, 266.7);
        assert!(
            !mpq_set.has_file(&format!(r"World\Maps\Azeroth\Azeroth_{app_tx}_{app_ty}.adt")),
            "l'ordre app (non-swappé) ne doit pas correspondre à un vrai nom de fichier ADT"
        );
        assert!(
            load_adt_tile_from_set(&mpq_set, "Azeroth", app_ty as u32, app_tx as u32, 0.0, 0.0).is_some(),
            "l'ordre swappé (nom de fichier réel) doit charger la tuile de Hurlevent"
        );
    }

    #[test]
    fn test_parse_adt_loaded_data_synthetic() {
        let mut data = Vec::new();

        // 1. MVER
        data.extend_from_slice(b"MVER");
        data.extend_from_slice(&4u32.to_le_bytes());
        data.extend_from_slice(&18u32.to_le_bytes());

        // 2. MTEX
        let tex_str = b"Tileset\\Elwynn\\ElwynnCobblestone.blp\0";
        data.extend_from_slice(b"MTEX");
        data.extend_from_slice(&(tex_str.len() as u32).to_le_bytes());
        data.extend_from_slice(tex_str);

        // 3. MMDX + MMID
        let doodad_str = b"World\\Generic\\Human\\Passive Doodads\\Barrels\\Barrel01.m2\0";
        data.extend_from_slice(b"MMDX");
        data.extend_from_slice(&(doodad_str.len() as u32).to_le_bytes());
        data.extend_from_slice(doodad_str);

        data.extend_from_slice(b"MMID");
        data.extend_from_slice(&4u32.to_le_bytes());
        data.extend_from_slice(&0u32.to_le_bytes());

        // 4. MDDF
        data.extend_from_slice(b"MDDF");
        data.extend_from_slice(&36u32.to_le_bytes());
        data.extend_from_slice(&0u32.to_le_bytes()); // name_id = 0
        data.extend_from_slice(&1001u32.to_le_bytes()); // unique_id = 1001
        data.extend_from_slice(&100.0f32.to_le_bytes()); // pos X
        data.extend_from_slice(&200.0f32.to_le_bytes()); // pos Y
        data.extend_from_slice(&50.0f32.to_le_bytes()); // pos Z
        data.extend_from_slice(&0.0f32.to_le_bytes()); // rot X
        data.extend_from_slice(&90.0f32.to_le_bytes()); // rot Y
        data.extend_from_slice(&0.0f32.to_le_bytes()); // rot Z
        data.extend_from_slice(&1024u16.to_le_bytes()); // scale = 1.0
        data.extend_from_slice(&0u16.to_le_bytes()); // flags

        // 5. MWMO + MWID
        let wmo_str = b"World\\wmo\\Azeroth\\Buildings\\Human_Inn\\Human_Inn.wmo\0";
        data.extend_from_slice(b"MWMO");
        data.extend_from_slice(&(wmo_str.len() as u32).to_le_bytes());
        data.extend_from_slice(wmo_str);

        data.extend_from_slice(b"MWID");
        data.extend_from_slice(&4u32.to_le_bytes());
        data.extend_from_slice(&0u32.to_le_bytes());

        // 6. MODF
        data.extend_from_slice(b"MODF");
        data.extend_from_slice(&64u32.to_le_bytes());
        data.extend_from_slice(&0u32.to_le_bytes()); // name_id
        data.extend_from_slice(&2001u32.to_le_bytes()); // unique_id
        data.extend_from_slice(&150.0f32.to_le_bytes()); // pos X
        data.extend_from_slice(&250.0f32.to_le_bytes()); // pos Y
        data.extend_from_slice(&60.0f32.to_le_bytes()); // pos Z
        data.extend_from_slice(&0.0f32.to_le_bytes()); // rot X
        data.extend_from_slice(&180.0f32.to_le_bytes()); // rot Y
        data.extend_from_slice(&0.0f32.to_le_bytes()); // rot Z
        data.extend_from_slice(&(-10.0f32).to_le_bytes()); // ext_lower X
        data.extend_from_slice(&(-10.0f32).to_le_bytes()); // ext_lower Y
        data.extend_from_slice(&0.0f32.to_le_bytes()); // ext_lower Z
        data.extend_from_slice(&10.0f32.to_le_bytes()); // ext_upper X
        data.extend_from_slice(&10.0f32.to_le_bytes()); // ext_upper Y
        data.extend_from_slice(&20.0f32.to_le_bytes()); // ext_upper Z
        data.extend_from_slice(&0u16.to_le_bytes()); // flags
        data.extend_from_slice(&0u16.to_le_bytes()); // doodad_set
        data.extend_from_slice(&0u16.to_le_bytes()); // name_set
        data.extend_from_slice(&1024u16.to_le_bytes()); // scale

        // 7. MCNK chunk synthétique
        let mut mcnk_body = vec![0u8; 128]; // En-tête MCNK
        mcnk_body[0..4].copy_from_slice(&0u32.to_le_bytes());
        mcnk_body[4..8].copy_from_slice(&0u32.to_le_bytes());
        mcnk_body[8..12].copy_from_slice(&0u32.to_le_bytes());
        mcnk_body[12..16].copy_from_slice(&1u32.to_le_bytes());
        mcnk_body[20..24].copy_from_slice(&128u32.to_le_bytes()); // ofs_mcvt
        mcnk_body[24..28].copy_from_slice(&(128 + 8 + 580u32).to_le_bytes()); // ofs_mcnr
        mcnk_body[28..32].copy_from_slice(&(128 + 8 + 580 + 8 + 448u32).to_le_bytes()); // ofs_mcly
        mcnk_body[104..108].copy_from_slice(&200.0f32.to_le_bytes());
        mcnk_body[108..112].copy_from_slice(&100.0f32.to_le_bytes());
        mcnk_body[112..116].copy_from_slice(&42.0f32.to_le_bytes());

        // Sous-chunk MCVT
        mcnk_body.extend_from_slice(b"MCVT");
        mcnk_body.extend_from_slice(&580u32.to_le_bytes());
        for i in 0..145 {
            mcnk_body.extend_from_slice(&(i as f32 * 0.1).to_le_bytes());
        }

        // Sous-chunk MCNR
        mcnk_body.extend_from_slice(b"MCNR");
        mcnk_body.extend_from_slice(&448u32.to_le_bytes());
        for _ in 0..145 {
            mcnk_body.extend_from_slice(&[0u8, 0u8, 127u8]);
        }
        mcnk_body.extend_from_slice(&[0u8; 13]);

        // Sous-chunk MCLY
        mcnk_body.extend_from_slice(b"MCLY");
        mcnk_body.extend_from_slice(&16u32.to_le_bytes());
        mcnk_body.extend_from_slice(&0u32.to_le_bytes());
        mcnk_body.extend_from_slice(&0u32.to_le_bytes());
        mcnk_body.extend_from_slice(&0u32.to_le_bytes());
        mcnk_body.extend_from_slice(&0u32.to_le_bytes());

        data.extend_from_slice(b"MCNK");
        data.extend_from_slice(&(mcnk_body.len() as u32).to_le_bytes());
        data.extend_from_slice(&mcnk_body);

        let loaded = parse_adt_loaded_data(&data, 32, 49, 0.0, 0.0)
            .expect("Parsing ADT synthétique doit réussir");

        // Vérification du maillage
        assert_eq!(loaded.terrain_mesh.count_vertices(), 145);
        assert!(loaded.terrain_mesh.indices().is_some());
        assert_eq!(loaded.terrain_mesh.indices().unwrap().len(), 768);

        // Vérification des placements MDDF
        assert_eq!(loaded.mddf_placements.len(), 1);
        let mddf = &loaded.mddf_placements[0];
        assert_eq!(mddf.unique_id, 1001);
        assert_eq!(mddf.name, "World\\Generic\\Human\\Passive Doodads\\Barrels\\Barrel01.m2");
        assert_eq!(mddf.position, adt_placement_to_world([100.0, 200.0, 50.0]));
        assert_eq!(mddf.rotation, [0.0, 90.0, 0.0]);
        assert_eq!(mddf.scale, 1.0);

        let p_mddf = mddf.to_placement();
        assert_eq!(p_mddf.kind, "m2");
        assert_eq!(p_mddf.model, mddf.name);
        assert_eq!(p_mddf.scale, 1.0);

        // Vérification des placements MODF
        assert_eq!(loaded.modf_placements.len(), 1);
        let modf = &loaded.modf_placements[0];
        assert_eq!(modf.unique_id, 2001);
        assert_eq!(modf.name, "World\\wmo\\Azeroth\\Buildings\\Human_Inn\\Human_Inn.wmo");
        assert_eq!(modf.position, adt_placement_to_world([150.0, 250.0, 60.0]));
        assert_eq!(modf.rotation, [0.0, 180.0, 0.0]);
        assert_eq!(modf.extent_lower, [-10.0, -10.0, 0.0]);
        assert_eq!(modf.extent_upper, [10.0, 10.0, 20.0]);
        assert_eq!(modf.scale, 1.0);

        let p_modf = modf.to_placement();
        assert_eq!(p_modf.kind, "wmo");
        assert_eq!(p_modf.model, modf.name);
    }

    #[test]
    fn test_load_real_wotlk_adt_via_mpq_set() {
        let wotlk_data = quest3d_mpq::chemin_du_client_de_test();
        let wotlk_enus = quest3d_mpq::chemin_enus_du_client_de_test();

        if !Path::new(wotlk_data).existe() {
            eprintln!("Dossier WotLK non trouvé sur ce poste, test ignoré");
            return;
        }

        let mpq_set = MpqSet::open(wotlk_data, &[wotlk_enus]).expect("Ouverture MpqSet WotLK");
        assert!(mpq_set.archive_count() > 0);

        // Test de chargement de la tuile Azeroth 32 49 (Goldshire / Elwynn)
        let loaded = load_adt_tile_from_set(&mpq_set, "Azeroth", 32, 49, 0.0, 0.0);
        assert!(loaded.is_some(), "La tuile Azeroth_32_49.adt doit être chargée");

        let data = loaded.unwrap();
        assert_eq!(data.terrain_mesh.count_vertices(), 256 * 145);
        assert!(!data.mddf_placements.is_empty(), "La forêt d'Elwynn doit contenir des doodads");
        println!(
            "Tuile Azeroth_32_49 chargée : {} sommets, {} doodads MDDF, {} bâtiments MODF",
            data.terrain_mesh.count_vertices(),
            data.mddf_placements.len(),
            data.modf_placements.len()
        );

        // Inspection des chunks de Northshire (Azeroth_32_48)
        if let Some(bytes) = read_adt_bytes(&mpq_set, "Azeroth", 32, 48) {
            let adt = AdtTile::parse(&bytes).unwrap();
            println!("Textures in Azeroth_32_48 (count={}): {:?}", adt.textures.len(), adt.textures);
            for (i, c) in adt.chunks.iter().enumerate().take(8) {
                println!("Chunk #{i}: index_x={}, index_y={}, pos={:?}, layers_count={}", c.index_x, c.index_y, c.position, c.layers.len());
                for l in &c.layers {
                    println!("  Layer: tex_id={}, flags=0x{:X}", l.texture_id, l.flags);
                }
            }
        }
    }

    /// TSK-319 (portage Quest3Debug, ex-TSK-006) : régression -- les doodads
    /// embarqués dans le doodad set des WMO (MODS/MODD) doivent être expansés
    /// dans `mddf_placements` en plus du MDDF brut de la tuile, sur une tuile
    /// connue pour contenir un bâtiment WMO habité (Ironforge, tuile Azeroth
    /// 40_33).
    #[test]
    fn test_load_adt_tile_expands_wmo_internal_doodads() {
        let wotlk_data = quest3d_mpq::chemin_du_client_de_test();
        let wotlk_enus = quest3d_mpq::chemin_enus_du_client_de_test();
        if !Path::new(wotlk_data).existe() {
            eprintln!("Dossier WotLK non trouvé sur ce poste, test ignoré");
            return;
        }
        let mpq_set = MpqSet::open(wotlk_data, &[wotlk_enus]).expect("Ouverture MpqSet WotLK");

        let loaded = load_adt_tile_from_set(&mpq_set, "Azeroth", 40, 33, 0.0, 0.0);
        let Some(data) = loaded else {
            eprintln!("Tuile Azeroth_40_33 introuvable sur ce client, test ignoré");
            return;
        };
        assert!(
            !data.modf_placements.is_empty(),
            "la tuile doit contenir au moins un placement WMO (Ironforge)"
        );
        println!(
            "Tuile Azeroth_40_33 : {} doodads MDDF (dont expansion WMO), {} WMO",
            data.mddf_placements.len(),
            data.modf_placements.len()
        );
        for d in &data.mddf_placements {
            assert!(!d.name.is_empty(), "modèle de doodad vide");
            assert!(
                d.position.iter().all(|c| c.is_finite()),
                "position non finie pour {}",
                d.name
            );
        }
    }

    /// TSK-767 : un WMO peut porter plusieurs instances du meme modele (poteaux de panneau de
    /// Hurlevent) ; l'expansion doit les garder toutes, pas une seule par nom de modele.
    #[test]
    fn test_expand_wmo_doodads_garde_toutes_les_instances_d_un_modele() {
        let wotlk_data = quest3d_mpq::chemin_du_client_de_test();
        let wotlk_enus = quest3d_mpq::chemin_enus_du_client_de_test();
        if !Path::new(wotlk_data).existe() {
            eprintln!("Dossier WotLK non trouvé sur ce poste, test ignoré");
            return;
        }
        let mpq_set = MpqSet::open(wotlk_data, &[wotlk_enus]).expect("Ouverture MpqSet WotLK");
        let Some(data) = load_adt_tile_from_set(&mpq_set, "Azeroth", 48, 30, 0.0, 0.0) else {
            eprintln!("Tuile Azeroth (48,30) introuvable sur ce client, test ignoré");
            return;
        };
        let mut verifies = 0;
        for w in &data.modf_placements {
            let Some(bytes) = read_mpq_file_lenient(&mpq_set, &w.name) else { continue };
            let Ok(root) = WmoRoot::parse(&bytes) else { continue };
            let mut sets = vec![0usize];
            if (w.doodad_set as usize) > 0 && (w.doodad_set as usize) < root.doodad_sets.len() {
                sets.push(w.doodad_set as usize);
            }
            let mut indices = std::collections::HashSet::new();
            for &si in sets.iter().filter(|&&si| si < root.doodad_sets.len()) {
                let debut = root.doodad_sets[si].start_index as usize;
                for (i, d) in root.get_doodads_for_set(si).iter().enumerate() {
                    if !d.model_path.is_empty() {
                        indices.insert(debut + i);
                    }
                }
            }
            assert_eq!(expand_wmo_doodads(&mpq_set, w).len(), indices.len(), "WMO {}", w.name);
            verifies += 1;
        }
        assert!(verifies > 0, "au moins un WMO attendu sur la tuile de Hurlevent");
    }

    /// TSK-319 (portage Quest3Debug, ex-TSK-007) : régression -- les
    /// placements MDDF/MODF doivent suivre la MÊME convention d'axes (X,Y)
    /// que le bake, sinon les objets se retrouvent à des coordonnées
    /// transposées (invisibles en pratique, hors de la tuile visible).
    /// Ironforge/Dun Morogh a une signature géographique nette (X très
    /// négatif, Y modeste) qui permet une régression simple.
    #[test]
    fn test_load_adt_tile_placement_axes_match_bake_convention() {
        let wotlk_data = quest3d_mpq::chemin_du_client_de_test();
        let wotlk_enus = quest3d_mpq::chemin_enus_du_client_de_test();
        if !Path::new(wotlk_data).existe() {
            eprintln!("Dossier WotLK non trouvé sur ce poste, test ignoré");
            return;
        }
        let mpq_set = MpqSet::open(wotlk_data, &[wotlk_enus]).expect("Ouverture MpqSet WotLK");

        let loaded = load_adt_tile_from_set(&mpq_set, "Azeroth", 32, 41, 0.0, 0.0);
        let Some(data) = loaded else {
            eprintln!("Tuile Azeroth (41,32) introuvable sur ce client, test ignoré");
            return;
        };
        let tree = data
            .mddf_placements
            .iter()
            .find(|d| d.name.to_ascii_lowercase().contains("tree"))
            .expect("au moins un arbre attendu sur cette tuile (Ironforge/Dun Morogh)");
        assert!(
            tree.position[0] < -3000.0,
            "X attendu très négatif (Ironforge/Dun Morogh), obtenu {} -- la permutation X<->Y a-t-elle régressé ?",
            tree.position[0]
        );
        assert!(
            tree.position[1] > -1000.0 && tree.position[1] < 200.0,
            "Y attendu modeste, obtenu {} -- la permutation X<->Y a-t-elle régressé ?",
            tree.position[1]
        );
    }

    #[test]
    fn test_load_adt_tile_from_single_archive() {
        let world_mpq_path = format!("{}/common.mpq", quest3d_mpq::chemin_du_client_de_test());
        let alt_mpq_path = format!("{}/patch.mpq", quest3d_mpq::chemin_du_client_de_test());
        let target_path = if Path::new(&world_mpq_path).existe() {
            world_mpq_path
        } else if Path::new(&alt_mpq_path).existe() {
            alt_mpq_path
        } else {
            return;
        };

        if let Ok(archive) = MpqArchive::open(target_path) {
            // Tentative de chargement si l'archive contient une tuile (ex: Azeroth 32 49 ou Kalimdor 32 32)
            if let Some(loaded) = load_adt_tile(&archive, "Azeroth", 32, 49, 0.0, 0.0)
                .or_else(|| load_adt_tile(&archive, "Kalimdor", 32, 32, 0.0, 0.0))
            {
                assert_eq!(loaded.terrain_mesh.count_vertices(), 256 * 145);
            }
        }
    }

    /// TSK-336 : chargement via le pipeline réel `load_adt_tile_from_set`
    /// (donc `MpqSet` multi-archives, fusion split-ADT `_tex0`/`_obj0` ET
    /// `build_native_ground_layers`/expansion WMO) sur une tuile MoP réelle
    /// -- validation la plus proche des critères de sortie du ticket
    /// (`--data-source mpq` sur le client MoP) sans lancer l'app Bevy.
    #[test]
    fn test_load_real_mop_split_adt_via_mpq_set() {
        let mop_data = &quest3d_mpq::wow("clients/mop - 5");

        if !Path::new(mop_data).existe() {
            eprintln!("Dossier MoP non trouvé sur ce poste, test ignoré");
            return;
        }

        let mpq_set = MpqSet::open(mop_data, &[] as &[&str]).expect("Ouverture MpqSet MoP");
        assert!(mpq_set.archive_count() > 0);

        let loaded = load_adt_tile_from_set(&mpq_set, "OrgrimmarGunshipPandariaStart", 42, 28, 0.0, 0.0);
        assert!(
            loaded.is_some(),
            "La tuile scindée OrgrimmarGunshipPandariaStart_42_28 (root+_tex0+_obj0) doit se charger sans crash"
        );

        let data = loaded.unwrap();
        assert_eq!(data.terrain_mesh.count_vertices(), 256 * 145);
        assert!(
            data.ground_layers.is_some(),
            "La fusion _tex0 doit fournir des couches de texture de sol natives"
        );
    }

    #[cfg(feature = "cata")]
    /// TSK-1222 E3 : tuiles 4.4 (Cataclysm Classic) par le pipeline reel, depuis le CASC seul. Saute sans
    /// `QUEST3D_CASC_CLIENT`. Elwynn (Comte-de-l'Or) et Sombrivage (refait par Cataclysm).
    #[test]
    fn tsk1222_tuiles_cata_depuis_le_casc() {
        let Some(casc) = quest3d_donnees_cata::client_cata_de_test() else { return };
        let set = quest3d_donnees_cata::ouvrir(Path::new(&casc)).expect("CASC");
        for (continent, x, y, lieu) in [("Azeroth", -9460.0f32, 60.0f32, "Comte-de-l'Or"), ("Kalimdor", 6400.0, 450.0, "Sombrivage")] {
            let (tx, ty) = crate::coords::world_to_tile(x, y);
            let (tx, ty) = (tx as u32, ty as u32);
            let data = load_adt_tile_from_set(&set, continent, tx, ty, 0.0, 0.0)
                .or_else(|| load_adt_tile_from_set(&set, continent, ty, tx, 0.0, 0.0))
                .unwrap_or_else(|| panic!("{lieu} ({continent} {tx}_{ty}) : tuile illisible"));
            let manquants_m2: Vec<_> = data.mddf_placements.iter().map(|d| d.name.clone()).filter(|n| !set.has_file(n)).collect();
            let manquants_wmo: Vec<_> = data.modf_placements.iter().map(|w| w.name.clone()).filter(|n| !set.has_file(n)).collect();
            println!(
                "{lieu} {continent} ({tx},{ty}) : {} sommets, couches de sol {}, {} doodads ({} introuvables, ex. {:?}), {} WMO ({} introuvables, ex. {:?})",
                data.terrain_mesh.count_vertices(),
                data.ground_layers.is_some(),
                data.mddf_placements.len(),
                manquants_m2.len(),
                manquants_m2.iter().take(3).collect::<Vec<_>>(),
                data.modf_placements.len(),
                manquants_wmo.len(),
                manquants_wmo.iter().take(3).collect::<Vec<_>>(),
            );
            assert_eq!(data.terrain_mesh.count_vertices(), 256 * 145, "{lieu} : maillage");
            assert!(data.ground_layers.is_some(), "{lieu} : textures de sol");
            assert!(!data.mddf_placements.is_empty(), "{lieu} : aucun doodad");
            assert!(manquants_m2.is_empty() && manquants_wmo.is_empty(), "{lieu} : modeles non resolus");
        }
    }

    #[test]
    fn test_inspect_shadowglen_models() {
        let wotlk_data = quest3d_mpq::chemin_du_client_de_test();
        let wotlk_enus = quest3d_mpq::chemin_enus_du_client_de_test();
        if !Path::new(wotlk_data).existe() {
            return;
        }
        let mpq_set = MpqSet::open(wotlk_data, &[wotlk_enus]).expect("Ouverture MpqSet WotLK");
        let (tile_x, tile_y) = crate::coords::world_to_tile(10300.0, 770.0);
        println!("Shadowglen coords (10300, 770) map to tile ({tile_x}, {tile_y})");

        let loaded = load_adt_tile_from_set(&mpq_set, "Kalimdor", 30, 12, 0.0, 0.0)
            .or_else(|| load_adt_tile_from_set(&mpq_set, "Kalimdor", 12, 30, 0.0, 0.0));
        if let Some(data) = loaded {
            println!("Kalimdor Shadowglen WMO placements (count={}):", data.modf_placements.len());
            for wmo in &data.modf_placements {
                println!("  WMO: {} at {:?}", wmo.name, wmo.position);
            }
            println!("Kalimdor Shadowglen Doodad placements sample (count={}):", data.mddf_placements.len());
            for d in data.mddf_placements.iter().filter(|d| !d.name.to_ascii_lowercase().contains("tree")).take(25) {
                println!("  Doodad: {} at {:?}", d.name, d.position);
            }
        }
    }

    /// Diagnostic (ignore) : decors rares du client 4.4 (`QUEST3D_CASC_CLIENT`) poses haut au-dessus de la place de la
    /// Cathedrale de Hurlevent (dragon vu « pose dans le vide », 2026-11-24).
    #[cfg(feature = "cata")]
    #[test]
    #[ignore]
    fn diagnostic_dragon_de_hurlevent() {
        let Ok(dir) = quest3d_plateforme::env::var("QUEST3D_CASC_CLIENT") else { return };
        let set = quest3d_donnees_cata::ouvrir(Path::new(&dir)).expect("CASC");
        let (cx, cy) = crate::coords::world_to_tile(-8540.0, 850.0);
        let mut tuiles = Vec::new();
        for dx in -1i32..=1 {
            for dy in -1i32..=1 {
                tuiles.push(((cx + dx) as u32, (cy + dy) as u32));
            }
        }
        for (tx, ty) in tuiles {
            let Some(l) = load_adt_tile_from_set(&set, "Azeroth", tx, ty, 0.0, 0.0).or_else(|| load_adt_tile_from_set(&set, "Azeroth", ty, tx, 0.0, 0.0)) else { println!("tuile ({tx},{ty}) absente"); continue };
            // Modeles poses a moins de 300 m du Quartier des Mages, a plus de 115 m d'altitude (sol : ~97 m) : rares
            // d'abord (un dragon decoratif est seul de son espece).
            let mut compte: std::collections::HashMap<&str, Vec<[f32; 3]>> = Default::default();
            // Decors internes des WMO (jeux de doodads), absents du MDDF de la tuile.
            let internes: Vec<AdtDoodadPlacement> = l.modf_placements.iter().flat_map(|w| expand_wmo_doodads(&set, w)).collect();
            println!("({tx},{ty}) {} WMO, {} decors internes", l.modf_placements.len(), internes.len());
            for d in l.mddf_placements.iter().chain(internes.iter()) {
                if d.position[2] > 150.0 {
                    compte.entry(d.name.as_str()).or_default().push(d.position);
                }
            }
            let mut v: Vec<_> = compte.into_iter().collect();
            v.sort_by_key(|(_, p)| p.len());
            // Nom interne du M2 (`MD20` : longueur en 0x08, decalage en 0x0C ; `MD21` l'enveloppe de 8 octets).
            let nom_interne = |n: &str| -> String {
                let Some(o) = set.read(n) else { return "?".into() };
                let b = if o.starts_with(b"MD21") { &o[8..] } else { &o[..] };
                if b.len() < 16 { return "?".into() }
                let l = u32::from_le_bytes(b[8..12].try_into().unwrap()) as usize;
                let d = u32::from_le_bytes(b[12..16].try_into().unwrap()) as usize;
                b.get(d..d + l).map(|x| String::from_utf8_lossy(x).trim_end_matches('\0').to_string()).unwrap_or_else(|| "?".into())
            };
            for (n, p) in v.iter().filter(|(_, p)| p.len() <= 6) {
                println!("({tx},{ty}) {n} [{}] x{} ex. {:?}", nom_interne(n), p.len(), p[0]);
                let _ = &l;
            }
        }
    }

    /// TSK-1062 -- diagnostic (ignore) : modeles poses autour de l'entree de l'abbaye de Northshire.
    #[test]
    #[ignore]
    fn tsk1062_diagnostic_entree_de_l_abbaye() {
        let Ok(dir) = quest3d_plateforme::env::var("QUEST3D_MPQ_CLIENT") else { return };
        let main_dir = Path::new(&dir);
        let enus = main_dir.join("enUS");
        let extra: Vec<&Path> = if enus.est_dossier() { vec![enus.as_path()] } else { vec![] };
        let mpq_set = MpqSet::open(main_dir, &extra).expect("open MpqSet");
        for (tx, ty) in [(32u32, 48u32), (48, 32)] {
            let Some(l) = load_adt_tile_from_set(&mpq_set, "Azeroth", tx, ty, 0.0, 0.0) else { continue };
            println!("== tuile ({tx},{ty})");
            for w in &l.modf_placements {
                if (w.position[0] + 8900.0).abs() < 150.0 && (w.position[1] + 150.0).abs() < 150.0 {
                    println!("MODF {} pos {:?} rot {:?} set {}", w.name, w.position, w.rotation, w.doodad_set);
                }
            }
            for d in &l.mddf_placements {
                let dx = d.position[0] + 8925.0;
                let dy = d.position[1] + 150.0;
                let n = d.name.to_uppercase();
                if dx.abs() < 70.0 && dy.abs() < 70.0 && !n.contains("TREE") && !n.contains("BUSH") && !n.contains("GRASS") {
                    println!("{} {} pos [{:.1},{:.1},{:.1}] rot [{:.1},{:.1},{:.1}] wmo {:?}", if d.wmo_unique_id.is_some() { "WMO-D" } else { "MDDF " }, d.name, d.position[0], d.position[1], d.position[2], d.rotation[0], d.rotation[1], d.rotation[2], d.wmo_unique_id);
                }
            }
        }
    }

    /// TSK-764 -- diagnostic (ignoré) : quels placements de la tuile (30, 31) d'Azeroth
    /// portent un modèle « dôme » ? Le journal d'une session réelle montre
    /// `DALARAN_CRATERDOME.M2` chargé pendant le chargement de cette tuile (Silverpine).
    /// Usage : QUEST3D_MPQ_CLIENT=... cargo test --bin quest3d tsk764_diagnostic -- --ignored --nocapture
    #[test]
    #[ignore]
    fn tsk764_diagnostic_des_placements_de_la_tuile_du_dome() {
        let Ok(dir) = quest3d_plateforme::env::var("QUEST3D_MPQ_CLIENT") else { return };
        let main_dir = Path::new(&dir);
        let enus = main_dir.join("enUS");
        let extra: Vec<&Path> = if enus.est_dossier() { vec![enus.as_path()] } else { vec![] };
        let mpq_set = MpqSet::open(main_dir, &extra).expect("open MpqSet");
        for (tx, ty) in [(30u32, 48u32), (31, 48), (30, 49), (29, 48), (30, 47), (31, 49)] {
            let Some(adt_bytes) = read_adt_bytes(&mpq_set, "Azeroth", tx, ty) else {
                println!("tuile ({tx},{ty}) absente");
                continue;
            };
            let adt = AdtTile::parse(&adt_bytes).expect("parse");
            println!("== tuile ({tx},{ty}) : {} MDDF, {} noms MMDX", adt.doodad_placements.len(), adt.doodad_names.len());
            for d in &adt.doodad_placements {
                let nom = adt.doodad_names.get(d.name_id as usize).cloned().unwrap_or_default();
                let up = nom.to_uppercase();
                if up.contains("DOME") || up.contains("DALARAN") || up.contains("CRATER") {
                    println!("MDDF suspect : '{nom}' name_id={} scale={} pos={:?}", d.name_id, d.scale, d.position);
                }
            }
            if let Some(l) = load_adt_tile_from_set(&mpq_set, "Azeroth", tx, ty, 0.0, 0.0) {
                println!("total placements apres expansion WMO : {} (MODF {})", l.mddf_placements.len(), l.modf_placements.len());
                let xs: Vec<f32> = l.mddf_placements.iter().map(|d| d.position[0]).collect();
                let ys: Vec<f32> = l.mddf_placements.iter().map(|d| d.position[1]).collect();
                let mn = |v: &[f32]| v.iter().cloned().fold(f32::MAX, f32::min);
                let mx = |v: &[f32]| v.iter().cloned().fold(f32::MIN, f32::max);
                println!("etendue des placements (monde) : x {:.0}..{:.0}, y {:.0}..{:.0}", mn(&xs), mx(&xs), mn(&ys), mx(&ys));
                for d in &l.mddf_placements {
                    let up = d.name.to_uppercase();
                    if up.contains("DOME") {
                        println!("dome : position monde = {:?}", d.position);
                    }
                    if up.contains("DOME") || up.contains("DALARAN") || up.contains("CRATER") {
                        println!("apres expansion : '{}' name_id={} scale={} flags={}", d.name, d.name_id, d.scale, d.flags);
                    }
                }
                for w in &l.modf_placements {
                    println!("WMO : '{}' set={}", w.name, w.doodad_set);
                }
            }
        }
    }

    /// TSK-767 C01 -- profil (ignoré) : durée de chaque phase du chargement d'une tuile, à froid
    /// (1re passe : pagination du disque) puis à chaud (2e passe : calcul seul), puis lecture et
    /// parse des modèles M2 distincts de la tuile.
    /// Usage : QUEST3D_MPQ_CLIENT=... cargo test --release --bin quest3d tsk767_profil -- --ignored --nocapture
    #[test]
    #[ignore]
    fn tsk767_profil_du_chargement_d_une_tuile() {
        use quest3d_plateforme::time::Instant;
        let Ok(dir) = quest3d_plateforme::env::var("QUEST3D_MPQ_CLIENT") else { return };
        let main_dir = Path::new(&dir);
        let enus = main_dir.join("enUS");
        let extra: Vec<&Path> = if enus.est_dossier() { vec![enus.as_path()] } else { vec![] };
        let t = Instant::now();
        let mpq_set = MpqSet::open(main_dir, &extra).expect("open MpqSet");
        println!("ouverture MpqSet : {:?}", t.elapsed());
        for (tx, ty) in [(30u32, 31u32), (31, 30), (32, 30)] {
            for passe in ["froid", "chaud"] {
                let t0 = Instant::now();
                let Some(bytes) = read_adt_bytes(&mpq_set, "Azeroth", tx, ty) else { println!("({tx},{ty}) absente"); break };
                let t_lecture = t0.elapsed();
                let t1 = Instant::now();
                let adt = AdtTile::parse(&bytes).expect("parse");
                let t_parse = t1.elapsed();
                let t2 = Instant::now();
                let loaded = adt_tile_to_loaded_data(&adt, ty, tx, 0.0, 0.0, false);
                let t_donnees = t2.elapsed();
                let t3 = Instant::now();
                let tables = crate::ground_clutter::tables(&mpq_set);
                let t_tables = t3.elapsed();
                let t4 = Instant::now();
                let n_touffes = tables
                    .as_ref()
                    .map(|tb| crate::ground_clutter::semer(&adt, ty as i32, tx as i32, 0.0, 0.0, tb, 1.0).len())
                    .unwrap_or(0);
                let t_clutter = t4.elapsed();
                let t5 = Instant::now();
                let couches = build_native_ground_layers(&mpq_set, &adt);
                let t_couches = t5.elapsed();
                let t6 = Instant::now();
                let n_wmo: usize = loaded.modf_placements.iter().map(|w| expand_wmo_doodads(&mpq_set, w).len()).sum();
                let t_wmo = t6.elapsed();
                println!(
                    "({tx},{ty}) {passe:5} : lecture {t_lecture:?} | parse {t_parse:?} | donnees {t_donnees:?} | tables sol {t_tables:?} | touffes({n_touffes}) {t_clutter:?} | couches sol({}) {t_couches:?} | doodads WMO({n_wmo}) {t_wmo:?}",
                    couches.is_some()
                );
            }
            // Modèles M2 distincts de la tuile : lecture du fichier, parse, géométrie.
            let bytes = read_adt_bytes(&mpq_set, "Azeroth", tx, ty).unwrap();
            let adt = AdtTile::parse(&bytes).unwrap();
            let mut noms: Vec<String> = adt.doodad_names.clone();
            noms.sort();
            noms.dedup();
            for passe in ["froid", "chaud"] {
                let (mut lec, mut parse, mut geo, mut octets, mut n) = (quest3d_plateforme::time::Duration::ZERO, quest3d_plateforme::time::Duration::ZERO, quest3d_plateforme::time::Duration::ZERO, 0usize, 0usize);
                for nom in &noms {
                    let chemin = nom.replace(".mdx", ".m2").replace(".MDX", ".M2");
                    let a = Instant::now();
                    let Some(m2b) = mpq_set.read(&chemin) else { continue };
                    lec += a.elapsed();
                    octets += m2b.len();
                    let b = Instant::now();
                    let Ok(m2) = quest3d_formats::m2::M2Model::parse(&m2b) else { continue };
                    parse += b.elapsed();
                    let c = Instant::now();
                    let skin = if let Some(ref e) = m2.embedded_skin {
                        Some(e.clone())
                    } else {
                        let sp = chemin.trim_end_matches(".m2").trim_end_matches(".M2").to_string() + "00.skin";
                        mpq_set.read(&sp).and_then(|b| quest3d_formats::m2::M2Skin::parse(&b).ok())
                    };
                    if let Some(sk) = skin {
                        let _ = m2.extract_full_geometry(&sk);
                    }
                    geo += c.elapsed();
                    n += 1;
                }
                println!("({tx},{ty}) M2 {passe:5} : {n}/{} modeles, {} Ko | lecture {lec:?} | parse {parse:?} | peau+geometrie {geo:?}", noms.len(), octets / 1024);
            }
        }
    }
    /// Diagnostic TSK-830 (ignore) : WMO couvrant l'Exodar, triangles de collision par groupe.
    #[test]
    #[ignore]
    fn tsk830_diagnostic_collision_wmo_exodar() {
        let Ok(dir) = quest3d_plateforme::env::var("QUEST3D_MPQ_CLIENT") else { return };
        let main_dir = Path::new(&dir);
        let enus = main_dir.join("enUS");
        let extra: Vec<&Path> = if enus.est_dossier() { vec![enus.as_path()] } else { vec![] };
        let mpq_set = MpqSet::open(main_dir, &extra).expect("open MpqSet");
        let Some(l) = load_adt_tile_from_set(&mpq_set, "Expansion01", 53, 39, 0.0, 0.0) else { println!("tuile absente"); return };
        for w in &l.modf_placements {
            let (lo, hi) = (w.extent_lower, w.extent_upper);
            println!("WMO '{}' pos={:?} z {:.0}..{:.0}", w.name, w.position, lo[2].min(hi[2]), lo[2].max(hi[2]));
            let Some(root_b) = mpq_set.read(&w.name) else { continue };
            let Ok(root) = quest3d_formats::wmo::WmoRoot::parse(&root_b) else { println!("  racine illisible"); continue };
            for gi in 0..root.header.n_groups as usize {
                let gname = quest3d_formats::wmo::WmoRoot::group_filename(&w.name, gi);
                let Some(gb) = mpq_set.read(&gname) else { println!("  groupe {gi} absent"); continue };
                let Ok(g) = quest3d_formats::wmo::WmoGroup::parse(&gb) else { println!("  groupe {gi} illisible"); continue };
                let tm = g.extract_collision_trimesh();
                let zs: Vec<f32> = tm.vertices.iter().map(|v| v[2]).collect();
                println!("  groupe {gi} polys={} verts={} collision_tris={} z {:?}..{:?}", g.polygons.len(), g.vertices.len(), tm.indices.len(), zs.iter().cloned().fold(f32::MAX, f32::min), zs.iter().cloned().fold(f32::MIN, f32::max));
            }
        }
    }

}

#[cfg(test)]
mod tests_tsk774 {
    use super::nom_wdt_mpq;

    #[test]
    fn le_prefixe_du_bake_est_coupe_pour_les_chemins_mpq() {
        assert_eq!(nom_wdt_mpq("wotlk/Expansion01"), "Expansion01");
        assert_eq!(nom_wdt_mpq("wotlk/Northrend"), "Northrend");
        assert_eq!(nom_wdt_mpq("Azeroth"), "Azeroth");
        assert_eq!(nom_wdt_mpq("Kalimdor"), "Kalimdor");
    }

}


#[cfg(test)]
mod tests_tsk1415 {
    use super::niveaux_d_eau_par_chunk;
    use quest3d_monde::SANS_EAU;
    use quest3d_formats::adt_water::CoucheEau;

    fn couche(ix: usize, iy: usize, kind: &'static str, height: f32) -> CoucheEau {
        CoucheEau { ix, iy, kind, height, mask: u64::MAX, liquid_id: 0, layer: 0, rect: [0, 0, 8, 8], vheights: Vec::new() }
    }

    /// TSK-1415 : sans eau, aucun chunk n'a de niveau (le shader ne change rien) ; la lave n'en
    /// donne pas ; un chunk d'eau donne son niveau (le plus haut s'il en a deux) a lui-meme et a ses
    /// huit voisins, pas au-dela.
    #[test]
    fn tsk1415_niveaux_d_eau_par_chunk() {
        assert!(niveaux_d_eau_par_chunk(&[]).iter().all(|&h| h == SANS_EAU));
        assert!(niveaux_d_eau_par_chunk(&[couche(5, 5, "magma", 10.0)]).iter().all(|&h| h == SANS_EAU));

        let n = niveaux_d_eau_par_chunk(&[couche(5, 7, "water", 12.5), couche(5, 7, "ocean", 14.0), couche(6, 7, "slime", 99.0)]);
        assert_eq!(n[7 * 16 + 5], 14.0);
        for (x, y) in [(4, 6), (5, 6), (6, 6), (4, 7), (6, 7), (4, 8), (5, 8), (6, 8)] {
            assert_eq!(n[y * 16 + x], 14.0, "voisin ({x}, {y})");
        }
        assert_eq!(n[7 * 16 + 7], SANS_EAU, "deux chunks plus loin : pas d'eau");
        assert_eq!(n.iter().filter(|&&h| h != SANS_EAU).count(), 9);

        // Un chunk a sa propre eau garde son niveau, meme a cote d'une eau plus haute.
        let n = niveaux_d_eau_par_chunk(&[couche(0, 0, "water", 5.0), couche(1, 0, "water", 8.0)]);
        assert_eq!((n[0], n[1], n[16], n[2]), (5.0, 8.0, 8.0, 8.0));
    }
}
