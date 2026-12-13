//! Décodeur binaire de fichiers de terrain ADT (Azeroth Data Tile) pour WoW 3.3.5a (WotLK).
//! TSK-231 : Extraction des chunks MVER, MHDR, MCIN, MTEX, MMDX, MMID, MWMO, MWID, MDDF, MODF,
//! et parsing MCNK (MCVT hauteurs 145 sommets, MCNR normales, MCLY textures, MCAL alpha maps, triangulation 256 triangles).

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::io;

/// Dimensions d'une tuile ADT et de ses chunks (en yards).
pub const ADT_TILE_YD: f32 = 533.333_3;
pub const CHUNKS_PER_TILE_SIDE: usize = 16;
pub const CHUNK_YD: f32 = ADT_TILE_YD / CHUNKS_PER_TILE_SIDE as f32; // ~33.333333 yd
pub const QUADS_PER_CHUNK_SIDE: usize = 8;
pub const QUAD_YD: f32 = CHUNK_YD / QUADS_PER_CHUNK_SIDE as f32; // ~4.1666667 yd
pub const VERTICES_PER_CHUNK: usize = 145; // 9x9 outer (81) + 8x8 inner (64)
pub const TRIANGLES_PER_CHUNK: usize = 256; // 8x8 quads * 4 triangles
pub const INDICES_PER_CHUNK: usize = TRIANGLES_PER_CHUNK * 3; // 768 indices

/// Magic FourCC constants
const FOURCC_MVER: &[u8; 4] = b"MVER";
const FOURCC_MHDR: &[u8; 4] = b"MHDR";
const FOURCC_MCIN: &[u8; 4] = b"MCIN";
const FOURCC_MTEX: &[u8; 4] = b"MTEX";
const FOURCC_MMDX: &[u8; 4] = b"MMDX";
const FOURCC_MMID: &[u8; 4] = b"MMID";
const FOURCC_MWMO: &[u8; 4] = b"MWMO";
const FOURCC_MWID: &[u8; 4] = b"MWID";
const FOURCC_MDDF: &[u8; 4] = b"MDDF";
const FOURCC_MODF: &[u8; 4] = b"MODF";
const FOURCC_MCNK: &[u8; 4] = b"MCNK";
/// TSK-1222 : textures de `_tex0` par FileDataID (Cataclysm Classic 4.4 et suivants, sans `MTEX`).
const FOURCC_MDID: &[u8; 4] = b"MDID";
/// TSK-1222 : `MDDF.flags` 0x40 / `MODF.flags` 0x8 : `name_id` est un FileDataID (sans `MMDX`/`MWMO`).
const MDDF_NOM_EST_UN_FDID: u16 = 0x40;
const MODF_NOM_EST_UN_FDID: u16 = 0x8;
const FOURCC_MCVT: &[u8; 4] = b"MCVT";
const FOURCC_MCNR: &[u8; 4] = b"MCNR";
/// TSK-1386 : couleurs de sommet (145 x BGRA, 0x7F = neutre).
const FOURCC_MCCV: &[u8; 4] = b"MCCV";
const FOURCC_MCLY: &[u8; 4] = b"MCLY";
const FOURCC_MCAL: &[u8; 4] = b"MCAL";

/// Vérifie si un identifiant 4-octets correspond à un FourCC (ordre direct ou inversé little-endian)
#[inline]
fn match_fourcc(tag: &[u8], expected: &[u8; 4]) -> bool {
    if tag.len() < 4 {
        return false;
    }
    tag[0..4] == *expected
        || (tag[0] == expected[3]
            && tag[1] == expected[2]
            && tag[2] == expected[1]
            && tag[3] == expected[0])
}

/// Header MHDR d'une tuile ADT
#[derive(Debug, Clone, Copy, Default)]
pub struct AdtHeader {
    pub flags: u32,
    pub ofs_mcin: u32,
    pub ofs_mtex: u32,
    pub ofs_mmdx: u32,
    pub ofs_mmid: u32,
    pub ofs_mwmo: u32,
    pub ofs_mwid: u32,
    pub ofs_mddf: u32,
    pub ofs_modf: u32,
    pub ofs_mfbo: u32,
    pub ofs_mh2o: u32,
    pub ofs_mtxf: u32,
}

/// Entrée de la table d'index des chunks MCIN (256 entrées par ADT)
#[derive(Debug, Clone, Copy, Default)]
pub struct McinEntry {
    pub offset: u32,
    pub size: u32,
    pub flags: u32,
    pub async_id: u32,
}

/// Placement d'objet décoratif M2 (doodad) dans la tuile ADT (chunk MDDF)
#[derive(Debug, Clone, PartialEq)]
pub struct DoodadPlacement {
    pub name_id: u32,
    pub unique_id: u32,
    pub position: [f32; 3], // WoW XYZ (X: Nord, Y: Ouest, Z: Haut)
    pub rotation: [f32; 3], // Degrés (Pitch X, Yaw Y, Roll Z)
    pub scale: u16,         // 1024 = 1.0 (100%)
    pub flags: u16,
}

/// Placement de bâtiment World Model Object (WMO) dans la tuile ADT (chunk MODF)
#[derive(Debug, Clone, PartialEq)]
pub struct WmoPlacement {
    pub name_id: u32,
    pub unique_id: u32,
    pub position: [f32; 3],     // WoW XYZ (X: Nord, Y: Ouest, Z: Haut)
    pub rotation: [f32; 3],     // Degrés (Pitch X, Yaw Y, Roll Z)
    pub extent_lower: [f32; 3], // Bounding Box Min
    pub extent_upper: [f32; 3], // Bounding Box Max
    pub flags: u16,
    pub doodad_set: u16,
    pub name_set: u16,
    pub scale: u16,             // 1024 = 1.0 (WotLK)
}

/// Définition d'une couche de texture de terrain pour un chunk (chunk MCLY)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TextureLayer {
    pub texture_id: u32,
    pub flags: u32,
    pub offset_mcal: u32,
    pub effect_id: u32,
}

impl TextureLayer {
    pub fn use_alpha(&self) -> bool {
        (self.flags & 0x100) != 0
    }

    pub fn compressed_alpha(&self) -> bool {
        (self.flags & 0x200) != 0
    }
}

/// Chunk de terrain MCNK (16x16 par ADT = 256 chunks au total)
#[derive(Debug, Clone)]
pub struct MapChunk {
    pub flags: u32,
    pub index_x: u32,
    pub index_y: u32,
    pub n_layers: u32,
    pub n_doodad_refs: u32,
    pub area_id: u32,
    pub holes: u16,
    pub position: [f32; 3], // WoW canonical coords [Y_west, X_north, Z_base]
    pub heights: [f32; VERTICES_PER_CHUNK], // 145 hauteurs relatives (MCVT)
    pub normals: [[f32; 3]; VERTICES_PER_CHUNK], // 145 normales décompressées unitaires
    pub layers: Vec<TextureLayer>, // Couches de textures (MCLY)
    pub alpha_maps: Vec<Vec<u8>>, // Alpha maps 64x64 (4096 octets chacune) pour les couches > 0
    /// TSK-1386 : couleurs de sommet `MCCV` (RGB, 0..1, 0,5 neutre) ; vide si le chunk n'en a pas.
    pub couleurs: Vec<[f32; 3]>,
}

impl Default for MapChunk {
    fn default() -> Self {
        Self {
            flags: 0,
            index_x: 0,
            index_y: 0,
            n_layers: 0,
            n_doodad_refs: 0,
            area_id: 0,
            holes: 0,
            position: [0.0; 3],
            heights: [0.0; VERTICES_PER_CHUNK],
            normals: [[0.0, 0.0, 1.0]; VERTICES_PER_CHUNK],
            layers: Vec::new(),
            alpha_maps: Vec::new(),
            couleurs: Vec::new(),
        }
    }
}

impl MapChunk {
    /// Indique si une case 8x8 est un trou (entrée de grotte, sous-sol, etc.)
    pub fn is_hole(&self, quad_row: usize, quad_col: usize) -> bool {
        if self.holes == 0 {
            return false;
        }
        let block_row = quad_row / 2;
        let block_col = quad_col / 2;
        let bit = 1 << (block_row * 4 + block_col);
        (self.holes & bit) != 0
    }

    /// Récupère la hauteur absolue WoW d'un sommet extérieur (ox: 0..8, oy: 0..8)
    pub fn get_outer_height(&self, ox: usize, oy: usize) -> f32 {
        if ox > 8 || oy > 8 {
            return self.position[2];
        }
        let idx = oy * 17 + ox;
        self.position[2] + self.heights[idx]
    }

    /// Récupère la hauteur absolue WoW d'un sommet intérieur (ix: 0..7, iy: 0..7)
    pub fn get_inner_height(&self, ix: usize, iy: usize) -> f32 {
        if ix > 7 || iy > 7 {
            return self.position[2];
        }
        let idx = iy * 17 + 9 + ix;
        self.position[2] + self.heights[idx]
    }

    /// Génère le maillage 3D triangulé pour ce chunk en coordonnées scène Bevy.
    ///
    /// - `origin_x`, `origin_y` : Centre de scène en coordonnées WoW (mangos x, y).
    /// - `tile_x`, `tile_y` : Indices de la tuile ADT parent (0..63).
    /// - `include_holes` : Si `false`, omet les triangles marqués comme trous.
    pub fn triangulate(
        &self,
        tile_x: i32,
        tile_y: i32,
        origin_x: f32,
        origin_y: f32,
        include_holes: bool,
    ) -> ChunkMesh {
        self.triangulate_niveau(tile_x, tile_y, origin_x, origin_y, include_holes, false)
    }

