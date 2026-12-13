//! TSK-453 / DEC-025 -- Point de branchement unique entre le `SpellVfxCatalog`
//! (TSK-449/450/451, couches GPU réelles issues des modèles M2) et les
//! systèmes de gameplay qui déclenchaient jusqu'ici uniquement l'ancien
//! `ParticleEffectKind` procédural (`particles.rs`/`hanabi_effects.rs`).
//!
//! Remplace la duplication constatée dans l'audit TSK-453 entre le chemin
//! d'incantation du joueur local (`spell_mechanics.rs`) et le chemin réseau
//! générique (`net_entities.rs::CombatEvent::SpellGo`) : les deux appellent
//! désormais [`spawn_spell_vfx_layers`], qui ne fait rien et retourne `false`
//! si le sort n'a aucune couche GPU exploitable -- charge à l'appelant de
//! replier sur l'ancien système dans ce cas (migration incrémentale, cf.
//! DEC-025 §3).

use bevy::prelude::*;
use bevy::tasks::{block_on, poll_once, AsyncComputeTaskPool, Task};
use bevy_hanabi::{EffectAsset, EffectMaterial, EffectSpawner, ParticleEffect};

use crate::hanabi_effects::HanabiVfxAssets;
use crate::hanabi_from_m2::{SpellVfxCatalog, SpellVfxCatalogData, VfxPhase};

/// Durée de vie par défaut d'un effet GPU instancié via le catalogue --
/// les `EffectAsset` du catalogue (TSK-451) n'exposent pas de durée de cycle
/// de vie unique exploitable ici (mélange de particules/rubans à taux
/// d'émission variables), une durée fixe généreuse est donc utilisée comme
/// filet de despawn plutôt que de complexifier le suivi par couche.
pub(crate) const DEFAULT_LIFETIME_SECS: f32 = 3.0;

/// Marque une entité `ParticleEffect` spawnée depuis le `SpellVfxCatalog`
/// pour son nettoyage automatique (cf. [`despawn_expired_spell_visual_instances_system`]).
#[derive(Component)]
pub struct SpellVisualInstance {
    pub timer: Timer,
}

/// Fait suivre en continu la position de l'entité `Entity` par ce VFX --
/// sans ça, `Transform::from_translation(position)` n'était qu'un instantané
/// pris à l'instant du spawn : le lanceur ou la cible s'éloignait ensuite et
/// le VFX restait planté à l'ancienne position (signalé par l'utilisateur :
/// "je me déplace, il reste là où j'étais"). Cf. [`update_spell_vfx_follow_system`].
#[derive(Component)]
pub struct FollowTarget(pub Entity);

/// Attache une couche d'émetteur à l'os M2 homonyme (`bone_N`) de sa cible.
/// Le composant reste inerte si le modèle suivi n'expose pas de squelette,
/// ce qui conserve le comportement des anciens catalogues.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VfxBoneAttachment(pub u32);

/// Spawne les couches GPU (particules + rubans) résolues par
/// `SpellVfxCatalog::layers_for_spell` pour `spell_id` à la position donnée.
/// `phase` sélectionne le modèle `.m2` privilégié (cast/impact/precast) --
/// crucial : un sort a souvent un modèle "cast" générique (lueur aux mains,
/// partagé par des dizaines de sorts) et un modèle "impact" spécifique bien
/// plus caractéristique (cf. `VfxPhase`, audit VFX Éclat lunaire).
/// Ne fait rien et retourne `false` si le sort n'a aucune couche exploitable
/// (texture/modèle non converti, sort absent de la table TSK-449) -- dans ce
/// cas l'appelant doit replier sur l'ancien système `ParticleEffectKind`.
/// `follow` : si `Some(entity)`, le VFX suit en continu la position courante
/// de cette entité pendant toute sa durée de vie (cf. [`FollowTarget`]) au
/// lieu de rester figé sur l'instantané `position` pris au moment du spawn --
/// pertinent pour un impact sur une cible/un lanceur mobile, inutile pour un
/// effet de zone au sol (positionné une fois pour toutes, `None`).
pub fn spawn_spell_vfx_layers(
    commands: &mut Commands, catalog: &SpellVfxCatalog, hanabi_assets: &HanabiVfxAssets,
    spell_id: u32, position: Vec3, phase: VfxPhase, follow: Option<Entity>,
) -> bool {
    spawn_spell_vfx_instance(commands, catalog, hanabi_assets, spell_id, position,
        phase, follow, Vec3::ZERO, DEFAULT_LIFETIME_SECS, None).is_some()
}

/// Identité de cast partagée (TSK-503) entre toutes les couches/phases GPU
/// (`Precast`/`Cast`/`Impact`) issues d'une même tentative d'incantation --
/// jusqu'ici chaque phase était une entité racine isolée, sans lien entre
/// elles au-delà du despawn manuel de la précédente par l'appelant. Portée
/// sur le GUID du lanceur (au plus une incantation active à la fois par
/// lanceur, cf. `remote_precasts`/`PlayerCastingState`) plutôt qu'un
/// compteur dédié : identifiant déjà disponible à tous les points d'appel
/// concernés, sans plomberie supplémentaire. Permet un futur nettoyage en
/// masse ("toutes les couches VFX de ce lanceur") pour la politique de
/// nettoyage (interruption/mort/changement de carte/déconnexion).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CastInstanceId(pub u64);

/// TSK-503 : marque une entité VFX racine (quel que soit son type -- zone au sol,
/// instance générique via [`spawn_spell_vfx_instance`], etc.) dont la durée de vie réelle
/// est pilotée par une canalisation réseau active plutôt que par son timer local fixe --
/// généralise ce qui n'existait jusqu'ici que pour les zones au sol
/// (`GroundAoeAreaFx::channel_linked`) à tout type de VFX de sort canalisé. Le nettoyage
/// effectif se fait côté binaire principal (`spell_mechanics::sync_channel_linked_vfx_system`),
/// seul endroit ayant accès à `ActiveChannels`.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChannelLinkedVfx {
    pub caster_guid: u64,
    pub spell_id: u32,
}

