use avian3d::prelude::*;
use avian3d::spatial_query::ShapeHitData;
use bevy::animation::graph::{AnimationGraph, AnimationGraphHandle, AnimationNodeIndex};
use bevy::animation::AnimationPlayer;
use bevy::input::mouse::{MouseMotion, MouseWheel};
use bevy::prelude::*;
use bevy::render::mesh::skinning::SkinnedMesh;

use crate::CameraMode;

/// Small character-scale marker the follow camera orbits around, so the
/// player has a visual sense of scale — unlike the raw FPS eye camera.
#[derive(Component)]
pub struct Avatar;

/// TSK-919 -- ce que `follow_camera_system` partage avec le reseau : l'intention de mouvement de
/// l'image, la projection a appliquer, et de quoi accuser cette projection.
#[derive(bevy::ecs::system::SystemParam)]
pub struct MouvementReseauParams<'w> {
    pub intention: Option<ResMut<'w, crate::net_movement::IntentionDeMouvement>>,
    pub projection: Option<ResMut<'w, crate::net_movement::ProjectionEnAttente>>,
    pub world_conn: Option<Res<'w, crate::net_shared::WorldConnection>>,
    pub origine_du_monde: Option<Res<'w, crate::tiles::WorldOrigin>>,
    /// TSK-779 : suivi d'une unite (`FollowUnit`) : direction a prendre sans touche tenue.
    pub suivi: Option<Res<'w, crate::suivi_d_unite::SuiviDUnite>>,
}

/// TSK-1095 -- l'avatar se tourne vers le deplacement que le joueur commande, jamais vers l'elan
/// d'un saut ou d'une projection : Desengagement (recul impose par le serveur) le retournait de
/// 180 degres, et tous les tirs suivants echouaient (`SPELL_FAILED_UNIT_NOT_INFRONT`).
pub fn cap_apres_deplacement(rotation: Quat, commande: Vec3) -> Quat {
    if commande.length_squared() > 1e-6 {
        Quat::from_rotation_y((-commande.x).atan2(-commande.z) + M2_YAW_OFF)
    } else {
        rotation
    }
}

/// TSK-218 -- État du saut physique du joueur
#[derive(Resource, Default)]
pub struct PlayerJumpState {
    pub is_jumping: bool,
    pub vertical_velocity: f32,
    pub jump_forward_velocity: Vec3,
    /// Sol mesure sous l'avatar a l'image precedente (pieds, scene).
    pub sol_precedent: Option<f32>,
    /// L'avatar nageait a l'image precedente (hysteresis d'entree/sortie).
    pub nageait: bool,
    /// Une surface d'eau couvrait l'avatar a l'image precedente (journal).
    pub dans_l_eau: bool,
    /// TSK-842 : duree (s) pendant laquelle l'avatar immobile a le sol a plus de `MAX_STEP_DOWN` sous les pieds. Passe un
    /// delai de chargement des colliders, il tombe au lieu de rester suspendu en l'air.
    pub suspendu_depuis: f32,
    /// TSK-949 : en vol (monture volante) : ni gravite ni sol, montee et descente au clavier.
    pub en_vol: bool,
}

/// Profondeur d'eau au-dessus du sol pour commencer a nager, puis pour
/// continuer : hysteresis pour ne pas alterner nage et marche au bord.
/// TSK-1451 : reglages propres (eau a la taille pour entrer, aux genoux pour sortir).
const PROFONDEUR_ENTREE_NAGE: f32 = 1.2;
const PROFONDEUR_SORTIE_NAGE: f32 = 0.8;

/// Hauteur d'immersion de l'avatar à la surface de l'eau :
/// L'origine de l'avatar (pieds) se place à `water_y - HAUTEUR_IMMERSION_SURFACE`
/// pour que le corps soit immergé jusqu'à la poitrine / aux épaules (~1.15m d'immersion),
/// la tête et les bras restant naturellement au-dessus du plan d'eau sans flotter dans les airs.
pub const HAUTEUR_IMMERSION_SURFACE: f32 = 1.15;

/// Nage seulement si l'eau est assez profonde au-dessus du sol : un pont, un
/// quai ou une place a hauteur du canal ne font pas nager (Stormwind, TSK
/// signale le 2026-09-26 : nage sur le pont de la Vallee des heros).
pub fn assez_profond_pour_nager(eau_y: f32, sol: Option<f32>, nageait: bool) -> bool {
    let seuil = if nageait { PROFONDEUR_SORTIE_NAGE } else { PROFONDEUR_ENTREE_NAGE };
    sol.is_none_or(|sol| eau_y - sol >= seuil)
}

/// TSK-370 -- Période de grâce et stabilisation de l'avatar au spawn / téléportation.
/// Empêche le raycast descendant et la gravité d'écraser l'avatar vers le sol/terrain
/// sous-jacent en 1 frame tant que les structures WMO (bâtiments, planchers) et doodads
/// de la tuile sont en cours de chargement dans PlacementSpawnQueue.
#[derive(Resource)]
pub struct SpawnStabilization {
    pub timer: Timer,
    pub spawn_scene_y: Option<f32>,
    pub settled: bool,
}

impl Default for SpawnStabilization {
    fn default() -> Self {
        Self {
            timer: Timer::from_seconds(2.5, TimerMode::Once),
            spawn_scene_y: None,
            settled: false,
        }
    }
}

impl SpawnStabilization {
    /// TSK-1186 : hauteur ou tenir l'avatar sans sol sous lui, seulement le temps de la stabilisation
    /// (minuterie en cours ou decors encore en chargement). Ensuite, il tombe : teleporte au-dessus de
    /// l'eau ou du vide, il restait suspendu a vie (`spawn_scene_y` n'est jamais remis a zero).
    pub fn maintien(&self, chargement_en_cours: bool) -> Option<f32> {
        self.spawn_scene_y.filter(|_| !self.timer.is_finished() || chargement_en_cours)
    }

    pub fn trigger(&mut self, scene_y: f32) {
        self.timer = Timer::from_seconds(8.0, TimerMode::Once);
        self.spawn_scene_y = Some(scene_y);
        self.settled = false;
    }
}

/// TSK-048 / TSK-189 / TSK-383 : clips d'animation complets (locomotion, sauts, combat, repos, nage, mort)
#[derive(Debug, PartialEq, Clone, Copy, Default, Eq, Hash)]
pub enum AvatarAnimState {
    #[default]
    Idle = 0,
    Walk = 1,
    Run = 2,
    JumpStart = 3,
    JumpLoop = 4,
    JumpLand = 5,
    CombatReady = 6,
    Attack = 7,
    Attack2H = 8,
    AttackBow = 9,
    Parry = 10,
    Dodge = 11,
    Spellcast = 12,
    Wound = 13,
    Sit = 14,
    Sleep = 15,
    Kneel = 16,
    SwimIdle = 17,
    Swim = 18,
    Death = 19,
    Dead = 20,
    /// TSK-1139 : incantation sans cible dirigee (portails, teleportations, invocations) : kit de precast
    /// `AnimID` 52 (`ReadySpellOmni`) dans `SpellVisualKit.dbc`, au lieu de 51 (`ReadySpellDirected`).
    SpellcastOmni = 21,
    /// TSK-1130 : sur une monture affichee par le serveur (taxi, monture) : `Mount` (91).
    Mount = 22,
    /// TSK-1351 : palier « vol » (`AnimTier` 3) : variantes de `Stand`, `Walk`, `Run` (`AnimationData.BehaviorTier` 3
    /// du client 4.4 : 229, 233, 234). Un dragon en vol stationnaire bat des ailes au lieu de rester ailes repliees.
    FlyIdle = 23,
    FlyWalk = 24,
    FlyRun = 25,
}

/// Animation graph construit à l'apparition de l'avatar (`main.rs::setup`).
#[derive(Resource)]
pub struct AvatarAnimations {
    pub graph: Handle<AnimationGraph>,
    pub nodes: Vec<AnimationNodeIndex>,
    pub player_entities: Vec<Entity>,
    pub current: AvatarAnimState,
    pub action_timer: Option<Timer>,
    pub is_resting: bool,
    /// TSK-1444 : noeuds masques (jambes, haut du corps) ; `None` sans os de colonne.
    pub melange: Option<crate::m2_anim_loader::Melange>,
}

impl AvatarAnimations {
    pub fn trigger_attack(&mut self, duration_secs: f32) {
        self.action_timer = Some(Timer::from_seconds(duration_secs, TimerMode::Once));
        self.current = AvatarAnimState::Attack;
        self.is_resting = false;
    }





    pub fn trigger_wound(&mut self, duration_secs: f32) {
        self.action_timer = Some(Timer::from_seconds(duration_secs, TimerMode::Once));
        self.current = AvatarAnimState::Wound;
        self.is_resting = false;
    }

    pub fn trigger_spellcast(&mut self, duration_secs: f32) {
        self.action_timer = Some(Timer::from_seconds(duration_secs.max(0.01), TimerMode::Once));
        // TSK-1139 : rappele a chaque image pendant l'incantation ; garde la variante omni deja choisie.
        if self.current != AvatarAnimState::SpellcastOmni {
            self.current = AvatarAnimState::Spellcast;
        }
        self.is_resting = false;
    }




    pub fn node_for_state(&self, state: AvatarAnimState) -> AnimationNodeIndex {
        if self.nodes.is_empty() {
            return AnimationNodeIndex::new(0);
        }
        let count = self.nodes.len();
        let idx = state as usize;
        if idx < count {
            self.nodes[idx]
        } else {
            let fallback_idx = match state {
                AvatarAnimState::Idle | AvatarAnimState::Sit | AvatarAnimState::Sleep | AvatarAnimState::Kneel | AvatarAnimState::SwimIdle => 0,
                AvatarAnimState::Walk => 1.min(count - 1),
                AvatarAnimState::Run | AvatarAnimState::Swim => 2.min(count - 1),
                AvatarAnimState::JumpStart | AvatarAnimState::JumpLoop | AvatarAnimState::JumpLand => 2.min(count - 1),
                AvatarAnimState::CombatReady => if count > 3 { 3 } else { 0 },
                AvatarAnimState::Attack | AvatarAnimState::Attack2H | AvatarAnimState::AttackBow => if count > 4 { 4 } else { 0 },
                AvatarAnimState::Spellcast | AvatarAnimState::SpellcastOmni => if count > 5 { 5 } else { 0 },
                AvatarAnimState::Mount => 0,
                // TSK-1351 : graphe plus court que les etats de vol (cas limite) : l'equivalent au sol.
                AvatarAnimState::FlyIdle => 0,
                AvatarAnimState::FlyWalk => 1.min(count - 1),
                AvatarAnimState::FlyRun => 2.min(count - 1),
                AvatarAnimState::Wound | AvatarAnimState::Parry | AvatarAnimState::Dodge => if count > 6 { 6 } else { 0 },
                AvatarAnimState::Death | AvatarAnimState::Dead => if count > 6 { 6 } else { 0 },
            };
            self.nodes[fallback_idx.min(count - 1)]
        }
    }
}

/// Marks the entity spawned as the root of the avatar's own glTF scene
/// (see `main.rs::setup`), so `attach_avatar_animation_player` can tell the
/// avatar's `AnimationPlayer` apart from any other animated M2/WMO prop
/// (`placements.rs` spawns those the same way, via `SceneRoot`). In
/// practice `build_turtle_objects.py` doesn't currently export any
/// animation channels for generic doodads, so this ancestor check is
/// mostly a defensive no-op today -- see the TSK-066 "still no animation"
/// follow-up: the `info!` logging below is what actually narrows down
/// whether `AnimationPlayer` gets attached to the avatar's scene at all.
#[derive(Component)]
pub struct AvatarModelRoot;

