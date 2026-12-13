//! TSK-966 (fin) -- reflet planaire de l'eau et texture d'eau du client.
//! Une camera miroir (`CameraDeReflet`) rend la scene, sans la couche de l'eau, dans une image a
//! demi-resolution depuis la position de la camera principale reflechie par le plan d'eau le plus
//! proche ; le materiau d'eau l'echantillonne en qualite 3. La projection est oblique (plan de
//! coupe proche confondu avec le plan d'eau, methode de Lengyel) : ce qui est sous l'eau ne masque
//! pas le reflet. La texture `XTextures\river\lake_a.1.blp` du client sert d'ondulations fines.

use bevy::camera::visibility::RenderLayers;
use bevy::camera::{CameraProjection, Exposure, RenderTarget, SubCameraView};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::math::Vec3A;
use bevy::pbr::DistanceFog;
use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;
use bevy::window::PrimaryWindow;

use crate::split_screen::{PrimaryCamera, LAYER_EAU, LAYER_MPQ, LAYER_SHARED};
use crate::water::{QualiteDeLEau, WaterVolumes};

/// Textures partagees par tous les materiaux d'eau.
#[derive(Resource, Default)]
pub struct TexturesDEau {
    pub ondulations: Option<Handle<Image>>,
    pub reflet: Option<Handle<Image>>,
    pub taille_du_reflet: UVec2,
}

#[derive(Component)]
pub struct CameraDeReflet;

/// Distance horizontale maximale au plan d'eau pour rendre un reflet (yards).
const PORTEE_DU_REFLET: f32 = 400.0;

/// Projection perspective dont le plan proche est remplace par un plan quelconque (espace vue).
#[derive(Debug, Clone)]
pub struct ProjectionOblique {
    pub perspective: PerspectiveProjection,
    /// Plan de coupe en espace vue : normale (xyz) et distance (w), `n . p + w = 0`.
    pub plan: Vec4,
}

/// Matrice de projection oblique (Lengyel) adaptee a la profondeur inversee de Bevy (proche = 1,
/// infini = 0) : la rangee z devient `a * plan + rangee w`, de sorte que le plan tombe a z/w = 1 et
/// que le coin lointain oppose garde une profondeur proche de 0. La normale du plan pointe vers le
/// cote coupe (celui de la camera) ; le cote garde est celui ou `plan . p < 0`.
pub fn matrice_oblique(clip: Mat4, plan: Vec4) -> Mat4 {
    let inverse = clip.inverse();
    let q = inverse * Vec4::new(plan.x.signum(), plan.y.signum(), 0.001, 1.0);
    let rangee_w = Vec4::new(clip.x_axis.w, clip.y_axis.w, clip.z_axis.w, clip.w_axis.w);
    let denominateur = plan.dot(q);
    if denominateur.abs() < 1e-6 {
        return clip;
    }
    let a = -0.999 * rangee_w.dot(q) / denominateur;
    let rangee_z = plan * a + rangee_w;
    let mut m = clip;
    m.x_axis.z = rangee_z.x;
    m.y_axis.z = rangee_z.y;
    m.z_axis.z = rangee_z.z;
    m.w_axis.z = rangee_z.w;
    m
}

impl CameraProjection for ProjectionOblique {
    fn get_clip_from_view(&self) -> Mat4 {
        matrice_oblique(self.perspective.get_clip_from_view(), self.plan)
    }

    fn get_clip_from_view_for_sub(&self, sub_view: &SubCameraView) -> Mat4 {
        matrice_oblique(self.perspective.get_clip_from_view_for_sub(sub_view), self.plan)
    }

    fn update(&mut self, width: f32, height: f32) {
        self.perspective.update(width, height);
    }

    fn far(&self) -> f32 {
        self.perspective.far()
    }

    fn get_frustum_corners(&self, z_near: f32, z_far: f32) -> [Vec3A; 8] {
        self.perspective.get_frustum_corners(z_near, z_far)
    }
}

