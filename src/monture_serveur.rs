//! TSK-944 -- la monture que le serveur affiche sur le joueur (`UNIT_FIELD_MOUNTDISPLAYID`) :
//! griffon du vol en taxi, monture invoquee. Modele de creature (`CreatureDisplayInfo`) attache a
//! l'avatar. TSK-1146 : modele anime ; au sol `Stand`/`Run`, en vol (taxi ou vol libre) `Hover`/`Fly`,
//! repli sur une sequence proche quand le modele n'a pas celle voulue (`sequence_de_monture`).

use std::collections::HashMap;

use bevy::animation::graph::{AnimationGraphHandle, AnimationNodeIndex};
use bevy::prelude::*;

use crate::camera_follow::{Avatar, AvatarModelRoot, PlayerJumpState};
use crate::m2_loader::M2ModelCache;
use crate::net_entities::PlayerStats;

/// Sequences M2 d'une monture (`AnimationData.dbc`).
pub const ANIM_STAND: u16 = 0;
pub const ANIM_RUN: u16 = 5;
pub const ANIM_FLY: u16 = 135;
pub const ANIM_HOVER: u16 = 193;

/// Le modele de monture attache a l'avatar et l'affichage qu'il represente.
#[derive(Component)]
pub struct MontureAffichee(pub u32);

/// Graphe de la monture, lecteurs rattaches, sequence jouee, position precedente de l'avatar.
#[derive(Component)]
pub struct AnimationsDeMonture {
    graph: Handle<AnimationGraph>,
    noeuds: HashMap<u16, AnimationNodeIndex>,
    lecteurs: Vec<Entity>,
    jouee: Option<u16>,
    precedente: Option<Vec3>,
}

/// TSK-1146 C02 : decalage du corps du cavalier : l'attache 0 de la monture (repere M2, Z en haut)
/// passee dans le repere de la scene (Y en haut).
pub fn siege_du_cavalier(siege_m2: Vec3) -> Vec3 {
    crate::coords::zup_rotation() * siege_m2
}

/// La sequence a jouer, parmi `disponibles` (celles du modele) : par etat, une liste de preferences, la premiere
/// presente l'emporte, `Stand` sinon (toute monture l'a). Identifiants d'`AnimationData.dbc` (wowdev wiki, M2).
/// TSK-1451 : regle ecrite pour Quest3D. Une monture volante sans `Fly` court en l'air plutot que de rester figee ;
/// sans `Hover`, elle plane en position de vol.
pub fn sequence_de_monture(disponibles: &[u16], bouge: bool, en_vol: bool) -> u16 {
    let preferences: &[u16] = match (en_vol, bouge) {
        (true, true) => &[ANIM_FLY, ANIM_RUN],
        (true, false) => &[ANIM_HOVER, ANIM_FLY],
        (false, true) => &[ANIM_RUN],
        (false, false) => &[],
    };
    preferences.iter().copied().find(|s| disponibles.contains(s)).unwrap_or(ANIM_STAND)
}

#[allow(clippy::too_many_arguments)]
pub fn afficher_la_monture_du_serveur_system(
    stats: Option<Res<PlayerStats>>,
    avatar: Query<Entity, With<Avatar>>,
    mut corps: Query<&mut Transform, With<AvatarModelRoot>>,
    montures: Query<(Entity, &MontureAffichee)>,
    mut cache: Option<ResMut<M2ModelCache>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut clips: ResMut<Assets<AnimationClip>>,
    mut graphes: ResMut<Assets<AnimationGraph>>,
    mut inverses: ResMut<Assets<bevy::render::mesh::skinning::SkinnedMeshInverseBindposes>>,
    mut commands: Commands,
) {
    let voulu = stats.as_ref().and_then(|s| s.mount_display_id).unwrap_or(0);
    let courante = montures.iter().next();
    if courante.map(|(_, m)| m.0).unwrap_or(0) == voulu {
        return;
    }
    if let Some((e, _)) = courante {
        commands.entity(e).despawn();
    }
    // TSK-1146 C02 : sans monture, le corps reprend sa place a l'origine de l'avatar.
    for mut tf in &mut corps {
        tf.translation = Vec3::ZERO;
    }
    if voulu == 0 {
        return;
    }
    let (Ok(avatar), Some(cache)) = (avatar.single(), cache.as_mut()) else { return };
    let Some((charge, joints, m2, brut)) = cache.load_animated_creature(voulu, &mut meshes, &mut materials, &mut images) else {
        warn!("[monture] affichage {voulu} sans modele : monture invisible");
        return;
    };
    // TSK-1130 : le siege du cavalier est l'attache 0 de la monture (WoWee `kTaxiSeatAttachmentId`).
    // TSK-1146 C02 : la monture est a la position du serveur, le corps du cavalier remonte au siege.
    let siege = m2.attachments.iter().find(|a| a.id == 0).map(|a| Vec3::from(a.position)).unwrap_or(Vec3::ZERO);
    let rotation = crate::coords::zup_rotation();
    let (graph, noeuds, _) = crate::m2_anim_loader::build_animation_graph(&m2, &brut, &joints, &mut clips, &mut graphes, &[ANIM_STAND, ANIM_RUN, ANIM_FLY, ANIM_HOVER]);
    info!("[monture] affichage {voulu} attache a l'avatar (siege {siege:?}, sequences {:?})", noeuds.keys().collect::<Vec<_>>());
    let racine = commands
        .spawn((
            Transform::IDENTITY,
            Visibility::default(),
            MontureAffichee(voulu),
            AnimationsDeMonture { graph, noeuds, lecteurs: Vec::new(), jouee: None, precedente: None },
        ))
        .id();
    commands.entity(avatar).add_child(racine);
    for mut tf in &mut corps {
        tf.translation = siege_du_cavalier(siege);
    }
    let parties = if charge.parts.is_empty() { vec![(charge.mesh.clone(), charge.material.clone())] } else { charge.parts.clone() };
    let mut avec_os = Vec::new();
    for (maillage, materiau) in parties {
        let Some(m) = meshes.get(&maillage) else { continue };
        if m.count_vertices() == 0 {
            continue;
        }
        let a_des_os = m.attribute(Mesh::ATTRIBUTE_JOINT_INDEX).is_some();
        let enfant = commands.spawn((Mesh3d(maillage), MeshMaterial3d(materiau), Transform::from_rotation(rotation))).id();
        commands.entity(racine).add_child(enfant);
        if a_des_os {
            avec_os.push(enfant);
        }
    }
    if !avec_os.is_empty() && !joints.is_empty() {
        crate::m2_anim_loader::build_m2_skeleton_multi(&mut commands, racine, &avec_os, &joints, &mut inverses);
    }
}

