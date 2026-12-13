//! Le modèle de l'avatar suit l'apparence que le serveur lui donne (TSK-813).
//!
//! En forme de félin, d'ours, etc., `UNIT_FIELD_DISPLAYID` du joueur change et diffère de
//! `UNIT_FIELD_NATIVEDISPLAYID`. Le modèle de créature remplace alors celui du personnage ;
//! quand les deux redeviennent égaux, le personnage est rechargé.

use bevy::prelude::*;

use crate::camera_follow::{AvatarAnimState, AvatarAnimations, AvatarBodyMesh, AvatarModelRoot, M2NativeAvatarMesh};
use crate::coords;
use crate::m2_loader::{HumanoidExtraInfo, LoadedM2Model, M2ModelCache};
use crate::net_entities::PlayerStats;
use crate::net_movement::LocalPlayerAppearance;

/// Le display de créature à montrer, `None` quand c'est le personnage lui-même.
pub fn apparence_de_forme(courant: Option<u32>, natif: Option<u32>) -> Option<u32> {
    match (courant, natif) {
        (Some(c), Some(n)) if c != 0 && n != 0 && c != n => Some(c),
        _ => None,
    }
}

fn identite(apparence: &LocalPlayerAppearance) -> HumanoidExtraInfo {
    let mut equipe = [None; 19];
    for (slot, &(display, _)) in apparence.initial_equipment.iter().enumerate().take(19) {
        if display > 0 {
            equipe[slot] = Some(display);
        }
    }
    HumanoidExtraInfo {
        race_id: apparence.race,
        sex_id: apparence.gender,
        skin_id: apparence.skin,
        face_id: apparence.face,
        hair_style_id: apparence.hair_style,
        hair_color_id: apparence.hair_color,
        facial_hair_id: apparence.facial_hair,
        equipped_display_ids: equipe,
        cape_display_id: apparence.initial_equipment.get(14).map(|&(id, _)| id).filter(|&id| id > 0),
        ..Default::default()
    }
}

/// TSK-1429 : ce qui, dans l'equipement, choisit des sous-maillages du personnage 3.3.5a : les
/// `geosetGroup` de la chemise, du torse, de la ceinture, des jambes, des pieds et des mains, et la presence
/// d'une cape et d'un tabard.
fn cle_des_geosets(cache: &M2ModelCache, equipe: &[Option<u32>; 19]) -> [Option<[u32; 3]>; 8] {
    let groupes = |e: usize| equipe[e].map(|d| cache.item_display_index.as_ref().and_then(|i| i.geoset_groups.get(&d).copied()).unwrap_or([0; 3]));
    let present = |e: usize| equipe[e].map(|_| [0; 3]);
    [groupes(3), groupes(4), groupes(5), groupes(6), groupes(7), groupes(9), present(14), present(18)]
}

