//! TSK-1320 : animations d'UV des M2 (cascades, fontaines, portails) calculees dans le shader.
//! Avant, `m2_loader::animer_les_uv_system` (TSK-840) modifiait ~58 `StandardMaterial` a chaque image :
//! chaque modification faisait reexaminer les ~100 000 entites a maillage (`AssetChanged`, ~10 ms de
//! processeur par image a Hurlevent, TSK-1060). Ici, chaque materiau anime est remplace une fois, a
//! l'apparition de son maillage, par un `MateriauUvAnime` : ses pistes (translation, rotation, echelle)
//! sont echantillonnees sur leur boucle et le fragment shader (`uv_anime.wesl`) interpole selon
//! `globals.time`. Plus aucun materiau n'est modifie par le processeur.
//! `QUEST3D_UV_PROCESSEUR=1` garde l'ancien chemin (comparaison).

use bevy::math::Affine2;
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;
use quest3d_formats::m2::{M2UvAnimation, M2UvPiste};

/// Echantillons par piste, sur une boucle (bornes comprises : pas de retour en arriere a la fin
/// d'un defilement).
pub const ECHANTILLONS: usize = 17;

/// Le chemin processeur est-il demande (`QUEST3D_UV_PROCESSEUR=1`) ?
pub fn uv_par_le_processeur() -> bool {
    static P: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| quest3d_plateforme::env::var("QUEST3D_UV_PROCESSEUR").is_ok_and(|v| v == "1"));
    *P
}

fn instant(piste: &M2UvPiste, t_ms: u64) -> u32 {
    (t_ms % u64::from(piste.boucle_ms.max(1))) as u32
}

fn translation(anim: &M2UvAnimation, t_ms: u64) -> Vec2 {
    anim.translation.as_ref().and_then(|p| quest3d_anim::interpolate::sample_vec3(&p.cles, instant(p, t_ms))).map_or(Vec2::ZERO, |v| v.truncate())
}

fn angle(anim: &M2UvAnimation, t_ms: u64) -> f32 {
    anim.rotation.as_ref().and_then(|p| quest3d_anim::interpolate::sample_quat(&p.cles, instant(p, t_ms))).map_or(0.0, |q| 2.0 * q.z.atan2(q.w))
}

fn echelle(anim: &M2UvAnimation, t_ms: u64) -> Vec2 {
    anim.echelle.as_ref().and_then(|p| quest3d_anim::interpolate::sample_vec3(&p.cles, instant(p, t_ms))).map_or(Vec2::ONE, |v| v.truncate())
}

/// Composition de TSK-840 : rotation et echelle autour du centre de la texture, puis translation.
pub fn composer(t: Vec2, angle: f32, e: Vec2) -> Affine2 {
    let centre = Vec2::splat(0.5);
    Affine2::from_translation(t + centre) * Affine2::from_angle(angle) * Affine2::from_scale(e) * Affine2::from_translation(-centre)
}

/// La transformee d'UV au temps `t_ms` (calcul processeur de TSK-840, reference).
pub fn transformee_processeur(anim: &M2UvAnimation, t_ms: u64) -> Affine2 {
    composer(translation(anim, t_ms), angle(anim, t_ms), echelle(anim, t_ms))
}

/// Pistes d'un materiau, telles que le shader les lit (`uv_anime.wesl`, meme disposition).
/// `durees` : x translation, y rotation, z echelle (secondes ; 0 = piste fixe).
#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq)]
pub struct PistesUv {
    pub durees: Vec4,
    /// Deux echantillons vec2 par vec4 (xy, zw).
    pub translation: [Vec4; 9],
    /// Quatre angles par vec4 (radians, deroules : pas de saut de 2 pi entre deux echantillons).
    pub rotation: [Vec4; 5],
    pub echelle: [Vec4; 9],
}

fn poser_vec2(cible: &mut [Vec4; 9], i: usize, v: Vec2) {
    let c = &mut cible[i / 2];
    if i.is_multiple_of(2) {
        c.x = v.x;
        c.y = v.y;
    } else {
        c.z = v.x;
        c.w = v.y;
    }
}

#[allow(dead_code)] // TSK-1417 : servi seulement par les tests (reference CPU) des UV animees (meme calcul que le shader)
fn lire_vec2(source: &[Vec4; 9], i: usize) -> Vec2 {
    let c = source[i / 2];
    if i.is_multiple_of(2) { Vec2::new(c.x, c.y) } else { Vec2::new(c.z, c.w) }
}

#[allow(dead_code)] // TSK-1417 : servi seulement par les tests (reference CPU) des UV animees (meme calcul que le shader)
fn lire_f32(source: &[Vec4; 5], i: usize) -> f32 {
    source[i / 4][i % 4]
}

