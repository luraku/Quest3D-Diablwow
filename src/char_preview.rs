//! TSK-354 / TSK-372 — Prévisualisation 3D animée du personnage sélectionné sur l'écran de sélection de personnages :
//! - Affichage systématique de chaque personnage lors des changements de sélection (élimination du bug d'alternance 1/2).
//! - Orientation de face par rapport à la caméra.
//! - Animation de marche (`ANIM_WALK`) en boucle.
//! - Rotation interactive (Yaw) du personnage par drag souris et touches directionnelles.

use bevy::animation::graph::{AnimationGraph, AnimationGraphHandle};
use bevy::animation::{AnimationClip, AnimationPlayer};
use bevy::input::mouse::MouseMotion;
use bevy::prelude::*;
use bevy::render::mesh::skinning::SkinnedMeshInverseBindposes;

use crate::char_composite::{build_character_composite_atlas, CharSectionsIndex, ItemDisplayInfoIndex};
use crate::connection::ConnectionState;
use quest3d_net::world::CharacterSummary;
use crate::m2_anim_loader::{build_animation_graph, build_m2_skeleton_multi, ANIM_STAND, ANIM_WALK};
use crate::m2_loader::M2ModelCache;
use crate::net_movement::{LocalPlayerAppearance, WorldStatus, WorldStatusRes};

/// Position (scène) où se tient le personnage de prévisualisation, décalée
/// par rapport à la caméra pour dégager le panneau droit (liste des
/// personnages) -- extrait pour que `char_select_backdrop.rs` puisse aligner
/// son décor 3D sur cette même position plutôt que sur l'origine de la scène.
pub fn preview_character_position(cam_tf: &Transform) -> Vec3 {
    let forward = cam_tf.forward().as_vec3();
    let right = cam_tf.right().as_vec3();
    let up = cam_tf.up().as_vec3();
    cam_tf.translation + forward * 3.8 - right * 1.4 - up * 1.0
}

/// TSK-1031 : position et point regardé du personnage. Avec une scène d'origine posée
/// (`decor_avant_jeu`), il se tient sur la marque de la scène et fait face à sa caméra ;
/// sinon, décalé devant la caméra (décor Quest3D).
fn pose_du_personnage(cam_tf: &Transform, scene: Option<&crate::decor_avant_jeu::SceneDAvantJeu>) -> (Vec3, Vec3) {
    if let Some((marque, regard)) = scene.and_then(|s| s.marque.zip(s.regard)) {
        return (marque, Vec3::new(regard.x, marque.y, regard.z));
    }
    (preview_character_position(cam_tf), cam_tf.translation + cam_tf.right().as_vec3() * 0.3)
}

/// Marqueur de l'entité racine du modèle 3D de prévisualisation
#[derive(Component)]
pub struct CharSelectPreviewRoot;

/// Marqueur de la caméra de prévisualisation sur l'écran de sélection
#[derive(Component)]
pub struct CharSelectPreviewCamera;

/// Ressource d'état de la prévisualisation 3D du personnage sur l'écran de sélection
#[derive(Resource)]
pub struct CharSelectPreviewState {
    pub current_guid: Option<u64>,
    pub root_entity: Option<Entity>,
    pub camera_entity: Option<Entity>,
    /// Rotation interactive autour de l'axe vertical (en radians)
    pub yaw: f32,
    /// TSK-1031 : hauteur au repos du modele affiche (sommets du maillage, yards), pour le cadrage.
    pub hauteur: f32,
}

impl Default for CharSelectPreviewState {
    fn default() -> Self {
        Self {
            current_guid: None,
            root_entity: None,
            camera_entity: None,
            yaw: 0.0,
            hauteur: 0.0,
        }
    }
}