/// TSK-503 : nettoyage générique de tout VFX de sort actif, quel que soit son type
/// (precast/cast/impact/sustained via [`SpellVisualInstance`], zones au sol via
/// [`crate::ground_aoe::GroundAoeAreaFx`]). Ces racines ne sont pas des enfants Bevy de
/// l'avatar ou des entités distantes (elles s'y rattachent seulement via [`FollowTarget`],
/// une référence non-hiérarchique) et échappent donc au despawn récursif de celles-ci --
/// appelé explicitement lors des transitions qui doivent purger toute la scène de jeu
/// (changement de carte, déconnexion), à l'inverse de l'interruption de cast ou de la mort
/// d'une cible qui restent gérées au cas par cas (timer local, [`ChannelLinkedVfx`], ou
/// despawn de la cible suivie -- cf. [`update_spell_vfx_follow_system`]).
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn despawn_all_spell_vfx_system(
    mut commands: Commands,
    instances_q: Query<Entity, Or<(With<SpellVisualInstance>, With<crate::ground_aoe::GroundAoeAreaFx>)>>,
) {
    for entity in &instances_q {
        commands.entity(entity).despawn();
    }
}

/// One owner for all layers: cancellation and expiration remove the whole effect.
/// Offset is in the followed entity's local space. World effects have no follow target.
/// `cast_id` : `Some(caster_guid)` pour rattacher cette instance à l'identité
/// de cast partagée (cf. [`CastInstanceId`]) -- `None` pour les VFX sans
/// lanceur unique identifiable (zones au sol non liées, totems...).
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn spawn_spell_vfx_instance(
    commands: &mut Commands, catalog: &SpellVfxCatalog, hanabi_assets: &HanabiVfxAssets,
    spell_id: u32, position: Vec3, phase: VfxPhase, follow: Option<Entity>,
    offset: Vec3, duration: f32, cast_id: Option<u64>,
) -> Option<Entity> {
    // TSK-570 : sans catalogue, la sortie ci-dessous est identique à celle d'un
    // sort qui n'a légitimement aucun effet visuel. Le distinguer une fois suffit
    // à éviter de rechercher un défaut de VFX là où il n'y a qu'une attente.
    if catalog.table.is_none() {
        static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) {
            bevy::log::warn!(
                "VFX: sort #{spell_id} lancé alors que le catalogue n'est pas encore chargé -- \
                 aucun effet visuel, et ce n'est pas un défaut du sort (TSK-570)"
            );
        }
    }
    let key = spell_id.to_string();
    let layers = catalog.layers_for_spell(&key, phase);
    let mesh_parts = catalog.detailed_mesh_parts_for_spell(&key, phase);
    if layers.is_empty() && mesh_parts.is_empty() { return None; }
    let mut root = commands.spawn((
        Transform::from_translation(position), Visibility::default(),
        SpellVisualInstance { timer: Timer::from_seconds(duration.max(0.05), TimerMode::Once) },
        SpellVisualIdentity { spell_id, phase },
    ));
    if let Some(target) = follow { root.insert((FollowTarget(target), FollowOffset(offset))); }
    if let Some(guid) = cast_id { root.insert(CastInstanceId(guid)); }
    let root = root.id();
    for layer in layers {
        let mut couche = commands.spawn((
            Transform::default(), ChildOf(root),
            ParticleEffect::new(layer.effect.clone()),
            EffectMaterial { images: vec![layer.texture.clone().unwrap_or_else(|| hanabi_assets.round_mask())] },
            VfxBoneAttachment(layer.bone),
        ));
        // TSK-1313 : un modele joue une fois (incantation, impact) emet une rafale bornee, pas son debit
        // sans fin pendant toute la vie de l'instance.
        if let Some(reglage) = reglage_d_emission(phase, layer.rafale) {
            couche.insert(EffectSpawner::new(&reglage));
        }
    }
    for part in mesh_parts {
        let mut mesh_cmd = commands.spawn((
            Transform::default(),
            ChildOf(root),
            Mesh3d(part.mesh.clone()),
            MeshMaterial3d(part.material.clone()),
            bevy::light::NotShadowCaster,
            VfxPartieDeModele(part.modele.clone()),
        ));
        if let Some(speed) = part.uv_scroll {
            if speed != [0.0, 0.0] {
                mesh_cmd.insert(VfxUvAnimation {
                    speed: Vec2::from_array(speed),
                    base_uvs: part.base_uvs,
                });
            }
        }
    }
    // Lumière dynamique contextuelle (TSK-506 / Lot E)
    let recipe = crate::art_recipes::get_spell_art_recipe(spell_id);
    commands.spawn((
        Transform::default(),
        ChildOf(root),
        PointLight {
            color: recipe.light_color,
            intensity: recipe.light_intensity,
            range: recipe.light_range,
            shadow_maps_enabled: false,
            ..default()
        },
        VfxDynamicLight {
            initial_intensity: recipe.light_intensity,
            max_duration: duration,
            pulsation: recipe.pulsation,
        },
    ));
    Some(root)
}

/// TSK-1313 : vrai si la phase joue son modele une fois (le client d'origine lit la sequence sans
/// boucle) : incantation au lancement et impact. Le reste boucle tant que l'effet vit (precast pendant
/// la barre, missile en vol, aura, zone).
pub fn joue_une_fois(phase: VfxPhase) -> bool {
    matches!(phase, VfxPhase::Cast | VfxPhase::Impact)
}

/// TSK-1313 : generateur propre a une couche instanciee : rafale bornee pour une phase jouee une fois,
/// `None` (generateur de l'asset, en continu) sinon ou pour un ruban.
pub fn reglage_d_emission(phase: VfxPhase, rafale: Option<f32>) -> Option<bevy_hanabi::SpawnerSettings> {
    rafale.filter(|_| joue_une_fois(phase)).map(crate::hanabi_from_m2::emission_ponctuelle)
}

