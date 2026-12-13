//! TSK-313 : déplacé tel quel depuis `src/terrain.rs` du client Quest3D --
//! manifests `layers_<tx>_<ty>.json` et meshes de sol bakés
//! (`height_<tx>_<ty>.json`, `collision_<tx>_<ty>.json`). TSK-1426 : le
//! matériau du terrain et les types partagés sont dans `quest3d-monde`.

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::mesh::{Indices, PrimitiveTopology};
use quest3d_monde::LayerManifest;
use serde::Deserialize;
use std::path::Path;

/// Conversion monde WoW (mangos x/y/z, Z-up) -> espace scène (Y-up).
/// Copie locale de la convention de `quest3d::coords::to_scene` -- la même
/// formule est déjà dupliquée dans `quest3d_formats::adt` (`triangulate`) ; les
/// trois implémentations doivent rester strictement alignées.
fn to_scene(wx: f32, wy: f32, wz: f32, center_x: f32, center_y: f32) -> Vec3 {
    Vec3::new(-(wy - center_y), wz, -(wx - center_x))
}

pub fn load_layer_manifest(path: &Path) -> Option<LayerManifest> {
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

#[derive(Deserialize)]
struct HeightTile {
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

#[derive(Deserialize)]
struct CollisionTile {
    verts: Vec<[f32; 3]>,
    tris: Vec<[u32; 3]>,
}

/// Loads a baked `collision_<tx>_<ty>.json` (`bake_collision.py`) into scene-space vertices + triangle indices, ready
/// for a single static `avian3d::Collider::trimesh` per tile — mirrors
/// `load_terrain_mesh`'s coordinate handling but has no mesh/UVs to build,
/// just points already in mangos world space.
pub fn load_collision_mesh(path: &Path, origin_x: f32, origin_y: f32) -> Option<(Vec<Vec3>, Vec<[u32; 3]>)> {
    let bytes = std::fs::read(path).ok()?;
    let tile: CollisionTile = serde_json::from_slice(&bytes).ok()?;
    if tile.tris.is_empty() {
        return None;
    }
    let verts = tile
        .verts
        .iter()
        .map(|[wx, wy, wz]| to_scene(*wx, *wy, *wz, origin_x, origin_y))
        .collect();
    Some((verts, tile.tris))
}

/// Builds a Bevy `Mesh` from a baked `height_<tx>_<ty>.json` tile, positioned
/// in scene space relative to a shared `(origin_x, origin_y)` — the same
/// origin must be used for every tile so adjacent tiles line up in one scene.
pub fn load_terrain_mesh(path: &Path, origin_x: f32, origin_y: f32) -> Option<Mesh> {
    let bytes = std::fs::read(path).ok()?;
    let tile: HeightTile = serde_json::from_slice(&bytes).ok()?;

    // Row increases southward (world -x), col eastward (world -y) — matches
    // wow_adt.build_heightfield's schema and the JS viewers' mesher
    // (Relief3DThree.jsx: `wx = xMax - r/(rows-1)*(xMax-xMin)`), so row 0/col 0
    // is the tile's north-west corner (xMax, yMax), not (xMin, yMin).
    let mut positions = Vec::with_capacity(tile.rows * tile.cols);
    // UV into the tile's baked ground texture (`ground_<tx>_<ty>.png`):
    // west->east = u, north->south = v — matches Relief3DThree.jsx's
    // `buildTerrain` (with the PNG loaded `flipY: false`, so row 0/v=0 is
    // the texture's top, i.e. this tile's north edge).
    let mut uvs = Vec::with_capacity(tile.rows * tile.cols);
    for row in 0..tile.rows {
        let wx = tile.x_max - (tile.x_max - tile.x_min) * row as f32 / (tile.rows - 1) as f32;
        for col in 0..tile.cols {
            let wy = tile.y_max - (tile.y_max - tile.y_min) * col as f32 / (tile.cols - 1) as f32;
            let wz = tile.grid[row][col];
            positions.push(to_scene(wx, wy, wz, origin_x, origin_y));
            uvs.push([
                col as f32 / (tile.cols - 1) as f32,
                row as f32 / (tile.rows - 1) as f32,
            ]);
        }
    }

    let mut indices = Vec::with_capacity((tile.rows - 1) * (tile.cols - 1) * 6);
    for row in 0..tile.rows - 1 {
        for col in 0..tile.cols - 1 {
            let i0 = (row * tile.cols + col) as u32;
            let i1 = (row * tile.cols + col + 1) as u32;
            let i2 = ((row + 1) * tile.cols + col) as u32;
            let i3 = ((row + 1) * tile.cols + col + 1) as u32;
            indices.extend_from_slice(&[i0, i2, i1, i1, i2, i3]);
        }
    }

    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(indices));
    mesh.compute_smooth_normals();

    Some(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_load_terrain_mesh_synthetic() {
        let dir = std::env::temp_dir().join("quest3d_bake_test_terrain");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("height_32_49.json");
        // Grille 3x3 minimale mais valide.
        std::fs::write(
            &path,
            r#"{"rows":3,"cols":3,"xMin":0.0,"xMax":100.0,"yMin":0.0,"yMax":100.0,
                "grid":[[0.0,1.0,0.0],[1.0,2.0,1.0],[0.0,1.0,0.0]]}"#,
        )
        .unwrap();

        let mesh = load_terrain_mesh(&path, 50.0, 50.0).expect("mesh construit depuis le height tile synthétique");
        assert_eq!(mesh.count_vertices(), 9);
        assert_eq!(mesh.indices().unwrap().len(), 8 * 3); // 2x2 quads x 2 triangles
        assert!(mesh.attribute(Mesh::ATTRIBUTE_NORMAL).is_some());

        // Fichier absent -> None (comportement historique).
        assert!(load_terrain_mesh(&dir.join("absent.json"), 0.0, 0.0).is_none());

        std::fs::remove_dir_all(&dir).ok();
    }
}