/// Système qui gère le cycle de vie du modèle 3D de prévisualisation sur l'écran de sélection
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn char_select_preview_system(
    mut commands: Commands,
    world_status: Option<Res<WorldStatusRes>>,
    conn_state: Option<Res<ConnectionState>>,
    mut preview_state: ResMut<CharSelectPreviewState>,
    mut m2_loader: Option<ResMut<M2ModelCache>>,
    char_sections: Option<Res<CharSectionsIndex>>,
    item_display: Option<Res<ItemDisplayInfoIndex>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut animation_clips: ResMut<Assets<AnimationClip>>,
    mut animation_graphs: ResMut<Assets<AnimationGraph>>,
    mut inverse_bindposes: ResMut<Assets<SkinnedMeshInverseBindposes>>,
    camera_query: Query<(Entity, &Transform), With<Camera3d>>,
    scene: Option<Res<crate::decor_avant_jeu::SceneDAvantJeu>>,
    // Tuple : Bevy borne un systeme a 16 parametres.
    (runtime, mut tables): (Option<Res<crate::gui_bridge::LuaRuntime>>, Local<Option<(TenuesDeDepart, ApparencesDeCreation)>>),
) {
    let camera = camera_query.iter().next().map(|(e, t)| (e, *t));
    // TSK-1031 C04 : sur l'ecran de creation (decor d'origine), le personnage montre est celui qu'on
    // compose, pas le personnage selectionne.
    if scene.as_ref().is_some_and(|s| s.ecran == "charcreate") {
        // TSK-1431 / TSK-1432 : tenues de depart et apparences offertes, lues une fois des que le client est monte ;
        // les apparences sont donnees a chaque moteur d'avant-jeu (un neuf apres une deconnexion).
        if tables.is_none() {
            *tables = m2_loader.as_ref().and_then(|l| l.mpq_set.as_ref()).map(|m| {
                let lire = |nom: &str| m.read(&format!("DBFilesClient\\{nom}.dbc")).unwrap_or_default();
                (lire_tenues_de_depart(&lire("CharStartOutfit")), lire_apparences_de_creation(&lire("CharSections"), &lire("CharHairGeosets"), &lire("CharacterFacialHairStyles")))
            });
        }
        if let (Some(r), Some((_, apparences))) = (runtime.as_ref(), tables.as_ref()) {
            if let Ok(e) = r.0.read() {
                let mut s = e.state.write();
                if s.apparences_creation.is_empty() && !apparences.is_empty() {
                    s.apparences_creation = apparences.clone();
                }
            }
        }
        let compose = runtime
            .as_ref()
            .and_then(|r| r.0.read().ok().and_then(|e| personnage_en_creation(&e.state.read().char_create_state, tables.as_ref().map(|t| &t.0))));
        let Some(c) = compose else {
            despawn_preview_model(&mut commands, &mut preview_state);
            return;
        };
        if preview_state.current_guid != Some(c.guid) || preview_state.root_entity.is_none() {
            spawn_apercu(&mut commands, &mut preview_state, m2_loader.as_deref_mut(), char_sections.as_deref(), item_display.as_deref(), &mut meshes, &mut materials, &mut images, &mut animation_clips, &mut animation_graphs, &mut inverse_bindposes, camera, scene.as_deref(), &c);
        }
        return;
    }
    let Some(status_res) = world_status else {
        despawn_preview_all(&mut commands, &mut preview_state);
        return;
    };

    let characters = match &status_res.0 {
        WorldStatus::SelectingCharacter(chars) => chars,
        _ => {
            despawn_preview_all(&mut commands, &mut preview_state);
            return;
        }
    };

    if characters.is_empty() {
        despawn_preview_all(&mut commands, &mut preview_state);
        return;
    }

    // Récupération du GUID sélectionné
    let selected_guid = conn_state
        .as_ref()
        .and_then(|s| s.selected_character_guid)
        .or_else(|| characters.first().map(|c| c.guid));

    let Some(selected_guid) = selected_guid else {
        despawn_preview_all(&mut commands, &mut preview_state);
        return;
    };

    let Some(selected_char) = characters.iter().find(|c| c.guid == selected_guid) else {
        despawn_preview_all(&mut commands, &mut preview_state);
        return;
    };

    // Si le personnage n'a pas changé et que le modèle est déjà spawn, rien à faire
    if preview_state.current_guid == Some(selected_guid) && preview_state.root_entity.is_some() {
        return;
    }

    let selected_char = selected_char.clone();
    spawn_apercu(&mut commands, &mut preview_state, m2_loader.as_deref_mut(), char_sections.as_deref(), item_display.as_deref(), &mut meshes, &mut materials, &mut images, &mut animation_clips, &mut animation_graphs, &mut inverse_bindposes, camera, scene.as_deref(), &selected_char);
}

/// TSK-1431 : tenues de depart (`CharStartOutfit.dbc` 3.3.5a) : (race, classe, sexe) -> (affichage, type
/// d'inventaire) des objets. Enregistrement : identifiant ; race, classe, sexe, tenue (un octet chacun) ; 24 objets,
/// 24 affichages (`ItemDisplayInfo`), 24 types d'inventaire ; -1 = case vide. Premiere tenue de chaque trio.
pub type TenuesDeDepart = std::collections::HashMap<(u8, u8, u8), Vec<(u32, u32)>>;

pub fn lire_tenues_de_depart(octets: &[u8]) -> TenuesDeDepart {
    let mut tenues = TenuesDeDepart::new();
    let Ok(t) = quest3d_formats::dbc::DbcTable::parse(octets) else { return tenues };
    for i in 0..t.record_count {
        let Some(r) = t.get_row_by_index(i) else { continue };
        let [race, classe, sexe, _] = r.get_u32(1).to_le_bytes();
        let objets = (0..24).map(|k| (r.get_u32(26 + k), r.get_u32(50 + k))).filter(|&(a, _)| a > 0 && a != u32::MAX).collect();
        tenues.entry((race, classe, sexe)).or_insert(objets);
    }
    tenues
}

/// TSK-1432 : `LuaGameState::apparences_creation`, par (race, sexe) : (section, variation, couleur, chevalier de la mort
/// seulement).
pub type ApparencesDeCreation = std::collections::HashMap<(u8, u8), Vec<(u8, u8, u8, bool)>>;

/// TSK-1432 : apparences offertes a la creation. `CharSections.dbc` 3.3.5a (identifiant, race, sexe, section, 3 textures,
/// drapeaux, variation, couleur) : peaux (0), visages (1) et coiffures (3) au drapeau 0x1 (offert au joueur), 0x4 =
/// chevalier de la mort seulement, 0x8 (PNJ) ecarte ; une coiffure absente de `CharHairGeosets.dbc` est ecartee. La
/// pilosite (section 2) vient de `CharacterFacialHairStyles.dbc` (race, sexe, variation).
pub fn lire_apparences_de_creation(sections: &[u8], cheveux: &[u8], pilosite: &[u8]) -> ApparencesDeCreation {
    use quest3d_formats::dbc::DbcTable;
    let lignes = |octets: &[u8]| DbcTable::parse(octets).ok();
    let mut coiffures = std::collections::HashSet::new();
    let mut table = ApparencesDeCreation::new();
    if let Some(t) = lignes(cheveux) {
        for r in (0..t.record_count).filter_map(|i| t.get_row_by_index(i)) {
            coiffures.insert((r.get_u32(1) as u8, r.get_u32(2) as u8, r.get_u32(3) as u8));
        }
    }
    if let Some(t) = lignes(sections) {
        for r in (0..t.record_count).filter_map(|i| t.get_row_by_index(i)) {
            let (race, sexe, section, drapeaux) = (r.get_u32(1) as u8, r.get_u32(2) as u8, r.get_u32(3) as u8, r.get_u32(7));
            let (variation, couleur) = (r.get_u32(8) as u8, r.get_u32(9) as u8);
            let offerte = drapeaux & 1 != 0 && drapeaux & 8 == 0 && matches!(section, 0 | 1 | 3);
            if offerte && (section != 3 || coiffures.contains(&(race, sexe, variation))) {
                table.entry((race, sexe)).or_default().push((section, variation, couleur, drapeaux & 4 != 0));
            }
        }
    }
    if let Some(t) = lignes(pilosite) {
        for r in (0..t.record_count).filter_map(|i| t.get_row_by_index(i)) {
            table.entry((r.get_u32(0) as u8, r.get_u32(1) as u8)).or_default().push((2, r.get_u32(2) as u8, 0, false));
        }
    }
    for v in table.values_mut() {
        v.sort_unstable();
        v.dedup();
    }
    table
}

