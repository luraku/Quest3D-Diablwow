//! TSK-162 -- ciblage + engagement du combat mêlée. Même pattern "distance
//! au joueur, pas de raycast/sélection à la souris" que `gossip_ui.rs`
//! (TSK-103) : `TargetNearestEnemy` cible la créature vivante la plus
//! proche (CMSG_SET_SELECTION), `EngageCombat` bascule l'auto-attack mêlée
//! sur la cible actuelle (CMSG_ATTACKSWING/CMSG_ATTACKSTOP). Les dégâts et
//! effets de sorts qui en découlent sont déjà gérés côté réception par
//! TSK-082/TSK-104 (`net_entities::apply_combat_events_system`,
//! `combat_log.rs`) -- ce module ne fait qu'émettre les commandes.

use bevy::shape::Torus;
use bevy::prelude::*;

use quest3d_net::world::WorldCommand;

use crate::camera_follow::Avatar;
use crate::keybindings::{action_just_pressed, Action, KeyBindings};
use crate::net_entities::{CombatLog, CombatLogKind, NameCache, NameKey, NameplateStats, RemoteEntity};
use crate::net_movement::WorldConnection;
use crate::CameraMode;

/// Distance (unités monde) au-delà de laquelle `TargetNearestEnemy` ignore
/// une créature -- plus large que `gossip_ui::INTERACT_DISTANCE` (pas
/// besoin d'être à portée de mêlée pour *sélectionner* une cible).
const TARGET_DISTANCE: f32 = 30.0;

/// Deplacement (pixels) au-dela duquel un appui puis un relachement du bouton
/// gauche est un glisse (rotation de camera), pas un clic de selection.
const CLIC_DEPLACEMENT_MAX: f32 = 4.0;

/// Cible actuellement sélectionnée (GUID) -- `None` si aucune. Distincte de
/// `PendingCombatEvents`/`RemoteEntity` : c'est un choix du joueur local,
/// pas un événement reçu du serveur.
#[derive(Resource, Default)]
pub struct CurrentTarget(pub Option<u64>);

/// Auto-attack mêlée en cours sur la cible actuelle -- purement déclaratif
/// côté client (bascule ce qu'envoie `EngageCombat` entre ATTACKSWING et
/// ATTACKSTOP) ; le serveur reste seul maître du timer de swing réel.
#[derive(Resource, Default)]
pub struct AutoAttacking(pub bool);

#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
fn player_position(
    camera_mode: &CameraMode,
    avatar_q: &Query<&Transform, (With<Avatar>, Without<Camera3d>)>,
    camera_q: &Query<&Transform, (With<Camera3d>, Without<Avatar>, With<crate::split_screen::PrimaryCamera>)>,
) -> Option<Vec3> {
    match camera_mode {
        CameraMode::Follow | CameraMode::Cinema => avatar_q.single().ok(),
        CameraMode::Fps | CameraMode::Orbit => camera_q.single().ok(),
    }
    .map(|t| t.translation)
}

/// `Action::TargetNearestEnemy` -- cible la créature vivante la plus
/// proche dans `TARGET_DISTANCE`. Filtre sur `NameKey::Creature` (exclut
/// joueurs et gameobjects, cf. `RemoteEntity::name_key`) ; une créature
/// dont la vie connue est explicitement à 0 (confirmée morte) est ignorée,
/// mais une vie pas encore reçue (`None`) ne l'exclut pas -- sinon une
/// créature tout juste spawnée resterait inciblable tant que sa première
/// mise à jour de vie n'est pas arrivée.
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn target_nearest_enemy_system(
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<KeyBindings>,
    world_conn: Res<WorldConnection>,
    camera_mode: Res<CameraMode>,
    avatar_q: Query<&Transform, (With<Avatar>, Without<Camera3d>)>,
    camera_q: Query<&Transform, (With<Camera3d>, Without<Avatar>, With<crate::split_screen::PrimaryCamera>)>,
    remote_q: Query<(&RemoteEntity, &NameplateStats, &Transform)>,
    name_cache: Res<NameCache>,
    mut target: ResMut<CurrentTarget>,
    mut combat_log: ResMut<CombatLog>,
    appearance: Res<crate::net_movement::LocalPlayerAppearance>,
) {
    if !action_just_pressed(&bindings, &keys, Action::TargetNearestEnemy) {
        return;
    }
    cibler_creature_la_plus_proche(
        camera_mode.as_ref(), &avatar_q, &camera_q, &remote_q,
        &name_cache, &world_conn, &mut target, &mut combat_log,
        crate::net_entities::race_is_horde(appearance.race),
    );
}