/// TSK-367/368 : marque les entités de mesh du pipeline M2-natif de l'avatar
/// (spawnées via `loaded.parts`/`loaded.mesh` dans `main.rs`), pour que
/// `avatar_composite_skin_system` (char_composite.rs) les ignore -- l'atlas
/// composite qu'il applique est mis en page pour l'UV du GLB pré-baké, pas
/// pour l'UV native des batches de skin M2, et son application inconditionnelle
/// produisait une silhouette de couleur plate sur l'avatar M2-natif.
#[derive(Component)]
pub struct M2NativeAvatarMesh;

/// TSK-426 : marque le sous-maillage de corps de l'avatar (batch M2 type=1 ou GLB hérité)
/// qui reçoit la texture composite d'apparence et d'équipement en temps réel.
#[derive(Component)]
pub struct AvatarBodyMesh;

/// Attaches the animation graph to the avatar's `AnimationPlayer` as soon as
/// it appears (scene loading is async) and starts idle looping.
pub fn attach_avatar_animation_player(
    mut commands: Commands,
    mut anims: ResMut<AvatarAnimations>,
    mut players: Query<(Entity, &mut AnimationPlayer), Added<AnimationPlayer>>,
    parents: Query<&ChildOf>,
    avatar_roots: Query<Entity, With<AvatarModelRoot>>,
    montures: Query<(), With<crate::monture_serveur::MontureAffichee>>,
) {
    for (entity, mut player) in &mut players {
        let mut cur = entity;
        let mut is_avatar = false;
        while let Ok(parent) = parents.get(cur) {
            cur = parent.parent();
            // TSK-1146 : la monture est un enfant de l'avatar, son lecteur garde le graphe de la monture.
            if montures.contains(cur) {
                break;
            }
            if avatar_roots.contains(cur) {
                is_avatar = true;
                break;
            }
        }
        // TSK-066 diagnostic: confirms whether bevy_gltf ever attaches an
        // `AnimationPlayer` to the avatar's own scene at all -- if this
        // never logs, the animation graph/state-switch code below it is
        // moot, the clips baked by `build_character_model.py` aren't being
        // recognized as animatable by bevy_gltf in the first place.
        info!("AnimationPlayer added: entity={entity:?} is_avatar={is_avatar}");
        if !is_avatar {
            continue;
        }
        // `try_insert` : l'entite (decor d'une tuile dechargee, creature) peut etre
        // detruite avant l'application de la commande (TSK-734, TSK-745).
        commands.entity(entity).try_insert(AnimationGraphHandle(anims.graph.clone()));
        player.play(anims.nodes[0]).repeat();
        // TSK-066: the avatar's layered composition spawns one
        // `AnimationPlayer` per skinned layer (body/hair/gear) -- drive
        // every one of them, not just the last one to appear, or some
        // layers (including possibly the main body mesh) stay frozen in
        // their bind pose while only an unrelated layer actually animates.
        anims.player_entities.push(entity);
        anims.current = AvatarAnimState::Idle;
        info!(
            "avatar AnimationPlayer attached ({} total), playing idle (node {:?})",
            anims.player_entities.len(),
            anims.nodes[0]
        );
    }
}

/// TSK-066 diagnostic: the animation state machine is confirmed working
/// (`attach_avatar_animation_player`/`follow_camera_system` logs show
/// `player.play(node)` firing correctly on every state switch), yet the
/// user still sees zero visible motion. That points away from
/// `camera_follow.rs`'s own logic and toward the mesh not actually being
/// skinned -- `AnimationClip`s only move joint `Transform`s; if the
/// avatar's mesh has no `SkinnedMesh` binding (e.g. `build_character_model
/// .py`'s custom glTF export doesn't produce joint weights/indices bevy_gltf
/// accepts), those joint moves have nothing to deform and the mesh stays in
/// its bind pose regardless of how correct the animation graph is. Logs
/// once per newly-spawned `SkinnedMesh` so the next test's console
/// confirms or rules this out.
pub fn log_avatar_skinned_mesh(query: Query<Entity, Added<SkinnedMesh>>) {
    for entity in &query {
        info!("SkinnedMesh added: entity={entity:?}");
    }
}

#[derive(Component)]
pub struct FollowCamera {
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    /// Camera distance actually rendered this frame, exponentially eased
    /// toward `distance` (or a nearer collision-clamped value) so zoom
    /// changes don't pop instantly. Pulling in for a wall snaps immediately
    /// instead (see `follow_camera_system`) so the camera never clips
    /// through geometry even for a single frame.
    pub current_distance: f32,
}

impl Default for FollowCamera {
    fn default() -> Self {
        Self {
            yaw: 0.0,
            pitch: -0.3,
            distance: 8.0,
            current_distance: 8.0,
        }
    }
}

const EYE_HEIGHT: f32 = 1.6;

/// TSK-995 : secousse de camera demandee par le serveur (`SMSG_CAMERA_SHAKE`). La table vient de
/// `CameraShakes.dbc` (amplitude, frequence, duree par identifiant) ; sans table, valeurs par
/// defaut a l'echelle de l'identifiant.
#[derive(Resource, Default)]
pub struct SecousseDeCamera {
    pub restant: f32,
    pub duree: f32,
    pub amplitude: f32,
    pub frequence: f32,
    /// Identifiant -> (amplitude, frequence en Hz, duree en secondes).
    pub table: std::collections::HashMap<u32, (f32, f32, f32)>,
}

impl SecousseDeCamera {
    /// `CameraShakes.dbc` : 0 identifiant, 1 type, 2 direction, 3 amplitude, 4 frequence, 5 duree,
    /// 6 phase, 7 coefficient.
    pub fn load(mpq: &quest3d_mpq::MpqSet) -> Self {
        let mut s = Self::default();
        match mpq.read(r"DBFilesClient\CameraShakes.dbc").and_then(|o| quest3d_formats::dbc::DbcTable::parse(&o).ok()) {
            Some(table) => {
                s.table = Self::depuis_table(&table);
                info!("[camera] {} secousses dans CameraShakes.dbc", s.table.len());
            }
            None => warn!("[camera] CameraShakes.dbc absent ou illisible : secousses par defaut"),
        }
        s
    }

    pub fn depuis_table(table: &quest3d_formats::dbc::DbcTable) -> std::collections::HashMap<u32, (f32, f32, f32)> {
        (0..table.record_count)
            .filter_map(|i| table.get_row_by_index(i))
            .filter(|_| table.field_count >= 6)
            .map(|r| (r.get_u32(0), (r.get_f32(3), r.get_f32(4), r.get_f32(5))))
            .filter(|(_, (a, f, d))| a.is_finite() && f.is_finite() && d.is_finite() && *d > 0.0)
            .collect()
    }

    pub fn declencher(&mut self, secousse: u32) {
        let (amplitude, frequence, duree) = self.table.get(&secousse).copied().unwrap_or((0.15 + 0.05 * (secousse % 8) as f32, 10.0, 0.6));
        self.duree = duree.clamp(0.05, 10.0);
        self.restant = self.duree;
        self.amplitude = amplitude.abs().clamp(0.02, 1.5);
        self.frequence = frequence.abs().clamp(1.0, 60.0);
    }

    /// Le decalage de ce pas de temps (tremblement amorti), nul quand la secousse est finie.
    pub fn decalage(&mut self, dt: f32) -> Vec3 {
        if self.restant <= 0.0 {
            return Vec3::ZERO;
        }
        let t = self.restant;
        let force = self.amplitude * (t / self.duree.max(0.01));
        self.restant -= dt;
        let w = self.frequence.max(1.0) * std::f32::consts::TAU;
        Vec3::new((t * w).sin(), (t * w * 1.37).cos(), (t * w * 1.13).sin()) * force
    }
}

#[cfg(test)]
mod tests_secousses {
    use super::*;

    fn dbc(lignes: &[[f32; 8]]) -> quest3d_formats::dbc::DbcTable {
        let mut d = b"WDBC".to_vec();
        d.extend((lignes.len() as u32).to_le_bytes());
        d.extend(8u32.to_le_bytes());
        d.extend(32u32.to_le_bytes());
        d.extend(1u32.to_le_bytes());
        for l in lignes {
            for (i, v) in l.iter().enumerate() {
                if i < 3 || i == 6 { d.extend((*v as u32).to_le_bytes()); } else { d.extend(v.to_le_bytes()); }
            }
        }
        d.push(0);
        quest3d_formats::dbc::DbcTable::parse(&d).expect("dbc synthetique")
    }

    /// TSK-995 suite : l'amplitude, la frequence et la duree viennent de la table ; un identifiant
    /// inconnu garde les valeurs par defaut ; une duree nulle est ignoree.
    #[test]
    fn la_secousse_lit_camera_shakes_dbc() {
        let table = SecousseDeCamera::depuis_table(&dbc(&[[3.0, 1.0, 0.0, 0.5, 20.0, 1.2, 0.0, 1.0], [4.0, 1.0, 0.0, 0.5, 20.0, 0.0, 0.0, 1.0]]));
        assert_eq!(table.len(), 1);
        let mut s = SecousseDeCamera { table, ..Default::default() };
        s.declencher(3);
        assert_eq!((s.amplitude, s.frequence, s.duree), (0.5, 20.0, 1.2));
        assert!(s.decalage(0.016).length() > 0.0);
        s.declencher(99);
        assert_eq!((s.frequence, s.duree), (10.0, 0.6));
    }
}

/// Ease-out rate (1/s) for the camera pulling back away from a wall or
/// toward a farther zoom target -- see `FollowCamera::current_distance`.
const DISTANCE_EASE_RATE: f32 = 8.0;

/// Skin margin kept between the camera and whatever the pivot->camera
/// ray-march hits, so the near clip plane doesn't poke through geometry.
const CAMERA_COLLISION_SKIN: f32 = 0.25;

/// Distance from the avatar's origin down to its bottom. TSK-055: the real
/// skinned character model's root bone pivot sits at (0,0,0) in its own
/// Z-up local space -- i.e. already at foot level (confirmed against
/// HumanMale.m2: vertex Z ranges -0.01..2.10, root bone pivot (0,0,0)) --
/// so, unlike the old placeholder capsule (origin at its center), no
/// TSK-055 / TSK-379 : Ajustement fin du contact de sol de la plante des pieds.
/// En posture d'attente (ANIM_STAND), la flexion naturelle des genoux relève la semelle
/// d'environ 6 cm au-dessus du niveau T-pose (Z=0). Un léger offset de -0.06m plaque
/// les bottes/pieds directement sur le sol naturel ou les planchers sans effet de lévitation.
pub const AVATAR_HALF_HEIGHT: f32 = -0.06;

/// Same ground-stick slope/step-up filter as `camera_fps.rs::MAX_SLOPE_NORMAL_Y`/
/// `MAX_STEP_UP` — see there for rationale.
const MAX_SLOPE_NORMAL_Y: f32 = 0.342;
const MAX_STEP_UP: f32 = 0.6;
/// TSK-378 : Seuil maximal de marche descendante avant bascule en chute libre
const MAX_STEP_DOWN: f32 = 0.6;
/// TSK-842 : hauteur franchie sans sauter (trottoir, premiere marche) : la capsule de collision commence a 0,1 m au-dessus
/// des pieds, donc toute marche plus haute etait un mur. Reste sous `MAX_STEP_UP` (0,6) pour que l'accrochage au sol suive.
const MARCHE_ASSISTEE: f32 = 0.45;
/// TSK-842 : delai d'immobilite au-dessus du vide avant de tomber (laisse streamer les colliders sous les pieds).
const DELAI_AVANT_CHUTE: f32 = 0.6;

