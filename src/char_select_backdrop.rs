//! TSK-421 -- fond 3D réel (terrain de la zone de départ) derrière le
//! personnage sur l'écran de sélection, à la place du studio vide.
//!
//! Réutilise le pipeline de streaming existant (`tiles::load_native_tile` /
//! `tiles::spawn_tile_terrain`, DEC-023 : pas de nouveau chargeur), mais en
//! spawnant une petite grille fixe une seule fois par changement de race
//! plutôt qu'en streaming continu autour d'une caméra qui bouge -- la
//! caméra de `char_preview.rs` est fixe, seul le personnage tourne.

use std::path::PathBuf;

use bevy::camera::visibility::RenderLayers;
use bevy::prelude::*;

use crate::connection::ConnectionState;
use crate::coords::world_to_tile;
use crate::net_movement::{continent_dir_for_map_id, WorldStatus, WorldStatusRes};
use crate::placements::{spawn_placement, Placement};
use crate::tiles::{load_native_tile, mpq_monte, spawn_tile_terrain, TileAssets};
use crate::world_source::DataSource;

/// Position de départ vérifiée via `playercreateinfo` (AzerothCore,
/// `data/sql/base/db_world/playercreateinfo.sql`) -- une entrée par race
/// classique (la zone de départ Chevalier de la Mort, commune à toutes les
/// races, n'est pas couverte ici : hors scope de l'écran de sélection
/// classique, cf. DEC-023).
struct RaceStart {
    race: u8,
    map_id: u32,
    x: f32,
    y: f32,
    z: f32,
}

const RACE_STARTS: &[RaceStart] = &[
    RaceStart { race: 1, map_id: 0, x: -8949.95, y: -132.493, z: 83.5312 }, // Humain -- Northshire
    RaceStart { race: 2, map_id: 1, x: -618.518, y: -4251.67, z: 38.718 }, // Orc -- Vallée des Épreuves
    RaceStart { race: 3, map_id: 0, x: -6240.32, y: 331.033, z: 382.758 }, // Nain -- Coldridge Valley
    RaceStart { race: 4, map_id: 1, x: 10311.3, y: 832.463, z: 1326.41 }, // Elfe de la Nuit -- Shadowglen
    RaceStart { race: 5, map_id: 0, x: 1676.71, y: 1678.31, z: 121.67 }, // Mort-vivant -- Deathknell
    RaceStart { race: 6, map_id: 1, x: -2917.58, y: -257.98, z: 52.9968 }, // Tauren -- Camp Narache
    RaceStart { race: 7, map_id: 0, x: -6240.32, y: 331.033, z: 382.758 }, // Gnome -- Coldridge Valley
    RaceStart { race: 8, map_id: 1, x: -618.518, y: -4251.67, z: 38.718 }, // Troll -- Vallée des Épreuves
    RaceStart { race: 10, map_id: 530, x: 10349.6, y: -6357.29, z: 33.4026 }, // Elfe de Sang -- Sunstrider Isle
    RaceStart { race: 11, map_id: 530, x: -3961.64, y: -13931.2, z: 100.615 }, // Draenei -- Ammen Vale
    // TSK-1360 : races de Cataclysm (`playercreateinfo` de TrinityCore cata_classic), sur des cartes d'instance a tuiles.
    RaceStart { race: 9, map_id: 648, x: -8423.81, y: 1361.3, z: 104.671 }, // Gobelin -- Kezan
    RaceStart { race: 22, map_id: 654, x: -1451.53, y: 1403.35, z: 35.5561 }, // Worgen -- Gilneas
];

fn race_start(race: u8) -> Option<&'static RaceStart> {
    RACE_STARTS.iter().find(|r| r.race == race)
}

/// Rayon (en tuiles ADT) autour de la position de départ à charger --
/// suffisant pour remplir le champ derrière le personnage sans exploser le
/// temps de chargement à chaque changement de sélection (cf. DEC-023, point 4).
const BACKDROP_RADIUS: i32 = 1;

