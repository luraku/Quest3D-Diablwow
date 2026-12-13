use bevy::prelude::*;
use quest3d_combat::SpellSchool;
use crate::color_ext::SpellSchoolColorExt;
use crate::particles::{spawn_aoe_particle_emitter, ParticleEffectKind};
use crate::hanabi_effects::HanabiVfxAssets;
use crate::hanabi_from_m2::SpellVfxCatalog;
use crate::spell_visual::{spawn_spell_vfx_instance, CastInstanceId, ChannelLinkedVfx, SpellVisualIdentity, SpellVisualInstance, DEFAULT_LIFETIME_SECS};

/// TSK-275 / TSK-461 / TSK-503 : Zone d'effet de sort persistant au sol (Blizzard, Choc de flammes, Pluie de feu, Consécration)
#[derive(Component, Debug, Clone)]
pub struct GroundAoeAreaFx {
    /// Filet de despawn local -- seule source de vérité pour les zones non liées à une
    /// canalisation réseau connue (pas de [`ChannelLinkedVfx`] posé au spawn). Pour les
    /// autres, la fin réelle est pilotée par `ActiveChannels` (cf.
    /// `spell_mechanics::sync_channel_linked_vfx_system` côté binaire principal) ; ce timer
    /// reste alors un filet de sécurité si jamais la mise à jour réseau n'arrivait plus.
    pub timer: Timer,
    pub school: SpellSchool,
    pub radius: f32,
    pub spell_id: u32,
    /// GUID du lanceur -- nécessaire pour retrouver la canalisation correspondante dans
    /// `ActiveChannels` (TSK-503).
    pub caster_guid: u64,
}

/// Marqueur pour les anneaux et runes au sol en rotation
#[derive(Component, Debug, Clone)]
pub struct VolumetricAoeRing {
    pub spin_speed: f32,
}

/// Marqueur pour la colonne volumétrique de lumière 3D
#[derive(Component, Debug, Clone)]
pub struct VolumetricAoePillar {
    pub base_scale: Vec3,
    pub pulse_speed: f32,
}