/// TSK-842 : le mouvement horizontal `delta` est bloque par une marche basse : le refaire depuis `MARCHE_ASSISTEE` plus haut.
/// Rend le deplacement a appliquer (avec la montee) si, a cette hauteur, la capsule passe sans obstacle ni plafond ET qu'un
/// sol plat (pente < 45 deg) se trouve a l'arrivee, au plus `MARCHE_ASSISTEE` au-dessus des pieds. Sinon `None` : un mur,
/// une barriere ou un trou restent infranchissables (pas de montee sur un objet haut, pas de traversee).
fn tenter_la_marche(spatial_query: &SpatialQuery, collision_from: Vec3, delta: Vec3, echelle: f32) -> Option<Vec3> {
    let horizontal = Vec3::new(delta.x, 0.0, delta.z);
    let dist = horizontal.length();
    if dist < 1e-5 {
        return None;
    }
    let dir = Dir3::new(horizontal / dist).ok()?;
    let filter = SpatialQueryFilter::default();
    let shape = capsule_du_joueur(echelle);
    let haut = collision_from + Vec3::Y * MARCHE_ASSISTEE;
    // Capsule relevee : libre au depart (pas de plafond) et sur tout le trajet.
    let config = ShapeCastConfig::from_max_distance(dist + WALL_SKIN);
    if spatial_query.cast_shape(&shape, haut, Quat::IDENTITY, dir, &config, &filter).is_some() {
        return None;
    }
    // Sol plat a l'arrivee, au plus `MARCHE_ASSISTEE` au-dessus des pieds actuels.
    let arrivee = haut + horizontal;
    let pieds = collision_from.y - DEMI_HAUTEUR_DU_JOUEUR * echelle;
    let max = DEMI_HAUTEUR_DU_JOUEUR * echelle + MARCHE_ASSISTEE + 0.2;
    let sol = spatial_query.cast_ray(arrivee, Dir3::NEG_Y, max, true, &filter)?;
    if sol.normal.y < 0.7 {
        return None;
    }
    let monte = arrivee.y - sol.distance + AVATAR_HALF_HEIGHT - pieds;
    (monte > 0.02 && monte <= MARCHE_ASSISTEE + 0.02).then_some(Vec3::new(horizontal.x, monte, horizontal.z))
}

// How far above the avatar to retry the ground raycast from when the
// straight-down cast finds nothing -- mirrors `camera_fps.rs`'s
// `RECOVERY_PROBE_HEIGHT`: on a staircase/ledge, `move_and_slide` can push
// the avatar horizontally into a spot where its foot-level origin ends up
// inside/under the step mesh, so the straight-down ray from there never
// hits anything and the avatar was left stuck half-embedded with no way
// back out.
//
// TSK-067: unlike `camera_fps.rs`'s outdoor-only 50.0 (nothing but sky
// above the player there), the Follow avatar also walks indoors under
// building roofs -- a 50-unit probe punches straight through the roof and
// `cast_ray` returns *that* as the closest hit, teleporting the avatar

/// The baked M2 model's front doesn't line up with the axis this file's
/// naive `atan2(-x, -z)` assumes -- same fixed offset already verified
/// against the same model in the web renderer
/// (`Relief3DThree.jsx`'s `M2_YAW_OFF`, TSK-061/063). Without it the
/// avatar walked in the correct direction but faced 90° off from it.
pub const M2_YAW_OFF: f32 = std::f32::consts::FRAC_PI_2;

/// Avatar move speeds (units/s) -- shared with `net_entities.rs`'s
/// remote-entity idle/walk/run state driver (TSK-095), which classifies a
/// `MovementInterpolation` segment's speed against the same walk/run
/// thresholds the local avatar's own WASD movement below already uses.
pub const AVATAR_WALK_SPEED: f32 = 12.0;
pub const AVATAR_RUN_SPEED: f32 = 40.0;

/// Same horizontal wall-slide as `camera_fps.rs::PLAYER_RADIUS`/
/// `WALL_SKIN`/`move_and_slide` -- see there for rationale. Applied to the
/// avatar's translation here instead of the camera's.
/// TSK-995 suite : les etats de mouvement imposes par le serveur, lus de `ControleDuJoueur`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct EtatsImposes {
    pub marche_sur_l_eau: bool,
    pub chute_lente: bool,
    pub vol_stationnaire: bool,
    pub sans_gravite: bool,
}

/// Hauteur du vol stationnaire au-dessus du sol (yards).
const HAUTEUR_DE_VOL_STATIONNAIRE: f32 = 0.6;

/// La vitesse verticale apres un pas de gravite : -20 yd/s2, plafonnee a -35 (chute lente : -4, la
/// chute d'une plume ; gravite coupee : la vitesse s'eteint, l'avatar reste ou il est).
pub fn vitesse_verticale_apres_gravite(vitesse: f32, dt: f32, etats: &EtatsImposes) -> f32 {
    if etats.sans_gravite {
        return (vitesse * (1.0 - 6.0 * dt).max(0.0)).clamp(-35.0, 35.0);
    }
    let apres = vitesse - 20.0 * dt;
    apres.max(if etats.chute_lente { -4.0 } else { -35.0 })
}

/// Le sol a suivre, corrige par les etats : la surface de l'eau (`eau`, deja decalee de
/// `AVATAR_HALF_HEIGHT`) porte le marcheur sur l'eau quand elle est au-dessus du sol et sous
/// `max_autorise` ; le vol stationnaire releve le sol de `HAUTEUR_DE_VOL_STATIONNAIRE`.
pub fn sol_avec_etats(sol: Option<f32>, eau: Option<f32>, max_autorise: f32, etats: &EtatsImposes) -> Option<f32> {
    let mut sol = sol;
    if etats.marche_sur_l_eau {
        if let Some(surface) = eau.filter(|s| *s <= max_autorise) {
            sol = Some(sol.map_or(surface, |g| g.max(surface)));
        }
    }
    if etats.vol_stationnaire {
        sol = sol.map(|y| y + HAUTEUR_DE_VOL_STATIONNAIRE);
    }
    sol
}

const PLAYER_RADIUS: f32 = 0.35;
const PLAYER_CAPSULE_HEIGHT: f32 = 0.9;
/// Hauteur du centre de la capsule au-dessus des pieds, a l'echelle 1.
const DEMI_HAUTEUR_DU_JOUEUR: f32 = 0.9;
/// Hauteur de collision d'un personnage de taille normale (`SMSG_MOVE_SET_COLLISION_HGT`, yards).
pub const HAUTEUR_DE_COLLISION_NORMALE: f32 = 2.03;

/// TSK-995 suite : echelle de la capsule tiree de la hauteur de collision imposee par le serveur
/// (metamorphose, monture geante). Bornee pour qu'une valeur aberrante ne coince pas l'avatar.
pub fn echelle_de_collision(hauteur: f32) -> f32 {
    if !hauteur.is_finite() || hauteur <= 0.0 {
        return 1.0;
    }
    (hauteur / HAUTEUR_DE_COLLISION_NORMALE).clamp(0.5, 3.0)
}

/// La capsule de collision du joueur a l'echelle donnee.
fn capsule_du_joueur(echelle: f32) -> Collider {
    Collider::capsule(PLAYER_RADIUS * echelle, PLAYER_CAPSULE_HEIGHT * echelle)
}
const WALL_SKIN: f32 = 0.05;

/// TSK-067 diagnostic: the blocking hit's distance/normal from whichever
/// axis (x or z) was clamped, so the caller can log *why* a sweep was
/// blocked (embedded from distance~=0 vs. a genuine obstruction further
/// along the path) instead of just the fact that it was.
fn move_and_slide(
    spatial_query: &SpatialQuery,
    from: Vec3,
    delta: Vec3,
    echelle: f32,
) -> (Vec3, Option<ShapeHitData>) {
    let shape = capsule_du_joueur(echelle);
    let filter = SpatialQueryFilter::default();
    let clamp_axis = |origin: Vec3, d: Vec3| -> (Vec3, Option<ShapeHitData>) {
        let dist = d.length();
        if dist < 1e-5 {
            return (Vec3::ZERO, None);
        }
        let Ok(dir) = Dir3::new(d / dist) else {
            return (Vec3::ZERO, None);
        };
        let config = ShapeCastConfig::from_max_distance(dist);
        match spatial_query.cast_shape(&shape, origin, Quat::IDENTITY, dir, &config, &filter) {
            // TSK-067: a walkable slope's rising surface (ramp, gentle
            // incline) intrudes on the sweep exactly the same way a wall
            // does -- clamping on *any* hit here treated every ramp as an
            // invisible wall, and no push-out along that hit's normal can
            // fix it (the normal points back the way the avatar came,
            // fighting forward progress every frame instead of resolving
            // it). Real character controllers separate the two: only a hit
            // whose normal is *not* walkable (steeper than
            // `MAX_SLOPE_NORMAL_Y`, i.e. an actual wall) should block
            // horizontal movement -- walkable slopes are handled entirely
            // by the vertical ground-snap step below, which climbs the
            // avatar onto the surface as it advances.
            Some(hit) if hit.normal1.y < MAX_SLOPE_NORMAL_Y => (
                d.normalize() * (hit.distance - WALL_SKIN).max(0.0).min(dist),
                Some(hit),
            ),
            _ => (d, None),
        }
    };
    let (step_x, hit_x) = clamp_axis(from, Vec3::new(delta.x, 0.0, 0.0));
    let (step_z, hit_z) = clamp_axis(from + step_x, Vec3::new(0.0, 0.0, delta.z));
    // TSK-732 : la nage libre demande un deplacement vertical (Descend,
    // Jump/remontee). Ce troisieme axe le restitue ; contrairement aux deux
    // autres, tout obstacle le borne, car un sol ou un plafond est un mur
    // pour cet axe. A terre `delta.y` vaut 0 : la marche ne change pas.
    let (step_y, hit_y) = if delta.y.abs() < 1e-5 {
        (Vec3::ZERO, None)
    } else {
        let d = Vec3::new(0.0, delta.y, 0.0);
        let dist = d.length();
        let origin = from + step_x + step_z;
        let config = ShapeCastConfig::from_max_distance(dist);
        match Dir3::new(d / dist)
            .ok()
            .and_then(|dir| spatial_query.cast_shape(&shape, origin, Quat::IDENTITY, dir, &config, &filter))
        {
            Some(hit) => (d.normalize() * (hit.distance - WALL_SKIN).max(0.0).min(dist), Some(hit)),
            None => (d, None),
        }
    };
    (step_x + step_z + step_y, hit_z.or(hit_x).or(hit_y))
}

/// TSK-370 : Regroupe les paramètres ECS des mécaniques de jeu / sorts / stabilisation
/// pour respecter la limite Bevy de 16 paramètres de système.
#[derive(bevy::ecs::system::SystemParam)]
pub struct AvatarMechanicsParams<'w> {
    pub move_speed: Option<Res<'w, crate::settings::PlayerMovementSpeed>>,
    pub server_speeds: Option<Res<'w, crate::settings::VitessesServeur>>,
    pub player_control: Option<Res<'w, crate::settings::ControleDuJoueur>>,
    pub spell_rush: Option<Res<'w, crate::spell_ui::ActiveSpellRush>>,
    pub mount: Option<Res<'w, crate::spell_mechanics::PlayerMountState>>,
    pub cc: Option<Res<'w, crate::spell_mechanics::PlayerCrowdControlState>>,
    pub _spawn_queue: Option<Res<'w, crate::tiles::PlacementSpawnQueue>>,
    pub spawn_stab: Option<ResMut<'w, SpawnStabilization>>,
    pub water_volumes: Option<Res<'w, crate::water::WaterVolumes>>,
}

/// Third-person: WASD walks the avatar (not the camera), the camera orbits
/// behind/above it at `distance`. Ground-follow reuses the same vertical
/// raycast pattern as the FPS camera (see `camera_fps.rs`).
/// TSK-974 : camera d'action. `verrouillage` : la camera garde la cible dans le cadre ; `epaule` :
/// decalage lateral du pivot (-1 a 1, en metres x 1,2) ; `auto_rotation` : apres 0,8 s de course sans
/// souris, la camera revient derriere l'avatar (dans le sens du deplacement).
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct CameraDAction {
    pub active: bool,
    pub verrouillage: bool,
    pub epaule: f32,
    pub auto_rotation: bool,
}

impl Default for CameraDAction {
    fn default() -> Self {
        Self { active: false, verrouillage: true, epaule: 0.35, auto_rotation: true }
    }
}

