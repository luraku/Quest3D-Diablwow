#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use bevy::prelude::*;
use bevy::camera::visibility::RenderLayers;
use bevy::light::NotShadowCaster;
use std::path::Path;

use crate::coords::{placement_rotation, to_scene};
use crate::foliage::{is_foliage_like, Foliage};
use crate::light_fx::{flicker_phase, is_light_like, is_smoke_like, is_steam_like, FlamePart, LightProp};
use crate::particle_vfx::ParticleEffectKind;
use crate::world_source::DataSource;

// TSK-313 : la définition de `Placement` a été DÉPLACÉE telle quelle dans le
// crate `quest3d-bake` (DEC-012) -- réexportée ici pour conserver les chemins
// `crate::placements::Placement` existants (`tiles.rs`, `adt_loader.rs`).
pub use quest3d_monde::Placement;

/// TSK-081 -- les statues Blizzard (`.../STATUE/` et `.../STATUES/`,
/// confirmé sur les lions du pont de Hurlevent et la statue de Turalyon
/// via captures d'écran utilisateur) sont visiblement orientées à 180° de
/// ce que `placement_rotation` calcule pour un M2 générique : les lions se
/// tournent le dos au lieu de se faire face, Turalyon tourne le dos au
/// pont au lieu de faire face à l'arrivant. Convention d'axe avant
/// spécifique à ce jeu de modèles plutôt qu'un bug général de
/// `M2_YAW_OFF` (les fanions/clôtures voisins ne sont eux pas signalés
/// comme mal orientés) -- corrigé ici par un offset de +180° ciblé plutôt
/// qu'en modifiant l'offset global.
fn statue_yaw_flip(model: &str) -> bool {
    if !STATUE_YAW_FLIP.load(std::sync::atomic::Ordering::Relaxed) {
        return false;
    }
    let upper = model.to_ascii_uppercase();
    upper.contains("/STATUE/") || upper.contains("/STATUES/")
}

/// TSK-956 : l'heuristique ci-dessus derriere la CVar `quest3dStatueYawFlip` (vrai par defaut),
/// pour la comparer en jeu au tangage/roulis de TSK-925 avant de la retirer. Les tuiles deja
/// posees gardent leur orientation : le reglage vaut pour les prochains spawns.
pub static STATUE_YAW_FLIP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Spawns a single entity for one placement, loading its `.glb` from
/// `models_dir` and positioning/orienting it in scene space centered on
/// `(center_x, center_y)`. Returns `None` if the model file doesn't exist.
///
/// Kept per-placement (rather than a bulk `spawn_placements` over the whole
/// tile) so the caller can spread a tile's spawns across multiple frames
/// instead of issuing hundreds/thousands of glTF load requests in one frame
/// — see `tiles.rs`'s `PlacementSpawnQueue`.
/// TSK-209 / TSK-237 -- Génère un collider analytique ultra-léger (cylindre/boîte) selon la catégorie de doodad,
/// parfaitement aligné sur l'axe vertical du monde (+Y) via rotation Z-up (+90° sur X pour compenser zup_rotation).
pub fn doodad_collider(model: &str) -> Option<avian3d::prelude::Collider> {
    let upper = model.to_ascii_uppercase();

    // 1. Troncs couchés et billes de bois géantes (Fallen Trees & Logs)
    if upper.contains("FALLENTREE")
        || upper.contains("FALLEN_TREE")
        || upper.contains("TREELOG")
        || upper.contains("TREELOGS")
        || upper.contains("FALLEN")
    {
        if upper.contains("KALIDARFALLENTREE01") {
            // Tronc géant couché de Teldrassil (87m de long sur l'axe X)
            let box_col = avian3d::prelude::Collider::cuboid(85.0, 16.0, 12.0);
            Some(avian3d::prelude::Collider::compound(vec![
                (Vec3::new(3.5, -3.5, 6.0), Quat::IDENTITY, box_col),
            ]))
        } else if upper.contains("KALIDARTREELOG02") {
            // Grosse bille de bois de Teldrassil (33m de long sur l'axe Y)
            // L'axe Y du cylindre Avian est aligné avec l'axe Y local du modèle
            let cyl = avian3d::prelude::Collider::cylinder(4.2, 32.0);
            Some(avian3d::prelude::Collider::compound(vec![
                (Vec3::new(0.0, -1.5, 2.0), Quat::IDENTITY, cyl),
            ]))
        } else {
            // Bille de bois standard / tronc couché classique (ex: Redridge, Kalidar log 01)
            let cyl = avian3d::prelude::Collider::cylinder(1.6, 12.0);
            Some(avian3d::prelude::Collider::compound(vec![
                (Vec3::new(0.0, 0.0, 1.0), Quat::IDENTITY, cyl),
            ]))
        }
    }
    // 2. Racines géantes de Teldrassil et contreforts (Giant Roots)
    else if upper.contains("GIANTROOT") || upper.contains("/ROOT") || upper.contains("ROOTS") {
        if upper.contains("KALIDARGIANTROOT01") {
            let box_col = avian3d::prelude::Collider::cuboid(60.0, 80.0, 20.0);
            Some(avian3d::prelude::Collider::compound(vec![
                (Vec3::new(-30.0, 25.0, 10.0), Quat::IDENTITY, box_col),
            ]))
        } else if upper.contains("KALIDARGIANTROOT02") {
            let box_col = avian3d::prelude::Collider::cuboid(30.0, 60.0, 15.0);
            Some(avian3d::prelude::Collider::compound(vec![
                (Vec3::new(-5.0, 5.0, 7.5), Quat::IDENTITY, box_col),
            ]))
        } else {
            let box_col = avian3d::prelude::Collider::cuboid(12.0, 6.0, 6.0);
            Some(avian3d::prelude::Collider::compound(vec![
                (Vec3::new(0.0, 0.0, 3.0), Quat::IDENTITY, box_col),
            ]))
        }
    }
    // 3. Souches d'arbres (Stumps)
    else if upper.contains("/STUMP") || upper.contains("TREESTUMP") {
        let radius = 2.2;
        let height = 3.5;
        let cyl = avian3d::prelude::Collider::cylinder(radius, height);
        Some(avian3d::prelude::Collider::compound(vec![
            (Vec3::new(0.0, 0.0, height / 2.0), Quat::from_rotation_x(std::f32::consts::FRAC_PI_2), cyl),
        ]))
    }
    // 4. Arbres géants de Teldrassil / Kalidar / World Trees
    else if upper.contains("KALIDARTREE")
        || upper.contains("TELDRASSILTREE")
        || upper.contains("ORACLETREE")
        || upper.contains("WORLDTREE")
    {
        let (radius, height) = if upper.contains("KALIDARTREE01") || upper.contains("WORLDTREE") {
            (12.0, 80.0)
        } else if upper.contains("KALIDARTREE02") || upper.contains("ORACLETREE") {
            (8.0, 50.0)
        } else if upper.contains("KALIDARTREE03") {
            (6.0, 40.0)
        } else if upper.contains("KALIDARTREE04") || upper.contains("KALIDARTREE07") {
            (4.5, 35.0)
        } else {
            (3.2, 25.0)
        };
        let cyl = avian3d::prelude::Collider::cylinder(radius, height);
        Some(avian3d::prelude::Collider::compound(vec![
            (Vec3::new(0.0, 0.0, height / 2.0), Quat::from_rotation_x(std::f32::consts::FRAC_PI_2), cyl),
        ]))
    }
    // 5. Arbres standards, palmiers, conifères, cactus, champignons géants
    else if upper.contains("/TREE")
        || upper.contains("/TREES")
        || upper.contains("TREE_")
        || upper.contains("/PINE")
        || upper.contains("/TRUNK")
        || upper.contains("/LOG")
        || upper.contains("ARVORE")
        || upper.contains("/PALM")
        || upper.contains("/OAK")
        || upper.contains("/WILLOW")
        || upper.contains("/CYPRESS")
        || upper.contains("/BIRCH")
        || upper.contains("/CACTUS")
        || upper.contains("/FIR")
        || upper.contains("/SPRUCE")
        || upper.contains("/REDWOOD")
        || upper.contains("/SEQUOIA")
        || upper.contains("MUSHROOM_GIANT")
    {
        // Tronc d'arbre standard : cylindre vertical (rayon 1.25m, hauteur 12m)
        let radius = 1.25;
        let height = 12.0;
        let cyl = avian3d::prelude::Collider::cylinder(radius, height);
        Some(avian3d::prelude::Collider::compound(vec![
            (Vec3::new(0.0, 0.0, height / 2.0), Quat::from_rotation_x(std::f32::consts::FRAC_PI_2), cyl),
        ]))
    }
    // 6. Barrières, clôtures, murs, grilles, palissades, bancs
    else if upper.contains("/FENCE")
        || upper.contains("/WALL")
        || upper.contains("/GATE")
        || upper.contains("/BARRIER")
        || upper.contains("/RAILING")
        || upper.contains("/PALISADE")
        || upper.contains("/BARRICADE")
        || upper.contains("/BENCH")
    {
        let sx = 2.8;
        let sy = 0.4;
        let sz = 1.6;
        let box_col = avian3d::prelude::Collider::cuboid(sx, sy, sz);
        Some(avian3d::prelude::Collider::compound(vec![
            (Vec3::new(0.0, 0.0, sz / 2.0), Quat::IDENTITY, box_col),
        ]))
    }
    // 7. Statues, piliers, colonnes, obélisques, monuments, totems, fontaines
    else if upper.contains("/STATUE")
        || upper.contains("/STATUES")
        || upper.contains("/PILLAR")
        || upper.contains("/COLUMN")
        || upper.contains("/MONUMENT")
        || upper.contains("/OBELISK")
        || upper.contains("/TOTEM")
        || upper.contains("/FOUNTAIN")
    {
        let radius = 0.85;
        let height = 4.5;
        let cyl = avian3d::prelude::Collider::cylinder(radius, height);
        Some(avian3d::prelude::Collider::compound(vec![
            (Vec3::new(0.0, 0.0, height / 2.0), Quat::from_rotation_x(std::f32::consts::FRAC_PI_2), cyl),
        ]))
    }
    // 8. Tonneaux, caisses, coffres, sacs, enclumes, charrettes
    else if upper.contains("/BARREL")
        || upper.contains("/CRATE")
        || upper.contains("/CHEST")
        || upper.contains("/BOX")
        || upper.contains("/SACK")
        || upper.contains("/KEG")
        || upper.contains("/ANVIL")
        || upper.contains("/CART")
        || upper.contains("/WAGON")
    {
        let radius = 0.6;
        let height = 1.2;
        let cyl = avian3d::prelude::Collider::cylinder(radius, height);
        Some(avian3d::prelude::Collider::compound(vec![
            (Vec3::new(0.0, 0.0, height / 2.0), Quat::from_rotation_x(std::f32::consts::FRAC_PI_2), cyl),
        ]))
    } else {
        None
    }
}

