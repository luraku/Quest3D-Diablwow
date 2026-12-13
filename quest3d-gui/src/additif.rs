//! Fusion additive des textures d'interface (`alphaMode="ADD"`,
//! `SetBlendMode("ADD")`) : lueurs et surbrillances du client. Dessinees en
//! melange alpha, ces textures (noires hors de leur halo) masquaient ce
//! qu'elles devaient eclairer : onglets du chat, onglet de specialisation du
//! grimoire, lueur des plaques de nom, surbrillance des boutons.
//! Bevy 0.19 et 0.20 n'ont pas de mode additif en 2D : materiau dedie.

use bevy::asset::Asset;
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::prelude::*;
use bevy::reflect::TypePath;
use bevy::render::render_resource::{
    AsBindGroup, BlendComponent, BlendFactor, BlendOperation, BlendState, RenderPipelineDescriptor,
    SpecializedMeshPipelineError,
};
use bevy::shader::ShaderRef;
use bevy::sprite_render::{AlphaMode2d, Material2d, Material2dKey, Material2dPipeline};

#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct MateriauAdditif {
    #[uniform(0)]
    pub couleur: LinearRgba,
    #[uniform(0)]
    pub uv: Vec4,
    #[texture(1)]
    #[sampler(2)]
    pub texture: Handle<Image>,
}

/// Source * alpha + destination : la lueur s'ajoute a ce qui est dessous.
pub const FUSION_ADDITIVE: BlendState = BlendState {
    color: BlendComponent { src_factor: BlendFactor::SrcAlpha, dst_factor: BlendFactor::One, operation: BlendOperation::Add },
    alpha: BlendComponent { src_factor: BlendFactor::Zero, dst_factor: BlendFactor::One, operation: BlendOperation::Add },
};

impl Material2d for MateriauAdditif {
    fn fragment_shader() -> ShaderRef {
        "shaders/gui_additif.wesl".into()
    }

    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Blend
    }

    fn specialize(
        _pipeline: &Material2dPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: Material2dKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if let Some(fragment) = descriptor.fragment.as_mut() {
            for cible in fragment.targets.iter_mut().flatten() {
                cible.blend = Some(FUSION_ADDITIVE);
            }
        }
        Ok(())
    }
}

/// Le mode de fusion d'une texture est-il additif ?
pub fn est_additif(mode: Option<&str>) -> bool {
    mode.is_some_and(|m| m.eq_ignore_ascii_case("ADD"))
}

/// Portion de texture (u_min, v_min, u_max, v_max) depuis `SetTexCoord`
/// (gauche, droite, haut, bas), retournements compris.
pub fn portion_uv(tex_coords: Option<(f32, f32, f32, f32)>) -> Vec4 {
    match tex_coords {
        Some((l, r, t, b)) => Vec4::new(l, t, r, b),
        None => Vec4::new(0.0, 0.0, 1.0, 1.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_mode_add_est_reconnu_et_la_portion_suit_les_coordonnees() {
        assert!(est_additif(Some("ADD")) && est_additif(Some("add")));
        assert!(!est_additif(Some("BLEND")) && !est_additif(None));
        assert_eq!(portion_uv(None), Vec4::new(0.0, 0.0, 1.0, 1.0));
        assert_eq!(portion_uv(Some((1.0, 0.0, 0.25, 0.75))), Vec4::new(1.0, 0.25, 0.0, 0.75), "retournement horizontal");
        assert_eq!(FUSION_ADDITIVE.color.dst_factor, BlendFactor::One);
    }
}