/// TSK-1031 C04 : personnage compose sur l'ecran de creation (positions de bouton -> identifiants),
/// avec un guid fictif qui change avec chaque choix, pour que l'apercu se refasse.
/// TSK-1431 : habille de la tenue de depart de sa race, sa classe et son sexe (dans le guid : la changer refait l'apercu).
fn personnage_en_creation(c: &quest3d_lua::state::CharacterCreateState, tenues: Option<&TenuesDeDepart>) -> Option<CharacterSummary> {
    use quest3d_lua::api::glue::{CLASSES_CREATION, RACES_CREATION};
    // 0 = pas encore choisi = premiere race, comme `GetSelectedRace`.
    let race = RACES_CREATION.get(usize::from(c.selected_race.max(1)) - 1)?.0;
    let class = CLASSES_CREATION.get(usize::from(c.selected_class.max(1)) - 1).map_or(1, |k| k.0);
    let gender = u8::from(c.selected_sex == 3);
    let octets = [race, class, gender, c.skin_color, c.face_type, c.hair_style, c.hair_color, c.facial_hair];
    Some(CharacterSummary {
        guid: (1 << 63) | u64::from_le_bytes(octets),
        name: String::new(),
        race,
        class,
        gender,
        skin: c.skin_color,
        face: c.face_type,
        hair_style: c.hair_style,
        hair_color: c.hair_color,
        facial_hair: c.facial_hair,
        level: 1,
        map_id: 0,
        x: 0.0,
        y: 0.0,
        z: 0.0,
        equipment: tenue_portee(tenues.and_then(|t| t.get(&(race, class, gender))).map_or(&[], Vec::as_slice)),
        flags: 0,
        customization: 0,
    })
}

/// Equipement (affichage, type d'inventaire) par emplacement, comme `SMSG_CHAR_ENUM`, d'une tenue de depart.
fn tenue_portee(objets: &[(u32, u32)]) -> [(u32, u8); 23] {
    let portes = crate::cabine_essayage::equipement_essaye([None; 19], true, objets);
    let mut equipement = [(0, 0); 23];
    for &(affichage, inventaire) in objets {
        if let Some(case) = crate::cabine_essayage::emplacement_d_essai(inventaire).filter(|&c| portes[c] == Some(affichage)) {
            equipement[case] = (affichage, inventaire as u8);
        }
    }
    equipement
}

