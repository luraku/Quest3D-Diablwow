//! TSK-976 -- filtre de couleur en post-traitement : une matrice 3x3 appliquee a la vue, avant le
//! tonemapping (meme place que la pile d'effets de Bevy). Sert a corriger (daltonisation) ou a
//! simuler les trois daltonismes. Composant `FiltreDeCouleur` sur la camera principale ; sans lui,
//! la passe n'existe pas.

use bevy::core_pipeline::{schedule::Core3d, tonemapping::tonemapping, FullscreenShader};
use bevy::prelude::*;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::render_resource::binding_types::{sampler, texture_2d, uniform_buffer};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, CachedRenderPipelineId, ColorTargetState, ColorWrites, DynamicUniformBuffer, FilterMode, FragmentState, Operations, PipelineCache,
    RenderPassColorAttachment, RenderPassDescriptor, RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor, ShaderStages, ShaderType, SpecializedRenderPipeline, SpecializedRenderPipelines,
    TextureFormat, TextureSampleType,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::view::{ExtractedView, ViewTarget};
use bevy::render::{GpuResourceAppExt, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;

/// La matrice (lignes = sortie RGB, colonnes = entree RGB).
#[derive(Component, Clone, Copy, Debug, PartialEq, ExtractComponent)]
#[extract_app(RenderApp)]
pub struct FiltreDeCouleur {
    pub matrice: Mat3,
}

/// Simulation des daltonismes (Machado, Oliveira et Fernandes 2009, severite 1), lignes RGB.
pub fn matrice_de_simulation(genre: Daltonisme) -> Mat3 {
    let l = match genre {
        Daltonisme::Deuteranopie => [[0.367322, 0.860646, -0.227968], [0.280085, 0.672501, 0.047413], [-0.011820, 0.042940, 0.968881]],
        Daltonisme::Protanopie => [[0.152286, 1.052583, -0.204868], [0.114503, 0.786281, 0.099216], [-0.003882, -0.048116, 1.051998]],
        Daltonisme::Tritanopie => [[1.255528, -0.076749, -0.178779], [-0.078411, 0.930809, 0.147602], [0.004733, 0.691367, 0.303900]],
    };
    Mat3::from_cols_array_2d(&l).transpose()
}

/// Correction (daltonisation) : l'erreur perdue par la simulation est reportee sur les canaux
/// que l'oeil distingue encore (Fidaner, Lin et Ozguven 2005).
pub fn matrice_de_correction(genre: Daltonisme) -> Mat3 {
    let report = match genre {
        Daltonisme::Deuteranopie | Daltonisme::Protanopie => [[0.0, 0.0, 0.0], [0.7, 1.0, 0.0], [0.7, 0.0, 1.0]],
        Daltonisme::Tritanopie => [[1.0, 0.0, 0.7], [0.0, 1.0, 0.7], [0.0, 0.0, 0.0]],
    };
    let report = Mat3::from_cols_array_2d(&report).transpose();
    Mat3::IDENTITY + report * (Mat3::IDENTITY - matrice_de_simulation(genre))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Daltonisme {
    Deuteranopie,
    Protanopie,
    Tritanopie,
}

/// CVar `quest3dColorFilter` : 0 aucun ; 1, 2, 3 correction (deuteranopie, protanopie, tritanopie) ;
/// 4, 5, 6 simulation.
pub fn matrice_du_reglage(reglage: u8) -> Option<Mat3> {
    let genre = match reglage % 3 {
        1 => Daltonisme::Deuteranopie,
        2 => Daltonisme::Protanopie,
        _ => Daltonisme::Tritanopie,
    };
    match reglage {
        0 => None,
        1..=3 => Some(matrice_de_correction(genre)),
        4..=6 => Some(matrice_de_simulation(genre)),
        _ => None,
    }
}

#[derive(ShaderType, Default, Clone, Copy)]
pub struct FiltreUniforme {
    pub matrice: Mat3,
}

#[derive(Resource)]
struct PipelineDuFiltre {
    disposition: BindGroupLayoutDescriptor,
    echantillonneur: Sampler,
    sommets: FullscreenShader,
    fragment: Handle<Shader>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct CleDuFiltre {
    format: TextureFormat,
}

impl SpecializedRenderPipeline for PipelineDuFiltre {
    type Key = CleDuFiltre;

    fn specialize(&self, key: Self::Key) -> RenderPipelineDescriptor {
        RenderPipelineDescriptor {
            label: Some("filtre de couleur".into()),
            layout: vec![self.disposition.clone()],
            vertex: self.sommets.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: self.fragment.clone(),
                targets: vec![Some(ColorTargetState { format: key.format, blend: None, write_mask: ColorWrites::ALL })],
                ..default()
            }),
            ..default()
        }
    }
}

#[derive(Component)]
struct IdDePipelineDuFiltre(CachedRenderPipelineId);

#[derive(Resource, Default)]
struct TamponDuFiltre(DynamicUniformBuffer<FiltreUniforme>);

#[derive(Component)]
struct DecalageDuFiltre(u32);

fn initialiser_le_pipeline(mut commands: Commands, render_device: Res<RenderDevice>, sommets: Res<FullscreenShader>, asset_server: Res<AssetServer>) {
    let disposition = BindGroupLayoutDescriptor::new(
        "filtre de couleur : disposition",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (texture_2d(TextureSampleType::Float { filterable: true }), sampler(SamplerBindingType::Filtering), uniform_buffer::<FiltreUniforme>(true)),
        ),
    );
    let echantillonneur = render_device.create_sampler(&SamplerDescriptor { min_filter: FilterMode::Linear, mag_filter: FilterMode::Linear, ..default() });
    commands.insert_resource(PipelineDuFiltre { disposition, echantillonneur, sommets: sommets.clone(), fragment: asset_server.load("shaders/filtre_couleur.wesl") });
}