/// Charge une fois la texture d'eau du client depuis les archives.
pub fn charger_les_ondulations_system(mut textures: ResMut<TexturesDEau>, cache: Option<Res<crate::m2_loader::M2ModelCache>>, mut images: ResMut<Assets<Image>>, mut fait: Local<bool>) {
    if *fait {
        return;
    }
    let Some(cache) = cache else { return };
    let Some(mpq) = cache.mpq_set.as_ref() else { return };
    *fait = true;
    for nom in [r"XTextures\river\lake_a.1.blp", r"XTEXTURES\river\lake_a.1.blp"] {
        let Some(octets) = mpq.read(nom) else { continue };
        let Ok(blp) = quest3d_formats::blp::BlpImage::parse(&octets) else { continue };
        let image = crate::texture_sampler::image_depuis_blp_de(&blp, nom, crate::texture_sampler::tiled_image_sampler());
        textures.ondulations = Some(images.add(image));
        info!("[eau] texture d'ondulations du client chargee ({nom})");
        return;
    }
    info!("[eau] pas de texture d'eau du client : ondulations procedurales");
}

/// Plan d'eau le plus proche de la camera : sous elle d'abord, sinon la boite la plus proche.
pub fn plan_d_eau_proche(volumes: &WaterVolumes, position: Vec3) -> Option<f32> {
    if let Some(hit) = volumes.get_water_at(position) {
        return Some(hit.water_y);
    }
    volumes.surface_la_plus_proche(position, PORTEE_DU_REFLET)
}

/// TSK-1319 : le plan d'eau n'est recherche que si la camera a bouge de plus de 2 m ou si l'eau
/// chargee a change ; sinon le precedent est garde.
#[derive(Default)]
pub struct PlanDEauMemorise(Option<(Vec3, Option<f32>)>);

impl PlanDEauMemorise {
    pub fn plan(&mut self, volumes: &WaterVolumes, eau_changee: bool, position: Vec3) -> Option<f32> {
        match self.0 {
            Some((p, h)) if !eau_changee && p.distance_squared(position) < 4.0 => h,
            _ => {
                let h = plan_d_eau_proche(volumes, position);
                self.0 = Some((position, h));
                h
            }
        }
    }
}

/// Transform d'une camera reflechie par le plan horizontal `y = hauteur`.
pub fn transform_miroir(camera: &GlobalTransform, hauteur: f32) -> Transform {
    let position = camera.translation();
    let avant = camera.forward().as_vec3();
    let haut = camera.up().as_vec3();
    let miroir = |v: Vec3| Vec3::new(v.x, -v.y, v.z);
    Transform::from_translation(Vec3::new(position.x, 2.0 * hauteur - position.y, position.z)).looking_to(miroir(avant), miroir(haut))
}

/// Plan d'eau en espace vue de la camera miroir pour la coupe oblique : la normale pointe vers le
/// bas (le cote de la camera miroir, a couper), ce qui garde tout ce qui est au-dessus de l'eau.
pub fn plan_en_espace_vue(camera_miroir: &Transform, hauteur: f32) -> Vec4 {
    let vue = camera_miroir.to_matrix().inverse();
    let point = vue.transform_point3(Vec3::new(0.0, hauteur, 0.0));
    let normale = vue.transform_vector3(Vec3::NEG_Y).normalize();
    Vec4::new(normale.x, normale.y, normale.z, -normale.dot(point))
}

/// TSK-1321 : elargissement du champ (radians) pour juger qu'une eau « peut entrer dans l'image » : le
/// reflet est rallume avant que l'eau n'apparaisse (aucune image ou l'eau montrerait un reflet perime).
pub const MARGE_DU_CHAMP: f32 = 0.35;
/// TSK-1321 : le reflet reste allume ce temps apres la derniere eau dans le champ (demi-tours rapides).
pub const MAINTIEN_DU_REFLET_S: f32 = 0.5;

