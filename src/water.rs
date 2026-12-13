#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use bevy::asset::{Asset, RenderAssetUsages};
use bevy::pbr::{Material, MaterialPipeline, MaterialPipelineKey};
use bevy::prelude::*;
use bevy::reflect::TypePath;
use bevy::render::mesh::{Indices, MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::render::render_resource::{
    AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError,
};
use bevy::shader::ShaderRef;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;

use crate::coords::{tile_center_world, to_scene, ADT_TILE_YD};

#[derive(Deserialize)]
struct WaterChunk {
    ix: usize,
    iy: usize,
    #[serde(rename = "type")]
    kind: String,
    height: f32,
    #[serde(default)]
    mask: Option<u64>,
    /// TSK-752 : rectangle `[xOffset, yOffset, largeur, hauteur]` (en cellules)
    /// auquel se rapportent les hauteurs par sommet, et ces hauteurs
    /// ((largeur+1)*(hauteur+1), ligne par ligne). Absents des anciens exports.
    #[serde(default)]
    rect: Option<[usize; 4]>,
    #[serde(default)]
    vheights: Option<Vec<f32>>,
}

/// One WMO-internal liquid quad (MLIQ, e.g. Stormwind's moat/canals) —
/// already in mangos-world space (baked by `build_turtle_water.py`'s
/// `_wmo_quads`), unlike `WaterChunk`'s tile-local MCNK grid indices.
#[derive(Deserialize)]
struct WmoLiquidQuad {
    #[serde(rename = "type")]
    kind: String,
    v: [[f32; 3]; 4],
}

/// One translucent water mesh for a tile, grouped by liquid type
pub struct WaterSurface {
    pub mesh: Mesh,
    pub kind: String,
}

/// Boîte de collision / volume d'eau en coordonnées scène (TSK-422)
#[derive(Debug, Clone)]
pub struct WaterBox {
    pub min_x: f32,
    pub max_x: f32,
    pub min_z: f32,
    pub max_z: f32,
    pub water_y: f32,
    pub kind: String,
    /// TSK-752 : les quatre coins (scene) d'un quad de liquide WMO. Quand il est
    /// la, la requete teste le quad lui-meme et interpole sa hauteur, au lieu de
    /// l'AABB et de la hauteur moyenne : un quad tourne ou incline ne produit plus
    /// de faux positifs dans les coins vides de son rectangle englobant.
    pub quad: Option<[Vec3; 4]>,
}

/// Registre global des volumes d'eau chargés dans le monde (TSK-422)
#[derive(Resource, Default)]
pub struct WaterVolumes {
    pub tiles: HashMap<(i32, i32), Vec<WaterBox>>,
    /// TSK-1061 : emprise (min_x, max_x, min_z, max_z) de chaque tuile, pour ne tester que les
    /// tuiles qui contiennent le point au lieu de toutes les boites d'eau chargees.
    bornes: HashMap<(i32, i32), [f32; 4]>,
}

impl WaterVolumes {
    /// TSK-752 : le remplacement est explicite. Une liste vide retire l'ancien
    /// contenu de la tuile (avant, elle le laissait en place : des requetes
    /// continuaient a repondre « eau » sur une tuile rechargee sans liquide).
    pub fn insert_tile(&mut self, tile: (i32, i32), boxes: Vec<WaterBox>) {
        if boxes.is_empty() {
            self.tiles.remove(&tile);
            self.bornes.remove(&tile);
        } else {
            let mut b = [f32::MAX, f32::MIN, f32::MAX, f32::MIN];
            for w in &boxes {
                b = [b[0].min(w.min_x), b[1].max(w.max_x), b[2].min(w.min_z), b[3].max(w.max_z)];
            }
            self.bornes.insert(tile, b);
            self.tiles.insert(tile, boxes);
        }
    }

    pub fn remove_tile(&mut self, tile: &(i32, i32)) {
        self.tiles.remove(tile);
        self.bornes.remove(tile);
    }

    pub fn clear(&mut self) {
        self.tiles.clear();
        self.bornes.clear();
    }

    /// Détermine si un point est immergé dans l'eau et renvoie l'information de surface.
    /// Si plusieurs volumes d'eau couvrent ce point (ex: bassins étagés à altitudes distinctes),
    /// sélectionne la surface d'eau la plus proche au-dessus du joueur (TSK-742).
    /// TSK-1319 : hauteur de la boite d'eau la plus proche de `pos` (distance horizontale) a moins de
    /// `portee`, en sautant les tuiles dont l'emprise est plus loin que la portee ou que le meilleur
    /// candidat (avant, toutes les boites de toutes les tuiles chargees etaient parcourues a chaque image).
    pub fn surface_la_plus_proche(&self, pos: Vec3, portee: f32) -> Option<f32> {
        let distance = |min_x: f32, max_x: f32, min_z: f32, max_z: f32| {
            let dx = (min_x - pos.x).max(0.0).max(pos.x - max_x);
            let dz = (min_z - pos.z).max(0.0).max(pos.z - max_z);
            (dx * dx + dz * dz).sqrt()
        };
        let mut meilleur: Option<(f32, f32)> = None;
        for (tuile, boites) in &self.tiles {
            if let Some(e) = self.bornes.get(tuile) {
                let d = distance(e[0], e[1], e[2], e[3]);
                if d > portee || meilleur.is_some_and(|(m, _)| d >= m) {
                    continue;
                }
            }
            for b in boites {
                let d = distance(b.min_x, b.max_x, b.min_z, b.max_z);
                if d <= portee && meilleur.is_none_or(|(m, _)| d < m) {
                    meilleur = Some((d, b.water_y));
                }
            }
        }
        meilleur.map(|(_, y)| y)
    }

    pub fn get_water_at(&self, pos: Vec3) -> Option<WaterHit> {
        let mut best: Option<WaterHit> = None;
        for (tuile, boxes) in &self.tiles {
            if let Some(e) = self.bornes.get(tuile) {
                if pos.x < e[0] || pos.x > e[1] || pos.z < e[2] || pos.z > e[3] {
                    continue;
                }
            }
            for b in boxes {
                if pos.x >= b.min_x && pos.x <= b.max_x && pos.z >= b.min_z && pos.z <= b.max_z {
                    // TSK-752 : un quad WMO se teste lui-meme, hauteur interpolee.
                    let surface = match &b.quad {
                        Some(q) => match hauteur_dans_quad(q, pos.x, pos.z) {
                            Some(y) => y,
                            None => continue,
                        },
                        None => b.water_y,
                    };
                    // La surface d'eau doit être au moins au niveau des pieds/corps (marge de 0.6m)
                    if surface >= pos.y - 0.6 {
                        let depth = surface - pos.y;
                        if best.as_ref().map(|cur| depth < cur.depth).unwrap_or(true) {
                            best = Some(WaterHit {
                                water_y: surface,
                                kind: b.kind.clone(),
                                depth,
                            });
                        }
                    }
                }
            }
        }
        best
    }
}

fn z_scene_moyenne(p: &[Vec3; 4]) -> f32 {
    (p[0].y + p[1].y + p[2].y + p[3].y) / 4.0
}

/// TSK-752 : hauteur de la surface d'un quad en (x, z), `None` hors du quad.
/// Le quad est coupe en deux triangles (0,1,2) et (0,2,3), comme son maillage
/// affiche ; la hauteur est interpolee par coordonnees barycentriques.
pub fn hauteur_dans_quad(q: &[Vec3; 4], x: f32, z: f32) -> Option<f32> {
    for (a, b, c) in [(q[0], q[1], q[2]), (q[0], q[2], q[3])] {
        let d = (b.z - c.z) * (a.x - c.x) + (c.x - b.x) * (a.z - c.z);
        if d.abs() < 1e-9 {
            continue;
        }
        let l1 = ((b.z - c.z) * (x - c.x) + (c.x - b.x) * (z - c.z)) / d;
        let l2 = ((c.z - a.z) * (x - c.x) + (a.x - c.x) * (z - c.z)) / d;
        let l3 = 1.0 - l1 - l2;
        let e = -1e-4;
        if l1 >= e && l2 >= e && l3 >= e {
            return Some(l1 * a.y + l2 * b.y + l3 * c.y);
        }
    }
    None
}

/// Résultat d'une collision avec un volume d'eau
#[derive(Debug, Clone)]
pub struct WaterHit {
    pub water_y: f32,
    pub kind: String,
    pub depth: f32,
}

#[derive(Deserialize)]
struct TerrainHeightData {
    rows: usize,
    cols: usize,
    #[serde(rename = "xMin")]
    x_min: f32,
    #[serde(rename = "xMax")]
    x_max: f32,
    #[serde(rename = "yMin")]
    y_min: f32,
    #[serde(rename = "yMax")]
    y_max: f32,
    grid: Vec<Vec<f32>>,
}

impl TerrainHeightData {
    fn load(path: &Path) -> Option<Self> {
        let bytes = quest3d_plateforme::fs::read(path).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    fn get_sol(&self, wx: f32, wy: f32) -> f32 {
        if self.rows < 2 || self.cols < 2 {
            return f32::MIN;
        }
        let r = ((self.x_max - wx) / (self.x_max - self.x_min) * (self.rows - 1) as f32).round() as isize;
        let c = ((self.y_max - wy) / (self.y_max - self.y_min) * (self.cols - 1) as f32).round() as isize;
        let r_clamped = r.clamp(0, self.rows as isize - 1) as usize;
        let c_clamped = c.clamp(0, self.cols as isize - 1) as usize;
        self.grid[r_clamped][c_clamped]
    }
}

impl TerrainHeightData {
    /// TSK-756 C01 : la meme grille que `height_<tx>_<ty>.json` du bake
    /// (`wow_adt.build_heightfield`, pas de 2 -> 65x65), calculee depuis les MCVT
    /// de l'ADT deja lu. Les noeuds d'un chunk absent prennent la moyenne de la
    /// tuile, comme l'export.
    fn depuis_adt(chunks: &[quest3d_formats::adt::MapChunk], tile_x: i32, tile_y: i32) -> Self {
        let mut noeuds = vec![f32::NAN; 129 * 129];
        for c in chunks {
            let (br, bc) = (c.index_y as usize * 8, c.index_x as usize * 8);
            if br + 9 > 129 || bc + 9 > 129 {
                continue;
            }
            for r in 0..9 {
                for col in 0..9 {
                    // MCVT : 145 valeurs, les 9 coins d'une ligne sont a l'indice r*17+col.
                    noeuds[(br + r) * 129 + bc + col] = c.position[2] + c.heights[r * 17 + col];
                }
            }
        }
        let (somme, n) = noeuds.iter().filter(|v| !v.is_nan()).fold((0.0f64, 0usize), |(s, n), v| (s + *v as f64, n + 1));
        let moyenne = if n > 0 { (somme / n as f64) as f32 } else { 0.0 };
        // TSK-742 : la grille complete (129x129, un noeud tous les 4,17 yards), pas
        // l'echantillon d'un noeud sur deux (65x65) du bake. Une cellule d'eau fait
        // 4,17 yards : sur la grille du bake le « sol » d'un coin etait celui d'un
        // point jusqu'a 8 yards plus loin, d'ou des rives decoupees a contre-sens du
        // relief rendu (capture du Val d'Ammen). Ici chaque coin de cellule tombe
        // exactement sur un sommet du terrain.
        let grid: Vec<Vec<f32>> = (0..129)
            .map(|r| (0..129).map(|c| { let v = noeuds[r * 129 + c]; if v.is_nan() { moyenne } else { v } }).collect())
            .collect();
        let x_max = (32 - tile_x) as f32 * ADT_TILE_YD;
        let y_max = (32 - tile_y) as f32 * ADT_TILE_YD;
        Self { rows: 129, cols: 129, x_min: x_max - ADT_TILE_YD, x_max, y_min: y_max - ADT_TILE_YD, y_max, grid }
    }
}

/// Matrice de rotation monde d'un triplet brut MODF/MDDF (convention WoWee), identique a
/// `wowee_rot.rot_matrix` : `Rz * Ry * Rx`.
fn matrice_rotation_modf(rot: [f32; 3]) -> [[f32; 3]; 3] {
    let (tx, ty, tz) = ((-rot[2]).to_radians(), (-rot[0]).to_radians(), (rot[1] + 180.0).to_radians());
    let ((sx, cx), (sy, cy), (sz, cz)) = (tx.sin_cos(), ty.sin_cos(), tz.sin_cos());
    let rx = [[1.0, 0.0, 0.0], [0.0, cx, -sx], [0.0, sx, cx]];
    let ry = [[cy, 0.0, sy], [0.0, 1.0, 0.0], [-sy, 0.0, cy]];
    let rz = [[cz, -sz, 0.0], [sz, cz, 0.0], [0.0, 0.0, 1.0]];
    let mul = |a: [[f32; 3]; 3], b: [[f32; 3]; 3]| {
        std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum::<f32>()))
    };
    mul(mul(rz, ry), rx)
}

