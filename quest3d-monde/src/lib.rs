//! Crate `quest3d-monde` -- types partagés du monde de Quest3D.
//!
//! TSK-1426 : sortis de `quest3d-bake`, qui ne garde que le backend « bake »
//! (lecture des fichiers pré-calculés `height_*.json`, `layers_*.json`,
//! `adt_*.json`). Le chargement natif (ADT/MPQ en mémoire) et le backend bake
//! échangent ces types : trait [`WorldDataSource`], [`WorldTile`],
//! [`SourceKind`], [`Placement`], couches de sol ([`GroundLayers`],
//! [`NativeGroundLayers`]) et matériau du terrain [`TerrainMaterial`] (shader
//! `shaders/terrain.wesl`). Couplés à Bevy (`Mesh`, `Material`) et Avian3d
//! (`Collider`).

pub mod placement;
pub mod source;
pub mod terrain;

pub use placement::Placement;
pub use source::{GroundClutterInstance, GroundLayers, SourceKind, WorldDataSource, WorldTile};
pub use terrain::{
    eau_en_uniforme, layer_manifest_to_index_image, LayerManifest, NativeGroundLayers, TerrainMaterial, ATLAS_TILE_SIZE, SANS_EAU,
};