    /// TSK-913 : comme [`triangulate`](Self::triangulate), mais `grossier` ne garde que la grille
    /// exterieure 9x9 (81 sommets, 2 triangles par case au lieu de 145 sommets et 4 triangles) pour
    /// le terrain lointain. Les bords sont les memes qu'au niveau fin : pas de fissure entre deux
    /// tuiles de niveaux differents.
    pub fn triangulate_niveau(
        &self,
        tile_x: i32,
        tile_y: i32,
        origin_x: f32,
        origin_y: f32,
        include_holes: bool,
        grossier: bool,
    ) -> ChunkMesh {
        let chunk_x = self.index_x as usize;
        let chunk_y = self.index_y as usize;

        // Calcul des coordonnées d'origine NW de la tuile et du chunk en coordonnées WoW (+X Nord, +Y Ouest)
        let tile_nw_x = (32.0 - tile_x as f32) * ADT_TILE_YD;
        let tile_nw_y = (32.0 - tile_y as f32) * ADT_TILE_YD;

        // TSK-319 (portage Quest3Debug, ex-TSK-006/DEC-013) : `chunk_x`/
        // `chunk_y` sont inversés par rapport à l'axe monde qu'ils sont
        // supposés décaler -- constaté empiriquement (sonde
        // `probe_terrain_swap`) : à (x,z) scène identique, la hauteur du
        // maillage natif à +200 sur X égale la hauteur BAKE à +200 sur Z (et
        // vice-versa) -- une transposition X<->Z propre au niveau INTER-chunk,
        // invisible dans les stats agrégées (min/max/mean d'un ensemble de
        // hauteurs ne dépend pas de leur position). Confirmé par la référence
        // WoWee (`terrain_manager.cpp::getHeightAt`, commenté explicitement) :
        // `guessCy` (index de chunk sur l'axe « lignes ») se déduit de
        // `glX` (monde X), `guessCx` de `glY` -- exactement l'inversion
        // appliquée ici. Fix chirurgical : n'inverser QUE l'affectation finale
        // à `chunk_nw_x`/`chunk_nw_y` (chunk_y alimente chunk_nw_x et
        // réciproquement) -- tout le reste (calcul de chunk_x/chunk_y depuis
        // index_x/index_y, `tile_nw_x`/`tile_nw_y`) reste inchangé.
        let chunk_nw_x = tile_nw_x - (chunk_y as f32) * CHUNK_YD;
        let chunk_nw_y = tile_nw_y - (chunk_x as f32) * CHUNK_YD;

        let base_z = self.position[2];

        let mut positions = Vec::with_capacity(VERTICES_PER_CHUNK);
        let mut normals = Vec::with_capacity(VERTICES_PER_CHUNK);
        let mut uvs = Vec::with_capacity(VERTICES_PER_CHUNK);
        let mut couleurs = Vec::with_capacity(VERTICES_PER_CHUNK);

        for idx in 0..VERTICES_PER_CHUNK {
            let row = idx / 17; // 0..8
            let col = idx % 17; // 0..16
            if grossier && col > 8 {
                continue; // sommet interieur (8x8) : absent du niveau grossier
            }

            let (offset_north_yd, offset_west_yd, u, v) = if col <= 8 {
                // Sommet extérieur (9x9)
                let c = col as f32;
                let r = row as f32;
                (r * QUAD_YD, c * QUAD_YD, c / 8.0, r / 8.0)
            } else {
                // Sommet intérieur (8x8)
                let c = (col - 9) as f32;
                let r = row as f32;
                (
                    (r + 0.5) * QUAD_YD,
                    (c + 0.5) * QUAD_YD,
                    (c + 0.5) / 8.0,
                    (r + 0.5) / 8.0,
                )
            };

            let wx = chunk_nw_x - offset_north_yd;
            let wy = chunk_nw_y - offset_west_yd;
            let wz = base_z + self.heights[idx];

            // Conversion en coordonnées Bevy : +X Est (-(wy - center_y)), +Y Haut (wz), +Z Sud (-(wx - center_x))
            let scene_x = -(wy - origin_y);
            let scene_y = wz;
            let scene_z = -(wx - origin_x);

            positions.push([scene_x, scene_y, scene_z]);

            // Normales WoW (nx: Nord, ny: Ouest, nz: Haut) converties en scène Bevy (-ny, nz, -nx)
            let n_wow = self.normals[idx];
            let n_scene = [-n_wow[1], n_wow[2], -n_wow[0]];
            normals.push(n_scene);

            uvs.push([u, v]);
            let [r, g, b] = self.couleurs.get(idx).copied().unwrap_or([0.5; 3]);
            couleurs.push([r, g, b, 1.0]);
        }

        let mut indices = Vec::with_capacity(INDICES_PER_CHUNK);

        if grossier {
            // Sommets compactes en 9 colonnes ; meme enroulement (+Y) que le niveau fin.
            for r in 0..8 {
                for c in 0..8 {
                    if !include_holes && self.is_hole(r, c) {
                        continue;
                    }
                    let tl = (r * 9 + c) as u32;
                    let tr = (r * 9 + c + 1) as u32;
                    let bl = ((r + 1) * 9 + c) as u32;
                    let br = ((r + 1) * 9 + c + 1) as u32;
                    indices.extend_from_slice(&[tl, bl, tr]);
                    indices.extend_from_slice(&[tr, bl, br]);
                }
            }
            return ChunkMesh { positions, normals, uvs, indices, couleurs };
        }

        for r in 0..8 {
            for c in 0..8 {
                if !include_holes && self.is_hole(r, c) {
                    continue;
                }

                let center = (r * 17 + 9 + c) as u32;
                let tl = (r * 17 + c) as u32;
                let tr = (r * 17 + c + 1) as u32;
                let bl = ((r + 1) * 17 + c) as u32;
                let br = ((r + 1) * 17 + c + 1) as u32;

                // 4 triangles par case 8x8 (enroulement CCW pour normale vers le haut +Y dans Bevy)
                // Triangle 1 : Haut (center, tl, tr)
                // TSK-319 (portage Quest3Debug, ex-TSK-010/DEC-013) :
                // l'enroulement d'origine (center, tl, tr) etc. produisait en
                // réalité une normale géométrique vers le BAS (-Y) -- vérifié
                // par calcul direct du produit vectoriel (v1-v0)x(v2-v0) sur la
                // grille réelle (r->+Z, c->+X en espace scène). Conséquence :
                // avec le culling de face arrière par défaut de Bevy/wgpu, le
                // sol natif n'était visible QUE depuis EN DESSOUS. Fix :
                // inverser l'ordre des 2 derniers sommets de chaque triangle
                // (même topologie, enroulement opposé -> normale +Y réellement).
                indices.extend_from_slice(&[center, tr, tl]);
                indices.extend_from_slice(&[center, br, tr]);
                indices.extend_from_slice(&[center, bl, br]);
                indices.extend_from_slice(&[center, tl, bl]);
            }
        }

        ChunkMesh {
            positions,
            normals,
            uvs,
            indices,
            couleurs,
        }
    }
}

/// Données triangulées prêtes pour la construction d'un Mesh Bevy
#[derive(Debug, Clone, Default)]
pub struct ChunkMesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
    /// TSK-1386 : couleur de sommet (RGBA, 0,5 neutre).
    pub couleurs: Vec<[f32; 4]>,
}

/// Maillage complet d'une tuile ADT (256 chunks fusionnés)
#[derive(Debug, Clone, Default)]
pub struct AdtTerrainMesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
    pub chunk_index_offsets: Vec<std::ops::Range<usize>>,
    /// TSK-1386 : couleurs de sommet `MCCV` (RGBA, 0,5 neutre).
    pub couleurs: Vec<[f32; 4]>,
}

/// Structure complète d'une tuile ADT décodée
#[derive(Debug, Clone)]
pub struct AdtTile {
    pub version: u32,
    pub header: Option<AdtHeader>,
    pub mcin: Vec<McinEntry>,
    pub textures: Vec<String>,
    pub doodad_names: Vec<String>,
    pub wmo_names: Vec<String>,
    pub doodad_placements: Vec<DoodadPlacement>,
    pub wmo_placements: Vec<WmoPlacement>,
    pub chunks: Vec<MapChunk>,
}

/// Indices de la tuile ADT qui contient le point monde `(wx, wy)` (+X nord, +Y ouest), dans l'ordre
/// interne de `triangulate` (`tile_x` depuis X). Le fichier s'appelle `Carte_{tile_y}_{tile_x}.adt`.
pub fn tuile_du_point(wx: f32, wy: f32) -> (i32, i32) {
    ((32.0 - wx / ADT_TILE_YD).floor() as i32, (32.0 - wy / ADT_TILE_YD).floor() as i32)
}

/// Hauteur d'un plan passant par trois points `(u, v, h)`, au point `(u, v)`.
fn plan(a: (f32, f32, f32), b: (f32, f32, f32), c: (f32, f32, f32), u: f32, v: f32) -> f32 {
    let det = (b.1 - c.1) * (a.0 - c.0) + (c.0 - b.0) * (a.1 - c.1);
    if det.abs() < 1e-9 {
        return (a.2 + b.2 + c.2) / 3.0;
    }
    let l1 = ((b.1 - c.1) * (u - c.0) + (c.0 - b.0) * (v - c.1)) / det;
    let l2 = ((c.1 - a.1) * (u - c.0) + (a.0 - c.0) * (v - c.1)) / det;
    l1 * a.2 + l2 * b.2 + (1.0 - l1 - l2) * c.2
}

impl MapChunk {
    /// Hauteur absolue du sol a `(ligne, colonne)` en cases (0..8, fractionnaires) : la case est
    /// coupee en quatre triangles autour de son sommet central, comme `triangulate`.
    pub fn hauteur_locale(&self, ligne: f32, colonne: f32) -> f32 {
        let r = (ligne.floor() as usize).min(7);
        let c = (colonne.floor() as usize).min(7);
        let (v, u) = ((ligne - r as f32).clamp(0.0, 1.0), (colonne - c as f32).clamp(0.0, 1.0));
        let h00 = (0.0, 0.0, self.get_outer_height(c, r));
        let h01 = (1.0, 0.0, self.get_outer_height(c + 1, r));
        let h10 = (0.0, 1.0, self.get_outer_height(c, r + 1));
        let h11 = (1.0, 1.0, self.get_outer_height(c + 1, r + 1));
        let centre = (0.5, 0.5, self.get_inner_height(c, r));
        if v <= u && v <= 1.0 - u {
            plan(h00, h01, centre, u, v) // nord
        } else if u >= v && u >= 1.0 - v {
            plan(h01, h11, centre, u, v) // est de la case
        } else if v >= u && v >= 1.0 - u {
            plan(h10, h11, centre, u, v) // sud
        } else {
            plan(h00, h10, centre, u, v)
        }
    }
}

/// TSK-1046 : aire (`AreaTable`) du chunk qui contient le point monde `(wx, wy)` de la tuile.
pub fn aire_du_point(tuile: &AdtTile, tile_x: i32, tile_y: i32, wx: f32, wy: f32) -> Option<u32> {
    let (dx, dy) = ((32.0 - tile_x as f32) * ADT_TILE_YD - wx, (32.0 - tile_y as f32) * ADT_TILE_YD - wy);
    if !(0.0..ADT_TILE_YD).contains(&dx) || !(0.0..ADT_TILE_YD).contains(&dy) {
        return None;
    }
    let (iy, ix) = ((dx / CHUNK_YD) as u32, (dy / CHUNK_YD) as u32);
    tuile.chunks.iter().find(|c| c.index_x == ix && c.index_y == iy).map(|c| c.area_id).filter(|a| *a != 0)
}

/// Hauteur du sol de la tuile `(tile_x, tile_y)` au point monde `(wx, wy)` ; `None` hors de la tuile
/// ou dans un trou du terrain.
pub fn hauteur_du_sol(tuile: &AdtTile, tile_x: i32, tile_y: i32, wx: f32, wy: f32) -> Option<f32> {
    let tile_nw_x = (32.0 - tile_x as f32) * ADT_TILE_YD;
    let tile_nw_y = (32.0 - tile_y as f32) * ADT_TILE_YD;
    let (dx, dy) = (tile_nw_x - wx, tile_nw_y - wy);
    if !(0.0..ADT_TILE_YD).contains(&dx) || !(0.0..ADT_TILE_YD).contains(&dy) {
        return None;
    }
    // Meme inversion que `triangulate` : `index_y` avance selon X, `index_x` selon Y.
    let (iy, ix) = ((dx / CHUNK_YD) as u32, (dy / CHUNK_YD) as u32);
    let chunk = tuile.chunks.iter().find(|c| c.index_x == ix && c.index_y == iy)?;
    let ligne = (dx - iy as f32 * CHUNK_YD) / QUAD_YD;
    let colonne = (dy - ix as f32 * CHUNK_YD) / QUAD_YD;
    if chunk.is_hole((ligne as usize).min(7), (colonne as usize).min(7)) {
        return None;
    }
    Some(chunk.hauteur_locale(ligne, colonne))
}


/// TSK-1222 : chaque `name_id` (un FileDataID) devient l'indice de `fdid:<n>` dans `noms`.
fn noms_par_fdid<'a>(noms: &mut Vec<String>, ids: impl Iterator<Item = &'a mut u32>) {
    let mut indices = std::collections::HashMap::new();
    for id in ids {
        *id = *indices.entry(*id).or_insert_with(|| {
            noms.push(format!("fdid:{id}"));
            (noms.len() - 1) as u32
        });
    }
}

