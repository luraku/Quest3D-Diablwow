//! Fondu trame des occultants (etude § 4.3, technique T3, etape E3) : le temps du fondu, le maillage
//! porte une copie de son materiau, `MateriauFondu` (`StandardMaterial` etendu) ou
//! `MateriauFonduFeuillage` (meme chose avec le vent du feuillage), dont les shaders rejettent
//! `niveau` pixels sur 16 (motif de Bayer 4 x 4). Le niveau voyage dans le `MeshTag` du maillage :
//! une copie par materiau de base suffit, quel que soit le nombre d'occultants.
//!
//! La trame est appliquee dans la passe principale ET dans la prepasse (le materiau est force en
//! `AlphaMode::Mask`, ce qui donne a la prepasse son fragment) : un pixel rejete n'ecrit pas sa
//! profondeur, on voit donc ce qui est derriere (l'essai T2 laissait des trous couleur du ciel).
//! Les ombres ne sont pas tramees (vues orthographiques de la lumiere directionnelle) : un arbre
//! estompe garde son ombre.
//!
//! T5 : [`MateriauSilhouette`], une copie du maillage du joueur dessinee seulement la ou il est cache.

use bevy::render::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{ExtendedMaterial, Material, MaterialExtension, MaterialPipeline, MaterialPipelineKey};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, CompareFunction, RenderPipelineDescriptor, SpecializedMeshPipelineError};
use bevy::shader::ShaderRef;

/// Opacite la plus basse d'un occultant : on garde sa presence a l'ecran.
pub const OPACITE_MIN: f32 = 0.25;
/// Duree d'un fondu complet, de 1 a [`OPACITE_MIN`] ou retour (s).
pub const DUREE_FONDU_S: f32 = 0.25;
/// Niveaux de trame (motif 4 x 4).
pub const NIVEAUX: u8 = 16;

/// Shaders du fondu (communs aux deux materiaux : meme liaison que `StandardMaterial`).
pub const SHADER_FONDU: &str = "shaders/vue_dessus_fondu.wesl";
pub const SHADER_FONDU_PREPASSE: &str = "shaders/vue_dessus_fondu_prepass.wesl";
/// Vent du feuillage (TSK-112), repris tel quel pour les sommets du feuillage estompe.
pub const SHADER_VENT: &str = "shaders/foliage_wind.wesl";
pub const SHADER_VENT_PREPASSE: &str = "shaders/foliage_wind_prepass.wesl";
pub const SHADER_SILHOUETTE: &str = "shaders/vue_dessus_silhouette.wesl";

/// Extension « fondu trame » d'un materiau standard (M2, WMO). Aucune donnee : le niveau est dans le `MeshTag`.
#[derive(Asset, TypePath, AsBindGroup, Clone, Default)]
pub struct FonduTrame {}

impl MaterialExtension for FonduTrame {
    fn fragment_shader() -> ShaderRef {
        SHADER_FONDU.into()
    }
    fn prepass_fragment_shader() -> ShaderRef {
        SHADER_FONDU_PREPASSE.into()
    }
}

/// Meme fondu pour le feuillage : une extension ne s'empile pas sur `FoliageWindExtension` du binaire, celle-ci
/// reprend donc ses shaders de sommet (le vent continue pendant le fondu).
#[derive(Asset, TypePath, AsBindGroup, Clone, Default)]
pub struct FonduTrameFeuillage {}

impl MaterialExtension for FonduTrameFeuillage {
    fn vertex_shader() -> ShaderRef {
        SHADER_VENT.into()
    }
    fn prepass_vertex_shader() -> ShaderRef {
        SHADER_VENT_PREPASSE.into()
    }
    fn fragment_shader() -> ShaderRef {
        SHADER_FONDU.into()
    }
    fn prepass_fragment_shader() -> ShaderRef {
        SHADER_FONDU_PREPASSE.into()
    }
}

pub type MateriauFondu = ExtendedMaterial<StandardMaterial, FonduTrame>;
pub type MateriauFonduFeuillage = ExtendedMaterial<StandardMaterial, FonduTrameFeuillage>;

/// Base d'une copie tramee : `Opaque` passe en `Mask(0)` (rien n'est rejete par l'alpha, mais la prepasse
/// recoit un fragment et le maillage peut rejeter des pixels), `Mask` est garde ; les materiaux melanges
/// (`Blend`, `Add`...) ne sont pas estompes (`None`).
pub fn base_tramee(base: &StandardMaterial) -> Option<StandardMaterial> {
    let alpha_mode = match base.alpha_mode {
        AlphaMode::Opaque => AlphaMode::Mask(0.0),
        AlphaMode::Mask(c) => AlphaMode::Mask(c),
        _ => return None,
    };
    Some(StandardMaterial { alpha_mode, ..base.clone() })
}