/// TSK-1094 : sous-maillage fige issu de ce modele `.m2` ; le client le retire quand il joue le
/// modele anime a sa place.
#[derive(Component, Debug, Clone)]
pub struct VfxPartieDeModele(pub String);

#[derive(Component)]
// TSK-1161 : resume par table (lu a chaque image par `effets_animes`).
#[component(summary_tick)]
pub struct SpellVisualIdentity { pub spell_id: u32, pub phase: VfxPhase }

#[derive(Component, Default)]
pub struct FollowOffset(pub Vec3);

/// Source de lumière dynamique attachée à une instance de sort (TSK-506 / Lot E).
#[derive(Component, Debug, Clone)]
pub struct VfxDynamicLight {
    pub initial_intensity: f32,
    pub max_duration: f32,
    pub pulsation: crate::art_recipes::LightPulsation,
}

/// Anime l'intensité des lumières dynamiques VFX selon leur cycle de vie et mode de pulsation.
pub fn update_vfx_dynamic_light_system(
    parents: Query<&SpellVisualInstance>,
    mut lights: Query<(&mut PointLight, &VfxDynamicLight, &ChildOf)>,
) {
    for (mut light, fx_light, child_of) in &mut lights {
        if let Ok(instance) = parents.get(child_of.parent()) {
            let elapsed = instance.timer.elapsed_secs();
            let duration = fx_light.max_duration.max(0.05);
            let progress = (elapsed / duration).clamp(0.0, 1.0);

            let factor = match fx_light.pulsation {
                crate::art_recipes::LightPulsation::FadeOut => {
                    (1.0 - progress).max(0.0)
                }
                crate::art_recipes::LightPulsation::FlashAndFade => {
                    if progress < 0.15 {
                        progress / 0.15
                    } else {
                        ((1.0 - progress) / 0.85).max(0.0)
                    }
                }
                crate::art_recipes::LightPulsation::Pulse => {
                    let sin_val = (elapsed * std::f32::consts::PI * 4.0).sin();
                    0.6 + 0.4 * sin_val
                }
                crate::art_recipes::LightPulsation::Sustained => {
                    1.0
                }
            };
            light.intensity = fx_light.initial_intensity * factor;
        }
    }
}

/// Composant de défilement UV continu pour les sous-maillages de sort animés (TSK-505).
#[derive(Component, Debug, Clone)]
pub struct VfxUvAnimation {
    pub speed: Vec2,
    pub base_uvs: Vec<[f32; 2]>,
}

/// Anime les coordonnées UV des maillages VFX au fil du temps selon leur vitesse de défilement.
pub fn update_vfx_uv_animation_system(
    time: Res<Time>,
    mut meshes: ResMut<Assets<Mesh>>,
    query: Query<(&Mesh3d, &VfxUvAnimation)>,
) {
    let t = time.elapsed_secs();
    for (mesh_handle, anim) in &query {
        if let Some(mut mesh) = meshes.get_mut(&mesh_handle.0) {
            let offset_u = (anim.speed.x * t).fract();
            let offset_v = (anim.speed.y * t).fract();
            let scrolled_uvs: Vec<[f32; 2]> = anim
                .base_uvs
                .iter()
                .map(|[u, v]| [u + offset_u, v + offset_v])
                .collect();
            mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, scrolled_uvs);
        }
    }
}

/// Ressource de gestion des budgets et métriques VFX (TSK-507 / Lot F).
#[derive(Resource, Debug, Clone)]
pub struct VfxBudget {
    /// Nombre maximal d'instances de sorts simultanées actives dans le monde (défaut: 64).
    pub max_instances: usize,
    /// Nombre maximal de lumières dynamiques ponctuelles actives (défaut: 16).
    pub max_dynamic_lights: usize,
    /// Nombre d'instances de sorts actuellement actives.
    pub current_instances: usize,
    /// Nombre de lumières dynamiques actuellement actives.
    pub current_lights: usize,
    /// Seuil de distance (mètres) au-delà duquel les lumières et détails secondaires sont élagués (défaut: 45.0m).
    pub lod_cull_distance: f32,
}

impl Default for VfxBudget {
    fn default() -> Self {
        Self {
            max_instances: 64,
            max_dynamic_lights: 16,
            current_instances: 0,
            current_lights: 0,
            lod_cull_distance: 45.0,
        }
    }
}

/// Régule et met à jour les métriques de consommation du budget VFX (instances et lumières actives).
pub fn update_vfx_budget_metrics_system(
    mut budget: ResMut<VfxBudget>,
    instances: Query<(Entity, &SpellVisualInstance, Option<&SpellVisualIdentity>)>,
    lights: Query<Entity, With<VfxDynamicLight>>,
    mut commands: Commands,
) {
    budget.current_instances = instances.iter().count();
    // TSK-1313 : le plafond d'instances est tenu, plus seulement mesure : au-dela, les plus vieux
    // effets ponctuels partent d'abord, les auras et zones en dernier.
    let vues: Vec<(Entity, f32, bool)> = instances
        .iter()
        .map(|(e, i, id)| (e, i.timer.elapsed_secs(), id.is_some_and(|id| !joue_une_fois(id.phase) && id.phase != VfxPhase::Precast)))
        .collect();
    for e in instances_en_trop(vues, budget.max_instances) {
        commands.entity(e).try_despawn();
    }

    let light_entities: Vec<Entity> = lights.iter().collect();
    budget.current_lights = light_entities.len();

    // Si le nombre de lumières actives dépasse le budget alloué, élaguer les lumières surnuméraires
    // les plus anciennes pour préserver le budget GPU et les 60 FPS (Lot F).
    if light_entities.len() > budget.max_dynamic_lights {
        let excess = light_entities.len() - budget.max_dynamic_lights;
        for &entity in light_entities.iter().take(excess) {
            commands.entity(entity).despawn();
        }
    }
}