#[cfg(test)]
mod hauteur_du_sol_tests {
    use super::*;

    fn tuile(chunk: MapChunk) -> AdtTile {
        AdtTile { version: 18, header: None, mcin: vec![], textures: vec![], doodad_names: vec![], wmo_names: vec![], doodad_placements: vec![], wmo_placements: vec![], chunks: vec![chunk] }
    }

    #[test]
    fn la_hauteur_suit_les_sommets_et_la_pente() {
        // Pente : la hauteur croit avec la colonne (vers l'ouest), 1 par case ; centres coherents.
        let mut c = MapChunk { index_x: 0, index_y: 0, ..Default::default() };
        c.position[2] = 100.0;
        #[allow(clippy::needless_range_loop)] // TSK-1417 : l'indice sert aussi a la colonne (test)
        for idx in 0..VERTICES_PER_CHUNK {
            let col = idx % 17;
            c.heights[idx] = if col <= 8 { col as f32 } else { (col - 9) as f32 + 0.5 };
        }
        let t = tuile(c);
        let (tx, ty) = (32, 32);
        assert_eq!(tuile_du_point(-1.0, -1.0), (32, 32));
        // Coin nord-ouest de la tuile (0, 0) = monde (0, 0) pour la tuile 32/32 : hauteur 100.
        let h = hauteur_du_sol(&t, tx, ty, -0.001, -0.001).unwrap();
        assert!((h - 100.0).abs() < 0.01, "{h}");
        // Deux cases et demie vers l'ouest (colonne 2,5) : 102,5, quelle que soit la ligne.
        let h = hauteur_du_sol(&t, tx, ty, -1.3 * QUAD_YD, -2.5 * QUAD_YD).unwrap();
        assert!((h - 102.5).abs() < 0.01, "{h}");
        assert!(hauteur_du_sol(&t, tx, ty, 10.0, -1.0).is_none(), "hors de la tuile");
        assert!(hauteur_du_sol(&t, tx, ty, -40.0, -1.0).is_none(), "chunk absent");
    }
}

impl AdtTile {
    /// Parse un buffer binaire complet de tuile ADT WoW 3.3.5a
    pub fn parse(data: &[u8]) -> io::Result<Self> {
        Self::parse_avec(data, None)
    }

    /// TSK-956 : comme [`AdtTile::parse`], avec le drapeau `MPHD` du WDT (`adt_has_big_alpha` 0x4 ou
    /// `adt_has_height_texturing` 0x80) : les couches MCAL non compressees sont alors lues en 8 bits
    /// (`Some(true)`) ou en 4 bits (`Some(false)`) sans deviner a la taille.
    pub fn parse_avec(data: &[u8], grand_alpha: Option<bool>) -> io::Result<Self> {
        if data.len() < 16 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Fichier ADT trop court",
            ));
        }

        let mut version = 18;
        let mut header = None;
        let mut mcin = Vec::with_capacity(256);
        let mut textures = Vec::new();
        let mut doodad_names = Vec::new();
        let mut doodad_offsets: Vec<u32> = Vec::new();
        let mut wmo_names = Vec::new();
        let mut wmo_offsets: Vec<u32> = Vec::new();
        let mut doodad_placements = Vec::new();
        let mut wmo_placements = Vec::new();
        let mut chunks = Vec::with_capacity(256);

        let mut offset = 0;
        let mut raw_mmdx: Vec<u8> = Vec::new();
        let mut raw_mwmo: Vec<u8> = Vec::new();

        while offset + 8 <= data.len() {
            let magic = &data[offset..offset + 4];
            let size = u32::from_le_bytes(data[offset + 4..offset + 8].try_into().unwrap()) as usize;
            let chunk_start = offset + 8;
            let chunk_end = chunk_start + size;

            if chunk_end > data.len() {
                // Fin de fichier tronquée
                break;
            }

            let chunk_bytes = &data[chunk_start..chunk_end];

            if match_fourcc(magic, FOURCC_MVER) {
                if chunk_bytes.len() >= 4 {
                    version = u32::from_le_bytes(chunk_bytes[0..4].try_into().unwrap());
                }
            } else if match_fourcc(magic, FOURCC_MHDR) {
                if chunk_bytes.len() >= 64 {
                    header = Some(AdtHeader {
                        flags: u32::from_le_bytes(chunk_bytes[0..4].try_into().unwrap()),
                        ofs_mcin: u32::from_le_bytes(chunk_bytes[4..8].try_into().unwrap()),
                        ofs_mtex: u32::from_le_bytes(chunk_bytes[8..12].try_into().unwrap()),
                        ofs_mmdx: u32::from_le_bytes(chunk_bytes[12..16].try_into().unwrap()),
                        ofs_mmid: u32::from_le_bytes(chunk_bytes[16..20].try_into().unwrap()),
                        ofs_mwmo: u32::from_le_bytes(chunk_bytes[20..24].try_into().unwrap()),
                        ofs_mwid: u32::from_le_bytes(chunk_bytes[24..28].try_into().unwrap()),
                        ofs_mddf: u32::from_le_bytes(chunk_bytes[28..32].try_into().unwrap()),
                        ofs_modf: u32::from_le_bytes(chunk_bytes[32..36].try_into().unwrap()),
                        ofs_mfbo: u32::from_le_bytes(chunk_bytes[36..40].try_into().unwrap()),
                        ofs_mh2o: u32::from_le_bytes(chunk_bytes[40..44].try_into().unwrap()),
                        ofs_mtxf: u32::from_le_bytes(chunk_bytes[44..48].try_into().unwrap()),
                    });
                }
            } else if match_fourcc(magic, FOURCC_MCIN) {
                for chunk in chunk_bytes.as_chunks::<16>().0.iter() {
                    mcin.push(McinEntry {
                        offset: u32::from_le_bytes(chunk[0..4].try_into().unwrap()),
                        size: u32::from_le_bytes(chunk[4..8].try_into().unwrap()),
                        flags: u32::from_le_bytes(chunk[8..12].try_into().unwrap()),
                        async_id: u32::from_le_bytes(chunk[12..16].try_into().unwrap()),
                    });
                }
            } else if match_fourcc(magic, FOURCC_MTEX) {
                textures = parse_null_terminated_strings(chunk_bytes);
            } else if match_fourcc(magic, FOURCC_MDID) && textures.is_empty() {
                textures = chunk_bytes.as_chunks::<4>().0.iter().map(|c| format!("fdid:{}", u32::from_le_bytes(*c))).collect();
            } else if match_fourcc(magic, FOURCC_MMDX) {
                raw_mmdx = chunk_bytes.to_vec();
            } else if match_fourcc(magic, FOURCC_MMID) {
                for chunk in chunk_bytes.as_chunks::<4>().0.iter() {
                    doodad_offsets.push(u32::from_le_bytes(*chunk));
                }
            } else if match_fourcc(magic, FOURCC_MWMO) {
                raw_mwmo = chunk_bytes.to_vec();
            } else if match_fourcc(magic, FOURCC_MWID) {
                for chunk in chunk_bytes.as_chunks::<4>().0.iter() {
                    wmo_offsets.push(u32::from_le_bytes(*chunk));
                }
            } else if match_fourcc(magic, FOURCC_MDDF) {
                for chunk in chunk_bytes.as_chunks::<36>().0.iter() {
                    doodad_placements.push(DoodadPlacement {
                        name_id: u32::from_le_bytes(chunk[0..4].try_into().unwrap()),
                        unique_id: u32::from_le_bytes(chunk[4..8].try_into().unwrap()),
                        position: [
                            f32::from_le_bytes(chunk[8..12].try_into().unwrap()),
                            f32::from_le_bytes(chunk[12..16].try_into().unwrap()),
                            f32::from_le_bytes(chunk[16..20].try_into().unwrap()),
                        ],
                        rotation: [
                            f32::from_le_bytes(chunk[20..24].try_into().unwrap()),
                            f32::from_le_bytes(chunk[24..28].try_into().unwrap()),
                            f32::from_le_bytes(chunk[28..32].try_into().unwrap()),
                        ],
                        scale: u16::from_le_bytes(chunk[32..34].try_into().unwrap()),
                        flags: u16::from_le_bytes(chunk[34..36].try_into().unwrap()),
                    });
                }
            } else if match_fourcc(magic, FOURCC_MODF) {
                for chunk in chunk_bytes.as_chunks::<64>().0.iter() {
                    wmo_placements.push(WmoPlacement {
                        name_id: u32::from_le_bytes(chunk[0..4].try_into().unwrap()),
                        unique_id: u32::from_le_bytes(chunk[4..8].try_into().unwrap()),
                        position: [
                            f32::from_le_bytes(chunk[8..12].try_into().unwrap()),
                            f32::from_le_bytes(chunk[12..16].try_into().unwrap()),
                            f32::from_le_bytes(chunk[16..20].try_into().unwrap()),
                        ],
                        rotation: [
                            f32::from_le_bytes(chunk[20..24].try_into().unwrap()),
                            f32::from_le_bytes(chunk[24..28].try_into().unwrap()),
                            f32::from_le_bytes(chunk[28..32].try_into().unwrap()),
                        ],
                        extent_lower: [
                            f32::from_le_bytes(chunk[32..36].try_into().unwrap()),
                            f32::from_le_bytes(chunk[36..40].try_into().unwrap()),
                            f32::from_le_bytes(chunk[40..44].try_into().unwrap()),
                        ],
                        extent_upper: [
                            f32::from_le_bytes(chunk[44..48].try_into().unwrap()),
                            f32::from_le_bytes(chunk[48..52].try_into().unwrap()),
                            f32::from_le_bytes(chunk[52..56].try_into().unwrap()),
                        ],
                        flags: u16::from_le_bytes(chunk[56..58].try_into().unwrap()),
                        doodad_set: u16::from_le_bytes(chunk[58..60].try_into().unwrap()),
                        name_set: u16::from_le_bytes(chunk[60..62].try_into().unwrap()),
                        scale: u16::from_le_bytes(chunk[62..64].try_into().unwrap()),
                    });
                }
            } else if match_fourcc(magic, FOURCC_MCNK) {
                if let Ok(map_chunk) = parse_mcnk_chunk(chunk_bytes, grand_alpha) {
                    chunks.push(map_chunk);
                }
            }

            offset = chunk_end;
        }

        // Dans les fichiers ADT Blizzard, les 256 sous-chunks MCNK sont ordonnés
        // en row-major (16 lignes de 16 colonnes) :
        // - index_x (colonne 0..15, Ouest->Est / Bevy X) = i % 16
        // - index_y (ligne 0..15, Nord->Sud / Bevy Z) = i / 16
        for (i, chunk) in chunks.iter_mut().enumerate() {
            chunk.index_x = (i % 16) as u32;
            chunk.index_y = (i / 16) as u32;
        }

        // Extraction des noms MMDX / MMID
        if !doodad_offsets.is_empty() && !raw_mmdx.is_empty() {
            doodad_names = doodad_offsets
                .iter()
                .map(|&off| extract_string_at(&raw_mmdx, off as usize))
                .collect();
        } else if !raw_mmdx.is_empty() {
            doodad_names = parse_null_terminated_strings(&raw_mmdx);
        }

        // Extraction des noms MWMO / MWID
        if !wmo_offsets.is_empty() && !raw_mwmo.is_empty() {
            wmo_names = wmo_offsets
                .iter()
                .map(|&off| extract_string_at(&raw_mwmo, off as usize))
                .collect();
        } else if !raw_mwmo.is_empty() {
            wmo_names = parse_null_terminated_strings(&raw_mwmo);
        }

        // TSK-1222 : placements par FileDataID -> noms `fdid:<n>` ajoutes aux tables, `name_id` reindexe.
        noms_par_fdid(&mut doodad_names, doodad_placements.iter_mut().filter(|p| p.flags & MDDF_NOM_EST_UN_FDID != 0).map(|p| &mut p.name_id));
        noms_par_fdid(&mut wmo_names, wmo_placements.iter_mut().filter(|p| p.flags & MODF_NOM_EST_UN_FDID != 0).map(|p| &mut p.name_id));

        // Si aucun chunk MCNK n'a été trouvé via scan séquentiel (ex: indexé uniquement par MCIN)
        if chunks.is_empty() && !mcin.is_empty() {
            for entry in &mcin {
                let start = entry.offset as usize;
                let len = entry.size as usize;
                if start + len <= data.len() && len >= 8 {
                    let magic = &data[start..start + 4];
                    #[allow(clippy::if_same_then_else)] // TSK-1417 : branches gardees distinctes (MCNK et autres) comme dans le format
                    let chunk_slice = if match_fourcc(magic, FOURCC_MCNK) {
                        &data[start + 8..start + len]
                    } else {
                        &data[start + 8..start + len]
                    };
                    if let Ok(c) = parse_mcnk_chunk(chunk_slice, grand_alpha) {
                        chunks.push(c);
                    }
                }
            }
        }

        Ok(Self {
            version,
            header,
            mcin,
            textures,
            doodad_names,
            wmo_names,
            doodad_placements,
            wmo_placements,
            chunks,
        })
    }

    /// Récupère un chunk par ses indices de grille (x: 0..15 colonne Ouest->Est, y: 0..15 ligne Nord->Sud)
    pub fn get_chunk(&self, x: usize, y: usize) -> Option<&MapChunk> {
        let idx = y * 16 + x;
        self.chunks.get(idx)
    }

    /// TSK-336 : indique si cette tuile provient d'un fichier ADT "root"
    /// scindé (format introduit en Cataclysm, conservé en MoP -- cf.
    /// warcraft-rs `wow_adt::version::AdtVersion::detect_from_chunks` et
    /// `split_adt.rs`). Un root scindé contient des MCNK (heights/normales
    /// uniquement) mais aucun chunk MCIN top-level : les couches de
    /// textures et les placements d'objets vivent dans des fichiers
    /// séparés (`_tex0.adt`, `_obj0.adt`) à fusionner via [`merge_split`].
    pub fn is_split_root(&self) -> bool {
        self.mcin.is_empty() && !self.chunks.is_empty()
    }

    /// TSK-336 : fusionne dans cette tuile (supposée être un root scindé,
    /// cf. [`is_split_root`]) les données de texture (`_tex0.adt`) et de
    /// placement d'objets (`_obj0.adt`) parsées séparément avec
    /// [`AdtTile::parse`] -- ces fichiers réutilisent le même format de
    /// chunks génériques (MTEX/MCLY/MCAL côté tex0, MMDX/MMID/MWMO/MWID/
    /// MDDF/MODF côté obj0), donc aucun décodeur dédié n'est nécessaire,
    /// seule la fusion des champs correspondants dans le root.
    pub fn merge_split(&mut self, tex0: Option<&AdtTile>, obj0: Option<&AdtTile>) {
        if let Some(tex0) = tex0 {
            if !tex0.textures.is_empty() {
                self.textures = tex0.textures.clone();
            }
            for (chunk, tex_chunk) in self.chunks.iter_mut().zip(tex0.chunks.iter()) {
                if !tex_chunk.layers.is_empty() {
                    chunk.n_layers = tex_chunk.n_layers;
                    chunk.layers = tex_chunk.layers.clone();
                    chunk.alpha_maps = tex_chunk.alpha_maps.clone();
                }
            }
        }
        if let Some(obj0) = obj0 {
            if !obj0.doodad_names.is_empty() {
                self.doodad_names = obj0.doodad_names.clone();
            }
            if !obj0.wmo_names.is_empty() {
                self.wmo_names = obj0.wmo_names.clone();
            }
            if !obj0.doodad_placements.is_empty() {
                self.doodad_placements = obj0.doodad_placements.clone();
            }
            if !obj0.wmo_placements.is_empty() {
                self.wmo_placements = obj0.wmo_placements.clone();
            }
        }
    }

    /// Fusionne et triangule l'ensemble des 256 chunks en un seul maillage de tuile
    pub fn triangulate(
        &self,
        tile_x: i32,
        tile_y: i32,
        origin_x: f32,
        origin_y: f32,
        include_holes: bool,
    ) -> AdtTerrainMesh {
        self.triangulate_niveau(tile_x, tile_y, origin_x, origin_y, include_holes, false)
    }

    /// TSK-913 : niveau de detail parametre, cf. [`MapChunk::triangulate_niveau`].
    pub fn triangulate_niveau(
        &self,
        tile_x: i32,
        tile_y: i32,
        origin_x: f32,
        origin_y: f32,
        include_holes: bool,
        grossier: bool,
    ) -> AdtTerrainMesh {
        let mut total_positions = Vec::with_capacity(self.chunks.len() * VERTICES_PER_CHUNK);
        let mut total_normals = Vec::with_capacity(self.chunks.len() * VERTICES_PER_CHUNK);
        let mut total_uvs = Vec::with_capacity(self.chunks.len() * VERTICES_PER_CHUNK);
        let mut total_indices = Vec::with_capacity(self.chunks.len() * INDICES_PER_CHUNK);
        let mut chunk_index_offsets = Vec::with_capacity(self.chunks.len());
        let mut total_couleurs = Vec::with_capacity(self.chunks.len() * VERTICES_PER_CHUNK);

        let mut vertex_offset = 0u32;

        for chunk in &self.chunks {
            let mesh = chunk.triangulate_niveau(tile_x, tile_y, origin_x, origin_y, include_holes, grossier);
            let idx_start = total_indices.len();

            total_positions.extend_from_slice(&mesh.positions);
            total_normals.extend_from_slice(&mesh.normals);
            total_couleurs.extend_from_slice(&mesh.couleurs);

            // Ajustement des UVs pour couvrir la tuile entière (0.0..1.0)
            let cx = chunk.index_x as f32;
            let cy = chunk.index_y as f32;
            for uv in &mesh.uvs {
                let tile_u = (cx + uv[0]) / 16.0;
                let tile_v = (cy + uv[1]) / 16.0;
                total_uvs.push([tile_u, tile_v]);
            }

            for idx in mesh.indices {
                total_indices.push(idx + vertex_offset);
            }

            let idx_end = total_indices.len();
            chunk_index_offsets.push(idx_start..idx_end);

            vertex_offset += mesh.positions.len() as u32;
        }

        AdtTerrainMesh {
            positions: total_positions,
            normals: total_normals,
            uvs: total_uvs,
            indices: total_indices,
            chunk_index_offsets,
            couleurs: total_couleurs,
        }
    }
}