/// Opacite apres `dt` secondes vers 1 (non marque) ou [`OPACITE_MIN`] (marque), a vitesse constante.
pub fn approcher(opacite: f32, marque: bool, dt: f32) -> f32 {
    let pas = (1.0 - OPACITE_MIN) * dt / DUREE_FONDU_S;
    if marque {
        (opacite - pas).max(OPACITE_MIN)
    } else {
        (opacite + pas).min(1.0)
    }
}

/// Niveau de trame (pixels rejetes sur 16) d'une opacite : la valeur du `MeshTag`.
pub fn niveau(opacite: f32) -> u8 {
    ((1.0 - opacite.clamp(0.0, 1.0)) * NIVEAUX as f32).round() as u8
}

/// Seuils du motif de Bayer 4 x 4 (0..15), meme table que le shader `vue_dessus_fondu*.wesl`.
pub const BAYER: [[u32; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// Miroir du shader : le pixel `(x, y)` est-il rejete au niveau `n` ?
pub fn rejete(x: u32, y: u32, n: u32) -> bool {
    BAYER[(y % 4) as usize][(x % 4) as usize] < n
}

/// T5 : silhouette du joueur, couleur unie semi-transparente, dessinee apres l'opaque (`Blend`) et seulement
/// la ou le joueur est cache (test de profondeur inverse, sans ecriture). Le shader avance le fragment de
/// [`AVANCE_SILHOUETTE`] vers la camera : le corps ne se cache pas lui-meme (bras devant le torse).
#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct MateriauSilhouette {
    #[uniform(0)]
    pub couleur: LinearRgba,
}

/// Avance de la silhouette vers la camera (yd), voir [`MateriauSilhouette`].
pub const AVANCE_SILHOUETTE: f32 = 1.0;
/// Couleur de la silhouette : bleu clair, a moitie transparent.
pub const COULEUR_SILHOUETTE: LinearRgba = LinearRgba { red: 0.35, green: 0.7, blue: 1.0, alpha: 0.45 };

impl Material for MateriauSilhouette {
    fn fragment_shader() -> ShaderRef {
        SHADER_SILHOUETTE.into()
    }
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
    }
    fn enable_prepass() -> bool {
        false
    }
    fn enable_shadows() -> bool {
        false
    }
    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // Profondeur inversee de Bevy (1 pres, 0 loin) : `Less` = le fragment est derriere ce qui est deja dessine.
        if let Some(p) = descriptor.depth_stencil.as_mut() {
            p.depth_compare = Some(CompareFunction::Less);
            p.depth_write_enabled = Some(false);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_fondu_descend_au_plancher_et_remonte() {
        let mut o = 1.0;
        o = approcher(o, true, DUREE_FONDU_S / 2.0);
        assert!((o - (1.0 + OPACITE_MIN) / 2.0).abs() < 1e-5, "{o}");
        o = approcher(o, true, 1.0);
        assert_eq!(o, OPACITE_MIN, "jamais invisible");
        assert_eq!(niveau(o), 12, "12 pixels sur 16 rejetes");
        o = approcher(o, false, DUREE_FONDU_S);
        assert_eq!(o, 1.0);
        assert_eq!(niveau(o), 0);
        assert_eq!(niveau(0.97), 0, "presque opaque : rien a rejeter");
    }

    #[test]
    fn le_niveau_rejette_la_bonne_part_des_pixels() {
        let mut vus = [false; 16];
        for y in 0..4 {
            for x in 0..4 {
                vus[BAYER[y][x] as usize] = true;
            }
        }
        assert!(vus.iter().all(|v| *v), "Bayer : chaque seuil une fois");
        for n in 0..=16 {
            let rejetes = (0..4).flat_map(|y| (0..4).map(move |x| (x, y))).filter(|&(x, y)| rejete(x, y, n)).count();
            assert_eq!(rejetes, n as usize, "niveau {n}");
        }
        assert!(!rejete(5, 9, 0) && rejete(5, 9, 16));
    }

    #[test]
    fn la_base_tramee_donne_un_fragment_a_la_prepasse() {
        let opaque = StandardMaterial { base_color: Color::srgb(0.2, 0.5, 0.1), ..default() };
        let b = base_tramee(&opaque).unwrap();
        assert_eq!(b.alpha_mode, AlphaMode::Mask(0.0), "Mask : MAY_DISCARD, fragment de prepasse");
        assert_eq!(b.base_color, opaque.base_color, "le reste est copie");
        let feuilles = StandardMaterial { alpha_mode: AlphaMode::Mask(0.5), ..default() };
        assert_eq!(base_tramee(&feuilles).unwrap().alpha_mode, AlphaMode::Mask(0.5), "decoupe des feuilles gardee");
        assert!(base_tramee(&StandardMaterial { alpha_mode: AlphaMode::Blend, ..default() }).is_none());
        assert!(base_tramee(&StandardMaterial { alpha_mode: AlphaMode::Add, ..default() }).is_none());
    }
}
