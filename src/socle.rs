//! TSK-1160 : lit la carte au demarrage (wgpu) et publie le `Socle` : ressource, journal et
//! `socle.json` pour le lanceur. Les regles vivent dans le crate `quest3d-socle`.

use bevy::prelude::*;
use bevy::render::render_resource::{TextureFormat, WgpuFeatures};
use bevy::render::renderer::RenderAdapter;
use quest3d_socle::{Backend, Capacite, Entree, Socle, TypeDeCarte};

#[derive(Resource, Clone, Debug)]
pub struct SocleGraphique(pub Socle);

/// Formats que la camera principale peut porter en MSAA (couleur LDR/HDR, profondeur) : x8 n'est
/// accepte que si tous l'acceptent (TSK-1025 : x8 sur `Rgba8UnormSrgb` etait une erreur wgpu fatale).
const FORMATS_MSAA: [TextureFormat; 4] =
    [TextureFormat::Rgba8UnormSrgb, TextureFormat::Bgra8UnormSrgb, TextureFormat::Rgba16Float, TextureFormat::Depth32Float];

pub fn detecter_le_socle_system(mut commands: Commands, adaptateur: Option<Res<RenderAdapter>>, appareil: Option<Res<bevy::render::renderer::RenderDevice>>) {
    let Some(a) = adaptateur else { return };
    // TSK-1060 : ce qui permet au rendu de regrouper les dessins (Hurlevent : 1,6 instance par lot,
    // processeur sature) : materiaux bindless et dessin indirect multiple.
    if let Some(d) = appareil.as_deref() {
        info!(
            "[socle] rendu : StandardMaterial bindless={}, multi_draw_indirect_count={}, max textures par etage={}",
            bevy::render::material_bind_groups::material_uses_bindless_resources::<StandardMaterial>(d),
            d.features().contains(WgpuFeatures::MULTI_DRAW_INDIRECT_COUNT),
            d.limits().max_sampled_textures_per_shader_stage
        );
    }
    let info = a.get_info();
    let f = a.features();
    let mut caps = std::collections::BTreeSet::new();
    for (feature, cap) in [
        (WgpuFeatures::EXPERIMENTAL_RAY_QUERY, Capacite::RayQuery),
        (WgpuFeatures::EXPERIMENTAL_MESH_SHADER, Capacite::MeshShader),
        (WgpuFeatures::TEXTURE_COMPRESSION_BC, Capacite::TexturesBc),
        (WgpuFeatures::TEXTURE_COMPRESSION_ASTC, Capacite::TexturesAstc),
        (WgpuFeatures::TIMESTAMP_QUERY, Capacite::Timestamp),
    ] {
        if f.contains(feature) {
            caps.insert(cap);
        }
    }
    let meshlets = WgpuFeatures::TEXTURE_INT64_ATOMIC
        | WgpuFeatures::TEXTURE_ATOMIC
        | WgpuFeatures::SHADER_INT64
        | WgpuFeatures::SUBGROUP
        | WgpuFeatures::DEPTH_CLIP_CONTROL
        | WgpuFeatures::IMMEDIATES;
    if f.contains(meshlets) {
        caps.insert(Capacite::Meshlets);
    }
    if FORMATS_MSAA.iter().all(|&fmt| a.get_texture_format_features(fmt).flags.sample_count_supported(8)) {
        caps.insert(Capacite::Msaa8);
    }
    use wgpu_types::{Backend as B, DeviceType as D};
    let entree = Entree {
        nom: info.name.clone(),
        vendor: info.vendor,
        type_de_carte: match info.device_type {
            D::DiscreteGpu => TypeDeCarte::Dediee,
            D::IntegratedGpu => TypeDeCarte::Integree,
            _ => TypeDeCarte::Autre,
        },
        backend: match info.backend {
            B::Vulkan => Backend::Vulkan,
            B::Metal => Backend::Metal,
            B::Dx12 => Backend::Dx12,
            B::Gl => Backend::Gl,
            _ => Backend::Autre,
        },
        os: quest3d_plateforme::env::consts::OS,
        capacites_brutes: caps,
    };
    let socle = Socle::depuis(entree, cfg!(feature = "rt"), cfg!(feature = "dlss"));
    info!("[socle] {} : {:?}, {:?}, capacites {:?}, binaire rt={} dlss={}", socle.resume(), socle.fabricant, socle.gamme, socle.capacites, socle.binaire_rt, socle.binaire_dlss);
    if let Err(e) = quest3d_socle::ecrire(&socle) {
        warn!("[socle] socle.json non ecrit : {e}");
    }
    commands.insert_resource(SocleGraphique(socle));
}