/// TSK-336 : parse le corps d'un MCNK "scindé" (fichier `_tex0.adt`,
/// Cataclysm+/MoP) -- pas d'en-tête fixe de 128 octets, le corps est une
/// simple séquence de sous-chunks auto-descriptifs (magic + taille), qui
/// démarre directement par MCLY. Découvert empiriquement sur un fichier MoP
/// réel (`world-002.MPQ`) : les octets 0..4 du corps MCNK contiennent déjà
/// le magic MCLY (inversé), là où le layout classique y stocke le champ
/// `flags` (u32).
/// Décompresse les alpha maps (64x64 = 4096 octets chacune) pour chaque
/// couche active (couches > 0) d'un MCNK, quel que soit son layout
/// d'origine (classique ou scindé) -- partagé par [`parse_mcnk_chunk`] et
/// [`parse_mcnk_split_body`].
fn decode_alpha_maps(layers: &[TextureLayer], raw_mcal: &[u8]) -> Vec<Vec<u8>> {
    decode_alpha_maps_avec(layers, raw_mcal, None)
}

/// `grand_alpha` : le drapeau du WDT quand il est connu ; sinon la taille de la tranche decide.
fn decode_alpha_maps_avec(layers: &[TextureLayer], raw_mcal: &[u8], grand_alpha: Option<bool>) -> Vec<Vec<u8>> {
    let mut alpha_maps = Vec::new();
    for (layer_idx, layer) in layers.iter().enumerate() {
        if !layer.use_alpha() || layer_idx == 0 {
            continue;
        }

        let off = layer.offset_mcal as usize;
        if off >= raw_mcal.len() {
            continue;
        }

        // Calcul de la taille de la tranche de données pour cette couche
        let mut next_off = raw_mcal.len();
        for other in layers.iter().skip(layer_idx + 1) {
            if other.use_alpha() && (other.offset_mcal as usize) > off {
                next_off = other.offset_mcal as usize;
                break;
            }
        }

        let slice_len = if next_off > off && next_off <= raw_mcal.len() {
            next_off - off
        } else {
            raw_mcal.len() - off
        };

        let layer_bytes = &raw_mcal[off..off + slice_len];

        if layer.compressed_alpha() {
            // Décompression RLE vers 64x64 = 4096 octets
            let mut decompressed = vec![0u8; 4096];
            let mut read_pos = 0;
            let mut write_pos = 0;

            while write_pos < 4096 && read_pos < layer_bytes.len() {
                let cmd = layer_bytes[read_pos];
                read_pos += 1;
                let fill = (cmd & 0x80) != 0;
                // TSK-840 : le compte est `cmd & 0x7F` tel quel (wowdev). Le « +1 » decalait chaque plage : sur 14 000 couches
                // compressees de Northrend, 99,98 % ne se terminaient pile sur 4096 octets qu'SANS le +1 -> bandes noires et
                // blanches sur les montagnes.
                let count = (cmd & 0x7F) as usize;

                if fill {
                    if read_pos < layer_bytes.len() {
                        let val = layer_bytes[read_pos];
                        read_pos += 1;
                        for _ in 0..count {
                            if write_pos < 4096 {
                                decompressed[write_pos] = val;
                                write_pos += 1;
                            }
                        }
                    }
                } else {
                    for _ in 0..count {
                        if read_pos < layer_bytes.len() && write_pos < 4096 {
                            decompressed[write_pos] = layer_bytes[read_pos];
                            read_pos += 1;
                            write_pos += 1;
                        }
                    }
                }
            }
            alpha_maps.push(decompressed);
        } else if layer_bytes.len() >= 4096 && grand_alpha != Some(false) {
            // Big alpha brut 8-bit (4096 octets) -- TSK-956 : jamais si le WDT dit « 4 bits ».
            let mut decompressed = vec![0u8; 4096];
            decompressed.copy_from_slice(&raw_mcal[off..off + 4096]);
            alpha_maps.push(decompressed);
        } else if layer_bytes.len() >= 2048 {
            // Alpha 4-bit (2048 octets etires en 4096 octets), quartet bas d'abord.
            // TSK-772 : la taille de la couche est celle de SA tranche (jusqu'a l'offset de la couche
            // suivante), jamais ce qui reste dans MCAL : avec `restant >= 4096`, une couche 4 bits
            // suivie d'une autre etait lue comme du 8 bits a cheval sur deux couches (355 couches
            // sur 607 dans Expansion01_43_12), d'ou des plaques rectangulaires au lieu de fondus.
            let mut decompressed = vec![0u8; 4096];
            for i in 0..2048 {
                let b = layer_bytes[i];
                decompressed[i * 2] = (b & 0x0F) * 17;
                decompressed[i * 2 + 1] = ((b >> 4) & 0x0F) * 17;
            }
            alpha_maps.push(decompressed);
        } else {
            // Données alpha partielles
            let mut decompressed = vec![0u8; 4096];
            let copy_len = layer_bytes.len().min(4096);
            decompressed[..copy_len].copy_from_slice(&layer_bytes[..copy_len]);
            alpha_maps.push(decompressed);
        }
    }
    alpha_maps
}