/// TSK-1313 : instances a retirer pour tenir `max` : `(entite, age en s, persistante)`. Les ponctuelles
/// partent avant les persistantes (aura, zone), les plus agees d'abord.
pub fn instances_en_trop(mut vues: Vec<(Entity, f32, bool)>, max: usize) -> Vec<Entity> {
    if vues.len() <= max {
        return Vec::new();
    }
    let n = vues.len() - max;
    vues.sort_by(|a, b| a.2.cmp(&b.2).then(b.1.total_cmp(&a.1)));
    vues.into_iter().take(n).map(|v| v.0).collect()
}

/// Shared setup used by both the game and the preview, without duplicating gameplay systems.
pub struct SpellVisualRuntimePlugin;
impl Plugin for SpellVisualRuntimePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SpellVfxCatalog>()
            .init_resource::<VfxBudget>()
            .add_message::<crate::projectiles::SpellImpactArrivalEvent>()
            .add_systems(Startup, load_spell_vfx_catalog_system)
            .add_systems(
                Update,
                (
                    poll_spell_vfx_catalog_system,
                    despawn_expired_spell_visual_instances_system,
                    update_vfx_uv_animation_system,
                    update_vfx_dynamic_light_system,
                    update_vfx_budget_metrics_system,
                ),
            )
            .add_systems(PostUpdate, (
                update_spell_vfx_follow_system,
                update_spell_vfx_bone_attachment_system,
            ).chain().before(bevy::transform::TransformSystems::Propagate));
    }
}

/// Nettoie les couches GPU spawnées par [`spawn_spell_vfx_layers`] une fois
/// leur délai de vie écoulé.
pub fn despawn_expired_spell_visual_instances_system(
    mut commands: Commands,
    time: Res<Time>,
    mut q: Query<(Entity, &mut SpellVisualInstance)>,
) {
    for (entity, mut instance) in &mut q {
        if instance.timer.tick(time.delta()).is_finished() {
            commands.entity(entity).despawn();
        }
    }
}

/// Fait suivre aux VFX marqués [`FollowTarget`] la position courante de leur
/// entité cible à chaque frame -- cf. doc de [`FollowTarget`]. Le filtre
/// `With<SpellVisualInstance>`/`Without<SpellVisualInstance>` garantit que
/// les deux `Query<&Transform>` ci-dessous ne peuvent jamais viser la même
/// entité (VFX vs. lanceur/cible), condition requise par Bevy pour les
/// emprunter simultanément.
pub fn update_spell_vfx_follow_system(
    mut commands: Commands,
    mut followers: Query<(Entity, &FollowTarget, Option<&FollowOffset>, &mut Transform), With<SpellVisualInstance>>,
    targets: Query<(&Transform, Option<&ChildOf>), Without<SpellVisualInstance>>,
) {
    for (entity, follow, offset, mut transform) in &mut followers {
        // Read current local transforms, including animated ancestors, before propagation.
        let mut current = Some(follow.0);
        let mut world = Mat4::IDENTITY;
        let mut valid = true;
        let mut depth = 0;
        while let Some(target) = current {
            let Ok((local, parent)) = targets.get(target) else { valid = false; break; };
            world = local.to_matrix() * world;
            current = parent.map(|p| p.parent());
            depth += 1;
            if depth > 128 { valid = false; break; }
        }
        if !valid { commands.entity(entity).try_despawn(); continue; }
        *transform = Transform::from_matrix(world * Mat4::from_translation(offset.map_or(Vec3::ZERO, |o| o.0)));
    }
}

/// Rejoue l'attache locale d'une couche VFX sur la hiérarchie osseuse de sa
/// cible. Les os sont créés par `m2_anim_loader` avec les noms `bone_N` et
/// leurs `Transform` sont animés avant `PostUpdate`; on reconstruit donc la
/// matrice locale à la cible à chaque frame, sans déplacer les particules déjà
/// émises (la simulation Hanabi reste globale).
pub fn update_spell_vfx_bone_attachment_system(
    roots: Query<(Entity, Option<&FollowTarget>, &Children), With<SpellVisualInstance>>,
    mut layers: Query<(&VfxBoneAttachment, &mut Transform), With<VfxBoneAttachment>>,
    children_query: Query<&Children>,
    nodes: Query<(&Transform, Option<&Name>), Without<VfxBoneAttachment>>,
) {
    for (root_entity, follow, children) in &roots {
        let anchor = follow.map(|f| f.0).unwrap_or(root_entity);
        for &child in children {
            let Ok((attachment, mut transform)) = layers.get_mut(child) else { continue };
            let wanted = format!("bone_{}", attachment.0);
            let mut stack = vec![(anchor, Mat4::IDENTITY)];
            let mut found_mat = None;
            while let Some((entity, parent_mat)) = stack.pop() {
                let current_mat = if entity == anchor {
                    Mat4::IDENTITY
                } else if let Ok((node_transform, name)) = nodes.get(entity) {
                    let m = parent_mat * node_transform.to_matrix();
                    if name.is_some_and(|n| n.as_str() == wanted) {
                        found_mat = Some(m);
                        break;
                    }
                    m
                } else {
                    parent_mat
                };

                if let Ok(ch) = children_query.get(entity) {
                    for &c in ch {
                        stack.push((c, current_mat));
                    }
                }
            }

            if let Some(local_to_anchor) = found_mat {
                *transform = Transform::from_matrix(local_to_anchor);
            }
        }
    }
}

/// Tâche de fond portant le calcul (parsing JSON + décodage PNG + géométrie)
/// du `SpellVfxCatalog` -- cf. [`load_spell_vfx_catalog_system`].
/// TSK-570 : l'instant de départ accompagne la tâche, pour que
/// [`poll_spell_vfx_catalog_system`] puisse annoncer la durée totale réelle.
#[derive(Resource)]
pub struct PendingSpellVfxCatalog(Task<SpellVfxCatalogData>, quest3d_plateforme::time::Instant);