/// TSK-1321 : une surface d'eau (sphere englobante `centre`, `rayon`) peut-elle etre a l'ecran, avec la
/// marge ? Proche de la camera (dans sa sphere + 5 m) : toujours oui. Entierement au-dela de
/// `brouillard_total` (fin d'un brouillard lineaire opaque : le pixel n'est plus que la couleur du
/// brouillard) : non.
pub fn eau_dans_le_champ(r: &crate::proximite::ReferenceDeProximite, centre: Vec3, rayon: f32, brouillard_total: f32) -> bool {
    if !r.valide {
        return true;
    }
    let ecart = centre - r.position;
    let distance = ecart.length();
    if distance <= rayon + 5.0 {
        return true;
    }
    if distance - rayon > brouillard_total {
        return false;
    }
    let angle_du_champ = r.cos_champ.clamp(-1.0, 1.0).acos() + MARGE_DU_CHAMP;
    if angle_du_champ >= std::f32::consts::PI {
        return true;
    }
    let angle_de_l_eau = (ecart.dot(r.avant) / distance).clamp(-1.0, 1.0).acos();
    let rayon_apparent = (rayon / distance).min(1.0).asin();
    angle_de_l_eau - rayon_apparent <= angle_du_champ
}

/// TSK-1323 : reflet de l'eau econome (CVar `quest3dWaterReflectionLite`, actif par defaut) : en qualite 3,
/// l'eau garde vagues, profondeur et transparence mais ne reflete plus les decors ; la camera de reflet, qui
/// redessinait toute la scene (~7 ms par image a Hurlevent : 27,5 -> 34,4 i/s), n'existe pas. Decoche : le
/// miroir revient. Essais ecartes (sans gain mesure) : une image sur deux (la vue du reflet etait refaite a
/// chaque bascule, 25,3 i/s), portee du reflet ramenee a 300 m (26,6 i/s : le cout est par vue, pas par distance).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct RefletAllege(pub bool);

impl Default for RefletAllege {
    fn default() -> Self {
        Self(true)
    }
}

/// TSK-1323 : qualite d'eau appliquee : la qualite 3 (reflets) devient 2 quand le reflet econome est demande.
pub fn qualite_effective(qualite: u8, econome: Option<&RefletAllege>) -> u8 {
    if qualite >= 3 && econome.is_some_and(|r| r.0) { 2 } else { qualite }
}

/// Taille de la texture de reflet : la moitie de la fenetre.
fn taille_du_reflet(fenetre: &Window) -> UVec2 {
    UVec2::new((fenetre.physical_width() / 2).max(64), (fenetre.physical_height() / 2).max(64))
}

/// TSK-1319 : la texture de reflet a-t-elle a etre (re)creee ? Condition de `texture_de_reflet_system`,
/// qui seul prend `Assets<Image>` en ecriture (avant : a chaque image, ce qui bloquait en parallele
/// les systemes qui lisent les images).
pub fn texture_de_reflet_a_refaire(qualite: Res<QualiteDeLEau>, econome: Option<Res<RefletAllege>>, textures: Res<TexturesDEau>, fenetres: Query<&Window, With<PrimaryWindow>>) -> bool {
    qualite_effective(qualite.0, econome.as_deref()) >= 3 && fenetres.single().is_ok_and(|f| textures.reflet.is_none() || textures.taille_du_reflet != taille_du_reflet(f))
}

pub fn texture_de_reflet_system(
    mut textures: ResMut<TexturesDEau>,
    mut images: ResMut<Assets<Image>>,
    mut commands: Commands,
    fenetres: Query<&Window, With<PrimaryWindow>>,
    reflet: Query<Entity, With<CameraDeReflet>>,
) {
    let Ok(fenetre) = fenetres.single() else { return };
    let taille = taille_du_reflet(fenetre);
    let image = Image::new_target_texture(taille.x, taille.y, TextureFormat::Rgba8UnormSrgb, None);
    textures.reflet = Some(images.add(image));
    textures.taille_du_reflet = taille;
    for e in reflet.iter() {
        commands.entity(e).despawn();
    }
}

