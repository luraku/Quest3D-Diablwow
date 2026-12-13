//! TSK-1167 : eclairage par lancer de rayons (Solari, Bevy 0.20), option `quest3dSolari`.
//! Compile seulement avec la fonctionnalite cargo `rt` (variante PC) ; ne s'active que si le socle
//! le permet (ray queries). Solari exige : camera en `Msaa::Off` avec texture principale en
//! STORAGE_BINDING, rendu differe, et des maillages `RaytracingMesh3d` + `StandardMaterial`
//! aux attributs {POSITION, NORMAL, UV_0, TANGENT} indexes en u32.

use bevy::camera::CameraMainTextureUsages;
use bevy::pbr::DefaultOpaqueRendererMethod;
use bevy::prelude::*;
use bevy::render::mesh::skinning::SkinnedMesh;
use bevy::render::render_resource::TextureUsages;
use bevy::solari::prelude::{RaytracingMesh3d, SolariLighting, SolariPlugins};
use quest3d_socle::Fonctionnalite;

use crate::settings::LumiereRt;
use crate::socle::{solari_actif, SocleGraphique};

pub struct RenduRtPlugin;

impl Plugin for RenduRtPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(SolariPlugins)
            // SolariLightingPlugin pose le rendu differe pour tout le monde : on revient au rendu
            // direct tant que l'option est coupee (eau, ciel et flammes sont des materiaux maison).
            .insert_resource(DefaultOpaqueRendererMethod::forward())
            .init_resource::<MaillagesRt>()
            .add_systems(Update, (appliquer_solari_system, retirer_les_maillages_rt_perimes_system, marquer_les_maillages_system, diagnostic_rt_system, hors_rayons_en_direct_system).chain())
            // Apres les bascules Solari et DLSS, avant la synchronisation des cameras d'interface.
            .add_systems(
                Update,
                usages_de_la_texture_principale_system
                    .after(appliquer_solari_system)
                    .before(crate::settings::aligner_le_msaa_des_cameras_2d_system),
            );
    }
}

/// Solari, et DLSS dans son `prepare` du monde de rendu, ajoutent `STORAGE_BINDING` a la texture
/// principale de la camera 3D. On le declare ici, dans le monde du jeu, pour que
/// `aligner_le_msaa_des_cameras_2d_system` le recopie sur les cameras d'interface : sinon elles ne
/// partagent plus la texture de la scene et dessinent dans la leur, jamais effacee (traînees des
/// plaques et des icones, signalees sur le PC le 2026-11-10 avec RT comme avec DLSS).
pub fn usages_voulus(solari: bool, dlss: bool) -> TextureUsages {
    let base = CameraMainTextureUsages::default().0;
    if solari || dlss { base | TextureUsages::STORAGE_BINDING } else { base }
}

fn usages_de_la_texture_principale_system(
    mut commands: Commands,
    camera: Query<(Entity, Option<&CameraMainTextureUsages>, Has<SolariLighting>, Has<DlssPose>), With<crate::split_screen::PrimaryCamera>>,
) {
    for (e, usages, solari, dlss) in &camera {
        let voulu = usages_voulus(solari, dlss);
        if usages.map_or(CameraMainTextureUsages::default().0, |u| u.0) != voulu {
            commands.entity(e).insert(CameraMainTextureUsages(voulu));
        }
    }
}

/// Marqueur pose par la variante DLSS sur la camera qui porte un composant `Dlss` (le type
/// `Dlss<F>` n'existe pas hors de cette variante).
#[derive(Component, Default)]
pub struct DlssPose;