/// Le geste de ciblage lui-meme, sans la touche : `TargetNearestEnemy` et le
/// harnais scripte (TSK-584) doivent emprunter le meme chemin, sinon un run
/// de qualification prouverait une selection qui n'existe que pour lui.
/// Rend le GUID et le nom de la creature choisie, `None` s'il n'y en a pas.
#[allow(clippy::too_many_arguments)]
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn cibler_creature_la_plus_proche(
    camera_mode: &CameraMode,
    avatar_q: &Query<&Transform, (With<Avatar>, Without<Camera3d>)>,
    camera_q: &Query<&Transform, (With<Camera3d>, Without<Avatar>, With<crate::split_screen::PrimaryCamera>)>,
    remote_q: &Query<(&RemoteEntity, &NameplateStats, &Transform)>,
    name_cache: &NameCache,
    world_conn: &WorldConnection,
    target: &mut CurrentTarget,
    combat_log: &mut CombatLog,
    player_is_horde: bool,
) -> Option<(u64, String)> {
    let Some(player_pos) = player_position(camera_mode, avatar_q, camera_q) else {
        warn!("TargetNearestEnemy: pas de position joueur (avatar/caméra introuvable)");
        return None;
    };

    let candidates: Vec<_> = remote_q
        .iter()
        .filter(|(remote, _, _)| matches!(remote.name_key, Some(NameKey::Creature(_))))
        .filter(|(_, stats, _)| !matches!(stats.health, Some(0)))
        // TSK-717 : `TargetNearestEnemy` ne vise que les ennemis. Les PNJ
        // amicaux (sentinelles, donneurs de quetes, marchands) sont ecartes.
        .filter(|(_, stats, _)| stats.attaquable(player_is_horde)) // TSK-729 : et pas de drapeau qui l'interdit
        .map(|(remote, _, transform)| (remote.guid, transform.translation.distance(player_pos)))
        .filter(|(_, dist)| *dist <= TARGET_DISTANCE)
        .collect();
    let nearest = candidates.iter().copied().min_by(|a, b| a.1.total_cmp(&b.1));

    let Some((guid, dist)) = nearest else {
        info!(
            "TargetNearestEnemy: aucune créature dans {TARGET_DISTANCE} unités ({} suivies au total)",
            remote_q.iter().count()
        );
        return None;
    };

    let target_name = {
        let entry = ((guid >> 24) & 0x00FFFFFF) as u32;
        name_cache.creatures.get(&entry).cloned().unwrap_or_else(|| format!("0x{guid:X}"))
    };

    info!("TargetNearestEnemy: cible {target_name} (0x{guid:X}) à {dist:.1} unités");
    target.0 = Some(guid);
    combat_log.push(format!("Cible sélectionnée : {target_name}"), CombatLogKind::Info);

    let Ok(guard) = world_conn.handle.lock() else {
        return Some((guid, target_name));
    };
    let Some(handle) = guard.as_ref() else {
        warn!("TargetNearestEnemy: pas de connexion monde active");
        return Some((guid, target_name));
    };
    let _ = handle.commands_tx.send(WorldCommand::SetSelection(guid));
    Some((guid, target_name))
}

