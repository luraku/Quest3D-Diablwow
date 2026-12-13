//! TSK-1422 -- portraits 3D des creatures (cadre de cible, focus, familier, groupe).
//!
//! Le client rend le portrait d'une unite en 3D : la tete du modele, vue par la camera « portrait » du M2
//! (`M2Camera` de type 0), dans un disque du cadre. `SetPortraitTexture` (quest3d-lua, `api/unit.rs`) pose pour
//! une creature le chemin `Interface\Quest3D\Portrait3D\<jeton>` et note le guid dans `portraits_3d`. Ce module
//! tient, pour chaque jeton, une image hors ecran deja rangee sous ce chemin dans le cache de textures de
//! l'interface (le cadre la trouve donc des son premier dessin, sans redessin), et une camera qui la rend :
//! - les parties du modele de la creature dans le monde sont clonees sur une couche de rendu propre au jeton ;
//!   les parties animees gardent leur squelette (`SkinnedMesh` partage) : le portrait bouge avec la creature ;
//! - la camera suit la creature, placee par la camera portrait de son M2 (repli : le haut de la boite du modele).
//!
//! Un joueur garde le cercle de classe (`SetPortraitTexture`).

use std::collections::HashMap;

use bevy::camera::visibility::RenderLayers;
use bevy::camera::RenderTarget;
use bevy::prelude::*;
use bevy::render::mesh::skinning::SkinnedMesh;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages};

use quest3d_lua::api::unit::{chemin_du_portrait_3d, JETONS_DE_PORTRAIT_3D};

/// Couches de rendu des portraits : 16 a 25, sous celles des apercus de modele (28 et plus, `model_widget`) et
/// au-dessus de celles du monde (0 a 3) et du voile de cinematique (7).
const COUCHE_DE_BASE: usize = 16;
/// Cote de l'image d'un portrait, en pixels (le cadre de cible le dessine en 64).
const TAILLE: u32 = 128;

/// Ou se place la camera, dans le repere du modele (apres la rotation Z-haut -> Y-haut des parties).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CadragePortrait {
    pub position: Vec3,
    pub cible: Vec3,
    /// Champ vertical, en radians.
    pub fov: f32,
}

/// Camera portrait d'un M2 (type 0), convertie du repere du fichier (Z en haut) a celui des parties.
/// Le champ du M2 est diagonal (wowdev) : pour une image carree, le vertical en vaut 1/racine(2).
pub fn cadrage_du_m2(cameras: &[quest3d_formats::m2_camera::CameraM2]) -> Option<CadragePortrait> {
    let c = cameras.iter().find(|c| c.type_ == 0)?;
    let r = crate::coords::zup_rotation();
    let position = r * Vec3::from_array(c.position_base);
    let cible = r * Vec3::from_array(c.cible_base);
    if !position.is_finite() || !cible.is_finite() || position.distance(cible) < 1e-3 {
        return None;
    }
    Some(CadragePortrait { position, cible, fov: (c.fov / std::f32::consts::SQRT_2).clamp(0.2, 1.5) })
}

/// Repli sans camera portrait : la tete est en haut et a l'avant (+X) de la boite du modele.
pub fn cadrage_de_la_boite(min: Vec3, max: Vec3) -> CadragePortrait {
    let taille = (max - min).max(Vec3::splat(0.1));
    let cible = Vec3::new(max.x - taille.x * 0.2, max.y - taille.y * 0.18, (min.z + max.z) * 0.5);
    let recul = taille.y.max(taille.z).max(0.3) * 0.9;
    CadragePortrait { position: cible + Vec3::new(recul, 0.0, 0.0), cible, fov: 0.6 }
}

#[derive(Component)]
pub struct CameraPortrait;

#[derive(Component)]
pub struct ClonePortrait;

struct Portrait {
    jeton: &'static str,
    couche: usize,
    camera: Option<Entity>,
    /// Guid demande par le Lua, et guid effectivement clone.
    voulu: Option<u64>,
    affiche: Option<u64>,
    racine: Option<Entity>,
    clones: Vec<(Entity, Entity)>,
    cadrage: Option<CadragePortrait>,
}

