use glam::Vec3;
use quest3d_formats::m2::M2Model;

/// Nœud de joint de la hiérarchie squelettique, en espace local par rapport au parent.
#[derive(Debug, Clone)]
pub struct Joint {
    pub name: String,
    pub parent_idx: Option<usize>,
    /// Translation de bind-pose locale (espace modèle relatif au parent, pivot - pivot_parent).
    pub local_bind_translation: Vec3,
}

/// Construit la hiérarchie de joints depuis les `M2Bone` d'un modèle M2 (port pur, sans Bevy,
/// de la logique historiquement dans `src/m2_anim_loader.rs::build_joint_hierarchy`).
pub fn build_joint_hierarchy(m2: &M2Model) -> Vec<Joint> {
    m2.bones
        .iter()
        .enumerate()
        .map(|(i, bone)| {
            let parent_idx = if bone.parent_bone >= 0 {
                Some(bone.parent_bone as usize)
            } else {
                None
            };

            let local_pos = match parent_idx {
                Some(pidx) if pidx < m2.bones.len() => {
                    let parent_pivot = m2.bones[pidx].pivot;
                    Vec3::new(
                        bone.pivot[0] - parent_pivot[0],
                        bone.pivot[1] - parent_pivot[1],
                        bone.pivot[2] - parent_pivot[2],
                    )
                }
                _ => Vec3::new(bone.pivot[0], bone.pivot[1], bone.pivot[2]),
            };

            Joint {
                name: format!("bone_{i}"),
                parent_idx,
                local_bind_translation: local_pos,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_formats::m2::M2Bone;

    fn bone(parent: i16, pivot: [f32; 3]) -> M2Bone {
        M2Bone { parent_bone: parent, pivot, ..Default::default() }
    }

    #[test]
    fn root_bone_has_no_parent_and_absolute_pivot() {
        let m2 = M2Model { bones: vec![bone(-1, [1.0, 2.0, 3.0])], ..Default::default() };
        let joints = build_joint_hierarchy(&m2);
        assert_eq!(joints[0].parent_idx, None);
        assert_eq!(joints[0].local_bind_translation, Vec3::new(1.0, 2.0, 3.0));
    }

    #[test]
    fn child_bone_translation_is_relative_to_parent_pivot() {
        let m2 = M2Model {
            bones: vec![bone(-1, [10.0, 0.0, 0.0]), bone(0, [12.0, 5.0, 0.0])],
            ..Default::default()
        };
        let joints = build_joint_hierarchy(&m2);
        assert_eq!(joints[1].parent_idx, Some(0));
        assert_eq!(joints[1].local_bind_translation, Vec3::new(2.0, 5.0, 0.0));
    }
}
