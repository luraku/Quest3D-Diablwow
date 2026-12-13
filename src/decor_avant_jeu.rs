//! TSK-1031 -- decor des ecrans d'avant-jeu : scenes d'origine du client ou decor Quest3D.
//!
//! Mode `origine` (defaut) : les scenes M2 que le GlueXML demande, comme le client 3.3.5a.
//! - connexion et royaumes : le modele pose par `AccountLogin:SetModel` (`UI_MainMenu_Northrend`) ;
//! - selection : `SetCharSelectBackground` (scene de la race du personnage choisi) ;
//! - creation : `SetCharCustomizeBackground` (scene de la race choisie).
//!
//! La camera 0 de la scene cadre la vue (position, cible et champ de vision animes en boucle) et
//! l'attache 0 marque le sol ou se tient le personnage (methode de WoWee,
//! `character_preview.cpp`). La scene joue sa sequence `Stand` en boucle.
//! Mode `quest3d` : le decor de Quest3D (image de connexion `fond_connexion`, terrain de la zone de
//! depart `char_select_backdrop`).
//!
//! Choix : `--decor-avant-jeu origine|quest3d`, sinon `QUEST3D_DECOR_AVANT_JEU`, sinon la CVar
//! `quest3dGlueDecor` de `cvars.json`, sinon `origine`.

use bevy::animation::graph::{AnimationGraph, AnimationGraphHandle};
use bevy::animation::{AnimationClip, AnimationPlayer};
use bevy::prelude::*;
use bevy::render::mesh::skinning::SkinnedMeshInverseBindposes;
use quest3d_formats::m2_camera::{lire_cameras, CameraM2};

use crate::m2_loader::M2ModelCache;

#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecorAvantJeu {
    Origine,
    Quest3d,
}

impl DecorAvantJeu {
    fn depuis_texte(v: &str) -> Option<Self> {
        match v.trim().to_ascii_lowercase().as_str() {
            "origine" | "origin" | "client" => Some(Self::Origine),
            "quest3d" | "sur-mesure" | "custom" => Some(Self::Quest3d),
            _ => None,
        }
    }

    /// Ligne de commande, puis environnement, puis CVar enregistree, puis `Origine`.
    pub fn lire(args: &[String], env: Option<&str>, cvar: Option<&str>) -> Result<Self, String> {
        let mut i = 0;
        while i < args.len() {
            let a = args[i].as_str();
            let valeur = if a == "--decor-avant-jeu" {
                i += 1;
                Some(args.get(i).ok_or("--decor-avant-jeu attend origine ou quest3d")?.as_str())
            } else {
                a.strip_prefix("--decor-avant-jeu=")
            };
            if let Some(v) = valeur {
                return Self::depuis_texte(v).ok_or_else(|| format!("--decor-avant-jeu : « {v} » inconnu (origine, quest3d)"));
            }
            i += 1;
        }
        Ok(env.and_then(Self::depuis_texte).or_else(|| cvar.and_then(Self::depuis_texte)).unwrap_or(Self::Origine))
    }

    pub fn au_lancement() -> Result<Self, String> {
        let args: Vec<String> = crate::arguments::args().collect();
        let env = quest3d_plateforme::env::var("QUEST3D_DECOR_AVANT_JEU").ok();
        let cvars = quest3d_features::charger(quest3d_features::chemin_des_cvars().as_deref());
        Self::lire(&args, env.as_deref(), cvars.get("quest3dGlueDecor").map(String::as_str))
    }
}

pub fn decor_origine(d: Res<DecorAvantJeu>) -> bool {
    *d == DecorAvantJeu::Origine
}

pub fn decor_quest3d(d: Res<DecorAvantJeu>) -> bool {
    *d == DecorAvantJeu::Quest3d
}

/// Scene de repli quand le client n'a pas celle demandee (pas de scene gnome ni troll en 3.3.5a :
/// elles partagent celle de leur voisin de faction, comme dans WoWee).
fn repli(chemin: &str) -> Option<String> {
    let (a, b) = if chemin.contains("UI_Gnome") {
        ("UI_Gnome", "UI_Dwarf")
    } else if chemin.contains("UI_Troll") {
        ("UI_Troll", "UI_Orc")
    } else {
        return None;
    };
    Some(chemin.replace(a, b))
}