/// Rayon (en yards, unité WoW native) autour de la position de départ dans
/// lequel les placements MDDF/MODF réels de la tuile (bâtiments WMO, arbres,
/// statues M2...) sont repris comme éléments 3D marquants en arrière-plan --
/// c'est ce décor déjà posé par Blizzard à cet endroit précis (et non un
/// terrain nu) qui rend la zone reconnaissable, comme sur l'écran de
/// référence (retail/Ascension).
const LANDMARK_RADIUS_YD: f32 = 120.0;

/// Nombre max de placements repris -- borne le coût de chargement à chaque
/// changement de personnage (cf. DEC-023, point 4), en gardant les plus
/// proches du point de départ (les plus susceptibles d'être "marquants").
const MAX_LANDMARK_PLACEMENTS: usize = 24;

#[derive(Resource, Default)]
pub struct CharSelectBackdrop {
    loaded_race: Option<u8>,
    root: Option<Entity>,
}

/// `commands.entity(root).despawn()` supprime récursivement les tuiles
/// enfants (comportement par défaut de Bevy) -- pas besoin de tracker
/// individuellement chaque entité de terrain spawnée.
fn despawn_backdrop(commands: &mut Commands, backdrop: &mut CharSelectBackdrop) {
    if let Some(root) = backdrop.root.take() {
        if let Ok(mut cmd) = commands.get_entity(root) {
            cmd.despawn();
        }
    }
    backdrop.loaded_race = None;
}

/// Système de nettoyage du fond 3D lors de l'entrée en jeu (`AppState::InGame`)
pub fn cleanup_char_select_backdrop(
    mut commands: Commands,
    mut backdrop: ResMut<CharSelectBackdrop>,
) {
    despawn_backdrop(&mut commands, &mut backdrop);
}