fn parse_mcnk_split_body(data: &[u8]) -> MapChunk {
    let mut n_layers = 0u32;
    let area_id = 0u32;
    let holes = 0u16;
    let mut layers = Vec::new();
    let mut raw_mcal = Vec::new();

    let mut offset = 0usize;
    while offset + 8 <= data.len() {
        let magic = &data[offset..offset + 4];
        let size = u32::from_le_bytes(data[offset + 4..offset + 8].try_into().unwrap()) as usize;
        let body_start = offset + 8;
        let body_end = (body_start + size).min(data.len());
        let body = &data[body_start..body_end];

        if match_fourcc(magic, FOURCC_MCLY) {
            let max_layers = (body.len() / 16).min(4);
            n_layers = max_layers as u32;
            for chunk in body[..max_layers * 16].as_chunks::<16>().0.iter() {
                layers.push(TextureLayer {
                    texture_id: u32::from_le_bytes(chunk[0..4].try_into().unwrap()),
                    flags: u32::from_le_bytes(chunk[4..8].try_into().unwrap()),
                    offset_mcal: u32::from_le_bytes(chunk[8..12].try_into().unwrap()),
                    effect_id: u32::from_le_bytes(chunk[12..16].try_into().unwrap()),
                });
            }
        } else if match_fourcc(magic, FOURCC_MCAL) {
            raw_mcal = body.to_vec();
        }

        if size == 0 {
            break;
        }
        offset = body_end;
    }

    let alpha_maps = decode_alpha_maps(&layers, &raw_mcal);

    // `area_id`/`holes` ne sont pas présents dans ce corps scindé (ils
    // restent portés par le fichier racine) -- valeurs par défaut à 0.
    MapChunk {
        flags: 0,
        index_x: 0,
        index_y: 0,
        n_layers,
        n_doodad_refs: 0,
        area_id,
        holes,
        position: [0.0, 0.0, 0.0],
        heights: [0.0f32; VERTICES_PER_CHUNK],
        normals: [[0.0f32, 0.0f32, 1.0f32]; VERTICES_PER_CHUNK],
        layers,
        alpha_maps,
        couleurs: Vec::new(),
    }
}

/// Parse le bloc de données d'un chunk MCNK (en-tête de 128 octets + sous-chunks)
/// TSK-1268 / TSK-1276 (variante 4.4) : position du sous-bloc `fourcc` dans le corps d'un MCNK. Le decalage de
/// l'en-tete est retenu si l'etiquette y est (3.3.5 : 8 octets avant, compte depuis l'en-tete du MCNK) ; en 4.4 il
/// est nul, hors du bloc ou residuel (mesure sur Azeroth_31_48), et le sous-bloc est alors cherche apres l'en-tete
/// de 128 octets. 0 : absent.
fn decalage_de_sous_bloc(data: &[u8], ofs: usize, fourcc: &[u8; 4]) -> usize {
    let a_l_etiquette = |o: usize| o + 4 <= data.len() && match_fourcc(&data[o..o + 4], fourcc);
    if ofs >= 8 && a_l_etiquette(ofs - 8) || a_l_etiquette(ofs) {
        return ofs;
    }
    let mut o = 128;
    while o + 8 <= data.len() {
        if match_fourcc(&data[o..o + 4], fourcc) {
            return o;
        }
        o += 8 + u32::from_le_bytes(data[o + 4..o + 8].try_into().unwrap()) as usize;
    }
    0
}

fn parse_mcnk_chunk(data: &[u8], grand_alpha: Option<bool>) -> io::Result<MapChunk> {
    // TSK-336 : détecte le layout "scindé" (Cataclysm+/MoP `_tex0.adt`), où
    // le corps MCNK n'a pas d'en-tête fixe et démarre directement par un
    // sous-chunk MCLY (ou MCAL) auto-descriptif, avant/à la place de la
    // convention classique (en-tête 128 octets, champ `flags` en tête).
    if data.len() >= 8
        && (match_fourcc(&data[0..4], FOURCC_MCLY) || match_fourcc(&data[0..4], FOURCC_MCAL))
    {
        return Ok(parse_mcnk_split_body(data));
    }

    if data.len() < 128 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "En-tête MCNK trop court",
        ));
    }

    let flags = u32::from_le_bytes(data[0..4].try_into().unwrap());
    let index_x = u32::from_le_bytes(data[4..8].try_into().unwrap());
    let index_y = u32::from_le_bytes(data[8..12].try_into().unwrap());
    let n_layers = u32::from_le_bytes(data[12..16].try_into().unwrap());
    let n_doodad_refs = u32::from_le_bytes(data[16..20].try_into().unwrap());
    let ofs_mcvt = u32::from_le_bytes(data[20..24].try_into().unwrap()) as usize;
    let ofs_mcnr = u32::from_le_bytes(data[24..28].try_into().unwrap()) as usize;
    let ofs_mcly = u32::from_le_bytes(data[28..32].try_into().unwrap()) as usize;
    let ofs_mcal = u32::from_le_bytes(data[36..40].try_into().unwrap()) as usize;
    let size_mcal = u32::from_le_bytes(data[40..44].try_into().unwrap()) as usize;
    let area_id = u32::from_le_bytes(data[52..56].try_into().unwrap());
    let holes = u16::from_le_bytes(data[60..62].try_into().unwrap());

    // Position canonique WoW (offset 104..116)
    let pos_y = f32::from_le_bytes(data[104..108].try_into().unwrap());
    let pos_x = f32::from_le_bytes(data[108..112].try_into().unwrap());
    let pos_z = f32::from_le_bytes(data[112..116].try_into().unwrap());

    let mut heights = [0.0f32; VERTICES_PER_CHUNK];
    let mut normals = [[0.0f32, 0.0f32, 1.0f32]; VERTICES_PER_CHUNK];
    let mut layers = Vec::new();
    let mut raw_mcal = Vec::new();

    // TSK-1268 : en 4.4, les decalages MCVT/MCNR de l'en-tete sont peu fiables (`decalage_de_sous_bloc`).
    let (ofs_mcvt, ofs_mcnr) = (decalage_de_sous_bloc(data, ofs_mcvt, FOURCC_MCVT), decalage_de_sous_bloc(data, ofs_mcnr, FOURCC_MCNR));

    // 1. Parsing MCVT (hauteurs de terrain)
    if ofs_mcvt > 0 && ofs_mcvt < data.len() {
        let mcvt_data = &data[ofs_mcvt..];
        let skip = if mcvt_data.len() >= 8 && match_fourcc(&mcvt_data[0..4], FOURCC_MCVT) {
            8
        } else {
            0
        };
        let src = &mcvt_data[skip..];
        if src.len() >= VERTICES_PER_CHUNK * 4 {
            for (i, chunk) in src[..VERTICES_PER_CHUNK * 4].as_chunks::<4>().0.iter().enumerate() {
                let h = f32::from_le_bytes(*chunk);
                heights[i] = if h.is_finite() { h } else { 0.0 };
            }
        }
    }

    // 2. Parsing MCNR (normales de terrain)
    if ofs_mcnr > 0 && ofs_mcnr < data.len() {
        let mcnr_data = &data[ofs_mcnr..];
        let skip = if mcnr_data.len() >= 8 && match_fourcc(&mcnr_data[0..4], FOURCC_MCNR) {
            8
        } else {
            0
        };
        let src = &mcnr_data[skip..];
        if src.len() >= VERTICES_PER_CHUNK * 3 {
            // TSK-1416 : ordre des octets (nord, ouest, haut) : la composante verticale est le
            // TROISIEME octet. L'ancien decodage la prenait au deuxieme (lecture litterale de
            // « X, Z, Y » du wiki) : mesure sur 30 tuiles reelles de Dun Morogh
            // (`tests_tsk1416::tsk1416_mesure_des_bords`), produit scalaire moyen avec la normale
            // geometrique du maillage 0,20 avec l'ancien ordre, 0,998 avec celui-ci (comme noggit).
            for i in 0..VERTICES_PER_CHUNK {
                let nx = (src[i * 3] as i8) as f32 / 127.0;
                let ny = (src[i * 3 + 1] as i8) as f32 / 127.0;
                let nz = (src[i * 3 + 2] as i8) as f32 / 127.0;

                let len = (nx * nx + ny * ny + nz * nz).sqrt();
                if len > 0.0001 {
                    normals[i] = [nx / len, ny / len, nz / len];
                } else {
                    normals[i] = [0.0, 0.0, 1.0];
                }
            }
        }
    }

    // 3. Parsing MCLY (couches de textures)
    if ofs_mcly > 0 && ofs_mcly < data.len() && n_layers > 0 {
        let mcly_data = &data[ofs_mcly..];
        let skip = if mcly_data.len() >= 8 && match_fourcc(&mcly_data[0..4], FOURCC_MCLY) {
            8
        } else {
            0
        };
        let src = &mcly_data[skip..];
        let max_layers = (n_layers as usize).min(4);
        let needed_bytes = max_layers * 16;
        if src.len() >= needed_bytes {
            for chunk in src[..needed_bytes].as_chunks::<16>().0.iter() {
                layers.push(TextureLayer {
                    texture_id: u32::from_le_bytes(chunk[0..4].try_into().unwrap()),
                    flags: u32::from_le_bytes(chunk[4..8].try_into().unwrap()),
                    offset_mcal: u32::from_le_bytes(chunk[8..12].try_into().unwrap()),
                    effect_id: u32::from_le_bytes(chunk[12..16].try_into().unwrap()),
                });
            }
        }
    }

    // 4. Parsing MCAL (alpha maps)
    if ofs_mcal > 0 && ofs_mcal < data.len() {
        let mcal_data = &data[ofs_mcal..];
        if mcal_data.len() >= 8 && match_fourcc(&mcal_data[0..4], FOURCC_MCAL) {
            let chunk_size = u32::from_le_bytes(mcal_data[4..8].try_into().unwrap()) as usize;
            let available = (mcal_data.len() - 8).min(chunk_size);
            raw_mcal = mcal_data[8..8 + available].to_vec();
        } else {
            let available = if size_mcal > 0 {
                size_mcal.min(mcal_data.len())
            } else {
                mcal_data.len()
            };
            raw_mcal = mcal_data[..available].to_vec();
        }
    }

    let alpha_maps = decode_alpha_maps_avec(&layers, &raw_mcal, grand_alpha);

    // TSK-1386 : MCCV (en-tete : decalage a 0x74), BGRA par sommet.
    let ofs_mccv = decalage_de_sous_bloc(data, u32::from_le_bytes(data[116..120].try_into().unwrap()) as usize, FOURCC_MCCV);
    let couleurs = data
        .get(ofs_mccv + 8..ofs_mccv + 8 + VERTICES_PER_CHUNK * 4)
        .filter(|_| ofs_mccv > 0 && match_fourcc(&data[ofs_mccv..ofs_mccv + 4], FOURCC_MCCV))
        .map(|o| o.as_chunks::<4>().0.iter().map(|v| [v[2], v[1], v[0]].map(|c| f32::from(c) / 255.0)).collect())
        .unwrap_or_default();

    Ok(MapChunk {
        flags,
        index_x,
        index_y,
        n_layers,
        n_doodad_refs,
        area_id,
        holes,
        position: [pos_y, pos_x, pos_z],
        heights,
        normals,
        layers,
        alpha_maps,
        couleurs,
    })
}