/// Chemin de scene voulu pour l'ecran Glue courant.
fn scene_voulue(ecran: &str, modele_connexion: Option<String>, selection: Option<String>, creation: Option<String>) -> Option<String> {
    match ecran {
        "login" | "realmlist" => modele_connexion.or_else(|| Some(r"Interface\Glues\Models\UI_MainMenu_Northrend\UI_MainMenu_Northrend.m2".into())),
        "charselect" => selection,
        "charcreate" => creation,
        _ => None,
    }
}

/// Le champ de vision d'une camera M2 est diagonal (wowdev, `M2Camera::fov`) ; Bevy attend le
/// vertical. Sans conversion, la vue debordait la scene et montrait ses bords.
fn fov_vertical(diagonal: f32, aspect: f32) -> f32 {
    (diagonal / (1.0 + aspect * aspect).sqrt()).clamp(0.1, 2.5)
}

/// TSK-1433 : hauteur minimale de la camera au-dessus du sol du personnage (yards). Garde-fou : les cameras
/// des scenes `UI_<race>` du client 3.3.5a sont toutes au-dessus (0,3 yard pour la plus basse, tauren).
const CAMERA_AU_DESSUS_DU_SOL: f32 = 0.1;

/// TSK-1433 : camera de la scene comme dans le client : piste M2 (position et cible, decalages de leur base) a `t`
/// ms, sans recadrage sur le personnage, jamais sous son sol (`marque`). Les cameras `UI_<race>` sont fixes (une
/// cle) ; le recadrage de TSK-1031 la faisait reculer le long de sa visee a chaque apercu refait, sous le sol et
/// dans le decor quand elle visait vers le haut.
fn camera_de_scene(cam: &CameraM2, t: u32, marque: Option<Vec3>) -> (Vec3, Vec3) {
    let (pos, cible) = cam.a(t).unwrap_or((cam.position_base, cam.cible_base));
    let (mut p, c) = (vers_scene(pos), vers_scene(cible));
    if let Some(m) = marque {
        p.y = p.y.max(m.y + CAMERA_AU_DESSUS_DU_SOL);
    }
    (p, c)
}

/// Repere M2 (Z en haut) vers la scene Bevy (Y en haut), racine a l'origine.
fn vers_scene(p: [f32; 3]) -> Vec3 {
    crate::coords::zup_rotation() * Vec3::from(p)
}

/// Ce qui est pose a l'ecran, et ce que `char_preview` doit savoir pour placer le personnage.
#[derive(Resource, Default)]
pub struct SceneDAvantJeu {
    chemin: Option<String>,
    racine: Option<Entity>,
    camera: Option<CameraM2>,
    debut: f32,
    /// Sol du personnage (attache 0), en scene.
    pub marque: Option<Vec3>,
    /// Position de base de la camera de la scene : le personnage lui fait face.
    pub regard: Option<Vec3>,
    /// Ecran Glue courant (`charcreate` cache l'apercu du personnage selectionne).
    pub ecran: String,
}