fn preparer_les_pipelines(
    mut commands: Commands,
    pipeline_cache: Res<PipelineCache>,
    mut pipelines: ResMut<SpecializedRenderPipelines<PipelineDuFiltre>>,
    pipeline: Res<PipelineDuFiltre>,
    vues: Query<(Entity, &ExtractedView), With<FiltreDeCouleur>>,
) {
    for (entite, vue) in vues.iter() {
        let id = pipelines.specialize(&pipeline_cache, &pipeline, CleDuFiltre { format: vue.target_format });
        commands.entity(entite).insert(IdDePipelineDuFiltre(id));
    }
}

fn preparer_les_uniformes(mut commands: Commands, mut tampon: ResMut<TamponDuFiltre>, render_device: Res<RenderDevice>, render_queue: Res<RenderQueue>, vues: Query<(Entity, &FiltreDeCouleur)>) {
    tampon.0.clear();
    for (entite, filtre) in vues.iter() {
        let decalage = tampon.0.push(&FiltreUniforme { matrice: filtre.matrice });
        commands.entity(entite).insert(DecalageDuFiltre(decalage));
    }
    tampon.0.write_buffer(&render_device, &render_queue);
}

fn passe_du_filtre(
    vue: ViewQuery<(&ViewTarget, &IdDePipelineDuFiltre, &DecalageDuFiltre)>,
    pipeline_cache: Res<PipelineCache>,
    pipeline: Res<PipelineDuFiltre>,
    tampon: Res<TamponDuFiltre>,
    mut ctx: RenderContext,
) {
    let (cible, id, decalage) = vue.into_inner();
    let Some(rendu) = pipeline_cache.get_render_pipeline(id.0) else { return };
    let Some(liaison_uniforme) = tampon.0.binding() else { return };
    let post = cible.post_process_write();
    let descripteur = RenderPassDescriptor {
        label: Some("filtre de couleur"),
        color_attachments: &[Some(RenderPassColorAttachment { view: post.destination, depth_slice: None, resolve_target: None, ops: Operations::default() })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    };
    let groupe = ctx.render_device().create_bind_group(
        Some("filtre de couleur : groupe"),
        &pipeline_cache.get_bind_group_layout(&pipeline.disposition),
        &BindGroupEntries::sequential((post.source, &pipeline.echantillonneur, liaison_uniforme)),
    );
    let mut passe = ctx.begin_tracked_render_pass(descripteur);
    passe.set_render_pipeline(rendu);
    passe.set_bind_group(0, &groupe, &[decalage.0]);
    passe.draw(0..3, 0..1);
}

pub struct FiltreDeCouleurPlugin;

impl Plugin for FiltreDeCouleurPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(ExtractComponentPlugin::<FiltreDeCouleur>::default());
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
        render_app
            .init_gpu_resource::<SpecializedRenderPipelines<PipelineDuFiltre>>()
            .init_gpu_resource::<TamponDuFiltre>()
            .add_systems(RenderStartup, initialiser_le_pipeline)
            .add_systems(Render, (preparer_les_pipelines, preparer_les_uniformes).in_set(RenderSystems::Prepare))
            // TSK-1424 : apres la courbe a epaule (le filtre ecrete a 1).
            .add_systems(Core3d, passe_du_filtre.after(crate::tonemap_epaule::PasseDeLEpaule).before(tonemapping));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matrices_de_daltonisme() {
        assert!(matrice_du_reglage(0).is_none());
        // Simulation : un rouge pur devient terne pour un deuteranope (R et G rapproches).
        let sim = matrice_de_simulation(Daltonisme::Deuteranopie);
        let rouge = sim * Vec3::new(1.0, 0.0, 0.0);
        assert!((rouge.x - rouge.y).abs() < 0.15, "{rouge}");
        // Une couleur neutre reste neutre (lignes de somme 1).
        let gris = sim * Vec3::splat(0.5);
        assert!((gris - Vec3::splat(0.5)).abs().max_element() < 0.02, "{gris}");
        // Correction : le rouge pur garde son rouge et gagne du bleu, pour rester distinct du vert.
        let corr = matrice_de_correction(Daltonisme::Deuteranopie) * Vec3::new(1.0, 0.0, 0.0);
        assert!(corr.x > 0.99 && corr.z > 0.3, "{corr}");
        let vert = matrice_de_correction(Daltonisme::Deuteranopie) * Vec3::new(0.0, 1.0, 0.0);
        assert!((corr - vert).length() > 0.5, "rouge et vert corriges doivent differer : {corr} {vert}");
        assert!(matrice_du_reglage(3).is_some() && matrice_du_reglage(6).is_some() && matrice_du_reglage(7).is_none());
    }
}
