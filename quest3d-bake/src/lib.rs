//! Crate `quest3d-bake` -- backend « bake » de source de données monde pour Quest3D.
//!
//! TSK-313 (DEC-012) : ce crate encapsule la lecture des fichiers pré-calculés
//! par le pipeline Python de quest-manager (`height_*.json`, `layers_*.json`,
//! `atlas_*.png`, `adt_*.json` de placements), code **déplacé tel quel** depuis
//! `src/terrain.rs` / `src/placements.rs` / `src/tiles.rs` du client.
//!
//! TSK-1426 : reliquat conservé (mode `DataSource::Bake`). Le trait commun
//! `WorldDataSource`, les types échangés entre backends (`WorldTile`,
//! `SourceKind`, `GroundLayers`, `Placement`...) et le matériau du terrain
//! sont dans `quest3d-monde`, dont ce crate dépend ; le chargement natif
//! n'importe plus rien d'ici.

pub mod placement;
pub mod source;
pub mod terrain;

pub use placement::load_placements;
pub use source::BakeDataSource;
pub use terrain::{load_collision_mesh, load_layer_manifest, load_terrain_mesh};
