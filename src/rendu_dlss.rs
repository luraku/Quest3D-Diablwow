//! TSK-1168 : DLSS (Bevy 0.20), option `quest3dDlss`. Compile seulement avec la fonctionnalite cargo
//! `dlss` (variante pc-rt-dlss : SDK DLSS et SDK Vulkan sur la machine de build, variables `DLSS_SDK`
//! et `VULKAN_SDK`) ; ne tourne que sous Vulkan sur une NVIDIA RTX (`DlssSuperResolutionSupported`).
//! Avec la lumiere RT active et la carte d'accord, c'est la reconstruction de rayons (DLSS-RR) qui
//! debruite Solari ; sinon la super-resolution.

use bevy::anti_alias::dlss::{
    Dlss, DlssPerfQualityMode, DlssProjectId, DlssRayReconstructionFeature, DlssRayReconstructionSupported,
    DlssSuperResolutionFeature, DlssSuperResolutionSupported,
};
use bevy::prelude::*;

use crate::settings::{DlssVoulu, LumiereRt};
use crate::socle::{dlss_actif, solari_actif, SocleGraphique};

/// Identifiant de projet NGX de Quest3D (propre a Quest3D, a garder fixe).
pub const PROJET_DLSS: DlssProjectId = DlssProjectId(bevy::asset::uuid::uuid!("7c1d1f2e-5b8a-4e63-9a0f-3d2c6b1e8f47"));

pub struct RenduDlssPlugin;

impl Plugin for RenduDlssPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, appliquer_dlss_system);
    }
}

/// Mode de qualite d'apres la valeur du CVar (0 = coupe).
pub fn mode_de_qualite(v: u8) -> Option<DlssPerfQualityMode> {
    match v {
        1 => Some(DlssPerfQualityMode::Auto),
        2 => Some(DlssPerfQualityMode::Dlaa),
        3 => Some(DlssPerfQualityMode::Quality),
        4 => Some(DlssPerfQualityMode::Balanced),
        5 => Some(DlssPerfQualityMode::Performance),
        _ => None,
    }
}

fn appliquer_dlss_system(
    voulu: Res<DlssVoulu>,
    lumiere: Option<Res<LumiereRt>>,
    socle: Option<Res<SocleGraphique>>,
    sr: Option<Res<DlssSuperResolutionSupported>>,
    rr: Option<Res<DlssRayReconstructionSupported>>,
    mut commands: Commands,
    camera: Query<Entity, With<crate::split_screen::PrimaryCamera>>,
    mut applique: Local<Option<(u8, bool, Option<Entity>)>>,
) {
    let cam = camera.single().ok();
    let rt = lumiere.is_some_and(|l| solari_actif(&l, socle.as_deref()));
    let mode = if sr.is_some() && dlss_actif(&voulu, socle.as_deref()) { voulu.0 } else { 0 };
    if *applique == Some((mode, rt, cam)) {
        return;
    }
    if voulu.0 > 0 && mode == 0 {
        let raison = match (sr.is_some(), socle.as_deref()) {
            (false, _) => "le pilote NVIDIA n'a pas accepte DLSS (Vulkan requis : WGPU_BACKEND=vulkan)",
            (true, Some(s)) => s.0.exigences(quest3d_socle::Fonctionnalite::Dlss).err().unwrap_or("?"),
            (true, None) => "carte pas encore detectee",
        };
        warn!("[dlss] refuse : {raison}");
    }
    if let Some(e) = cam {
        let mut c = commands.entity(e);
        c.remove::<Dlss<DlssSuperResolutionFeature>>().remove::<Dlss<DlssRayReconstructionFeature>>();
        c.remove::<crate::rendu_rt::DlssPose>();
        if mode == 0 {
            // Composants requis par Dlss, laisses par le retrait : sans eux la camera ne tremble plus.
            c.remove::<bevy::render::camera::TemporalJitter>().remove::<bevy::render::camera::MipBias>();
        }
        if let Some(q) = mode_de_qualite(mode) {
            c.insert(crate::rendu_rt::DlssPose);
            if rt && rr.is_some() {
                c.insert(Dlss::<DlssRayReconstructionFeature> { perf_quality_mode: q, ..default() });
            } else {
                c.insert(Dlss::<DlssSuperResolutionFeature> { perf_quality_mode: q, ..default() });
            }
        }
    }
    info!("[dlss] {}", match mode_de_qualite(mode) {
        None => "coupe".to_string(),
        Some(q) if rt && rr.is_some() => format!("reconstruction de rayons, {q:?}"),
        Some(q) => format!("super-resolution, {q:?}"),
    });
    *applique = Some((mode, rt, cam));
}