/// Modele MPQ qu'un placement instanciera, et qu'on peut donc preparer hors du thread principal
/// avant son tour dans la file (`tiles::PrechauffeModeles`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CleModele {
    /// Chemin du `.m2` et texture forcee (`tex_variation` des creatures), `None` pour un decor.
    M2(String, Option<String>),
    Wmo(String),
    /// TSK-916 : atlas composite d'un humanoide (peau, visage, cheveux, equipement) et ses textures
    /// annexes, cle par apparence ; sans objet pour un decor.
    Atlas(Box<crate::m2_loader::ParamsAtlas>),
}

// -- TSK-902 : distance d'affichage des doodads --------------------------------------------------

/// `QUEST3D_DOODAD_LOD` : facteur k de la portee (`distance_max = k x rayon englobant`), 60 par
/// defaut ; `0` desactive. La portee est bornee entre 60 yd et `PORTEE_DE_DOODAD_MAX`.
pub fn facteur_de_portee_des_doodads() -> f32 {
    static CACHE: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *CACHE.get_or_init(|| {
        quest3d_plateforme::env::var("QUEST3D_DOODAD_LOD")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(60.0)
    })
}

/// Au-dela, un decor est considere grand (arbre, rocher, ruine) et garde la visibilite de Bevy.
pub const PORTEE_DE_DOODAD_MAX: f32 = 900.0;

/// TSK-902 : portee d'affichage d'un decor (yards de scene) ; `portee_des_doodads_system` cache
/// l'entite au-dela et la remontre a 90 % de la distance (hysteresis contre le clignotement).
/// Bevy a `VisibilityRange`, mais son fondu par tramage vidait la couleur du fouillis de sol
/// (mesure, `ground_clutter.rs`) : on bascule `Visibility` a la main, comme pour le fouillis.
#[derive(Component, Debug, Clone, Copy)]
pub struct PorteeDeDoodad {
    pub distance_max: f32,
}

impl PorteeDeDoodad {
    /// `None` quand le decor est trop grand pour etre coupe ou quand la portee est desactivee.
    pub fn pour(rayon: f32) -> Option<Self> {
        let k = facteur_de_portee_des_doodads();
        if k <= 0.0 || !rayon.is_finite() {
            return None;
        }
        let distance = (k * rayon.max(0.0)).max(60.0);
        (distance < PORTEE_DE_DOODAD_MAX).then_some(Self { distance_max: distance })
    }
}