/// Spawne l'effet visuel 3D persistant et volumétrique pour un sort de zone au sol (TSK-275).
/// Combine des anneaux de démarcation émissifs, une colonne volumétrique de lumière 3D
/// et des particules GPU/CPU.
/// `caster_guid` : lanceur, nécessaire pour retrouver sa canalisation dans `ActiveChannels`
/// (TSK-503). `duration_secs` : durée de vie de la zone -- passer la durée réelle résolue
/// depuis `ActiveChannels::remaining_secs(caster_guid, spell_id)` quand disponible, sinon la
/// constante de repli historique (8.0) pour les sorts non canalisés (Consécration...).
/// `channel_linked` : `true` si `duration_secs` provient bien d'une canalisation réseau
/// active -- pose alors [`ChannelLinkedVfx`] sur la racine pour que
/// `spell_mechanics::sync_channel_linked_vfx_system` fasse disparaître la zone dès la fin
/// réelle de la canalisation (naturelle ou interrompue), au lieu d'attendre `timer`.
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn spawn_ground_aoe_effect(
    commands: &mut Commands,
    vfx_catalog: &SpellVfxCatalog,
    hanabi_assets: &HanabiVfxAssets,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    center: Vec3,
    radius: f32,
    spell_id: u32,
    school: SpellSchool,
    caster_guid: u64,
    duration_secs: f32,
    channel_linked: bool,
) {
    // TSK-1188 : le modele de zone du client (`PersistentAreaKit`, Ouragan : `Druid_Astral_Storm`)
    // remplace les anneaux et colonnes generes ; ils ne restent que pour un sort sans ce kit.
    if let Some(zone) = spawn_spell_vfx_instance(commands, vfx_catalog, hanabi_assets, spell_id, center,
        crate::hanabi_from_m2::VfxPhase::Zone, None, Vec3::ZERO, duration_secs.max(0.1), Some(caster_guid)) {
        if channel_linked {
            commands.entity(zone).insert(ChannelLinkedVfx { caster_guid, spell_id });
        }
        return;
    }
    let color = school.bevy_color();
    let srgba = color.to_srgba();

    // Entité racine regroupant toute la zone
    let mut root_cmds = commands.spawn((
        Transform::from_translation(center),
        Visibility::default(),
        GroundAoeAreaFx {
            timer: Timer::from_seconds(duration_secs.max(0.1), TimerMode::Once),
            school,
            radius,
            spell_id,
            caster_guid,
        },
    ));
    if channel_linked {
        root_cmds.insert(ChannelLinkedVfx { caster_guid, spell_id });
    }
    let root = root_cmds.id();

    // 1. Anneau extérieur émissif net (Torus calibré: tube=0.06, rayon=radius)
    let outer_ring = commands.spawn((
        Mesh3d(meshes.add(Torus::new(0.06, radius))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: color,
            emissive: LinearRgba::from(color) * 5.0,
            unlit: true,
            alpha_mode: AlphaMode::Add,
            ..default()
        })),
        Transform::from_translation(Vec3::new(0.0, 0.06, 0.0)),
        VolumetricAoeRing { spin_speed: 0.35 },
    )).id();

    // 2. Anneau intérieur concentrique tournant en sens inverse
    let inner_ring = commands.spawn((
        Mesh3d(meshes.add(Torus::new(0.04, radius * 0.62))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: color,
            emissive: LinearRgba::from(color) * 4.0,
            unlit: true,
            alpha_mode: AlphaMode::Add,
            ..default()
        })),
        Transform::from_translation(Vec3::new(0.0, 0.08, 0.0)),
        VolumetricAoeRing { spin_speed: -0.55 },
    )).id();

    // 3. Colonne de lumière volumétrique 3D (Cylindre émissif translucide Additive)
    let column_height = 4.5;
    let column_mat = materials.add(StandardMaterial {
        base_color: Color::srgba(srgba.red, srgba.green, srgba.blue, 0.16),
        emissive: LinearRgba::from(color) * 2.2,
        unlit: true,
        alpha_mode: AlphaMode::Add,
        cull_mode: None,
        ..default()
    });

    let light_column = commands.spawn((
        Mesh3d(meshes.add(Cylinder::new(radius * 0.95, column_height))),
        MeshMaterial3d(column_mat.clone()),
        Transform::from_translation(Vec3::new(0.0, column_height * 0.5, 0.0)),
        VolumetricAoePillar {
            base_scale: Vec3::ONE,
            pulse_speed: 2.2,
        },
    )).id();

    // 4. Noyau volumétrique central concentré
    let core_column = commands.spawn((
        Mesh3d(meshes.add(Cylinder::new(radius * 0.22, column_height * 1.3))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgba(srgba.red, srgba.green, srgba.blue, 0.25),
            emissive: LinearRgba::from(color) * 4.0,
            unlit: true,
            alpha_mode: AlphaMode::Add,
            cull_mode: None,
            ..default()
        })),
        Transform::from_translation(Vec3::new(0.0, (column_height * 1.3) * 0.5, 0.0)),
        VolumetricAoePillar {
            base_scale: Vec3::ONE,
            pulse_speed: 3.5,
        },
    )).id();

    // 5. PointLight pour l'illumination dynamique du sol et des personnages
    let light_child = commands.spawn((
        PointLight {
            color,
            intensity: 55_000.0,
            range: radius * 2.6,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_translation(Vec3::new(0.0, 1.2, 0.0)),
    )).id();

    commands.entity(root).add_child(outer_ring);
    commands.entity(root).add_child(inner_ring);
    commands.entity(root).add_child(light_column);
    commands.entity(root).add_child(core_column);
    commands.entity(root).add_child(light_child);

    // TSK-453 / DEC-025 : Rendu GPU réel du sort en priorité sur le repli procédural
    // TSK-503 : rattaché à l'identité de cast du lanceur -- déjà connu ici
    // (`caster_guid`), à la différence de `spawn_spell_vfx_layers` (générique).
    // `VfxPhase::Sustained` : zone persistante, pas un simple impact ponctuel.
    if spawn_spell_vfx_instance(commands, vfx_catalog, hanabi_assets, spell_id, center,
        crate::hanabi_from_m2::VfxPhase::Sustained, None, Vec3::ZERO, DEFAULT_LIFETIME_SECS, Some(caster_guid)).is_none() {
        let particle_kind = match spell_id {
            10 => ParticleEffectKind::Blizzard,
            5740 => ParticleEffectKind::RainOfFire,
            26573 => ParticleEffectKind::Consecration,
            2120 => ParticleEffectKind::Flamestrike,
            _ => match school {
                SpellSchool::Frost => ParticleEffectKind::Blizzard,
                SpellSchool::Fire => ParticleEffectKind::Flamestrike,
                SpellSchool::Holy => ParticleEffectKind::Consecration,
                SpellSchool::Heal => ParticleEffectKind::HealSparkles,
                SpellSchool::Shadow => ParticleEffectKind::ShadowTrail,
                _ => ParticleEffectKind::ArcaneSpiral,
            },
        };

        spawn_aoe_particle_emitter(commands, center, radius, particle_kind, duration_secs.max(0.1));
    }
}