fn appliquer_solari_system(
    voulu: Res<LumiereRt>,
    socle: Option<Res<SocleGraphique>>,
    mut commands: Commands,
    camera: Query<Entity, With<crate::split_screen::PrimaryCamera>>,
    mut soleils: Query<&mut DirectionalLight>,
    ombres: Option<Res<crate::shadows::ShadowSettings>>,
    mut applique: Local<Option<(bool, Option<Entity>)>>,
) {
    let actif = solari_actif(&voulu, socle.as_deref());
    let cam = camera.single().ok();
    if *applique == Some((actif, cam)) {
        return;
    }
    if voulu.0 && !actif {
        if let Some(s) = socle.as_deref() {
            warn!("[rt] Lumiere RT refusee : {}", s.0.exigences(Fonctionnalite::Solari).unwrap_err());
        }
    }
    commands.insert_resource(if actif { DefaultOpaqueRendererMethod::deferred() } else { DefaultOpaqueRendererMethod::forward() });
    if let Some(e) = cam {
        let mut c = commands.entity(e);
        if actif {
            // Le MSAA est coupe par `appliquer_l_anticrenelage_system` (Solari compte comme la SSAO).
            // Les usages de texture (STORAGE_BINDING) sont tenus par `usages_de_la_texture_principale_system`.
            c.insert(SolariLighting::default());
        } else {
            c.remove::<SolariLighting>()
                .remove::<bevy::core_pipeline::prepass::DeferredPrepass>();
        }
    }
    // Solari remplace les cartes d'ombres ; on rend la main au reglage d'ombres en le coupant.
    let ombres_voulues = ombres.map_or(true, |o| o.directional_shadows_enabled);
    for mut soleil in &mut soleils {
        soleil.shadow_maps_enabled = !actif && ombres_voulues;
    }
    info!("[rt] Lumiere RT {}", if actif { "active" } else { "coupee" });
    *applique = Some((actif, cam));
}

/// TSK-1314 : une entite marquee pour les rayons qui recoit ensuite son squelette, ou change de maillage
/// (variante statique remplacee par la variante animee), garderait dans la scene de Solari l'ancien
/// maillage fige. On retire la marque ; `marquer_les_maillages_system` reexamine l'entite.
fn retirer_les_maillages_rt_perimes_system(
    mut commands: Commands,
    perimes: Query<(Entity, &Mesh3d, &RaytracingMesh3d, Has<SkinnedMesh>), Or<(Changed<Mesh3d>, Added<SkinnedMesh>)>>,
) {
    for (e, Mesh3d(m), RaytracingMesh3d(rt), skinne) in &perimes {
        if skinne || m.id() != rt.id() {
            commands.entity(e).remove::<RaytracingMesh3d>();
        }
    }
}

/// TSK-1314 : Solari n'eclaire, dans le G-buffer, que les pixels des maillages de sa scene de rayons ;
/// un maillage dessine en differe hors de cette scene (personnages et creatures a squelette, armes
/// tenues, maillages refuses par `rendre_compatible`) sortait entierement noir (PC RTX 5060 Ti,
/// 2026-11-23). Solari actif, son materiau passe en rendu direct, eclaire classiquement. Un materiau
/// partage avec un maillage de la scene de rayons passe aussi en direct (il perd la lumiere RT,
/// pas l'eclairage). Rendu direct est deja la methode par defaut Solari coupe : rien a defaire.
fn hors_rayons_en_direct_system(
    voulu: Res<LumiereRt>,
    socle: Option<Res<SocleGraphique>>,
    mut materiaux: ResMut<Assets<StandardMaterial>>,
    hors_rayons: Query<&MeshMaterial3d<StandardMaterial>, (With<Mesh3d>, Without<RaytracingMesh3d>)>,
    mut faits: Local<std::collections::HashSet<AssetId<StandardMaterial>>>,
) {
    if !solari_actif(&voulu, socle.as_deref()) {
        return;
    }
    for m in &hors_rayons {
        if faits.insert(m.0.id()) {
            if let Some(mut mat) = materiaux.get_mut(&m.0) {
                mat.opaque_render_method = bevy::material::OpaqueRendererMethod::Forward;
            }
        }
    }
}

/// TSK-1314 (diagnostic) : `QUEST3D_DIAG_RT=1` journalise toutes les 10 s, Solari actif, comment sont
/// rendus les maillages a squelette (personnages, creatures) et les autres : mode d'alpha, eclairage,
/// methode de rendu, presence dans la scene de rayons.
fn diagnostic_rt_system(
    voulu: Res<LumiereRt>,
    socle: Option<Res<SocleGraphique>>,
    temps: Res<Time<Real>>,
    mut depuis: Local<f32>,
    materiaux: Res<Assets<StandardMaterial>>,
    maillages: Query<(&MeshMaterial3d<StandardMaterial>, Has<SkinnedMesh>, Has<RaytracingMesh3d>, &ViewVisibility)>,
) {
    static DIAG: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| quest3d_plateforme::env::var("QUEST3D_DIAG_RT").is_ok_and(|v| v == "1"));
    if !*DIAG || !solari_actif(&voulu, socle.as_deref()) {
        return;
    }
    *depuis += temps.delta_secs();
    if *depuis < 10.0 {
        return;
    }
    *depuis = 0.0;
    let mut classes: std::collections::BTreeMap<String, usize> = Default::default();
    for (m, skinne, rt, vis) in &maillages {
        if !vis.get() {
            continue;
        }
        let Some(mat) = materiaux.get(&m.0) else { continue };
        let cle = format!(
            "{} alpha={:?} unlit={} methode={:?} rt={}",
            if skinne { "SKINNE" } else { "statique" },
            mat.alpha_mode,
            mat.unlit,
            mat.opaque_render_method,
            rt
        );
        *classes.entry(cle).or_default() += 1;
    }
    for (cle, n) in classes {
        info!("[rt-diag] {n:>6} visibles : {cle}");
    }
}