/// Ce que la camera d'action lit en plus (regroupe : limite de 16 parametres).
#[derive(bevy::ecs::system::SystemParam)]
pub struct ActionCamParams<'w, 's> {
    pub action: Option<Res<'w, CameraDAction>>,
    /// TSK-995 : secousse de camera en cours (`SMSG_CAMERA_SHAKE`).
    pub secousse: Option<ResMut<'w, SecousseDeCamera>>,
    pub cible: Option<Res<'w, crate::combat_target::CurrentTarget>>,
    pub tracked: Option<Res<'w, crate::net_entities::TrackedEntities>>,
    pub positions: Query<'w, 's, &'static GlobalTransform, (Without<Avatar>, Without<Camera3d>)>,
    /// (secondes de course continue sans souris, derniere direction horizontale de deplacement).
    pub memoire: Local<'s, (f32, Vec3)>,
    /// TSK-975 : rotation demandee par le stick droit.
    pub manette: Option<Res<'w, crate::manette::CameraManette>>,
    /// TSK-1001 : point de vue a distance (`PLAYER_FARSIGHT`) : la camera se place autour de cette entite.
    pub vue_distante: Option<Res<'w, crate::net_entities::VueDistante>>,
}

/// Le lacet de camera qui place l'avatar entre la camera et `cible` (camera derriere l'avatar).
pub fn lacet_vers(avatar: Vec3, cible: Vec3) -> f32 {
    let d = Vec3::new(avatar.x - cible.x, 0.0, avatar.z - cible.z);
    if d.length_squared() < 1e-4 {
        return 0.0;
    }
    d.x.atan2(d.z)
}