/// Quads de liquide d'un WMO place (`pos`, `rot` bruts du MODF), en espace monde : un quad par
/// tuile active (bit 0x08 clair), coins ordonnes (0,0) (1,0) (1,1) (0,1).
fn quads_du_wmo_place(grilles: &[quest3d_formats::wmo_liquid::GrilleLiquide], pos: [f32; 3], rot: [f32; 3]) -> Vec<WmoLiquidQuad> {
    use quest3d_formats::wmo_liquid::LIQUID_TILE;
    let r = matrice_rotation_modf(rot);
    let monde = |lx: f32, ly: f32, lz: f32| -> [f32; 3] {
        std::array::from_fn(|i| pos[i] + r[i][0] * lx + r[i][1] * ly + r[i][2] * lz)
    };
    let mut quads = Vec::new();
    for g in grilles {
        for j in 0..g.yt {
            for i in 0..g.xt {
                if g.flags[j * g.xt + i] & 0x08 != 0 {
                    continue; // tuile seche
                }
                let v: [[f32; 3]; 4] = [(0, 0), (1, 0), (1, 1), (0, 1)].map(|(di, dj)| {
                    let (ii, jj) = (i + di, j + dj);
                    monde(g.base[0] + ii as f32 * LIQUID_TILE, g.base[1] + jj as f32 * LIQUID_TILE, g.heights[jj * g.xv + ii])
                });
                // TSK-946 : la famille vient du `liquid_type` du groupe (lave des forges, vase).
                quads.push(WmoLiquidQuad { kind: g.kind.to_string(), v });
            }
        }
    }
    quads
}

/// Tuile ADT `(tx, ty)` qui contient une position monde (convention de `tile_center_world`).
fn tuile_de_la_position(x: f32, y: f32) -> (i32, i32) {
    (32 - (x / ADT_TILE_YD).ceil() as i32, 32 - (y / ADT_TILE_YD).ceil() as i32)
}

/// Grilles MLIQ par modele de WMO, lues une seule fois (un modele sans liquide est memorise vide).
fn grilles_en_cache(
    mpq: &quest3d_mpq::MpqSet,
    modele: &str,
) -> std::sync::Arc<Vec<quest3d_formats::wmo_liquid::GrilleLiquide>> {
    use std::sync::{Arc, Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<Vec<quest3d_formats::wmo_liquid::GrilleLiquide>>>>> = OnceLock::new();
    let cle = modele.trim().replace('/', "\\").to_ascii_lowercase();
    let mut cache = CACHE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    cache
        .entry(cle)
        .or_insert_with(|| Arc::new(quest3d_formats::wmo_liquid::grilles_du_wmo(|n| mpq.read(n), &modele.trim().replace('/', "\\"))))
        .clone()
}

/// TSK-756 C01 : liquide interne des WMO d'une tuile, lu dans les MPQ (MLIQ), sans
/// `wmoliquid_*.json`. Un batiment liste dans plusieurs tuiles n'est emis que par la tuile qui
/// contient sa position, pour ne pas dupliquer le liquide (meme but que `done_wmo` du script).
pub fn load_wmo_liquid_surfaces_from_mpq<'a>(
    mpq: &quest3d_mpq::MpqSet,
    placements: impl IntoIterator<Item = &'a quest3d_monde::Placement>,
    tile_x: i32,
    tile_y: i32,
    origin_x: f32,
    origin_y: f32,
) -> (Vec<WaterSurface>, Vec<WaterBox>) {
    let quads = quads_des_placements(mpq, placements, Some((tile_x, tile_y)));
    surfaces_depuis_quads(&quads, origin_x, origin_y)
}

fn quads_des_placements<'a>(
    mpq: &quest3d_mpq::MpqSet,
    placements: impl IntoIterator<Item = &'a quest3d_monde::Placement>,
    proprietaire: Option<(i32, i32)>,
) -> Vec<WmoLiquidQuad> {
    let mut quads = Vec::new();
    for p in placements {
        if !p.est_un_wmo() || p.model.is_empty() {
            continue;
        }
        if proprietaire.is_some_and(|t| tuile_de_la_position(p.pos[0], p.pos[1]) != t) {
            continue;
        }
        let grilles = grilles_en_cache(mpq, &p.model);
        quads.extend(quads_du_wmo_place(&grilles, p.pos, p.rot));
    }
    quads
}

/// TSK-756 C01 : surfaces et volumes d'eau d'une tuile, decodes depuis l'ADT du MPQ
/// (chunk MH2O, ou MCLQ des clients vanilla/TBC) sans lire `water_*.json` ni `height_*.json`. `None` si l'ADT n'a pas de
/// est illisible -- l'appelant decide du repli. Un ADT lisible sans eau donne des listes vides.
pub fn load_water_surfaces_from_adt(
    adt_bytes: &[u8],
    tile_x: i32,
    tile_y: i32,
    origin_x: f32,
    origin_y: f32,
) -> Option<(Vec<WaterSurface>, Vec<WaterBox>)> {
    let adt = quest3d_formats::adt::AdtTile::parse(adt_bytes).ok();
    load_water_surfaces_from_adt_tile(adt_bytes, adt.as_ref(), tile_x, tile_y, origin_x, origin_y)
}

