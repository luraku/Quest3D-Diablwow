//! Façade Bevy sur `quest3d-world::coords` (TSK-373 Lot E) -- `bevy::math::Vec3`/`Quat`
//! SONT `glam::Vec3`/`Quat` (Bevy réexporte glam tel quel, vérifié via `Cargo.lock`), donc ce
//! réexport est un swap zéro-coût : aucune conversion, aucun changement de comportement.
//! La logique elle-même vit désormais dans le crate pur `quest3d-world`, réutilisable par un
//! moteur Web/Wasm sans dépendre de Bevy.

pub use quest3d_world::{
    degres_de_placement, placement_rotation, tile_center_world, to_scene, to_world, world_to_tile, zup_rotation,
    ADT_TILE_YD,
};
