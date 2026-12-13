use bevy::prelude::*;
use quest3d_combat::SpellSchool;
use crate::color_ext::SpellSchoolColorExt;
use crate::particles::{ParticleInstance, ParticleVfxAssets};

/// Événement déclenché à l'instant précis où un sort / projectile atteint sa destination
#[derive(Message, Debug, Clone, Copy)]
pub struct SpellImpactArrivalEvent {
    pub spell_id: u32,
    pub position: Vec3,
    pub caster_guid: Option<u64>,
}

/// Composant représentant un projectile de sort voyageant du lanceur à la cible (TSK-509)
#[derive(Component, Debug, Clone)]
pub struct SpellProjectile {
    pub target_entity: Option<Entity>,
    pub target_pos: Vec3,
    pub speed: f32,
    pub school: SpellSchool,
    pub spell_id: u32,
    /// GUID du lanceur (TSK-503/509 : traçabilité de l'identité du cast)
    pub caster_guid: Option<u64>,
    /// Position d'origine au départ du projectile
    pub origin_pos: Vec3,
    /// Distance initiale entre l'origine et la destination
    pub initial_distance: f32,
    /// Hauteur de la flèche de l'arc parabolique (0.0 = tir tendu)
    pub arc_height: f32,
    /// Distance totale parcourue
    pub distance_traveled: f32,
}

/// Composant représentant une explosion / éclat d'impact de sort
#[derive(Component, Debug, Clone)]
pub struct SpellImpactFx {
    pub timer: Timer,
    pub max_duration: f32,
    pub initial_scale: f32,
    pub target_scale: f32,
}