/// TSK-1167 : Solari reellement actif (option voulue et socle d'accord ; jamais dans un binaire sans `rt`).
pub fn solari_actif(voulu: &crate::settings::LumiereRt, socle: Option<&SocleGraphique>) -> bool {
    voulu.0 && socle.is_some_and(|s| s.0.exigences(quest3d_socle::Fonctionnalite::Solari).is_ok())
}

/// TSK-1168 : DLSS voulu et permis par le socle (binaire `dlss`, NVIDIA RTX sous Vulkan). Le client
/// verifie en plus que le pilote l'a accepte (`DlssSuperResolutionSupported`).
pub fn dlss_actif(voulu: &crate::settings::DlssVoulu, socle: Option<&SocleGraphique>) -> bool {
    voulu.0 > 0 && socle.is_some_and(|s| s.0.exigences(quest3d_socle::Fonctionnalite::Dlss).is_ok())
}

/// TSK-1160 C02 : CVars propres a une carte et fonctionnalite du socle qui les permet.
pub const OPTIONS_DU_SOCLE: &[(&str, quest3d_socle::Fonctionnalite)] =
    &[("quest3dSolari", quest3d_socle::Fonctionnalite::Solari), ("quest3dDlss", quest3d_socle::Fonctionnalite::Dlss)];

/// TSK-1160 C02 : les options que la carte ou le binaire refusent, avec la raison affichee a cote du
/// controle grise. Sans socle (carte pas encore lue, tests sans GPU), rien n'est grise.
pub fn options_indisponibles(socle: Option<&SocleGraphique>) -> std::collections::BTreeMap<&'static str, &'static str> {
    let Some(s) = socle else { return Default::default() };
    OPTIONS_DU_SOCLE.iter().filter_map(|(nom, f)| s.0.exigences(*f).err().map(|raison| (*nom, raison))).collect()
}

/// TSK-1160 C03 : le preregleur moderne selon la gamme : sur une NVIDIA RTX sous Vulkan avec le binaire
/// `dlss`, il ajoute le DLSS automatique. La lumiere RT (Solari) n'y est pas ajoutee : le personnage noir
/// sous Solari est corrige (TSK-1314), mais elle coute trop pour un defaut (4 images/s a Hurlevent sur la
/// RTX 5060 Ti, 2026-11-23, 3096x1296). Elle reste une case a cocher.
pub const SOLARI_DANS_LE_MODERNE: bool = false;

