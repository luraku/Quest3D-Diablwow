//! TSK-1424 -- tone mapping a epaule (« shoulder », courbe ecrite pour Quest3D), choix 3 de `quest3dTonemapping`.
//!
//! Bevy n'accepte pas de courbe personnalisee dans son `Tonemapping` : la camera passe en
//! `Tonemapping::Linear` (la passe de Bevy garde l'etalonnage `ColorGrading` et le tramage, sans
//! courbe) et cette passe, placee juste avant (apres le bloom et la nettete, avant le filtre de
//! couleur qui ecrete), applique la courbe sur l'image HDR. Composant `TonemapEpaule` sur la camera
//! principale (pose par `settings::apply_graphic_filter_system`) ; sans lui, la passe n'existe pas.
//!
//! La courbe : identite jusqu'au genou `GENOU` (pied lineaire, les couleurs d'origine du client
//! restent telles quelles), puis `GENOU + r (1 - exp(-(x - GENOU) / r))` avec `r = 1 - GENOU` :
//! continue, de pente 1 au genou, strictement croissante, tend vers 1 sans l'atteindre. Elle porte
//! sur la plus forte composante RVB et l'echelle obtenue s'applique aux trois : teinte conservee.
//! Meme formule que `assets/shaders/tonemap_epaule.wesl`.

use bevy::core_pipeline::{schedule::Core3d, schedule::Core3dSystems, tonemapping::tonemapping, FullscreenShader};
use bevy::prelude::*;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::render_resource::binding_types::{sampler, texture_2d};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, CachedRenderPipelineId, ColorTargetState, ColorWrites, FilterMode, FragmentState, Operations, PipelineCache, RenderPassColorAttachment,
    RenderPassDescriptor, RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor, ShaderStages, SpecializedRenderPipeline, SpecializedRenderPipelines, TextureFormat, TextureSampleType,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::view::{ExtractedView, ViewTarget};
use bevy::render::{GpuResourceAppExt, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;

/// Debut de l'epaule (en lumiere lineaire) : en dessous, la courbe est l'identite.
#[allow(dead_code)] // TSK-1417 : servi seulement par les tests (reference CPU) du tonemapping (meme calcul que le shader)
pub const GENOU: f32 = 0.75;

/// Valeur de `quest3dTonemapping` qui choisit l'epaule.
pub const REGLAGE_EPAULE: u8 = 3;

/// La courbe sur une composante (meme formule que le shader).
#[allow(dead_code)] // TSK-1417 : servi seulement par les tests (reference CPU) du tonemapping (meme calcul que le shader)
pub fn courbe_epaule(x: f32) -> f32 {
    if x <= GENOU {
        return x;
    }
    let reste = 1.0 - GENOU;
    GENOU + reste * (1.0 - (-(x - GENOU) / reste).exp())
}

/// La courbe sur une couleur : appliquee a la plus forte composante, echelle commune (teinte gardee).
#[allow(dead_code)] // TSK-1417 : servi seulement par les tests (reference CPU) du tonemapping (meme calcul que le shader)
pub fn appliquer_epaule(couleur: Vec3) -> Vec3 {
    let c = couleur.max(Vec3::ZERO);
    let m = c.max_element();
    if m <= GENOU {
        return c;
    }
    c * (courbe_epaule(m) / m)
}

/// Marqueur sur la camera dont l'image passe par l'epaule (avec `Tonemapping::Linear`).
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, ExtractComponent)]
#[extract_app(RenderApp)]
pub struct TonemapEpaule;

/// Ensemble de la passe : la nettete (`resolution`) passe avant, le filtre de couleur (qui ecrete) apres.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct PasseDeLEpaule;

#[derive(Resource)]
struct PipelineDeLEpaule {
    disposition: BindGroupLayoutDescriptor,
    echantillonneur: Sampler,
    sommets: FullscreenShader,
    fragment: Handle<Shader>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct CleDeLEpaule {
    format: TextureFormat,
}

impl SpecializedRenderPipeline for PipelineDeLEpaule {
    type Key = CleDeLEpaule;