/// Plus court chemin angulaire de `de` vers `vers`.
pub fn ecart_angulaire(de: f32, vers: f32) -> f32 {
    let mut e = (vers - de) % std::f32::consts::TAU;
    if e > std::f32::consts::PI {
        e -= std::f32::consts::TAU;
    } else if e < -std::f32::consts::PI {
        e += std::f32::consts::TAU;
    }
    e
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn follow_camera_system(
    mode: Res<CameraMode>,
    mut motion: MessageReader<MouseMotion>,
    mut wheel: MessageReader<MouseWheel>,
    molette_interface: Option<Res<quest3d_gui::MoletteInterface>>,
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<crate::keybindings::KeyBindings>,
    time: Res<Time>,
    spatial_query: SpatialQuery,
    mut jump_state: ResMut<PlayerJumpState>,
    mut follow_q: Query<(&mut FollowCamera, &mut Transform), Without<Avatar>>,
    mut avatar_q: Query<&mut Transform, With<Avatar>>,
    mut mechanics: AvatarMechanicsParams,
    mut reseau: MouvementReseauParams,
    mut action_cam: ActionCamParams,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("follow_camera_system");
    if *mode != CameraMode::Follow {
        motion.clear();
        wheel.clear();
        return;
    }
    let Ok((mut follow, mut cam_transform)) = follow_q.single_mut() else { return; };
    let Ok(mut avatar_transform) = avatar_q.single_mut() else { return; };
    let position_avant = avatar_transform.translation;

    let souris_tenue = mouse_buttons.pressed(MouseButton::Left) || mouse_buttons.pressed(MouseButton::Right);
    if souris_tenue {
        // TSK-700 : `mouseSpeed` du client.
        let k = 0.005 * crate::cvars_moteur::vitesse_souris();
        for ev in motion.read() {
            follow.yaw -= ev.delta.x * k;
            follow.pitch = (follow.pitch + ev.delta.y * k).clamp(-1.5, 1.5);
        }
    } else {
        motion.clear();
    }
    // TSK-975 : stick droit de la manette.
    let stick = action_cam.manette.as_deref().map(|m| m.0).unwrap_or(Vec2::ZERO);
    let souris_tenue = souris_tenue || stick != Vec2::ZERO;
    if stick != Vec2::ZERO {
        follow.yaw += stick.x;
        follow.pitch = (follow.pitch - stick.y).clamp(-1.5, 1.5);
    }
    // TSK-974 : camera d'action -- verrouillage sur la cible, retour automatique derriere l'avatar.
    let action = action_cam.action.as_deref().copied().unwrap_or_default();
    if action.active && !souris_tenue {
        let dt = time.delta_secs();
        let cible_pos = action_cam
            .cible
            .as_ref()
            .and_then(|c| c.0)
            .and_then(|g| action_cam.tracked.as_ref().and_then(|t| t.0.get(&g).copied()))
            .and_then(|e| action_cam.positions.get(e).ok())
            .map(|t| t.translation());
        let en_course = reseau.intention.as_deref().is_some_and(|i| i.avant || i.gauche || i.droite);
        let (duree_course, derniere_direction) = *action_cam.memoire;
        let lacet_voulu = match (action.verrouillage, cible_pos) {
            (true, Some(c)) => Some(lacet_vers(avatar_transform.translation, c)),
            _ if action.auto_rotation && en_course && duree_course > 0.8 && derniere_direction.length_squared() > 1e-4 => {
                // Camera derriere le deplacement : le vecteur de la camera au pivot est l'oppose de la direction.
                Some((-derniere_direction.x).atan2(-derniere_direction.z))
            }
            _ => None,
        };
        if let Some(v) = lacet_voulu {
            let t = 1.0 - (-3.0 * dt).exp();
            follow.yaw += ecart_angulaire(follow.yaw, v) * t;
        }
    }
    // TSK-670 : un cran pris par une fenetre de l'interface ne zoome pas.
    if molette_interface.map(|m| m.consommee).unwrap_or(false) {
        wheel.clear();
    }
    for ev in wheel.read() {
        follow.distance = (follow.distance - ev.y * 1.0).clamp(3.0, 30.0);
    }

    // TSK-943 / TSK-944 : passager ou pilote d'un vehicule, ou trajectoire imposee (vol en taxi) :
    // la pose de l'avatar vient d'ailleurs (`vehicules`, `trajectoire_imposee`) ; ni entrees, ni
    // gravite, ni sol ici -- seule la camera le suit.
    if mechanics.player_control.as_ref().is_some_and(|c| c.en_vehicule || c.en_trajectoire || c.en_cinematique) {
        if let Some(ref mut i) = reseau.intention {
            **i = crate::net_movement::IntentionDeMouvement::default();
        }
        jump_state.is_jumping = false;
        jump_state.vertical_velocity = 0.0;
        jump_state.jump_forward_velocity = Vec3::ZERO;
        // TSK-1001 : un point de vue a distance (longue-vue, oeil du faucon) deplace le foyer de la camera.
        let foyer = action_cam
            .vue_distante
            .as_ref()
            .and_then(|v| v.0)
            .and_then(|guid| action_cam.tracked.as_ref()?.0.get(&guid).copied())
            .and_then(|e| action_cam.positions.get(e).ok())
            .map(|t| t.translation())
            .unwrap_or(avatar_transform.translation);
        placer_la_camera(&mut follow, &mut cam_transform, foyer, &spatial_query, time.delta_secs());
        if let Some(s) = action_cam.secousse.as_deref_mut() {
            cam_transform.translation += s.decalage(time.delta_secs());
        }
        return;
    }

    let is_rushing = mechanics.spell_rush.as_ref().map(|r| r.is_active).unwrap_or(false);

    let (run_spd, walk_spd) = mechanics.move_speed.as_ref().map(|s| (s.run_speed, s.walk_speed)).unwrap_or((AVATAR_RUN_SPEED, AVATAR_WALK_SPEED));
    // TSK-762 : la course annoncée par le serveur inclut déjà monture et forme ; sans elle,
    // on retombe sur le bonus de monture local. Plus de bonus de forme codé en dur (TSK-813) :
    // la vitesse d'une forme n'existe que dans ce que le serveur annonce.
    let speed_mult = mechanics.server_speeds.as_ref().and_then(|v| v.facteur_de_course()).unwrap_or_else(|| {
        1.0 + mechanics.mount.as_ref().map(|m| m.speed_bonus).unwrap_or(0.0)
    });
    // TSK-949 : en vol, la vitesse de vol annoncee par le serveur.
    let speed_mult = if jump_state.en_vol { mechanics.server_speeds.as_ref().and_then(|v| v.facteur_de_vol()).unwrap_or(speed_mult) } else { speed_mult };
    let speed = if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::WalkModifier) { walk_spd } else { run_spd } * speed_mult * time.delta_secs();
    // TSK-949 : le vol n'existe que si le serveur l'a accorde (`SMSG_MOVE_SET_CAN_FLY`) ; la
    // monture volante locale (TSK-278) ne suffit plus. Retire en plein vol : on tombe.
    let peut_voler = mechanics.player_control.as_ref().is_some_and(|c| c.vol_autorise);
    if jump_state.en_vol && !peut_voler {
        jump_state.en_vol = false;
        jump_state.is_jumping = true;
        jump_state.vertical_velocity = 0.0;
    }
    let is_flying = jump_state.en_vol;
    // TSK-995 suite : etats imposes par le serveur (marche sur l'eau, chute lente, vol stationnaire, gravite coupee).
    let etats = mechanics.player_control.as_deref().map(|c| EtatsImposes { marche_sur_l_eau: c.marche_sur_l_eau, chute_lente: c.chute_lente, vol_stationnaire: c.vol_stationnaire, sans_gravite: c.sans_gravite }).unwrap_or_default();

    // TSK-762 C05 : le contrôle retiré par le serveur verrouille aussi le déplacement.
    let controle_perdu = mechanics.player_control.as_ref().is_some_and(|c| !c.peut_bouger());
    let is_movement_locked = controle_perdu || mechanics.cc.as_ref().map(|c| c.is_movement_locked()).unwrap_or(false);
    let is_feared = mechanics.cc.as_ref().map(|c| c.is_feared).unwrap_or(false);

    let water_hit = mechanics
        .water_volumes
        .as_ref()
        .and_then(|w| w.get_water_at(avatar_transform.translation));

    // TSK-742 : Hystérésis de nage évitant l'oscillation debout/nage et la nage sur terre ferme
    let is_swimming = if is_flying || etats.marche_sur_l_eau {
        false
    } else if let Some(ref w) = water_hit {
        if jump_state.nageait {
            // Maintien de nage : les pieds sont encore dans le volume et le sol est suffisamment profond
            let dans_volume = avatar_transform.translation.y <= w.water_y - 0.5;
            let sol_profond = assez_profond_pour_nager(w.water_y, jump_state.sol_precedent, true);
            dans_volume && sol_profond
        } else {
            // Entrée en nage : immersion franche requise (eau à la poitrine ou saut dans l'eau profonde)
            let assez_immerge = avatar_transform.translation.y <= w.water_y - 0.85
                || (jump_state.is_jumping && avatar_transform.translation.y <= w.water_y - 0.5);
            let sol_profond = assez_profond_pour_nager(w.water_y, jump_state.sol_precedent, false);
            assez_immerge && sol_profond
        }
    } else {
        false
    };

    if is_swimming != jump_state.nageait || (water_hit.is_some() != jump_state.dans_l_eau) {
        let (wx, wy) = crate::coords::to_world(avatar_transform.translation.x, avatar_transform.translation.z, 0.0, 0.0);
        info!(
            "[nage] nage={} eau={:?} sol={:?} pieds={:.2} (scene x={:.1} z={:.1}, relatif {wx:.1},{wy:.1})",
            is_swimming,
            water_hit.as_ref().map(|w| (w.water_y, w.kind.clone())),
            jump_state.sol_precedent,
            avatar_transform.translation.y,
            avatar_transform.translation.x,
            avatar_transform.translation.z
        );
    }
    jump_state.dans_l_eau = water_hit.is_some();
    jump_state.nageait = is_swimming;

    let yaw_rot = Quat::from_rotation_y(follow.yaw);
    let forward = yaw_rot * Vec3::NEG_Z;
    let right = yaw_rot * Vec3::X;
    let mut move_delta = Vec3::ZERO;

    // TSK-742 : Pilotage du pitch de nage sous-marine :
    // En caméra follow, follow.pitch > 0 correspond à regarder vers le bas.
    // Pour plonger vers le fond (y < 0), la composante verticale doit être inversée (-follow.pitch).
    // Si la caméra n'est que légèrement inclinée sans mouselook actif (clic droit), on nage à plat.
    let right_mouse = mouse_buttons.pressed(MouseButton::Right);
    let effective_pitch = if right_mouse || follow.pitch.abs() > 0.4 {
        -follow.pitch
    } else {
        0.0
    };

    if !is_rushing && !is_movement_locked {
        if is_feared {
            // Déplacement erratique de fuite apeurée
            let wander = (time.elapsed_secs() * 3.5).sin();
            move_delta = (forward * 0.8 + right * wander * 0.6).normalize_or_zero() * speed * 1.25;
        } else if is_swimming {
            // TSK-422 / TSK-742 : Nage 3D dans les volumes d'eau avec direction de caméra corrigée
            let swim_speed = speed * 0.67; // Vitesse de nage standard WoW (~67% de la course)
            let pitch_rot = Quat::from_rotation_x(effective_pitch);
            let swim_forward = yaw_rot * (pitch_rot * Vec3::NEG_Z);

            if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::MoveForward) {
                move_delta += swim_forward * swim_speed;
            }
            if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::MoveBackward) {
                move_delta -= forward * swim_speed;
            }
            if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::StrafeLeft) {
                move_delta -= right * swim_speed;
            }
            if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::StrafeRight) {
                move_delta += right * swim_speed;
            }

            // Émergence / Nage vers le haut
            if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::Jump) {
                move_delta += Vec3::Y * swim_speed;
            }
            // Immersion / Nage vers le fond
            if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::Descend) {
                move_delta -= Vec3::Y * swim_speed;
            }
        } else {
            if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::MoveForward) {
                move_delta += forward * speed;
            }
            if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::MoveBackward) {
                move_delta -= forward * speed;
            }
            if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::StrafeLeft) {
                move_delta -= right * speed;
            }
            if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::StrafeRight) {
                move_delta += right * speed;
            }

            // TSK-278 : Élévation verticale en vol 3D
            if is_flying {
                if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::Jump) {
                    move_delta += Vec3::Y * speed;
                }
                if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::Descend) {
                    move_delta -= Vec3::Y * speed;
                }
            }
        }
    }

    // TSK-779 / TSK-789 : suivi d'une unite (`/follow`) -- sans touche de deplacement, l'avatar marche
    // vers elle ; il se tourne vers ce deplacement et l'intention part en « avant », comme au clavier.
    let direction_de_suivi = reseau.suivi.as_ref().and_then(|s| s.direction);
    let suit = !is_rushing && !is_movement_locked && !is_feared && move_delta == Vec3::ZERO && direction_de_suivi.is_some();
    if let Some(d) = direction_de_suivi.filter(|_| suit) {
        move_delta = if is_swimming { d * speed * 0.67 } else if is_flying { d * speed } else { Vec3::new(d.x, 0.0, d.z).normalize_or_zero() * speed };
    }

    // TSK-218 / TSK-422: Déclenchement du saut (ou saut d'émergence hors de l'eau si proche de la surface)
    let jump_requested = crate::keybindings::action_just_pressed(&bindings, &keys, crate::keybindings::Action::Jump);
    let can_jump_from_water = if is_swimming {
        water_hit.as_ref().map(|w| avatar_transform.translation.y >= w.water_y - (HAUTEUR_IMMERSION_SURFACE + 0.35)).unwrap_or(false)
    } else {
        true
    };

    // TSK-919 : projection imposee par le serveur (coup de pied du Tauren, souffle) -- impulsion
    // puis accuse avec le `MovementInfo` projete (`FALLING` + bloc de saut), comme le client.
    if let Some(proj) = reseau.projection.as_mut().and_then(|p| p.0.take()) {
        jump_state.is_jumping = true;
        jump_state.vertical_velocity = proj.vitesse_z;
        // Direction monde (cos, sin) -> scene : x = -dy, z = -dx.
        jump_state.jump_forward_velocity = Vec3::new(-proj.sin, 0.0, -proj.cos) * proj.vitesse_xy;
        let expediteur = reseau.world_conn.as_ref().and_then(|c| c.handle.lock().ok()).and_then(|g| g.as_ref().map(|h| h.commands_tx.clone()));
        if let (Some(handle), Some(origin)) = (expediteur, reseau.origine_du_monde.as_deref()) {
            let (wx, wy) = crate::coords::to_world(avatar_transform.translation.x, avatar_transform.translation.z, origin.x, origin.y);
            let info = quest3d_net::world::movement::MovementInfo {
                x: wx,
                y: wy,
                z: avatar_transform.translation.y,
                orientation: crate::net_movement::orientation_serveur(avatar_transform.rotation, M2_YAW_OFF),
                flags: quest3d_net::world::movement::drapeaux::FALLING,
                saut: Some(quest3d_net::world::movement::Saut { vitesse_z: proj.vitesse_z, sin: proj.sin, cos: proj.cos, vitesse_xy: proj.vitesse_xy }),
                ..Default::default()
            };
            let _ = handle.send(quest3d_net::world::WorldCommand::KnockBackAck { compteur: proj.compteur, info });
        }
    }

    // TSK-949 : decollage -- sauter avec le vol accorde (au sol ou en chute) met en vol.
    if jump_requested && peut_voler && !jump_state.en_vol && !is_swimming {
        jump_state.en_vol = true;
        jump_state.is_jumping = false;
        jump_state.vertical_velocity = 0.0;
        jump_state.jump_forward_velocity = Vec3::ZERO;
    }
    let is_flying = jump_state.en_vol;

    if jump_requested && !jump_state.is_jumping && !jump_state.en_vol && can_jump_from_water {
        jump_state.is_jumping = true;
        jump_state.vertical_velocity = if is_swimming { 6.2 } else { 7.2 }; // Impulsion de saut verticale (m/s)
        if move_delta.length_squared() > 1e-6 {
            // Saut en course : capture du vecteur vitesse horizontal
            jump_state.jump_forward_velocity = Vec3::new(move_delta.x, 0.0, move_delta.z) / time.delta_secs();
        } else {
            // Saut statique sur place
            jump_state.jump_forward_velocity = Vec3::ZERO;
        }
    }

    let avatar_from = avatar_transform.translation;
    // TSK-995 suite : la capsule suit la hauteur de collision imposee.
    let echelle = mechanics.player_control.as_deref().map_or(1.0, |c| echelle_de_collision(c.hauteur_de_collision));
    let collision_from = avatar_from + Vec3::new(0.0, DEMI_HAUTEUR_DU_JOUEUR * echelle, 0.0);

    // Déplacement horizontal : au sol via move_delta, en l'air via l'inertie ou le contrôle
    let effective_move = if jump_state.is_jumping {
        if move_delta.length_squared() > 1e-6 {
            move_delta
        } else {
            jump_state.jump_forward_velocity * time.delta_secs()
        }
    } else {
        move_delta
    };

    // TSK-919 : ce que le joueur fait a cette image, pour `send_movement_system`.
    if let Some(ref mut i) = reseau.intention {
        let dt = time.delta_secs().max(1e-4);
        let a = |action| crate::keybindings::action_pressed(&bindings, &keys, action);
        **i = crate::net_movement::IntentionDeMouvement {
            avant: a(crate::keybindings::Action::MoveForward) || suit,
            arriere: a(crate::keybindings::Action::MoveBackward),
            gauche: a(crate::keybindings::Action::StrafeLeft),
            droite: a(crate::keybindings::Action::StrafeRight),
            marche: a(crate::keybindings::Action::WalkModifier),
            nage: is_swimming,
            en_l_air: jump_state.is_jumping && !is_flying,
            vitesse_xy: Vec2::new(effective_move.x, effective_move.z).length() / dt,
            vitesse_z: jump_state.vertical_velocity,
            peut_voler,
            marche_sur_l_eau: etats.marche_sur_l_eau,
            chute_lente: etats.chute_lente,
            vol_stationnaire: etats.vol_stationnaire,
            sans_gravite: etats.sans_gravite,
            vol: is_flying,
            monte: is_flying && a(crate::keybindings::Action::Jump),
            descend: is_flying && a(crate::keybindings::Action::Descend),
        };
    }

    let (mut applied, mut blocking_hit) = move_and_slide(&spatial_query, collision_from, effective_move, echelle);
    // TSK-842 : une marche basse (trottoir, premiere marche) bloquait la capsule et obligeait a sauter.
    if blocking_hit.is_some()
        && !jump_state.is_jumping
        && !is_swimming
        && !is_flying
        && Vec2::new(effective_move.x, effective_move.z).length_squared() > 1e-8
        && Vec2::new(applied.x, applied.z).length_squared() < 0.81 * Vec2::new(effective_move.x, effective_move.z).length_squared()
    {
        if let Some(monte) = tenter_la_marche(&spatial_query, collision_from, effective_move, echelle) {
            applied = monte;
            blocking_hit = None;
        }
    }
    avatar_transform.translation = avatar_from + applied;

    if let Some(hit) = blocking_hit {
        if hit.distance < WALL_SKIN {
            let push_dir = Vec3::new(hit.normal1.x, 0.0, hit.normal1.z);
            if push_dir.length_squared() > 1e-6 {
                avatar_transform.translation += push_dir.normalize() * (WALL_SKIN - hit.distance);
            }
        }
    }

    avatar_transform.rotation = cap_apres_deplacement(avatar_transform.rotation, move_delta);

    // TSK-370 : Mise à jour du timer de stabilisation au spawn
    if let Some(ref mut stab) = mechanics.spawn_stab {
        stab.timer.tick(time.delta());
    }

    let prev_avatar_y = avatar_transform.translation.y;
    let mut vertical_drop = 0.0;

    // TSK-218 / TSK-440 : Gravité et déplacement vertical du saut
    if jump_state.is_jumping {
        jump_state.vertical_velocity = vitesse_verticale_apres_gravite(jump_state.vertical_velocity, time.delta_secs(), &etats);
        let dy = jump_state.vertical_velocity * time.delta_secs();
        avatar_transform.translation.y += dy;
        vertical_drop = -dy.min(0.0);
    }

    // TSK-422 / TSK-742 : Si en train de nager et retombant sous la surface de l'eau, stopper le saut
    if is_swimming && jump_state.is_jumping && jump_state.vertical_velocity <= 0.0 {
        if let Some(ref w) = water_hit {
            if avatar_transform.translation.y <= w.water_y - HAUTEUR_IMMERSION_SURFACE {
                jump_state.is_jumping = false;
                jump_state.vertical_velocity = 0.0;
                jump_state.jump_forward_velocity = Vec3::ZERO;
            }
        }
    }

    // TSK-219 / TSK-378 : Détection du sol par multi-raycasts verticaux descendants
    // (sonde centrale + sondes déportées avant/arrière/gauche/droite) pour combler
    // les coutures/micro-failles entre deux maillages ou colliders WMO/M2 adjacents (ex: ponton -> maison sur pilotis).
    const MAX_GROUND_HITS: u32 = 8;
    let filter = SpatialQueryFilter::default();
    let probe_height = if jump_state.is_jumping {
        (0.9 + vertical_drop + 1.2).max(3.0)
    } else {
        0.9
    };
    let center = avatar_transform.translation + Vec3::Y * probe_height;

    let probe_offsets = [
        Vec3::ZERO,
        Vec3::new(0.18, 0.0, 0.0),
        Vec3::new(-0.18, 0.0, 0.0),
        Vec3::new(0.0, 0.0, 0.18),
        Vec3::new(0.0, 0.0, -0.18),
    ];

    let mut best_target_y: Option<f32> = None;
    let max_allowed_y = if jump_state.is_jumping {
        prev_avatar_y + 1.2
    } else {
        // TSK-842 : +0,3 laissait l'avatar monter par a-coups sur tout ce qui avait jusqu'a 0,9 m (rebord, tonneau, socle) ;
        // la limite est celle de la marche (`MAX_STEP_UP`).
        avatar_transform.translation.y + MAX_STEP_UP + 0.05
    };

    for offset in probe_offsets {
        let origin = center + offset;
        let hits = spatial_query.ray_hits(origin, Dir3::NEG_Y, f32::MAX, MAX_GROUND_HITS, true, &filter);
        for h in &hits {
            if h.normal.y >= MAX_SLOPE_NORMAL_Y {
                let candidate_y = origin.y - h.distance + AVATAR_HALF_HEIGHT;
                if candidate_y <= max_allowed_y {
                    if let Some(cur_best) = best_target_y {
                        if candidate_y > cur_best {
                            best_target_y = Some(candidate_y);
                        }
                    } else {
                        best_target_y = Some(candidate_y);
                    }
                }
            }
        }
    }

    // TSK-995 suite : la surface de l'eau porte (marche sur l'eau) ; le vol stationnaire releve le sol.
    best_target_y = sol_avec_etats(best_target_y, water_hit.as_ref().map(|w| w.water_y + AVATAR_HALF_HEIGHT), max_allowed_y, &etats);

    // Sonde de secours haute : UNIQUEMENT si aucun sol n'a été détecté sous les pieds (ex: spawn dans le vide / chargement)
    if best_target_y.is_none() {
        let high_origin = avatar_transform.translation + Vec3::Y * 15.0;
        let hits = spatial_query.ray_hits(high_origin, Dir3::NEG_Y, 40.0, MAX_GROUND_HITS, true, &filter);
        // TSK-469 : Cherche le sol valide sous les pieds ou le plus proche du niveau actuel de l'avatar
        // sans JAMAIS sélectionner un toit, une poutre ou un élément de décor suspendu au-dessus.
        let mut best_recovery: Option<(f32, f32)> = None;
        for h in &hits {
            if h.normal.y >= MAX_SLOPE_NORMAL_Y {
                let candidate_y = high_origin.y - h.distance + AVATAR_HALF_HEIGHT;
                if candidate_y <= avatar_transform.translation.y + MAX_STEP_UP + 0.5 {
                    let diff = (candidate_y - avatar_transform.translation.y).abs();
                    if let Some((_, best_diff)) = best_recovery {
                        if diff < best_diff {
                            best_recovery = Some((candidate_y, diff));
                        }
                    } else {
                        best_recovery = Some((candidate_y, diff));
                    }
                }
            }
        }
        if let Some((rec_y, _)) = best_recovery {
            best_target_y = Some(rec_y);
        }
    }

    // TSK-830 : sonde « aucun sol » (une ligne toutes les ~5 s) : touches brutes du rayon vers le bas, avec
    // et sans la contrainte de pente, pour distinguer « pas de collider » de « collider hors portee ».
    if best_target_y.is_none() {
        use std::sync::atomic::{AtomicU32, Ordering};
        static COMPTEUR: AtomicU32 = AtomicU32::new(0);
        if COMPTEUR.fetch_add(1, Ordering::Relaxed).is_multiple_of(300) {
            let toutes = spatial_query.ray_hits(center, Dir3::NEG_Y, f32::MAX, 8, true, &filter);
            info!(
                "[sol] aucun sol retenu sous l'avatar (y={:.1}) : {} touche(s) brute(s) {:?}",
                avatar_transform.translation.y,
                toutes.len(),
                toutes.iter().map(|h| (h.distance, h.normal.y)).collect::<Vec<_>>()
            );
        }
    }

    let spawn_queue_busy = mechanics._spawn_queue.as_ref().map(|q| q.is_active()).unwrap_or(false);
    let maintien = mechanics.spawn_stab.as_ref().and_then(|s| s.maintien(spawn_queue_busy));
    let is_stabilizing = mechanics.spawn_stab
        .as_ref()
        .map(|s| !s.settled && (!s.timer.is_finished() || best_target_y.is_none() || spawn_queue_busy))
        .unwrap_or(false);

    jump_state.sol_precedent = best_target_y.map(|y| y - AVATAR_HALF_HEIGHT);
    if jump_state.en_vol {
        // TSK-949 : en vol, le sol ne retient pas ; on atterrit en descendant jusqu'a lui.
        if let Some(target_y) = best_target_y {
            if avatar_transform.translation.y <= target_y + 0.2 {
                avatar_transform.translation.y = target_y;
                if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::Descend) {
                    jump_state.en_vol = false;
                }
            }
        }
    } else if let Some(target_y) = best_target_y {
        let spawn_y_opt = mechanics.spawn_stab.as_ref().and_then(|s| s.spawn_scene_y);

        // Sauvetage immédiat si l'avatar est sous la surface du sol
        if avatar_transform.translation.y < target_y - 0.05 {
            avatar_transform.translation.y = target_y;
            jump_state.is_jumping = false;
            jump_state.vertical_velocity = 0.0;
            jump_state.jump_forward_velocity = Vec3::ZERO;
            if let Some(ref mut s) = mechanics.spawn_stab {
                s.settled = true;
            }
        } else if jump_state.is_jumping {
            // En vol/chute : atterrissage dès qu'on descend et qu'on touche le sol
            if jump_state.vertical_velocity <= 0.0 && avatar_transform.translation.y <= target_y + 0.15 {
                avatar_transform.translation.y = target_y;
                jump_state.is_jumping = false;
                jump_state.vertical_velocity = 0.0;
                jump_state.jump_forward_velocity = Vec3::ZERO;
                if let Some(ref mut s) = mechanics.spawn_stab {
                    s.settled = true;
                }
            }
        } else if is_swimming {
            // TSK-422 / TSK-742 : Flottaison et limitation à la surface / au lit d'eau
            if let Some(ref w) = water_hit {
                let max_surface_y = w.water_y - HAUTEUR_IMMERSION_SURFACE;
                if avatar_transform.translation.y > max_surface_y {
                    avatar_transform.translation.y = max_surface_y;
                } else if !crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::Descend)
                    && effective_pitch >= -0.1
                {
                    // Flottabilité passive douce vers la surface
                    let dy = (max_surface_y - avatar_transform.translation.y).min(1.5 * time.delta_secs());
                    avatar_transform.translation.y += dy;
                }
            }
            if avatar_transform.translation.y < target_y {
                avatar_transform.translation.y = target_y;
            }
        } else if is_stabilizing {
            // TSK-370 : En stabilisation, se caler sur le sol dès qu'il est proche
            if let Some(spawn_y) = spawn_y_opt {
                if target_y >= spawn_y - 0.6 {
                    avatar_transform.translation.y = target_y;
                    if let Some(ref mut s) = mechanics.spawn_stab {
                        s.settled = true;
                    }
                } else {
                    avatar_transform.translation.y = spawn_y;
                }
            } else {
                avatar_transform.translation.y = target_y;
                if let Some(ref mut s) = mechanics.spawn_stab {
                    s.settled = true;
                }
            }
        } else {
            // Au sol (hors saut et hors stabilisation) : ajustement fluide de hauteur et marches
            let diff = target_y - avatar_transform.translation.y;
            if diff > -MAX_STEP_DOWN {
                jump_state.suspendu_depuis = 0.0;
            }
            if diff.abs() < 1e-4 {
                // Déjà à bonne hauteur
            } else if diff > 0.0 {
                // Montée de pente ou marche
                if diff <= MAX_STEP_UP {
                    avatar_transform.translation.y = target_y;
                } else {
                    avatar_transform.translation.y += MAX_STEP_UP;
                }
            } else {
                // Descente (-diff > 0.0)
                let drop = -diff;
                if drop <= MAX_STEP_DOWN {
                    // Descente de marche ou pente douce : ajustement direct
                    avatar_transform.translation.y = target_y;
                } else if effective_move.length_squared() > 1e-6 {
                    // TSK-378 : Le sol est trop bas (> MAX_STEP_DOWN) -> le joueur a marché dans le vide / falaise.
                    jump_state.is_jumping = true;
                    jump_state.vertical_velocity = 0.0;
                    jump_state.jump_forward_velocity = move_delta / time.delta_secs();
                    jump_state.suspendu_depuis = 0.0;
                } else if maintien.is_none() {
                    // TSK-842 : immobile, le sol mesure est tres en dessous (teleportation, porte traversee, entite posee en l'air) :
                    // apres un court delai (colliders en cours de chargement), l'avatar tombe au lieu de rester suspendu.
                    jump_state.suspendu_depuis += time.delta_secs();
                    if jump_state.suspendu_depuis >= DELAI_AVANT_CHUTE {
                        jump_state.is_jumping = true;
                        jump_state.vertical_velocity = 0.0;
                        jump_state.jump_forward_velocity = Vec3::ZERO;
                        jump_state.suspendu_depuis = 0.0;
                    }
                } else if let Some(spawn_y) = maintien {
                    // Le joueur ne bouge pas et le sol détecté est un abîme (> MAX_STEP_DOWN) sous ses pieds :
                    // les colliders locaux (WMO, ponton, arbre géant) sont probablement encore en cours de streaming.
                    // Maintenir l'avatar à sa hauteur sans le faire chuter dans le vide.
                    avatar_transform.translation.y = spawn_y;
                }
            }
        }
    } else if let Some(spawn_y) = maintien {
        // Aucun sol détecté du tout (tile en cours de chargement) -> maintenir fermement sur spawn_y sans chuter
        avatar_transform.translation.y = spawn_y;
        jump_state.is_jumping = false;
        jump_state.vertical_velocity = 0.0;
    } else if !jump_state.is_jumping && !is_swimming {
        // TSK-1186 : aucun sol, stabilisation finie (au-dessus de l'eau sans collider dessous, du vide) :
        // l'avatar tombe, l'eau le recoit.
        jump_state.is_jumping = true;
        jump_state.vertical_velocity = 0.0;
        jump_state.jump_forward_velocity = Vec3::ZERO;
    }

    // TSK-974 : memoire de course (duree sans souris, direction horizontale du dernier deplacement).
    {
        let deplacement = avatar_transform.translation - position_avant;
        let horizontal = Vec3::new(deplacement.x, 0.0, deplacement.z);
        let en_course = reseau.intention.as_deref().is_some_and(|i| i.avant || i.gauche || i.droite);
        let (duree, direction) = &mut *action_cam.memoire;
        if en_course && !souris_tenue {
            *duree += time.delta_secs();
        } else {
            *duree = 0.0;
        }
        if horizontal.length_squared() > 1e-6 {
            *direction = horizontal.normalize();
        }
    }
    let epaule = action_cam.action.as_deref().filter(|a| a.active).map(|a| a.epaule * 1.2).unwrap_or(0.0);
    placer_la_camera_avec_epaule(&mut follow, &mut cam_transform, avatar_transform.translation, &spatial_query, time.delta_secs(), epaule);
    // TSK-995 : secousse de camera (`SMSG_CAMERA_SHAKE`).
    if let Some(s) = action_cam.secousse.as_deref_mut() {
        cam_transform.translation += s.decalage(time.delta_secs());
    }
}

