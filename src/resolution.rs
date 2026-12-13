//! TSK-968 -- rendu a resolution reduite et nettete : la passe principale de la camera 3D est
//! rendue a `quest3dRenderScale` (0,5 a 1) de la fenetre par `MainPassResolutionOverride` (pose
//! sur l'entite de rendu a l'extraction), l'interface restant a la resolution native ; une passe
//! RCAS (`quest3dSharpness`, shader `nettete.wesl`) agrandit la zone reduite a toute la cible (Bevy ne le
//! fait pas : sans elle, la scene restait dans un coin, TSK-1027) et l'accentue, avant le tonemapping.
// shortcut: le shader agrandit par `echelle`, pas par le rapport exact apres arrondi pair de `taille_reduite`
// (au plus un pixel d'ecart) ; passer la taille reelle en uniforme si un liseré se voit.

use bevy::camera::MainPassResolutionOverride;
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
use bevy::render::sync_world::RenderEntity;
use bevy::render::view::{ExtractedView, ViewTarget};
use bevy::render::{Extract, ExtractSchedule, GpuResourceAppExt, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;

#[derive(Resource, Debug, Clone, PartialEq)]
pub struct ResolutionDeRendu {
    /// Fraction de la resolution de la fenetre pour la scene 3D (1 = native).
    pub echelle: f32,
    /// Nettete RCAS 0..1 (0 = passe absente).
    pub nettete: f32,
}

impl Default for ResolutionDeRendu {
    fn default() -> Self {
        Self { echelle: 1.0, nettete: 0.0 }
    }
}

/// Sur la camera principale : l'echelle de rendu demandee.
#[derive(Component, Clone, Copy, Debug, PartialEq, ExtractComponent)]
#[extract_app(RenderApp)]
pub struct EchelleDeRendu(pub f32);

/// Sur la camera principale : nettete et echelle pour la passe RCAS.
#[derive(Component, Clone, Copy, Debug, PartialEq, ExtractComponent)]
#[extract_app(RenderApp)]
pub struct Nettete {
    pub nettete: f32,
    pub echelle: f32,
}

/// Taille de la passe principale pour une fenetre et une echelle (paire, au moins 64 px).
pub fn taille_reduite(fenetre: UVec2, echelle: f32) -> UVec2 {
    let e = echelle.clamp(0.25, 1.0);
    let w = ((fenetre.x as f32 * e) as u32).max(64) & !1;
    let h = ((fenetre.y as f32 * e) as u32).max(64) & !1;
    UVec2::new(w.min(fenetre.x), h.min(fenetre.y))
}

/// Pose ou retire les composants sur la camera principale selon le reglage.
pub fn appliquer_la_resolution_system(reglage: Res<ResolutionDeRendu>, mut commands: Commands, camera: Query<Entity, With<crate::split_screen::PrimaryCamera>>, mut dernier: Local<Option<ResolutionDeRendu>>) {
    if dernier.as_ref() == Some(&*reglage) {
        return;
    }
    *dernier = Some(reglage.clone());
    let Ok(e) = camera.single() else { return };
    let mut cmd = commands.entity(e);
    if reglage.echelle < 0.999 {
        cmd.insert(EchelleDeRendu(reglage.echelle));
    } else {
        cmd.remove::<EchelleDeRendu>();
    }
    // TSK-1027 : la passe agrandit aussi la scene reduite : elle tourne des que l'echelle est sous 1.
    if reglage.nettete > 0.001 || reglage.echelle < 0.999 {
        cmd.insert(Nettete { nettete: reglage.nettete, echelle: reglage.echelle.clamp(0.25, 1.0) });
    } else {
        cmd.remove::<Nettete>();
    }
    info!("[resolution] echelle {:.2}, nettete {:.2}", reglage.echelle, reglage.nettete);
}

/// Monde de rendu : `MainPassResolutionOverride` d'apres l'echelle et la taille physique de la vue.
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
fn extraire_l_echelle(mut commands: Commands, cameras: Extract<Query<(RenderEntity, &Camera, Option<&EchelleDeRendu>), With<crate::split_screen::PrimaryCamera>>>) {
    for (entite, camera, echelle) in cameras.iter() {
        let mut cmd = commands.entity(entite);
        match (echelle, camera.physical_viewport_size()) {
            (Some(e), Some(taille)) if e.0 < 0.999 => {
                cmd.insert(MainPassResolutionOverride(taille_reduite(taille, e.0)));
            }
            _ => {
                cmd.remove::<MainPassResolutionOverride>();
            }
        }
    }
}

#[derive(ShaderType, Default, Clone, Copy)]
struct NetteteUniforme {
    nettete: f32,
    echelle: f32,
}

#[derive(Resource)]
struct PipelineDeNettete {
    disposition: BindGroupLayoutDescriptor,
    echantillonneur: Sampler,
    sommets: FullscreenShader,
    fragment: Handle<Shader>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct CleDeNettete {
    format: TextureFormat,
}

impl SpecializedRenderPipeline for PipelineDeNettete {
    type Key = CleDeNettete;

    fn specialize(&self, key: Self::Key) -> RenderPipelineDescriptor {
        RenderPipelineDescriptor {
            label: Some("nettete".into()),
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
struct IdDePipelineDeNettete(CachedRenderPipelineId);

#[derive(Resource, Default)]
struct TamponDeNettete(DynamicUniformBuffer<NetteteUniforme>);

#[derive(Component)]
struct DecalageDeNettete(u32);

fn initialiser(mut commands: Commands, render_device: Res<RenderDevice>, sommets: Res<FullscreenShader>, asset_server: Res<AssetServer>) {
    let disposition = BindGroupLayoutDescriptor::new(
        "nettete : disposition",
        &BindGroupLayoutEntries::sequential(ShaderStages::FRAGMENT, (texture_2d(TextureSampleType::Float { filterable: true }), sampler(SamplerBindingType::Filtering), uniform_buffer::<NetteteUniforme>(true))),
    );
    let echantillonneur = render_device.create_sampler(&SamplerDescriptor { min_filter: FilterMode::Linear, mag_filter: FilterMode::Linear, ..default() });
    commands.insert_resource(PipelineDeNettete { disposition, echantillonneur, sommets: sommets.clone(), fragment: asset_server.load("shaders/nettete.wesl") });
}

fn preparer_les_pipelines(mut commands: Commands, pipeline_cache: Res<PipelineCache>, mut pipelines: ResMut<SpecializedRenderPipelines<PipelineDeNettete>>, pipeline: Res<PipelineDeNettete>, vues: Query<(Entity, &ExtractedView), With<Nettete>>) {
    for (entite, vue) in vues.iter() {
        let id = pipelines.specialize(&pipeline_cache, &pipeline, CleDeNettete { format: vue.target_format });
        commands.entity(entite).insert(IdDePipelineDeNettete(id));
    }
}

fn preparer_les_uniformes(mut commands: Commands, mut tampon: ResMut<TamponDeNettete>, render_device: Res<RenderDevice>, render_queue: Res<RenderQueue>, vues: Query<(Entity, &Nettete)>) {
    tampon.0.clear();
    for (entite, n) in vues.iter() {
        let decalage = tampon.0.push(&NetteteUniforme { nettete: n.nettete, echelle: n.echelle });
        commands.entity(entite).insert(DecalageDeNettete(decalage));
    }
    tampon.0.write_buffer(&render_device, &render_queue);
}

fn passe_de_nettete(vue: ViewQuery<(&ViewTarget, &IdDePipelineDeNettete, &DecalageDeNettete)>, pipeline_cache: Res<PipelineCache>, pipeline: Res<PipelineDeNettete>, tampon: Res<TamponDeNettete>, mut ctx: RenderContext) {
    let (cible, id, decalage) = vue.into_inner();
    let Some(rendu) = pipeline_cache.get_render_pipeline(id.0) else { return };
    let Some(liaison) = tampon.0.binding() else { return };
    let post = cible.post_process_write();
    let descripteur = RenderPassDescriptor {
        label: Some("nettete"),
        color_attachments: &[Some(RenderPassColorAttachment { view: post.destination, depth_slice: None, resolve_target: None, ops: Operations::default() })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    };
    let groupe = ctx.render_device().create_bind_group(Some("nettete : groupe"), &pipeline_cache.get_bind_group_layout(&pipeline.disposition), &BindGroupEntries::sequential((post.source, &pipeline.echantillonneur, liaison)));
    let mut passe = ctx.begin_tracked_render_pass(descripteur);
    passe.set_render_pipeline(rendu);
    passe.set_bind_group(0, &groupe, &[decalage.0]);
    passe.draw(0..3, 0..1);
}

pub struct ResolutionPlugin;

impl Plugin for ResolutionPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ResolutionDeRendu>()
            .add_plugins((ExtractComponentPlugin::<EchelleDeRendu>::default(), ExtractComponentPlugin::<Nettete>::default()))
            .add_systems(Update, appliquer_la_resolution_system);
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
        render_app
            .init_gpu_resource::<SpecializedRenderPipelines<PipelineDeNettete>>()
            .init_gpu_resource::<TamponDeNettete>()
            .add_systems(ExtractSchedule, extraire_l_echelle)
            .add_systems(RenderStartup, initialiser)
            .add_systems(Render, (preparer_les_pipelines, preparer_les_uniformes).in_set(RenderSystems::Prepare))
            // TSK-1027 : apres les passes principales (sinon elle agrandissait l'image precedente et la scene
            // reduite etait redessinee dans le coin par-dessus), avant le tonemapping.
            .add_systems(Core3d, passe_de_nettete.in_set(bevy::core_pipeline::schedule::Core3dSystems::PostProcess).before(crate::tonemap_epaule::PasseDeLEpaule).before(tonemapping));
    }
}

#[cfg(test)]
mod tests {

    /// TSK-1027 : sous l'echelle 1, la passe (qui agrandit la scene reduite) est posee meme sans nettete ;
    /// a l'echelle 1 et sans nettete, rien n'est pose.
    #[test]
    fn la_passe_d_agrandissement_suit_l_echelle() {
        let mut app = App::new();
        app.insert_resource(ResolutionDeRendu { echelle: 0.5, nettete: 0.0 }).add_systems(Update, appliquer_la_resolution_system);
        let camera = app.world_mut().spawn(crate::split_screen::PrimaryCamera).id();
        app.update();
        assert_eq!(app.world().get::<Nettete>(camera).map(|n| n.echelle), Some(0.5));
        *app.world_mut().resource_mut::<ResolutionDeRendu>() = ResolutionDeRendu { echelle: 1.0, nettete: 0.0 };
        app.update();
        assert!(app.world().get::<Nettete>(camera).is_none());
        assert!(app.world().get::<EchelleDeRendu>(camera).is_none());
    }

    use super::*;

    #[test]
    fn tailles_reduites() {
        assert_eq!(taille_reduite(UVec2::new(1920, 1080), 0.67), UVec2::new(1286, 722));
        assert_eq!(taille_reduite(UVec2::new(1920, 1080), 1.0), UVec2::new(1920, 1080));
        assert_eq!(taille_reduite(UVec2::new(100, 100), 0.1), UVec2::new(64, 64), "plancher 64 px");
        assert_eq!(taille_reduite(UVec2::new(50, 40), 0.5), UVec2::new(50, 40), "jamais plus grand que la fenetre");
    }
}