/// Variante de [`load_water_surfaces_from_adt`] avec l'`AdtTile` deja parsee par le chargement du
/// terrain (`adt_loader::load_adt_tile_from_bytes`) : le relief sert a rejeter l'eau sous le sol
/// sans reparser le fichier.
pub fn load_water_surfaces_from_adt_tile(
    adt_bytes: &[u8],
    adt: Option<&quest3d_formats::adt::AdtTile>,
    tile_x: i32,
    tile_y: i32,
    origin_x: f32,
    origin_y: f32,
) -> Option<(Vec<WaterSurface>, Vec<WaterBox>)> {
    let couches = match quest3d_formats::adt_water::parse_eau(adt_bytes) {
        Ok(c) => c,
        Err(e) => {
            warn!("[eau] tuile ({tile_x}, {tile_y}) : eau illisible : {e}");
            return None;
        }
    };
    let chunks: Vec<WaterChunk> = couches
        .into_iter()
        .map(|c| WaterChunk {
            ix: c.ix,
            iy: c.iy,
            kind: c.kind.to_string(),
            height: c.height,
            mask: Some(c.mask),
            rect: Some(c.rect),
            vheights: Some(c.vheights),
        })
        .collect();
    let terrain = adt.map(|a| TerrainHeightData::depuis_adt(&a.chunks, tile_x, tile_y));
    let (surfaces, boxes, bilan) = construire_surfaces(&chunks, terrain.as_ref(), tile_x, tile_y, origin_x, origin_y);
    info!(
        "[eau] tuile ({tile_x}, {tile_y}) depuis le MPQ : {} entrees, {} cellules source, {} rejetees par le relief, {} emises",
        bilan.entrees, bilan.cellules_source, bilan.rejetees_par_le_relief, bilan.emises,
    );
    Some((surfaces, boxes))
}

/// TSK-752 : ce qu'un chargement de tuile a fait des cellules, pour le journal
/// et les tests. « Source » = cellules actives selon les donnees ; « emises » =
/// celles qui deviennent un quad. L'ecart est toujours explique.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct BilanEau {
    pub entrees: usize,
    /// Entrees sans champ `mask` : l'export ne dit pas si les 64 cellules sont
    /// reelles ou si le masque n'a pas ete lu. Le chargeur les remplit (repli
    /// historique) mais le dit ici.
    pub masque_absent: usize,
    pub masque_vide: usize,
    pub cellules_source: usize,
    pub rejetees_par_le_relief: usize,
    pub emises: usize,
    /// TSK-742 : cellules emises dont l'eau est a plus de 6 yards au-dessus du sol.
    pub flottantes: usize,
    pub terrain_present: bool,
}

/// Loads `water_<tx>_<ty>.json` (per-MCNK liquid surfaces) and builds one
/// quad-mesh per liquid type, positioned in scene space like
/// `quest3d_bake::load_terrain_mesh`.
pub fn load_water_surfaces(
    path: &Path,
    tile_x: i32,
    tile_y: i32,
    origin_x: f32,
    origin_y: f32,
) -> (Vec<WaterSurface>, Vec<WaterBox>) {
    let Ok(bytes) = quest3d_plateforme::fs::read(path) else {
        return (Vec::new(), Vec::new());
    };
    let chunks = match serde_json::from_slice::<Vec<WaterChunk>>(&bytes) {
        Ok(c) => c,
        Err(e) => {
            // TSK-752 : une erreur de lecture ne ressemble plus a une tuile sans eau.
            warn!("[eau] tuile ({tile_x}, {tile_y}) : {path:?} illisible : {e}");
            return (Vec::new(), Vec::new());
        }
    };
    // TSK-742 : heightfield du terrain, pour ne pas poser d'eau sur la terre ferme.
    let terrain_data = path.parent().and_then(|cont_dir| {
        let continent = cont_dir.file_name()?;
        let objects_dir = cont_dir.parent()?.parent()?;
        let height_path = objects_dir.join(continent).join(format!("height_{tile_x}_{tile_y}.json"));
        crate::sonde_bake::lecture("hauteurs", &height_path);
        TerrainHeightData::load(&height_path)
    });
    let (surfaces, boxes, bilan) =
        construire_surfaces(&chunks, terrain_data.as_ref(), tile_x, tile_y, origin_x, origin_y);
    if bilan.entrees > 0 {
        info!(
            "[eau] tuile ({tile_x}, {tile_y}) : {} entrees, {} sans masque (repli plein), {} masque vide, {} cellules source, {} rejetees par le relief, {} emises, terrain {}",
            bilan.entrees,
            bilan.masque_absent,
            bilan.masque_vide,
            bilan.cellules_source,
            bilan.rejetees_par_le_relief,
            bilan.emises,
            if bilan.terrain_present { "lu" } else { "ABSENT (aucun filtre de relief)" },
        );
    }
    (surfaces, boxes)
}

/// Le coeur du chargeur, sans fichier : testable sur des donnees fabriquees.
/// Profondeur (yards) a partir de laquelle l'eau est pleinement opaque ; en deca,
/// elle s'efface vers la rive (TSK-742).
const PROFONDEUR_PLEINE: f32 = 2.5;