/// Les portraits de chaque jeton, et les cadrages deja lus par modele.
#[derive(Resource, Default)]
pub struct Portraits3d {
    portraits: Vec<Portrait>,
    cadrages: HashMap<String, Option<CadragePortrait>>,
}

impl Portraits3d {
    /// Guid montre par le portrait d'un jeton (diagnostic et tests).
    #[allow(dead_code)] // TSK-1417 : servi seulement par les tests
    pub fn affiche(&self, jeton: &str) -> Option<u64> {
        self.portraits.iter().find(|p| p.jeton == jeton).and_then(|p| p.affiche)
    }
}

fn image_cible(images: &mut Assets<Image>) -> Handle<Image> {
    let taille = Extent3d { width: TAILLE, height: TAILLE, depth_or_array_layers: 1 };
    let mut image = Image::new_fill(
        taille,
        TextureDimension::D2,
        &[0, 0, 0, 0],
        TextureFormat::Rgba8UnormSrgb,
        bevy::asset::RenderAssetUsages::default(),
    );
    image.texture_descriptor.usage = TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | TextureUsages::RENDER_ATTACHMENT;
    images.add(image)
}

/// Chemin du modele de l'entite (creature par son affichage, joueur distant par race et genre).
fn chemin_du_modele(source: &crate::footsteps::SourceDePas, m2: Option<&crate::m2_loader::M2ModelCache>) -> Option<String> {
    match source {
        crate::footsteps::SourceDePas::Affichage(d) => m2?.resolve_creature_display(*d).map(|(p, _)| p.to_string()),
        crate::footsteps::SourceDePas::Chemin(p) => Some(p.clone()),
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn portraits_3d_system(
    mut commands: Commands,
    mut etat: ResMut<Portraits3d>,
    lua: Option<Res<crate::gui_bridge::LuaRuntime>>,
    cache_gui: Option<ResMut<quest3d_gui::GuiTextureCache>>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    suivies: Option<Res<crate::net_entities::TrackedEntities>>,
    m2: Option<Res<crate::m2_loader::M2ModelCache>>,
    enfants: Query<&Children>,
    pieces: Query<(&Mesh3d, &MeshMaterial3d<StandardMaterial>, &GlobalTransform, Option<&SkinnedMesh>), Without<ClonePortrait>>,
    modeles: Query<&crate::footsteps::ModeleDePas>,
    globaux: Query<&GlobalTransform, Without<ClonePortrait>>,
    mut cameras: Query<(&mut Camera, &mut Transform, &mut Projection), (With<CameraPortrait>, Without<ClonePortrait>)>,
    mut clones_q: Query<&mut Transform, (With<ClonePortrait>, Without<CameraPortrait>)>,
) {
    // Une fois : une image par jeton, rangee dans le cache de l'interface sous le chemin que pose le Lua.
    if etat.portraits.is_empty() {
        let Some(mut cache_gui) = cache_gui else { return };
        for (i, jeton) in JETONS_DE_PORTRAIT_3D.iter().enumerate() {
            let couche = COUCHE_DE_BASE + i;
            let image = image_cible(&mut images);
            if let Some(chemin) = chemin_du_portrait_3d(jeton) {
                cache_gui.0.insert(chemin, image.clone());
            }
            let calque = RenderLayers::layer(couche);
            let camera = commands
                .spawn((
                    Camera3d::default(),
                    Camera { is_active: false, order: -2, clear_color: ClearColorConfig::Custom(Color::NONE), ..default() },
                    Projection::Perspective(PerspectiveProjection { fov: 0.6, near: 0.02, far: 60.0, ..default() }),
                    Msaa::Off,
                    RenderTarget::Image(image.into()),
                    Transform::default(),
                    calque.clone(),
                    CameraPortrait,
                ))
                .with_children(|c| {
                    // Lumiere de face, un peu au-dessus, et contre-jour leger : la tete se lit sur le fond du disque.
                    c.spawn((
                        DirectionalLight { illuminance: 9_000.0, shadow_maps_enabled: false, ..default() },
                        Transform::from_xyz(0.3, 0.6, 0.0).looking_at(Vec3::new(0.0, 0.0, -1.0), Vec3::Y),
                        calque.clone(),
                    ));
                    c.spawn((
                        PointLight { intensity: 40_000.0, range: 20.0, shadow_maps_enabled: false, ..default() },
                        Transform::from_xyz(-0.8, 0.4, -2.5),
                        calque.clone(),
                    ));
                })
                .id();
            etat.portraits.push(Portrait {
                jeton,
                couche,
                camera: Some(camera),
                voulu: None,
                affiche: None,
                racine: None,
                clones: Vec::new(),
                cadrage: None,
            });
        }
        info!("[portrait 3d] {} portraits prets (couches {COUCHE_DE_BASE}..)", JETONS_DE_PORTRAIT_3D.len());
    }

    let demandes: HashMap<String, u64> = lua
        .as_ref()
        .and_then(|l| l.0.read().ok().map(|e| e.state.read().portraits_3d.clone()))
        .unwrap_or_default();
    let etat = &mut *etat;
    for p in etat.portraits.iter_mut() {
        p.voulu = demandes.get(p.jeton).copied();
        // La creature a change, ou elle a quitte le monde : on rend ses clones.
        let racine_perdue = p.racine.is_some_and(|r| globaux.get(r).is_err());
        if p.affiche != p.voulu || racine_perdue {
            for (clone, _) in p.clones.drain(..) {
                if let Ok(mut c) = commands.get_entity(clone) {
                    c.try_despawn();
                }
            }
            p.affiche = None;
            p.racine = None;
            p.cadrage = None;
        }
        if let (Some(guid), None) = (p.voulu, p.affiche) {
            if let Some(racine) = suivies.as_ref().and_then(|s| s.0.get(&guid).copied()) {
                let calque = RenderLayers::layer(p.couche);
                let mut pile = vec![racine];
                let mut min = Vec3::splat(f32::INFINITY);
                let mut max = Vec3::splat(f32::NEG_INFINITY);
                while let Some(e) = pile.pop() {
                    if let Ok(c) = enfants.get(e) {
                        pile.extend(c.iter());
                    }
                    let Ok((mesh, materiau, global, peau)) = pieces.get(e) else { continue };
                    let maillage = match (peau, meshes.get(&mesh.0)) {
                        // Sans squelette, des attributs d'os laisseraient la partie hors du rendu.
                        (None, Some(m)) if m.attribute(Mesh::ATTRIBUTE_JOINT_INDEX).is_some() => {
                            let mut s = m.clone();
                            s.remove_attribute(Mesh::ATTRIBUTE_JOINT_INDEX);
                            s.remove_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT);
                            meshes.add(s)
                        }
                        _ => mesh.0.clone(),
                    };
                    if let Some(positions) = meshes.get(&mesh.0).and_then(|m| m.attribute(Mesh::ATTRIBUTE_POSITION)).and_then(|a| a.as_float3()) {
                        let r = crate::coords::zup_rotation();
                        for q in positions {
                            let v = r * Vec3::from_array(*q);
                            min = min.min(v);
                            max = max.max(v);
                        }
                    }
                    let mut clone = commands.spawn((
                        Mesh3d(maillage),
                        MeshMaterial3d(materiau.0.clone()),
                        global.compute_transform(),
                        calque.clone(),
                        ClonePortrait,
                    ));
                    if let Some(peau) = peau {
                        clone.insert(peau.clone());
                    }
                    p.clones.push((clone.id(), e));
                }
                if !p.clones.is_empty() {
                    let chemin = modeles.get(racine).ok().and_then(|m| chemin_du_modele(&m.source, m2.as_deref()));
                    let lu = chemin.as_ref().and_then(|c| {
                        etat.cadrages
                            .entry(c.clone())
                            .or_insert_with(|| {
                                let cameras = m2.as_deref()?.modele_m2_brut(c).map(|(_, o)| quest3d_formats::m2_camera::lire_cameras(&o).unwrap_or_default())?;
                                cadrage_du_m2(&cameras)
                            })
                            .as_ref()
                            .copied()
                    });
                    p.cadrage = lu.or_else(|| min.is_finite().then(|| cadrage_de_la_boite(min, max)));
                    p.affiche = Some(guid);
                    p.racine = Some(racine);
                    info!("[portrait 3d] {} : guid {guid:#X}, {} parties, camera {}", p.jeton, p.clones.len(), if lu.is_some() { "du M2" } else { "de repli" });
                }
            }
        }

        // Les parties non animees suivent leur original (la creature se deplace) ; la camera suit la creature.
        for (clone, source) in &p.clones {
            if let (Ok(mut t), Ok((_, _, g, None))) = (clones_q.get_mut(*clone), pieces.get(*source)) {
                *t = g.compute_transform();
            }
        }
        let Some(camera) = p.camera else { continue };
        let Ok((mut cam, mut t, mut projection)) = cameras.get_mut(camera) else { continue };
        let actif = p.voulu.is_some();
        if cam.is_active != actif {
            cam.is_active = actif;
        }
        if let (Some(cadrage), Some(Ok(g))) = (p.cadrage, p.racine.map(|r| globaux.get(r))) {
            let position = g.transform_point(cadrage.position);
            let cible = g.transform_point(cadrage.cible);
            *t = Transform::from_translation(position).looking_at(cible, Vec3::Y);
            if let Projection::Perspective(pp) = &mut *projection {
                pp.fov = cadrage.fov;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_camera_portrait_du_m2_passe_en_y_haut() {
        let camera = quest3d_formats::m2_camera::CameraM2 {
            type_: 0,
            fov: 0.9,
            plan_lointain: 10.0,
            plan_proche: 0.1,
            position_base: [2.0, 0.0, 1.5],
            cible_base: [0.0, 0.0, 1.5],
            position: Default::default(),
            cible: Default::default(),
            roulis: Default::default(),
        };
        let c = cadrage_du_m2(std::slice::from_ref(&camera)).expect("camera portrait");
        // Z du fichier (hauteur de la tete) devient Y ; l'avant (+X) reste +X.
        assert!((c.position - Vec3::new(2.0, 1.5, 0.0)).length() < 1e-5, "{:?}", c.position);
        assert!((c.cible - Vec3::new(0.0, 1.5, 0.0)).length() < 1e-5);
        assert!((c.fov - 0.9 / std::f32::consts::SQRT_2).abs() < 1e-5);
        // Une camera de fiche (type 1) n'est pas un portrait.
        assert!(cadrage_du_m2(&[quest3d_formats::m2_camera::CameraM2 { type_: 1, ..camera }]).is_none());
    }

    #[test]
    fn le_repli_vise_le_haut_et_l_avant_de_la_boite() {
        let c = cadrage_de_la_boite(Vec3::new(-1.0, 0.0, -0.5), Vec3::new(1.0, 2.0, 0.5));
        assert!(c.cible.y > 1.5 && c.cible.x > 0.5, "{:?}", c.cible);
        assert!(c.position.x > c.cible.x, "la camera regarde la face, depuis l'avant");
    }

    /// Les creatures du client ont leur camera portrait : la lire sur de vrais M2 (loup, murloc, humain).
    #[test]
    fn de_vrais_modeles_ont_une_camera_portrait() {
        let cache = crate::m2_loader::M2ModelCache::new();
        if cache.mpq_set.is_none() {
            eprintln!("QUEST3D_MPQ_CLIENT absent : test saute");
            return;
        }
        let mut vus = 0;
        for chemin in [r"Creature\Wolf\Wolf.m2", r"Creature\Murloc\Murloc.m2", r"Character\Human\Male\HumanMale.m2"] {
            let Some((_, octets)) = cache.modele_m2_brut(chemin) else { panic!("{chemin} introuvable") };
            let cameras = quest3d_formats::m2_camera::lire_cameras(&octets).unwrap_or_default();
            let c = cadrage_du_m2(&cameras).unwrap_or_else(|| panic!("{chemin} : pas de camera portrait ({} cameras)", cameras.len()));
            println!("[TSK-1422] {chemin} : camera {:?} -> cible {:?}, fov {:.2}", c.position, c.cible, c.fov);
            assert!(c.cible.y > 0.0, "{chemin} : la cible est au-dessus du sol");
            vus += 1;
        }
        assert_eq!(vus, 3);
    }

    /// Bout a bout sans fenetre : une creature suivie, ciblee par le Lua, est clonee sur la couche du portrait,
    /// la camera s'allume, l'image est dans le cache de l'interface ; la cible perdue eteint tout.
    #[test]
    fn une_creature_ciblee_est_rendue_dans_son_portrait() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.add_plugins(bevy::render::mesh::MeshPlugin);
        app.add_plugins(bevy::transform::TransformPlugin);
        app.init_resource::<Assets<Image>>();
        app.init_resource::<Assets<StandardMaterial>>();
        app.init_resource::<quest3d_gui::GuiTextureCache>();
        app.init_resource::<crate::net_entities::TrackedEntities>();
        app.init_resource::<crate::gui_bridge::LuaRuntime>();
        app.init_resource::<Portraits3d>();
        app.add_systems(Update, portraits_3d_system);

        let mesh = app.world_mut().resource_mut::<Assets<Mesh>>().add(Mesh::from(Cuboid::new(1.0, 1.0, 2.0)));
        let materiau = app.world_mut().resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
        let guid = 0xF130_0000_0000_0777u64;
        let racine = app.world_mut().spawn((Transform::from_xyz(10.0, 0.0, 5.0), Visibility::default())).id();
        let partie = app.world_mut().spawn((Mesh3d(mesh), MeshMaterial3d(materiau), Transform::default())).id();
        app.world_mut().entity_mut(racine).add_child(partie);
        app.world_mut().resource_mut::<crate::net_entities::TrackedEntities>().0.insert(guid, racine);

        app.update();
        let chemin = chemin_du_portrait_3d("target").unwrap();
        assert!(app.world().resource::<quest3d_gui::GuiTextureCache>().0.contains_key(&chemin), "image rangee sous {chemin}");
        assert_eq!(app.world().resource::<Portraits3d>().affiche("target"), None, "rien de demande");

        {
            let runtime = app.world().resource::<crate::gui_bridge::LuaRuntime>().0.clone();
            runtime.read().unwrap().state.write().portraits_3d.insert("target".into(), guid);
        }
        app.update();
        app.update();
        assert_eq!(app.world().resource::<Portraits3d>().affiche("target"), Some(guid));
        let couches: Vec<RenderLayers> =
            app.world_mut().query_filtered::<&RenderLayers, With<ClonePortrait>>().iter(app.world()).cloned().collect();
        assert_eq!(couches, vec![RenderLayers::layer(COUCHE_DE_BASE)], "une partie clonee, sur la couche du portrait de cible");
        let actives: Vec<bool> = app.world_mut().query_filtered::<&Camera, With<CameraPortrait>>().iter(app.world()).map(|c| c.is_active).collect();
        assert_eq!(actives.iter().filter(|a| **a).count(), 1, "seule la camera du portrait demande rend");
        let t = app.world_mut().query_filtered::<&Transform, With<CameraPortrait>>().iter(app.world()).find(|t| t.translation != Vec3::ZERO).copied();
        assert!(t.is_some_and(|t| t.translation.x > 10.0), "la camera suit la creature, devant elle : {t:?}");

        // Cible perdue : les clones partent, la camera s'eteint.
        {
            let runtime = app.world().resource::<crate::gui_bridge::LuaRuntime>().0.clone();
            runtime.read().unwrap().state.write().portraits_3d.clear();
        }
        app.update();
        app.update();
        assert_eq!(app.world_mut().query_filtered::<(), With<ClonePortrait>>().iter(app.world()).count(), 0);
        assert!(app.world_mut().query_filtered::<&Camera, With<CameraPortrait>>().iter(app.world()).all(|c| !c.is_active));
    }
}