/// Système `Startup` lançant le chargement du `SpellVfxCatalog` sur un thread
/// de fond (`AsyncComputeTaskPool`) -- jusqu'à TSK-453, n'était câblé que dans
/// `src/bin/vfx_preview.rs` ; le jeu réel n'avait jamais accès au catalogue
/// GPU (cf. audit TSK-453 §B). Le calcul (parsing de ~48+305 Mo de JSON et
/// décodage de ~3300 PNG) prenait jusqu'à ~15s de manière synchrone au
/// démarrage, gelant toute la boucle de rendu -- déporté ici sur un thread de
/// fond, terminé sur le thread principal par [`poll_spell_vfx_catalog_system`]
/// (seule l'insertion dans les `Assets<T>`, rapide, y reste).
pub fn load_spell_vfx_catalog_system(mut commands: Commands) {
    // TSK-570 : annoncer le départ. Tant que ce système ne journalisait rien, un
    // chargement simplement trop lent était indiscernable d'un chargement jamais
    // lancé -- les deux se présentent comme un journal muet, et c'est ce qui
    // avait fait conclure à tort que les sorts n'avaient pas de VFX.
    bevy::log::info!(
        "VFX chargement: démarré sur un fil de fond -- aucun effet visuel de sort d'ici là"
    );
    let started = quest3d_plateforme::time::Instant::now();
    let task = AsyncComputeTaskPool::get().spawn(async move { crate::datasets::load_configured_vfx_catalog_data() });
    commands.insert_resource(PendingSpellVfxCatalog(task, started));
}

/// Système `Update` : une fois le calcul de fond terminé, insère les données
/// décodées dans les `Assets<T>` et publie la ressource `SpellVfxCatalog`.
pub fn poll_spell_vfx_catalog_system(
    mut commands: Commands,
    pending: Option<ResMut<PendingSpellVfxCatalog>>,
    mut effects: ResMut<Assets<EffectAsset>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let Some(mut pending) = pending else {
        return;
    };
    let Some(data) = block_on(poll_once(&mut pending.0)) else {
        return;
    };
    let elapsed = pending.1.elapsed().as_secs_f32();
    // Cette part-ci est sur le fil principal : elle gèle le rendu, donc elle se
    // mesure séparément du travail de fond.
    let handoff = quest3d_plateforme::time::Instant::now();
    let catalog = SpellVfxCatalog::from_data(data, &mut effects, &mut images, &mut meshes, &mut materials);
    bevy::log::info!("VFX chargement: publication sur le fil principal en {:.1}s", handoff.elapsed().as_secs_f32());
    if catalog.table.is_none() {
        bevy::log::warn!(
            "SpellVfxCatalog introuvable/illisible après {elapsed:.1}s -- les sorts repliront systematiquement \
             sur l'ancien systeme ParticleEffectKind. Lancer 'python3 backend/scripts/wow_spell_vfx_table.py' (TSK-449)."
        );
    } else {
        bevy::log::info!("VFX chargement: catalogue prêt en {elapsed:.1}s");
    }
    commands.insert_resource(catalog);
    commands.remove_resource::<PendingSpellVfxCatalog>();
}

/// A single owned precast, also available while the catalogue is loading.
/// `cast_id` : `Some(caster_guid)` du lanceur -- cf. [`CastInstanceId`].
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn spawn_spell_precast(
    commands: &mut Commands, catalog: &SpellVfxCatalog, assets: &HanabiVfxAssets,
    spell_id: u32, caster: Entity, position: Vec3, duration: f32, cast_id: Option<u64>,
) -> Entity {
    let offset = Vec3::Y * 1.1;
    if let Some(root) = spawn_spell_vfx_instance(commands, catalog, assets, spell_id,
        position + offset, VfxPhase::Precast, Some(caster), offset, duration, cast_id) {
        return root;
    }
    // TSK-718 : catalogue chargé, le sort n'a pas de kit de pré-incantation :
    // rien à montrer, seulement la racine qui porte la durée et l'identité.
    if catalog.table.is_some() {
        let mut racine = commands.spawn((Transform::from_translation(position + offset), Visibility::default(),
            SpellVisualInstance { timer: Timer::from_seconds(duration.max(0.05), TimerMode::Once) },
            SpellVisualIdentity { spell_id, phase: VfxPhase::Precast },
            FollowTarget(caster), FollowOffset(offset),
        ));
        if let Some(guid) = cast_id { racine.insert(CastInstanceId(guid)); }
        return racine.id();
    }
    let kind = match quest3d_combat::classify_spell_archetype(spell_id).school() {
        quest3d_combat::SpellSchool::Fire => crate::particles::ParticleEffectKind::Explosion,
        quest3d_combat::SpellSchool::Frost => crate::particles::ParticleEffectKind::Blizzard,
        quest3d_combat::SpellSchool::Shadow => crate::particles::ParticleEffectKind::ShadowTrail,
        quest3d_combat::SpellSchool::Holy => crate::particles::ParticleEffectKind::HealSparkles,
        _ => crate::particles::ParticleEffectKind::ArcaneSpiral,
    };
    let mut root_cmds = commands.spawn((Transform::from_translation(position + offset), Visibility::default(),
        SpellVisualInstance { timer: Timer::from_seconds(duration.max(0.05), TimerMode::Once) },
        SpellVisualIdentity { spell_id, phase: VfxPhase::Precast },
        FollowTarget(caster), FollowOffset(offset),
    ));
    if let Some(guid) = cast_id { root_cmds.insert(CastInstanceId(guid)); }
    let root = root_cmds.id();
    commands.spawn((Transform::default(), ChildOf(root),
        ParticleEffect::new(assets.handle(kind)),
        EffectMaterial { images: vec![assets.round_mask()] },
    ));
    root
}