fn construire_surfaces(
    chunks: &[WaterChunk],
    terrain: Option<&TerrainHeightData>,
    tile_x: i32,
    tile_y: i32,
    origin_x: f32,
    origin_y: f32,
) -> (Vec<WaterSurface>, Vec<WaterBox>, BilanEau) {
    let (cx, cy) = tile_center_world(tile_x, tile_y);
    let half = ADT_TILE_YD / 2.0;
    let (x_min, x_max) = (cx - half, cx + half);
    let (y_min, y_max) = (cy - half, cy + half);
    let csx = (x_max - x_min) / 16.0;
    let csy = (y_max - y_min) / 16.0;
    let sub_csx = csx / 8.0;
    let sub_csy = csy / 8.0;
    #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
    let mut by_type: HashMap<String, (Vec<[f32; 3]>, Vec<u32>, Vec<[f32; 4]>)> = HashMap::new();
    let mut boxes = Vec::new();
    let mut bilan = BilanEau { entrees: chunks.len(), terrain_present: terrain.is_some(), ..Default::default() };

    for c in chunks {
        if c.mask.is_none() {
            bilan.masque_absent += 1;
        }
        let mask = c.mask.unwrap_or(0xFFFF_FFFF_FFFF_FFFF);
        if mask == 0 {
            bilan.masque_vide += 1;
            continue;
        }

        let wx_n = x_max - c.iy as f32 * csx;
        let wy_w = y_max - c.ix as f32 * csy;
        let (positions, indices, couleurs) = by_type.entry(c.kind.clone()).or_default();
        // TSK-752 : hauteurs par sommet quand l'export les porte (MH2O) ; sinon
        // une hauteur unique pour le chunk (MCLQ, anciens exports).
        let sommets = match (&c.rect, &c.vheights) {
            (Some(r), Some(h)) if h.len() == (r[2] + 1) * (r[3] + 1) => Some((*r, h.as_slice())),
            _ => None,
        };

        for j in 0..8 {
            for i in 0..8 {
                let bit = j * 8 + i;
                if (mask & (1u64 << bit)) == 0 {
                    continue;
                }
                bilan.cellules_source += 1;

                let sub_wx_n = wx_n - j as f32 * sub_csx;
                let sub_wx_s = sub_wx_n - sub_csx;
                let sub_wy_w = wy_w - i as f32 * sub_csy;
                let sub_wy_e = sub_wy_w - sub_csy;

                // Hauteurs des quatre coins : p0 (nord-ouest), p1 (nord-est),
                // p2 (sud-est), p3 (sud-ouest). Le sommet (ligne r, colonne col)
                // du rectangle correspond a la cellule (j = yOffset + r, i = xOffset + col).
                let (h0, h1, h2, h3) = match sommets {
                    Some((r, h)) => {
                        if j < r[1] || i < r[0] || j >= r[1] + r[3] || i >= r[0] + r[2] {
                            // Cellule hors du rectangle annonce : donnee incoherente,
                            // on retombe sur la hauteur du chunk plutot que d'inventer.
                            (c.height, c.height, c.height, c.height)
                        } else {
                            let (row, col, w1) = (j - r[1], i - r[0], r[2] + 1);
                            (h[row * w1 + col], h[row * w1 + col + 1], h[(row + 1) * w1 + col + 1], h[(row + 1) * w1 + col])
                        }
                    }
                    None => (c.height, c.height, c.height, c.height),
                };
                let z = (h0 + h1 + h2 + h3) / 4.0;

                if let Some(terrain) = terrain {
                    // Terre ferme : on n'elimine le quad que si TOUTE la cellule est a sec (quatre
                    // coins et centre au-dessus de l'eau). Le test au centre seul supprimait les
                    // cellules de rive dont le centre est a terre alors que la moitie est sous
                    // l'eau, et decoupait la rive en escaliers (capture du 2026-10-02).
                    let points = [
                        (sub_wx_n - sub_csx * 0.5, sub_wy_w - sub_csy * 0.5),
                        (sub_wx_n, sub_wy_w),
                        (sub_wx_n, sub_wy_e),
                        (sub_wx_s, sub_wy_e),
                        (sub_wx_s, sub_wy_w),
                    ];
                    let sol_min = points.iter().map(|&(x, y)| terrain.get_sol(x, y)).fold(f32::MAX, f32::min);
                    if sol_min >= z - 0.05 {
                        bilan.rejetees_par_le_relief += 1;
                        continue;
                    }
                }
                bilan.emises += 1;
                if let Some(t) = terrain {
                    let sol_c = t.get_sol(sub_wx_n - sub_csx * 0.5, sub_wy_w - sub_csy * 0.5);
                    if z - sol_c > 6.0 && c.kind == "water" {
                        bilan.flottantes += 1;
                        if quest3d_plateforme::env::var("QUEST3D_DIAG_EAU").is_ok() && bilan.flottantes <= 6 {
                            info!(
                                "[eau-diag] tuile ({tile_x},{tile_y}) mcnk({},{}) type {} cellule({i},{j}) monde({:.0},{:.0}) eau {z:.1} sol {sol_c:.1} rect {:?} h {:?}",
                                c.ix, c.iy, c.kind, sub_wx_n, sub_wy_w, c.rect, c.vheights.as_ref().map(|v| v.iter().map(|x| *x as i32).collect::<Vec<_>>())
                            );
                        }
                    }
                }

                let p0 = to_scene(sub_wx_n, sub_wy_w, h0, origin_x, origin_y);
                let p1 = to_scene(sub_wx_n, sub_wy_e, h1, origin_x, origin_y);
                let p2 = to_scene(sub_wx_s, sub_wy_e, h2, origin_x, origin_y);
                let p3 = to_scene(sub_wx_s, sub_wy_w, h3, origin_x, origin_y);
                let incline = (h0 - h1).abs().max((h0 - h2).abs()).max((h0 - h3).abs()) > 1e-4;

                let min_x = p0.x.min(p1.x).min(p2.x).min(p3.x);
                let max_x = p0.x.max(p1.x).max(p2.x).max(p3.x);
                let min_z = p0.z.min(p1.z).min(p2.z).min(p3.z);
                let max_z = p0.z.max(p1.z).max(p2.z).max(p3.z);

                boxes.push(WaterBox {
                    min_x,
                    max_x,
                    min_z,
                    max_z,
                    water_y: z_scene_moyenne(&[p0, p1, p2, p3]),
                    kind: c.kind.clone(),
                    // Surface inclinee : la requete interpole comme le maillage.
                    quad: if incline { Some([p0, p1, p2, p3]) } else { None },
                });

                // TSK-742 : profondeur au-dessus du sol a chaque coin. Elle devient le
                // canal alpha du sommet : l'eau s'efface vers la rive au lieu de finir
                // sur le bord net de la cellule (les « escaliers » de la capture du
                // Val d'Ammen). Les coins partagent le meme echantillon de sol, donc
                // deux cellules voisines se raccordent sans couture.
                let profondeur = |x: f32, y: f32, h: f32| -> f32 {
                    match terrain {
                        Some(t) => ((h - t.get_sol(x, y)) / PROFONDEUR_PLEINE).clamp(0.0, 1.0),
                        None => 1.0,
                    }
                };
                let coin = |f: f32| -> [f32; 4] {
                    let adoucie = f * f * (3.0 - 2.0 * f);
                    [1.0, 1.0, 1.0, adoucie]
                };
                couleurs.push(coin(profondeur(sub_wx_n, sub_wy_w, h0)));
                couleurs.push(coin(profondeur(sub_wx_n, sub_wy_e, h1)));
                couleurs.push(coin(profondeur(sub_wx_s, sub_wy_e, h2)));
                couleurs.push(coin(profondeur(sub_wx_s, sub_wy_w, h3)));
                let v = positions.len() as u32;
                positions.push(p0.to_array());
                positions.push(p1.to_array());
                positions.push(p2.to_array());
                positions.push(p3.to_array());
                indices.extend_from_slice(&[v, v + 1, v + 2, v, v + 2, v + 3]);
            }
        }
    }
    let surfaces = by_type
        .into_iter()
        .filter(|(_, (positions, _, _))| !positions.is_empty())
        .map(|(kind, (positions, indices, couleurs))| {
            let normals = vec![[0.0, 1.0, 0.0]; positions.len()];
            let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
            mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
            mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
            mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, couleurs);
            mesh.insert_indices(Indices::U32(indices));
            WaterSurface { mesh, kind }
        })
        .collect();

    (surfaces, boxes, bilan)
}

/// Loads `wmoliquid_<tx>_<ty>.json` (WMO-internal liquid, e.g. Stormwind's moat/canals)
pub fn load_wmo_liquid_surfaces(path: &Path, origin_x: f32, origin_y: f32) -> (Vec<WaterSurface>, Vec<WaterBox>) {
    let Ok(bytes) = quest3d_plateforme::fs::read(path) else {
        return (Vec::new(), Vec::new());
    };
    let Ok(quads) = serde_json::from_slice::<Vec<WmoLiquidQuad>>(&bytes) else {
        return (Vec::new(), Vec::new());
    };
    surfaces_depuis_quads(&quads, origin_x, origin_y)
}

/// Surfaces et volumes d'un lot de quads de liquide de WMO, deja en espace monde.
fn surfaces_depuis_quads(quads: &[WmoLiquidQuad], origin_x: f32, origin_y: f32) -> (Vec<WaterSurface>, Vec<WaterBox>) {
    let mut by_type: HashMap<String, (Vec<[f32; 3]>, Vec<u32>)> = HashMap::new();
    let mut boxes = Vec::new();

    for q in quads {
        let (positions, indices) = by_type.entry(q.kind.clone()).or_default();
        let v = positions.len() as u32;
        let mut min_x = f32::MAX;
        let mut max_x = f32::MIN;
        let mut min_z = f32::MAX;
        let mut max_z = f32::MIN;
        let mut avg_y = 0.0;

        for c in &q.v {
            let sp = to_scene(c[0], c[1], c[2], origin_x, origin_y);
            min_x = min_x.min(sp.x);
            max_x = max_x.max(sp.x);
            min_z = min_z.min(sp.z);
            max_z = max_z.max(sp.z);
            avg_y += sp.y;
            positions.push(sp.to_array());
        }
        avg_y /= q.v.len() as f32;

        let coins: [Vec3; 4] = std::array::from_fn(|k| {
            let c = q.v[k];
            to_scene(c[0], c[1], c[2], origin_x, origin_y)
        });
        boxes.push(WaterBox {
            min_x,
            max_x,
            min_z,
            max_z,
            water_y: avg_y,
            kind: q.kind.clone(),
            quad: Some(coins),
        });

        indices.extend_from_slice(&[v, v + 1, v + 2, v, v + 2, v + 3]);
    }

    let surfaces = by_type
        .into_iter()
        .map(|(kind, (positions, indices))| {
            let normals = vec![[0.0, 1.0, 0.0]; positions.len()];
            let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
            mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
            mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
            mesh.insert_indices(Indices::U32(indices));
            WaterSurface { mesh, kind }
        })
        .collect();

    (surfaces, boxes)
}

/// Tint per MCLQ liquid type, matching Relief3DThree.jsx's `WATER_TINT`
pub fn water_tint(kind: &str) -> Vec4 {
    match kind {
        "ocean" => Vec4::new(0.109, 0.353, 0.561, 0.75),
        "magma" => Vec4::new(0.839, 0.325, 0.102, 0.85),
        "slime" => Vec4::new(0.353, 0.561, 0.165, 0.75),
        _ => Vec4::new(0.165, 0.435, 0.690, 0.7),
    }
}