/// Spawne un projectile de sort 3D visible dans le monde avec trajectoire balistique adaptée
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn spawn_spell_projectile(
    commands: &mut Commands,
    catalog: &crate::SpellVfxCatalog,
    hanabi: &crate::HanabiVfxAssets,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    origin: Vec3,
    target_pos: Vec3,
    target_entity: Option<Entity>,
    spell_id: u32,
    caster_guid: Option<u64>,
) {
    let is_lightning = quest3d_combat::is_lightning_spell(spell_id);
    if is_lightning {
        crate::lightning::spawn_lightning_arc(
            commands,
            meshes,
            materials,
            origin + Vec3::Y * 1.3,
            None,
            target_pos,
            target_entity,
            spell_id,
            Vec::new(),
            caster_guid,
        );
        return;
    }

    let school = quest3d_combat::deduce_spell_school(spell_id);
    let recipe = crate::art_recipes::get_spell_art_recipe(spell_id);
    let base = recipe.light_color;
    let srgba = base.to_srgba();
    let (color, emissive, light_intensity, speed, radius) = (
        base,
        LinearRgba::from(base) * 7.0,
        recipe.light_intensity * 0.7,
        // R4.C02 : vitesse du sort d'apres Spell.dbc quand la table l'exporte, sinon l'ancienne constante.
        catalog.vitesse_du_missile(&spell_id.to_string()).unwrap_or(24.0),
        0.22 * recipe.visual_scale,
    );

    let start_pos = origin + Vec3::Y * 1.3;
    let end_pos = target_pos + Vec3::Y * 1.0;
    let initial_distance = (end_pos - start_pos).length().max(0.1);

    // Détermination de l'arc balistique selon l'école et le type de sort (TSK-509)
    let is_lobbed = matches!(spell_id, 2580 | 4068 | 8063 | 13180 | 19880 | 20432);
    let arc_height = if is_lobbed {
        (initial_distance * 0.22).clamp(1.5, 5.5)
    } else if school == SpellSchool::Fire {
        (initial_distance * 0.04).clamp(0.0, 1.0)
    } else {
        0.0 // tir direct rectiligne pour le givre, la foudre et les arcanes
    };

    info!("[projectile] depart sort={spell_id} vitesse={speed:.1} distance={initial_distance:.1} arc={arc_height:.2}");
    let proj_root = commands.spawn((
        Transform::from_translation(start_pos),
        Visibility::default(),
        SpellProjectile {
            target_entity,
            target_pos: end_pos,
            speed,
            school,
            spell_id,
            caster_guid,
            origin_pos: start_pos,
            initial_distance,
            arc_height,
            distance_traveled: 0.0,
        },
    )).id();

    // Visuel M2 réel du missile en vol (TSK-554) : on consulte le catalogue pour
    // la phase `Missile` et on attache ses couches/mesh au `proj_root` mobile
    // (même pattern que l'Impact, cf. `spawn_spell_vfx_instance`). La sphère
    // procédurale émissive ne sert plus que de repli quand le catalogue ne
    // renvoie rien pour ce sort.
    let key = spell_id.to_string();
    let missile_layers = catalog.layers_for_spell(&key, crate::VfxPhase::Missile);
    let missile_mesh_parts = catalog.detailed_mesh_parts_for_spell(&key, crate::VfxPhase::Missile);
    let use_catalog = !missile_layers.is_empty() || !missile_mesh_parts.is_empty();

    if use_catalog {
        for layer in missile_layers {
            commands.spawn((
                Transform::default(),
                ChildOf(proj_root),
                bevy_hanabi::ParticleEffect::new(layer.effect.clone()),
                bevy_hanabi::EffectMaterial {
                    images: vec![layer.texture.clone().unwrap_or_else(|| hanabi.round_mask())],
                },
                crate::spell_visual::VfxBoneAttachment(layer.bone),
            ));
        }
        for part in missile_mesh_parts {
            let mut mesh_cmd = commands.spawn((
                Transform::default(),
                ChildOf(proj_root),
                Mesh3d(part.mesh.clone()),
                MeshMaterial3d(part.material.clone()),
                bevy::light::NotShadowCaster,
            ));
            if let Some(scroll) = part.uv_scroll {
                if scroll != [0.0, 0.0] {
                    mesh_cmd.insert(crate::spell_visual::VfxUvAnimation {
                        speed: Vec2::from_array(scroll),
                        base_uvs: part.base_uvs,
                    });
                }
            }
        }
    } else if catalog.table.is_none() {
        // Repli sphère : noyau émissif dense (TSK-718 : seulement sans
        // catalogue ; un sort que le client n'habille d'aucun modèle n'a pas
        // de sphère)
        let core = commands.spawn((
            Mesh3d(meshes.add(Sphere::new(radius))),
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color: color,
                emissive,
                unlit: true,
                ..default()
            })),
            Transform::default(),
        )).id();

        // Repli sphère : halo / couronne volumétrique 3D extérieure
        let corona = commands.spawn((
            Mesh3d(meshes.add(Sphere::new(radius * 2.2))),
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color: Color::srgba(srgba.red, srgba.green, srgba.blue, 0.30),
                emissive: LinearRgba::from(color) * 2.5,
                unlit: true,
                alpha_mode: AlphaMode::Add,
                cull_mode: None,
                ..default()
            })),
            Transform::default(),
        )).id();

        commands.entity(proj_root).add_child(core);
        commands.entity(proj_root).add_child(corona);
    }

    // PointLight dynamique qui éclaire l'environnement
    let light = commands.spawn((
        PointLight {
            color,
            intensity: light_intensity,
            range: recipe.light_range,
            shadow_maps_enabled: false,
            ..default()
        },
        crate::spell_visual::VfxDynamicLight {
            initial_intensity: light_intensity,
            max_duration: 5.0,
            pulsation: recipe.pulsation,
        },
        Transform::default(),
    )).id();

    commands.entity(proj_root).add_child(light);
}