/// TSK-902 : toutes les 0,25 s, cache les decors au-dela de leur portee, les remontre en deca.
pub fn portee_des_doodads_system(
    camera: Query<&Transform, (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    mut decors: Query<(&GlobalTransform, &PorteeDeDoodad, &mut Visibility)>,
    time: Res<Time>,
    mut horloge: Local<f32>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("portee_des_doodads_system");
    *horloge += time.delta_secs();
    if *horloge < 0.25 {
        return;
    }
    *horloge = 0.0;
    let Ok(cam) = camera.single() else { return };
    let c = cam.translation;
    for (gt, portee, mut visibilite) in &mut decors {
        let d2 = gt.translation().distance_squared(c);
        let max2 = portee.distance_max * portee.distance_max;
        if d2 > max2 {
            if *visibilite != Visibility::Hidden {
                *visibilite = Visibility::Hidden;
            }
        } else if d2 < max2 * 0.81 && *visibilite == Visibility::Hidden {
            *visibilite = Visibility::Inherited;
        }
    }
}

// -- TSK-901 : diagnostic des lots de rendu ------------------------------------------------------

/// TSK-901 (plan, etape 1) : avec `QUEST3D_PROFIL_SYSTEMES=1`, toutes les 10 s, compte les entites
/// a maillage visibles et leurs couples (maillage, materiau) distincts -- ce que Bevy peut regrouper
/// en un lot -- et nomme les cinq couples les plus nombreux. Un rapport entites / couples eleve
/// signifie que l'instanciation automatique a de quoi travailler ; un rapport proche de 1 sur une
/// scene dense designe ce qui la casse (materiau clone par instance, `MeshTag`, calques).
pub fn diag_des_lots_de_rendu_system(
    maillages: Query<(&Mesh3d, &MeshMaterial3d<StandardMaterial>, &ViewVisibility)>,
    time: Res<Time>,
    mut horloge: Local<f32>,
) {
    if !crate::profil_systemes::est_actif() {
        return;
    }
    *horloge += time.delta_secs();
    if *horloge < 10.0 {
        return;
    }
    *horloge = 0.0;
    let mut total = 0usize;
    let mut visibles = 0usize;
    let mut couples: std::collections::HashMap<(bevy::asset::AssetId<Mesh>, bevy::asset::AssetId<StandardMaterial>), usize> = std::collections::HashMap::new();
    for (m, mat, vis) in &maillages {
        total += 1;
        if vis.get() {
            visibles += 1;
            *couples.entry((m.0.id(), mat.0.id())).or_insert(0) += 1;
        }
    }
    #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
    let mut tri: Vec<(usize, (bevy::asset::AssetId<Mesh>, bevy::asset::AssetId<StandardMaterial>))> = couples.iter().map(|(k, v)| (*v, *k)).collect();
    tri.sort_by_key(|a| std::cmp::Reverse(a.0));
    let tete: Vec<String> = tri.iter().take(5).map(|(n, (m, _))| format!("{n} x {m:?}")).collect();
    info!(
        "[lots] {total} entites a maillage, {visibles} visibles, {} couples (maillage, materiau) distincts -> {:.1} instances par lot ; en tete : {}",
        couples.len(),
        if couples.is_empty() { 0.0 } else { visibles as f32 / couples.len() as f32 },
        tete.join(" ; ")
    );
}

/// TSK-1060 (analyse du 2026-11-23) : avec `QUEST3D_PROFIL_SYSTEMES=1`, toutes les 10 s, dit qui force
/// la propagation des transformees et la reextraction des maillages a chaque image : entites dont la
/// `Transform` a change cette image (par nature et par nom), racines de hierarchie touchees et taille
/// de leurs arbres, assets de materiaux et de maillages modifies par image (moyenne sur 10 s).
#[allow(clippy::type_complexity)]
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn diag_des_transformes_system(
    changees: Query<(Entity, Has<bevy::animation::AnimationTargetId>, Has<Mesh3d>, Option<&Name>, Ref<Transform>), Changed<Transform>>,
    natures: Query<(Has<avian3d::prelude::RigidBody>, Has<avian3d::prelude::Collider>, Has<ChildOf>, Has<Foliage>, Has<FlamePart>, Has<crate::sons_des_doodads::ModeleDeDoodad>, Has<Children>)>,
    parents: Query<&ChildOf>,
    enfants: Query<&Children>,
    toutes: Query<(Has<ChildOf>, Has<Children>)>,
    joueurs: Query<(&GlobalTransform, &bevy::animation::AnimationPlayer, Has<crate::dormance_des_animations::GrapheEndormi>)>,
    effets_de_decor: Query<(&GlobalTransform, &Visibility), With<crate::particle_vfx::EffetDeDecor>>,
    uv_animees: Query<&GlobalTransform, With<MeshMaterial3d<crate::uv_animees::MateriauUvAnime>>>,
    avatar: Query<&GlobalTransform, With<crate::camera_follow::Avatar>>,
    eaux: Query<&GlobalTransform, With<MeshMaterial3d<crate::water::WaterMaterial>>>,
    reflet: Query<&Camera, With<crate::reflet_d_eau::CameraDeReflet>>,
    camera: Query<&GlobalTransform, (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    mut materiaux: MessageReader<AssetEvent<StandardMaterial>>,
    mut maillages: MessageReader<AssetEvent<Mesh>>,
    time: Res<Time>,
    mut etat: Local<(f32, u32, usize, usize)>,
) {
    if !crate::profil_systemes::est_actif() {
        materiaux.clear();
        maillages.clear();
        return;
    }
    etat.1 += 1;
    etat.2 += materiaux.read().filter(|e| matches!(e, AssetEvent::Modified { .. })).count();
    etat.3 += maillages.read().filter(|e| matches!(e, AssetEvent::Modified { .. })).count();
    etat.0 += time.delta_secs();
    if etat.0 < 10.0 {
        return;
    }
    let images = etat.1.max(1) as f32;
    let (mat_par_image, mesh_par_image) = (etat.2 as f32 / images, etat.3 as f32 / images);
    *etat = (0.0, 0, 0, 0);
    let (mut n, mut os, mut maillage, mut noms) = (0usize, 0usize, 0usize, std::collections::HashMap::<String, usize>::new());
    let mut racines = std::collections::HashSet::new();
    let mut auteurs = std::collections::HashMap::<String, usize>::new();
    for (e, est_os, a_maillage, nom, t) in &changees {
        n += 1;
        // Ligne du code qui a ecrit la Transform (fonctionnalite `bevy/track_location`, sinon inconnue).
        *auteurs.entry(format!("{:?}", t.changed_by())).or_default() += 1;
        os += usize::from(est_os);
        maillage += usize::from(a_maillage);
        let cle = match nom {
            Some(n) => n.as_str().chars().take(40).collect::<String>(),
            None => {
                let (rb, col, parent, foliage, flamme, doodad, enfants) = natures.get(e).unwrap_or_default();
                format!("(sans nom rb={} col={} parent={} feuillage={} flamme={} doodad={} enfants={})", rb as u8, col as u8, parent as u8, foliage as u8, flamme as u8, doodad as u8, enfants as u8)
            }
        };
        *noms.entry(cle).or_default() += 1;
        let mut r = e;
        while let Ok(p) = parents.get(r) {
            r = p.parent();
        }
        racines.insert(r);
    }
    let taille = |r: Entity| -> usize {
        let mut pile = vec![r];
        let mut k = 0;
        while let Some(x) = pile.pop() {
            k += 1;
            if let Ok(c) = enfants.get(x) {
                pile.extend(c.iter());
            }
        }
        k
    };
    let mut arbres: Vec<usize> = racines.iter().map(|r| taille(*r)).collect();
    arbres.sort_unstable_by(|a, b| b.cmp(a));
    let sous_racines_touchees: usize = arbres.iter().sum();
    let (mut total, mut sans_parent) = (0usize, 0usize);
    for (a_parent, _) in &toutes {
        total += 1;
        sans_parent += usize::from(!a_parent);
    }
    let mut tri: Vec<(usize, String)> = noms.into_iter().map(|(k, v)| (v, k)).collect();
    tri.sort_by_key(|a| std::cmp::Reverse(a.0));
    info!(
        "[transformes] {n} Transform changees cette image ({os} os animes, {maillage} a maillage) ; {} racines touchees portant {sous_racines_touchees} entites (plus gros arbres : {:?}) ; {total} entites dont {sans_parent} racines ; assets modifies par image : {mat_par_image:.1} materiaux, {mesh_par_image:.1} maillages ; noms : {}",
        racines.len(),
        &arbres[..arbres.len().min(5)],
        tri.iter().take(8).map(|(v, k)| format!("{v} x {k}")).collect::<Vec<_>>().join(", ")
    );
    let mut auteurs: Vec<(usize, String)> = auteurs.into_iter().map(|(k, v)| (v, k)).collect();
    auteurs.sort_by_key(|a| std::cmp::Reverse(a.0));
    // Squelettes animes par distance a la camera (pour une animation a niveaux de detail).
    let cam = camera.iter().next().map(|g| g.translation()).unwrap_or_default();
    let mut tranches = [0usize; 5];
    let mut en_lecture = 0usize;
    let mut endormis = 0usize;
    for (g, joueur, dort) in &joueurs {
        endormis += usize::from(dort);
        let d = g.translation().distance(cam);
        let i = if d < 30.0 { 0 } else if d < 60.0 { 1 } else if d < 120.0 { 2 } else if d < 250.0 { 3 } else { 4 };
        tranches[i] += 1;
        en_lecture += usize::from(!joueur.all_finished() && joueur.playing_animations().next().is_some());
    }
    info!("[animation] {} lecteurs d'animation ({en_lecture} en lecture, {endormis} endormis, TSK-1317) ; par distance a la camera : <30 m {}, 30-60 {}, 60-120 {}, 120-250 {}, >250 {}", joueurs.iter().len(), tranches[0], tranches[1], tranches[2], tranches[3], tranches[4]);
    // TSK-1318 / TSK-1320 : les chemins GPU sont-ils exerces ?
    let proche = |g: &GlobalTransform| g.translation().distance(cam);
    let fumees_visibles = effets_de_decor.iter().filter(|(_, v)| **v != Visibility::Hidden).count();
    let fumee_la_plus_proche = effets_de_decor.iter().map(|(g, _)| proche(g)).fold(f32::INFINITY, f32::min);
    let uv_la_plus_proche = uv_animees.iter().map(proche).fold(f32::INFINITY, f32::min);
    // Decalage (scene) de l'avatar au plus proche de chaque sorte, pour aller les voir (banc TSK-1060).
    if let Some(a) = avatar.iter().next().map(|g| g.translation()) {
        let plus_proche = |it: &mut dyn Iterator<Item = Vec3>| it.min_by(|x, y| x.distance(a).total_cmp(&y.distance(a))).map(|p| p - a);
        info!(
            "[gpu-decor] depuis l'avatar : fumee la plus proche {:?}, UV animee la plus proche {:?}",
            plus_proche(&mut effets_de_decor.iter().map(|(g, _)| g.translation())),
            plus_proche(&mut uv_animees.iter().map(|g| g.translation()))
        );
        info!(
            "[reflet] maillage d'eau le plus proche depuis l'avatar {:?} ; camera de reflet {}",
            plus_proche(&mut eaux.iter().map(|g| g.translation())),
            reflet.iter().next().map_or("absente", |c| if c.is_active { "active" } else { "en veille (TSK-1321)" })
        );
    }
    info!(
        "[gpu-decor] {} effets de fumee GPU ({fumees_visibles} affiches, le plus proche a {fumee_la_plus_proche:.0} m) ; {} maillages a UV animees par shader (le plus proche a {uv_la_plus_proche:.0} m)",
        effets_de_decor.iter().len(),
        uv_animees.iter().len()
    );
    info!("[transformes] ecrites par : {}", auteurs.iter().take(8).map(|(v, k)| format!("{v} x {k}")).collect::<Vec<_>>().join(" ; "));
}

/// TSK-1324 (mesure) : avec `QUEST3D_PROFIL_SYSTEMES=1`, toutes les 10 s, recense les entites a maillage par
/// origine (groupe de WMO interieur ou exterieur, maillage fusionne de la passe statique, terrain, autres).
#[allow(clippy::type_complexity)]
pub fn diag_recensement_des_maillages_system(
    maillages: Query<(Option<&ChildOf>, Has<crate::passe_statique::MaillageFusionne>, Has<MeshMaterial3d<quest3d_monde::TerrainMaterial>>, (Has<bevy::render::mesh::skinning::SkinnedMesh>, Has<FlamePart>, Has<crate::panneaux_m2::PanneauM2>, Has<bevy::camera::visibility::VisibilityRange>, &ViewVisibility, Has<MeshMaterial3d<crate::foliage::FoliageMaterial>>)), With<Mesh3d>>,
    groupes: Query<&crate::wmo_loader::WmoGroupEntity>,
    time: Res<Time>,
    mut horloge: Local<f32>,
) {
    if !crate::profil_systemes::est_actif() {
        return;
    }
    *horloge += time.delta_secs();
    if *horloge < 10.0 {
        return;
    }
    *horloge = 0.0;
    let (mut ext, mut int, mut fusion, mut terrain, mut autres) = (0usize, 0usize, 0usize, 0usize, 0usize);
    let mut groupes_ext = std::collections::HashSet::new();
    let (mut a_skin, mut a_flamme, mut a_halo, mut a_portee, mut a_visibles, mut a_feuillage) = (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    for (parent, fusionne, est_terrain, (skin, flamme, halo, portee, vis, feuillage)) in &maillages {
        match parent.and_then(|p| groupes.get(p.parent()).ok().map(|g| (p.parent(), g))) {
            Some((g, groupe)) if groupe.is_indoor && !groupe.is_outdoor => {
                let _ = g;
                int += 1
            }
            Some((g, _)) => {
                groupes_ext.insert(g);
                ext += 1
            }
            None if fusionne => fusion += 1,
            None if est_terrain => terrain += 1,
            None => {
                autres += 1;
                a_skin += usize::from(skin);
                a_flamme += usize::from(flamme);
                a_halo += usize::from(halo);
                a_portee += usize::from(portee);
                a_visibles += usize::from(vis.get());
                a_feuillage += usize::from(feuillage);
            }
        }
    }
    info!(
        "[maillages] wmo exterieurs {ext} (dans {} groupes), wmo interieurs {int}, fusionnes (passe statique) {fusion}, terrain {terrain}, autres {autres} (a squelette {a_skin}, flammes {a_flamme}, halos {a_halo}, feuillage {a_feuillage}, avec portee {a_portee}, visibles {a_visibles})",
        groupes_ext.len()
    );
}

// -- TSK-904 : colliders des doodads actifs a proximite seulement -------------------------------

/// Marque le collider d'un decor M2 (jamais ceux du terrain ni des WMO, que la camera et les
/// deplacements exigent toujours).
#[derive(Component, Debug, Clone, Copy)]
pub struct ColliderDeDoodad;

/// `QUEST3D_COLLIDERS_RAYON` : rayon (yd) autour de l'avatar ou les colliders de decors sont
/// actifs, 150 par defaut ; `0` les laisse tous actifs. Sortie a 4/3 du rayon (hysteresis).
pub fn rayon_des_colliders_de_doodads() -> f32 {
    static CACHE: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *CACHE.get_or_init(|| {
        quest3d_plateforme::env::var("QUEST3D_COLLIDERS_RAYON")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(150.0)
    })
}

/// TSK-1005 : le collider d'un decor lointain, mis de cote hors d'avian. `ColliderDisabled` laissait
/// chaque decor (une trentaine de composants requis) dans les passes de transformation d'avian,
/// pour des dizaines de milliers de decors ; sans `Collider` ni `RigidBody`, avian ne les voit plus.
/// Un `Collider` est un `Arc` : le remettre ne reconstruit pas le trimesh.
#[derive(Component, Clone)]
pub struct ColliderEnSommeil(pub avian3d::prelude::Collider);

/// TSK-904 : toutes les 0,25 s, met en sommeil les colliders de decors au-dela de 4/3 du rayon et
/// reveille ceux qui reviennent dans le rayon. Les decors naissent en sommeil.
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn colliders_de_proximite_system(
    mut commands: Commands,
    avatar: Query<&GlobalTransform, With<crate::camera_follow::Avatar>>,
    _eaux: Query<&GlobalTransform, With<MeshMaterial3d<crate::water::WaterMaterial>>>,
    _reflet: Query<&Camera, With<crate::reflet_d_eau::CameraDeReflet>>,
    camera: Query<&Transform, (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    decors: Query<(Entity, &GlobalTransform, Option<&ColliderEnSommeil>, Option<&avian3d::prelude::Collider>), With<ColliderDeDoodad>>,
    time: Res<Time>,
    mut horloge: Local<f32>,
) {
    let rayon = rayon_des_colliders_de_doodads();
    let _chrono = crate::profil_systemes::Chrono::demarrer("colliders_de_proximite_system");
    *horloge += time.delta_secs();
    if *horloge < 0.25 {
        return;
    }
    *horloge = 0.0;
    let centre = match (avatar.iter().next(), camera.iter().next()) {
        (Some(a), _) => a.translation(),
        (None, Some(c)) => c.translation,
        _ => return,
    };
    // `0` : tous actifs.
    let entree2 = if rayon <= 0.0 { f32::INFINITY } else { rayon * rayon };
    let sortie = rayon * 4.0 / 3.0;
    let sortie2 = if rayon <= 0.0 { f32::INFINITY } else { sortie * sortie };
    for (entite, gt, sommeil, actif) in &decors {
        let d2 = gt.translation().distance_squared(centre);
        match (sommeil, actif) {
            (Some(s), _) if d2 < entree2 => {
                commands
                    .entity(entite)
                    .insert((avian3d::prelude::RigidBody::Static, s.0.clone()))
                    .remove::<ColliderEnSommeil>();
            }
            (None, Some(c)) if d2 > sortie2 => {
                commands
                    .entity(entite)
                    .insert(ColliderEnSommeil(c.clone()))
                    .remove::<(avian3d::prelude::Collider, avian3d::prelude::RigidBody)>();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests_tsk902 {
    use super::*;

    #[test]
    fn la_portee_suit_la_taille_et_epargne_les_grands_decors() {
        let k = facteur_de_portee_des_doodads();
        if k <= 0.0 {
            return;
        }
        let petit = PorteeDeDoodad::pour(0.5).unwrap();
        assert!((petit.distance_max - 60.0_f32.max(k * 0.5)).abs() < 1e-3, "plancher a 60 yd");
        let moyen = PorteeDeDoodad::pour(5.0).unwrap();
        assert!((moyen.distance_max - (k * 5.0).max(60.0)).abs() < 1e-3);
        assert!(PorteeDeDoodad::pour(PORTEE_DE_DOODAD_MAX / k + 1.0).is_none(), "un grand decor n'est pas coupe");
        assert!(PorteeDeDoodad::pour(f32::NAN).is_none());
    }
}

/// Meme entonnoir que `spawn_placement` : `None` si le placement n'a pas besoin d'un modele MPQ
/// (GLB bake, charge en asynchrone par l'`AssetServer`, ou mode sans pipeline natif).
pub fn cle_modele(models_dir: &Path, p: &Placement, mode: DataSource) -> Option<CleModele> {
    let is_wmo = p.est_un_wmo();
    let is_m2 = p.est_un_m2();
    if mode == DataSource::Bake {
        return None;
    }
    if mode != DataSource::Mpq && models_dir.join(format!("{}.glb", p.hash)).existe() {
        return None;
    }
    let model_path = if !p.model.is_empty() { &p.model } else { &p.hash };
    if is_wmo {
        Some(CleModele::Wmo(model_path.clone()))
    } else if is_m2 {
        Some(CleModele::M2(model_path.clone(), None))
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn spawn_placement(
    commands: &mut Commands,
    asset_server: &AssetServer,
    models_dir: &Path,
    mut wmo_cache: Option<&mut crate::wmo_loader::WmoModelCache>,
    mut m2_cache: Option<&mut crate::m2_loader::M2ModelCache>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    p: &Placement,
    center_x: f32,
    center_y: f32,
    mode: DataSource,
    render_layers: RenderLayers,
) -> Option<Entity> {
    let is_wmo = p.est_un_wmo();
    let is_m2 = p.est_un_m2();

    // TSK-313 (DEC-012) : l'entonnoir GLB baké -> WMO natif -> M2 natif est
    // borné par le mode de source de données choisi au lancement :
    // - `mpq` forcé : jamais de GLB baké (100 % pipeline natif) ;
    // - `bake` forcé : jamais d'instanciation native MPQ (100 % bake) ;
    // - `auto` : entonnoir historique complet, inchangé.

    // 1. Priorité aux modèles glTF / GLB pré-générés (multi-matériaux, shaders de vent et LODs)
    if mode != DataSource::Mpq {
        let glb_path = models_dir.join(format!("{}.glb", p.hash));
        crate::sonde_bake::lecture("modele", &glb_path);
        if glb_path.existe() {
            let scene: Handle<WorldAsset> = asset_server.load(GltfAssetLabel::Scene(0).from_asset(glb_path));

            let translation = to_scene(p.pos[0], p.pos[1], p.pos[2], center_x, center_y);
            let mut rot = p.rot;
            if statue_yaw_flip(&p.model) {
                rot[1] += 180.0;
            }
            let rotation = placement_rotation(rot, &p.kind);

            let mut entity_commands = commands.spawn((
                WorldAssetRoot(scene),
                Transform {
                    translation,
                    rotation,
                    scale: Vec3::splat(p.scale),
                },
                // TSK-320 (DEC-015) : tagué DIRECTEMENT sur l'entité
                // `SceneRoot` -- `split_screen::propagate_render_layers_system`
                // se charge de le recopier sur les enfants de la scène glTF
                // au fur et à mesure qu'ils apparaissent (chargement
                // asynchrone).
                render_layers.clone(),
            ));

            // TSK-209 / TSK-237 / TSK-246 : attachement du collider précis
            if let Some(collider) = doodad_collider(&p.model) {
                entity_commands.insert((ColliderEnSommeil(collider), ColliderDeDoodad));
            }

            if is_foliage_like(&p.model) {
                entity_commands.insert(Foliage);
                static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                crate::foliage::compter_palier(&N, "decors de feuillage (vent)", &p.model);
            }

            return Some(entity_commands.id());
        }
    }

    // 2. Instanciation native MPQ pour les bâtiments WMO si le cache WMO et le modèle sont disponibles
    if mode != DataSource::Bake && is_wmo {
        if let Some(ref mut cache) = wmo_cache {
            let model_path = if !p.model.is_empty() {
                &p.model
            } else {
                &p.hash
            };
            if let Some(wmo_model) = cache.get_or_load_wmo(model_path, meshes, materials, images) {
                let entity = crate::wmo_loader::spawn_wmo_instance(
                    commands,
                    &wmo_model,
                    p.pos,
                    p.rot,
                    p.scale,
                    center_x,
                    center_y,
                    render_layers.clone(),
                    p.name_set.into(),
                );
                return Some(entity);
            }
        }
    }

    // 3. Instanciation native MPQ pour les doodads et modèles M2 (TSK-247)
    if mode != DataSource::Bake && is_m2 {
        if let Some(ref mut cache) = m2_cache {
            let model_path = if !p.model.is_empty() {
                &p.model
            } else {
                &p.hash
            };
            if let Some(loaded_m2) = cache.load_m2_model(model_path, None, meshes, materials, images) {
                let translation = to_scene(p.pos[0], p.pos[1], p.pos[2], center_x, center_y);
                let mut rot = p.rot;
                if statue_yaw_flip(&p.model) {
                    rot[1] += 180.0;
                }
                // TSK-1062 : formule complete (`coords::placement_rotation`), sans correctif par modele
                // (TSK-1008 redressait les torches que le lacet seul couchait).
                let rotation = placement_rotation(rot, "m2");

                let mut entity_commands = commands.spawn((
                    Transform {
                        translation,
                        rotation,
                        scale: Vec3::splat(p.scale),
                    },
                    render_layers.clone(),
                ));

                // TSK-764 (diagnostic) : nomme la racine du doodad pour les sondes `[diag-*]`.
                if quest3d_plateforme::env::var_os("QUEST3D_DIAG_GROS_MAILLAGES").is_some() {
                    entity_commands.insert(Name::new(model_path.to_string()));
                }
                // TSK-984 suite : ses evenements `$SND` seront lus par `sons_des_doodads`.
                entity_commands.insert(crate::sons_des_doodads::ModeleDeDoodad(model_path.to_string()));

                // Attachement du collider physique (trimesh natif M2 ou forme primitive approchée)
                if let Some(collider) = loaded_m2.collider.clone().or_else(|| doodad_collider(&p.model)) {
                    entity_commands.insert((ColliderEnSommeil(collider), ColliderDeDoodad));
                }

                if is_foliage_like(&p.model) {
                    entity_commands.insert(Foliage);
                    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                    crate::foliage::compter_palier(&N, "decors de feuillage (vent)", &p.model);
                }

                let root_entity = entity_commands.id();

                // TSK-945 : lumieres du modele (les lanternes reconnues par leur nom gardent la flamme de `light_fx`).
                if !is_light_like(&p.model) {
                    crate::lumieres_de_decor::attacher_lumieres_m2(commands, &loaded_m2.lights, root_entity, p.scale);
                }

                // TSK-293 (perf) : les placements sont purement décoratifs et ne
                // jouent jamais d'animation (le balancement du vent est géré par
                // un shader de matériau, `foliage.rs::apply_foliage_wind_material`,
                // pas par les os) -- inutile de construire un squelette complet
                // (`build_m2_skeleton`, plusieurs entités ECS par instance) juste
                // pour éviter le crash de bind-group lié aux attributs de
                // squelettage (TSK-290). `static_variant_of` retire ces attributs
                // une seule fois par mesh source (mis en cache), évitant à la fois
                // le crash ET le coût de construction du squelette par instance --
                // c'était la cause du chargement de zone très ralenti signalé par
                // l'utilisateur (des centaines de placements avec bones par tuile).
                // TSK-1005 : un decor a une seule partie, sans squelette (`decors_animes` n'en donne
                // qu'aux modeles ayant une sequence `Stand` animee), ni feuillage (vent : ancetre `Foliage`) ni flamme, porte son
                // maillage sur sa racine au lieu d'un enfant : une entite de moins par decor.
                let fusionner = loaded_m2.parts.len() <= 1
                    && !is_foliage_like(&p.model)
                    && !is_light_like(&p.model)
                    && !m2_cache.as_ref().is_some_and(|c| c.modele_anime_stand(model_path));
                let mesh_for_display = if let Some(ref mut cache) = m2_cache {
                    cache.static_variant_of(&loaded_m2.mesh, meshes)
                } else {
                    loaded_m2.mesh
                };

                // TSK-319 (portage Quest3Debug, ex-TSK-009/DEC-013) : si le
                // modèle a plusieurs parties multi-matériaux (`parts` non
                // vide, cf. doc du champ `LoadedM2Model::parts`), on spawn UN
                // enfant par partie, chacun avec SA PROPRE texture -- sinon
                // (cas mono-matériau le plus courant, WotLK+) on garde le
                // chemin historique à un seul mesh_entity.
                // TSK-424 : blindage anti-mesh vide -- si le M2 est un pur émetteur
                // de particules (0 sommets), ne pas spawner de composant Mesh3d
                // pour éviter l'erreur de slab_allocator de Bevy.
                let mut mesh_entities: Vec<(Entity, Handle<StandardMaterial>)> = Vec::new();
                if crate::light_fx::is_particle_only_mesh(&p.model) {
                    // TSK-764 : particules seulement, pas de maillage plein.
                } else if loaded_m2.parts.is_empty() {
                    let has_vertices = meshes
                        .get(&mesh_for_display)
                        .map(|m| m.count_vertices() > 0)
                        .unwrap_or(false);
                    if has_vertices {
                        let material = loaded_m2.material.clone();
                        if fusionner {
                            commands.entity(root_entity).insert((Mesh3d(mesh_for_display), MeshMaterial3d(material.clone())));
                            mesh_entities.push((root_entity, material));
                        } else {
                            let mesh_entity = commands
                                .spawn((
                                    Mesh3d(mesh_for_display),
                                    MeshMaterial3d(material.clone()),
                                    render_layers.clone(),
                                ))
                                .id();
                            commands.entity(root_entity).add_child(mesh_entity);
                            mesh_entities.push((mesh_entity, material));
                        }
                    }
                } else {
                    for (i_partie, (part_mesh, part_material)) in loaded_m2.parts.iter().enumerate() {
                        // TSK-1066 : sans ses halos (os panneaux), poses a part et tournes vers la camera.
                        let decoupe = loaded_m2.panneaux.get(i_partie).cloned().flatten();
                        let source = decoupe.as_ref().map(|(reste, _)| reste.clone()).unwrap_or_else(|| part_mesh.clone());
                        if let Some((_, halos)) = &decoupe {
                            for (halo, pivot, normale, drapeaux) in halos {
                                let halo_affiche = match m2_cache {
                                    Some(ref mut cache) => cache.static_variant_of(halo, meshes),
                                    None => halo.clone(),
                                };
                                let e = commands
                                    .spawn((
                                        Mesh3d(halo_affiche),
                                        MeshMaterial3d(part_material.clone()),
                                        Transform::from_translation(Vec3::from(*pivot)),
                                        crate::panneaux_m2::PanneauM2::depuis_la_normale(*normale, *drapeaux),
                                        NotShadowCaster,
                                        render_layers.clone(),
                                    ))
                                    .id();
                                commands.entity(root_entity).add_child(e);
                                mesh_entities.push((e, part_material.clone()));
                            }
                        }
                        let part_mesh_display = if let Some(ref mut cache) = m2_cache {
                            cache.static_variant_of(&source, meshes)
                        } else {
                            source.clone()
                        };
                        let part_has_vertices = meshes
                            .get(&part_mesh_display)
                            .map(|m| m.count_vertices() > 0)
                            .unwrap_or(false);
                        if part_has_vertices && fusionner {
                            commands.entity(root_entity).insert((Mesh3d(part_mesh_display), MeshMaterial3d(part_material.clone())));
                            mesh_entities.push((root_entity, part_material.clone()));
                        } else if part_has_vertices {
                            let part_entity = commands
                                .spawn((
                                    Mesh3d(part_mesh_display),
                                    MeshMaterial3d(part_material.clone()),
                                    render_layers.clone(),
                                ))
                                .id();
                            commands.entity(root_entity).add_child(part_entity);
                            mesh_entities.push((part_entity, part_material.clone()));
                        }
                    }
                }

                // TSK-902 : portee d'affichage proportionnelle a la taille ; les grands decors
                // n'en ont pas (`None`).
                if let Some(portee) = PorteeDeDoodad::pour(loaded_m2.bounding_sphere_radius * p.scale) {
                    commands.entity(root_entity).insert(portee);
                }

                // TSK-909 : un petit decor (rayon englobant x echelle sous le seuil) ne projette pas
                // d'ombre : son ombre est invisible et il coutait une passe par cascade.
                if loaded_m2.bounding_sphere_radius * p.scale < crate::shadows::rayon_min_projetant_une_ombre() {
                    for (mesh_entity, _) in &mesh_entities {
                        commands.entity(*mesh_entity).insert(NotShadowCaster);
                    }
                }

                // TSK-393 : torches/lanternes/braseros -- le plan de flamme
                // additif chargé par `m2_loader` est autrement figé (pas
                // d'animation de texture M2, pas de vraie lumière projetée).
                // Clone du matériau par instance (nécessaire pour que chaque
                // torche scintille selon sa propre phase, indépendamment des
                // autres instances qui partagent le même `Handle` en cache)
                // TSK-767 : plus de `PointLight` par lanterne (3 000 en ville : 8 FPS) ; un petit
                // pool de lumieres suit les lanternes les plus proches (`light_fx`).
                if is_light_like(&p.model) {
                    let phase = flicker_phase(translation);
                    commands.entity(root_entity).insert(LightProp);
                    // TSK-768 : le scintillement est calcule par shader (`light_fx::FlameMaterial`) ;
                    // la phase de l'instance voyage dans le `MeshTag`.
                    for (mesh_entity, _) in &mesh_entities {
                        commands.entity(*mesh_entity).insert((FlamePart, bevy::mesh::MeshTag::new(phase.to_bits())));
                    }
                }

                // TSK-424 : fumee de forge, cheminees, vapeur. TSK-1318 : le decor est marque, son effet GPU
                // (bevy_hanabi, une entite par emetteur) est pose par `effets_de_decor` ; plus d'emetteur
                // processeur (une entite par particule : 20 500 a Hurlevent).
                if is_smoke_like(&p.model) {
                    commands.entity(root_entity).insert(crate::effets_de_decor::DecorFumant(ParticleEffectKind::Smoke));
                } else if is_steam_like(&p.model) {
                    commands.entity(root_entity).insert(crate::effets_de_decor::DecorFumant(ParticleEffectKind::Steam));
                }

                // Attachement du maillage de collision trimesh M2 officiel ou du collider analytique
                if let Some(collider) = loaded_m2.collider.or_else(|| doodad_collider(&p.model)) {
                    commands.entity(root_entity).insert((ColliderEnSommeil(collider), ColliderDeDoodad));
                }

                if is_foliage_like(&p.model) {
                    commands.entity(root_entity).insert(Foliage);
                    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                    crate::foliage::compter_palier(&N, "decors de feuillage (vent)", &p.model);
                }

                return Some(root_entity);
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use avian3d::prelude::*;
    use crate::coords::zup_rotation;

    #[test]
    fn test_tree_trunk_collider() {
        let col = doodad_collider("WORLD/AZEROTH/ELWYNN/PASSIVEDOODADS/TREES/ELWYNNTREE01.M2")
            .expect("Tree model should generate a collider");
        let m2_rot = zup_rotation(); // -90 deg X
        let m2_pos = Vec3::new(0.0, 10.0, 0.0);
        let aabb = col.aabb(m2_pos, m2_rot, 0.0);

        // AABB must stand vertically from Y=10.0 to Y=22.0
        assert!(aabb.min.y >= 9.99 && aabb.min.y <= 10.01, "AABB min Y must be ground level (10.0), got {}", aabb.min.y);
        assert!(aabb.max.y >= 21.99 && aabb.max.y <= 22.01, "AABB max Y must be top of tree (22.0), got {}", aabb.max.y);

        // Raycast horizontally through trunk center at player eye height (ground + 1.6m = 11.6m)
        let ray_origin = Vec3::new(-5.0, 11.6, 0.0);
        let hit = col.cast_ray(m2_pos, m2_rot, ray_origin, Vec3::X, 10.0, true);
        assert!(hit.is_some(), "Horizontal raycast at player eye height must hit the tree trunk!");
        let (dist, _) = hit.unwrap();
        assert!((dist - (5.0 - 1.25)).abs() < 0.05, "Raycast hit distance must match trunk radius");
    }

    #[test]
    fn test_teldrassil_giant_tree_and_fallen_log_collider() {
        // Arbre géant de Teldrassil
        let giant_tree = doodad_collider("WORLD/KALIMDOR/KALIDAR/PASSIVEDOODADS/KALIDARTREES/KALIDARTREE01.M2")
            .expect("Giant Teldrassil tree should have a large collider");
        let m2_rot = zup_rotation();
        let aabb = giant_tree.aabb(Vec3::ZERO, m2_rot, 0.0);
        assert!(aabb.max.y >= 79.9, "Giant tree height must be ~80m, got {}", aabb.max.y);

        // Tronc couché de Teldrassil
        let fallen_tree = doodad_collider("world/kalimdor/kalidar/passivedoodads/kalidartrees/kalidarfallentree01.m2")
            .expect("Fallen tree must have a collider");
        let aabb_fallen = fallen_tree.aabb(Vec3::ZERO, m2_rot, 0.0);
        assert!(aabb_fallen.max.x - aabb_fallen.min.x >= 80.0, "Fallen tree length on X must be >= 80m");

        // Bille de bois de Teldrassil
        let log = doodad_collider("world/kalimdor/kalidar/passivedoodads/kalidartreelogs/kalidartreelog02.m2")
            .expect("Log must have a collider");
        let aabb_log = log.aabb(Vec3::ZERO, m2_rot, 0.0);
        assert!(aabb_log.max.z - aabb_log.min.z >= 30.0 || aabb_log.max.y - aabb_log.min.y >= 30.0 || aabb_log.max.x - aabb_log.min.x >= 30.0);
    }

    #[test]
    fn test_fence_collider() {
        let col = doodad_collider("WORLD/AZEROTH/ELWYNN/PASSIVEDOODADS/FENCES/FENCE01.M2")
            .expect("Fence model should generate a collider");
        let m2_rot = zup_rotation(); // -90 deg X
        let m2_pos = Vec3::new(0.0, 5.0, 0.0);
        let aabb = col.aabb(m2_pos, m2_rot, 0.0);

        // Fence height is 1.6m, from Y=5.0 to Y=6.6
        assert!(aabb.min.y >= 4.99 && aabb.min.y <= 5.01, "Fence base at Y=5.0, got {}", aabb.min.y);
        assert!(aabb.max.y >= 6.59 && aabb.max.y <= 6.61, "Fence top at Y=6.6, got {}", aabb.max.y);
    }

    #[test]
    fn test_barrel_collider() {
        let col = doodad_collider("WORLD/GENERIC/PASSIVEDOODADS/BARREL/BARREL01.M2")
            .expect("Barrel model should generate a collider");
        let m2_rot = zup_rotation();
        let m2_pos = Vec3::new(0.0, 0.0, 0.0);
        let aabb = col.aabb(m2_pos, m2_rot, 0.0);

        // Barrel height is 1.2m, from Y=0.0 to Y=1.2
        assert!(aabb.min.y >= -0.01 && aabb.min.y <= 0.01, "Barrel base at Y=0.0, got {}", aabb.min.y);
        assert!(aabb.max.y >= 1.19 && aabb.max.y <= 1.21, "Barrel top at Y=1.2, got {}", aabb.max.y);
    }

    #[test]
    fn test_small_foliage_no_collider() {
        assert!(doodad_collider("WORLD/AZEROTH/ELWYNN/PASSIVEDOODADS/BUSH/ELWYNNBUSH01.M2").is_none());
        assert!(doodad_collider("WORLD/GENERIC/PASSIVEDOODADS/GRASS/GRASS01.M2").is_none());
        assert!(doodad_collider("WORLD/GENERIC/PASSIVEDOODADS/FLOWER/FLOWER01.M2").is_none());
    }
}

#[cfg(test)]
mod tests_colliders_en_sommeil {
    use super::*;
    use avian3d::prelude::{Collider, RigidBody};

    fn decor(app: &mut App, x: f32) -> Entity {
        let t = Transform::from_xyz(x, 0.0, 0.0);
        app.world_mut()
            .spawn((t, GlobalTransform::from(t), ColliderEnSommeil(Collider::cuboid(1.0, 1.0, 1.0)), ColliderDeDoodad))
            .id()
    }

    /// TSK-904 / TSK-1005 : le collider d'un decor proche est reveille, celui d'un decor lointain
    /// reste en sommeil, et un decor reveille qui s'eloigne se rendort ; la forme est conservee.
    #[test]
    fn les_colliders_suivent_l_avatar() {
        let mut app = App::new();
        app.insert_resource(Time::<()>::default());
        app.add_systems(Update, colliders_de_proximite_system);
        let t = Transform::from_xyz(0.0, 0.0, 0.0);
        let avatar = app.world_mut().spawn((t, GlobalTransform::from(t), crate::camera_follow::Avatar)).id();
        let proche = decor(&mut app, 10.0);
        let loin = decor(&mut app, 1000.0);
        let pas = |app: &mut App| {
            app.world_mut().resource_mut::<Time>().advance_by(quest3d_plateforme::time::Duration::from_millis(300));
            app.update();
        };
        pas(&mut app);
        let w = app.world();
        assert!(w.get::<Collider>(proche).is_some() && w.get::<RigidBody>(proche).is_some(), "decor proche reveille");
        assert!(w.get::<ColliderEnSommeil>(proche).is_none());
        assert!(w.get::<Collider>(loin).is_none() && w.get::<ColliderEnSommeil>(loin).is_some(), "decor lointain en sommeil");
        // L'avatar s'eloigne : le proche se rendort, le lointain (maintenant a portee) se reveille.
        let t2 = Transform::from_xyz(1000.0, 0.0, 0.0);
        app.world_mut().entity_mut(avatar).insert((t2, GlobalTransform::from(t2)));
        pas(&mut app);
        let w = app.world();
        assert!(w.get::<Collider>(proche).is_none() && w.get::<ColliderEnSommeil>(proche).is_some(), "proche rendormi");
        assert!(w.get::<Collider>(loin).is_some() && w.get::<RigidBody>(loin).is_some(), "lointain reveille");
    }
}