#[allow(clippy::too_many_arguments)]
pub fn scene_d_avant_jeu_system(
    mut commands: Commands,
    time: Res<Time>,
    runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut scene: ResMut<SceneDAvantJeu>,
    mut cache: Option<ResMut<M2ModelCache>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut clips: ResMut<Assets<AnimationClip>>,
    mut graphes: ResMut<Assets<AnimationGraph>>,
    mut inverse_bindposes: ResMut<Assets<SkinnedMeshInverseBindposes>>,
    mut apercu: ResMut<crate::char_preview::CharSelectPreviewState>,
    mut camera: Query<(&mut Transform, &mut Projection), With<crate::MainMenuCamera>>,
    mut racines_tf: Query<&mut Transform, (With<crate::char_preview::CharSelectPreviewRoot>, Without<crate::MainMenuCamera>)>,
    (attaches, enfants): (Query<(&Name, &GlobalTransform)>, Query<&Children>),
) {
    let Some(runtime) = runtime else { return };
    let (ecran, modele_connexion, selection, creation) = {
        let Ok(engine) = runtime.0.read() else { return };
        let ecran: String = engine.lua.load("return GetGlueScreen and GetGlueScreen() or ''").eval().unwrap_or_default();
        let modele: Option<String> = engine.lua.load("return AccountLogin and AccountLogin.modelPath or LoginBackgroundModel and LoginBackgroundModel.modelPath").eval().ok().flatten();
        let s = engine.state.read();
        (ecran, modele, s.fond_selection.clone(), s.fond_creation.clone())
    };
    scene.ecran = ecran.clone();

    let voulue = scene_voulue(&ecran, modele_connexion, selection, creation);
    if voulue != scene.chemin {
        if let Some(r) = scene.racine.take() {
            if let Ok(mut e) = commands.get_entity(r) {
                e.despawn();
            }
        }
        scene.camera = None;
        scene.marque = None;
        scene.regard = None;
        scene.chemin = voulue.clone();
        scene.debut = time.elapsed_secs();
        // Le personnage se replace sur la nouvelle marque.
        apercu.current_guid = None;
        if let (Some(chemin), Some(cache)) = (voulue, cache.as_deref_mut()) {
            poser(&mut commands, &mut scene, cache, &chemin, &mut meshes, &mut materials, &mut images, &mut clips, &mut graphes, &mut inverse_bindposes);
        }
    }

    // Sol reel du personnage : l'attache 0 sous son os anime ; le personnage y est replace.
    if let Some(racine) = scene.racine {
        let mut pile = vec![racine];
        let mut trouve = None;
        while let Some(e) = pile.pop() {
            if let Ok((nom, gt)) = attaches.get(e) {
                if nom.as_str() == "attach_shield" {
                    trouve = Some(gt.translation());
                    break;
                }
            }
            if let Ok(c) = enfants.get(e) {
                pile.extend(c.iter());
            }
        }
        if let Some(p) = trouve.filter(|p| p.length_squared() > 0.0) {
            scene.marque = Some(p);
            if let Some(r) = apercu.root_entity {
                if let Ok(mut tf) = racines_tf.get_mut(r) {
                    tf.translation = p;
                }
            }
        }
    }

    // Camera de la scene, animee en boucle.
    let Some(cam) = scene.camera.as_ref() else { return };
    let duree = cam.duree_ms();
    let t = if duree > 0 { (((time.elapsed_secs() - scene.debut) * 1000.0) as u32) % duree } else { 0 };
    let (p, c) = camera_de_scene(cam, t, scene.marque);
    for (mut tf, mut proj) in &mut camera {
        let Projection::Perspective(pp) = &mut *proj else { continue };
        pp.fov = fov_vertical(cam.fov, pp.aspect_ratio.max(0.1));
        pp.far = pp.far.max(cam.plan_lointain.max(1000.0));
        *tf = Transform::from_translation(p).looking_at(c, Vec3::Y);
        // TSK-1449 : meme taille a l'ecran pour toutes les races (un humain y etait minuscule, un tauren y debordait).
        if let (Some(marque), Some(r)) = (scene.marque, apercu.root_entity) {
            if let Ok(mut racine) = racines_tf.get_mut(r) {
                let distance = (marque - p).dot(tf.forward().as_vec3());
                racine.scale = Vec3::splat(echelle_a_l_ecran(apercu.hauteur, distance, pp.fov));
            }
        }
    }
}

/// TSK-1449 : part de la hauteur de l'image occupee par le personnage de l'avant-jeu, quelle que soit sa race.
const PART_DE_L_ECRAN: f32 = 0.7;

/// Echelle qui donne a un modele de `hauteur` yards, a `distance` de la camera (champ vertical `fov`), la hauteur
/// `PART_DE_L_ECRAN` de l'image. 1 si une mesure manque.
fn echelle_a_l_ecran(hauteur: f32, distance: f32, fov: f32) -> f32 {
    if hauteur <= 0.1 || distance <= 0.1 || fov <= 0.0 {
        return 1.0;
    }
    PART_DE_L_ECRAN * 2.0 * distance * (fov / 2.0).tan() / hauteur
}