/// Spawne un effet d'impact lumineux 3D volumétrique et émissif
pub fn spawn_spell_impact(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    pos: Vec3,
    school: SpellSchool,
) {
    let color = school.bevy_color();
    let srgba = color.to_srgba();

    let root = commands.spawn((
        Transform::from_translation(pos),
        Visibility::default(),
        SpellImpactFx {
            timer: Timer::from_seconds(0.38, TimerMode::Once),
            max_duration: 0.38,
            initial_scale: 0.8,
            target_scale: 3.2,
        },
    )).id();

    // Flash central
    let core = commands.spawn((
        Mesh3d(meshes.add(Sphere::new(0.35))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: color,
            emissive: LinearRgba::from(color) * 6.0,
            unlit: true,
            ..default()
        })),
        Transform::default(),
    )).id();

    // Onde de choc volumétrique externe
    let shockwave = commands.spawn((
        Mesh3d(meshes.add(Sphere::new(0.70))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgba(srgba.red, srgba.green, srgba.blue, 0.35),
            emissive: LinearRgba::from(color) * 3.0,
            unlit: true,
            alpha_mode: AlphaMode::Add,
            cull_mode: None,
            ..default()
        })),
        Transform::default(),
    )).id();

    let light = commands.spawn((
        PointLight {
            color,
            intensity: 60_000.0,
            range: 7.5,
            shadow_maps_enabled: false,
            ..default()
        },
        crate::spell_visual::VfxDynamicLight {
            initial_intensity: 60_000.0,
            max_duration: 0.38,
            pulsation: crate::art_recipes::LightPulsation::FadeOut,
        },
        Transform::default(),
    )).id();

    commands.entity(root).add_child(core);
    commands.entity(root).add_child(shockwave);
    commands.entity(root).add_child(light);
}