/// `Action::EngageCombat` -- bascule l'auto-attack mêlée sur
/// `CurrentTarget` : démarre (CMSG_ATTACKSWING) si inactif, arrête
/// (CMSG_ATTACKSTOP) sinon. Sans cible sélectionnée, no-op (logué pour
/// éviter l'impression d'une touche qui ne répond pas).
pub fn engage_combat_system(
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<KeyBindings>,
    world_conn: Res<WorldConnection>,
    target: Res<CurrentTarget>,
    name_cache: Res<NameCache>,
    mut auto_attacking: ResMut<AutoAttacking>,
    mut combat_log: ResMut<CombatLog>,
) {
    if !action_just_pressed(&bindings, &keys, Action::EngageCombat) {
        return;
    }
    let Some(guid) = target.0 else {
        info!("EngageCombat: aucune cible sélectionnée (appuyer sur T d'abord)");
        return;
    };

    let Ok(guard) = world_conn.handle.lock() else {
        return;
    };
    let Some(handle) = guard.as_ref() else {
        warn!("EngageCombat: pas de connexion monde active");
        return;
    };

    let target_name = {
        let entry = ((guid >> 24) & 0x00FFFFFF) as u32;
        name_cache.creatures.get(&entry).cloned().unwrap_or_else(|| format!("0x{guid:X}"))
    };

    if auto_attacking.0 {
        let _ = handle.commands_tx.send(WorldCommand::AttackStop);
        combat_log.push(format!("Combat arrêté avec {target_name}"), CombatLogKind::Info);
        info!("EngageCombat: ATTACKSTOP envoyé");
        auto_attacking.0 = false;
    } else {
        let _ = handle.commands_tx.send(WorldCommand::AttackSwing(guid));
        combat_log.push(format!("Combat engagé avec {target_name}"), CombatLogKind::Info);
        info!("EngageCombat: ATTACKSWING envoyé (cible {target_name} 0x{guid:X})");
        auto_attacking.0 = true;
    }
}

/// Auto-attaque : le personnage se tourne vers sa cible (comme le client d'origine) quand l'auto-attaque
/// demarre, puis tant qu'il est immobile et que l'ecart de cap depasse 60 degres. Sans cela le serveur
/// repond `SMSG_ATTACKSWING_BADFACING` (0x146) a chaque coup et rien ne frappe (TSK-800 C01/C02).
pub fn face_target_on_attack_system(
    auto_attacking: Res<AutoAttacking>,
    target: Res<CurrentTarget>,
    keys: Res<ButtonInput<KeyCode>>,
    mut avatar_q: Query<&mut Transform, With<Avatar>>,
    remote_q: Query<(&RemoteEntity, &GlobalTransform), Without<Avatar>>,
    mut etait_actif: Local<bool>,
) {
    let demarre = auto_attacking.0 && !*etait_actif;
    *etait_actif = auto_attacking.0;
    if !auto_attacking.0 {
        return;
    }
    let Some(guid) = target.0 else { return };
    let Ok(mut avatar) = avatar_q.single_mut() else { return };
    let Some((_, cible)) = remote_q.iter().find(|(r, _)| r.guid == guid) else { return };
    let d = cible.translation() - avatar.translation;
    if d.x.abs() + d.z.abs() < 0.05 {
        return;
    }
    let bouge = [KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD, KeyCode::ArrowUp, KeyCode::ArrowDown].iter().any(|k| keys.pressed(*k));
    let voulu = Quat::from_rotation_y((-d.x).atan2(-d.z) + crate::camera_follow::M2_YAW_OFF);
    if demarre || (!bouge && avatar.rotation.angle_between(voulu) > 60f32.to_radians()) {
        avatar.rotation = voulu;
    }
}