/// Extrait une suite de chaînes null-terminated depuis un slice binaire
fn parse_null_terminated_strings(data: &[u8]) -> Vec<String> {
    let mut strings = Vec::new();
    let mut start = 0;

    for (i, &b) in data.iter().enumerate() {
        if b == 0 {
            if i > start {
                if let Ok(s) = std::str::from_utf8(&data[start..i]) {
                    if !s.is_empty() {
                        strings.push(s.to_string());
                    }
                }
            }
            start = i + 1;
        }
    }

    strings
}

/// Extrait une chaîne null-terminated à un offset précis
fn extract_string_at(data: &[u8], offset: usize) -> String {
    if offset >= data.len() {
        return String::new();
    }
    let slice = &data[offset..];
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    std::str::from_utf8(&slice[..end])
        .unwrap_or("")
        .to_string()
}

#[cfg(test)]
mod tests {
    /// TSK-840 : une couche compressee decode exactement 4096 octets quand le compte d'une plage est `cmd & 0x7F`.
    #[test]
    fn la_couche_alpha_compressee_se_decode_sans_decalage() {
        let base = TextureLayer { texture_id: 0, flags: 0, offset_mcal: 0, effect_id: 0 };
        let couche = TextureLayer { texture_id: 1, flags: 0x100 | 0x200, offset_mcal: 0, effect_id: 0 };
        // 32 plages de 127 octets a 200, une plage de 32 octets a 7 : 4064 + 32 = 4096.
        let mut mcal = Vec::new();
        for _ in 0..32 {
            mcal.extend_from_slice(&[0x80 | 127, 200]);
        }
        mcal.extend_from_slice(&[0x80 | 32, 7]);
        // Une plage recopiee : 3 octets litteraux apres (ne doivent pas etre lus pour cette couche).
        let cartes = decode_alpha_maps(&[base, couche], &mcal);
        assert_eq!(cartes.len(), 1);
        assert!(cartes[0][..4064].iter().all(|&v| v == 200));
        assert!(cartes[0][4064..].iter().all(|&v| v == 7));
        // Plage recopiee : 0x03 puis 3 octets.
        let mut brut = vec![0x03, 1, 2, 3];
        for _ in 0..31 {
            brut.extend_from_slice(&[0x80 | 127, 9]);
        }
        brut.extend_from_slice(&[0x80 | 126, 9]); // 3 + 31*127 + 126 = 4066 ... complete par la derniere plage
        let c2 = decode_alpha_maps(&[TextureLayer { texture_id: 0, flags: 0, offset_mcal: 0, effect_id: 0 }, couche], &brut);
        assert_eq!(&c2[0][..4], &[1, 2, 3, 9]);
    }
    use super::*;
    use quest3d_mpq::MpqSet;
    use std::path::Path;

    #[test]
    fn test_chunk_mesh_triangulation_counts() {
        let chunk = MapChunk::default();
        let mesh = chunk.triangulate(32, 49, 0.0, 0.0, false);

        assert_eq!(mesh.positions.len(), 145);
        assert_eq!(mesh.normals.len(), 145);
        assert_eq!(mesh.uvs.len(), 145);
        // 64 quads * 4 triangles * 3 indices = 768 indices
        assert_eq!(mesh.indices.len(), 768);
        assert_eq!(mesh.indices.len() / 3, 256);

        // Vérification de la validité de tous les indices
        for &idx in &mesh.indices {
            assert!((idx as usize) < 145, "Index hors limites: {}", idx);
        }
    }

    #[test]
    fn test_hole_masking() {
        let chunk = MapChunk {
            holes: 0x0001, // Trou sur le premier bloc 2x2 (quads (0,0), (0,1), (1,0), (1,1))
            ..Default::default()
        };

        assert!(chunk.is_hole(0, 0));
        assert!(chunk.is_hole(0, 1));
        assert!(chunk.is_hole(1, 0));
        assert!(chunk.is_hole(1, 1));
        assert!(!chunk.is_hole(2, 2));

        let mesh_with_holes = chunk.triangulate(32, 49, 0.0, 0.0, false);
        // 60 quads restants * 4 triangles * 3 indices = 720 indices
        assert_eq!(mesh_with_holes.indices.len(), 60 * 4 * 3);

        let mesh_include_holes = chunk.triangulate(32, 49, 0.0, 0.0, true);
        assert_eq!(mesh_include_holes.indices.len(), 768);
    }

    #[test]
    fn test_synthetic_adt_parsing() {
        let mut data = Vec::new();

        // 1. MVER
        data.extend_from_slice(b"MVER");
        data.extend_from_slice(&4u32.to_le_bytes());
        data.extend_from_slice(&18u32.to_le_bytes());

        // 2. MTEX
        let tex_str = b"Tileset\\Elwynn\\ElwynnCobblestone.blp\0Tileset\\Elwynn\\ElwynnGrass.blp\0";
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

        // 5. MODF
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

        // 6. MCNK chunk synthétique
        let mut mcnk_body = vec![0u8; 128]; // En-tête MCNK
        mcnk_body[0..4].copy_from_slice(&0u32.to_le_bytes()); // flags
        mcnk_body[4..8].copy_from_slice(&0u32.to_le_bytes()); // index_x = 0
        mcnk_body[8..12].copy_from_slice(&0u32.to_le_bytes()); // index_y = 0
        mcnk_body[12..16].copy_from_slice(&2u32.to_le_bytes()); // n_layers = 2
        mcnk_body[20..24].copy_from_slice(&128u32.to_le_bytes()); // ofs_mcvt = 128
        mcnk_body[24..28].copy_from_slice(&(128 + 8 + 580u32).to_le_bytes()); // ofs_mcnr
        mcnk_body[28..32].copy_from_slice(&(128 + 8 + 580 + 8 + 448u32).to_le_bytes()); // ofs_mcly
        mcnk_body[36..40].copy_from_slice(&(128 + 8 + 580 + 8 + 448 + 8 + 32u32).to_le_bytes()); // ofs_mcal
        mcnk_body[40..44].copy_from_slice(&4096u32.to_le_bytes()); // size_mcal
        mcnk_body[104..108].copy_from_slice(&200.0f32.to_le_bytes()); // pos Y
        mcnk_body[108..112].copy_from_slice(&100.0f32.to_le_bytes()); // pos X
        mcnk_body[112..116].copy_from_slice(&42.0f32.to_le_bytes()); // pos Z base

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
            mcnk_body.extend_from_slice(&[0u8, 0u8, 127u8]); // Normale verticale (3e octet, TSK-1416)
        }
        mcnk_body.extend_from_slice(&[0u8; 13]); // Padding

        // Sous-chunk MCLY
        mcnk_body.extend_from_slice(b"MCLY");
        mcnk_body.extend_from_slice(&32u32.to_le_bytes());
        // Layer 0: texture 0, no alpha
        mcnk_body.extend_from_slice(&0u32.to_le_bytes());
        mcnk_body.extend_from_slice(&0u32.to_le_bytes());
        mcnk_body.extend_from_slice(&0u32.to_le_bytes());
        mcnk_body.extend_from_slice(&0u32.to_le_bytes());
        // Layer 1: texture 1, uncompressed 8-bit alpha (flags 0x100)
        mcnk_body.extend_from_slice(&1u32.to_le_bytes());
        mcnk_body.extend_from_slice(&0x100u32.to_le_bytes());
        mcnk_body.extend_from_slice(&0u32.to_le_bytes());
        mcnk_body.extend_from_slice(&0u32.to_le_bytes());

        // Sous-chunk MCAL
        mcnk_body.extend_from_slice(b"MCAL");
        mcnk_body.extend_from_slice(&4096u32.to_le_bytes());
        mcnk_body.extend_from_slice(&vec![128u8; 4096]);

        data.extend_from_slice(b"MCNK");
        data.extend_from_slice(&(mcnk_body.len() as u32).to_le_bytes());
        data.extend_from_slice(&mcnk_body);

        // Parsing
        let adt = AdtTile::parse(&data).expect("Parsing ADT synthétique");
        assert_eq!(adt.version, 18);
        assert_eq!(adt.textures.len(), 2);
        assert_eq!(adt.textures[0], "Tileset\\Elwynn\\ElwynnCobblestone.blp");
        assert_eq!(adt.doodad_names.len(), 1);
        assert_eq!(adt.doodad_placements.len(), 1);
        assert_eq!(adt.doodad_placements[0].unique_id, 1001);
        assert_eq!(adt.wmo_placements.len(), 1);
        assert_eq!(adt.wmo_placements[0].unique_id, 2001);
        assert_eq!(adt.chunks.len(), 1);

        let chunk = &adt.chunks[0];
        assert_eq!(chunk.position[2], 42.0);
        assert_eq!(chunk.heights[10], 1.0);
        assert_eq!(chunk.layers.len(), 2);
        assert_eq!(chunk.alpha_maps.len(), 1);
        assert_eq!(chunk.alpha_maps[0].len(), 4096);
        assert_eq!(chunk.alpha_maps[0][0], 128);

        // Triangulation
        let tile_mesh = adt.triangulate(32, 49, 0.0, 0.0, false);
        assert_eq!(tile_mesh.positions.len(), 145);
        assert_eq!(tile_mesh.indices.len(), 768);
        assert_eq!(tile_mesh.chunk_index_offsets.len(), 1);