/// Met à jour les projectiles de sorts en vol et déclenche l'impact à l'arrivée
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn update_spell_projectiles_system(
    mut commands: Commands,
    time: Res<Time>,
    mut proj_q: Query<(Entity, &mut Transform, &mut SpellProjectile)>,
    transforms: Query<&Transform, (Without<SpellProjectile>, Without<SpellImpactFx>)>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    vfx_assets: Option<Res<ParticleVfxAssets>>,
    catalog: Option<Res<crate::SpellVfxCatalog>>,
    hanabi: Option<Res<crate::HanabiVfxAssets>>,
    mut impact_events: Option<MessageWriter<SpellImpactArrivalEvent>>,
) {
    let dt = time.delta_secs();

    for (entity, mut proj_tf, mut proj) in &mut proj_q {
        // An actor-bound projectile cannot hit a stale world position after its target disappears.
        if proj.target_entity.is_some_and(|e| transforms.get(e).is_err()) {
            commands.entity(entity).despawn();
            continue;
        }
        let dest = proj
            .target_entity
            .and_then(|e| transforms.get(e).ok().map(|t| t.translation + Vec3::Y * 1.0))
            .unwrap_or(proj.target_pos);

        let step = proj.speed * dt;
        proj.distance_traveled += step;

        let total_dist = proj.initial_distance.max(0.1);
        let progress = (proj.distance_traveled / total_dist).clamp(0.0, 1.0);
        let remaining_delta = dest - proj_tf.translation;
        let dist = remaining_delta.length();
        let is_lightning = quest3d_combat::is_lightning_spell(proj.spell_id);

        if dist <= step || dist < 0.35 || progress >= 1.0 {
            // Le projectile a atteint sa cible ! Déclenchement de l'impact visuel et sonore
            info!("[projectile] impact sort={} vitesse={:.1} parcouru={:.1}", proj.spell_id, proj.speed, proj.distance_traveled);
            commands.entity(entity).despawn();

            // R5 / TSK-511 : Émission de l'événement d'arrivée pour le système audio
            if let Some(ref mut writer) = impact_events {
                writer.write(SpellImpactArrivalEvent {
                    spell_id: proj.spell_id,
                    position: dest,
                    caster_guid: proj.caster_guid,
                });
            }

            let ground_pos = dest - Vec3::Y;
            let rendered = match (&catalog, &hanabi) {
                (Some(catalog), Some(hanabi)) => {
                    crate::spawn_spell_vfx_instance(
                        &mut commands,
                        catalog,
                        hanabi,
                        proj.spell_id,
                        ground_pos,
                        crate::VfxPhase::Impact,
                        proj.target_entity,
                        Vec3::ZERO,
                        crate::DEFAULT_LIFETIME_SECS,
                        proj.caster_guid,
                    ).is_some()
                }
                _ => false,
            };
            // TSK-718 : la sphère n'est qu'un repli faute de catalogue. Un sort
            // dont le kit d'impact n'a pas de modèle (Toucher guérisseur HD :
            // un son seul) ne montre rien dans le client.
            let sans_catalogue = catalog.as_ref().is_none_or(|c| c.table.is_none());
            if !rendered && sans_catalogue {
                spawn_spell_impact(&mut commands, &mut meshes, &mut materials, dest, proj.school);
            }

            // Explosion d'étincelles électriques à l'impact pour les sorts de foudre
            if is_lightning {
                if let Some(ref assets) = vfx_assets {
                    for i in 0..8 {
                        let angle = (i as f32) * (std::f32::consts::TAU / 8.0);
                        let vel = Vec3::new(angle.cos() * 4.5, (i as f32 * 1.5).sin() * 3.5, angle.sin() * 4.5);
                        commands.spawn((
                            Mesh3d(assets.sphere_mesh.clone()),
                            MeshMaterial3d(assets.lightning_material.clone()),
                            Transform::from_translation(dest).with_scale(Vec3::splat(0.15)),
                            ParticleInstance {
                                velocity: vel,
                                lifetime: 0.0,
                                max_lifetime: 0.25,
                                color_start: LinearRgba::rgb(0.7, 0.98, 1.0),
                                color_end: LinearRgba::rgb(0.1, 0.3, 0.9),
                                size_start: 0.15,
                                size_end: 0.02,
                                gravity: Vec3::new(0.0, -2.0, 0.0),
                                turbulence: 4.0,
                                phase_offset: i as f32,
                            },
                        ));
                    }
                }
            }
        } else {
            // Calcul de la position avec trajectoire balistique parabolique (TSK-509)
            let linear_pos = proj.origin_pos.lerp(dest, progress);
            let height_offset = 4.0 * proj.arc_height * progress * (1.0 - progress);
            let next_pos = linear_pos + Vec3::Y * height_offset;

            let vel = next_pos - proj_tf.translation;
            if vel.length_squared() > 1e-6 {
                proj_tf.look_to(vel.normalize(), Vec3::Y);
            }
            proj_tf.translation = next_pos;

            // Traînée de particules émise derrière le projectile en vol
            if let Some(ref assets) = vfx_assets {
                let (mat_handle, c_start, c_end, size, turb) = if is_lightning {
                    (
                        assets.lightning_material.clone(),
                        LinearRgba::rgb(0.65, 0.95, 1.0),
                        LinearRgba::rgb(0.1, 0.3, 0.95),
                        0.14,
                        4.0,
                    )
                } else {
                    let mat = match proj.school {
                        SpellSchool::Fire => assets.fire_material.clone(),
                        SpellSchool::Frost => assets.blizzard_material.clone(),
                        SpellSchool::Holy => assets.holy_material.clone(),
                        SpellSchool::Shadow => assets.shadow_material.clone(),
                        SpellSchool::Nature => assets.water_material.clone(),
                        _ => assets.arcane_material.clone(),
                    };
                    (
                        mat,
                        LinearRgba::from(proj.school.bevy_color()),
                        LinearRgba::BLACK,
                        0.12,
                        0.5,
                    )
                };

                let jitter = if is_lightning {
                    Vec3::new(
                        ((proj_tf.translation.x * 17.0).sin()) * 0.12,
                        ((proj_tf.translation.y * 19.0).cos()) * 0.12,
                        ((proj_tf.translation.z * 23.0).sin()) * 0.12,
                    )
                } else {
                    Vec3::ZERO
                };

                commands.spawn((
                    Mesh3d(assets.sphere_mesh.clone()),
                    MeshMaterial3d(mat_handle),
                    Transform::from_translation(proj_tf.translation + jitter).with_scale(Vec3::splat(size)),
                    ParticleInstance {
                        velocity: Vec3::new(0.0, 0.1, 0.0) + jitter * 2.0,
                        lifetime: 0.0,
                        max_lifetime: if is_lightning { 0.18 } else { 0.3 },
                        color_start: c_start,
                        color_end: c_end,
                        size_start: size,
                        size_end: 0.02,
                        gravity: Vec3::ZERO,
                        turbulence: turb,
                        phase_offset: 0.0,
                    },
                ));
            }
        }
    }
}