/// TSK-201 -- Sortie automatique de la posture de combat dès la fin du combat ou absence de cible vivante
pub fn auto_combat_exit_system(
    mut auto_attacking: ResMut<AutoAttacking>,
    target: Res<CurrentTarget>,
    world_conn: Res<WorldConnection>,
    remote_q: Query<(&RemoteEntity, &NameplateStats)>,
    mut combat_log: ResMut<CombatLog>,
) {
    if !auto_attacking.0 {
        return;
    }

    let should_stop = match target.0 {
        None => true,
        Some(guid) => {
            let found = remote_q.iter().find(|(remote, _)| remote.guid == guid);
            match found {
                None => true, // Entité disparue ou hors de portée
                Some((_, stats)) => matches!(stats.health, Some(0)), // Cible morte
            }
        }
    };

    if should_stop {
        auto_attacking.0 = false;
        info!("TSK-201: Fin de combat détectée -> posture neutre (Idle)");
        combat_log.push("Fin du combat".to_string(), CombatLogKind::Info);

        if let Ok(guard) = world_conn.handle.lock() {
            if let Some(handle) = guard.as_ref() {
                let _ = handle.commands_tx.send(WorldCommand::AttackStop);
            }
        }
    }
}


/// Marqueur de l'anneau de sélection au sol (halo bleu, TSK-162 suite --
/// retour visuel demandé après le premier essai en jeu). Un anneau au sol
/// plutôt qu'une teinte du modèle : la plupart des créatures rendent en
/// glTF multi-matériaux (`net_entities::tint_entity` ne fonctionne que sur
/// les placeholders à matériau unique, cf. commentaire TSK-084 dans
/// `net_entities.rs`), donc une teinte de combat ne marcherait pas
/// uniformément pour toutes les cibles.
#[derive(Component)]
pub struct SelectionHalo;

/// TSK-737 : teinte courante du halo, pour ne retoucher le materiau que si la
/// reaction de la cible change.
#[derive(Component, PartialEq, Eq, Clone, Copy)]
pub struct HaloTeinte(u8);

/// (code, couleur de base, emissif) : hostile rouge, neutre jaune, ami vert,
/// cree tapee par un autre gris, inconnue bleu (teinte d'origine).
fn teinte_du_halo(reaction: Option<crate::net_entities::UnitReaction>, tapee: bool) -> (HaloTeinte, Color, LinearRgba) {
    use crate::net_entities::UnitReaction::*;
    match reaction {
        Some(Hostile) if tapee => (HaloTeinte(4), Color::srgba(0.6, 0.6, 0.6, 0.8), LinearRgba::rgb(4.0, 4.0, 4.0)),
        Some(Hostile) => (HaloTeinte(1), Color::srgba(1.0, 0.1, 0.1, 0.8), LinearRgba::rgb(10.0, 0.5, 0.5)),
        Some(Neutral) => (HaloTeinte(2), Color::srgba(1.0, 0.85, 0.1, 0.8), LinearRgba::rgb(8.0, 6.0, 0.5)),
        Some(Friendly) => (HaloTeinte(3), Color::srgba(0.2, 1.0, 0.3, 0.8), LinearRgba::rgb(1.0, 8.0, 2.0)),
        None => (HaloTeinte(0), Color::srgba(0.12, 0.56, 1.0, 0.8), LinearRgba::rgb(0.5, 3.0, 10.0)),
    }
}

const HALO_RADIUS: f32 = 1.2;
const HALO_THICKNESS: f32 = 0.12;
const HALO_GROUND_OFFSET: f32 = 0.06;