pub fn char_select_backdrop_system(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    mut assets: TileAssets,
    world_status: Res<WorldStatusRes>,
    conn_state: Res<ConnectionState>,
    mut backdrop: ResMut<CharSelectBackdrop>,
    // `char_preview.rs` réutilise n'importe quel `Camera3d` déjà présent (dont
    // `MainMenuCamera`, spawné par `setup_main_menu_camera` en `AppState::MainMenu`)
    // sans forcément y ajouter le marqueur `CharSelectPreviewCamera` -- on ne peut
    // donc pas se fier à ce marqueur pour savoir si une caméra existe.
    camera_query: Query<&Transform, With<Camera3d>>,
) {
    let WorldStatus::SelectingCharacter(characters) = &world_status.0 else {
        if backdrop.loaded_race.is_some() {
            despawn_backdrop(&mut commands, &mut backdrop);
        }
        return;
    };
    let Some(guid) = conn_state.selected_character_guid else {
        return;
    };
    let Some(character) = characters.iter().find(|c| c.guid == guid) else {
        return;
    };

    if backdrop.loaded_race == Some(character.race) {
        return;
    }
    let Some(start) = race_start(character.race) else {
        warn!("char_select_backdrop: aucune zone de départ connue pour race={}", character.race);
        return;
    };
    // TSK-1360 : Kezan (648) et Gilneas (654) ont leur propre dossier de tuiles, comme pour le terrain en jeu.
    let Some(continent) = continent_dir_for_map_id(start.map_id)
        .or_else(|| mpq_monte(&assets).and_then(|m| crate::net_movement::dossier_d_instance_a_tuiles(&m, start.map_id)))
    else {
        warn!("char_select_backdrop: aucun continent connu pour map_id={}", start.map_id);
        return;
    };
    // La caméra de `char_preview.rs` n'existe qu'une fois le premier modèle
    // spawné -- si elle n'existe pas encore, on retentera au prochain frame.
    let Some(cam_tf) = camera_query.iter().next() else {
        return;
    };
    // Le personnage de prévisualisation n'est pas au centre de la scène : il
    // est décalé vers la gauche pour dégager le panneau droit (liste des
    // personnages, cf. `char_preview::preview_character_position`). Le décor
    // doit être recalé sur ce même point, sinon il reste centré sous la
    // caméra et finit visuellement derrière ce panneau au lieu du personnage.
    let preview_pos = crate::char_preview::preview_character_position(cam_tf);

    despawn_backdrop(&mut commands, &mut backdrop);
    backdrop.loaded_race = Some(character.race);

    // La scène de sélection de personnage (`char_preview.rs`) n'a que trois
    // `PointLight` de faible portée (25.0) attachées au modèle -- sans lumière
    // globale, le terrain (matériau `StandardMaterial` de secours si les
    // couches natives échouent à se construire) reste noir/invisible.
    // Cf. le setup équivalent en jeu réel dans `main.rs`.
    commands.insert_resource(GlobalAmbientLight {
        color: Color::WHITE,
        brightness: 90.0,
        ..default()
    });

    // Décalage horizontal (X/Z) sur `preview_pos` pour recentrer le décor
    // derrière le personnage plutôt que sous la caméra, et vertical pour
    // ramener l'altitude réelle du monde (`start.z`, qui atterrit telle
    // quelle sur l'axe Y de la scène via `to_scene`) au niveau où évolue le
    // personnage de prévisualisation.
    let root = commands
        .spawn((
            Transform::from_xyz(preview_pos.x, preview_pos.y - start.z, preview_pos.z),
            Visibility::default(),
        ))
        .with_children(|parent| {
            parent.spawn((
                DirectionalLight {
                    illuminance: 3000.0,
                    ..default()
                },
                Transform::from_rotation(Quat::from_euler(EulerRot::XYZ, -1.0, 0.6, 0.0)),
            ));
        })
        .id();
    backdrop.root = Some(root);

    let (center_tx, center_ty) = world_to_tile(start.x, start.y);
    let sun = Dir3::Y;
    let mpq = mpq_monte(&assets);
    let mut nearby_placements: Vec<Placement> = Vec::new();

    for dty in -BACKDROP_RADIUS..=BACKDROP_RADIUS {
        for dtx in -BACKDROP_RADIUS..=BACKDROP_RADIUS {
            let tx = center_tx + dtx;
            let ty = center_ty + dty;
            let Some(world_tile) = mpq.as_ref().and_then(|m| load_native_tile(m, continent, tx, ty, start.x, start.y)) else {
                continue;
            };
            let placements = spawn_tile_terrain(
                &mut commands,
                &mut assets,
                &asset_server,
                sun,
                root,
                world_tile,
                RenderLayers::default(),
                false,
                None,
            );
            nearby_placements.extend(placements.into_iter().filter(|p| {
                let dx = p.pos[0] - start.x;
                let dy = p.pos[1] - start.y;
                (dx * dx + dy * dy).sqrt() <= LANDMARK_RADIUS_YD
            }));
        }
    }

    nearby_placements.sort_by(|a, b| {
        let da = (a.pos[0] - start.x).powi(2) + (a.pos[1] - start.y).powi(2);
        let db = (b.pos[0] - start.x).powi(2) + (b.pos[1] - start.y).powi(2);
        da.total_cmp(&db)
    });
    nearby_placements.truncate(MAX_LANDMARK_PLACEMENTS);

    let models_dir = PathBuf::from(crate::objects_dir()).join("models");
    let mut spawned_landmarks = 0;
    for p in &nearby_placements {
        let m2_cache_ref = assets.m2_cache.as_deref_mut();
        if let Some(e) = spawn_placement(
            &mut commands,
            &asset_server,
            &models_dir,
            Some(&mut assets.wmo_cache),
            m2_cache_ref,
            &mut assets.meshes,
            &mut assets.materials,
            &mut assets.images,
            p,
            start.x,
            start.y,
            DataSource::Mpq,
            RenderLayers::default(),
        ) {
            commands.entity(root).add_child(e);
            spawned_landmarks += 1;
        }
    }

    info!(
        "char_select_backdrop: décor '{continent}' chargé pour race={} (tuile centre {center_tx},{center_ty}, {spawned_landmarks}/{} élément(s) 3D marquant(s))",
        character.race,
        nearby_placements.len()
    );
}