#[allow(clippy::too_many_arguments)]
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn camera_de_reflet_system(
    qualite: Res<QualiteDeLEau>,
    mut textures: ResMut<TexturesDEau>,
    mut commands: Commands,
    fenetres: Query<&Window, With<PrimaryWindow>>,
    volumes: Res<WaterVolumes>,
    mut memoire: Local<PlanDEauMemorise>,
    reference: Res<crate::proximite::ReferenceDeProximite>,
    eaux: Query<(&GlobalTransform, &bevy::camera::primitives::Aabb), With<MeshMaterial3d<crate::water::WaterMaterial>>>,
    temps: Res<Time<Real>>,
    mut derniere_eau_vue: Local<Option<f32>>,
    allege: Option<Res<RefletAllege>>,
    primaire: Query<(&GlobalTransform, &Projection, &DistanceFog, Option<&RenderLayers>, Option<&Exposure>), (With<PrimaryCamera>, Without<CameraDeReflet>)>,
    mut reflet: Query<(Entity, &mut Transform, &mut Projection, &mut Camera, &mut DistanceFog), (With<CameraDeReflet>, Without<PrimaryCamera>)>,
) {
    if qualite_effective(qualite.0, allege.as_deref()) < 3 {
        for (e, ..) in reflet.iter() {
            commands.entity(e).despawn();
        }
        if textures.reflet.is_some() {
            textures.reflet = None;
            textures.taille_du_reflet = UVec2::ZERO;
        }
        return;
    }
    let Ok(fenetre) = fenetres.single() else { return };
    let Ok((transform_principal, projection_principale, brouillard, couches, exposition)) = primaire.single() else { return };
    let taille = taille_du_reflet(fenetre);
    // La texture a la bonne taille est posee par `texture_de_reflet_system` (meme image).
    let Some(cible) = textures.reflet.clone().filter(|_| textures.taille_du_reflet == taille) else { return };
    let position = transform_principal.translation();
    let hauteur = memoire.plan(&volumes, volumes.is_changed(), position);
    // TSK-1321 : pas de reflet a calculer quand aucune eau ne peut entrer dans l'image (la camera de
    // reflet redessine toute la scene : une image entiere pour rien a la banque de Hurlevent).
    let maintenant = temps.elapsed_secs();
    // Brouillard lineaire : au-dela de sa fin, l'image n'est que sa couleur (opaque) ; sinon, pas de borne.
    let brouillard_total = match brouillard.falloff {
        bevy::pbr::FogFalloff::Linear { end, .. } if brouillard.color.alpha() >= 1.0 => end,
        _ => f32::INFINITY,
    };
    let eau_visible = eaux.iter().any(|(g, aabb)| {
        let centre = g.transform_point(Vec3::from(aabb.center));
        let rayon = (Vec3::from(aabb.half_extents) * g.compute_transform().scale.abs()).length();
        eau_dans_le_champ(&reference, centre, rayon, brouillard_total)
    });
    if eau_visible {
        *derniere_eau_vue = Some(maintenant);
    }
    let eau_recente = derniere_eau_vue.is_some_and(|t| maintenant - t <= MAINTIEN_DU_REFLET_S);
    let actif = hauteur.is_some_and(|h| position.y > h + 0.2) && eau_recente;
    let hauteur = hauteur.unwrap_or(0.0);
    let miroir = transform_miroir(transform_principal, hauteur);
    let perspective = match projection_principale {
        Projection::Perspective(p) => p.clone(),
        _ => PerspectiveProjection::default(),
    };
    let projection = Projection::custom(ProjectionOblique { perspective, plan: plan_en_espace_vue(&miroir, hauteur) });
    match reflet.iter_mut().next() {
        Some((_, mut t, mut p, mut c, mut f)) => {
            *t = miroir;
            *p = projection;
            c.is_active = actif;
            *f = brouillard.clone();
        }
        None => {
            let couches = couches.cloned().unwrap_or_else(|| RenderLayers::from_layers(&[LAYER_SHARED, LAYER_MPQ])).without(LAYER_EAU);
            commands.spawn((
                Camera3d::default(),
                Camera { order: -5, is_active: actif, ..default() },
                RenderTarget::Image(cible.into()),
                Tonemapping::SomewhatBoringDisplayTransform,
                exposition.copied().unwrap_or_default(),
                miroir,
                projection,
                brouillard.clone(),
                couches,
                CameraDeReflet,
            ));
            info!("[eau] camera de reflet {}x{}", taille.x, taille.y);
        }
    }
}

pub struct RefletDEauPlugin;