/// Fresnel-shaded water material (TSK-011)
#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct WaterMaterial {
    #[uniform(0)]
    pub base_color: Vec4,
    #[uniform(0)]
    pub reflect_color: Vec4,
    /// TSK-923 : couleur et intensite de la lumiere du monde, tenue a jour par
    /// `sky::appliquer_la_lumiere_du_monde_system`.
    #[uniform(0)]
    pub light_color: Vec4,
    /// TSK-966 : famille (0 eau, 1 ocean, 2 lave, 3 vase), amplitude de houle (yd), vitesse,
    /// qualite (0 plate, 1 vagues, 2 vagues + profondeur de la prepasse).
    #[uniform(0)]
    pub params: Vec4,
    /// TSK-966 : direction vers le soleil (xyz) et intensite du reflet (w).
    #[uniform(0)]
    pub sun_dir: Vec4,
    /// TSK-966 (fin) : x = texture d'eau du client liee (1), y = reflet planaire lie (1),
    /// z = echelle des ondulations de la texture (yards par repetition), w = libre.
    #[uniform(0)]
    pub options: Vec4,
    /// Texture d'eau du client (`XTextures\river\lake_a.1.blp`), ondulations fines.
    #[texture(1)]
    #[sampler(2)]
    pub ondulations: Option<Handle<Image>>,
    /// Reflet planaire rendu par `reflet_d_eau::CameraDeReflet` (qualite 3).
    #[texture(3)]
    #[sampler(4)]
    pub reflet: Option<Handle<Image>>,
}

impl Default for WaterMaterial {
    fn default() -> Self {
        Self {
            base_color: Vec4::new(0.2, 0.4, 0.6, 0.75),
            reflect_color: Vec4::new(0.55, 0.75, 0.92, 1.0),
            light_color: Vec4::ONE,
            params: Vec4::new(0.0, 0.12, 0.8, 2.0),
            sun_dir: Vec4::new(0.0, 1.0, 0.0, 0.0),
            options: Vec4::new(0.0, 0.0, 24.0, 0.0),
            ondulations: None,
            reflet: None,
        }
    }
}

/// TSK-966 : (famille, amplitude, vitesse) d'une surface selon sa famille de liquide.
pub fn parametres_de_famille(kind: &str) -> (f32, f32, f32) {
    match kind {
        "ocean" => (1.0, 0.35, 1.0),
        "magma" => (2.0, 0.05, 0.15),
        "slime" => (3.0, 0.0, 0.1),
        _ => (0.0, 0.12, 0.8),
    }
}

/// TSK-966 : qualite de l'eau (CVar `quest3dWaterQuality`).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct QualiteDeLEau(pub u8);

impl Default for QualiteDeLEau {
    fn default() -> Self {
        Self(2)
    }
}

/// TSK-966 : tient a jour la qualite et la direction du soleil dans tous les materiaux d'eau, et
/// garde la prepasse de profondeur sur la camera quand la qualite 2 la demande.
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn parametres_de_l_eau_system(
    qualite: Res<QualiteDeLEau>,
    textures: Res<crate::reflet_d_eau::TexturesDEau>,
    mut eaux: ResMut<Assets<WaterMaterial>>,
    soleil: Query<&Transform, With<DirectionalLight>>,
    mut ajouts: MessageReader<AssetEvent<WaterMaterial>>,
    mut commands: Commands,
    camera_sans_prepasse: Query<Entity, (With<crate::split_screen::PrimaryCamera>, Without<bevy::core_pipeline::prepass::DepthPrepass>)>,
    mut dernier: Local<(u8, Vec3, u32)>,
    econome: Option<Res<crate::reflet_d_eau::RefletAllege>>,
) {
    // TSK-1323 : reflet econome : la qualite 3 est appliquee comme 2 (pas de miroir).
    let qualite = QualiteDeLEau(crate::reflet_d_eau::qualite_effective(qualite.0, econome.as_deref()));
    let direction = soleil.iter().next().map(|t| -(t.rotation * Vec3::NEG_Z).normalize_or_zero()).unwrap_or(Vec3::Y);
    let intensite = if direction.y > 0.0 { direction.y.sqrt() } else { 0.0 };
    let nouveaux: Vec<_> = ajouts.read().filter_map(|e| if let AssetEvent::Added { id } = e { Some(*id) } else { None }).collect();
    dernier.2 = dernier.2.wrapping_add(1);
    let change = dernier.0 != qualite.0 || textures.is_changed() || (dernier.1 - direction).length() > 0.01 && dernier.2.is_multiple_of(10);
    let appliquer = |m: &mut WaterMaterial| {
        m.params.w = f32::from(qualite.0);
        m.sun_dir = Vec4::new(direction.x, direction.y, direction.z, intensite);
        m.ondulations = textures.ondulations.clone();
        m.reflet = if qualite.0 >= 3 { textures.reflet.clone() } else { None };
        m.options.x = if m.ondulations.is_some() { 1.0 } else { 0.0 };
        m.options.y = if m.reflet.is_some() { 1.0 } else { 0.0 };
    };
    if change {
        dernier.0 = qualite.0;
        dernier.1 = direction;
        for (_, m) in eaux.iter_mut() {
            appliquer(m);
        }
    } else {
        for id in nouveaux {
            if let Some(mut m) = eaux.get_mut(id) {
                appliquer(&mut m);
            }
        }
    }
    if qualite.0 >= 2 {
        for e in camera_sans_prepasse.iter() {
            commands.entity(e).insert(bevy::core_pipeline::prepass::DepthPrepass);
        }
    }
}

impl Material for WaterMaterial {
    fn vertex_shader() -> ShaderRef {
        "shaders/water.wesl".into()
    }