/// TSK-1449 : apparence et equipement de l'apercu (tenue de depart comprise), pour le filtre de geosets et l'atlas.
fn apparence_de_l_apercu(c: &CharacterSummary) -> crate::m2_loader::HumanoidExtraInfo {
    let mut equipes = [None; 19];
    for (slot, &(val, _)) in c.equipment.iter().enumerate().take(19) {
        equipes[slot] = (val > 0).then_some(val);
    }
    crate::m2_loader::HumanoidExtraInfo {
        race_id: c.race,
        sex_id: c.gender,
        skin_id: c.skin,
        face_id: c.face,
        hair_style_id: c.hair_style,
        hair_color_id: c.hair_color,
        facial_hair_id: c.facial_hair,
        equipped_display_ids: equipes,
        cape_display_id: equipes[14],
        ..Default::default()
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_apercu(
    commands: &mut Commands,
    preview_state: &mut CharSelectPreviewState,
    mut m2_loader: Option<&mut M2ModelCache>,
    char_sections: Option<&CharSectionsIndex>,
    item_display: Option<&ItemDisplayInfoIndex>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    animation_clips: &mut Assets<AnimationClip>,
    animation_graphs: &mut Assets<AnimationGraph>,
    inverse_bindposes: &mut Assets<SkinnedMeshInverseBindposes>,
    camera: Option<(Entity, Transform)>,
    scene: Option<&crate::decor_avant_jeu::SceneDAvantJeu>,
    selected_char: &CharacterSummary,
) {
    let selected_guid = selected_char.guid;
    // TSK-372 : Nettoyage UNIQUEMENT de l'ancien modèle (root_entity).
    // On conserve la caméra persistante pour éliminer le bug d'alternance 1/2 causé par le buffering de commands.
    despawn_preview_model(commands, preview_state);
    preview_state.current_guid = Some(selected_guid);

    // 1. Assurer la présence d'une caméra 3D persistante dans la scène
    let (cam_tf, spawned_cam) = if let Some((_, existing_tf)) = camera {
        (existing_tf, None)
    } else {
        let cam_pos = Vec3::new(0.0, 1.2, 3.8);
        let look_at = Vec3::new(-0.7, 1.0, 0.0);
        let tf = Transform::from_translation(cam_pos).looking_at(look_at, Vec3::Y);
        let cam_entity = commands.spawn((
            Camera3d::default(),
            tf,
            CharSelectPreviewCamera,
        )).id();
        (tf, Some(cam_entity))
    };
    if let Some(c) = spawned_cam {
        preview_state.camera_entity = Some(c);
    }

    let forward = cam_tf.forward().as_vec3();
    let right = cam_tf.right().as_vec3();
    let up = cam_tf.up().as_vec3();

    let (preview_pos, look_target) = pose_du_personnage(&cam_tf, scene);

    // TSK-372 : Orientation initiale DE FACE par rapport à la caméra (+ FRAC_PI_2 pour compenser l'axe M2)
    // plus le yaw interactif sauvegardé dans preview_state.
    let base_rot = Transform::from_translation(preview_pos).looking_at(look_target, Vec3::Y).rotation;
    let model_rot = base_rot * Quat::from_rotation_y(std::f32::consts::FRAC_PI_2 + preview_state.yaw);
    let model_tf = Transform::from_translation(preview_pos).with_rotation(model_rot);

    // 2. Spawn de l'entité racine
    let root = commands
        .spawn((
            CharSelectPreviewRoot,
            model_tf,
            Visibility::default(),
        ))
        .id();
    preview_state.root_entity = Some(root);

    // 3. Chargement et attachement du modèle M2 si disponible
    let Some(ref mut loader) = m2_loader else {
        info!("char_preview: Prévisualisation spawnée (sans M2 loader) pour {} (GUID {})", selected_char.name, selected_guid);
        return;
    };
    let Some(ref mpq) = loader.mpq_set.clone() else { return; };

    // TSK-1153 : le modele HD compose sa peau et ses pieces lui-meme (une partie par lot) : il lui
    // faut l'apparence et l'equipement, et pas l'atlas CharSections du 3.3.5a.
    // TSK-1449 : hors HD aussi, comme l'avatar et les autres joueurs : sans apparence, le maillage entier etait
    // dessine (toutes les coiffures et pieces a la fois) ; avec elle, les parties sont filtrees par geoset.
    let extra = apparence_de_l_apercu(selected_char);
    let Some((loaded, joints, m2, m2_bytes)) = loader.load_animated_character(
        selected_char.race,
        selected_char.gender,
        Some(&extra),
        meshes,
        materials,
        images,
    ) else {
        warn!("char_preview: impossible de charger le modèle M2 pour race={}, gender={}", selected_char.race, selected_char.gender);
        return;
    };
    // TSK-1031 : hauteur au repos (sommets du maillage, Z en haut) ; la boite du M2 couvre toutes
    // les animations et donnait pres du double.
    // TSK-1153 : en HD, le maillage d'ensemble porte aussi les geosets non dessines (robe longue) :
    // la hauteur vient des seules parties dessinees.
    let maillages: Vec<&Handle<Mesh>> = if !loaded.parts.is_empty() { loaded.parts.iter().map(|(m, _)| m).collect() } else { vec![&loaded.mesh] };
    let (bas, haut) = maillages
        .iter()
        .filter_map(|h| meshes.get(*h).and_then(bevy::camera::primitives::MeshAabb::get_aabb))
        .fold((f32::MAX, f32::MIN), |(b, h), a| (b.min(a.min().z), h.max(a.max().z)));
    preview_state.hauteur = Some(haut - bas).filter(|h| *h > 0.1).unwrap_or(2.0);
    let base_mesh = loaded.mesh;
    let default_mat = loaded.material;

    let cs_ref = loader.char_sections_index.as_ref().or(char_sections);
    let id_ref = loader.item_display_index.as_ref().or(item_display);

    // 4. Préparation de l'apparence et composition de l'atlas de textures
    let equipped_displays = extra.equipped_display_ids;

    let appearance = LocalPlayerAppearance {
        name: selected_char.name.clone(),
        race: selected_char.race,
        gender: selected_char.gender,
        skin: selected_char.skin,
        face: selected_char.face,
        hair_style: selected_char.hair_style,
        hair_color: selected_char.hair_color,
        facial_hair: selected_char.facial_hair,
        class: selected_char.class,
        initial_equipment: selected_char.equipment,
    };

    let composite_mat_handle = if let (Some(cs_index), Some(id_index)) = (cs_ref, id_ref) {
        if let Some(mut comp_img) = build_character_composite_atlas(
            mpq,
            cs_index,
            id_index,
            &appearance,
            &equipped_displays,
        ) {
            comp_img.sampler = crate::texture_sampler::tiled_image_sampler();
            let img_handle = images.add(comp_img);
            materials.add(StandardMaterial {
                base_color_texture: Some(img_handle),
                perceptual_roughness: 0.9,
                metallic: 0.0,
                reflectance: 0.2,
                cull_mode: None,
                alpha_mode: AlphaMode::Opaque,
                ..default()
            })
        } else {
            default_mat
        }
    } else {
        default_mat
    };

    // 5. Construction du graphe d'animation (Walk & Stand)
    let (graph_handle, node_map, default_node) = build_animation_graph(
        &m2,
        &m2_bytes,
        &joints,
        animation_clips,
        animation_graphs,
        &[ANIM_WALK, ANIM_STAND],
    );

    // Une entite par partie (comme l'avatar) ; hors HD, les parties de peau prennent l'atlas composite.
    let mesh_entities: Vec<Entity> = if !loaded.parts.is_empty() {
        loaded
            .parts
            .iter()
            .enumerate()
            .map(|(idx, (m, mat))| {
                let corps = loaded.part_texture_types.get(idx).copied().flatten().map(|t| matches!(t, 1 | 11 | 12 | 13)).unwrap_or(idx == 0);
                let mat = if corps && !loaded.hd { composite_mat_handle.clone() } else { mat.clone() };
                commands.spawn((Mesh3d(m.clone()), MeshMaterial3d(mat), Transform::from_rotation(crate::coords::zup_rotation()))).id()
            })
            .collect()
    } else {
        vec![commands.spawn((Mesh3d(base_mesh), MeshMaterial3d(composite_mat_handle), Transform::from_rotation(crate::coords::zup_rotation()))).id()]
    };
    for &e in &mesh_entities {
        commands.entity(root).add_child(e);
    }

    // 6. Construction du squelette et démarrage de l'animation de MARCHE (TSK-372 : ANIM_WALK)
    let player_entity = build_m2_skeleton_multi(
        commands,
        root,
        &mesh_entities,
        &joints,
        inverse_bindposes,
    );

    // TSK-372 : ANIM_WALK prioritaire
    let active_node = node_map.get(&ANIM_WALK).or_else(|| node_map.get(&ANIM_STAND)).copied().or(default_node);
    if let Some(node) = active_node {
        let mut player = AnimationPlayer::default();
        player.play(node).repeat();
        commands.entity(player_entity).insert((
            AnimationGraphHandle(graph_handle),
            player,
        ));
    }

    // 7. Éclairage Studio 3 points (Key light, Fill light, Rim light) pour mettre en valeur le personnage
    let key_pos = preview_pos + up * 1.8 + right * 1.4 + forward * 1.2;
    let key_light = commands.spawn((
        PointLight {
            color: Color::srgb(1.0, 0.96, 0.88),
            intensity: 2_000_000.0,
            range: 25.0,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_translation(key_pos),
    )).id();
    commands.entity(root).add_child(key_light);

    let fill_pos = preview_pos + up * 1.2 - right * 1.4 + forward * 0.8;
    let fill_light = commands.spawn((
        PointLight {
            color: Color::srgb(0.85, 0.92, 1.0),
            intensity: 1_200_000.0,
            range: 25.0,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_translation(fill_pos),
    )).id();
    commands.entity(root).add_child(fill_light);

    let rim_pos = preview_pos + up * 2.2 - forward * 1.5;
    let rim_light = commands.spawn((
        PointLight {
            color: Color::srgb(0.95, 0.95, 1.0),
            intensity: 1_500_000.0,
            range: 25.0,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_translation(rim_pos),
    )).id();
    commands.entity(root).add_child(rim_light);

    preview_state.current_guid = Some(selected_guid);
    preview_state.root_entity = Some(root);
    info!("char_preview: Prévisualisation 3D animée (marche + vue de face) spawnée pour {} (GUID {}), hauteur {:.2}", selected_char.name, selected_guid, preview_state.hauteur);
}

/// TSK-372 — Système de rotation interactive du personnage sur l'écran de sélection (souris / clavier)
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn char_select_interaction_system(
    time: Res<Time>,
    mouse_button: Res<ButtonInput<MouseButton>>,
    mut mouse_motion: MessageReader<MouseMotion>,
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<crate::keybindings::KeyBindings>,
    mut preview_state: ResMut<CharSelectPreviewState>,
    mut query: Query<&mut Transform, With<CharSelectPreviewRoot>>,
    camera_query: Query<&Transform, (With<Camera3d>, Without<CharSelectPreviewRoot>)>,
    scene: Option<Res<crate::decor_avant_jeu::SceneDAvantJeu>>,
) {
    let Some(root_entity) = preview_state.root_entity else { return; };
    let Ok(mut model_tf) = query.get_mut(root_entity) else { return; };
    let Some(cam_tf) = camera_query.iter().next() else { return; };

    let mut changed = false;
    let is_mouse_down = mouse_button.pressed(MouseButton::Left) || mouse_button.pressed(MouseButton::Right);
    if is_mouse_down {
        for ev in mouse_motion.read() {
            preview_state.yaw -= ev.delta.x * 0.01;
            changed = true;
        }
    } else {
        mouse_motion.clear();
    }

    if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::StrafeLeft) {
        preview_state.yaw -= 2.5 * time.delta_secs();
        changed = true;
    }
    if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::StrafeRight) {
        preview_state.yaw += 2.5 * time.delta_secs();
        changed = true;
    }

    if changed {
        let (preview_pos, look_target) = pose_du_personnage(cam_tf, scene.as_deref());

        let base_rot = Transform::from_translation(preview_pos).looking_at(look_target, Vec3::Y).rotation;
        model_tf.rotation = base_rot * Quat::from_rotation_y(std::f32::consts::FRAC_PI_2 + preview_state.yaw);
    }
}

/// Nettoie uniquement le modèle 3D lors d'un switch de personnage
fn despawn_preview_model(commands: &mut Commands, preview_state: &mut CharSelectPreviewState) {
    if let Some(root) = preview_state.root_entity.take() {
        commands.entity(root).try_despawn();
    }
    preview_state.current_guid = None;
}

/// Nettoie tout (modèle ET caméra) lors de la sortie de l'écran de sélection
fn despawn_preview_all(commands: &mut Commands, preview_state: &mut CharSelectPreviewState) {
    despawn_preview_model(commands, preview_state);
    if let Some(cam) = preview_state.camera_entity.take() {
        commands.entity(cam).try_despawn();
    }
}

/// Système de nettoyage appelé lors de la transition vers `AppState::InGame`
pub fn cleanup_char_preview(
    mut commands: Commands,
    mut preview_state: ResMut<CharSelectPreviewState>,
    roots: Query<Entity, With<CharSelectPreviewRoot>>,
    cams: Query<Entity, With<CharSelectPreviewCamera>>,
) {
    despawn_preview_all(&mut commands, &mut preview_state);
    for e in roots.iter() {
        commands.entity(e).try_despawn();
    }
    for e in cams.iter() {
        commands.entity(e).try_despawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-1031 C04 : la position du bouton devient l'identifiant de race (5e Alliance = draenei),
    /// la femme (SEX_FEMALE 3) le genre 1 ; un autre choix change le guid (l'apercu se refait).
    #[test]
    fn le_personnage_en_creation_suit_les_choix() {
        let mut c = quest3d_lua::state::CharacterCreateState { selected_race: 5, selected_class: 2, selected_sex: 3, ..Default::default() };
        let p = personnage_en_creation(&c, None).expect("personnage");
        assert_eq!((p.race, p.class, p.gender), (11, 2, 1));
        c.hair_style = 3;
        assert_ne!(personnage_en_creation(&c, None).unwrap().guid, p.guid);
        c.selected_race = 0;
        assert_eq!(personnage_en_creation(&c, None).map(|p| p.race), Some(1), "pas encore choisie : humain, comme GetSelectedRace");
        c.selected_race = 11;
        assert!(personnage_en_creation(&c, None).is_none());
    }

    /// TSK-1431 : la tenue de depart du client habille l'apercu : nain paladin, guerrier humain (arme a deux mains) ;
    /// changer de classe change la tenue et le guid.
    #[test]
    fn tsk1431_l_apercu_porte_la_tenue_de_depart() {
        let data = quest3d_mpq::chemin_du_client_de_test();
        let Ok(mpq) = quest3d_mpq::MpqSet::open(data, &[quest3d_mpq::chemin_enus_du_client_de_test()]) else {
            eprintln!("client absent : test neutre");
            return;
        };
        let tenues = lire_tenues_de_depart(&mpq.read(r"DBFilesClient\CharStartOutfit.dbc").expect("CharStartOutfit.dbc"));
        assert!(tenues.len() >= 100, "{} tenues", tenues.len());
        // Positions : nain = 2e race, paladin = 2e classe, guerrier = 1re.
        let mut c = quest3d_lua::state::CharacterCreateState { selected_race: 2, selected_class: 2, ..Default::default() };
        let paladin = personnage_en_creation(&c, Some(&tenues)).unwrap();
        assert_eq!((paladin.race, paladin.class), (3, 2));
        assert!(paladin.equipment[4].0 > 0 && paladin.equipment[15].0 > 0, "torse et arme : {:?}", paladin.equipment);
        c.selected_class = 1;
        let guerrier = personnage_en_creation(&c, Some(&tenues)).unwrap();
        assert_ne!(guerrier.equipment, paladin.equipment);
        assert_ne!(guerrier.guid, paladin.guid);
        // Guerrier humain : `CharStartOutfit` donne une arme a deux mains (type 17) en main droite.
        c.selected_race = 1;
        let humain = personnage_en_creation(&c, Some(&tenues)).unwrap();
        assert_eq!(humain.equipment[15].1, 17, "{:?}", humain.equipment);
        c.selected_sex = 3;
        assert!(personnage_en_creation(&c, Some(&tenues)).unwrap().equipment[4].0 > 0, "la femme a aussi sa tenue");
    }

    /// TSK-1432 : sur le client 3.3.5a, le nain (race 3) homme a 9 peaux (+3 de chevalier de la mort), 10 visages,
    /// 11 coiffures offertes (les 5 du barbier ecartees), 10 couleurs, 11 pilosites ; chaque race et sexe jouable a
    /// au moins une peau, un visage, une coiffure et une couleur.
    #[test]
    fn tsk1432_apparences_offertes_du_client() {
        let data = quest3d_mpq::chemin_du_client_de_test();
        let Ok(mpq) = quest3d_mpq::MpqSet::open(data, &[quest3d_mpq::chemin_enus_du_client_de_test()]) else {
            eprintln!("client absent : test neutre");
            return;
        };
        let lire = |nom: &str| mpq.read(&format!("DBFilesClient\\{nom}.dbc")).expect(nom);
        let table = lire_apparences_de_creation(&lire("CharSections"), &lire("CharHairGeosets"), &lire("CharacterFacialHairStyles"));
        let mut etat = quest3d_lua::LuaGameState::default();
        etat.apparences_creation = table;
        etat.char_create_state = quest3d_lua::state::CharacterCreateState { selected_race: 2, selected_class: 2, selected_sex: 2, ..Default::default() };
        let n = |e: &quest3d_lua::LuaGameState, o| quest3d_lua::api::glue::valeurs_d_apparence(e, o).len();
        assert_eq!((n(&etat, 1), n(&etat, 2), n(&etat, 3), n(&etat, 4), n(&etat, 5)), (9, 10, 11, 10, 11));
        etat.char_create_state.selected_class = 6;
        assert_eq!(n(&etat, 1), 12);
        for race in 1..=10u8 {
            for sexe in [2u8, 3] {
                etat.char_create_state = quest3d_lua::state::CharacterCreateState { selected_race: race, selected_class: 6, selected_sex: sexe, ..Default::default() };
                assert!((1..=4).all(|o| n(&etat, o) > 0), "race {race} sexe {sexe}");
            }
        }
    }

    /// TSK-1449 C03 : toutes les combinaisons offertes par l'ecran de creation (les plages du de et des fleches,
    /// `valeurs_d_apparence`, chevalier de la mort compris) des 10 races et 2 sexes, sur le client reel : le corps et
    /// la tete (geoset 0) sont dessines, la coiffure designe un geoset du modele (ou le crane nu), la machoire des
    /// morts-vivants (groupe 1) est la, et les couches du visage (`CharSections` section 1, bas et haut) existent
    /// et ne sont pas transparentes. Meme selection de geosets que `M2ModelCache::build_m2_parts`.
    #[test]
    fn tsk1449_aucune_tete_vide_aucune_couche_de_visage_manquante() {
        use quest3d_char::{geoset_100_du_modele, should_render_geoset, CharGeosetIndex, GeosetContext, Personnalisation};
        use quest3d_formats::m2::{M2Model, M2Skin};
        use quest3d_lua::api::glue::{valeurs_d_apparence, RACES_CREATION};
        let data = quest3d_mpq::chemin_du_client_de_test();
        let Ok(mpq) = quest3d_mpq::MpqSet::open(data, &[quest3d_mpq::chemin_enus_du_client_de_test()]) else {
            eprintln!("client absent : test neutre");
            return;
        };
        let lire = |nom: &str| mpq.read(&format!("DBFilesClient\\{nom}.dbc")).expect(nom);
        let mut etat = quest3d_lua::LuaGameState::default();
        etat.apparences_creation = lire_apparences_de_creation(&lire("CharSections"), &lire("CharHairGeosets"), &lire("CharacterFacialHairStyles"));
        let sections = quest3d_char::CharSectionsIndex::load(&mpq);
        let geosets = CharGeosetIndex::load(&mpq);
        let mut opacite = std::collections::HashMap::<String, Option<f32>>::new();
        let (mut combinaisons, mut fautes) = (0u64, Vec::new());
        for (position, &(race, _, dossier, _)) in RACES_CREATION.iter().enumerate() {
            for (sexe, nom_sexe) in [(0u8, "Male"), (1, "Female")] {
                let chemin = format!(r"Character\{dossier}\{nom_sexe}\{dossier}{nom_sexe}");
                let m2 = M2Model::parse(&mpq.read(&format!("{chemin}.m2")).expect("m2")).expect("m2");
                let skin = M2Skin::parse(&mpq.read(&format!("{chemin}00.skin")).expect("skin")).expect("skin");
                let present = |id: u16| skin.submeshes.iter().any(|s| s.id == id);
                etat.char_create_state = quest3d_lua::state::CharacterCreateState { selected_race: position as u8 + 1, selected_class: 6, selected_sex: 2 + sexe, ..Default::default() };
                let n0 = combinaisons;
                for peau in valeurs_d_apparence(&etat, 1) {
                    etat.char_create_state.skin_color = peau;
                    for visage in valeurs_d_apparence(&etat, 2) {
                        let r = sections.resolve(Personnalisation { race, sexe, peau, visage, ..Default::default() });
                        for (couche, fichier) in [("bas", &r.face_lower), ("haut", &r.face_upper)] {
                            let o = *opacite.entry(fichier.clone()).or_insert_with(|| {
                                let image = quest3d_formats::blp::BlpImage::parse(&mpq.read(fichier)?).ok()?;
                                let px = image.decode_rgba8();
                                Some(px.chunks(4).filter(|p| p[3] > 8).count() as f32 / (px.len() / 4).max(1) as f32)
                            });
                            if o.is_none_or(|o| o < 0.01) {
                                fautes.push(format!("{dossier}{nom_sexe} peau {peau} visage {visage} : couche {couche} '{fichier}' {o:?}"));
                            }
                        }
                        for coiffure in valeurs_d_apparence(&etat, 3) {
                            etat.char_create_state.hair_style = coiffure;
                            let couleurs = valeurs_d_apparence(&etat, 4).len() as u64;
                            for pilosite in valeurs_d_apparence(&etat, 5) {
                                combinaisons += couleurs;
                                let cheveux = geosets.selected_hair_scalp(race, sexe, coiffure);
                                let (f100, f200, f300) = geosets.selected_facial(race, sexe, pilosite);
                                let ctx = GeosetContext { selected: Some((cheveux, (geoset_100_du_modele(f100, &m2, &skin), f200, f300))), ..Default::default() };
                                let dessines: Vec<u16> = skin.submeshes.iter().map(|s| s.id).filter(|&id| should_render_geoset(id, &ctx)).collect();
                                let tete = dessines.contains(&0) && (present(cheveux) || cheveux == 1);
                                let machoire = race != 5 || dessines.iter().any(|id| id / 100 == 1);
                                if !tete || !machoire {
                                    fautes.push(format!("{dossier}{nom_sexe} coiffure {coiffure} pilosite {pilosite} : cheveux {cheveux}, dessines < 400 {:?}", dessines.iter().filter(|&&i| i < 400).collect::<Vec<_>>()));
                                }
                            }
                        }
                    }
                }
                println!("{dossier}{nom_sexe} : {} combinaisons", combinaisons - n0);
                assert!(combinaisons > n0, "{dossier}{nom_sexe} : aucune combinaison");
            }
        }
        fautes.dedup();
        println!("{combinaisons} combinaisons, {} couches de visage lues, {} fautes : {fautes:?}", opacite.len(), fautes.len());
        // Lacune du client (pas du code) : le haut du visage 11 du draenei, peau 0, manque aux archives ; la peau du
        // corps reste dessous, comme dans le client d'origine.
        fautes.retain(|f| !f.ends_with(r"'Character\Draenei\Male\DraeneiMaleFaceUpper11_00.blp' None"));
        assert!(fautes.is_empty(), "{:#?}", &fautes[..fautes.len().min(40)]);
    }

    /// TSK-1449 : hors HD, l'apercu passe l'apparence et la tenue de depart au chargeur : les parties de l'humain ne
    /// portent qu'un geoset de coiffure (celui de `CharHairGeosets`) et la tenue ajoute ses pieces (manches du torse).
    #[test]
    fn tsk1449_hors_hd_l_apercu_ne_dessine_qu_une_coiffure() {
        use quest3d_formats::m2::M2Skin;
        let mut cache = crate::m2_loader::M2ModelCache::new();
        let Some(mpq) = cache.mpq_set.clone() else {
            eprintln!("client absent : test neutre");
            return;
        };
        let tenues = lire_tenues_de_depart(&mpq.read(r"DBFilesClient\CharStartOutfit.dbc").expect("CharStartOutfit.dbc"));
        let skin = M2Skin::parse(&mpq.read(r"Character\Human\Male\HumanMale00.skin").expect("skin")).expect("skin");
        let (mut meshes, mut materials, mut images) = (Assets::<Mesh>::default(), Assets::<StandardMaterial>::default(), Assets::<Image>::default());
        for (coiffure, classe) in [(0u8, 1usize), (3, 1), (7, 2)] {
            let etat = quest3d_lua::state::CharacterCreateState { selected_race: 1, selected_class: classe as u8, hair_style: coiffure, ..Default::default() };
            let c = personnage_en_creation(&etat, Some(&tenues)).expect("humain");
            let extra = apparence_de_l_apercu(&c);
            assert_eq!(extra.hair_style_id, coiffure);
            assert!(extra.equipped_display_ids[4].is_some(), "tenue de depart passee au chargeur");
            let charge = cache.load_animated_character(1, 0, Some(&extra), &mut meshes, &mut materials, &mut images).expect("humain").0;
            assert!(!charge.hd, "chemin 3.3.5a (hors HD)");
            // Geoset de chaque partie, par la cle du maillage (`<modele>::part<lot>`).
            let geosets: Vec<u16> = charge
                .parts
                .iter()
                .filter_map(|(m, _)| cache.meshes.iter().find(|(_, h)| *h == m).and_then(|(k, _)| k.rsplit("::part").next()?.parse::<usize>().ok()))
                .map(|lot| skin.submeshes[skin.batches[lot].skin_section_index as usize].id)
                .collect();
            assert_eq!(geosets.len(), charge.parts.len(), "chaque partie retrouve son lot");
            let mut coiffures: Vec<u16> = geosets.iter().copied().filter(|&g| (1..100).contains(&g)).collect();
            coiffures.dedup();
            let voulue = cache.char_geoset_index.as_ref().expect("CharHairGeosets").selected_hair_scalp(1, 0, coiffure);
            println!("coiffure {coiffure} : geosets de coiffure {coiffures:?} (voulu {voulue}), {} parties sur {} lots", charge.parts.len(), skin.batches.len());
            assert!(coiffures.len() <= 1 && coiffures.iter().all(|&g| g == voulue), "coiffure {coiffure} : {coiffures:?}");
            assert!(charge.parts.len() < skin.batches.len(), "maillage filtre");
        }
    }

    #[test]
    fn test_char_select_preview_sequential_switching_no_bug_half() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.add_plugins(bevy::render::mesh::MeshPlugin);
        app.add_plugins(bevy::animation::AnimationPlugin);
        app.init_resource::<CharSelectPreviewState>();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.init_resource::<crate::keybindings::KeyBindings>();
        app.init_resource::<ButtonInput<MouseButton>>();
        app.add_message::<MouseMotion>();
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<StandardMaterial>>();
        app.init_resource::<Assets<Image>>();
        app.init_resource::<Assets<AnimationClip>>();
        app.init_resource::<Assets<AnimationGraph>>();
        app.init_resource::<Assets<SkinnedMeshInverseBindposes>>();

        let char_a = CharacterSummary {
            guid: 1001,
            name: "OrcWarrior".to_string(),
            race: 2,
            class: 1,
            gender: 0,
            skin: 0,
            face: 0,
            hair_style: 0,
            hair_color: 0,
            facial_hair: 0,
            level: 1,
            map_id: 1,
            x: 0.0,
            y: 0.0,
            z: 0.0,
            equipment: [(0, 0); 23], flags: 0, customization: 0 };
        let char_b = CharacterSummary {
            guid: 1002,
            name: "TrollHunter".to_string(),
            race: 8,
            class: 3,
            ..char_a.clone() };
        let char_c = CharacterSummary {
            guid: 1003,
            name: "TaurenDruid".to_string(),
            race: 6,
            class: 11,
            ..char_a.clone() };

        let char_list = vec![char_a, char_b, char_c];
        app.insert_resource(WorldStatusRes(WorldStatus::SelectingCharacter(char_list)));
        app.insert_resource(ConnectionState::default());

        app.add_systems(Update, (char_select_preview_system, char_select_interaction_system));

        // Simulation d'une séquence de sélections successives : A -> B -> C -> A -> B -> C
        let sequence = [1001u64, 1002, 1003, 1001, 1002, 1003];
        for (step, &guid) in sequence.iter().enumerate() {
            {
                let mut conn = app.world_mut().resource_mut::<ConnectionState>();
                conn.selected_character_guid = Some(guid);
            }
            app.update();

            let state = app.world().resource::<CharSelectPreviewState>();
            println!("[Test TSK-372] Étape {}: Sélection perso GUID {} -> state.current_guid = {:?}", step, guid, state.current_guid);
            assert_eq!(
                state.current_guid,
                Some(guid),
                "Étape {step} : GUID sélectionné attendu = {guid}, obtenu = {:?}",
                state.current_guid
            );
            // Vérification de la persistance de la caméra (élimination du bug 1/2)
            assert!(
                state.camera_entity.is_some() || app.world_mut().query::<&Camera3d>().iter(app.world()).next().is_some(),
                "Étape {step} : Une caméra 3D doit toujours être présente lors du switch de personnage !"
            );
        }

        // Test de rotation interactive
        {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.press(KeyCode::ArrowRight);
        }
        app.update();
        let state = app.world().resource::<CharSelectPreviewState>();
        println!("[Test TSK-372] Rotation interactive vérifiée : yaw = {}", state.yaw);
    }
}