impl Plugin for RefletDEauPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<TexturesDEau>().init_resource::<RefletAllege>().add_systems(
            Update,
            (charger_les_ondulations_system, (texture_de_reflet_system.run_if(texture_de_reflet_a_refaire), camera_de_reflet_system).chain()),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::water::WaterBox;

    /// TSK-1321 : une eau devant, ou juste hors du cadre (marge), ou sous la camera allume le reflet ;
    /// une eau derriere ne l'allume pas.
    #[test]
    fn le_reflet_ne_s_allume_que_pour_une_eau_qui_peut_entrer_dans_l_image() {
        use crate::proximite::{cos_du_champ, ReferenceDeProximite};
        let r = ReferenceDeProximite { position: Vec3::ZERO, avant: Vec3::NEG_Z, cos_champ: cos_du_champ(1.0, 16.0 / 9.0), valide: true };
        let demi_angle = r.cos_champ.acos();
        let direction = |a: f32| Vec3::new(a.sin(), 0.0, -a.cos());
        let inf = f32::INFINITY;
        assert!(eau_dans_le_champ(&r, direction(0.0) * 100.0, 10.0, inf), "devant");
        assert!(eau_dans_le_champ(&r, direction(demi_angle + 0.2) * 100.0, 1.0, inf), "juste hors du cadre : dans la marge");
        assert!(!eau_dans_le_champ(&r, direction(std::f32::consts::PI) * 100.0, 10.0, inf), "derriere");
        assert!(eau_dans_le_champ(&r, direction(std::f32::consts::PI) * 3.0, 1.0, inf), "sous la camera, meme derriere");
        assert!(eau_dans_le_champ(&r, direction(std::f32::consts::PI * 0.75) * 100.0, 200.0, inf), "un grand lac qui deborde dans le champ");
        assert!(!eau_dans_le_champ(&r, direction(0.0) * 700.0, 50.0, 600.0), "devant mais toute entiere dans le brouillard total");
        assert!(eau_dans_le_champ(&r, direction(0.0) * 640.0, 50.0, 600.0), "son bord sort du brouillard : allume");
        assert!(eau_dans_le_champ(&ReferenceDeProximite::default(), Vec3::splat(1e4), 1.0, 600.0), "sans camera : allume");
    }

    /// TSK-1323 : reflet econome par defaut : la qualite 3 est appliquee comme 2 ; decoche, inchangee.
    #[test]
    fn le_reflet_econome_retire_le_miroir_seulement() {
        let econome = RefletAllege::default();
        assert!(econome.0, "econome par defaut");
        assert_eq!(qualite_effective(3, Some(&econome)), 2);
        assert_eq!(qualite_effective(2, Some(&econome)), 2);
        assert_eq!(qualite_effective(1, Some(&econome)), 1);
        assert_eq!(qualite_effective(3, Some(&RefletAllege(false))), 3);
        assert_eq!(qualite_effective(3, None), 3);
    }

    #[test]
    fn la_camera_miroir_regarde_depuis_sous_l_eau() {
        let camera = GlobalTransform::from(Transform::from_xyz(0.0, 10.0, 0.0).looking_at(Vec3::new(10.0, 0.0, 0.0), Vec3::Y));
        let miroir = transform_miroir(&camera, 2.0);
        assert!((miroir.translation.y - -6.0).abs() < 1e-4);
        let avant = miroir.forward().as_vec3();
        assert!(avant.y > 0.0 && avant.x > 0.0, "{avant}");
        let plan = plan_en_espace_vue(&miroir, 2.0);
        // Le point (0, 2, 0) du monde est sur le plan.
        let vue = miroir.to_matrix().inverse();
        let p = vue.transform_point3(Vec3::new(5.0, 2.0, 3.0));
        assert!((plan.xyz().dot(p) + plan.w).abs() < 1e-3);
    }

    #[test]
    fn la_projection_oblique_coupe_sur_le_plan() {
        let perspective = PerspectiveProjection::default();
        let clip = perspective.get_clip_from_view();
        // Plan z = -3 (espace vue, normale vers la camera) : les points devant le plan ont une
        // profondeur de clip plus grande que ceux derriere.
        let plan = Vec4::new(0.0, 0.0, 1.0, 3.0);
        let m = matrice_oblique(clip, plan);
        let devant = m * Vec4::new(0.0, 0.0, -2.0, 1.0);
        let derriere = m * Vec4::new(0.0, 0.0, -10.0, 1.0);
        let loin = m * Vec4::new(0.0, 0.0, -1000.0, 1.0);
        assert!(devant.z / devant.w > 1.0, "devant le plan : coupe ({})", devant.z / devant.w);
        assert!(derriere.z / derriere.w < 1.0 && derriere.z / derriere.w > loin.z / loin.w, "derriere : garde, profondeur decroissante ({} {})", derriere.z / derriere.w, loin.z / loin.w);
        let sur_le_plan = m * Vec4::new(0.0, 0.0, -3.0, 1.0);
        assert!((sur_le_plan.z / sur_le_plan.w - 1.0).abs() < 1e-3, "le plan devient z=1 (proche, profondeur inversee)");
        // Le cas reel : camera miroir sous l'eau (y = 2) qui regarde vers le haut.
        let camera = GlobalTransform::from(Transform::from_xyz(0.0, 10.0, 0.0).looking_at(Vec3::new(10.0, 0.0, 0.0), Vec3::Y));
        let miroir = transform_miroir(&camera, 2.0);
        let m = matrice_oblique(clip, plan_en_espace_vue(&miroir, 2.0));
        let vue = miroir.to_matrix().inverse();
        let dessus = m * vue.transform_point3(Vec3::new(10.0, 6.0, 0.0)).extend(1.0);
        let dessous = m * vue.transform_point3(Vec3::new(10.0, -1.0, 0.0)).extend(1.0);
        assert!(dessus.z / dessus.w < 1.0, "au-dessus de l'eau : visible ({})", dessus.z / dessus.w);
        assert!(dessous.z / dessous.w > 1.0, "sous l'eau : coupe ({})", dessous.z / dessous.w);
    }

    #[test]
    fn le_plan_d_eau_proche_est_trouve() {
        let mut volumes = WaterVolumes::default();
        volumes.insert_tile((0, 0), vec![WaterBox { min_x: 0.0, max_x: 10.0, min_z: 0.0, max_z: 10.0, water_y: 5.0, kind: "water".into(), quad: None }]);
        assert_eq!(plan_d_eau_proche(&volumes, Vec3::new(5.0, 20.0, 5.0)), Some(5.0));
        assert_eq!(plan_d_eau_proche(&volumes, Vec3::new(50.0, 20.0, 5.0)), Some(5.0));
        assert_eq!(plan_d_eau_proche(&volumes, Vec3::new(5000.0, 20.0, 5.0)), None);
        // TSK-1319 : plusieurs tuiles : la boite la plus proche gagne, une tuile hors portee est ignoree.
        let mut v = WaterVolumes::default();
        v.insert_tile((0, 0), vec![WaterBox { min_x: 0.0, max_x: 10.0, min_z: 0.0, max_z: 10.0, water_y: 5.0, kind: "water".into(), quad: None }]);
        v.insert_tile((1, 0), vec![WaterBox { min_x: 100.0, max_x: 110.0, min_z: 0.0, max_z: 10.0, water_y: 7.0, kind: "water".into(), quad: None }]);
        v.insert_tile((9, 9), vec![WaterBox { min_x: 4000.0, max_x: 4010.0, min_z: 4000.0, max_z: 4010.0, water_y: 9.0, kind: "water".into(), quad: None }]);
        assert_eq!(plan_d_eau_proche(&v, Vec3::new(95.0, 20.0, 5.0)), Some(7.0));
        assert_eq!(plan_d_eau_proche(&v, Vec3::new(20.0, 20.0, 5.0)), Some(5.0));
        assert_eq!(v.surface_la_plus_proche(Vec3::new(3990.0, 20.0, 4005.0), 400.0), Some(9.0));
        // TSK-1319 : la memoire garde le plan tant que la camera bouge de moins de 2 m et que l'eau ne change pas.
        let mut m = PlanDEauMemorise::default();
        assert_eq!(m.plan(&volumes, false, Vec3::new(50.0, 20.0, 5.0)), Some(5.0));
        assert_eq!(m.plan(&WaterVolumes::default(), false, Vec3::new(51.0, 20.0, 5.0)), Some(5.0), "1 m : plan memorise");
        assert_eq!(m.plan(&WaterVolumes::default(), true, Vec3::new(51.0, 20.0, 5.0)), None, "eau changee : recherche");
    }
}