    fn fragment_shader() -> ShaderRef {
        "shaders/water.wesl".into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

/// État de la jauge de respiration et de submersion du joueur (TSK-422)
#[derive(Resource)]
pub struct PlayerBreathState {
    pub max_breath_secs: f32,
    pub current_breath_secs: f32,
    pub is_submerged: bool,
    pub is_head_submerged: bool,
    /// La minuterie du souffle est active côté serveur (TSK-813). Le serveur ne la démarre pas
    /// avec l'aura de respiration aquatique, dont la forme aquatique du druide : la jauge ne
    /// s'affiche alors jamais.
    pub timer_actif: bool,
    pub en_pause: bool,
    /// Sens du décompte annoncé par le serveur (-1 : il décroît à vitesse réelle).
    pub echelle: i32,
}

impl Default for PlayerBreathState {
    fn default() -> Self {
        Self {
            max_breath_secs: 180.0, // 3 minutes standard WotLK
            current_breath_secs: 180.0,
            is_submerged: false,
            is_head_submerged: false,
            timer_actif: false,
            en_pause: false,
            echelle: -1,
        }
    }
}

/// Applique une minuterie du serveur à la jauge de souffle (TSK-813). Seule la minuterie du
/// souffle compte ici ; fatigue et feu sont ignorées.
pub fn appliquer_minuterie(breath: &mut PlayerBreathState, evenement: quest3d_net::world::mirror_timer::MirrorTimerEvent) {
    use quest3d_net::world::mirror_timer::{MirrorTimerEvent as E, TIMER_SOUFFLE};
    match evenement {
        E::Start { timer: TIMER_SOUFFLE, value, max, scale, paused, .. } => {
            breath.max_breath_secs = (max as f32 / 1000.0).max(0.1);
            breath.current_breath_secs = (value as f32 / 1000.0).min(breath.max_breath_secs);
            breath.echelle = scale;
            breath.en_pause = paused;
            breath.timer_actif = true;
        }
        E::Pause { timer: TIMER_SOUFFLE, paused } => breath.en_pause = paused,
        E::Stop { timer: TIMER_SOUFFLE } => {
            breath.timer_actif = false;
            breath.en_pause = false;
            breath.current_breath_secs = breath.max_breath_secs;
        }
        _ => {}
    }
}

/// Fait avancer la jauge entre deux messages du serveur : elle décroît tête sous l'eau et se
/// recharge dix fois plus vite à l'air (AC `Player::HandleDrowning`). Pure : testable sans ECS.
pub fn avancer_le_souffle(breath: &mut PlayerBreathState, dt: f32) {
    if !breath.timer_actif || breath.en_pause {
        return;
    }
    if breath.is_head_submerged {
        breath.current_breath_secs = (breath.current_breath_secs - dt).max(0.0);
    } else {
        breath.current_breath_secs = (breath.current_breath_secs + dt * 10.0).min(breath.max_breath_secs);
    }
}

/// Souffle du joueur (TSK-422, repris par TSK-813). Le serveur est seul juge : il démarre la
/// minuterie, la saute avec la respiration aquatique (forme aquatique) et retire lui-même la vie
/// de noyade (`SMSG_ENVIRONMENTAL_DAMAGE_LOG`, TSK-746). Ce système ne fait que mesurer si la tête
/// est sous l'eau et animer la jauge entre deux messages ; il ne retire plus de vie, ce que la
/// première version faisait en double du serveur, avec un montant (15) qui n'était pas le sien.
pub fn player_breath_system(
    time: Res<Time>,
    water_volumes: Res<WaterVolumes>,
    avatar_q: Query<&Transform, With<crate::camera_follow::Avatar>>,
    jump_state: Option<Res<crate::camera_follow::PlayerJumpState>>,
    mut breath: ResMut<PlayerBreathState>,
) {
    let Ok(avatar_tf) = avatar_q.single() else {
        return;
    };
    let pos = avatar_tf.translation;
    let water_hit = water_volumes.get_water_at(pos);

    // Le souffle ne se compte qu'en nageant (decision du deplacement, qui
    // tient compte du sol) : sur un pont ou une place au niveau de l'eau, la
    // jauge « Souffle » sortait sans que le personnage soit dans l'eau.
    let nage = jump_state.as_ref().is_none_or(|j| j.nageait);
    if let Some(hit) = water_hit.filter(|_| nage) {
        breath.is_submerged = pos.y + 0.8 < hit.water_y;
        breath.is_head_submerged = pos.y + 1.4 < hit.water_y;
    } else {
        breath.is_submerged = false;
        breath.is_head_submerged = false;
    }
    avancer_le_souffle(&mut breath, time.delta_secs());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_water_volumes_query() {
        let mut volumes = WaterVolumes::default();
        volumes.insert_tile(
            (48, 31),
            vec![WaterBox {
                min_x: -100.0,
                max_x: 100.0,
                min_z: -100.0,
                max_z: 100.0,
                water_y: 10.0,
                kind: "ocean".to_string(),
                quad: None,
            }],
        );

        // Inside water column
        let hit = volumes.get_water_at(Vec3::new(0.0, 5.0, 0.0));
        assert!(hit.is_some());
        let h = hit.unwrap();
        assert_eq!(h.water_y, 10.0);
        assert_eq!(h.depth, 5.0);

        // Outside X/Z
        assert!(volumes.get_water_at(Vec3::new(200.0, 5.0, 0.0)).is_none());
    }

    #[test]
    fn test_sub_tile_mask_filtering() {
        // TSK-425: Verification that mask 0 emits 0 quads and mask with 1 bit emits 1 sub-quad
        let dir = quest3d_plateforme::env::temp_dir();
        let path = dir.join(format!("test_water_mask_{}.json", std::process::id()));
        let json_data = r#"[
            {"ix": 0, "iy": 0, "type": "water", "height": 10.0, "mask": 0},
            {"ix": 1, "iy": 1, "type": "ocean", "height": 5.0, "mask": 1}
        ]"#;
        quest3d_plateforme::fs::write(&path, json_data).unwrap();

        let (surfaces, boxes) = load_water_surfaces(&path, 33, 40, 0.0, 0.0);
        assert_eq!(boxes.len(), 1, "Only the active bit in mask should produce a WaterBox");
        assert_eq!(surfaces.len(), 1);
        let _ = quest3d_plateforme::fs::remove_file(path);
    }

    #[test]
    fn test_above_water_surface() {
        let mut volumes = WaterVolumes::default();
        volumes.insert_tile(
            (0, 0),
            vec![WaterBox {
                min_x: -100.0,
                max_x: 100.0,
                min_z: -100.0,
                max_z: 100.0,
                water_y: 10.0,
                kind: "ocean".to_string(),
                quad: None,
            }],
        );
        // Above water surface
        assert!(volumes.get_water_at(Vec3::new(0.0, 15.0, 0.0)).is_none());
    }

    #[test]
    fn test_water_tint() {
        assert_eq!(water_tint("ocean"), Vec4::new(0.109, 0.353, 0.561, 0.75));
        assert_eq!(water_tint("magma"), Vec4::new(0.839, 0.325, 0.102, 0.85));
    }

    #[test]
    fn test_multi_tiered_water_boxes_selection() {
        let mut volumes = WaterVolumes::default();
        volumes.insert_tile(
            (12, 30),
            vec![
                WaterBox {
                    min_x: 0.0,
                    max_x: 10.0,
                    min_z: 0.0,
                    max_z: 10.0,
                    water_y: 1308.358,
                    kind: "water".to_string(),
                    quad: None,
                },
                WaterBox {
                    min_x: 0.0,
                    max_x: 10.0,
                    min_z: 0.0,
                    max_z: 10.0,
                    water_y: 1306.969,
                    kind: "water".to_string(),
                    quad: None,
                },
            ],
        );

        // Joueur dans le bassin inférieur (y = 1305.0) : doit choisir 1306.969 et non 1308.358
        let hit = volumes.get_water_at(Vec3::new(5.0, 1305.0, 5.0)).unwrap();
        assert_eq!(hit.water_y, 1306.969);

        // Joueur dans le bassin supérieur (y = 1308.0) : 1306.969 < 1308.0 - 0.6, doit choisir 1308.358
        let hit2 = volumes.get_water_at(Vec3::new(5.0, 1308.0, 5.0)).unwrap();
        assert_eq!(hit2.water_y, 1308.358);
    }

    // ---- TSK-752 : tableau de validation du document d'analyse (lots A a C) ----

    fn entree(ix: usize, iy: usize, hauteur: f32, masque: Option<u64>) -> WaterChunk {
        WaterChunk { ix, iy, kind: "water".into(), height: hauteur, mask: masque, rect: None, vheights: None }
    }

    fn cellules(chunks: &[WaterChunk], terrain: Option<&TerrainHeightData>) -> BilanEau {
        construire_surfaces(chunks, terrain, 12, 30, 0.0, 0.0).2
    }

    /// Masque vide, plein, partiel, bit 63 seul : nombre exact de cellules.
    #[test]
    fn les_masques_donnent_le_nombre_exact_de_cellules() {
        let b = cellules(&[entree(0, 0, 10.0, Some(0))], None);
        assert_eq!((b.cellules_source, b.emises, b.masque_vide), (0, 0, 1), "masque vide");
        let b = cellules(&[entree(0, 0, 10.0, Some(u64::MAX))], None);
        assert_eq!((b.cellules_source, b.emises), (64, 64), "masque plein");
        let b = cellules(&[entree(0, 0, 10.0, Some(0b1011))], None);
        assert_eq!((b.cellules_source, b.emises), (3, 3), "masque partiel");
        let b = cellules(&[entree(0, 0, 10.0, Some(1u64 << 63))], None);
        assert_eq!((b.cellules_source, b.emises), (1, 1), "bit 63 seul");
    }

    /// Un export sans masque est rempli (repli historique) MAIS signale : on ne
    /// peut plus le confondre avec une source validee.
    #[test]
    fn un_masque_absent_est_signale_comme_repli() {
        let b = cellules(&[entree(0, 0, 10.0, None), entree(1, 0, 10.0, Some(1))], None);
        assert_eq!(b.masque_absent, 1);
        assert_eq!(b.cellules_source, 65, "64 de repli + 1 reelle");
        assert_eq!(b.entrees, 2);
    }

    /// Terrain 3 x 3 couvrant la tuile 12,30, plat a `sol`.
    fn terrain_plat(sol: f32) -> TerrainHeightData {
        let (cx, cy) = tile_center_world(12, 30);
        let h = ADT_TILE_YD / 2.0;
        TerrainHeightData { rows: 3, cols: 3, x_min: cx - h, x_max: cx + h, y_min: cy - h, y_max: cy + h, grid: vec![vec![sol; 3]; 3] }
    }

    /// Une mare profonde (fond tres bas) n'est jamais supprimee parce qu'un
    /// AUTRE bassin de la tuile est plus bas : seul son propre fond compte.
    #[test]
    fn la_mare_profonde_n_est_pas_supprimee_par_un_autre_bassin() {
        let t = terrain_plat(1200.0);
        let b = cellules(&[entree(0, 0, 1308.0, Some(u64::MAX)), entree(5, 5, 1250.0, Some(u64::MAX))], Some(&t));
        assert_eq!(b.rejetees_par_le_relief, 0);
        assert_eq!(b.emises, 128);
    }

    /// Terre ferme : tout est rejete et compte comme tel.
    #[test]
    fn le_relief_au_dessus_de_l_eau_rejette_et_le_dit() {
        let t = terrain_plat(1400.0);
        let b = cellules(&[entree(0, 0, 1308.0, Some(u64::MAX))], Some(&t));
        assert_eq!((b.rejetees_par_le_relief, b.emises, b.cellules_source), (64, 0, 64));
        assert!(b.terrain_present);
    }

    /// Remplacement par une tuile vide : anciennes surfaces et requetes supprimees.
    #[test]
    fn remplacer_une_tuile_par_une_tuile_vide_retire_l_ancien_contenu() {
        let boite = WaterBox { min_x: -5.0, max_x: 5.0, min_z: -5.0, max_z: 5.0, water_y: 10.0, kind: "water".into(), quad: None };
        let mut v = WaterVolumes::default();
        v.insert_tile((1, 1), vec![boite]);
        assert!(v.get_water_at(Vec3::new(0.0, 9.0, 0.0)).is_some());
        v.insert_tile((1, 1), Vec::new());
        assert!(v.get_water_at(Vec3::new(0.0, 9.0, 0.0)).is_none(), "l'ancienne boite ne doit plus repondre");
        assert!(!v.tiles.contains_key(&(1, 1)));
    }

    /// Quad WMO tourne a 45 degrees : un point dans un coin vide de l'AABB n'est
    /// pas de l'eau ; un point au centre l'est.
    #[test]
    fn un_quad_tourne_ne_repond_pas_dans_les_coins_de_son_aabb() {
        let coins = [Vec3::new(0.0, 10.0, -10.0), Vec3::new(10.0, 10.0, 0.0), Vec3::new(0.0, 10.0, 10.0), Vec3::new(-10.0, 10.0, 0.0)];
        let boite = WaterBox { min_x: -10.0, max_x: 10.0, min_z: -10.0, max_z: 10.0, water_y: 10.0, kind: "water".into(), quad: Some(coins) };
        let mut v = WaterVolumes::default();
        v.insert_tile((0, 0), vec![boite]);
        assert!(v.get_water_at(Vec3::new(0.0, 9.0, 0.0)).is_some(), "centre");
        assert!(v.get_water_at(Vec3::new(9.0, 9.0, 9.0)).is_none(), "coin vide de l'AABB");
        assert!(v.get_water_at(Vec3::new(-9.0, 9.0, -9.0)).is_none(), "autre coin vide");
        assert!(v.get_water_at(Vec3::new(8.0, 9.0, 0.5)).is_some(), "pres d'une pointe, dans le quad");
    }

    /// Surface inclinee : la requete rend la hauteur interpolee, pas la moyenne.
    #[test]
    fn la_hauteur_d_un_quad_incline_est_interpolee() {
        // Plan qui monte avec x : y = 10 + x/10, sur [0,10] x [0,10].
        let coins = [Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, 10.0, 10.0), Vec3::new(10.0, 11.0, 10.0), Vec3::new(10.0, 11.0, 0.0)];
        assert!((hauteur_dans_quad(&coins, 0.0, 5.0).unwrap() - 10.0).abs() < 1e-3);
        assert!((hauteur_dans_quad(&coins, 10.0, 5.0).unwrap() - 11.0).abs() < 1e-3);
        assert!((hauteur_dans_quad(&coins, 5.0, 5.0).unwrap() - 10.5).abs() < 1e-3);
        assert!(hauteur_dans_quad(&coins, 11.0, 5.0).is_none(), "hors du quad");
    }