/// Place la camera autour de l'avatar : pivot a hauteur des yeux, orbite (lacet, tangage,
/// distance), rapprochee devant un obstacle entre les deux.
fn placer_la_camera(follow: &mut FollowCamera, cam_transform: &mut Transform, avatar_translation: Vec3, spatial_query: &SpatialQuery, dt: f32) {
    placer_la_camera_avec_epaule(follow, cam_transform, avatar_translation, spatial_query, dt, 0.0)
}

/// TSK-974 : meme placement, le pivot decale de `epaule` metres vers la droite de la camera.
fn placer_la_camera_avec_epaule(follow: &mut FollowCamera, cam_transform: &mut Transform, avatar_translation: Vec3, spatial_query: &SpatialQuery, dt: f32, epaule: f32) {
    // La droite de la camera, perpendiculaire au lacet dans le plan horizontal.
    let droite = Vec3::new(follow.yaw.cos(), 0.0, -follow.yaw.sin());
    let pivot = avatar_translation + Vec3::new(0.0, EYE_HEIGHT, 0.0) + droite * epaule;
    // Already unit-length: cos^2(pitch)*(sin^2+cos^2)(yaw) + sin^2(pitch) = 1.
    let dir = Vec3::new(
        follow.pitch.cos() * follow.yaw.sin(),
        follow.pitch.sin(),
        follow.pitch.cos() * follow.yaw.cos(),
    );
    let Ok(cam_dir) = Dir3::new(dir) else {
        return;
    };

    // Ray-march pivot -> desired camera position: catches any obstruction
    // between the avatar and the camera (a wall behind the avatar, terrain,
    // ...), not just straight-down ground clipping like the old check.
    let collision_distance = spatial_query
        .cast_ray(pivot, cam_dir, follow.distance, true, &SpatialQueryFilter::default())
        .map(|hit| (hit.distance - CAMERA_COLLISION_SKIN).max(0.0));
    let target_distance = collision_distance
        .map(|d| d.min(follow.distance))
        .unwrap_or(follow.distance);

    if target_distance < follow.current_distance {
        // Pulling in for an obstruction: snap immediately rather than
        // easing, so the camera never clips through geometry even for a
        // single frame.
        follow.current_distance = target_distance;
    } else {
        let t = 1.0 - (-DISTANCE_EASE_RATE * dt).exp();
        follow.current_distance += (target_distance - follow.current_distance) * t;
    }

    let cam_pos = pivot + *cam_dir * follow.current_distance;
    cam_transform.translation = cam_pos;
    *cam_transform = cam_transform.looking_at(pivot, Vec3::Y);
}