/// Le lecteur ne sous la monture prend le graphe de la monture (pas celui de l'avatar, voir
/// `camera_follow::attach_avatar_animation_player`, qui s'arrete a une monture).
pub fn attacher_le_lecteur_de_monture_system(
    mut commands: Commands,
    lecteurs: Query<Entity, Added<AnimationPlayer>>,
    parents: Query<&ChildOf>,
    mut montures: Query<&mut AnimationsDeMonture>,
) {
    for entite in &lecteurs {
        let mut courant = entite;
        while let Ok(p) = parents.get(courant) {
            courant = p.parent();
            if let Ok(mut m) = montures.get_mut(courant) {
                commands.entity(entite).try_insert(AnimationGraphHandle(m.graph.clone()));
                m.lecteurs.push(entite);
                m.jouee = None;
                break;
            }
        }
    }
}

/// Mouvement de l'avatar d'une image a l'autre (taxi compris) et vol : sequence de la monture.
pub fn animer_la_monture_system(
    time: Res<Time>,
    avatar: Query<&GlobalTransform, With<Avatar>>,
    saut: Option<Res<PlayerJumpState>>,
    taxi: Option<Res<crate::trajectoire_imposee::TrajectoireImposee>>,
    mut montures: Query<&mut AnimationsDeMonture>,
    mut lecteurs: Query<&mut AnimationPlayer>,
) {
    let Ok(avatar) = avatar.single() else { return };
    let ici = avatar.translation();
    let dt = time.delta_secs().max(1e-4);
    let en_vol = saut.is_some_and(|s| s.en_vol) || taxi.is_some_and(|t| t.active());
    for mut m in &mut montures {
        // Au-dela de 1 yd/s, la monture court (le seuil ecarte les petites corrections de position).
        let bouge = m.precedente.is_some_and(|p| p.distance(ici) / dt > 1.0);
        m.precedente = Some(ici);
        let disponibles: Vec<u16> = m.noeuds.keys().copied().collect();
        let seq = sequence_de_monture(&disponibles, bouge, en_vol);
        if m.jouee == Some(seq) || m.lecteurs.is_empty() {
            continue;
        }
        let Some(&noeud) = m.noeuds.get(&seq) else { continue };
        for &l in &m.lecteurs {
            if let Ok(mut lecteur) = lecteurs.get_mut(l) {
                lecteur.stop_all();
                lecteur.play(noeud).repeat();
            }
        }
        m.jouee = Some(seq);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-1146 C02 : le siege de l'hippogriffe (attache 0 a 1,94 m au-dessus de l'origine du modele)
    /// remonte le cavalier d'autant, vers le haut de la scene.
    #[test]
    fn le_cavalier_monte_au_siege() {
        let d = siege_du_cavalier(Vec3::new(-0.27, 0.0, 1.935));
        assert!((d.y - 1.935).abs() < 1e-3, "{d:?}");
    }

    #[test]
    fn la_sequence_suit_l_etat_avec_ses_replis() {
        let griffon = [ANIM_STAND, ANIM_RUN, ANIM_FLY, ANIM_HOVER];
        assert_eq!(sequence_de_monture(&griffon, false, false), ANIM_STAND);
        assert_eq!(sequence_de_monture(&griffon, true, false), ANIM_RUN);
        assert_eq!(sequence_de_monture(&griffon, true, true), ANIM_FLY);
        assert_eq!(sequence_de_monture(&griffon, false, true), ANIM_HOVER);
        // Cheval : pas de sequence de vol.
        let cheval = [ANIM_STAND, ANIM_RUN];
        assert_eq!(sequence_de_monture(&cheval, true, true), ANIM_RUN);
        assert_eq!(sequence_de_monture(&cheval, false, true), ANIM_STAND);
        // Vol sans Hover : Fly.
        assert_eq!(sequence_de_monture(&[ANIM_STAND, ANIM_FLY], false, true), ANIM_FLY);
        // Modele sans rien : Stand.
        assert_eq!(sequence_de_monture(&[], true, true), ANIM_STAND);
    }
}