/// Fait suivre l'anneau de sélection à la cible actuelle : le spawn/despawn
/// et la mise à jour de position tiennent dans un seul système (pas de
/// `Changed<CurrentTarget>` -- `CurrentTarget` n'est pas un composant, donc
/// pas de détection de changement Bevy native ; comparer l'état courant à
/// chaque frame est plus simple pour ce volume d'entités).
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn update_selection_halo_system(
    mut commands: Commands,
    target: Res<CurrentTarget>,
    remote_q: Query<(&RemoteEntity, &Transform, Option<&crate::net_entities::NameplateStats>), Without<SelectionHalo>>,
    mut halo_q: Query<(Entity, &mut Transform, &mut HaloTeinte, &MeshMaterial3d<StandardMaterial>), With<SelectionHalo>>,
    appearance: Res<crate::net_movement::LocalPlayerAppearance>,
    statut: Res<crate::net_shared::WorldStatusRes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let cible = target
        .0
        .and_then(|guid| remote_q.iter().find(|(remote, _, _)| remote.guid == guid));
    let target_pos = cible.map(|(_, transform, _)| transform.translation);
    let horde = crate::net_entities::race_is_horde(appearance.race);
    let guid_joueur = match statut.0 {
        crate::net_shared::WorldStatus::InWorld { player_guid, .. } => Some(player_guid),
        _ => None,
    };
    let (teinte, couleur, emissif) = teinte_du_halo(
        cible.and_then(|(_, _, s)| s).map(|s| s.reaction_en_combat(horde, guid_joueur)),
        cible.and_then(|(_, _, s)| s).is_some_and(|s| s.tapee_par_un_autre()),
    );

    match target_pos {
        None => {
            for (entity, _, _, _) in &halo_q {
                commands.entity(entity).despawn();
            }
        }
        Some(pos) => {
            let halo_translation = pos + Vec3::Y * HALO_GROUND_OFFSET;
            if let Ok((_, mut halo_transform, mut actuelle, materiau)) = halo_q.single_mut() {
                halo_transform.translation = halo_translation;
                if *actuelle != teinte {
                    if let Some(mut m) = materials.get_mut(&materiau.0) {
                        m.base_color = couleur;
                        m.emissive = emissif;
                    }
                    *actuelle = teinte;
                }
            } else {
                commands.spawn((
                    Mesh3d(meshes.add(Torus::new(HALO_RADIUS - HALO_THICKNESS, HALO_RADIUS))),
                    MeshMaterial3d(materials.add(StandardMaterial {
                        base_color: couleur,
                        emissive: emissif,
                        unlit: true,
                        alpha_mode: AlphaMode::Add,
                        ..default()
                    })),
                    Transform::from_translation(halo_translation),
                    SelectionHalo,
                    teinte,
                ));
            }
        }
    }
}