#[allow(clippy::too_many_arguments)]
fn poser(
    commands: &mut Commands,
    scene: &mut SceneDAvantJeu,
    cache: &mut M2ModelCache,
    chemin: &str,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    clips: &mut Assets<AnimationClip>,
    graphes: &mut Assets<AnimationGraph>,
    inverse_bindposes: &mut Assets<SkinnedMeshInverseBindposes>,
) {
    let mut chemin = chemin.to_string();
    if cache.modele_m2_brut(&chemin).is_none() {
        match repli(&chemin).filter(|r| cache.modele_m2_brut(r).is_some()) {
            Some(r) => chemin = r,
            None => {
                warn!("[decor] scene absente des archives : {chemin}");
                return;
            }
        }
    }
    let Some((m2, octets)) = cache.modele_m2_brut(&chemin) else { return };
    let Some(charge) = cache.load_m2_model(&chemin, None, meshes, materials, images) else {
        warn!("[decor] scene illisible : {chemin}");
        return;
    };
    let cameras = lire_cameras(&octets).unwrap_or_default();
    scene.marque = m2.attachments.iter().find(|a| a.id == 0).map(|a| vers_scene(a.position));
    if scene.marque.is_none() {
        scene.marque = cameras.first().map(|c| vers_scene(c.cible_base));
    }
    scene.regard = cameras.first().map(|c| vers_scene(c.position_base));
    scene.camera = cameras.into_iter().next();

    let racine = commands.spawn((Transform::IDENTITY, Visibility::default(), Name::new(format!("decor {chemin}")))).id();
    let joints = crate::m2_anim_loader::build_joint_hierarchy(&m2);
    let anime = !joints.is_empty() && crate::m2_anim_loader::a_une_sequence_stand(&m2, &octets);
    let parties: Vec<(Handle<Mesh>, Handle<StandardMaterial>)> =
        if charge.parts.is_empty() { vec![(charge.mesh.clone(), charge.material.clone())] } else { charge.parts.clone() };
    let mut maillages = Vec::new();
    for (maillage, materiau) in parties {
        // Sans squelette, un maillage a attributs d'os ferait paniquer wgpu (TSK-290).
        let maillage = if anime { maillage } else { cache.static_variant_of(&maillage, meshes) };
        if meshes.get(&maillage).is_none_or(|m| m.count_vertices() == 0) {
            continue;
        }
        let e = commands.spawn((Mesh3d(maillage), MeshMaterial3d(materiau), Transform::from_rotation(crate::coords::zup_rotation()))).id();
        commands.entity(racine).add_child(e);
        maillages.push(e);
    }
    if anime && !maillages.is_empty() {
        let (graphe, noeuds, defaut) =
            crate::m2_anim_loader::build_animation_graph(&m2, &octets, &joints, clips, graphes, &[crate::m2_anim_loader::ANIM_STAND]);
        // L'attache 0 (sol du personnage) suit son os anime : sa position reelle est celle de
        // l'entite `attach_shield` posee sous l'os, lue a chaque image (`suivre_la_marque`).
        let marque: Vec<_> = m2.attachments.iter().filter(|a| a.id == 0).cloned().collect();
        let joueur = crate::m2_anim_loader::build_m2_skeleton_with_attachments(commands, racine, &maillages, &joints, &marque, &m2.bones, inverse_bindposes);
        if let Some(n) = noeuds.get(&crate::m2_anim_loader::ANIM_STAND).copied().or(defaut) {
            let mut p = AnimationPlayer::default();
            p.play(n).repeat();
            commands.entity(joueur).insert((AnimationGraphHandle(graphe), p));
        }
    }
    // Lumiere de la scene : le client applique `SetLighting` (table par race) ; ici une ambiance et
    // un soleil neutres, comme le decor Quest3D.
    commands.insert_resource(GlobalAmbientLight { color: Color::WHITE, brightness: 250.0, ..default() });
    let soleil = commands
        .spawn((DirectionalLight { illuminance: 4000.0, ..default() }, Transform::from_rotation(Quat::from_euler(EulerRot::XYZ, -1.0, 0.6, 0.0))))
        .id();
    commands.entity(racine).add_child(soleil);
    scene.racine = Some(racine);
    info!(
        "[decor] scene {chemin} : {} maillage(s), anime={anime}, camera={:?} (fov diagonal), marque={:?}",
        maillages.len(),
        scene.camera.as_ref().map(|c| c.fov),
        scene.marque
    );
}