/// TSK-189 / TSK-245 / TSK-383 : Système universel de pilotage des animations du joueur local,
/// fonctionnant quel que soit le mode de caméra actif (FPS, Follow, Orbit).
/// `AnimationData.dbc` : `ReadySpellOmni`.
const ANIM_READY_SPELL_OMNI: u32 = 52;

/// `UnitStandStateType` (3.3.5a) : 3 dormir, 7 mort, 8 a genoux, les autres valeurs non nulles sont assises
/// (sol ou sieges 1, 2, 4, 5, 6).
fn posture_vers_animation(posture: u8) -> AvatarAnimState {
    match posture {
        3 => AvatarAnimState::Sleep,
        7 => AvatarAnimState::Dead,
        8 => AvatarAnimState::Kneel,
        _ => AvatarAnimState::Sit,
    }
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn drive_avatar_animation_system(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<crate::keybindings::KeyBindings>,
    auto_attacking: Option<Res<crate::combat_target::AutoAttacking>>,
    spell_rush: Option<Res<crate::spell_ui::ActiveSpellRush>>,
    jump_state: Option<Res<PlayerJumpState>>,
    player_casting: Option<Res<crate::spell_mechanics::PlayerCastingState>>,
    mut anims: ResMut<AvatarAnimations>,
    mut anim_players: Query<&mut AnimationPlayer>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    visuels: (Option<Res<crate::icon_cache::IconCache>>, Option<Res<crate::spell_sounds::SonsDesSorts>>),
    stats: Option<Res<crate::net_entities::PlayerStats>>,
) {
    let monte = stats.as_ref().and_then(|s| s.mount_display_id).is_some_and(|d| d != 0);
    let _chrono = crate::profil_systemes::Chrono::demarrer("drive_avatar_animation_system");
    // TSK-1029 : posture du serveur (`SMSG_STANDSTATE_UPDATE`, 0 debout) ; jusqu'ici jamais jouee.
    let posture = lua_runtime.as_ref().and_then(|r| r.0.try_read().ok().map(|e| e.state.read().posture)).unwrap_or(0);
    // Gestion du timer d'action de combat (attaque, coup reçu, incantation de sort)
    if let Some(ref mut timer) = anims.action_timer {
        timer.tick(time.delta());
        if timer.is_finished() {
            anims.action_timer = None;
        }
    }

    let is_rushing = spell_rush.as_ref().map(|r| r.is_active).unwrap_or(false);
    let is_jumping = jump_state.as_ref().map(|j| j.is_jumping).unwrap_or(false);
    let is_casting = player_casting.as_ref().map(|c| c.is_casting).unwrap_or(false);

    // La decision de nage est celle du deplacement (profondeur au-dessus du
    // sol comprise) : la recalculer ici sans le sol faisait nager l'avatar
    // sur un pont alors qu'il marchait.
    let is_swimming = jump_state.as_ref().is_some_and(|j| j.nageait);

    let is_moving = is_rushing
        || crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::MoveForward)
        || crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::MoveBackward)
        || crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::StrafeLeft)
        || crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::StrafeRight);

    if is_moving || is_jumping {
        anims.is_resting = false;
    }

    // TSK-1139 : l'animation d'incantation est celle du kit de precast du sort (`SpellVisualKit`) : `SPELL_START`
    // pose `Spellcast` par `trigger_spellcast`, l'omni (portails...) la remplace ici.
    let incantation = {
        let precast = player_casting.as_ref().filter(|_| is_casting).and_then(|c| {
            let visuel = visuels.0.as_ref()?.visuel_du_sort(c.spell_id)?;
            visuels.1.as_ref()?.anim_de_precast(visuel)
        });
        if precast == Some(ANIM_READY_SPELL_OMNI) { AvatarAnimState::SpellcastOmni } else { AvatarAnimState::Spellcast }
    };
    // TSK-1444 : un coup ou une blessure en marchant ou en courant se jouent sur le haut du corps, les jambes
    // gardent l'allure (comme le client officiel). Sans melange possible (saut, nage, monture, modele sans
    // colonne), la course l'emporte : l'avatar glissait sinon au sol dans la pose d'attaque (d0cb9dc1).
    let allure = (is_moving && !monte && !is_jumping && !is_swimming).then(|| {
        if !is_rushing && crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::WalkModifier) {
            AvatarAnimState::Walk
        } else {
            AvatarAnimState::Run
        }
    });
    let geste_du_haut = anims.action_timer.is_some()
        && matches!(anims.current, AvatarAnimState::Attack | AvatarAnimState::Attack2H | AvatarAnimState::AttackBow | AvatarAnimState::Wound);
    let jambes = allure.filter(|_| geste_du_haut && anims.melange.is_some());
    if is_moving && geste_du_haut && jambes.is_none() {
        anims.action_timer = None;
    }
    let action_en_cours = anims.action_timer.is_some();
    let desired_anim = if monte {
        AvatarAnimState::Mount
    } else if action_en_cours {
        if anims.current == AvatarAnimState::Spellcast { incantation } else { anims.current }
    } else if is_casting {
        incantation
    } else if is_jumping {
        AvatarAnimState::JumpLoop
    } else if is_swimming {
        if is_moving
            || crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::Jump)
            || crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::Descend)
        {
            AvatarAnimState::Swim
        } else {
            AvatarAnimState::SwimIdle
        }
    } else if is_rushing {
        AvatarAnimState::Run
    } else if is_moving {
        if crate::keybindings::action_pressed(&bindings, &keys, crate::keybindings::Action::WalkModifier) {
            AvatarAnimState::Walk
        } else {
            AvatarAnimState::Run
        }
    } else if posture != 0 {
        posture_vers_animation(posture)
    } else if anims.is_resting {
        anims.current
    } else if auto_attacking.as_ref().map(|a| a.0).unwrap_or(false) {
        AvatarAnimState::CombatReady
    } else {
        AvatarAnimState::Idle
    };

    if desired_anim != anims.current {
        // Diagnostic de la pose couchee apres la nage (2026-11-05) : chaque changement d'animation
        // de l'avatar, avec les etats qui l'ont choisi.
        info!(
            "[anim] {:?} -> {desired_anim:?} (saut={is_jumping} nage={is_swimming} mouvement={is_moving} repos={} action={})",
            anims.current,
            anims.is_resting,
            anims.action_timer.is_some()
        );
    }
    if desired_anim != anims.current || anims.action_timer.is_some() {
        if anims.player_entities.is_empty() {
            warn!("drive_avatar_animation_system: aucun AnimationPlayer attaché (player_entities vide), impossible de jouer {desired_anim:?}");
        } else {
            // TSK-1444 : avec `jambes`, deux noeuds masques jouent ensemble : le geste en haut, l'allure en bas.
            let (node, node_jambes) = match (jambes, anims.melange.as_ref()) {
                (Some(allure), Some(m)) => (m.haut[desired_anim as usize], Some(m.bas[allure as usize])),
                _ => (anims.node_for_state(desired_anim), None),
            };
            // L'allure en cours (pleine ou masquee), pour reprendre les jambes au meme pas.
            let allure_jouee = allure.map(|a| {
                let mut n = vec![anims.node_for_state(a)];
                n.extend(anims.melange.as_ref().map(|m| m.bas[a as usize]));
                n
            });
            // Le geste en cours (plein ou masque), pour ne pas le reprendre au debut quand l'allure change.
            let geste_joue = anims.action_timer.is_some().then(|| {
                let mut n = vec![anims.node_for_state(desired_anim)];
                n.extend(anims.melange.as_ref().map(|m| m.haut[desired_anim as usize]));
                n
            });
            for &player_entity in &anims.player_entities {
                if let Ok(mut player) = anim_players.get_mut(player_entity) {
                    let a_jour = player.is_playing_animation(node) && node_jambes.is_none_or(|j| player.is_playing_animation(j));
                    if a_jour {
                        continue;
                    }
                    let temps = |noeuds: &Option<Vec<AnimationNodeIndex>>| {
                        noeuds.iter().flatten().find_map(|&n| player.animation(n).map(|a| a.seek_time()))
                    };
                    let (pas, geste) = (temps(&allure_jouee), temps(&geste_joue));
                    player.stop_all();
                    if anims.action_timer.is_some() {
                        player.play(node);
                    } else {
                        player.play(node).repeat();
                    }
                    let reprise = node_jambes.or((Some(desired_anim) == allure).then_some(node));
                    if let Some(j) = node_jambes {
                        player.play(j).repeat();
                    }
                    for (n, t) in [(reprise, pas), (geste_joue.as_ref().map(|_| node), geste)] {
                        if let (Some(n), Some(t)) = (n, t) {
                            if let Some(a) = player.animation_mut(n) {
                                a.seek_to(t);
                            }
                        }
                    }
                } else {
                    warn!("drive_avatar_animation_system: entité AnimationPlayer {player_entity:?} introuvable (despawnée ?)");
                }
            }
        }
        anims.current = desired_anim;
    }
}


#[cfg(test)]
mod tests_melange {
    use super::*;
    use crate::m2_anim_loader::{Melange, ALL_AVATAR_STATES};

    fn n(i: usize) -> AnimationNodeIndex {
        AnimationNodeIndex::new(i)
    }

    /// Deux frames de `drive_avatar_animation_system` apres une attaque (ou une incantation), touche W
    /// tenue ou non ; rend les noeuds joues.
    fn noeuds_apres_attaque(avancer: bool, incantation: bool) -> Vec<usize> {
        let mut app = App::new();
        app.init_resource::<Time>().init_resource::<ButtonInput<KeyCode>>().init_resource::<crate::keybindings::KeyBindings>();
        if incantation {
            app.insert_resource(crate::spell_mechanics::PlayerCastingState { is_casting: true, ..Default::default() });
        }
        let joueur = app.world_mut().spawn(AnimationPlayer::default()).id();
        let k = ALL_AVATAR_STATES.len();
        let mut anims = AvatarAnimations {
            graph: Handle::default(),
            nodes: (0..k).map(n).collect(),
            player_entities: vec![joueur],
            current: AvatarAnimState::Idle,
            action_timer: None,
            is_resting: false,
            melange: Some(Melange { bas: (0..k).map(|i| n(100 + i)).collect(), haut: (0..k).map(|i| n(200 + i)).collect() }),
        };
        if incantation {
            anims.trigger_spellcast(1.0);
        } else {
            anims.trigger_attack(1.0);
        }
        app.insert_resource(anims);
        if avancer {
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyW);
        }
        app.add_systems(Update, drive_avatar_animation_system);
        app.update();
        app.update();
        let mut joues: Vec<usize> =
            app.world().get::<AnimationPlayer>(joueur).unwrap().playing_animations().map(|(i, _)| i.index()).collect();
        joues.sort();
        joues
    }

    /// TSK-1444 : en courant, l'attaque se joue sur le haut du corps et la course sur les jambes ; immobile,
    /// l'attaque en corps entier (C02) ; l'incantation, elle, reste en corps entier (C03).
    #[test]
    fn tsk1444_attaque_en_courant_melangee() {
        let (attaque, course) = (AvatarAnimState::Attack as usize, AvatarAnimState::Run as usize);
        assert_eq!(noeuds_apres_attaque(true, false), vec![100 + course, 200 + attaque]);
        assert_eq!(noeuds_apres_attaque(false, false), vec![attaque]);
        assert_eq!(noeuds_apres_attaque(true, true), vec![AvatarAnimState::Spellcast as usize]);
    }
}