pub fn prereglage_moderne(socle: Option<&SocleGraphique>) -> Vec<(&'static str, &'static str)> {
    let mut v = crate::prereglage_classique::PREREGLAGE_MODERNE.to_vec();
    if let Some(s) = socle.filter(|s| s.0.gamme == quest3d_socle::Gamme::DedieeRt) {
        if SOLARI_DANS_LE_MODERNE && s.0.exigences(quest3d_socle::Fonctionnalite::Solari).is_ok() {
            v.push(("quest3dSolari", "1"));
        }
        if s.0.exigences(quest3d_socle::Fonctionnalite::Dlss).is_ok() {
            v.push(("quest3dDlss", "1"));
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{DlssVoulu, LumiereRt};
    use quest3d_socle::{Backend, Capacite, Entree, Socle, TypeDeCarte};

    fn rtx(backend: Backend, rt: bool, dlss: bool) -> SocleGraphique {
        let e = Entree { nom: "RTX".into(), vendor: 0x10DE, type_de_carte: TypeDeCarte::Dediee, backend, os: "windows", capacites_brutes: [Capacite::RayQuery].into() };
        SocleGraphique(Socle::depuis(e, rt, dlss))
    }

    /// TSK-1168 : DLSS demande l'option, un binaire `dlss` et une RTX sous Vulkan.
    #[test]
    fn dlss_exige_l_option_le_binaire_et_vulkan() {
        assert!(dlss_actif(&DlssVoulu(3), Some(&rtx(Backend::Vulkan, true, true))));
        assert!(!dlss_actif(&DlssVoulu(0), Some(&rtx(Backend::Vulkan, true, true))));
        assert!(!dlss_actif(&DlssVoulu(3), Some(&rtx(Backend::Dx12, true, true))), "DX12 : pas de DLSS");
        assert!(!dlss_actif(&DlssVoulu(3), Some(&rtx(Backend::Vulkan, true, false))), "binaire sans dlss");
        assert!(!dlss_actif(&DlssVoulu(3), None));
        assert!(solari_actif(&LumiereRt(true), Some(&rtx(Backend::Dx12, true, false))), "Solari marche sous DX12");
    }

    /// TSK-1160 C02 : binaire standard sur la RTX : Solari et DLSS grises, avec la raison du binaire ;
    /// variante complete sous Vulkan : rien de grise ; sous DX12 : seul DLSS. Sans socle : rien.
    #[test]
    fn les_options_grisees_suivent_le_socle() {
        let standard = options_indisponibles(Some(&rtx(Backend::Vulkan, false, false)));
        assert_eq!(standard.get("quest3dSolari"), Some(&"version sans lancer de rayons (build pc-rt)"));
        assert_eq!(standard.get("quest3dDlss"), Some(&"version sans DLSS (build pc-rt-dlss)"));
        assert!(options_indisponibles(Some(&rtx(Backend::Vulkan, true, true))).is_empty());
        let dx12 = options_indisponibles(Some(&rtx(Backend::Dx12, true, true)));
        assert_eq!(dx12.keys().copied().collect::<Vec<_>>(), vec!["quest3dDlss"]);
        assert!(options_indisponibles(None).is_empty());
        let registre = crate::options_quest3d::registre();
        for (nom, _) in OPTIONS_DU_SOCLE {
            assert!(registre.get(nom).is_some(), "{nom} absent du registre");
        }
    }

    /// TSK-1160 C03 : le moderne n'ajoute DLSS que la ou le socle le permet ; jamais Solari tant que
    /// `SOLARI_DANS_LE_MODERNE` est faux (personnage noir, TSK-1167).
    #[test]
    fn le_moderne_suit_la_gamme() {
        let base = crate::prereglage_classique::PREREGLAGE_MODERNE.len();
        let complet = prereglage_moderne(Some(&rtx(Backend::Vulkan, true, true)));
        assert!(complet.contains(&("quest3dDlss", "1")));
        assert_eq!(complet.contains(&("quest3dSolari", "1")), SOLARI_DANS_LE_MODERNE);
        assert_eq!(prereglage_moderne(Some(&rtx(Backend::Vulkan, false, false))).len(), base, "binaire standard");
        let dx12 = prereglage_moderne(Some(&rtx(Backend::Dx12, true, true)));
        assert!(!dx12.iter().any(|(n, _)| *n == "quest3dDlss"), "DX12 : pas de DLSS");
        assert_eq!(dx12.len(), base + usize::from(SOLARI_DANS_LE_MODERNE));
        let e = Entree { nom: "GTX".into(), vendor: 0x10DE, type_de_carte: TypeDeCarte::Dediee, backend: Backend::Vulkan, os: "windows", capacites_brutes: Default::default() };
        assert_eq!(prereglage_moderne(Some(&SocleGraphique(Socle::depuis(e, true, true)))).len(), base, "dediee sans RT");
        assert_eq!(prereglage_moderne(None).len(), base);
    }
}
