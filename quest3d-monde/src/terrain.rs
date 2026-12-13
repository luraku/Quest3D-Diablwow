//! TSK-313 puis TSK-1426 : matériau du terrain à couches (`TerrainMaterial`, shader
//! `shaders/terrain.wesl`), manifeste de couches et couches de sol assemblées en mémoire
//! (`NativeGroundLayers`). Partagés par le chargement natif et le backend bake ; sortis de
//! `quest3d-bake` (qui garde la lecture des fichiers pré-calculés).

use bevy::asset::{Asset, RenderAssetUsages};
use bevy::pbr::Material;
use bevy::prelude::*;
use bevy::reflect::TypePath;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;
use serde::Deserialize;

/// Terrain-only material: blends up to `MAX_LAYERS` texture layers per
/// 33x33-yard chunk in-shader (see `shaders/terrain.wesl`), instead of
/// draping the single pre-flattened `ground_<tx>_<ty>.png` — each layer
/// keeps its own native tiling resolution rather than being squashed into
/// one low-res composited canvas. Also carries
/// the wrap-around lighting term and per-triangle derivative normal added
/// earlier.
///
/// Built from `build_turtle_ground.py`'s companion `atlas_`/`alpha_`/
/// `layers_<tx>_<ty>` export (unrelated to the flattened `ground_*.png`,
/// which the JS viewers keep using unchanged).
#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct TerrainMaterial {
    #[uniform(0)]
    pub light_dir: Vec4,
    #[uniform(0)]
    pub light_color: Vec4,
    /// TSK-923 : x = terme d'ambiance (0,28 de jour), suit l'`AmbientLight` ; yzw inutilises.
    #[uniform(0)]
    pub ambiance: Vec4,
    /// x = atlas slot count, y = texture repeat (tiling) factor per chunk,
    /// matching `build_turtle_ground.py`'s `--repeat`.
    #[uniform(0)]
    pub params: Vec4,
    /// TSK-1415 : sable mouille des rives. x = intensite (0 : coupe), y = hauteur de la bande
    /// au-dessus de l'eau, z = profondeur de la bande sous l'eau (yards), w inutilise.
    #[uniform(0)]
    pub rive: Vec4,
    /// TSK-1415 : niveau d'eau de chaque chunk (`iy * 16 + ix`, quatre par vec4), `SANS_EAU` sinon.
    #[uniform(0)]
    pub eau: [Vec4; 64],
    /// Vertical strip of `atlasCount` square texture layers (256px each),
    /// sampled by row instead of a real WGPU texture array — see
    /// `layers_json_to_index_texture` for why.
    #[texture(1)]
    #[sampler(2)]
    pub atlas_texture: Handle<Image>,
    /// RGB = raw alpha of layers 1/2/3 at chunk resolution (layer 0's
    /// weight is implicit: `1 - (r+g+b)`).
    #[texture(3)]
    #[sampler(4)]
    pub alpha_texture: Handle<Image>,
    /// 16x16 texel, one per chunk; RGBA channels = atlas slot index (0-255)
    /// of that chunk's 4 layers, nearest-sampled in-shader.
    #[texture(5)]
    #[sampler(6)]
    pub layer_index_texture: Handle<Image>,
}

impl Material for TerrainMaterial {
    fn fragment_shader() -> ShaderRef {
        "shaders/terrain.wesl".into()
    }
}

/// Mirrors `build_turtle_ground.py`'s `layers_<tx>_<ty>.json` manifest.
#[derive(Deserialize)]
pub struct LayerManifest {
    #[serde(rename = "atlasCount")]
    pub atlas_count: u32,
    pub repeat: f32,
    /// Row-major `iy * 16 + ix` -> atlas slot index for that chunk's 4
    /// layers (padded by repeating the last layer if a chunk has fewer).
    #[serde(rename = "chunkLayers")]
    pub chunk_layers: Vec<[u8; 4]>,
}

/// Taille (px) de chaque slot de l'atlas vertical -- alignée sur
/// `build_turtle_ground.py::ATLAS_TILE_SIZE` (le bake offline équivalent),
/// partagée entre l'assemblage natif (`adt_loader::build_native_ground_layers`)
/// et sa consommation Bevy (`tiles.rs`).
pub const ATLAS_TILE_SIZE: u32 = 256;

/// TSK-316 : layers de textures de sol assemblés **en mémoire** par le
/// backend natif MPQ (`adt_loader::build_native_ground_layers`, côté client
/// Quest3D) -- pendant sans fichiers de `GroundLayers`/`LayerManifest` (qui
/// pointent vers des PNG/JSON bakés sur disque). Vit ici (plutôt que dans
/// `quest3d-formats`, qui reste le parseur portable WASM, cf. DEC-009/DEC-012)
/// car c'est une structure de données pure consommée par `TerrainMaterial`,
/// sans dépendance MPQ.
pub struct NativeGroundLayers {
    pub atlas_count: u32,
    /// Bande verticale RGBA8, `ATLAS_TILE_SIZE` de large x
    /// `ATLAS_TILE_SIZE * atlas_count` de haut.
    pub atlas_rgba: Vec<u8>,
    /// Canevas RGB8 `alpha_canvas_size`² (R/G/B = alpha brute des couches
    /// 1/2/3, couche 0 implicite).
    pub alpha_rgb: Vec<u8>,
    pub alpha_canvas_size: u32,
    /// Indexé `index_x * 16 + index_y`, 4 indices d'atlas par chunk.
    pub chunk_layers: [[u8; 4]; 256],
    /// TSK-1415 : niveau d'eau (hauteur monde) de chaque chunk, `iy * 16 + ix` ; `SANS_EAU` sans eau.
    pub niveaux_d_eau: [f32; 256],
}

/// TSK-1415 : valeur d'un chunk sans eau dans `niveaux_d_eau` / `TerrainMaterial::eau`.
pub const SANS_EAU: f32 = -1.0e9;

/// TSK-1415 : les 256 niveaux d'eau ranges quatre par `Vec4` pour l'uniforme du materiau.
pub fn eau_en_uniforme(niveaux: &[f32; 256]) -> [Vec4; 64] {
    std::array::from_fn(|i| Vec4::from_slice(&niveaux[i * 4..i * 4 + 4]))
}

impl NativeGroundLayers {
    pub fn to_layer_manifest(&self, repeat: f32) -> LayerManifest {
        LayerManifest {
            atlas_count: self.atlas_count,
            repeat,
            chunk_layers: self.chunk_layers.to_vec(),
        }
    }
}

/// Builds the 16x16 RGBA8 lookup texture `terrain.wesl` samples (nearest,
/// one texel per chunk) to find each fragment's 4 layer atlas indices.
/// Constructed directly from the manifest rather than round-tripped through
/// a baked PNG — it's tiny (1KB) and trivial to build at load time.
pub fn layer_manifest_to_index_image(manifest: &LayerManifest) -> Image {
    let mut data = Vec::with_capacity(16 * 16 * 4);
    for chunk in &manifest.chunk_layers {
        data.extend_from_slice(chunk);
    }
    let mut image = Image::new_fill(
        bevy::render::render_resource::Extent3d {
            width: 16,
            height: 16,
            depth_or_array_layers: 1,
        },
        bevy::render::render_resource::TextureDimension::D2,
        &[0, 0, 0, 0],
        bevy::render::render_resource::TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.data = Some(data);
    image.sampler = bevy::image::ImageSampler::nearest();
    image
}