/// Maillages deja examines (convertis ou refuses).
#[derive(Resource, Default)]
struct MaillagesRt(std::collections::HashMap<AssetId<Mesh>, bool>);

/// Maillages examines par trame : une ville en compte des milliers.
const BUDGET_PAR_TRAME: usize = 64;

fn marquer_les_maillages_system(
    voulu: Res<LumiereRt>,
    socle: Option<Res<SocleGraphique>>,
    mut commands: Commands,
    // TSK-1314 : jamais un maillage a squelette (Solari ne l'anime pas : sa copie figee dans la pose de
    // repos recouvre le personnage, dont chaque pixel trace ses rayons depuis l'interieur et reste noir).
    candidats: Query<(Entity, &Mesh3d), (With<MeshMaterial3d<StandardMaterial>>, Without<RaytracingMesh3d>, Without<SkinnedMesh>)>,
    mut maillages: ResMut<Assets<Mesh>>,
    mut vus: ResMut<MaillagesRt>,
) {
    if !solari_actif(&voulu, socle.as_deref()) {
        return;
    }
    let mut examines = 0;
    for (e, Mesh3d(h)) in &candidats {
        let ok = match vus.0.get(&h.id()) {
            Some(&ok) => ok,
            None => {
                if examines >= BUDGET_PAR_TRAME {
                    break;
                }
                examines += 1;
                let ok = maillages.get_mut(h).is_some_and(|mut m| rendre_compatible(&mut m));
                vus.0.insert(h.id(), ok);
                ok
            }
        };
        if ok {
            commands.entity(e).insert(RaytracingMesh3d(h.clone()));
        }
    }
}

/// Amene un maillage au format de Solari sans changer son rendu classique : UV et tangentes ajoutees,
/// indices u16 passes en u32. Refuse les maillages skinnes, colores par sommet ou a seconde UV (les
/// retirer changerait leur aspect), et les non triangulaires.
pub fn rendre_compatible(m: &mut Mesh) -> bool {
    use bevy::mesh::{Indices, PrimitiveTopology};
    let permis = [Mesh::ATTRIBUTE_POSITION.id, Mesh::ATTRIBUTE_NORMAL.id, Mesh::ATTRIBUTE_UV_0.id, Mesh::ATTRIBUTE_TANGENT.id];
    if m.primitive_topology() != PrimitiveTopology::TriangleList
        || m.indices().is_none()
        || !m.contains_attribute(Mesh::ATTRIBUTE_NORMAL)
        || m.attributes().any(|(a, _)| !permis.contains(&a.id))
    {
        return false;
    }
    if !m.contains_attribute(Mesh::ATTRIBUTE_UV_0) {
        let n = m.count_vertices();
        m.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0f32, 0.0]; n]);
    }
    if !m.contains_attribute(Mesh::ATTRIBUTE_TANGENT) && m.generate_tangents().is_err() {
        let n = m.count_vertices();
        m.insert_attribute(Mesh::ATTRIBUTE_TANGENT, vec![[1.0f32, 0.0, 0.0, 1.0]; n]);
    }
    if let Some(Indices::U16(v)) = m.indices() {
        let v32 = v.iter().map(|&i| i as u32).collect();
        m.insert_indices(Indices::U32(v32));
    }
    m.enable_raytracing = true;
    true
}