/// Sortie de l'avant-jeu : la scene disparait.
pub fn retirer_la_scene(mut commands: Commands, mut scene: ResMut<SceneDAvantJeu>) {
    if let Some(r) = scene.racine.take() {
        if let Ok(mut e) = commands.get_entity(r) {
            e.despawn();
        }
    }
    *scene = SceneDAvantJeu::default();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn le_decor_se_choisit_au_lancement_origine_par_defaut() {
        assert_eq!(DecorAvantJeu::lire(&a(&["quest3d"]), None, None), Ok(DecorAvantJeu::Origine));
        assert_eq!(DecorAvantJeu::lire(&a(&["q", "--decor-avant-jeu", "quest3d"]), None, None), Ok(DecorAvantJeu::Quest3d));
        assert_eq!(DecorAvantJeu::lire(&a(&["q", "--decor-avant-jeu=origine"]), Some("quest3d"), None), Ok(DecorAvantJeu::Origine));
        assert_eq!(DecorAvantJeu::lire(&a(&["q"]), Some("quest3d"), Some("origine")), Ok(DecorAvantJeu::Quest3d));
        assert_eq!(DecorAvantJeu::lire(&a(&["q"]), None, Some("quest3d")), Ok(DecorAvantJeu::Quest3d));
        assert!(DecorAvantJeu::lire(&a(&["q", "--decor-avant-jeu", "bleu"]), None, None).is_err());
        assert!(DecorAvantJeu::lire(&a(&["q", "--decor-avant-jeu"]), None, None).is_err());
    }

    #[test]
    fn chaque_ecran_a_sa_scene_et_gnome_troll_ont_un_repli() {
        assert!(scene_voulue("login", None, None, None).unwrap().contains("UI_MainMenu_Northrend"));
        assert_eq!(scene_voulue("login", Some("x.m2".into()), None, None).as_deref(), Some("x.m2"));
        assert_eq!(scene_voulue("charselect", None, Some("s.m2".into()), Some("c.m2".into())).as_deref(), Some("s.m2"));
        assert_eq!(scene_voulue("charcreate", None, Some("s.m2".into()), Some("c.m2".into())).as_deref(), Some("c.m2"));
        assert_eq!(scene_voulue("", None, Some("s.m2".into()), None), None);
        assert_eq!(repli(r"Interface\Glues\Models\UI_Gnome\UI_Gnome.m2").as_deref(), Some(r"Interface\Glues\Models\UI_Dwarf\UI_Dwarf.m2"));
        assert_eq!(repli(r"Interface\Glues\Models\UI_Troll\UI_Troll.m2").as_deref(), Some(r"Interface\Glues\Models\UI_Orc\UI_Orc.m2"));
        assert_eq!(repli("UI_Human"), None);
    }

    #[test]
    fn le_champ_de_vision_diagonal_devient_vertical() {
        assert!((fov_vertical(1.0, 0.0) - 1.0).abs() < 1e-6);
        assert!((fov_vertical(1.0, 16.0 / 9.0) - 1.0 / (1.0f32 + (16.0f32 / 9.0).powi(2)).sqrt()).abs() < 1e-6);
        assert!(fov_vertical(1.0, 16.0 / 9.0) < fov_vertical(1.0, 4.0 / 3.0));
    }

    #[test]
    fn le_repere_m2_passe_en_y_haut() {
        let p = vers_scene([1.0, 2.0, 3.0]);
        assert!((p - Vec3::new(1.0, 3.0, -2.0)).length() < 1e-5, "{p:?}");
    }
}

/// TSK-1031 (diagnostic) : par batch d'une scene, mode de fusion, texture, et premiere valeur des
/// pistes de couleur et de transparence (non lues par le chargeur). `cargo test --bin quest3d sonde_scene -- --ignored --nocapture`.
#[cfg(test)]
mod sonde {
    use quest3d_formats::m2::{M2Model, M2Skin};
    use quest3d_mpq::MpqSet;

    fn u32a(d: &[u8], o: usize) -> u32 {
        u32::from_le_bytes(d[o..o + 4].try_into().unwrap())
    }
    /// Premiere valeur de la premiere sequence d'une piste M2 (ou None), `taille` octets par valeur.
    fn premiere(d: &[u8], o: usize, taille: usize) -> Option<(usize, Vec<u8>)> {
        let (n_val, o_val) = (u32a(d, o + 12) as usize, u32a(d, o + 16) as usize);
        if n_val == 0 {
            return None;
        }
        let (n, ov) = (u32a(d, o_val) as usize, u32a(d, o_val + 4) as usize);
        (n > 0).then(|| (n, d[ov..ov + taille].to_vec()))
    }