/// TSK-270 : Sélection d'une cible au clic gauche de la souris (Raycast Picking).
/// Projette un rayon 3D depuis la caméra et sélectionne la créature, le PNJ ou le joueur sous le curseur.
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn mouse_target_picking_system(
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window>,
    camera_q: Query<(&Camera, &GlobalTransform), (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    remote_q: Query<(Entity, &RemoteEntity, &Transform, Option<&NameplateStats>)>,
    name_cache: Res<NameCache>,
    world_conn: Res<WorldConnection>,
    mut target: ResMut<CurrentTarget>,
    mut combat_log: ResMut<CombatLog>,
    ground_targeting: Option<Res<crate::spell_mechanics::GroundTargetingState>>,
    gui_input_state: Res<quest3d_gui::GuiInputState>,
    mut appui: Local<Option<Vec2>>,
    moitie: crate::souris_du_joueur_1::MoitieDuJoueur1,
) {
    // Comme le client : un clic se decide au relachement, et seulement si la
    // souris n'a pas bouge. Maintenir le bouton pour tourner la camera ne doit
    // ni changer ni retirer la cible (agir a l'appui la desselectionnait).
    if mouse_buttons.just_pressed(MouseButton::Left) {
        *appui = windows.iter().next().and_then(|w| w.cursor_position());
        return;
    }
    if !mouse_buttons.just_released(MouseButton::Left) {
        return;
    }
    let Some(depart) = appui.take() else { return; };
    let Some(arrivee) = windows.iter().next().and_then(|w| w.cursor_position()) else { return; };
    if depart.distance(arrivee) > CLIC_DEPLACEMENT_MAX {
        return;
    }

    // TSK-275 : Si le ciblage de sort au sol est actif, laisser le clic gauche au réticule
    if ground_targeting.as_ref().map(|g| g.is_active).unwrap_or(false) {
        return;
    }

    // Un clic tombant sur un cadre d'interface (HUD/fenêtres FrameXML) ne doit
    // ni sélectionner ni désélectionner une cible 3D -- il est déjà géré par
    // `gui_bridge::bridge_gui_input_system` (ex. clic sur `PlayerFrame`, cf.
    // `select_self_on_player_frame_click_system`).
    if gui_input_state.hovered.is_some() {
        return;
    }

    let Some(window) = windows.iter().next() else { return; };
    // TSK-991 : en ecran partage, rien depuis la moitie droite (hors du champ de la camera 1).
    let Some(cursor_pos) = crate::souris_du_joueur_1::curseur_du_monde(window, &moitie) else { return; };

    let Ok((camera, cam_global_tf)) = camera_q.single() else { return; };
    let Ok(ray) = camera.viewport_to_world(cam_global_tf, cursor_pos) else { return; };

    let ray_origin = ray.origin;
    let ray_dir = ray.direction.as_vec3();

    // Recherche de l'entité vivante la plus proche le long du rayon
    let mut closest_hit: Option<(u64, f32, String)> = None;

    for (_entity, remote, transform, stats) in &remote_q {
        // Ignorer les entités mortes
        if let Some(s) = stats {
            if matches!(s.health, Some(0)) {
                continue;
            }
        }

        // Centre approximatif de l'entité (torse / centre de masse)
        let entity_center = transform.translation + Vec3::Y * 1.0;
        let v = entity_center - ray_origin;
        let t = v.dot(ray_dir);

        if t <= 0.2 || t > 60.0 {
            continue;
        }

        let closest_point = ray_origin + ray_dir * t;
        let dist_to_ray = entity_center.distance(closest_point);

        // Rayon de détection tolérant (1.5 m) pour un clic fluide et agréable
        let hit_radius = 1.5;
        if dist_to_ray <= hit_radius {
            let name = match remote.name_key {
                Some(NameKey::Creature(entry)) => name_cache.creatures.get(&entry).cloned(),
                Some(NameKey::Player(guid)) => name_cache.players.get(&guid).cloned(),
                Some(NameKey::Item(entry)) => name_cache.items.get(&entry).map(|i| i.name.clone()),
                None => None,
            }.unwrap_or_else(|| format!("0x{:X}", remote.guid));

            if let Some((_, closest_t, _)) = closest_hit {
                if t < closest_t {
                    closest_hit = Some((remote.guid, t, name));
                }
            } else {
                closest_hit = Some((remote.guid, t, name));
            }
        }
    }

    if let Some((guid, _t, name)) = closest_hit {
        if target.0 != Some(guid) {
            info!("TSK-270: Sélection souris -> {name} (0x{guid:X})");
            target.0 = Some(guid);
            combat_log.push(format!("Cible sélectionnée : {name}"), CombatLogKind::Info);

            if let Ok(guard) = world_conn.handle.lock() {
                if let Some(handle) = guard.as_ref() {
                    let _ = handle.commands_tx.send(WorldCommand::SetSelection(guid));
                }
            }
        }
    } else if target.0.is_some() {
        // Clic gauche dans le vide (aucune entité, aucun cadre d'interface sous
        // le curseur) : comportement nominal WoW -- désélectionne la cible/le
        // focus courant.
        info!("TSK-270: Clic dans le vide -> désélection de la cible courante");
        target.0 = None;
        combat_log.push("Cible désélectionnée".to_string(), CombatLogKind::Info);

        if let Ok(guard) = world_conn.handle.lock() {
            if let Some(handle) = guard.as_ref() {
                let _ = handle.commands_tx.send(WorldCommand::SetSelection(0));
            }
        }
    }
}

/// Comportement nominal WoW : `PlayerFrame` s'appuie normalement sur
/// `SecureUnitButtonTemplate` (attribut `unit="player"`) pour cibler le joueur
/// au clic -- non implémenté ici (pas de moteur d'attributs sécurisés côté
/// `quest3d-lua`). On intercepte donc directement l'événement `OnClick` du
/// widget `PlayerFrame` pour reproduire ce comportement.
pub fn select_self_on_player_frame_click_system(
    mut events: MessageReader<quest3d_gui::GuiInputEvent>,
    local_guid: Res<crate::net_movement::LocalPlayerGuid>,
    world_conn: Res<WorldConnection>,
    mut target: ResMut<CurrentTarget>,
    mut combat_log: ResMut<CombatLog>,
) {
    for ev in events.read() {
        if ev.widget_name != "PlayerFrame" || ev.script != "OnClick" {
            continue;
        }
        let guid = local_guid.0;
        if target.0 != Some(guid) {
            info!("TSK-270: Clic sur PlayerFrame -> sélection du joueur (0x{guid:X})");
            target.0 = Some(guid);
            combat_log.push("Cible sélectionnée : vous-même".to_string(), CombatLogKind::Info);

            if let Ok(guard) = world_conn.handle.lock() {
                if let Some(handle) = guard.as_ref() {
                    let _ = handle.commands_tx.send(WorldCommand::SetSelection(guid));
                }
            }
        }
    }
}

/// TSK-1111 : la cible sortie de la vue du serveur (`OUT_OF_RANGE`, destruction) n'est plus suivie :
/// le client l'efface et le dit au serveur (sinon `UnitName('target')` rend `Target <guid>`).
pub fn effacer_cible_disparue_system(
    tracked: Res<crate::net_entities::TrackedEntities>,
    local_guid: Res<crate::net_movement::LocalPlayerGuid>,
    world_conn: Res<WorldConnection>,
    mut target: ResMut<CurrentTarget>,
) {
    let Some(guid) = target.0 else { return };
    if guid == local_guid.0 || tracked.0.contains_key(&guid) {
        return;
    }
    info!("TSK-1111: cible 0x{guid:X} retiree par le serveur -> effacee");
    target.0 = None;
    if let Ok(guard) = world_conn.handle.lock() {
        if let Some(handle) = guard.as_ref() {
            let _ = handle.commands_tx.send(WorldCommand::SetSelection(0));
        }
    }
}

#[cfg(test)]
mod tests_tsk1111 {
    use super::*;

    /// Cible plus suivie -> effacee ; cible suivie ou soi-meme -> gardee.
    #[test]
    fn la_cible_retiree_par_le_serveur_est_effacee() {
        let mut app = App::new();
        app.init_resource::<crate::net_entities::TrackedEntities>()
            .insert_resource(crate::net_movement::LocalPlayerGuid(7))
            .init_resource::<WorldConnection>()
            .insert_resource(CurrentTarget(Some(42)))
            .add_systems(Update, effacer_cible_disparue_system);
        let e = app.world_mut().spawn_empty().id();
        app.world_mut().resource_mut::<crate::net_entities::TrackedEntities>().0.insert(42, e);
        app.update();
        assert_eq!(app.world().resource::<CurrentTarget>().0, Some(42), "suivie : gardee");
        app.world_mut().resource_mut::<crate::net_entities::TrackedEntities>().0.remove(&42);
        app.update();
        assert_eq!(app.world().resource::<CurrentTarget>().0, None, "OUT_OF_RANGE : effacee");
        app.world_mut().resource_mut::<CurrentTarget>().0 = Some(7);
        app.update();
        assert_eq!(app.world().resource::<CurrentTarget>().0, Some(7), "soi-meme : gardee");
    }
}