    /// Donnees reelles de Shadowglen (si le dossier d'extraction est monte) :
    /// le bilan doit s'additionner, et il dit la provenance. L'oracle n'est PAS
    /// un nombre fige (« 206 » est seulement ce que donne l'heuristique du
    /// centre) : on verifie la coherence interne, pas la conformite visuelle.
    #[test]
    fn le_bilan_de_shadowglen_est_coherent() {
        let racine = &std::path::PathBuf::from(quest3d_mpq::wow("womc-extract/minimaps/tiles/objects"));
        let eau = racine.join("water/Kalimdor/water_12_30.json");
        if !eau.est_fichier() {
            return;
        }
        let chunks: Vec<WaterChunk> = serde_json::from_slice(&quest3d_plateforme::fs::read(&eau).unwrap()).unwrap();
        let terrain = TerrainHeightData::load(&racine.join("Kalimdor/height_12_30.json"));
        let (_, boites, b) = construire_surfaces(&chunks, terrain.as_ref(), 12, 30, 0.0, 0.0);
        println!("[shadowglen] {b:?}");
        assert_eq!(b.cellules_source, b.rejetees_par_le_relief + b.emises, "les cellules source se repartissent exactement");
        assert_eq!(b.emises, boites.len(), "une boite de requete par quad affiche");
        assert!(b.terrain_present, "le terrain de la tuile doit etre lu");
        assert_eq!(b.entrees, 10, "dix entrees mesurees dans le document");
    }

    // ---- TSK-752 lot B : fixture MH2O de Shadowglen (client WotLK HD) ----

    /// TSK-1450 : les releves d'eau (tires du client) ne sont pas dans le depot public : sans eux, test ignore.
    fn fixture_eau(nom: &str) -> Option<String> {
        let texte = std::fs::read_to_string(format!("{}/tests_data/water/{nom}", env!("CARGO_MANIFEST_DIR"))).ok();
        if texte.is_none() {
            eprintln!("tests_data/water/{nom} absent : test ignore");
        }
        texte
    }

    fn chunks_shadowglen() -> Option<Vec<WaterChunk>> {
        Some(serde_json::from_str(&fixture_eau("shadowglen_water_12_30.json")?).expect("fixture lisible"))
    }

    /// La couverture vient du masque MH2O decode, pas d'un remplissage : 261
    /// cellules, aucune de repli, et chaque entree porte son rectangle.
    #[test]
    fn la_fixture_mh2o_a_une_couverture_reelle_sans_repli() {
        let Some(chunks) = chunks_shadowglen() else { return };
        let (_, boites, b) = construire_surfaces(&chunks, None, 12, 30, 0.0, 0.0);
        assert_eq!(b.entrees, 10);
        assert_eq!(b.masque_absent, 0, "aucun masque de repli");
        assert_eq!(b.cellules_source, 261, "et non 640 : l'ancien export etait un remplissage");
        assert_eq!(b.emises, 261);
        assert_eq!(boites.len(), 261);
        assert!(chunks.iter().all(|c| c.rect.is_some() && c.vheights.is_some()));
    }

    /// Chaque cellule prend SON niveau (mare etagee a deux niveaux) ; l'ancien
    /// format donnait la hauteur maximale a tout le chunk.
    #[test]
    fn chaque_cellule_prend_son_niveau_d_eau() {
        let Some(chunks) = chunks_shadowglen() else { return };
        let (_, boites, _) = construire_surfaces(&chunks, None, 12, 30, 0.0, 0.0);
        let haut = boites.iter().filter(|b| (b.water_y - 1308.358).abs() < 0.01).count();
        let bas = boites.iter().filter(|b| (b.water_y - 1306.969).abs() < 0.01).count();
        assert_eq!((haut, bas), (102, 159), "niveaux mesures sur l'export");
        assert_eq!(haut + bas, boites.len(), "aucune cellule a un autre niveau");
    }

    /// Orientation des sommets : le chunk (5, 3) a son niveau haut a l'ouest et son
    /// niveau bas a l'est, comme ses voisins (4, 3) = haut et (6, 3) = bas. Une
    /// lecture transposee inverserait cette disposition.
    #[test]
    fn l_etagement_du_chunk_5_3_est_coherent_avec_ses_voisins() {
        let Some(tous) = chunks_shadowglen() else { return };
        let un = |ix, iy| tous.iter().filter(|c| c.ix == ix && c.iy == iy).collect::<Vec<_>>();
        let niveau = |c: &WaterChunk, j: usize, i: usize| {
            let r = c.rect.unwrap();
            let h = c.vheights.as_ref().unwrap();
            h[(j - r[1]) * (r[2] + 1) + (i - r[0])]
        };
        let c53 = un(5, 3)[0];
        // Ligne 3 (nord->sud) : colonne 0 (ouest) en haut, colonne 7 (est) en bas.
        assert!((niveau(c53, 3, 0) - 1308.358).abs() < 0.01, "ouest du chunk = niveau haut (voisin 4,3)");
        assert!((niveau(c53, 3, 7) - 1306.969).abs() < 0.01, "est du chunk = niveau bas (voisin 6,3)");
        assert!((un(4, 3)[0].height - 1308.358).abs() < 0.01 && (un(6, 3)[0].height - 1306.969).abs() < 0.01);
    }

    /// Avec le terrain reel (si monte) : plus aucune cellule inventee ; ce qui est
    /// rejete par le relief l'est parce que le sol depasse l'eau, et le bilan s'additionne.
    #[test]
    fn le_bilan_mh2o_de_shadowglen_avec_le_terrain_reel() {
        let hauteurs = &std::path::PathBuf::from(quest3d_mpq::wow("womc-extract/minimaps/tiles/objects/Kalimdor/height_12_30.json"));
        let Some(terrain) = TerrainHeightData::load(hauteurs) else { return };
        let Some(chunks) = chunks_shadowglen() else { return };
        let (_, boites, b) = construire_surfaces(&chunks, Some(&terrain), 12, 30, 0.0, 0.0);
        println!("[shadowglen mh2o] {b:?}");
        assert_eq!(b.cellules_source, b.rejetees_par_le_relief + b.emises);
        assert_eq!(b.emises, boites.len());
        assert!(b.emises > 0 && b.emises <= 261);
    }

    // ---- TSK-756 C01 : eau decodee depuis le MPQ ----