    #[test]
    #[ignore]
    fn sonde_scene() {
        let data = quest3d_mpq::chemin_du_client_de_test();
        let mpq = MpqSet::open(data, &[quest3d_mpq::chemin_enus_du_client_de_test()]).expect("mpq");
        // TSK-1179 : QUEST3D_SONDE_M2 remplace la liste (un chemin M2 du client).
        let autre = quest3d_plateforme::env::var("QUEST3D_SONDE_M2").ok();
        let chemins: Vec<&str> = match &autre {
            Some(c) => vec![c.as_str()],
            None => vec![r"Interface\Glues\Models\UI_MainMenu_Northrend\UI_MainMenu_Northrend.m2", r"Interface\Glues\Models\UI_Human\UI_Human.m2"],
        };
        for chemin in chemins {
            let d = mpq.read(chemin).expect("m2");
            let m2 = M2Model::parse(&d).expect("parse");
            let skin = M2Skin::parse(&mpq.read(&chemin.replace(".m2", "00.skin")).expect("skin")).expect("skin");
            let (n_col, o_col) = (u32a(&d, 72) as usize, u32a(&d, 76) as usize);
            let (n_tw, o_tw) = (u32a(&d, 88) as usize, u32a(&d, 92) as usize);
            println!("== {chemin} : {} batches, {n_col} couleurs, {n_tw} transparences", skin.batches.len());
            for (i, b) in skin.batches.iter().enumerate() {
                let rf = m2.render_flags.get(b.material_index as usize);
                let tex = m2.texture_lookup_table.get(b.texture_combo_index as usize).and_then(|&t| m2.textures.get(t as usize));
                let col = (b.color_index != 0xFFFF && (b.color_index as usize) < n_col).then(|| {
                    let o = o_col + b.color_index as usize * 40;
                    let rgb = premiere(&d, o, 12).map(|(n, v)| (n, [f32::from_le_bytes(v[0..4].try_into().unwrap()), f32::from_le_bytes(v[4..8].try_into().unwrap()), f32::from_le_bytes(v[8..12].try_into().unwrap())]));
                    let a = premiere(&d, o + 20, 2).map(|(n, v)| (n, i16::from_le_bytes([v[0], v[1]]) as f32 / 32767.0));
                    (rgb, a)
                });
                let tw = m2.transparency_lookup.get(b.texture_weight_combo_index as usize).filter(|&&t| (t as usize) < n_tw).map(|&t| {
                    premiere(&d, o_tw + t as usize * 20, 2).map(|(n, v)| (n, i16::from_le_bytes([v[0], v[1]]) as f32 / 32767.0))
                });
                let sm = skin.submeshes.get(b.skin_section_index as usize);
                println!(
                    "b{i:02} mode={:?} tex={:?} type={:?} sommets={:?} couleur={col:?} poids={tw:?} coord={:?}",
                    rf.map(|r| r.mode()),
                    tex.map(|t| t.filename.as_str()),
                    tex.map(|t| t.texture_type),
                    sm.map(|s| s.vertex_count),
                    // TSK-1141 : 0xFFFF = coordonnees d'environnement (sphere map), 0/1 = UV0/UV1.
                    m2.texture_units.get(b.texture_coord_combo_index as usize)
                );
            }
        }
    }
}

#[cfg(test)]
mod sonde_cameras {
    use quest3d_formats::m2::M2Model;
    use quest3d_formats::m2_camera::lire_cameras;
    use quest3d_mpq::MpqSet;

    /// TSK-1031 (diagnostic) : camera et attaches de chaque scene. `-- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn sonde_cameras_des_scenes() {
        let mpq = MpqSet::open(quest3d_mpq::chemin_du_client_de_test(), &[quest3d_mpq::chemin_enus_du_client_de_test()]).expect("mpq");
        for n in ["Human", "Orc", "Tauren", "NightElf", "DeathKnight", "Scourge"] {
            let chemin = format!(r"Interface\Glues\Models\UI_{n}\UI_{n}.m2");
            let d = mpq.read(&chemin).expect("m2");
            let m2 = M2Model::parse(&d).expect("parse");
            let cams = lire_cameras(&d).unwrap();
            let c = &cams[0];
            let att: Vec<_> = m2.attachments.iter().map(|a| (a.id, a.bone, a.position)).collect();
            println!("{n}: {} cameras type={} fov={} base_pos={:?} base_cible={:?} cles_pos={} premiere={:?} a(0)={:?} attaches={att:?} rayon={}",
                cams.len(), c.type_, c.fov, c.position_base, c.cible_base, c.position.cles.len(), c.position.cles.first().map(|k| k.valeur), c.a(0), m2.bounding_sphere_radius);
        }
    }
}