/// Fait grandir et disparaître les éclats d'impact de sorts
pub fn update_spell_impacts_system(
    mut commands: Commands,
    time: Res<Time>,
    mut impact_q: Query<(Entity, &mut Transform, &mut SpellImpactFx, Option<&mut PointLight>)>,
    children_q: Query<&Children>,
    mut child_light_q: Query<&mut PointLight, Without<SpellImpactFx>>,
) {
    for (entity, mut transform, mut fx, root_light) in &mut impact_q {
        fx.timer.tick(time.delta());
        let progress = (fx.timer.elapsed_secs() / fx.max_duration).clamp(0.0, 1.0);

        if fx.timer.is_finished() {
            if let Ok(mut cmd) = commands.get_entity(entity) {
                cmd.despawn();
            }
        } else {
            let scale = fx.initial_scale + (fx.target_scale - fx.initial_scale) * progress;
            transform.scale = Vec3::splat(scale);

            let intensity = 60_000.0 * (1.0 - progress);
            if let Some(mut light) = root_light {
                light.intensity = intensity;
            }

            if let Ok(children) = children_q.get(entity) {
                for child in children.iter() {
                    if let Ok(mut light) = child_light_q.get_mut(child) {
                        light.intensity = intensity;
                    }
                }
            }
        }
    }
}