/// Echantillonne les pistes sur leur boucle (ECHANTILLONS points, de 0 a la duree comprise).
pub fn pistes_depuis(anim: &M2UvAnimation) -> PistesUv {
    let mut p = PistesUv::default();
    let duree = |piste: &Option<M2UvPiste>| piste.as_ref().map_or(0.0, |x| x.boucle_ms.max(1) as f32 / 1000.0);
    p.durees = Vec4::new(duree(&anim.translation), duree(&anim.rotation), duree(&anim.echelle), ECHANTILLONS as f32);
    let temps = |piste: &Option<M2UvPiste>, i: usize| -> u64 {
        // Bornes comprises : le dernier echantillon est pris juste avant la fin de la boucle.
        piste.as_ref().map_or(0, |x| {
            let b = u64::from(x.boucle_ms.max(1));
            (b * i as u64 / (ECHANTILLONS as u64 - 1)).min(b - 1)
        })
    };
    let mut precedent: Option<f32> = None;
    for i in 0..ECHANTILLONS {
        poser_vec2(&mut p.translation, i, translation(anim, temps(&anim.translation, i)));
        poser_vec2(&mut p.echelle, i, echelle(anim, temps(&anim.echelle, i)));
        let mut a = angle(anim, temps(&anim.rotation, i));
        if let Some(pr) = precedent {
            while a - pr > std::f32::consts::PI {
                a -= std::f32::consts::TAU;
            }
            while a - pr < -std::f32::consts::PI {
                a += std::f32::consts::TAU;
            }
        }
        precedent = Some(a);
        p.rotation[i / 4][i % 4] = a;
    }
    p
}

/// Position dans les echantillons au temps `t` (s) pour une piste de `duree` : (indice, fraction).
#[allow(dead_code)] // TSK-1417 : servi seulement par les tests (reference CPU) des UV animees (meme calcul que le shader)
fn position(t: f32, duree: f32) -> (usize, f32) {
    if duree <= 0.0 {
        return (0, 0.0);
    }
    let x = (t / duree).fract() * (ECHANTILLONS as f32 - 1.0);
    let i = (x.floor() as usize).min(ECHANTILLONS - 2);
    (i, x - i as f32)
}

/// Miroir exact du calcul du shader (`uv_anime.wesl`), pour les tests.
#[allow(dead_code)] // TSK-1417 : servi seulement par les tests (reference CPU) des UV animees (meme calcul que le shader)
pub fn transformee_gpu(p: &PistesUv, t: f32) -> Affine2 {
    let (i, f) = position(t, p.durees.x);
    let tr = lire_vec2(&p.translation, i).lerp(lire_vec2(&p.translation, i + 1), f);
    let (i, f) = position(t, p.durees.y);
    let a = lire_f32(&p.rotation, i) + (lire_f32(&p.rotation, i + 1) - lire_f32(&p.rotation, i)) * f;
    let (i, f) = position(t, p.durees.z);
    let e = lire_vec2(&p.echelle, i).lerp(lire_vec2(&p.echelle, i + 1), f);
    composer(tr, a, e)
}

#[derive(Asset, TypePath, AsBindGroup, Clone, Debug)]
pub struct UvAnimeExtension {
    #[uniform(100)]
    pub pistes: PistesUv,
}

impl MaterialExtension for UvAnimeExtension {
    fn fragment_shader() -> ShaderRef {
        "shaders/uv_anime.wesl".into()
    }
}

pub type MateriauUvAnime = ExtendedMaterial<StandardMaterial, UvAnimeExtension>;

/// Le `MateriauUvAnime` de chaque `StandardMaterial` anime, partage par toutes ses instances.
#[derive(Resource, Default)]
pub struct MateriauxUvAnimes(HashMap<AssetId<StandardMaterial>, Handle<MateriauUvAnime>>);

/// Construit le materiau etendu : base inchangee, sauf la transformee d'UV (calculee par le shader) et
/// le rendu direct (le fragment shader n'existe qu'en rendu direct).
pub fn materiau_etendu(base: &StandardMaterial, anim: &M2UvAnimation) -> MateriauUvAnime {
    let mut base = base.clone();
    base.uv_transform = Affine2::IDENTITY;
    base.opaque_render_method = bevy::material::OpaqueRendererMethod::Forward;
    ExtendedMaterial { base, extension: UvAnimeExtension { pistes: pistes_depuis(anim) } }
}

/// Remplace le materiau des maillages qui apparaissent avec un materiau a UV animees.
pub fn remplacer_les_materiaux_uv_system(
    mut commands: Commands,
    cache_m2: Option<Res<crate::m2_loader::M2ModelCache>>,
    mut etendus: ResMut<MateriauxUvAnimes>,
    mut materiaux_uv: ResMut<Assets<MateriauUvAnime>>,
    standards: Res<Assets<StandardMaterial>>,
    nouveaux: Query<(Entity, &MeshMaterial3d<StandardMaterial>), Added<MeshMaterial3d<StandardMaterial>>>,
) {
    if uv_par_le_processeur() {
        return;
    }
    let Some(cache_m2) = cache_m2 else { return };
    if cache_m2.animations_uv.is_empty() {
        return;
    }
    for (e, m) in &nouveaux {
        let id = m.0.id();
        let Some(anim) = cache_m2.animations_uv.get(&id) else { continue };
        let Some(base) = standards.get(id) else { continue };
        let h = etendus.0.entry(id).or_insert_with(|| materiaux_uv.add(materiau_etendu(base, anim))).clone();
        commands.entity(e).try_remove::<MeshMaterial3d<StandardMaterial>>().try_insert(MeshMaterial3d(h));
    }
}