#[cfg(test)]
mod tests_tsk1449 {
    use super::*;

    /// TSK-1449 : un modele deux fois plus grand recoit une echelle deux fois plus petite ; la part de l'ecran est la
    /// meme quelle que soit la race ; sans mesure, rien ne change.
    #[test]
    fn la_part_de_l_ecran_ne_depend_pas_de_la_race() {
        let fov = 0.8;
        let (humain, tauren) = (echelle_a_l_ecran(1.9, 6.0, fov), echelle_a_l_ecran(3.0, 6.0, fov));
        assert!((humain * 1.9 - tauren * 3.0).abs() < 1e-4, "meme hauteur a l'ecran");
        let part = humain * 1.9 / (2.0 * 6.0 * (fov / 2.0).tan());
        assert!((part - PART_DE_L_ECRAN).abs() < 1e-4);
        assert_eq!(echelle_a_l_ecran(0.0, 6.0, fov), 1.0);
        assert_eq!(echelle_a_l_ecran(1.9, 0.0, fov), 1.0);
    }
}

#[cfg(test)]
mod tests_tsk1433 {
    use super::*;
    use quest3d_formats::m2::M2Model;

    /// TSK-1433 : sur chaque scene `UI_<race>` du client, la camera est celle du M2, fixe dans le temps, au-dessus
    /// du sol du personnage (attache 0) et tournee vers sa cible ; le garde-fou ne la deplace pas.
    #[test]
    fn la_camera_de_chaque_scene_est_fixe_et_au_dessus_du_sol() {
        let Ok(mpq) = quest3d_mpq::MpqSet::open(quest3d_mpq::chemin_du_client_de_test(), &[quest3d_mpq::chemin_enus_du_client_de_test()]) else {
            eprintln!("client absent : test neutre");
            return;
        };
        let mut vues = 0;
        for n in ["Human", "Dwarf", "NightElf", "Gnome", "Draenei", "Orc", "Scourge", "Tauren", "Troll", "BloodElf", "DeathKnight"] {
            let Some(d) = mpq.read(&format!(r"Interface\Glues\Models\UI_{n}\UI_{n}.m2")) else { continue };
            let m2 = M2Model::parse(&d).expect("m2");
            let cam = lire_cameras(&d).expect("cameras").into_iter().next().expect("camera 0");
            let marque = m2.attachments.iter().find(|a| a.id == 0).map(|a| vers_scene(a.position)).expect("attache 0");
            let (p0, c0) = camera_de_scene(&cam, 0, Some(marque));
            assert_eq!((p0, c0), (vers_scene(cam.position_base), vers_scene(cam.cible_base)), "{n} : camera d'origine");
            assert!(p0.y > marque.y + CAMERA_AU_DESSUS_DU_SOL, "{n} : camera a {p0:?}, sol a {marque:?}");
            for t in [500, 5_000, cam.duree_ms() / 2, cam.duree_ms()] {
                let (p, c) = camera_de_scene(&cam, t, Some(marque));
                assert!((p - p0).length() < 0.01 && (c - c0).length() < 0.01, "{n} : la camera bouge a {t} ms");
            }
            vues += 1;
        }
        assert_eq!(vues, 11);
        // Une camera sous le sol est relevee.
        let basse = CameraM2 { position_base: [0.0, 0.0, -2.0], ..cam_vide() };
        assert!((camera_de_scene(&basse, 0, Some(Vec3::ZERO)).0.y - CAMERA_AU_DESSUS_DU_SOL).abs() < 1e-6);
    }

    fn cam_vide() -> CameraM2 {
        CameraM2 {
            type_: -1,
            fov: 1.0,
            plan_lointain: 100.0,
            plan_proche: 0.1,
            position_base: [0.0; 3],
            cible_base: [1.0, 0.0, 0.0],
            position: Default::default(),
            cible: Default::default(),
            roulis: Default::default(),
        }
    }
}