    fn client_wotlk() -> &'static str {
        quest3d_mpq::chemin_du_client_de_test()
    }

    fn adt_shadowglen() -> Option<Vec<u8>> {
        let set = quest3d_mpq::MpqSet::open(client_wotlk(), &[format!("{}/enUS", client_wotlk())]).ok()?;
        set.read(r"World\Maps\Kalimdor\Kalimdor_30_12.adt")
    }

    /// La grille de relief tiree de l'ADT est celle du bake (`height_12_30.json`, produite par
    /// le script Python) : memes bornes, memes noeuds au centimetre pres.
    #[test]
    fn le_relief_tire_de_l_adt_egale_le_height_json_du_bake() {
        let bake = &std::path::PathBuf::from(quest3d_mpq::wow("womc-extract/minimaps/tiles/objects/Kalimdor/height_12_30.json"));
        let (Some(attendu), Some(adt)) = (TerrainHeightData::load(bake), adt_shadowglen()) else {
            eprintln!("bake ou client WotLK absent : test ignore");
            return;
        };
        let tuile = quest3d_formats::adt::AdtTile::parse(&adt).unwrap();
        let obtenu = TerrainHeightData::depuis_adt(&tuile.chunks, 12, 30);
        // TSK-742 : la grille de l'ADT est maintenant complete (129x129) ; un noeud
        // sur deux retombe sur la grille 65x65 du bake.
        assert_eq!((obtenu.rows, obtenu.cols), (129, 129));
        assert_eq!((attendu.rows, attendu.cols), (65, 65));
        for (a, b) in [(obtenu.x_min, attendu.x_min), (obtenu.x_max, attendu.x_max), (obtenu.y_min, attendu.y_min), (obtenu.y_max, attendu.y_max)] {
            assert!((a - b).abs() < 0.01, "bornes : {a} vs {b}");
        }
        let mut pire = 0.0f32;
        for r in 0..65 {
            for c in 0..65 {
                pire = pire.max((obtenu.grid[2 * r][2 * c] - attendu.grid[r][c]).abs());
            }
        }
        assert!(pire < 0.01, "ecart maximal du relief : {pire}");
    }

    /// De bout en bout : meme bilan que le chemin par les JSON du bake (261 / 57 / 204).
    #[test]
    fn l_eau_native_de_shadowglen_donne_le_bilan_du_bake() {
        let Some(adt) = adt_shadowglen() else {
            eprintln!("client WotLK absent : test ignore");
            return;
        };
        let (surfaces, boites) = load_water_surfaces_from_adt(&adt, 12, 30, 0.0, 0.0).expect("MH2O present");
        assert!(boites.len() > 204 && boites.len() <= 261, "la rive n'est plus decoupee : {} cellules emises (204 avec l'ancien test au centre)", boites.len());
        assert!(!surfaces.is_empty());
        let (sans_eau, boites_vides) = load_water_surfaces_from_adt(b"MVER\x04\0\0\0\x12\0\0\0", 12, 30, 0.0, 0.0)
            .expect("un ADT lisible sans eau est une reponse, pas un echec");
        assert!(sans_eau.is_empty() && boites_vides.is_empty());
    }

    /// Client vanilla (MCLQ) de bout en bout : la mare de Shadowglen produit de l'eau, sans JSON.
    #[test]
    fn l_eau_mclq_de_shadowglen_est_produite_sans_json() {
        let d = &quest3d_mpq::wow("clients/Capybara WoW v1181 HD v3 2/Game/Data");
        let Ok(set) = quest3d_mpq::MpqSet::open(d, &[] as &[&str]) else {
            eprintln!("client vanilla absent : test ignore");
            return;
        };
        let adt = set.read(r"World\Maps\Kalimdor\Kalimdor_30_12.adt").expect("adt");
        let (surfaces, boites) = load_water_surfaces_from_adt(&adt, 12, 30, 0.0, 0.0).expect("lisible");
        assert!(!surfaces.is_empty() && !boites.is_empty());
    }

    /// Oracle : l'export du script Python (`build_turtle_water.py --client wotlk --wmo`) sur le
    /// meme client. Chaque quad de l'export doit se retrouver dans ceux calcules depuis le MPQ
    /// (a 5 mm pres) ; le script a un `done_wmo` global qui peut en omettre d'autres, pas l'inverse.
    fn verifier_wmo_contre_export(tx: i32, ty: i32, export: &str) {
        let Some(export) = fixture_eau(export) else { return };
        let set = match quest3d_mpq::MpqSet::open(client_wotlk(), &[format!("{}/enUS", client_wotlk())]) {
            Ok(s) => s,
            Err(_) => {
                eprintln!("client WotLK absent : test ignore");
                return;
            }
        };
        let tuile = crate::adt_loader::load_adt_tile_from_set(&set, "Kalimdor", ty as u32, tx as u32, 0.0, 0.0).expect("tuile");
        let attendus: Vec<WmoLiquidQuad> = serde_json::from_str(&export).unwrap();
        let placements: Vec<_> = tuile.modf_placements.iter().map(|m| m.to_placement()).collect();
        let obtenus = quads_des_placements(&set, placements.iter(), None);
        assert!(!attendus.is_empty());
        let manquants = attendus
            .iter()
            .filter(|a| {
                !obtenus.iter().any(|o| {
                    o.kind == a.kind && o.v.iter().zip(&a.v).all(|(x, y)| (0..3).all(|k| (x[k] - y[k]).abs() < 0.005))
                })
            })
            .count();
        println!("[wmo liquide {tx}_{ty}] attendus {} obtenus {} manquants {manquants}", attendus.len(), obtenus.len());
        assert_eq!(manquants, 0, "quads de l'export absents du calcul MPQ");
    }

    #[test]
    fn le_liquide_des_wmo_de_la_tuile_12_29_egale_l_export_du_script() {
        verifier_wmo_contre_export(12, 29, "wmoliquid_wotlk_12_29.json");
    }

    #[test]
    fn le_liquide_des_wmo_de_la_tuile_12_28_egale_l_export_du_script() {
        verifier_wmo_contre_export(12, 28, "wmoliquid_wotlk_12_28.json");
    }

    #[test]
    fn une_position_appartient_a_la_tuile_qui_la_contient() {
        assert_eq!(tuile_de_la_position(10169.466, 1111.992), (12, 29));
        // Une tuile couvre ]x_max - 533, x_max] avec x_max = (32 - tx) * 533 : 0 appartient a la 32, 0,1 a la 31.
        assert_eq!(tuile_de_la_position(0.1, 0.1), (31, 31));
        assert_eq!(tuile_de_la_position(-0.1, -0.1), (32, 32));
    }
}

#[cfg(test)]
mod tests_tsk813_souffle {
    use super::*;
    use quest3d_net::world::mirror_timer::MirrorTimerEvent as E;

    #[test]
    fn sans_minuterie_du_serveur_la_jauge_ne_bouge_pas_meme_sous_l_eau() {
        // Forme aquatique : le serveur n'envoie rien. Tête sous l'eau pendant 300 s, rien ne change.
        let mut b = PlayerBreathState { is_head_submerged: true, ..Default::default() };
        for _ in 0..300 {
            avancer_le_souffle(&mut b, 1.0);
        }
        assert!(!b.timer_actif);
        assert_eq!(b.current_breath_secs, b.max_breath_secs);
    }

    #[test]
    fn la_minuterie_du_serveur_regle_la_jauge_et_elle_decroit_sous_l_eau() {
        let mut b = PlayerBreathState::default();
        appliquer_minuterie(&mut b, E::Start { timer: 1, value: 60_000, max: 180_000, scale: -1, paused: false, spell_id: 0 });
        assert!(b.timer_actif);
        assert_eq!((b.current_breath_secs, b.max_breath_secs), (60.0, 180.0));
        b.is_head_submerged = true;
        avancer_le_souffle(&mut b, 10.0);
        assert_eq!(b.current_breath_secs, 50.0);
        // A l'air libre, recharge dix fois plus vite, plafonnée au maximum.
        b.is_head_submerged = false;
        avancer_le_souffle(&mut b, 5.0);
        assert_eq!(b.current_breath_secs, 100.0);
        avancer_le_souffle(&mut b, 100.0);
        assert_eq!(b.current_breath_secs, 180.0);
    }

    #[test]
    fn pause_et_arret_du_serveur() {
        let mut b = PlayerBreathState { is_head_submerged: true, ..Default::default() };
        appliquer_minuterie(&mut b, E::Start { timer: 1, value: 60_000, max: 180_000, scale: -1, paused: false, spell_id: 0 });
        appliquer_minuterie(&mut b, E::Pause { timer: 1, paused: true });
        avancer_le_souffle(&mut b, 10.0);
        assert_eq!(b.current_breath_secs, 60.0, "en pause : figée");
        appliquer_minuterie(&mut b, E::Stop { timer: 1 });
        assert!(!b.timer_actif);
        assert_eq!(b.current_breath_secs, b.max_breath_secs);
    }

    #[test]
    fn les_autres_minuteries_sont_ignorees() {
        let mut b = PlayerBreathState::default();
        appliquer_minuterie(&mut b, E::Start { timer: 0, value: 1000, max: 60_000, scale: -1, paused: false, spell_id: 0 });
        appliquer_minuterie(&mut b, E::Start { timer: 2, value: 1000, max: 2020, scale: -1, paused: false, spell_id: 0 });
        assert!(!b.timer_actif);
    }
}