#[cfg(test)]
mod tests {
    /// Solari comme DLSS ajoutent STORAGE_BINDING a la texture de la scene ; sinon les usages par defaut.
    #[test]
    fn la_texture_principale_porte_storage_binding_avec_solari_ou_dlss() {
        use bevy::render::render_resource::TextureUsages;
        let base = bevy::camera::CameraMainTextureUsages::default().0;
        assert_eq!(super::usages_voulus(false, false), base);
        assert!(super::usages_voulus(true, false).contains(TextureUsages::STORAGE_BINDING));
        assert!(super::usages_voulus(false, true).contains(TextureUsages::STORAGE_BINDING));
    }

    use super::*;
    use bevy::asset::RenderAssetUsages;
    use bevy::mesh::{Indices, PrimitiveTopology};

    fn triangle() -> Mesh {
        Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]])
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 0.0, 1.0]; 3])
            .with_inserted_indices(Indices::U16(vec![0, 1, 2]))
    }

    #[test]
    fn un_maillage_simple_devient_compatible() {
        let mut m = triangle();
        assert!(rendre_compatible(&mut m));
        assert!(matches!(m.indices(), Some(Indices::U32(_))));
        let ids: Vec<_> = m.attributes().map(|(a, _)| a.id).collect();
        assert_eq!(ids, vec![Mesh::ATTRIBUTE_POSITION.id, Mesh::ATTRIBUTE_NORMAL.id, Mesh::ATTRIBUTE_UV_0.id, Mesh::ATTRIBUTE_TANGENT.id]);
        assert!(m.enable_raytracing);
    }

    #[test]
    fn un_maillage_colore_ou_skinne_est_refuse_intact() {
        let mut m = triangle().with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0f32; 4]; 3]);
        assert!(!rendre_compatible(&mut m));
        assert!(matches!(m.indices(), Some(Indices::U16(_))), "un refus ne touche pas au maillage");
        let mut s = triangle().with_inserted_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, vec![[1.0f32, 0.0, 0.0, 0.0]; 3]);
        assert!(!rendre_compatible(&mut s));
    }

    /// TSK-1314 : une entite deja marquee qui recoit son squelette, ou dont le maillage change, perd sa
    /// marque ; une entite stable la garde.
    #[test]
    fn un_maillage_devenu_skinne_ou_remplace_quitte_la_scene_de_rayons() {
        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>().add_systems(Update, retirer_les_maillages_rt_perimes_system);
        let (a, b) = {
            let mut m = app.world_mut().resource_mut::<Assets<Mesh>>();
            (m.add(triangle()), m.add(triangle()))
        };
        let stable = app.world_mut().spawn((Mesh3d(a.clone()), RaytracingMesh3d(a.clone()))).id();
        let devient_skinne = app.world_mut().spawn((Mesh3d(a.clone()), RaytracingMesh3d(a.clone()))).id();
        let remplace = app.world_mut().spawn((Mesh3d(a.clone()), RaytracingMesh3d(a.clone()))).id();
        app.update();
        assert!(app.world().get::<RaytracingMesh3d>(stable).is_some(), "premiere image : meme maillage, garde");
        app.world_mut().entity_mut(devient_skinne).insert(SkinnedMesh { inverse_bindposes: Handle::default(), joints: vec![] });
        app.world_mut().entity_mut(remplace).insert(Mesh3d(b.clone()));
        app.update();
        assert!(app.world().get::<RaytracingMesh3d>(stable).is_some());
        assert!(app.world().get::<RaytracingMesh3d>(devient_skinne).is_none(), "squelette ajoute : retire");
        assert!(app.world().get::<RaytracingMesh3d>(remplace).is_none(), "maillage remplace : retire");
    }

    #[test]
    fn il_faut_le_socle_et_l_option() {
        use quest3d_socle::{Backend, Capacite, Entree, Socle, TypeDeCarte};
        let rtx = |binaire_rt| {
            SocleGraphique(Socle::depuis(
                Entree { nom: "RTX".into(), vendor: 0x10DE, type_de_carte: TypeDeCarte::Dediee, backend: Backend::Vulkan, os: "windows", capacites_brutes: [Capacite::RayQuery].into() },
                binaire_rt,
                false,
            ))
        };
        assert!(solari_actif(&LumiereRt(true), Some(&rtx(true))));
        assert!(!solari_actif(&LumiereRt(false), Some(&rtx(true))));
        assert!(!solari_actif(&LumiereRt(true), None), "pas de socle (demarrage) : coupe");
        assert!(!solari_actif(&LumiereRt(true), Some(&rtx(false))));
    }
}