/// TSK-1313 : zones a retirer pour n'en garder qu'une par lanceur et par sort, la plus recente (le plus
/// de temps restant). Entrees : `(entite, lanceur, sort, temps restant)`. En survie, Pluie de feu repart
/// toutes les 2,5 s pour 8 s : trois a quatre zones empilees (colonnes orange additives, lumieres)
/// couvraient l'ecran du demoniste a 3 images/s ; le client d'origine n'en montre qu'une par lanceur.
pub fn zones_en_double(zones: &[(Entity, u64, u32, f32)]) -> Vec<Entity> {
    let mut gardees: std::collections::HashMap<(u64, u32), (Entity, f32)> = std::collections::HashMap::new();
    let mut retirees = Vec::new();
    for &(e, lanceur, sort, reste) in zones {
        match gardees.get_mut(&(lanceur, sort)) {
            Some(g) if g.1 >= reste => retirees.push(e),
            Some(g) => {
                retirees.push(g.0);
                *g = (e, reste);
            }
            None => {
                gardees.insert((lanceur, sort), (e, reste));
            }
        }
    }
    retirees
}

/// Système de mise à jour, rotation douce et pulsation volumétrique des zones AOE au sol
#[allow(clippy::type_complexity)]
pub fn update_ground_aoe_system(
    mut commands: Commands,
    time: Res<Time>,
    mut aoe_q: Query<(Entity, &mut GroundAoeAreaFx)>,
    zones_modeles: Query<(Entity, &SpellVisualInstance, &SpellVisualIdentity, &CastInstanceId), Without<GroundAoeAreaFx>>,
    mut rings_q: Query<(&mut Transform, &VolumetricAoeRing), Without<GroundAoeAreaFx>>,
    mut pillars_q: Query<(&mut Transform, &VolumetricAoePillar), (Without<GroundAoeAreaFx>, Without<VolumetricAoeRing>)>,
) {
    let dt = time.delta_secs();
    let elapsed = time.elapsed_secs();

    for (entity, mut aoe) in aoe_q.iter_mut() {
        aoe.timer.tick(time.delta());
        if aoe.timer.is_finished() {
            commands.entity(entity).despawn();
        }
    }
    // TSK-1313 : une zone par lanceur et par sort (procedurale ou modele de zone du client).
    let mut zones: Vec<(Entity, u64, u32, f32)> = aoe_q
        .iter()
        .filter(|(_, a)| !a.timer.is_finished())
        .map(|(e, a)| (e, a.caster_guid, a.spell_id, a.timer.remaining_secs()))
        .collect();
    zones.extend(
        zones_modeles
            .iter()
            .filter(|(_, _, id, _)| id.phase == crate::hanabi_from_m2::VfxPhase::Zone)
            .map(|(e, i, id, c)| (e, c.0, id.spell_id, i.timer.remaining_secs())),
    );
    for e in zones_en_double(&zones) {
        commands.entity(e).try_despawn();
    }

    // Animation de rotation des anneaux
    for (mut tf, ring) in rings_q.iter_mut() {
        tf.rotate_y(ring.spin_speed * dt);
    }

    // Animation de pulsation volumétrique 3D des colonnes
    for (mut tf, pillar) in pillars_q.iter_mut() {
        let pulse = 1.0 + 0.05 * (elapsed * pillar.pulse_speed).sin();
        tf.scale = Vec3::new(pillar.base_scale.x * pulse, pillar.base_scale.y, pillar.base_scale.z * pulse);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-1313 : trois Pluies de feu du meme lanceur : seule la plus recente reste ; un autre lanceur
    /// ou un autre sort garde la sienne.
    #[test]
    fn une_seule_zone_par_lanceur_et_par_sort() {
        let e = |i: u32| Entity::from_raw_u32(i).unwrap();
        let zones = [(e(1), 7, 5740, 2.0), (e(2), 7, 5740, 7.5), (e(3), 7, 5740, 5.0), (e(4), 8, 5740, 1.0), (e(5), 7, 10, 3.0)];
        let r: std::collections::HashSet<Entity> = zones_en_double(&zones).into_iter().collect();
        assert_eq!(r, [e(1), e(3)].into_iter().collect());
        assert!(zones_en_double(&zones[3..]).is_empty());
    }
}
