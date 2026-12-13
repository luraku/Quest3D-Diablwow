//! TSK-1160 : socle graphique. Une seule source de verite sur ce que la carte accepte, pour griser
//! les options, choisir les prereglages et ramener au sur une valeur refusee.
//! Conception : `quest-manager/docs/conception/socle-graphique.md`.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fabricant {
    Nvidia,
    Amd,
    Intel,
    Apple,
    Qualcomm,
    Arm,
    Autre,
}

impl Fabricant {
    /// Identifiant PCI du fabricant (`AdapterInfo::vendor`).
    pub fn depuis_pci(vendor: u32) -> Self {
        match vendor {
            0x10DE => Self::Nvidia,
            0x1002 | 0x1022 => Self::Amd,
            0x8086 => Self::Intel,
            0x106B => Self::Apple,
            0x5143 => Self::Qualcomm,
            0x13B5 => Self::Arm,
            _ => Self::Autre,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Gamme {
    Mobile,
    Integree,
    Dediee,
    DedieeRt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Capacite {
    RayQuery,
    MeshShader,
    /// Geometrie virtuelle de Bevy (meshlets) : atomiques 64 bits sur texture, entiers 64 bits,
    /// sous-groupes, controle du clip de profondeur, constantes immediates.
    Meshlets,
    Dlss,
    TexturesBc,
    TexturesAstc,
    Msaa8,
    Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Backend {
    Vulkan,
    Metal,
    Dx12,
    Gl,
    Autre,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypeDeCarte {
    Integree,
    Dediee,
    Autre,
}

/// Ce que le client lit de wgpu, sans dependre de wgpu.
#[derive(Clone, Debug)]
pub struct Entree {
    pub nom: String,
    pub vendor: u32,
    pub type_de_carte: TypeDeCarte,
    pub backend: Backend,
    /// `std::env::consts::OS`.
    pub os: &'static str,
    pub capacites_brutes: BTreeSet<Capacite>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Socle {
    pub nom: String,
    pub fabricant: Fabricant,
    pub backend: Backend,
    pub gamme: Gamme,
    pub capacites: BTreeSet<Capacite>,
    /// Le binaire contient Solari (fonctionnalite cargo `rt`).
    pub binaire_rt: bool,
    /// Le binaire contient DLSS (fonctionnalite cargo `dlss`).
    pub binaire_dlss: bool,
}

/// Fonctionnalites de Quest3D qui dependent de la carte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fonctionnalite {
    Solari,
    Dlss,
    MeshShaders,
    Meshlets,
    Msaa8,
}

impl Socle {
    pub fn depuis(e: Entree, binaire_rt: bool, binaire_dlss: bool) -> Self {
        let fabricant = Fabricant::depuis_pci(e.vendor);
        let mut capacites = e.capacites_brutes;
        // DLSS : NVIDIA RTX (les cartes sans ray queries n'ont pas de coeurs tenseurs), sur Vulkan (dlss_wgpu).
        if fabricant == Fabricant::Nvidia && e.backend == Backend::Vulkan && capacites.contains(&Capacite::RayQuery) {
            capacites.insert(Capacite::Dlss);
        }
        let gamme = if matches!(e.os, "android" | "ios") {
            Gamme::Mobile
        } else if fabricant == Fabricant::Apple || e.type_de_carte != TypeDeCarte::Dediee {
            Gamme::Integree
        } else if capacites.contains(&Capacite::RayQuery) {
            Gamme::DedieeRt
        } else {
            Gamme::Dediee
        };
        Socle { nom: e.nom, fabricant, backend: e.backend, gamme, capacites, binaire_rt, binaire_dlss }
    }

    pub fn a(&self, c: Capacite) -> bool {
        self.capacites.contains(&c)
    }

    /// `Ok` si la fonctionnalite peut tourner, sinon la raison affichee a cote de l'option grisee.
    pub fn exigences(&self, f: Fonctionnalite) -> Result<(), &'static str> {
        match f {
            Fonctionnalite::Solari if !self.binaire_rt => Err("version sans lancer de rayons (build pc-rt)"),
            Fonctionnalite::Solari if !self.a(Capacite::RayQuery) => Err("demande une carte RTX ou RDNA2+"),
            Fonctionnalite::Dlss if !self.binaire_dlss => Err("version sans DLSS (build pc-rt-dlss)"),
            Fonctionnalite::Dlss if !self.a(Capacite::Dlss) => Err("demande une carte NVIDIA RTX sous Vulkan"),
            Fonctionnalite::MeshShaders if !self.a(Capacite::MeshShader) => Err("carte sans mesh shaders"),
            // TSK-1169 C01 : naga ne traduit les mesh shaders WGSL que vers SPIR-V (wgpu 30).
            Fonctionnalite::MeshShaders if self.backend != Backend::Vulkan => Err("mesh shaders WGSL : Vulkan seulement"),
            // Bevy 0.20 : MeshletPlugin marche sous Vulkan et Metal, pas DX12.
            Fonctionnalite::Meshlets if !self.a(Capacite::Meshlets) => Err("carte sans atomiques 64 bits (meshlets)"),
            Fonctionnalite::Meshlets if !matches!(self.backend, Backend::Vulkan | Backend::Metal) => Err("meshlets : Vulkan ou Metal seulement"),
            Fonctionnalite::Msaa8 if !self.a(Capacite::Msaa8) => Err("carte limitee a MSAA x4"),
            _ => Ok(()),
        }
    }

    /// Ligne courte pour le journal et le lanceur : « NVIDIA GeForce RTX 5060 Ti (Vulkan) ».
    pub fn resume(&self) -> String {
        format!("{} ({:?})", self.nom, self.backend)
    }
}

/// `<config>/quest3d/socle.json` : ecrit par le client a chaque demarrage, relu par le lanceur.
pub fn chemin_du_fichier() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("quest3d").join("socle.json"))
}

pub fn ecrire(socle: &Socle) -> std::io::Result<()> {
    let Some(chemin) = chemin_du_fichier() else { return Ok(()) };
    if let Some(d) = chemin.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(chemin, serde_json::to_string_pretty(socle).map_err(std::io::Error::other)?)
}

pub fn lire() -> Option<Socle> {
    serde_json::from_str(&std::fs::read_to_string(chemin_du_fichier()?).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entree(vendor: u32, t: TypeDeCarte, b: Backend, os: &'static str, caps: &[Capacite]) -> Entree {
        Entree { nom: "carte".into(), vendor, type_de_carte: t, backend: b, os, capacites_brutes: caps.iter().copied().collect() }
    }

    #[test]
    fn une_rtx_sous_vulkan_a_tout() {
        let s = Socle::depuis(entree(0x10DE, TypeDeCarte::Dediee, Backend::Vulkan, "windows", &[Capacite::RayQuery, Capacite::Msaa8]), true, true);
        assert_eq!((s.fabricant, s.gamme), (Fabricant::Nvidia, Gamme::DedieeRt));
        assert!(s.a(Capacite::Dlss));
        assert_eq!(s.exigences(Fonctionnalite::Solari), Ok(()));
        assert_eq!(s.exigences(Fonctionnalite::Dlss), Ok(()));
        assert_eq!(s.exigences(Fonctionnalite::Msaa8), Ok(()));
    }

    #[test]
    fn une_rtx_sous_dx12_n_a_pas_dlss() {
        let s = Socle::depuis(entree(0x10DE, TypeDeCarte::Dediee, Backend::Dx12, "windows", &[Capacite::RayQuery]), true, true);
        assert!(!s.a(Capacite::Dlss));
        assert!(s.exigences(Fonctionnalite::Dlss).is_err());
        assert_eq!(s.exigences(Fonctionnalite::Solari), Ok(()));
    }

    #[test]
    fn un_binaire_standard_grise_solari_meme_sur_rtx() {
        let s = Socle::depuis(entree(0x10DE, TypeDeCarte::Dediee, Backend::Vulkan, "linux", &[Capacite::RayQuery]), false, false);
        assert_eq!(s.exigences(Fonctionnalite::Solari), Err("version sans lancer de rayons (build pc-rt)"));
        assert!(s.exigences(Fonctionnalite::Dlss).is_err());
    }

    #[test]
    fn amd_rdna2_fait_solari_pas_dlss() {
        let s = Socle::depuis(entree(0x1002, TypeDeCarte::Dediee, Backend::Vulkan, "linux", &[Capacite::RayQuery]), true, true);
        assert_eq!(s.gamme, Gamme::DedieeRt);
        assert_eq!(s.exigences(Fonctionnalite::Solari), Ok(()));
        assert!(s.exigences(Fonctionnalite::Dlss).is_err());
    }

    #[test]
    fn le_mac_et_le_telephone() {
        let mac = Socle::depuis(entree(0x106B, TypeDeCarte::Integree, Backend::Metal, "macos", &[Capacite::TexturesBc]), false, false);
        assert_eq!(mac.gamme, Gamme::Integree);
        assert!(mac.exigences(Fonctionnalite::Msaa8).is_err());
        let tel = Socle::depuis(entree(0x5143, TypeDeCarte::Integree, Backend::Vulkan, "android", &[Capacite::TexturesAstc]), false, false);
        assert_eq!((tel.fabricant, tel.gamme), (Fabricant::Qualcomm, Gamme::Mobile));
    }

    #[test]
    fn une_dediee_sans_rt_reste_dediee() {
        let s = Socle::depuis(entree(0x10DE, TypeDeCarte::Dediee, Backend::Vulkan, "windows", &[]), true, true);
        assert_eq!(s.gamme, Gamme::Dediee);
        assert!(!s.a(Capacite::Dlss));
    }

    /// TSK-1169 C01 : mesh shaders WGSL sous Vulkan seulement ; meshlets sous Vulkan ou Metal.
    #[test]
    fn mesh_shaders_et_meshlets_selon_le_backend() {
        let caps = [Capacite::RayQuery, Capacite::MeshShader, Capacite::Meshlets];
        let vk = Socle::depuis(entree(0x10DE, TypeDeCarte::Dediee, Backend::Vulkan, "windows", &caps), true, true);
        assert_eq!(vk.exigences(Fonctionnalite::MeshShaders), Ok(()));
        assert_eq!(vk.exigences(Fonctionnalite::Meshlets), Ok(()));
        let dx = Socle::depuis(entree(0x10DE, TypeDeCarte::Dediee, Backend::Dx12, "windows", &caps), true, true);
        assert!(dx.exigences(Fonctionnalite::MeshShaders).is_err());
        assert!(dx.exigences(Fonctionnalite::Meshlets).is_err());
        let mac = Socle::depuis(entree(0x106B, TypeDeCarte::Integree, Backend::Metal, "macos", &[Capacite::Meshlets]), false, false);
        assert_eq!(mac.exigences(Fonctionnalite::Meshlets), Ok(()));
        let sans = Socle::depuis(entree(0x10DE, TypeDeCarte::Dediee, Backend::Vulkan, "linux", &[]), false, false);
        assert!(sans.exigences(Fonctionnalite::Meshlets).is_err());
    }

    #[test]
    fn aller_retour_json() {
        let s = Socle::depuis(entree(0x10DE, TypeDeCarte::Dediee, Backend::Vulkan, "windows", &[Capacite::RayQuery]), true, false);
        let t: Socle = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(s, t);
    }
}
