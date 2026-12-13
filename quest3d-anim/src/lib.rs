//! `quest3d-anim` — squelette et interpolation de pistes d'animation M2 WoW 3.3.5a
//! (100% agnostique de Bevy) :
//! - `skeleton::Joint` / `build_joint_hierarchy` : hiérarchie d'os en bind-pose, portée
//!   depuis `src/m2_anim_loader.rs::build_joint_hierarchy`.
//! - `interpolate::sample_vec3`/`sample_quat` : interpolation linéaire/sphérique sur les
//!   keyframes `quest3d_formats::m2::AnimKeyframes` (le décodage bas-niveau des pistes M2 --
//!   `M2Model::extract_bone_anim_data` -- vit déjà en pur Rust dans `quest3d-mpq`, réutilisé
//!   ici plutôt que dupliqué).
//! - `M2Skeleton::joint_world_matrices` : calcul des matrices de transformation par joint à
//!   un timestamp donné, en remontant la chaîne de parenté.
//!
//! Limite connue et assumée (DEC-018) : seule l'interpolation linéaire/slerp est implémentée
//! -- l'hermite/bézier évoqués dans TSK-373 ne sont PAS couverts. Vérifié empiriquement via
//! `quest3d-mpq/examples/scan_interpolation_types.rs` sur les ~30 660 modèles `.m2` du client
//! WotLK 3.3.5a complet : `M2Track::interpolation_type` vaut 0 (constant) ou 1 (linéaire) sur
//! 100% des pistes de bones observées, zéro occurrence de hermite (2) ou bézier (3).

pub mod interpolate;
pub mod skeleton;

pub use interpolate::{sample_quat, sample_vec3};
pub use skeleton::{build_joint_hierarchy, Joint};

use glam::{Mat4, Quat, Vec3};
use quest3d_formats::m2::BoneAnimData;

/// Squelette évaluable : hiérarchie de joints en bind-pose.
#[derive(Debug, Clone)]
pub struct M2Skeleton {
    pub joints: Vec<Joint>,
}

impl M2Skeleton {
    pub fn new(joints: Vec<Joint>) -> Self {
        Self { joints }
    }

    /// Calcule la matrice modèle (espace racine) de chaque joint à `time_ms`, en combinant
    /// la translation de bind-pose avec le canal de translation/rotation/scale animé (s'il
    /// existe pour ce joint à cette séquence), puis en remontant la chaîne de parenté.
    ///
    /// `bone_anim` doit avoir la même longueur que `self.joints` (un `BoneAnimData` par os,
    /// potentiellement vide si l'os n'est pas animé dans la séquence courante).
    pub fn joint_world_matrices(&self, bone_anim: &[BoneAnimData], time_ms: u32) -> Vec<Mat4> {
        let locals: Vec<Mat4> = self
            .joints
            .iter()
            .enumerate()
            .map(|(i, joint)| local_joint_matrix(joint, bone_anim.get(i), time_ms))
            .collect();

        let mut world = vec![Mat4::IDENTITY; self.joints.len()];
        for i in 0..self.joints.len() {
            world[i] = match self.joints[i].parent_idx {
                Some(p) if p < i => world[p] * locals[i],
                _ => locals[i],
            };
        }
        world
    }
}

fn local_joint_matrix(joint: &Joint, anim: Option<&BoneAnimData>, time_ms: u32) -> Mat4 {
    let translation = anim
        .and_then(|a| a.translation.as_ref())
        .and_then(|kf| sample_vec3(kf, time_ms))
        .map(|delta| joint.local_bind_translation + delta)
        .unwrap_or(joint.local_bind_translation);

    let rotation = anim
        .and_then(|a| a.rotation.as_ref())
        .and_then(|kf| sample_quat(kf, time_ms))
        .unwrap_or(Quat::IDENTITY);

    let scale = anim
        .and_then(|a| a.scale.as_ref())
        .and_then(|kf| sample_vec3(kf, time_ms))
        .unwrap_or(Vec3::ONE);

    Mat4::from_scale_rotation_translation(scale, rotation, translation)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_only_skeleton_world_matrix_equals_local_bind() {
        let joints = vec![Joint { name: "root".into(), parent_idx: None, local_bind_translation: Vec3::new(1.0, 2.0, 3.0) }];
        let skel = M2Skeleton::new(joints);
        let world = skel.joint_world_matrices(&[BoneAnimData::default()], 0);
        let (_, _, t) = world[0].to_scale_rotation_translation();
        assert_eq!(t, Vec3::new(1.0, 2.0, 3.0));
    }

    #[test]
    fn child_world_matrix_accumulates_parent_translation() {
        let joints = vec![
            Joint { name: "root".into(), parent_idx: None, local_bind_translation: Vec3::new(5.0, 0.0, 0.0) },
            Joint { name: "child".into(), parent_idx: Some(0), local_bind_translation: Vec3::new(2.0, 0.0, 0.0) },
        ];
        let skel = M2Skeleton::new(joints);
        let world = skel.joint_world_matrices(&[BoneAnimData::default(), BoneAnimData::default()], 0);
        let (_, _, t) = world[1].to_scale_rotation_translation();
        assert_eq!(t, Vec3::new(7.0, 0.0, 0.0));
    }
}