pub struct UvAnimeesPlugin;

impl Plugin for UvAnimeesPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(bevy::pbr::MaterialPlugin::<MateriauUvAnime>::default())
            .init_resource::<MateriauxUvAnimes>()
            .add_systems(PostUpdate, remplacer_les_materiaux_uv_system);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_formats::m2::AnimKeyframes;

    fn piste(boucle_ms: u32, cles: &[(u32, [f32; 4])], dim: u8) -> M2UvPiste {
        M2UvPiste {
            cles: AnimKeyframes { timestamps_ms: cles.iter().map(|c| c.0).collect(), values_f32: cles.iter().map(|c| c.1).collect(), value_dim: dim },
            boucle_ms,
        }
    }

    fn quat_z(angle: f32) -> [f32; 4] {
        let q = Quat::from_rotation_z(angle);
        [q.x, q.y, q.z, q.w]
    }

    /// Cascade : defilement lineaire de 0 a 1 en 2 s (le cas le plus frequent).
    fn cascade() -> M2UvAnimation {
        M2UvAnimation { translation: Some(piste(2000, &[(0, [0.0, 0.0, 0.0, 0.0]), (2000, [0.0, 1.0, 0.0, 0.0])], 3)), rotation: None, echelle: None }
    }

    /// Portail : rotation d'un tour en 4 s, echelle qui respire en 3 s, translation en 5 s.
    fn portail() -> M2UvAnimation {
        let tau = std::f32::consts::TAU;
        M2UvAnimation {
            translation: Some(piste(5000, &[(0, [0.0, 0.0, 0.0, 0.0]), (2500, [0.2, 0.1, 0.0, 0.0]), (5000, [0.0, 0.0, 0.0, 0.0])], 3)),
            rotation: Some(piste(4000, &[(0, quat_z(0.0)), (1000, quat_z(tau * 0.25)), (2000, quat_z(tau * 0.5)), (3000, quat_z(tau * 0.75)), (4000, quat_z(tau))], 4)),
            echelle: Some(piste(3000, &[(0, [1.0, 1.0, 1.0, 0.0]), (1500, [1.3, 1.3, 1.0, 0.0]), (3000, [1.0, 1.0, 1.0, 0.0])], 3)),
        }
    }

    fn ecart(a: Affine2, b: Affine2, uv: Vec2) -> f32 {
        // Ecart sur une coordonnee de texture, modulo 1 (une texture qui boucle : 0 et 1 sont le meme point).
        let d = a.transform_point2(uv) - b.transform_point2(uv);
        let m = |x: f32| (x - x.round()).abs();
        m(d.x).max(m(d.y))
    }

    #[test]
    fn le_shader_suit_le_calcul_processeur() {
        for (nom, anim, tolerance) in [("cascade", cascade(), 1e-3), ("portail", portail(), 2e-2)] {
            let p = pistes_depuis(&anim);
            for k in 0..240 {
                let t_ms = k * 97 + 13;
                let gpu = transformee_gpu(&p, t_ms as f32 / 1000.0);
                let cpu = transformee_processeur(&anim, t_ms);
                for uv in [Vec2::ZERO, Vec2::new(1.0, 0.0), Vec2::new(0.3, 0.8)] {
                    let e = ecart(gpu, cpu, uv);
                    assert!(e < tolerance, "{nom} a {t_ms} ms, uv {uv} : ecart {e}");
                }
            }
        }
    }

    #[test]
    fn une_rotation_d_un_tour_est_deroulee() {
        let p = pistes_depuis(&portail());
        let angles: Vec<f32> = (0..ECHANTILLONS).map(|i| lire_f32(&p.rotation, i)).collect();
        assert!(angles.windows(2).all(|w| (w[1] - w[0]).abs() < std::f32::consts::PI), "{angles:?}");
        assert!((angles[ECHANTILLONS - 1] - angles[0]).abs() > 5.0, "un tour complet : {angles:?}");
    }

    #[test]
    fn le_materiau_etendu_garde_la_base_et_rend_en_direct() {
        let base = StandardMaterial { base_color: Color::srgb(0.2, 0.4, 0.6), uv_transform: Affine2::from_scale(Vec2::splat(3.0)), alpha_mode: AlphaMode::Blend, ..default() };
        let m = materiau_etendu(&base, &cascade());
        assert_eq!(m.base.base_color, base.base_color);
        assert_eq!(m.base.alpha_mode, AlphaMode::Blend);
        assert_eq!(m.base.uv_transform, Affine2::IDENTITY, "la transformee vient du shader");
        assert_eq!(m.base.opaque_render_method, bevy::material::OpaqueRendererMethod::Forward);
        assert_eq!(m.extension.pistes.durees, Vec4::new(2.0, 0.0, 0.0, ECHANTILLONS as f32));
    }
}