    fn specialize(&self, key: Self::Key) -> RenderPipelineDescriptor {
        RenderPipelineDescriptor {
            label: Some("tone mapping a epaule".into()),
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
struct IdDePipelineDeLEpaule(CachedRenderPipelineId);

fn initialiser_le_pipeline(mut commands: Commands, render_device: Res<RenderDevice>, sommets: Res<FullscreenShader>, asset_server: Res<AssetServer>) {
    let disposition = BindGroupLayoutDescriptor::new(
        "tone mapping a epaule : disposition",
        &BindGroupLayoutEntries::sequential(ShaderStages::FRAGMENT, (texture_2d(TextureSampleType::Float { filterable: true }), sampler(SamplerBindingType::Filtering))),
    );
    let echantillonneur = render_device.create_sampler(&SamplerDescriptor { min_filter: FilterMode::Linear, mag_filter: FilterMode::Linear, ..default() });
    commands.insert_resource(PipelineDeLEpaule { disposition, echantillonneur, sommets: sommets.clone(), fragment: asset_server.load("shaders/tonemap_epaule.wesl") });
}

fn preparer_les_pipelines(
    mut commands: Commands,
    pipeline_cache: Res<PipelineCache>,
    mut pipelines: ResMut<SpecializedRenderPipelines<PipelineDeLEpaule>>,
    pipeline: Res<PipelineDeLEpaule>,
    vues: Query<(Entity, &ExtractedView), With<TonemapEpaule>>,
) {
    for (entite, vue) in vues.iter() {
        let id = pipelines.specialize(&pipeline_cache, &pipeline, CleDeLEpaule { format: vue.target_format });
        commands.entity(entite).insert(IdDePipelineDeLEpaule(id));
    }
}

fn passe_de_l_epaule(vue: ViewQuery<(&ViewTarget, &IdDePipelineDeLEpaule), With<TonemapEpaule>>, pipeline_cache: Res<PipelineCache>, pipeline: Res<PipelineDeLEpaule>, mut ctx: RenderContext) {
    let (cible, id) = vue.into_inner();
    let Some(rendu) = pipeline_cache.get_render_pipeline(id.0) else { return };
    let post = cible.post_process_write();
    let descripteur = RenderPassDescriptor {
        label: Some("tone mapping a epaule"),
        color_attachments: &[Some(RenderPassColorAttachment { view: post.destination, depth_slice: None, resolve_target: None, ops: Operations::default() })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    };
    let groupe = ctx.render_device().create_bind_group(
        Some("tone mapping a epaule : groupe"),
        &pipeline_cache.get_bind_group_layout(&pipeline.disposition),
        &BindGroupEntries::sequential((post.source, &pipeline.echantillonneur)),
    );
    let mut passe = ctx.begin_tracked_render_pass(descripteur);
    passe.set_render_pipeline(rendu);
    passe.set_bind_group(0, &groupe, &[]);
    passe.draw(0..3, 0..1);
}

pub struct TonemapEpaulePlugin;

impl Plugin for TonemapEpaulePlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(ExtractComponentPlugin::<TonemapEpaule>::default());
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
        render_app
            .init_gpu_resource::<SpecializedRenderPipelines<PipelineDeLEpaule>>()
            .add_systems(RenderStartup, initialiser_le_pipeline)
            .add_systems(Render, preparer_les_pipelines.in_set(RenderSystems::Prepare))
            .add_systems(
                Core3d,
                passe_de_l_epaule.in_set(Core3dSystems::PostProcess).in_set(PasseDeLEpaule).after(bevy::post_process::bloom::bloom).before(tonemapping),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn courbe_nulle_en_zero_et_identite_dans_le_bas() {
        assert_eq!(courbe_epaule(0.0), 0.0);
        for i in 0..=75 {
            let x = i as f32 / 100.0;
            assert_eq!(courbe_epaule(x), x, "pied lineaire en {x}");
        }
        // Juste au-dessus du genou, l'ecart a l'identite reste minime (pente 1 au genou).
        assert!((courbe_epaule(0.8) - 0.8).abs() < 0.006, "{}", courbe_epaule(0.8));
    }

    #[test]
    fn courbe_monotone_continue_et_tend_vers_un() {
        let mut avant = courbe_epaule(0.0);
        for i in 1..=20_000 {
            let x = i as f32 / 1000.0;
            let y = courbe_epaule(x);
            assert!(y >= avant, "non monotone en {x} : {avant} -> {y}");
            assert!(y < 1.0 + 1e-6, "depasse 1 en {x} : {y}");
            avant = y;
        }
        // Strictement croissante sur l'epaule (avant saturation du f32).
        assert!(courbe_epaule(1.0) < courbe_epaule(1.5) && courbe_epaule(1.5) < courbe_epaule(2.0));
        assert!(courbe_epaule(4.0) > 0.99 && courbe_epaule(1000.0) <= 1.0, "{}", courbe_epaule(4.0));
        // Continuite et pente 1 au genou.
        let h = 1e-3;
        assert!((courbe_epaule(GENOU + h) - courbe_epaule(GENOU)) / h > 0.99);
        // Une valeur HDR a 1.0 n'est plus ecretee : elle reste sous 1, au-dessus du genou.
        assert!(courbe_epaule(1.0) > GENOU && courbe_epaule(1.0) < 1.0);
    }

    #[test]
    fn couleur_teinte_gardee_et_bas_intact() {
        let sombre = Vec3::new(0.2, 0.5, 0.7);
        assert_eq!(appliquer_epaule(sombre), sombre, "sous le genou, la couleur ne bouge pas");
        let vive = Vec3::new(3.0, 1.5, 0.3);
        let t = appliquer_epaule(vive);
        assert!(t.max_element() < 1.0, "{t}");
        // Rapports entre canaux conserves (teinte).
        assert!((t.x / t.y - 2.0).abs() < 1e-4 && (t.x / t.z - 10.0).abs() < 1e-3, "{t}");
        assert_eq!(appliquer_epaule(Vec3::new(-1.0, 0.0, 0.0)), Vec3::ZERO);
    }

    /// Le shader et la fonction Rust doivent porter le meme genou.
    #[test]
    fn le_shader_porte_le_meme_genou() {
        let source = include_str!("../assets/shaders/tonemap_epaule.wesl");
        let attendu = format!("const GENOU: f32 = {GENOU};");
        assert!(source.contains(&attendu), "le shader doit contenir `{attendu}`");
        assert!(source.contains("1.0 - exp(-(x - GENOU) / reste)"), "formule du shader modifiee sans la fonction Rust");
    }
}
