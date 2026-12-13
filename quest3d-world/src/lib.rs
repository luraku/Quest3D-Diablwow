//! `quest3d-world` — maths de coordonnées et de placement du monde WoW 3.3.5a
//! (100% agnostique de Bevy) :
//! - Conversion coordonnées serveur (Z-up) <-> scène (Y-up), calcul de centre de tuile ADT.
//! - Résolution de placements WMO/M2 (chunks MODF/MDDF) en matrice de transformation pure.
//! - La triangulation de terrain avec masque de trous `is_hole` (MCNK) vit déjà en pur Rust
//!   dans `quest3d_formats::adt` (`MapChunk::triangulate`) — réexportée ici plutôt que dupliquée.

pub mod coords;
pub mod placements;
pub mod transports;

pub use coords::{degres_de_placement, placement_rotation, tile_center_world, to_scene, to_world, world_to_tile, zup_rotation, ADT_TILE_YD};
pub use placements::PlacementInstance;

/// Réexport de la couche bas-niveau ADT (triangulation, masque `is_hole`, tables MCNK) --
/// déjà agnostique de Bevy dans `quest3d-mpq`, exposée ici pour que les consommateurs
/// "monde" (Bevy natif, Wasm/JS) n'aient qu'une seule dépendance à cibler.
pub use quest3d_formats::adt::{AdtTile, AdtTerrainMesh, ChunkMesh, DoodadPlacement, MapChunk, WmoPlacement};

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-373 : vérifie que le masque `is_hole` (déjà validé unitairement dans
    /// `quest3d-mpq`) reste bien accessible et cohérent via la façade `quest3d-world`.
    #[test]
    fn chunk_triangulation_respects_hole_mask() {
        let chunk = MapChunk {
            // Trou complet (tous les bits à 1) sur le masque de trous (MCNK.holes).
            holes: 0xFFFF,
            ..Default::default()
        };
        assert!(chunk.is_hole(0, 0));

        let with_holes = chunk.triangulate(0, 0, 0.0, 0.0, true);
        let without_holes = chunk.triangulate(0, 0, 0.0, 0.0, false);
        assert!(without_holes.indices.len() < with_holes.indices.len());
    }

    /// TSK-913 : le niveau grossier garde la grille exterieure 9x9 (memes bords que le niveau
    /// fin, donc pas de fissure), deux triangles par case, enroules vers le haut (+Y).
    #[test]
    fn le_niveau_grossier_partage_ses_bords_avec_le_niveau_fin() {
        let mut chunk = MapChunk::default();
        for (i, h) in chunk.heights.iter_mut().enumerate() {
            *h = (i % 7) as f32 * 0.5;
        }
        let fin = chunk.triangulate_niveau(0, 0, 0.0, 0.0, false, false);
        let grossier = chunk.triangulate_niveau(0, 0, 0.0, 0.0, false, true);
        assert_eq!(fin.positions.len(), 145);
        assert_eq!(grossier.positions.len(), 81);
        assert_eq!(fin.indices.len(), 8 * 8 * 4 * 3);
        assert_eq!(grossier.indices.len(), 8 * 8 * 2 * 3);
        for row in 0..9 {
            for col in 0..9 {
                assert_eq!(grossier.positions[row * 9 + col], fin.positions[row * 17 + col]);
                assert_eq!(grossier.uvs[row * 9 + col], fin.uvs[row * 17 + col]);
            }
        }
        for tri in grossier.indices.as_chunks::<3>().0 {
            let p = |i: u32| grossier.positions[i as usize];
            let (a, b, c) = (p(tri[0]), p(tri[1]), p(tri[2]));
            let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
            let normale_y = u[2] * v[0] - u[0] * v[2];
            assert!(normale_y > 0.0, "triangle {tri:?} enroule vers le bas");
        }
        // Un bit de trou couvre un bloc de 2x2 cases : 4 cases x 2 triangles retires au niveau grossier.
        chunk.holes = 0x0001;
        let troue = chunk.triangulate_niveau(0, 0, 0.0, 0.0, false, true);
        assert_eq!(troue.indices.len(), grossier.indices.len() - 4 * 2 * 3);
    }
}