/// Travel selection is independent of impact catalogue availability.
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn play_spell_release(
    commands: &mut Commands, catalog: &crate::SpellVfxCatalog, hanabi: &crate::HanabiVfxAssets,
    meshes: &mut Assets<Mesh>, materials: &mut Assets<StandardMaterial>,
    origin: Vec3, target_pos: Vec3, target: Option<Entity>, spell_id: u32,
    caster_guid: Option<u64>,
) {
    let archetype = quest3d_combat::classify_spell_archetype(spell_id);
    if matches!(archetype, quest3d_combat::SpellVisualArchetype::DirectTargetDamage { projectile: true, .. }) {
        spawn_spell_projectile(commands, catalog, hanabi, meshes, materials, origin, target_pos, target, spell_id, caster_guid);
        // Lightning is a beam with its own arrival/impact, not a traveling sphere.
        return;
    }
    commands.write_message(SpellImpactArrivalEvent { spell_id, position: target_pos, caster_guid });
    let rendered = crate::spawn_spell_vfx_instance(
        commands,
        catalog,
        hanabi,
        spell_id,
        target_pos,
        crate::VfxPhase::Impact,
        target,
        Vec3::ZERO,
        crate::DEFAULT_LIFETIME_SECS,
        caster_guid,
    ).is_some();
    // TSK-718 : même règle qu'à l'arrivée d'un projectile.
    if !rendered && catalog.table.is_none() {
        spawn_spell_impact(commands, meshes, materials, target_pos + Vec3::Y, archetype.school());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projectile_carries_caster_guid_and_calculates_ballistic_arc() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<StandardMaterial>>();
        app.init_resource::<Assets<Image>>();
        app.init_resource::<Assets<bevy_hanabi::EffectAsset>>();
        let hanabi = crate::HanabiVfxAssets::from_world(app.world_mut());
        let catalog = crate::SpellVfxCatalog::default();

        let origin = Vec3::new(0.0, 0.0, 0.0);
        let target_pos = Vec3::new(20.0, 0.0, 0.0);
        let caster_guid = Some(0x1234_5678_u64);

        let mut queue = bevy::ecs::world::CommandQueue::default();
        let mut commands = Commands::new(&mut queue, app.world_mut());
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();

        // Spawne une boule de feu (133)
        spawn_spell_projectile(
            &mut commands,
            &catalog,
            &hanabi,
            &mut meshes,
            &mut materials,
            origin,
            target_pos,
            None,
            133,
            caster_guid,
        );
        queue.apply(app.world_mut());

        let mut proj_query = app.world_mut().query::<&SpellProjectile>();
        let proj = proj_query.iter(app.world()).next().expect("projectile must exist");

        assert_eq!(proj.caster_guid, caster_guid, "le GUID du lanceur doit être conservé");
        assert_eq!(proj.spell_id, 133);
        assert!(proj.initial_distance > 15.0);
        assert!(proj.arc_height > 0.0, "la boule de feu doit avoir un arc balistique");
    }

    #[test]
    fn instant_heal_emits_one_arrival_event() {
        let mut app = App::new();
        app.add_message::<SpellImpactArrivalEvent>();
        app.init_resource::<Assets<Image>>();
        app.init_resource::<Assets<bevy_hanabi::EffectAsset>>();
        let hanabi=crate::HanabiVfxAssets::from_world(app.world_mut());
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let mut commands = Commands::new(&mut queue, app.world_mut());
        play_spell_release(&mut commands, &crate::SpellVfxCatalog::default(), &hanabi,
            &mut Assets::default(), &mut Assets::default(), Vec3::ZERO, Vec3::X*4.0, None, 331, Some(7));
        queue.apply(app.world_mut());
        let events=app.world().resource::<Messages<SpellImpactArrivalEvent>>();
        assert_eq!(events.len(),1,"instant release must reach the same audio arrival path as projectiles");
    }

    /// TSK-718 : catalogue chargé, sort sans modèle d'impact (Toucher
    /// guérisseur HD, Camouflage dans l'ombre) : aucune sphère de repli.
    #[test]
    fn un_sort_sans_modele_n_a_pas_de_boule_quand_le_catalogue_est_charge() {
        let mut app = App::new();
        app.add_message::<SpellImpactArrivalEvent>();
        app.init_resource::<Assets<Image>>();
        app.init_resource::<Assets<bevy_hanabi::EffectAsset>>();
        let hanabi = crate::HanabiVfxAssets::from_world(app.world_mut());
        let data = crate::hanabi_from_m2::build_spell_vfx_catalog_data(
            "tests/fixtures/missile_fixture.json", "tests/fixtures/does_not_exist.json");
        let catalog = crate::SpellVfxCatalog::from_data(data, &mut Assets::default(),
            &mut Assets::default(), &mut Assets::default(), &mut Assets::default());
        assert!(catalog.table.is_some());
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let mut commands = Commands::new(&mut queue, app.world_mut());
        play_spell_release(&mut commands, &catalog, &hanabi,
            &mut Assets::default(), &mut Assets::default(), Vec3::ZERO, Vec3::X*4.0, None, 5185, Some(7));
        queue.apply(app.world_mut());
        assert_eq!(app.world_mut().query::<&SpellImpactFx>().iter(app.world()).count(), 0);
        assert_eq!(app.world().resource::<Messages<SpellImpactArrivalEvent>>().len(), 1,
            "l'arrivée (son, dégâts) reste annoncée");
    }

    #[test]
    fn lost_projectile_target_cancels_without_ghost_impact() {
        let mut app=App::new();
        app.init_resource::<Time>();
        app.init_resource::<Assets<Mesh>>(); app.init_resource::<Assets<StandardMaterial>>();
        app.init_resource::<Assets<Image>>(); app.init_resource::<Assets<bevy_hanabi::EffectAsset>>();
        app.add_message::<SpellImpactArrivalEvent>();
        app.add_systems(Update,update_spell_projectiles_system);
        let hanabi=crate::HanabiVfxAssets::from_world(app.world_mut());
        let catalog=crate::SpellVfxCatalog::default();
        let target=app.world_mut().spawn(Transform::from_translation(Vec3::X*20.0)).id();
        let mut queue=bevy::ecs::world::CommandQueue::default();
        spawn_spell_projectile(&mut Commands::new(&mut queue,app.world_mut()),
            &catalog,&hanabi,&mut Assets::default(),&mut Assets::default(),Vec3::ZERO,Vec3::X*20.0,Some(target),133,Some(7));
        queue.apply(app.world_mut()); app.world_mut().despawn(target);
        app.world_mut().resource_mut::<Time>().advance_by(quest3d_plateforme::time::Duration::from_secs(5)); app.update();
        assert_eq!(app.world().resource::<Messages<SpellImpactArrivalEvent>>().len(),0);
        assert_eq!(app.world_mut().query::<&SpellProjectile>().iter(app.world()).count(),0);
        assert_eq!(app.world_mut().query::<&SpellImpactFx>().iter(app.world()).count(),0);
    }

    /// TSK-554 / C01+C02 : quand le catalogue fournit une couche Missile, le
    /// projectile porte les couches M2 (VfxBoneAttachment) et la sphère de repli
    /// (Mesh3d) n'est PAS spawnée. Sans catalogue, l'inverse (repli sphère).
    #[test]
    fn missile_uses_catalog_layers_over_sphere_fallback() {
        use crate::spell_visual::VfxBoneAttachment;

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<StandardMaterial>>();
        app.init_resource::<Assets<Image>>();
        app.init_resource::<Assets<bevy_hanabi::EffectAsset>>();
        let hanabi = crate::HanabiVfxAssets::from_world(app.world_mut());

        // Catalogue chargé depuis la fixture missile (sort 133 -> couche particule M2).
        let data = crate::hanabi_from_m2::build_spell_vfx_catalog_data(
            "tests/fixtures/missile_fixture.json",
            "tests/fixtures/does_not_exist.json",
        );
        let catalog = {
            let world = app.world_mut();
            let mut effects = world.resource_mut::<Assets<bevy_hanabi::EffectAsset>>();
            let effects = &mut *effects;
            // Emprunts séparés : on recharge chaque Assets ponctuellement.
            let mut images = Assets::<Image>::default();
            let mut meshes = Assets::<Mesh>::default();
            let mut materials = Assets::<StandardMaterial>::default();
            crate::SpellVfxCatalog::from_data(data, effects, &mut images, &mut meshes, &mut materials)
        };
        // Sanity : la fixture doit bien exposer une couche Missile pour 133.
        assert!(!catalog.layers_for_spell("133", crate::VfxPhase::Missile).is_empty(),
            "la fixture missile doit fournir au moins une couche pour le sort 133");

        // --- Branche catalogue (sort 133) ---
        let mut queue = bevy::ecs::world::CommandQueue::default();
        spawn_spell_projectile(&mut Commands::new(&mut queue, app.world_mut()),
            &catalog, &hanabi, &mut Assets::default(), &mut Assets::default(),
            Vec3::ZERO, Vec3::X*20.0, None, 133, Some(7));
        queue.apply(app.world_mut());

        let bones = app.world_mut().query::<&VfxBoneAttachment>().iter(app.world()).count();
        let meshes_catalog = app.world_mut().query::<&Mesh3d>().iter(app.world()).count();
        assert!(bones >= 1, "le missile doit porter au moins une couche M2 du catalogue");
        assert_eq!(meshes_catalog, 0, "aucune sphère de repli quand le catalogue fournit la couche");

        // --- Branche repli (catalogue vide) ---
        let mut app2 = App::new();
        app2.add_plugins(MinimalPlugins);
        app2.init_resource::<Assets<Image>>();
        app2.init_resource::<Assets<bevy_hanabi::EffectAsset>>();
        let hanabi2 = crate::HanabiVfxAssets::from_world(app2.world_mut());
        let empty = crate::SpellVfxCatalog::default();
        let mut queue2 = bevy::ecs::world::CommandQueue::default();
        spawn_spell_projectile(&mut Commands::new(&mut queue2, app2.world_mut()),
            &empty, &hanabi2, &mut Assets::default(), &mut Assets::default(),
            Vec3::ZERO, Vec3::X*20.0, None, 133, Some(7));
        queue2.apply(app2.world_mut());

        let bones2 = app2.world_mut().query::<&VfxBoneAttachment>().iter(app2.world()).count();
        let meshes_fallback = app2.world_mut().query::<&Mesh3d>().iter(app2.world()).count();
        assert_eq!(bones2, 0, "sans catalogue, aucune couche M2");
        assert!(meshes_fallback >= 2, "repli sphère : noyau + couronne attendus");
    }
}
