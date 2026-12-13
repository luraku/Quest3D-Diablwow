use glam::{Mat4, Quat, Vec3};

use crate::coords::{placement_rotation, to_scene};

/// Résolution pure d'un placement WMO/M2 (chunks MODF/MDDF) en une matrice de
/// transformation scène (Y-up), sans toucher au moteur de rendu.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacementInstance {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl PlacementInstance {
    /// `kind` est `"m2"` pour un doodad ou toute autre valeur (typiquement
    /// `"wmo"`) pour un bâtiment WMO — les deux appliquent une formule de
    /// rotation différente (voir `coords::placement_rotation`).
    pub fn resolve(
        position: [f32; 3],
        rotation_deg: [f32; 3],
        scale_1024: u16,
        kind: &str,
        center_x: f32,
        center_y: f32,
    ) -> Self {
        let translation = to_scene(position[0], position[1], position[2], center_x, center_y);
        let rotation = placement_rotation(rotation_deg, kind);
        let scale_factor = scale_1024 as f32 / 1024.0;
        Self {
            translation,
            rotation,
            scale: Vec3::splat(scale_factor),
        }
    }

    /// Matrice 4x4 colonne-majeure (compatible glam/Bevy/exports WASM en
    /// tableau `[f32; 16]`).
    pub fn to_matrix(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.translation)
    }

    pub fn to_matrix_array(&self) -> [f32; 16] {
        self.to_matrix().to_cols_array()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_applies_scale_1024_as_identity() {
        let inst = PlacementInstance::resolve([0.0, 0.0, 0.0], [0.0, 0.0, 0.0], 1024, "m2", 0.0, 0.0);
        assert!((inst.scale - Vec3::ONE).length() < 1e-6);
    }

    #[test]
    fn resolve_places_at_expected_scene_offset_from_center() {
        let inst = PlacementInstance::resolve([10.0, -5.0, 3.0], [0.0, 0.0, 0.0], 1024, "m2", 0.0, 0.0);
        // to_scene(wx=10, wy=-5, wz=3, 0, 0) = (-(wy), wz, -(wx)) = (5, 3, -10)
        assert!((inst.translation - Vec3::new(5.0, 3.0, -10.0)).length() < 1e-4);
    }

    #[test]
    fn matrix_array_has_16_components() {
        let inst = PlacementInstance::resolve([1.0, 2.0, 3.0], [0.0, 45.0, 0.0], 512, "wmo", 0.0, 0.0);
        assert_eq!(inst.to_matrix_array().len(), 16);
    }
}