        // Sommet NW (outer row 0, col 0)
        assert_eq!(tile_mesh.uvs[0], [0.0, 0.0]);
        // Sommet NE (outer row 0, col 8)
        assert_eq!(tile_mesh.uvs[8], [1.0 / 16.0, 0.0]);
        // Sommet SW (outer row 8, col 0)
        assert_eq!(tile_mesh.uvs[8 * 17], [0.0, 1.0 / 16.0]);
        // Sommet SE (outer row 8, col 8)
        assert_eq!(tile_mesh.uvs[8 * 17 + 8], [1.0 / 16.0, 1.0 / 16.0]);
    }

    #[test]
    fn test_read_real_wotlk_adt() {
        let wotlk_data = quest3d_mpq::chemin_du_client_de_test();
        let wotlk_enus = quest3d_mpq::chemin_enus_du_client_de_test();

        if !Path::new(wotlk_data).existe() {
            eprintln!("Dossier WotLK non trouvé sur ce poste, test ignoré");
            return;
        }

        let mpq_set = MpqSet::open(wotlk_data, &[wotlk_enus]).expect("Ouverture MpqSet WotLK");
        assert!(mpq_set.archive_count() > 0);

        // Lecture de la tuile ADT Azeroth_32_49 (Elwynn Forest / Goldshire)
        let adt_path = r"World\Maps\Azeroth\Azeroth_32_49.adt";
        let adt_bytes_opt = mpq_set.read(adt_path);

        if let Some(adt_bytes) = adt_bytes_opt {
            println!("Lecture de {} : {} octets", adt_path, adt_bytes.len());
            let adt = AdtTile::parse(&adt_bytes).expect("Parsing Azeroth_32_49.adt");
            println!("ADT parsé avec succès : version {}", adt.version);
            println!("Nombre de textures de sol : {}", adt.textures.len());
            for (idx, tex) in adt.textures.iter().enumerate() {
                println!("  Texture [{}]: {}", idx, tex);
            }
            println!("Nombre de doodads M2 référencés : {}", adt.doodad_names.len());
            println!("Nombre de placements M2 (MDDF) : {}", adt.doodad_placements.len());
            println!("Nombre de WMO référencés : {}", adt.wmo_names.len());
            for (idx, wmo) in adt.wmo_names.iter().enumerate() {
                println!("  WMO [{}]: {}", idx, wmo);
            }
            println!("Nombre de placements WMO (MODF) : {}", adt.wmo_placements.len());
            println!("Nombre de chunks MCNK : {}", adt.chunks.len());

            // Test de continuité des HAUTEURS entre chunks adjacents
            for mode in ["row_major (i = row*16 + col)", "col_major (i = col*16 + row)"] {
                let get_chunk_by_rc = |r: usize, c: usize| -> &MapChunk {
                    let idx = match mode {
                        "row_major (i = row*16 + col)" => r * 16 + c,
                        "col_major (i = col*16 + row)" => c * 16 + r,
                        _ => 0,
                    };
                    &adt.chunks[idx]
                };

                // 1. Continuité Est-Ouest : bord droit (col=8) de (r, c) vs bord gauche (col=0) de (r, c+1)
                let mut max_err_h = 0.0f32;
                let mut sum_err_h = 0.0f32;
                let mut count_h = 0;
                for r in 0..16 {
                    for c in 0..15 {
                        let c1 = get_chunk_by_rc(r, c);
                        let c2 = get_chunk_by_rc(r, c + 1);
                        for row_v in 0..=8 {
                            let h1 = c1.position[2] + c1.heights[row_v * 17 + 8];
                            let h2 = c2.position[2] + c2.heights[row_v * 17];
                            let err = (h1 - h2).abs();
                            max_err_h = max_err_h.max(err);
                            sum_err_h += err;
                            count_h += 1;
                        }
                    }
                }

                // 2. Continuité Nord-Sud : bord bas (row=8) de (r, c) vs bord haut (row=0) de (r+1, c)
                let mut max_err_v = 0.0f32;
                let mut sum_err_v = 0.0f32;
                let mut count_v = 0;
                for r in 0..15 {
                    for c in 0..16 {
                        let c1 = get_chunk_by_rc(r, c);
                        let c2 = get_chunk_by_rc(r + 1, c);
                        for col_v in 0..=8 {
                            let h1 = c1.position[2] + c1.heights[8 * 17 + col_v];
                            let h2 = c2.position[2] + c2.heights[col_v]; // ligne 0 du morceau du dessous
                            let err = (h1 - h2).abs();
                            max_err_v = max_err_v.max(err);
                            sum_err_v += err;
                            count_v += 1;
                        }
                    }
                }

                println!(
                    "HEIGHT TEST [{}]: H_err(max={:.4}, avg={:.4}), V_err(max={:.4}, avg={:.4})",
                    mode, max_err_h, sum_err_h / count_h as f32, max_err_v, sum_err_v / count_v as f32
                );
            }

            let mut chunks_with_alpha = 0;
            let mut total_alpha_maps = 0;
            for (idx, chunk) in adt.chunks.iter().enumerate() {
                if !chunk.alpha_maps.is_empty() {
                    chunks_with_alpha += 1;
                    total_alpha_maps += chunk.alpha_maps.len();
                }
                if idx < 5 || (chunk.layers.len() > 1 && idx < 30) {
                    println!(
                        "  Chunk [{},{}]: {} layers, {} alpha maps",
                        chunk.index_x, chunk.index_y, chunk.layers.len(), chunk.alpha_maps.len()
                    );
                    for (l_idx, l) in chunk.layers.iter().enumerate() {
                        println!(
                            "    Layer {}: tex_id={}, flags=0x{:X} (use_alpha={}, compressed={}), ofs_mcal={}",
                            l_idx, l.texture_id, l.flags, l.use_alpha(), l.compressed_alpha(), l.offset_mcal
                        );
                    }
                    for (a_idx, a) in chunk.alpha_maps.iter().enumerate() {
                        let non_zero = a.iter().filter(|&&v| v > 0).count();
                        println!("    AlphaMap {}: len={}, non_zero_bytes={}", a_idx, a.len(), non_zero);
                    }
                }
            }
            println!("Summary: {}/256 chunks with alpha, {} total alpha maps", chunks_with_alpha, total_alpha_maps);

            assert_eq!(adt.chunks.len(), 256, "Un ADT complet doit contenir 256 chunks MCNK");
            assert!(!adt.textures.is_empty(), "L'ADT doit référencer au moins une texture");

            // Triangulation du premier chunk
            let chunk0 = adt.get_chunk(0, 0).expect("Chunk 0,0 présent");
            let chunk0_mesh = chunk0.triangulate(32, 49, 0.0, 0.0, false);
            assert_eq!(chunk0_mesh.positions.len(), 145);
            assert!(chunk0_mesh.indices.len() <= 768);

            // Triangulation de la tuile entière
            let full_mesh = adt.triangulate(32, 49, 0.0, 0.0, false);
            println!(
                "Maillage de tuile complet : {} sommets, {} indices ({} triangles)",
                full_mesh.positions.len(),
                full_mesh.indices.len(),
                full_mesh.indices.len() / 3
            );
            assert_eq!(full_mesh.positions.len(), 256 * 145);
            assert_eq!(full_mesh.chunk_index_offsets.len(), 256);
        } else {
            // Test alternatif avec Kalimdor
            let kal_path = r"World\Maps\Kalimdor\Kalimdor_32_32.adt";
            if let Some(adt_bytes) = mpq_set.read(kal_path) {
                let adt = AdtTile::parse(&adt_bytes).expect("Parsing Kalimdor_32_32.adt");
                assert_eq!(adt.chunks.len(), 256);
            }
        }
    }

    #[test]
    fn test_read_real_mop_split_adt() {
        // TSK-336 : tuile Pandaria réellement scindée (root + _tex0 + _obj0)
        // dans un client MoP, pour valider `is_split_root`/`merge_split` et
        // le layout headerless de `parse_mcnk_split_body` sur des données
        // réelles (et pas seulement synthétiques).
        let mop_archive_path = &quest3d_mpq::wow("clients/mop - 5/world-002.MPQ");

        if !Path::new(mop_archive_path).existe() {
            eprintln!("Archive MoP non trouvée sur ce poste, test ignoré");
            return;
        }

        let archive = quest3d_mpq::MpqArchive::open(mop_archive_path).expect("Ouverture world-002.MPQ");

        let root_path = r"World\Maps\OrgrimmarGunshipPandariaStart\OrgrimmarGunshipPandariaStart_42_28.adt";
        let tex0_path = r"World\Maps\OrgrimmarGunshipPandariaStart\OrgrimmarGunshipPandariaStart_42_28_tex0.adt";
        let obj0_path = r"World\Maps\OrgrimmarGunshipPandariaStart\OrgrimmarGunshipPandariaStart_42_28_obj0.adt";

        let root_bytes = archive
            .read_file(root_path)
            .expect("lecture root")
            .expect("root présent");
        let tex0_bytes = archive
            .read_file(tex0_path)
            .expect("lecture tex0")
            .expect("tex0 présent");
        let obj0_bytes = archive
            .read_file(obj0_path)
            .expect("lecture obj0")
            .expect("obj0 présent");

        let mut root = AdtTile::parse(&root_bytes).expect("Parsing root scindé");
        assert!(
            root.is_split_root(),
            "Cette tuile MoP doit être détectée comme root scindé (MCIN absent)"
        );
        assert_eq!(root.chunks.len(), 256, "Un ADT complet doit contenir 256 chunks MCNK");

        let tex0 = AdtTile::parse(&tex0_bytes).expect("Parsing _tex0.adt");
        let obj0 = AdtTile::parse(&obj0_bytes).expect("Parsing _obj0.adt");

        root.merge_split(Some(&tex0), Some(&obj0));

        assert!(
            !root.textures.is_empty(),
            "Après fusion, la tuile doit référencer des textures de sol (issues de _tex0)"
        );
        let layered_chunks = root.chunks.iter().filter(|c| !c.layers.is_empty()).count();
        assert!(
            layered_chunks > 0,
            "Après fusion, au moins un chunk MCNK doit porter des couches de texture"
        );

        // Triangulation de la tuile fusionnée : le mesh (heights/normales, côté
        // root) doit rester intact indépendamment de la fusion des textures.
        let full_mesh = root.triangulate(42, 28, 0.0, 0.0, false);
        assert_eq!(full_mesh.positions.len(), 256 * 145);
        assert_eq!(full_mesh.chunk_index_offsets.len(), 256);
    }
}

#[cfg(test)]
mod tests_tsk772 {
    use super::*;

    fn couche(offset: u32) -> TextureLayer {
        TextureLayer { texture_id: 0, flags: 0x100, offset_mcal: offset, effect_id: 0 }
    }

    #[test]
    fn deux_couches_4_bits_ne_se_melangent_pas() {
        // Couche 0 sans alpha, couches 1 et 2 de 2048 octets chacune (4 bits) : MCAL = 4096 octets.
        let layers = [TextureLayer::default(), couche(0), couche(2048)];
        let mut mcal = vec![0x21u8; 2048]; // couche 1 : quartets 1 puis 2
        mcal.extend(vec![0xF0u8; 2048]); // couche 2 : quartets 0 puis 15
        let maps = decode_alpha_maps(&layers, &mcal);
        assert_eq!(maps.len(), 2);
        assert_eq!(&maps[0][..4], &[17, 34, 17, 34], "couche 1 = ses propres quartets");
        assert!(maps[0].iter().all(|&v| v == 17 || v == 34), "aucun octet de la couche 2 ne fuit dans la 1");
        assert_eq!(&maps[1][..4], &[0, 255, 0, 255]);
    }

    #[test]
    fn une_couche_8_bits_garde_ses_4096_octets() {
        let layers = [TextureLayer::default(), couche(0), couche(4096)];
        let mut mcal = vec![7u8; 4096];
        mcal.extend(vec![9u8; 4096]);
        let maps = decode_alpha_maps(&layers, &mcal);
        assert!(maps[0].iter().all(|&v| v == 7));
        assert!(maps[1].iter().all(|&v| v == 9));
    }
}

#[cfg(test)]
mod tests_tsk956 {
    use super::*;

    /// TSK-956 : une couche de 4096 octets est du 4 bits (deux couches) quand le WDT le dit.
    #[test]
    fn le_drapeau_wdt_tranche_entre_4_et_8_bits() {
        let base = TextureLayer { texture_id: 0, flags: 0, offset_mcal: 0, effect_id: 0 };
        let couche = TextureLayer { texture_id: 1, flags: 0x100, offset_mcal: 0, effect_id: 0 };
        let mcal = vec![0x21u8; 4096];
        let huit = decode_alpha_maps_avec(&[base, couche], &mcal, Some(true));
        assert_eq!(huit[0][0], 0x21);
        let quatre = decode_alpha_maps_avec(&[base, couche], &mcal, Some(false));
        assert_eq!((quatre[0][0], quatre[0][1]), (17, 34));
        let devine = decode_alpha_maps_avec(&[base, couche], &mcal, None);
        assert_eq!(devine[0][0], 0x21);
    }
}

