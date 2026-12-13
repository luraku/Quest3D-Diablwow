//! Backend « bake » de source de données monde (DEC-012). TSK-1426 : le trait
//! `WorldDataSource` et les types échangés entre backends sont dans
//! `quest3d-monde` ; ce module ne garde que `BakeDataSource`.

use std::path::PathBuf;

use avian3d::prelude::Collider;
use bevy::log::{info, warn};
use quest3d_monde::{GroundLayers, SourceKind, WorldDataSource, WorldTile};

use crate::placement::load_placements;
use crate::terrain::{load_layer_manifest, load_terrain_mesh};

/// Backend « bake » : lit les fichiers pré-calculés sous `objects_dir`
/// (racine `OBJECTS_DIR` historique du client).
///
/// `load_tile` retourne toujours `Some` (éventuellement sans terrain) afin de
/// reproduire la branche bake historique de `stream_tiles_system`, qui charge
/// les placements `adt_<tx>_<ty>.json` même quand le heightfield est absent.
pub struct BakeDataSource {
    pub objects_dir: PathBuf,
}

impl BakeDataSource {
    pub fn new(objects_dir: impl Into<PathBuf>) -> Self {
        Self {
            objects_dir: objects_dir.into(),
        }
    }

    fn height_path(&self, continent: &str, tx: i32, ty: i32) -> PathBuf {
        self.objects_dir.join(continent).join(format!("height_{tx}_{ty}.json"))
    }

    fn placements_path(&self, continent: &str, tx: i32, ty: i32) -> PathBuf {
        self.objects_dir.join(continent).join(format!("adt_{tx}_{ty}.json"))
    }
}

impl WorldDataSource for BakeDataSource {
    fn name(&self) -> &'static str {
        "bake"
    }

    fn has_tile(&self, continent: &str, tx: i32, ty: i32) -> bool {
        self.height_path(continent, tx, ty).exists()
    }

    fn load_tile(&self, continent: &str, tx: i32, ty: i32, origin_x: f32, origin_y: f32) -> Option<WorldTile> {
        let height_path = self.height_path(continent, tx, ty);

        let mut terrain_mesh = None;
        let mut terrain_collider = None;
        let mut ground_layers = None;

        // TSK-293 (diagnostic) : ce fallback était totalement silencieux en cas
        // d'échec -- aucune trace ne permettait de distinguer "fichier baked
        // manquant/invalide" de "tuile hors monde", ce qui a empêché de diagnostiquer
        // le rapport utilisateur "il manque le sol presque partout" alors que les
        // fichiers `height_{tx}_{ty}.json` existent bel et bien sur le disque pour
        // les tuiles concernées (continent Azeroth).
        if !height_path.exists() {
            warn!("tile ({tx}, {ty}): fallback baked -- height_path introuvable sur disque : {}", height_path.display());
        }
        // TSK-296 : le collider de terrain doit provenir du même mesh que le
        // rendu visuel (`height_{tx}_{ty}.json`), sinon les deux surfaces ne
        // coïncident pas exactement et le raycast vertical de ground-snap
        // (`toggle_camera_mode`, `follow_camera_system`, `camera_fps.rs`)
        // retombe tantôt sous le sol tantôt au-dessus (joueur flottant/marchant
        // dans le vide) selon quel collider répond en premier. Le fichier
        // `collision_{tx}_{ty}.json` dédié n'est pas garanti aligné avec le mesh
        // visuel (pipeline de bake distinct) -- il n'est donc plus utilisé pour
        // les tuiles couvertes par le fallback baked ; seul le collider dérivé
        // du mesh réellement affiché est spawné.
        if let Some(mesh) = load_terrain_mesh(&height_path, origin_x, origin_y) {
            info!("tile ({tx}, {ty}): sol chargé depuis le fallback baked (height_{tx}_{ty}.json)");
            terrain_collider = Collider::trimesh_from_mesh(&mesh);
            let ground_dir = self.objects_dir.join("ground").join(continent);
            let manifest_path = ground_dir.join(format!("layers_{tx}_{ty}.json"));
            match load_layer_manifest(&manifest_path) {
                Some(manifest) => {
                    ground_layers = Some(GroundLayers {
                        manifest,
                        atlas_path: ground_dir.join(format!("atlas_{tx}_{ty}.png")),
                        alpha_path: ground_dir.join(format!("alpha_{tx}_{ty}.png")),
                    });
                }
                None => {
                    warn!("tile ({tx}, {ty}): manifest de layers introuvable/invalide ({}) -- sol rendu en couleur unie sans texture", manifest_path.display());
                }
            }
            terrain_mesh = Some(mesh);
        } else if height_path.exists() {
            warn!("tile ({tx}, {ty}): height_{tx}_{ty}.json présent sur disque mais ÉCHEC de parsing/construction du mesh -- AUCUN sol ne sera rendu pour cette tuile");
        }

        Some(WorldTile {
            source: SourceKind::Bake,
            terrain_mesh,
            terrain_collider,
            ground_layers,
            native_ground_layers: None,
            placements: load_placements(&self.placements_path(continent, tx, ty)),
            ground_clutter: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Le backend bake ne déclare une tuile que si `height_<tx>_<ty>.json`
    /// existe (condition historique de bascule du mode auto, TSK-295).
    #[test]
    fn test_bake_has_tile() {
        let dir = std::env::temp_dir().join("quest3d_bake_test_source");
        let cont_dir = dir.join("Azeroth");
        std::fs::create_dir_all(&cont_dir).unwrap();
        std::fs::write(
            cont_dir.join("height_32_49.json"),
            r#"{"rows":3,"cols":3,"xMin":0.0,"xMax":100.0,"yMin":0.0,"yMax":100.0,
                "grid":[[0.0,1.0,0.0],[1.0,2.0,1.0],[0.0,1.0,0.0]]}"#,
        )
        .unwrap();

        let bake = BakeDataSource::new(&dir);
        assert!(bake.has_tile("Azeroth", 32, 49));
        assert!(!bake.has_tile("Azeroth", 0, 0));

        // Tuile existante : mesh + collider présents, pas de layers (pas de
        // manifest), source taguée bake.
        let tile = bake.load_tile("Azeroth", 32, 49, 0.0, 0.0).expect("tuile bake chargée");
        assert_eq!(tile.source, SourceKind::Bake);
        assert!(tile.terrain_mesh.is_some());
        assert!(tile.ground_layers.is_none());
        assert!(tile.placements.is_empty());

        // Tuile absente : toujours Some (branche bake historique) mais sans terrain.
        let empty = bake.load_tile("Azeroth", 0, 0, 0.0, 0.0).expect("branche bake historique");
        assert!(empty.terrain_mesh.is_none());
        assert!(empty.placements.is_empty());

        std::fs::remove_dir_all(&dir).ok();
    }
}