#[cfg(test)]
mod tests_posture {
    use super::*;

    /// TSK-1029 : la posture du serveur devient une animation (assis, dormir, a genoux).
    #[test]
    fn tsk1029_la_posture_du_serveur_choisit_l_animation() {
        assert_eq!(
            [1u8, 2, 3, 8].map(posture_vers_animation),
            [AvatarAnimState::Sit, AvatarAnimState::Sit, AvatarAnimState::Sleep, AvatarAnimState::Kneel]
        );
    }
}

#[cfg(test)]
mod tests_nage {
    use super::assez_profond_pour_nager;

    /// Un pont a 0.4 au-dessus de l'eau ne fait pas nager ; un canal de 3 de
    /// fond si ; une fois dans l'eau, on nage jusqu'a 0.8 de fond.
    #[test]
    fn tsk732_la_collision_conserve_la_descente_et_la_remontee_libres() {
        use bevy::ecs::system::SystemState;
        use avian3d::prelude::*;
        use bevy::prelude::*;
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default(), PhysicsPlugins::default()));
        app.init_asset::<Mesh>();
        app.update();
        let mut state = SystemState::<SpatialQuery>::new(app.world_mut());
        let query = state.get(app.world()).unwrap();
        for delta in [Vec3::new(0.0, -0.25, 0.0), Vec3::new(0.1, 0.25, -0.1)] {
            let (applied, _) = super::move_and_slide(&query, Vec3::ZERO, delta, 1.0);
            assert!((applied - delta).length() < 0.0001, "mouvement vertical perdu : {applied:?}, attendu {delta:?}");
        }
    }

    /// TSK-1019 C07 (avian 0.8) : un decor dont le collider sort du sommeil arrete de nouveau la
    /// capsule ; rendormi, il ne l'arrete plus ; reveille une seconde fois, il l'arrete encore.
    /// Le sommeil et le reveil passent par `colliders_de_proximite_system`, le blocage par
    /// `move_and_slide`, comme en jeu.
    #[test]
    fn tsk1019_un_collider_reveille_arrete_de_nouveau_l_avatar() {
        use crate::placements::{colliders_de_proximite_system, ColliderDeDoodad, ColliderEnSommeil};
        use avian3d::prelude::*;
        use bevy::ecs::system::SystemState;
        use bevy::prelude::*;
        use bevy::time::TimeUpdateStrategy;
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            TransformPlugin,
            AssetPlugin::default(),
            bevy::mesh::MeshPlugin,
            PhysicsPlugins::default(),
        ));
        // avian 0.8 cree ses ressources de diagnostic dans `Plugin::finish` : un test qui n'appelle
        // pas `App::run` doit le faire lui-meme, sinon `update_moved_collider_aabbs` et
        // `raycast`/`shapecast` echouent (`ColliderTreeDiagnostics`, `SpatialQueryDiagnostics`).
        app.finish();
        app.cleanup();
        app.insert_resource(TimeUpdateStrategy::ManualDuration(quest3d_plateforme::time::Duration::from_millis(300)));
        app.add_systems(Update, colliders_de_proximite_system);
        let pres = Transform::from_xyz(0.0, 0.0, 0.0);
        let avatar = app.world_mut().spawn((pres, GlobalTransform::from(pres), super::Avatar)).id();
        // Mur de 1 x 4 x 4 a 3 yards devant l'avatar, ne en sommeil comme tout decor.
        let mur = Transform::from_xyz(3.0, 0.0, 0.0);
        let decor = app
            .world_mut()
            .spawn((mur, GlobalTransform::from(mur), ColliderEnSommeil(Collider::cuboid(1.0, 4.0, 4.0)), ColliderDeDoodad))
            .id();
        let avancer = |app: &mut App| {
            for _ in 0..3 {
                app.update();
            }
            let mut state = SystemState::<SpatialQuery>::new(app.world_mut());
            let query = state.get(app.world()).unwrap();
            super::move_and_slide(&query, Vec3::ZERO, Vec3::new(5.0, 0.0, 0.0), 1.0).0.x
        };
        let x = avancer(&mut app);
        assert!(app.world().get::<Collider>(decor).is_some(), "decor reveille");
        assert!(x < 2.5, "le mur reveille arrete la capsule (x = {x})");
        let loin = Transform::from_xyz(10_000.0, 0.0, 0.0);
        app.world_mut().entity_mut(avatar).insert((loin, GlobalTransform::from(loin)));
        let x = avancer(&mut app);
        assert!(app.world().get::<ColliderEnSommeil>(decor).is_some(), "decor rendormi");
        assert!((x - 5.0).abs() < 1e-3, "rendormi, le mur ne bloque plus (x = {x})");
        app.world_mut().entity_mut(avatar).insert((pres, GlobalTransform::from(pres)));
        let x = avancer(&mut app);
        assert!(app.world().get::<Collider>(decor).is_some(), "decor reveille une seconde fois");
        assert!(x < 2.5, "reveille de nouveau, le mur arrete encore la capsule (x = {x})");
    }

    /// TSK-1186 : la hauteur de depart ne tient l'avatar que pendant la stabilisation ; ensuite (minuterie
    /// finie, rien en chargement) il n'est plus maintenu, et tombe.
    #[test]
    fn le_maintien_sans_sol_finit_avec_la_stabilisation() {
        let mut s = super::SpawnStabilization::default();
        assert_eq!(s.maintien(false), None, "jamais teleporte : rien a tenir");
        s.trigger(40.0);
        assert_eq!(s.maintien(false), Some(40.0), "minuterie en cours");
        s.timer.tick(quest3d_plateforme::time::Duration::from_secs(9));
        assert_eq!(s.maintien(true), Some(40.0), "decors encore en chargement");
        assert_eq!(s.maintien(false), None, "stabilisation finie : plus de maintien");
    }

    #[test]
    fn la_nage_depend_de_l_eau_au_dessus_du_sol() {
        assert!(!assez_profond_pour_nager(95.5, Some(95.9), false), "pont");
        assert!(!assez_profond_pour_nager(95.5, Some(94.6), false), "place au ras de l'eau");
        assert!(assez_profond_pour_nager(95.5, Some(92.5), false), "canal");
        assert!(assez_profond_pour_nager(95.5, Some(94.6), true), "sortie : hysteresis");
        assert!(assez_profond_pour_nager(95.5, None, false), "sol inconnu : eau seule");
    }
}

#[cfg(test)]
mod tests_tsk974 {
    use super::*;

    #[test]
    fn lacet_vers_la_cible_et_ecart() {
        // Cible au nord (-z) de l'avatar : la camera doit etre au sud (+z), lacet 0.
        let yaw = lacet_vers(Vec3::ZERO, Vec3::new(0.0, 0.0, -10.0));
        assert!(yaw.abs() < 1e-5, "{yaw}");
        // Cible a l'est (+x) : camera a l'ouest, lacet -pi/2.
        let yaw = lacet_vers(Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0));
        assert!((yaw + std::f32::consts::FRAC_PI_2).abs() < 1e-5, "{yaw}");
        assert!((ecart_angulaire(3.0, -3.0) - 0.2831853).abs() < 1e-4);
        assert!((ecart_angulaire(0.0, 1.0) - 1.0).abs() < 1e-6);
    }
}

#[cfg(test)]
mod tests_etats_imposes {
    use super::*;

    /// TSK-995 suite : la hauteur de collision imposee met la capsule a l'echelle, bornee.
    #[test]
    fn la_hauteur_de_collision_met_la_capsule_a_l_echelle() {
        assert_eq!(echelle_de_collision(HAUTEUR_DE_COLLISION_NORMALE), 1.0);
        assert!((echelle_de_collision(4.06) - 2.0).abs() < 1e-5);
        assert_eq!(echelle_de_collision(0.1), 0.5);
        assert_eq!(echelle_de_collision(100.0), 3.0);
        assert_eq!(echelle_de_collision(0.0), 1.0);
        assert_eq!(echelle_de_collision(f32::NAN), 1.0);
    }

    #[test]
    fn la_gravite_suit_les_etats_imposes() {
        let normal = EtatsImposes::default();
        assert!((vitesse_verticale_apres_gravite(0.0, 0.1, &normal) - -2.0).abs() < 1e-5);
        assert_eq!(vitesse_verticale_apres_gravite(-40.0, 0.1, &normal), -35.0);
        let plume = EtatsImposes { chute_lente: true, ..Default::default() };
        assert_eq!(vitesse_verticale_apres_gravite(-10.0, 0.1, &plume), -4.0);
        assert!((vitesse_verticale_apres_gravite(5.0, 0.1, &plume) - 3.0).abs() < 1e-5, "le saut monte encore");
        let flotte = EtatsImposes { sans_gravite: true, ..Default::default() };
        assert!(vitesse_verticale_apres_gravite(-10.0, 0.1, &flotte) > -10.0, "la vitesse s'eteint");
        assert_eq!(vitesse_verticale_apres_gravite(-10.0, 1.0, &flotte), 0.0);
    }

    #[test]
    fn l_eau_porte_et_le_vol_stationnaire_releve() {
        let normal = EtatsImposes::default();
        assert_eq!(sol_avec_etats(Some(10.0), Some(12.0), 100.0, &normal), Some(10.0));
        let marcheur = EtatsImposes { marche_sur_l_eau: true, ..Default::default() };
        assert_eq!(sol_avec_etats(Some(10.0), Some(12.0), 100.0, &marcheur), Some(12.0));
        assert_eq!(sol_avec_etats(None, Some(12.0), 100.0, &marcheur), Some(12.0));
        assert_eq!(sol_avec_etats(Some(10.0), Some(12.0), 11.0, &marcheur), Some(10.0), "surface hors de portee");
        assert_eq!(sol_avec_etats(Some(14.0), Some(12.0), 100.0, &marcheur), Some(14.0), "le sol emerge");
        let stationnaire = EtatsImposes { vol_stationnaire: true, ..Default::default() };
        assert!((sol_avec_etats(Some(10.0), None, 100.0, &stationnaire).unwrap() - 10.6).abs() < 1e-5);
        assert_eq!(sol_avec_etats(None, None, 100.0, &stationnaire), None);
    }
}

#[cfg(test)]
mod tests_tsk1095 {
    use super::*;

    /// Desengagement : le serveur projette le chasseur en arriere, le joueur ne commande rien ;
    /// l'avatar garde son cap (face a la cible) au lieu de se tourner vers le recul.
    #[test]
    fn tsk1095_une_projection_ne_retourne_pas_l_avatar() {
        let face = Quat::from_rotation_y(0.7);
        assert_eq!(cap_apres_deplacement(face, Vec3::ZERO), face);
        // Un deplacement commande tourne toujours l'avatar.
        let r = cap_apres_deplacement(face, Vec3::new(0.0, 0.0, -1.0));
        assert!(r.dot(Quat::from_rotation_y(M2_YAW_OFF)).abs() > 0.9999, "{r:?}");
    }
}