#[cfg(test)]
mod tests_tsk1222 {
    use super::AdtTile;

    fn bloc(o: &mut Vec<u8>, id: &[u8; 4], corps: &[u8]) {
        o.extend(id.iter().rev());
        o.extend_from_slice(&(corps.len() as u32).to_le_bytes());
        o.extend_from_slice(corps);
    }

    /// Disposition relevee sur `Azeroth_32_48_obj0/_tex0.adt` de Cataclysm Classic 4.4.2 : aucune table de
    /// noms, MDDF 0x40 et MODF 0x8 donnent des FileDataID, `MDID` les textures.
    #[test]
    fn placements_et_textures_par_file_data_id() {
        let mut o = Vec::new();
        bloc(&mut o, b"MVER", &18u32.to_le_bytes());
        let mut mddf = Vec::new();
        for (id, drapeaux) in [(195951u32, 0x40u16), (189929, 0x240), (195951, 0x40)] {
            let mut e = [0u8; 36];
            e[0..4].copy_from_slice(&id.to_le_bytes());
            e[34..36].copy_from_slice(&drapeaux.to_le_bytes());
            mddf.extend_from_slice(&e);
        }
        bloc(&mut o, b"MDDF", &mddf);
        let mut e = [0u8; 64];
        e[0..4].copy_from_slice(&107202u32.to_le_bytes());
        e[56..58].copy_from_slice(&0x8u16.to_le_bytes());
        bloc(&mut o, b"MODF", &e);
        bloc(&mut o, b"MDID", &[187115u32, 187138].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
        let t = AdtTile::parse(&o).unwrap();
        assert_eq!(t.doodad_names, ["fdid:195951", "fdid:189929"]);
        assert_eq!(t.doodad_placements.iter().map(|p| p.name_id).collect::<Vec<_>>(), [0, 1, 0]);
        assert_eq!(t.wmo_names, ["fdid:107202"]);
        assert_eq!(t.wmo_placements[0].name_id, 0);
        assert_eq!(t.textures, ["fdid:187115", "fdid:187138"]);
    }
}

#[cfg(test)]
mod tests_tsk1276 {
    use super::{decalage_de_sous_bloc, FOURCC_MCNR, FOURCC_MCVT};

    /// Corps de MCNK : en-tete de 128 octets puis MCVT (580) et MCNR (8).
    fn corps() -> Vec<u8> {
        let mut d = vec![0u8; 128];
        d.extend_from_slice(FOURCC_MCVT);
        d.extend_from_slice(&580u32.to_le_bytes());
        d.extend(std::iter::repeat_n(1u8, 580));
        d.extend_from_slice(FOURCC_MCNR);
        d.extend_from_slice(&8u32.to_le_bytes());
        d.extend_from_slice(&[2; 8]);
        d
    }

    #[test]
    fn le_decalage_de_l_en_tete_sert_s_il_est_juste_sinon_le_sous_bloc_est_cherche() {
        let d = corps();
        // 3.3.5 : le decalage pointe apres l'etiquette (8 octets avant) ou sur elle.
        assert_eq!(decalage_de_sous_bloc(&d, 136, FOURCC_MCVT), 136);
        assert_eq!(decalage_de_sous_bloc(&d, 128, FOURCC_MCVT), 128);
        // 4.4 : nul, hors du bloc, residuel.
        assert_eq!(decalage_de_sous_bloc(&d, 0, FOURCC_MCVT), 128);
        assert_eq!(decalage_de_sous_bloc(&d, 61_680, FOURCC_MCVT), 128);
        assert_eq!(decalage_de_sous_bloc(&d, 300, FOURCC_MCNR), 716);
        assert_eq!(decalage_de_sous_bloc(&d[..128], 0, FOURCC_MCVT), 0, "absent");
    }
}

#[cfg(test)]
mod tests_tsk1416 {
    use super::*;
    use std::collections::HashMap;

    /// TSK-1416 : un MCNR (0, 0, 127) est une normale verticale (+Y en scene), un (127, 0, 0)
    /// pointe au nord (-Z en scene), un (0, 127, 0) a l'ouest (-X en scene).
    #[test]
    fn tsk1416_le_troisieme_octet_mcnr_est_la_verticale() {
        let mut corps = vec![0u8; 128];
        corps[20..24].copy_from_slice(&128u32.to_le_bytes()); // ofs_mcvt (en-tete compris)
        corps[24..28].copy_from_slice(&(128 + 8 + 580u32).to_le_bytes()); // ofs_mcnr
        corps.extend_from_slice(b"TVCM");
        corps.extend_from_slice(&580u32.to_le_bytes());
        corps.extend_from_slice(&[0u8; 580]);
        corps.extend_from_slice(b"RNCM");
        corps.extend_from_slice(&448u32.to_le_bytes());
        for i in 0..VERTICES_PER_CHUNK {
            corps.extend_from_slice(match i {
                0 => &[127u8, 0, 0],
                1 => &[0u8, 127, 0],
                _ => &[0u8, 0, 127],
            });
        }
        corps.extend_from_slice(&[0u8; 13]);
        let chunk = parse_mcnk_chunk(&corps, None).expect("MCNK synthetique");
        let m = chunk.triangulate(32, 32, 0.0, 0.0, true);
        let proche = |a: [f32; 3], b: [f32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-4);
        assert!(proche(m.normals[2], [0.0, 1.0, 0.0]), "verticale : {:?}", m.normals[2]);
        assert!(proche(m.normals[0], [0.0, 0.0, -1.0]), "nord : {:?}", m.normals[0]);
        assert!(proche(m.normals[1], [-1.0, 0.0, 0.0]), "ouest : {:?}", m.normals[1]);
    }

    /// TSK-1416 (mesure) : sur un bloc de tuiles reelles, compare au bord partage de deux chunks
    /// (meme tuile ou tuiles voisines) les hauteurs et les normales MCNR, et compare les normales
    /// MCNR aux normales geometriques du maillage.
    #[test]
    fn tsk1416_mesure_des_bords() {
        let data = quest3d_mpq::chemin_du_client_de_test();
        if !std::path::Path::new(data).exists() {
            eprintln!("[ignore] client absent");
            return;
        }
        let set = quest3d_mpq::MpqSet::open(data, &[quest3d_mpq::chemin_enus_du_client_de_test()]).unwrap();
        let continent = std::env::var("TSK1416_CARTE").unwrap_or_else(|_| "Azeroth".into());
        let (x0, x1, y0, y1) = (40u32, 45u32, 30u32, 36u32);
        // cle (x, z) quantifiee -> liste (tuile, chunk, y, normale)
        #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
        let mut bords: HashMap<(i64, i64), Vec<((u32, u32), (u32, u32), f32, [f32; 3])>> = HashMap::new();
        let (mut dot_actuel, mut dot_autre, mut n_geo) = (0f64, 0f64, 0usize);
        for tx in x0..=x1 {
            for ty in y0..=y1 {
                // fichier `Carte_{ty}_{tx}` pour `triangulate(tx, ty)`, comme `tiles.rs`
                let nom = format!("World\\Maps\\{continent}\\{continent}_{ty}_{tx}.adt");
                let Some(b) = set.read(&nom) else { continue };
                let Ok(adt) = AdtTile::parse(&b) else { continue };
                for c in &adt.chunks {
                    let m = c.triangulate(tx as i32, ty as i32, 0.0, 0.0, true);
                    // normale geometrique par sommet
                    let mut acc = vec![[0f32; 3]; m.positions.len()];
                    for t in m.indices.as_chunks::<3>().0.iter() {
                        let p = |i: u32| m.positions[i as usize];
                        let (a, bb, cc) = (p(t[0]), p(t[1]), p(t[2]));
                        let u = [bb[0] - a[0], bb[1] - a[1], bb[2] - a[2]];
                        let v = [cc[0] - a[0], cc[1] - a[1], cc[2] - a[2]];
                        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                        for &i in t {
                            for k in 0..3 {
                                acc[i as usize][k] += n[k];
                            }
                        }
                    }
                    for (i, g) in acc.iter().enumerate() {
                        let l = (g[0] * g[0] + g[1] * g[1] + g[2] * g[2]).sqrt();
                        if l < 1e-6 {
                            continue;
                        }
                        let g = [g[0] / l, g[1] / l, g[2] / l];
                        let n = m.normals[i];
                        // ordre (nord, haut, ouest) d'avant TSK-1416, pour comparaison
                        let alt = [n[1], -n[0], n[2]];
                        dot_actuel += (g[0] * n[0] + g[1] * n[1] + g[2] * n[2]) as f64;
                        dot_autre += (g[0] * alt[0] + g[1] * alt[1] + g[2] * alt[2]) as f64;
                        n_geo += 1;
                    }
                    for idx in 0..VERTICES_PER_CHUNK {
                        let (row, col) = (idx / 17, idx % 17);
                        if col > 8 || !(row == 0 || row == 8 || col == 0 || col == 8) {
                            continue;
                        }
                        let p = m.positions[idx];
                        let cle = ((p[0] * 20.0).round() as i64, (p[2] * 20.0).round() as i64);
                        bords.entry(cle).or_default().push(((tx, ty), (c.index_x, c.index_y), p[1], m.normals[idx]));
                    }
                }
            }
        }
        let angle = |a: [f32; 3], b: [f32; 3]| (a[0] * b[0] + a[1] * b[1] + a[2] * b[2]).clamp(-1.0, 1.0).acos().to_degrees();
        let (mut n_in, mut n_x, mut dh_in, mut dh_x, mut an_in, mut an_x, mut max_an_in, mut max_an_x, mut max_dh_x) =
            (0usize, 0usize, 0f64, 0f64, 0f64, 0f64, 0f32, 0f32, 0f32);
        let mut gros_x = 0usize;
        let mut gros_in = 0usize;
        for v in bords.values() {
            for i in 0..v.len() {
                for j in i + 1..v.len() {
                    let dh = (v[i].2 - v[j].2).abs();
                    let an = angle(v[i].3, v[j].3);
                    if v[i].0 == v[j].0 {
                        n_in += 1;
                        dh_in += dh as f64;
                        an_in += an as f64;
                        max_an_in = max_an_in.max(an);
                        if an > 5.0 {
                            gros_in += 1;
                        }
                    } else {
                        n_x += 1;
                        dh_x += dh as f64;
                        an_x += an as f64;
                        max_an_x = max_an_x.max(an);
                        max_dh_x = max_dh_x.max(dh);
                        if an > 5.0 {
                            gros_x += 1;
                        }
                    }
                }
            }
        }
        println!("geo: n={n_geo} dot moyen actuel={:.4} autre ordre={:.4}", dot_actuel / n_geo as f64, dot_autre / n_geo as f64);
        if n_geo > 0 {
            assert!(dot_actuel / n_geo as f64 > 0.95, "les normales MCNR decodees doivent suivre la geometrie");
        }
        println!(
            "bords meme tuile: paires={n_in} dh moyen={:.4} angle moyen={:.3} max={:.2} >5deg={gros_in}",
            dh_in / n_in.max(1) as f64,
            an_in / n_in.max(1) as f64,
            max_an_in
        );
        println!(
            "bords entre tuiles: paires={n_x} dh moyen={:.4} max={:.3} angle moyen={:.3} max={:.2} >5deg={gros_x}",
            dh_x / n_x.max(1) as f64,
            max_dh_x,
            an_x / n_x.max(1) as f64,
            max_an_x
        );
    }
}