#[allow(clippy::too_many_arguments)]
pub fn modele_de_forme_system(
    mut commands: Commands,
    stats: Res<PlayerStats>,
    apparence: Res<LocalPlayerAppearance>,
    cache: Option<ResMut<M2ModelCache>>,
    racines: Query<(Entity, Option<&Children>), With<AvatarModelRoot>>,
    mut appliquee: Local<Option<u32>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut clips: ResMut<Assets<AnimationClip>>,
    mut graphes: ResMut<Assets<AnimationGraph>>,
    mut poses: ResMut<Assets<bevy::render::mesh::skinning::SkinnedMeshInverseBindposes>>,
    peau: Option<Res<crate::char_composite::AvatarCompositeSkinState>>,
    mut equipement_hd: Local<Option<[Option<u32>; 19]>>,
    mut apparence_hd: Local<Option<[u8; 5]>>,
) {
    // TSK-1430 (diagnostic) : `QUEST3D_SANS_FORME=1` garde le modele du personnage (pertes du GPU Adreno en survie).
    static SANS_FORME: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| quest3d_plateforme::env::var("QUEST3D_SANS_FORME").is_ok_and(|v| v == "1"));
    if *SANS_FORME {
        return;
    }
    let voulue = apparence_de_forme(stats.display_id, stats.display_natif);
    // TSK-1153 : la peau HD est composee au chargement du modele ; un changement d'equipement
    // (calcule par `avatar_composite_skin_system`) recharge donc le personnage.
    // TSK-1292 : en client moderne (Cata), l'equipement est suivi sans atlas 3.3.5 et le personnage est toujours HD.
    let moderne = peau.as_ref().is_some_and(|p| p.equipement_moderne);
    let equipement = peau.filter(|p| p.composite_material.is_some() || p.equipement_moderne).map(|p| p.last_equipped_display_ids);
    // TSK-1429 : en 3.3.5a, l'atlas suit l'equipement sans recharger le modele, mais les sous-maillages
    // (gants, manches, robe, ceinture, bottes, genouilleres, cape, tabard) se choisissent au chargement : un changement qui les
    // touche recharge aussi le personnage.
    let geosets_changent = |avant: [Option<u32>; 19], apres: [Option<u32>; 19]| {
        cache.as_deref().is_none_or(|c| cle_des_geosets(c, &avant) != cle_des_geosets(c, &apres))
    };
    let equipement_change = voulue.is_none()
        && equipement.is_some()
        && equipement_hd.is_some_and(|avant| {
            Some(avant) != equipement
                && (crate::personnages_hd::actif() || moderne || equipement.is_some_and(|apres| geosets_changent(avant, apres)))
        });
    // TSK-1410 : en client moderne, une apparence changee (barbier) recharge aussi le personnage HD.
    let visage = [apparence.skin, apparence.face, apparence.hair_style, apparence.hair_color, apparence.facial_hair];
    // TSK-666 : en 3.3.5a aussi, le barbier change coiffure et pilosite (geosets) et la couleur des cheveux (texture
    // de la partie) : le personnage est recharge ; peau et visage suivent dans l'atlas (`char_composite`).
    let apparence_change = voulue.is_none() && apparence_hd.is_some_and(|avant| avant != visage);
    *apparence_hd = Some(visage);
    let equipement_change = equipement_change || apparence_change;
    if equipement_hd.is_none() {
        *equipement_hd = equipement;
    }
    if voulue == *appliquee && !equipement_change {
        return;
    }
    *equipement_hd = equipement.or(*equipement_hd);
    let (Some(mut cache), Ok((racine, enfants))) = (cache, racines.single()) else { return };

    let charge = match voulue {
        Some(display) => cache.load_animated_creature(display, &mut meshes, &mut materials, &mut images),
        None => cache.load_animated_character(
            apparence.race,
            apparence.gender,
            Some(&HumanoidExtraInfo {
                equipped_display_ids: equipement.unwrap_or(identite(&apparence).equipped_display_ids),
                cape_display_id: equipement.and_then(|e| e[14]).or(identite(&apparence).cape_display_id),
                ..identite(&apparence)
            }),
            &mut meshes,
            &mut materials,
            &mut images,
        ),
    };
    // Un display sans modèle laisse l'avatar tel quel, sans retenter à chaque image.
    *appliquee = voulue;
    let Some((loaded, joints, m2_model, m2_raw)) = charge else {
        warn!("[forme] aucun modèle pour l'apparence {voulue:?}, avatar inchangé");
        return;
    };
    let LoadedM2Model { parts, part_texture_types, .. } = &loaded;
    if joints.is_empty() || parts.is_empty() {
        warn!("[forme] modèle {voulue:?} sans squelette ou sans parties, avatar inchangé");
        return;
    }

    for enfant in enfants.into_iter().flat_map(|e| e.iter()) {
        commands.entity(enfant).despawn();
    }

    let (graphe, noeuds) =
        crate::m2_anim_loader::build_avatar_animation_graph(&m2_model, &m2_raw, &joints, &mut clips, &mut graphes);
    let melange = graphes
        .get_mut(&graphe)
        .and_then(|mut g| crate::m2_anim_loader::ajouter_le_melange(&m2_model, &joints, &mut g, &noeuds));
    let mut peaux = Vec::new();
    for (idx, (mesh, materiau)) in parts.iter().enumerate() {
        let skinne = meshes.get(mesh).is_some_and(|m| m.attribute(Mesh::ATTRIBUTE_JOINT_INDEX).is_some());
        let corps = part_texture_types
            .get(idx)
            .copied()
            .flatten()
            .map(|t| matches!(t, 1 | 11 | 12 | 13))
            .unwrap_or(idx == 0);
        let mut partie = commands.spawn((
            Mesh3d(mesh.clone()),
            MeshMaterial3d(materiau.clone()),
            Transform::from_rotation(coords::zup_rotation()),
            M2NativeAvatarMesh,
        ));
        // Seul le personnage reçoit l'atlas de peau et d'équipement.
        if corps && voulue.is_none() && !loaded.hd {
            partie.insert(AvatarBodyMesh);
        }
        let id = partie.id();
        commands.entity(racine).add_child(id);
        if skinne {
            peaux.push(id);
        }
    }
    crate::m2_anim_loader::build_m2_skeleton_with_attachments(
        &mut commands,
        racine,
        &peaux,
        &joints,
        &m2_model.attachments,
        &m2_model.bones,
        &mut poses,
    );
    commands.insert_resource(AvatarAnimations {
        graph: graphe,
        nodes: noeuds,
        player_entities: Vec::new(),
        current: AvatarAnimState::default(),
        action_timer: None,
        is_resting: false,
        melange,
    });
    info!("[forme] modèle de l'avatar remplacé : apparence {voulue:?}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_forme_n_est_montree_que_si_l_apparence_differe_de_la_native() {
        assert_eq!(apparence_de_forme(Some(892), Some(55)), Some(892));
        assert_eq!(apparence_de_forme(Some(55), Some(55)), None);
        assert_eq!(apparence_de_forme(None, Some(55)), None);
        assert_eq!(apparence_de_forme(Some(0), Some(55)), None);
    }
}