#[cfg(test)]
mod ownership_tests {
    use super::*;
    #[test]
    fn follows_current_hierarchy_with_offset_and_cleans_layers_on_target_loss() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::transform::TransformPlugin));
        app.add_systems(PostUpdate, update_spell_vfx_follow_system.before(bevy::transform::TransformSystems::Propagate));
        let parent = app.world_mut().spawn(Transform::from_translation(Vec3::X * 10.0)
            .with_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2))).id();
        let target = app.world_mut().spawn((Transform::from_translation(Vec3::X * 2.0), ChildOf(parent))).id();
        let root = app.world_mut().spawn((Transform::default(), SpellVisualInstance {
            timer: Timer::from_seconds(10.0, TimerMode::Once) }, FollowTarget(target), FollowOffset(Vec3::Y))).id();
        let layer = app.world_mut().spawn((Transform::default(), ChildOf(root))).id();
        app.update();
        let p = app.world().get::<GlobalTransform>(layer).unwrap().translation();
        assert!(p.distance(Vec3::new(10.0, 1.0, -2.0)) < 0.001, "{p:?}");
        app.world_mut().get_mut::<Transform>(parent).unwrap().translation.x = 20.0;
        app.update();
        let p = app.world().get::<GlobalTransform>(layer).unwrap().translation();
        assert!(p.distance(Vec3::new(20.0, 1.0, -2.0)) < 0.001, "{p:?}");
        app.world_mut().despawn(target); app.update();
        assert!(app.world().get_entity(root).is_err());
        assert!(app.world().get_entity(layer).is_err());
    }

    #[test]
    fn emitter_layer_follows_named_m2_bone() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::transform::TransformPlugin));
        app.add_systems(
            PostUpdate,
            (
                update_spell_vfx_follow_system,
                update_spell_vfx_bone_attachment_system,
            )
                .chain()
                .before(bevy::transform::TransformSystems::Propagate),
        );
        let target = app.world_mut().spawn(Transform::from_translation(Vec3::X * 5.0)).id();
        let bone = app
            .world_mut()
            .spawn((Transform::from_translation(Vec3::Y * 2.0), Name::new("bone_3"), ChildOf(target)))
            .id();
        let root = app
            .world_mut()
            .spawn((Transform::default(), SpellVisualInstance {
                timer: Timer::from_seconds(10.0, TimerMode::Once),
            }, FollowTarget(target)))
            .id();
        let layer = app.world_mut().spawn((Transform::default(), ChildOf(root), VfxBoneAttachment(3))).id();
        app.update();
        let p = app.world().get::<GlobalTransform>(layer).unwrap().translation();
        assert!(p.distance(Vec3::new(5.0, 2.0, 0.0)) < 0.001, "{p:?}");
        app.world_mut().get_mut::<Transform>(bone).unwrap().translation.y = 4.0;
        app.update();
        let p = app.world().get::<GlobalTransform>(layer).unwrap().translation();
        assert!(p.distance(Vec3::new(5.0, 4.0, 0.0)) < 0.001, "{p:?}");
    }

    #[test]
    fn emitter_layer_follows_local_root_bone_without_follow_target() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::transform::TransformPlugin);
        app.add_systems(PostUpdate, update_spell_vfx_bone_attachment_system.before(bevy::transform::TransformSystems::Propagate));
        let root = app
            .world_mut()
            .spawn((
                Transform::from_xyz(10.0, 0.0, 0.0),
                SpellVisualInstance { timer: Timer::from_seconds(10.0, TimerMode::Once) },
            ))
            .id();
        let local_bone = app.world_mut().spawn((Transform::from_xyz(0.0, 3.0, 0.0), ChildOf(root), Name::new("bone_2"))).id();
        let layer = app.world_mut().spawn((Transform::default(), ChildOf(root), VfxBoneAttachment(2))).id();
        app.update();
        let p = app.world().get::<GlobalTransform>(layer).unwrap().translation();
        assert!(p.distance(Vec3::new(10.0, 3.0, 0.0)) < 0.001, "{p:?}");
        app.world_mut().get_mut::<Transform>(local_bone).unwrap().translation.y = 6.0;
        app.update();
        let p = app.world().get::<GlobalTransform>(layer).unwrap().translation();
        assert!(p.distance(Vec3::new(10.0, 6.0, 0.0)) < 0.001, "{p:?}");
    }

    /// TSK-511 / R4 : vérifie qu'avec deux personnages possédant le même nom d'os ("bone_5"),
    /// le calque VFX s'attache bien à l'os de son propre propriétaire sans collision de nom.
    #[test]
    fn emitter_layer_resolves_correct_bone_among_multiple_characters_with_same_bone_name() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::transform::TransformPlugin);
        app.add_systems(
            PostUpdate,
            (
                update_spell_vfx_follow_system,
                update_spell_vfx_bone_attachment_system,
            )
                .chain()
                .before(bevy::transform::TransformSystems::Propagate),
        );

        // Personnage A à X=100 avec bone_5 à Y=2
        let char_a = app.world_mut().spawn(Transform::from_xyz(100.0, 0.0, 0.0)).id();
        let _bone_a = app.world_mut().spawn((Transform::from_xyz(0.0, 2.0, 0.0), ChildOf(char_a), Name::new("bone_5"))).id();

        // Personnage B à X=200 avec bone_5 à Y=10
        let char_b = app.world_mut().spawn(Transform::from_xyz(200.0, 0.0, 0.0)).id();
        let _bone_b = app.world_mut().spawn((Transform::from_xyz(0.0, 10.0, 0.0), ChildOf(char_b), Name::new("bone_5"))).id();

        // Sort attaché au personnage B
        let vfx_root_b = app.world_mut().spawn((
            Transform::default(),
            SpellVisualInstance { timer: Timer::from_seconds(10.0, TimerMode::Once) },
            FollowTarget(char_b),
        )).id();
        let layer_b = app.world_mut().spawn((Transform::default(), ChildOf(vfx_root_b), VfxBoneAttachment(5))).id();

        app.update();

        // Le calque doit être ancré au transform de l'os de B (X=200, Y=10)
        let p_b = app.world().get::<GlobalTransform>(layer_b).unwrap().translation();
        assert!(p_b.distance(Vec3::new(200.0, 10.0, 0.0)) < 0.001, "calque B doit suivre l'os de char_b, p={p_b:?}");
    }
    #[test]
    fn precast_fallback_has_one_owner_and_despawns_recursively() {
        let mut world = World::new();
        world.init_resource::<Assets<Image>>(); world.init_resource::<Assets<EffectAsset>>();
        world.init_resource::<HanabiVfxAssets>();
        let caster = world.spawn(Transform::default()).id();
        let root = world.resource_scope(|world, assets: Mut<HanabiVfxAssets>| {
            let mut queue = bevy::ecs::world::CommandQueue::default();
            let root = spawn_spell_precast(&mut Commands::new(&mut queue, world),
                &SpellVfxCatalog::default(), &assets, 133, caster, Vec3::ZERO, 10.0, Some(42));
            queue.apply(world); root
        });
        assert_eq!(world.query::<&SpellVisualInstance>().iter(&world).count(), 1);
        let children: Vec<_> = world.get::<Children>(root).unwrap().iter().collect();
        assert!(!children.is_empty());
        world.despawn(root);
        for child in children { assert!(world.get_entity(child).is_err()); }
    }

    /// TSK-1313 : un impact instancie emet une rafale bornee (un cycle, au plus 64 particules par
    /// emetteur) ; un ruban et une phase persistante gardent le generateur continu de l'asset.
    #[test]
    fn un_impact_emet_une_rafale_bornee_et_une_aura_reste_continue() {
        let mut world = World::new();
        world.init_resource::<Assets<Image>>(); world.init_resource::<Assets<EffectAsset>>();
        world.init_resource::<Assets<Mesh>>(); world.init_resource::<Assets<StandardMaterial>>();
        world.init_resource::<HanabiVfxAssets>();
        let data = crate::hanabi_from_m2::build_spell_vfx_catalog_data(
            "tests/fixtures/combined_spell_vfx_fixture.json", "tests/fixtures/combined_geometry.json");
        let catalog = world.resource_scope(|world, mut effects: Mut<Assets<EffectAsset>>| {
            world.resource_scope(|world, mut images: Mut<Assets<Image>>| {
                world.resource_scope(|world, mut meshes: Mut<Assets<Mesh>>| {
                    let mut materials = world.resource_mut::<Assets<StandardMaterial>>();
                    SpellVfxCatalog::from_data(data, &mut effects, &mut images, &mut meshes, &mut materials)
                })
            })
        });
        let lancer = |world: &mut World, phase| world.resource_scope(|world, assets: Mut<HanabiVfxAssets>| {
            let mut queue = bevy::ecs::world::CommandQueue::default();
            let root = spawn_spell_vfx_instance(&mut Commands::new(&mut queue, world), &catalog, &assets,
                99999, Vec3::ZERO, phase, None, Vec3::ZERO, DEFAULT_LIFETIME_SECS, None).expect("instance");
            queue.apply(world);
            root
        });
        let generateurs = |world: &mut World, root: Entity| -> Vec<Option<EffectSpawner>> {
            let enfants: Vec<Entity> = world.get::<Children>(root).unwrap().iter().collect();
            enfants.into_iter().filter(|e| world.get::<ParticleEffect>(*e).is_some())
                .map(|e| world.get::<EffectSpawner>(e).copied()).collect()
        };
        let impact = lancer(&mut world, VfxPhase::Impact);
        let g = generateurs(&mut world, impact);
        assert_eq!(g.len(), 2, "une particule et un ruban");
        let rafales: Vec<&EffectSpawner> = g.iter().flatten().collect();
        assert_eq!(rafales.len(), 1, "seule la couche de particules a une rafale");
        assert_eq!(rafales[0].settings.cycle_count(), 1, "un seul cycle");
        assert!(rafales[0].settings.count().range()[1] <= crate::hanabi_from_m2::PARTICULES_MAX_PONCTUELLES);
        let aura = lancer(&mut world, VfxPhase::Sustained);
        assert!(generateurs(&mut world, aura).iter().all(Option::is_none), "une aura emet en continu");
    }

    /// TSK-1313 : au-dela du plafond, les impacts les plus vieux partent d'abord, jamais une aura tant
    /// qu'il reste un impact.
    #[test]
    fn le_plafond_d_instances_retire_les_plus_vieux_impacts() {
        let e = |i: u32| Entity::from_raw_u32(i).unwrap();
        let mut vues: Vec<(Entity, f32, bool)> = (1..=66).map(|i| (e(i), i as f32 * 0.01, false)).collect();
        vues.push((e(100), 50.0, true));
        let r: std::collections::HashSet<Entity> = instances_en_trop(vues.clone(), 64).into_iter().collect();
        assert_eq!(r, [e(64), e(65), e(66)].into_iter().collect(), "les trois impacts les plus ages");
        assert!(instances_en_trop(vues[..64].to_vec(), 64).is_empty());
        assert_eq!(reglage_d_emission(VfxPhase::Precast, Some(10.0)), None);
        assert_eq!(reglage_d_emission(VfxPhase::Impact, None), None);
        assert!(reglage_d_emission(VfxPhase::Cast, Some(10.0)).is_some());
    }

    /// TSK-503 : politique de nettoyage au changement de carte / déconnexion --
    /// `despawn_all_spell_vfx_system` doit purger toute racine de VFX de sort (precast/
    /// cast/impact/sustained comme les zones au sol), sans toucher aux entités non-VFX.
    #[test]
    fn despawn_all_spell_vfx_system_purges_every_spell_vfx_kind_only() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_systems(Update, despawn_all_spell_vfx_system);
        let visual_instance = app.world_mut().spawn((
            Transform::default(),
            SpellVisualInstance { timer: Timer::from_seconds(10.0, TimerMode::Once) },
        )).id();
        let ground_aoe = app.world_mut().spawn((
            Transform::default(),
            crate::ground_aoe::GroundAoeAreaFx {
                timer: Timer::from_seconds(10.0, TimerMode::Once),
                school: quest3d_combat::SpellSchool::Fire,
                radius: 5.0,
                spell_id: 133,
                caster_guid: 42,
            },
        )).id();
        let unrelated = app.world_mut().spawn(Transform::default()).id();
        app.update();
        assert!(app.world().get_entity(visual_instance).is_err());
        assert!(app.world().get_entity(ground_aoe).is_err());
        assert!(app.world().get_entity(unrelated).is_ok());
    }

    /// TSK-505 : anime les UVs du mesh dans Assets<Mesh> au fil des ticks.
    #[test]
    fn vfx_uv_animation_system_updates_mesh_uvs() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::asset::AssetPlugin::default()));
        app.init_resource::<Assets<Mesh>>();
        app.add_systems(Update, update_vfx_uv_animation_system);

        let mut mesh = Mesh::new(
            bevy::render::mesh::PrimitiveTopology::TriangleList,
            bevy::asset::RenderAssetUsages::default(),
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]);
        let mesh_handle = app.world_mut().resource_mut::<Assets<Mesh>>().add(mesh);

        let _entity = app.world_mut().spawn((
            Mesh3d(mesh_handle.clone()),
            VfxUvAnimation {
                speed: Vec2::new(1.0, 2.0),
                base_uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            },
        )).id();

        let mut time: Time<()> = Time::default();
        time.advance_by(quest3d_plateforme::time::Duration::from_millis(500));
        app.insert_resource(time);

        use bevy::ecs::system::RunSystemOnce;
        app.world_mut().run_system_once(update_vfx_uv_animation_system).unwrap();

        let meshes = app.world().resource::<Assets<Mesh>>();
        let updated_mesh = meshes.get(&mesh_handle).unwrap();
        let uvs = match updated_mesh.attribute(Mesh::ATTRIBUTE_UV_0).unwrap() {
            bevy::render::mesh::VertexAttributeValues::Float32x2(uvs) => uvs,
            _ => panic!("expected Float32x2"),
        };
        assert_eq!(uvs.len(), 3);
        // At 0.5s with speed (1.0, 2.0), offset is (0.5, 0.0) modulo 1.0 (since 2.0*0.5 = 1.0 -> 0.0)
        assert!((uvs[0][0] - 0.5).abs() < 0.001);
        assert!((uvs[0][1] - 0.0).abs() < 0.001);
    }

    /// TSK-506 / Lot E : anime l'intensité des PointLight attachées aux instances de sort.
    #[test]
    fn vfx_dynamic_light_system_modulates_intensity_over_time() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_systems(Update, update_vfx_dynamic_light_system);

        let mut instance = SpellVisualInstance {
            timer: Timer::from_seconds(1.0, TimerMode::Once),
        };
        // Simule 0.5s écoulées sur 1.0s de durée
        instance.timer.tick(quest3d_plateforme::time::Duration::from_millis(500));

        let root = app.world_mut().spawn(instance).id();
        let light_entity = app.world_mut().spawn((
            ChildOf(root),
            PointLight {
                intensity: 50_000.0,
                ..default()
            },
            VfxDynamicLight {
                initial_intensity: 50_000.0,
                max_duration: 1.0,
                pulsation: crate::art_recipes::LightPulsation::FadeOut,
            },
        )).id();

        use bevy::ecs::system::RunSystemOnce;
        app.world_mut().run_system_once(update_vfx_dynamic_light_system).unwrap();

        let light = app.world().get::<PointLight>(light_entity).unwrap();
        // À mi-parcours (0.5s / 1.0s), FadeOut donne un facteur ~0.5 -> 25 000 lm
        assert!((light.intensity - 25_000.0).abs() < 500.0, "intensite: {}", light.intensity);
    }

    /// TSK-507 / Lot F : vérifie la régulation de charge et le respect des budgets lors d'un burst (1 / 10 / 50 casts).
    #[test]
    fn vfx_budget_metrics_and_load_regulation_test() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<VfxBudget>();
        app.add_systems(Update, update_vfx_budget_metrics_system);

        // Configure un budget strict de 16 lumières max
        app.world_mut().resource_mut::<VfxBudget>().max_dynamic_lights = 16;
        app.world_mut().resource_mut::<VfxBudget>().max_instances = 64;

        // Scénario de charge : 50 casts simultanés générant 50 instances et 50 lumières
        let mut roots = Vec::new();
        for _ in 0..50 {
            let root = app.world_mut().spawn(SpellVisualInstance {
                timer: Timer::from_seconds(2.0, TimerMode::Once),
            }).id();
            let _light = app.world_mut().spawn((
                ChildOf(root),
                PointLight {
                    intensity: 30_000.0,
                    ..default()
                },
                VfxDynamicLight {
                    initial_intensity: 30_000.0,
                    max_duration: 2.0,
                    pulsation: crate::art_recipes::LightPulsation::FadeOut,
                },
            )).id();
            roots.push(root);
        }

        // Tick 1 : régulation du budget
        app.update();

        let budget = app.world().resource::<VfxBudget>();
        assert_eq!(budget.current_instances, 50, "toutes les 50 instances de sort restent actives");
        assert_eq!(budget.current_lights, 50, "comptage des lumières avant élagage");

        // Tick 2 : application de l'élagage des lumières surnuméraires
        app.update();

        let light_count = app.world_mut().query_filtered::<Entity, With<VfxDynamicLight>>().iter(app.world()).count();
        assert_eq!(light_count, 16, "le nombre de lumières dynamiques est borné au budget de 16");

        // Nettoyage complet : despawn de toutes les racines
        for root in roots {
            app.world_mut().despawn(root);
        }
        app.update();

        let remaining_instances = app.world_mut().query_filtered::<Entity, With<SpellVisualInstance>>().iter(app.world()).count();
        assert_eq!(remaining_instances, 0, "zéro instance orpheline après despawn");
    }
}
