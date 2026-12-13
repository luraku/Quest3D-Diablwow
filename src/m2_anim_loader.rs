//! TSK-257 — Générateur en mémoire d'AnimationClip & AnimationGraph Bevy (0.19) depuis les données M2.
//! Convertit les M2Bone + M2Sequence → hiérarchie de joints et AnimationGraph.
//!
//! Adaptation a l'API d'animation de Bevy (inchangee de 0.15 a 0.19) :
//! - `AnimatableKeyframeCurve` est utilisé à la place de `UnevenSampleAutoCurve`
//!   (même sémantique : interpolation linéaire sur timestamps non uniformes).
//! - `AnimatableCurve::new(animated_field!(Transform::translation), curve)` pour les 3 canaux.
//! - `AnimationTargetId::from_iter(...)` pour identifier chaque joint par son nom.

use std::collections::HashMap;
use bevy::animation::graph::{AnimationGraph, AnimationNodeIndex, AnimationNodeType};
use bevy::animation::{
    animated_field, animation_curves::{AnimatableCurve, AnimatableKeyframeCurve},
    AnimatedBy, AnimationClip, AnimationPlayer, AnimationTargetId,
};
use bevy::prelude::*;
use bevy::render::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
use quest3d_formats::m2::M2Model;

/// IDs WoW officiels des animations courantes (AnimationData.dbc)
pub const ANIM_STAND: u16 = 0;
pub const ANIM_WALK: u16 = 4;
#[cfg(test)]
pub const ANIM_RUN: u16 = 5;
#[cfg(test)]
pub const ANIM_ATTACK_UNARMED: u16 = 26;
#[cfg(test)]
pub const ANIM_DEATH: u16 = 64;
#[cfg(test)]
pub const ANIM_SPELL_CAST: u16 = 130;
#[cfg(test)]
pub const ANIM_SPELL_PRECAST: u16 = 129;

#[cfg(test)]
/// Séquence standard des 7 animations de combat / déplacement principales
pub const CORE_M2_ANIMATIONS: [u16; 7] = [
    ANIM_STAND,
    ANIM_WALK,
    ANIM_RUN,
    ANIM_SPELL_PRECAST,
    ANIM_ATTACK_UNARMED,
    ANIM_SPELL_CAST,
    ANIM_DEATH,
];

/// Nœud de joint dans la hiérarchie Bevy
#[derive(Debug, Clone)]
pub struct M2JointNode {
    pub name: String,
    pub parent_idx: Option<usize>,
    pub local_bind_transform: Transform,
    /// TSK-1036 : os de doigt (cote 0 = main droite, 1 = gauche) et sa pose « main fermee ».
    pub doigt: Option<(u8, Transform)>,
}

/// TSK-1036 : sequence `HandsClosed` d'AnimationData.dbc.
pub const ANIM_HANDS_CLOSED: u16 = 15;

/// TSK-1036 : marque les os des doigts avec leur pose « main fermee » (sequence 15, une
/// seule cle). Os cles 8-12 = doigts droits, 13-17 = doigts gauches, descendants compris.
/// Le client joue cette pose sur les doigts d'une main qui tient un objet.
pub fn marquer_les_doigts(joints: &mut [M2JointNode], m2: &M2Model, raw: &[u8]) {
    let Some(seq) = m2.animations.iter().position(|s| s.id == ANIM_HANDS_CLOSED) else { return };
    let mut cote: Vec<Option<u8>> = Vec::with_capacity(m2.bones.len());
    for b in &m2.bones {
        let c = match b.key_bone_id {
            8..=12 => Some(0),
            13..=17 => Some(1),
            _ => usize::try_from(b.parent_bone).ok().and_then(|p| cote.get(p).copied().flatten()),
        };
        cote.push(c);
    }
    for (i, joint) in joints.iter_mut().enumerate() {
        let Some(c) = cote.get(i).copied().flatten() else { continue };
        let d = m2.extract_bone_anim_data(raw, i, seq);
        let Some(r) = d.rotation.as_ref().and_then(|k| k.values_f32.first()) else { continue };
        let mut pose = joint.local_bind_transform;
        pose.rotation = Quat::from_xyzw(r[0], r[1], r[2], r[3]).normalize();
        if let Some(t) = d.translation.as_ref().and_then(|k| k.values_f32.first()) {
            pose.translation = joint.local_bind_transform.translation + Vec3::new(t[0], t[1], t[2]);
        }
        joint.doigt = Some((c, pose));
    }
}

/// TSK-1036 : os de doigt d'un squelette M2, avec sa pose fermee et sa pose de repos.
#[derive(Component, Debug, Clone)]
pub struct DoigtM2 {
    pub cote: u8,
    pub pose: Transform,
    pub repos: Transform,
    pub ferme: bool,
}

/// TSK-1036 : point d'attache d'une main (0 = droite, 1 = gauche ou bouclier).
#[derive(Component, Debug, Clone, Copy)]
pub struct AttacheDeMain(pub u8);

/// TSK-1036 : une main dont le point d'attache porte un objet se ferme. Tourne apres
/// l'animation : la sequence courante pose les doigts, cette pose les referme.
pub fn fermer_les_mains_system(
    attaches: Query<(&AttacheDeMain, &ChildOf, Option<&Children>)>,
    animes: Query<&AnimatedBy>,
    mut doigts: Query<(&mut DoigtM2, &AnimatedBy, &mut Transform)>,
) {
    let mut fermees: Vec<(Entity, u8)> = Vec::new();
    for (main, parent, enfants) in &attaches {
        if enfants.is_some_and(|c| !c.is_empty()) {
            if let Ok(a) = animes.get(parent.parent()) {
                fermees.push((a.0, main.0));
            }
        }
    }
    for (mut doigt, anime, mut t) in &mut doigts {
        let ferme = fermees.contains(&(anime.0, doigt.cote));
        if ferme {
            t.rotation = doigt.pose.rotation;
            t.translation = doigt.pose.translation;
        } else if doigt.ferme {
            t.rotation = doigt.repos.rotation;
            t.translation = doigt.repos.translation;
        }
        if doigt.ferme != ferme {
            doigt.ferme = ferme;
        }
    }
}

/// Construit la hiérarchie de joints depuis les M2Bone.
/// La pivot de chaque bone est convertie en Transform local par rapport au parent.
///
/// TSK-373 Lot E : la logique pure (parsing M2Bone -> translation locale) vit désormais
/// dans `quest3d-anim::skeleton::build_joint_hierarchy` (agnostique de Bevy) -- cette
/// fonction ne fait plus que projeter `glam::Vec3` en `Transform` Bevy.
pub fn build_joint_hierarchy(m2: &M2Model) -> Vec<M2JointNode> {
    quest3d_anim::build_joint_hierarchy(m2)
        .into_iter()
        .map(|joint| M2JointNode {
            name: joint.name,
            parent_idx: joint.parent_idx,
            local_bind_transform: Transform::from_translation(joint.local_bind_translation),
            doigt: None,
        })
        .collect()
}

use crate::camera_follow::AvatarAnimState;

pub const ALL_AVATAR_STATES: [AvatarAnimState; 26] = [
    AvatarAnimState::Idle,
    AvatarAnimState::Walk,
    AvatarAnimState::Run,
    AvatarAnimState::JumpStart,
    AvatarAnimState::JumpLoop,
    AvatarAnimState::JumpLand,
    AvatarAnimState::CombatReady,
    AvatarAnimState::Attack,
    AvatarAnimState::Attack2H,
    AvatarAnimState::AttackBow,
    AvatarAnimState::Parry,
    AvatarAnimState::Dodge,
    AvatarAnimState::Spellcast,
    AvatarAnimState::Wound,
    AvatarAnimState::Sit,
    AvatarAnimState::Sleep,
    AvatarAnimState::Kneel,
    AvatarAnimState::SwimIdle,
    AvatarAnimState::Swim,
    AvatarAnimState::Death,
    AvatarAnimState::Dead,
    AvatarAnimState::SpellcastOmni,
    AvatarAnimState::Mount,
    AvatarAnimState::FlyIdle,
    AvatarAnimState::FlyWalk,
    AvatarAnimState::FlyRun,
];

/// Résout l'index de séquence M2 correspondant le mieux à un AvatarAnimState.
/// Tente une liste prioritaire d'IDs d'animation WoW pour chaque état (supporte créatures et humanoïdes).
/// TSK-1029 : identifiants verifies contre `AnimationData.dbc` du client 3.3.5a (97 SitGround, 100 Sleep, 115 KneelLoop,
/// 9 CombatWound, 6 Dead) ; assis/dormir/genoux/blesse/mort pointaient sur Walkbackwards, HandsClosed, Attack2HL, Spell.
pub fn resolve_m2_sequence_idx(m2: &M2Model, state: AvatarAnimState) -> Option<usize> {
    let candidate_ids: &[u16] = match state {
        AvatarAnimState::Idle => &[0, 3],
        AvatarAnimState::Walk => &[4, 0],
        AvatarAnimState::Run => &[5, 4, 0],
        AvatarAnimState::JumpStart => &[37, 38, 0],
        AvatarAnimState::JumpLoop => &[38, 5, 0],
        AvatarAnimState::JumpLand => &[39, 38, 0],
        AvatarAnimState::CombatReady => &[26, 16, 17, 18, 0],
        AvatarAnimState::Attack => &[16, 26, 17, 27, 18, 33, 0],
        AvatarAnimState::Attack2H => &[18, 33, 17, 26, 0],
        AvatarAnimState::AttackBow => &[46, 35, 29, 26, 17, 0],
        AvatarAnimState::Parry => &[21, 22, 20, 26, 0],
        AvatarAnimState::Dodge => &[30, 26, 0],
        AvatarAnimState::Spellcast => &[51, 53, 31, 54, 52, 32, 130, 131, 67, 0],
        AvatarAnimState::SpellcastOmni => &[52, 54, 51, 53, 0],
        AvatarAnimState::Mount => &[91, 0],
        // TSK-1351 : variantes « vol » (palier 3) ; un modele sans elles garde son animation au sol.
        AvatarAnimState::FlyIdle => &[229, 0],
        AvatarAnimState::FlyWalk => &[233, 229, 4, 0],
        AvatarAnimState::FlyRun => &[234, 233, 229, 5, 4, 0],
        AvatarAnimState::Wound => &[9, 8, 0],
        AvatarAnimState::Sit => &[97, 96, 0],
        AvatarAnimState::Sleep => &[100, 99, 0],
        AvatarAnimState::Kneel => &[115, 114, 0],
        AvatarAnimState::SwimIdle => &[41, 0],
        AvatarAnimState::Swim => &[42, 4, 5, 0],
        AvatarAnimState::Death => &[1, 0],
        AvatarAnimState::Dead => &[6, 1, 0],
    };
    for &id in candidate_ids {
        if let Some(pos) = m2.animations.iter().position(|s| s.id == id) {
            return Some(pos);
        }
    }
    None
}

/// Construit un AnimationGraph couvrant tous les 21 états AvatarAnimState pour un modèle M2 (avatar ou créature).
/// Renvoie le Handle<AnimationGraph> et le vecteur ordonné des 21 nœuds.
#[allow(clippy::map_entry)] // TSK-1417 : insertion conditionnelle (duree > 0) apres un long calcul
pub fn build_avatar_animation_graph(
    m2: &M2Model,
    m2_raw_data: &[u8],
    joints: &[M2JointNode],
    animation_clips: &mut Assets<AnimationClip>,
    animation_graphs: &mut Assets<AnimationGraph>,
) -> (Handle<AnimationGraph>, Vec<AnimationNodeIndex>) {
    let mut seq_to_clip_idx: HashMap<usize, usize> = HashMap::new();
    let mut clip_handles: Vec<Handle<AnimationClip>> = Vec::new();
    // Clips en construction : (clip, canaux animes (os, 0 translation / 1 rotation / 2 echelle), duree).
    #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
    let mut en_cours: Vec<(AnimationClip, std::collections::HashSet<(usize, u8)>, f32)> = Vec::new();

    for &state in &ALL_AVATAR_STATES {
        if let Some(seq_idx) = resolve_m2_sequence_idx(m2, state) {
            if !seq_to_clip_idx.contains_key(&seq_idx) {
                let duration_secs = m2.animations[seq_idx].duration as f32 / 1000.0;
                if duration_secs > 0.0 {
                    let mut clip = AnimationClip::default();
                    let mut has_curves = false;
                    let mut canaux: std::collections::HashSet<(usize, u8)> = Default::default();

                    for (bone_idx, joint_node) in joints.iter().enumerate() {
                        let anim_data = m2.extract_bone_anim_data(m2_raw_data, bone_idx, seq_idx);
                        let target_id = AnimationTargetId::from_iter([&joint_node.name]);

                        // Translation
                        if let Some(kf) = &anim_data.translation {
                            let keyframes: Option<Vec<(f32, Vec3)>> = if kf.timestamps_ms.len() >= 2 {
                                Some(kf.timestamps_ms.iter()
                                    .zip(kf.values_f32.iter())
                                    .map(|(&t, v)| (
                                        t as f32 / 1000.0,
                                        joint_node.local_bind_transform.translation + Vec3::new(v[0], v[1], v[2]),
                                    ))
                                    .collect())
                            } else if kf.timestamps_ms.len() == 1 {
                                let v = kf.values_f32[0];
                                let val = joint_node.local_bind_transform.translation + Vec3::new(v[0], v[1], v[2]);
                                Some(vec![(0.0, val), (duration_secs, val)])
                            } else {
                                None
                            };
                            if let Some(kfs) = keyframes {
                                if let Ok(curve) = AnimatableKeyframeCurve::new(kfs) {
                                    clip.add_curve_to_target(
                                        target_id,
                                        AnimatableCurve::new(animated_field!(Transform::translation), curve),
                                    );
                                    has_curves = true;
                                    canaux.insert((bone_idx, 0));
                                }
                            }
                        }

                        // Rotation
                        if let Some(kf) = &anim_data.rotation {
                            let keyframes: Option<Vec<(f32, Quat)>> = if kf.timestamps_ms.len() >= 2 {
                                Some(kf.timestamps_ms.iter()
                                    .zip(kf.values_f32.iter())
                                    .map(|(&t, v)| (t as f32 / 1000.0, Quat::from_xyzw(v[0], v[1], v[2], v[3]).normalize()))
                                    .collect())
                            } else if kf.timestamps_ms.len() == 1 {
                                let v = kf.values_f32[0];
                                let val = Quat::from_xyzw(v[0], v[1], v[2], v[3]).normalize();
                                Some(vec![(0.0, val), (duration_secs, val)])
                            } else {
                                None
                            };
                            if let Some(kfs) = keyframes {
                                if let Ok(curve) = AnimatableKeyframeCurve::new(kfs) {
                                    clip.add_curve_to_target(
                                        target_id,
                                        AnimatableCurve::new(animated_field!(Transform::rotation), curve),
                                    );
                                    has_curves = true;
                                    canaux.insert((bone_idx, 1));
                                }
                            }
                        }

                        // Scale
                        if let Some(kf) = &anim_data.scale {
                            let keyframes: Option<Vec<(f32, Vec3)>> = if kf.timestamps_ms.len() >= 2 {
                                Some(kf.timestamps_ms.iter()
                                    .zip(kf.values_f32.iter())
                                    .map(|(&t, v)| (t as f32 / 1000.0, Vec3::new(v[0], v[1], v[2])))
                                    .collect())
                            } else if kf.timestamps_ms.len() == 1 {
                                let v = kf.values_f32[0];
                                let val = Vec3::new(v[0], v[1], v[2]);
                                Some(vec![(0.0, val), (duration_secs, val)])
                            } else {
                                None
                            };
                            if let Some(kfs) = keyframes {
                                if let Ok(curve) = AnimatableKeyframeCurve::new(kfs) {
                                    clip.add_curve_to_target(
                                        target_id,
                                        AnimatableCurve::new(animated_field!(Transform::scale), curve),
                                    );
                                    has_curves = true;
                                    canaux.insert((bone_idx, 2));
                                }
                            }
                        }
                    }

                    if has_curves {
                        seq_to_clip_idx.insert(seq_idx, en_cours.len());
                        en_cours.push((clip, canaux, duration_secs));
                    }
                }
            }
        }
    }

    // Un os qu'une sequence n'anime pas garde, dans Bevy, la derniere valeur recue : sorti de l'eau,
    // l'avatar courait couche, l'os de la nage restant bascule (2026-11-05). Chaque canal anime par
    // au moins une sequence recoit, dans les autres, une courbe constante a sa pose de repos.
    let animes: std::collections::HashSet<(usize, u8)> = en_cours.iter().flat_map(|(_, c, _)| c.iter().copied()).collect();
    for (clip, canaux, duree) in &mut en_cours {
        for &(os, canal) in animes.difference(canaux) {
            let Some(joint) = joints.get(os) else { continue };
            let cible = AnimationTargetId::from_iter([&joint.name]);
            let repos = joint.local_bind_transform;
            let ajoute = match canal {
                0 => AnimatableKeyframeCurve::new([(0.0, repos.translation), (*duree, repos.translation)])
                    .map(|c| clip.add_curve_to_target(cible, AnimatableCurve::new(animated_field!(Transform::translation), c))),
                1 => AnimatableKeyframeCurve::new([(0.0, repos.rotation), (*duree, repos.rotation)])
                    .map(|c| clip.add_curve_to_target(cible, AnimatableCurve::new(animated_field!(Transform::rotation), c))),
                _ => AnimatableKeyframeCurve::new([(0.0, repos.scale), (*duree, repos.scale)])
                    .map(|c| clip.add_curve_to_target(cible, AnimatableCurve::new(animated_field!(Transform::scale), c))),
            };
            let _ = ajoute;
        }
    }
    for (clip, _, _) in en_cours {
        clip_handles.push(animation_clips.add(clip));
    }

    if clip_handles.is_empty() {
        let graph = AnimationGraph::new();
        let handle = animation_graphs.add(graph);
        return (handle, vec![AnimationNodeIndex::new(0); ALL_AVATAR_STATES.len()]);
    }

    let (graph, graph_nodes) = AnimationGraph::from_clips(clip_handles);
    let graph_handle = animation_graphs.add(graph);

    let default_node = seq_to_clip_idx
        .get(&0)
        .and_then(|&idx| graph_nodes.get(idx).copied())
        .or_else(|| graph_nodes.first().copied())
        .unwrap_or(AnimationNodeIndex::new(0));

    let nodes: Vec<AnimationNodeIndex> = ALL_AVATAR_STATES
        .iter()
        .map(|&state| {
            resolve_m2_sequence_idx(m2, state)
                .and_then(|seq_idx| seq_to_clip_idx.get(&seq_idx))
                .and_then(|&clip_idx| graph_nodes.get(clip_idx).copied())
                .unwrap_or(default_node)
        })
        .collect();

    (graph_handle, nodes)
}

/// TSK-1444 : noeuds masques du melange par os, un par etat comme `nodes` : `bas[etat]` n'anime que le
/// bassin et les jambes, `haut[etat]` que la colonne et ce qu'elle porte (bras, epaules, tete). Le client
/// officiel joue ainsi l'attaque sur le haut du corps pendant que les jambes courent.
#[derive(Clone, Debug)]
pub struct Melange {
    pub bas: Vec<AnimationNodeIndex>,
    pub haut: Vec<AnimationNodeIndex>,
}

const GROUPE_HAUT: u32 = 0;
const GROUPE_BAS: u32 = 1;

/// TSK-1444 : os du haut du corps : l'os cle 4 (SpineLow, enfant de Root a cote des hanches) et ses
/// descendants. L'ordre M2 place le parent avant l'enfant.
pub fn os_du_haut_du_corps(m2: &M2Model) -> Vec<bool> {
    let mut haut: Vec<bool> = Vec::with_capacity(m2.bones.len());
    for b in &m2.bones {
        let parent = usize::try_from(b.parent_bone).ok().and_then(|p| haut.get(p).copied()).unwrap_or(false);
        haut.push(b.key_bone_id == 4 || parent);
    }
    haut
}

/// TSK-1444 : ajoute au graphe de `build_avatar_animation_graph` les groupes de masques et les copies
/// masquees de ses clips. `None` sans os de colonne (formes animales...) : pas de melange.
pub fn ajouter_le_melange(
    m2: &M2Model,
    joints: &[M2JointNode],
    graph: &mut AnimationGraph,
    nodes: &[AnimationNodeIndex],
) -> Option<Melange> {
    let haut = os_du_haut_du_corps(m2);
    if !haut.contains(&true) {
        return None;
    }
    for (i, joint) in joints.iter().enumerate() {
        let groupe = if haut.get(i).copied().unwrap_or(false) { GROUPE_HAUT } else { GROUPE_BAS };
        graph.add_target_to_mask_group(AnimationTargetId::from_iter([&joint.name]), groupe);
    }
    let mut copies: HashMap<(AnimationNodeIndex, u64), AnimationNodeIndex> = HashMap::new();
    let mut copie = |graph: &mut AnimationGraph, n: AnimationNodeIndex, masque: u64| {
        if let Some(&c) = copies.get(&(n, masque)) {
            return Some(c);
        }
        let AnimationNodeType::Clip(clip) = &graph.get(n)?.node_type else { return None };
        let c = graph.add_clip_with_mask(clip.clone(), masque, 1.0, graph.root);
        copies.insert((n, masque), c);
        Some(c)
    };
    let bas = nodes.iter().map(|&n| copie(graph, n, 1 << GROUPE_HAUT)).collect::<Option<Vec<_>>>()?;
    let haut = nodes.iter().map(|&n| copie(graph, n, 1 << GROUPE_BAS)).collect::<Option<Vec<_>>>()?;
    Some(Melange { bas, haut })
}

/// TSK-1005 : `build_animation_graph(.., &[ANIM_STAND])` donnerait-il un noeud `Stand` ? Meme test
/// que lui (sequence 0 de duree > 0, au moins un canal de bone avec une cle), sans construire de
/// clip : un decor pour lequel c'est faux n'aura jamais de squelette (`decors_animes`).
pub fn a_une_sequence_stand(m2: &M2Model, m2_raw_data: &[u8]) -> bool {
    let Some(seq_idx) = m2.animations.iter().position(|s| s.id == ANIM_STAND) else { return false };
    if m2.animations[seq_idx].duration == 0 {
        return false;
    }
    let n = build_joint_hierarchy(m2).len();
    (0..n).any(|bone| {
        let d = m2.extract_bone_anim_data(m2_raw_data, bone, seq_idx);
        [&d.translation, &d.rotation, &d.scale].iter().any(|k| k.as_ref().is_some_and(|k| !k.timestamps_ms.is_empty()))
    })
}

/// TSK-1449 : coupe une piste a `duree_ms`, avec une cle interpolee a cette date si une cle la depasse.
fn borner_a_la_sequence(k: &mut quest3d_formats::m2::AnimKeyframes, duree_ms: u32) {
    let Some(i) = k.timestamps_ms.iter().position(|&t| t > duree_ms) else { return };
    let v = if i == 0 {
        k.values_f32[0]
    } else {
        let (t0, t1) = (k.timestamps_ms[i - 1], k.timestamps_ms[i]);
        let f = (duree_ms - t0) as f32 / (t1 - t0) as f32;
        let (a, b) = (k.values_f32[i - 1], k.values_f32[i]);
        std::array::from_fn(|j| a[j] + (b[j] - a[j]) * f)
    };
    k.timestamps_ms.truncate(i);
    k.values_f32.truncate(i);
    if k.timestamps_ms.last() != Some(&duree_ms) {
        k.timestamps_ms.push(if i == 0 { 0 } else { duree_ms });
        k.values_f32.push(v);
    }
}

/// Construit les AnimationClip Bevy depuis les keyframes M2, pour un ensemble d'IDs d'animation.
/// Retourne le Handle<AnimationGraph>, le mapping id → node, et le nœud par défaut (STAND ou premier).
///
/// Note Bevy : `AnimatableKeyframeCurve::new(keyframes)` nécessite au moins 2 keyframes.
/// Si un canal n'a qu'un seul keyframe, il est ignoré (pas d'interpolation possible).
pub fn build_animation_graph(
    m2: &M2Model,
    m2_raw_data: &[u8],
    joints: &[M2JointNode],
    animation_clips: &mut Assets<AnimationClip>,
    animation_graphs: &mut Assets<AnimationGraph>,
    anim_ids: &[u16],
) -> (Handle<AnimationGraph>, HashMap<u16, AnimationNodeIndex>, Option<AnimationNodeIndex>) {
    let mut clip_handles: Vec<Handle<AnimationClip>> = Vec::new();
    let mut id_to_clip_idx: HashMap<u16, usize> = HashMap::new();

    for &anim_id in anim_ids {
        let Some(seq_idx) = m2.animations.iter().position(|s| s.id == anim_id) else {
            continue;
        };

        let duration_secs = m2.animations[seq_idx].duration as f32 / 1000.0;
        if duration_secs <= 0.0 { continue; }

        let mut clip = AnimationClip::default();
        let mut has_curves = false;

        let mut donnees: Vec<_> = (0..joints.len()).map(|b| m2.extract_bone_anim_data(m2_raw_data, b, seq_idx)).collect();
        // TSK-1449 : une piste a sequence globale est lue comme une piste de la sequence 0 ; ses cles
        // couvrent toute la boucle globale (689 s pour TaurenMale, dont la marche est la sequence 0) et
        // allongeaient le clip : la marche se figeait apres un cycle. Une sequence qui a ses propres cles
        // est bornee a sa duree ; un decor anime par ses seules pistes globales garde leur boucle.
        let propres = donnees.iter().zip(&m2.bones).any(|(d, os)| {
            [(&d.translation, &os.translation), (&d.rotation, &os.rotation), (&d.scale, &os.scale)]
                .iter()
                .any(|(k, piste)| piste.global_sequence < 0 && k.is_some())
        });
        if propres {
            for d in &mut donnees {
                for k in [&mut d.translation, &mut d.rotation, &mut d.scale].into_iter().flatten() {
                    borner_a_la_sequence(k, m2.animations[seq_idx].duration);
                }
            }
        }

        for ((bone_idx, joint_node), anim_data) in joints.iter().enumerate().zip(donnees) {
            let target_id = AnimationTargetId::from_iter([&joint_node.name]);

            // Translation
            if let Some(kf) = &anim_data.translation {
                let keyframes: Option<Vec<(f32, Vec3)>> = if kf.timestamps_ms.len() >= 2 {
                    Some(kf.timestamps_ms.iter()
                        .zip(kf.values_f32.iter())
                        .map(|(&t, v)| (
                            t as f32 / 1000.0,
                            joint_node.local_bind_transform.translation + Vec3::new(v[0], v[1], v[2]),
                        ))
                        .collect())
                } else if kf.timestamps_ms.len() == 1 {
                    let v = kf.values_f32[0];
                    let val = joint_node.local_bind_transform.translation + Vec3::new(v[0], v[1], v[2]);
                    Some(vec![(0.0, val), (duration_secs, val)])
                } else {
                    None
                };
                if let Some(kfs) = keyframes {
                    if let Ok(curve) = AnimatableKeyframeCurve::new(kfs) {
                        clip.add_curve_to_target(
                            target_id,
                            AnimatableCurve::new(animated_field!(Transform::translation), curve),
                        );
                        has_curves = true;
                    }
                }
            }

            // Rotation (Quaternion)
            if let Some(kf) = &anim_data.rotation {
                let keyframes: Option<Vec<(f32, Quat)>> = if kf.timestamps_ms.len() >= 2 {
                    Some(kf.timestamps_ms.iter()
                        .zip(kf.values_f32.iter())
                        .map(|(&t, v)| (t as f32 / 1000.0, Quat::from_xyzw(v[0], v[1], v[2], v[3]).normalize()))
                        .collect())
                } else if kf.timestamps_ms.len() == 1 {
                    let v = kf.values_f32[0];
                    let val = Quat::from_xyzw(v[0], v[1], v[2], v[3]).normalize();
                    Some(vec![(0.0, val), (duration_secs, val)])
                } else {
                    None
                };
                if let Some(kfs) = keyframes {
                    if let Ok(curve) = AnimatableKeyframeCurve::new(kfs) {
                        clip.add_curve_to_target(
                            target_id,
                            AnimatableCurve::new(animated_field!(Transform::rotation), curve),
                        );
                        has_curves = true;
                    }
                }
            }

            // Scale
            if let Some(kf) = &anim_data.scale {
                let keyframes: Option<Vec<(f32, Vec3)>> = if kf.timestamps_ms.len() >= 2 {
                    Some(kf.timestamps_ms.iter()
                        .zip(kf.values_f32.iter())
                        .map(|(&t, v)| (t as f32 / 1000.0, Vec3::new(v[0], v[1], v[2])))
                        .collect())
                } else if kf.timestamps_ms.len() == 1 {
                    let v = kf.values_f32[0];
                    let val = Vec3::new(v[0], v[1], v[2]);
                    Some(vec![(0.0, val), (duration_secs, val)])
                } else {
                    None
                };
                if let Some(kfs) = keyframes {
                    if let Ok(curve) = AnimatableKeyframeCurve::new(kfs) {
                        clip.add_curve_to_target(
                            target_id,
                            AnimatableCurve::new(animated_field!(Transform::scale), curve),
                        );
                        has_curves = true;
                    }
                }
            }
        }

        if has_curves {
            let handle = animation_clips.add(clip);
            let idx = clip_handles.len();
            clip_handles.push(handle);
            id_to_clip_idx.insert(anim_id, idx);
        }
    }

    if clip_handles.is_empty() {
        let graph = AnimationGraph::new();
        let handle = animation_graphs.add(graph);
        return (handle, HashMap::new(), None);
    }

    let (graph, nodes) = AnimationGraph::from_clips(clip_handles);
    let graph_handle = animation_graphs.add(graph);

    let anim_id_to_node: HashMap<u16, AnimationNodeIndex> = id_to_clip_idx
        .into_iter()
        .filter_map(|(id, idx)| nodes.get(idx).map(|&node| (id, node)))
        .collect();

    let default_node = anim_id_to_node.get(&ANIM_STAND).copied()
        .or_else(|| anim_id_to_node.values().next().copied());

    (graph_handle, anim_id_to_node, default_node)
}

/// TSK-258/TSK-286 (fix) : la première mouture de ce module se contentait
/// d'insérer un marqueur `PendingM2Animation` sur l'entité racine, consommé
/// par un système `Update` séparé un tick plus tard. Or `build_bevy_mesh`
/// (`m2_loader.rs`) attache systématiquement les attributs
/// `ATTRIBUTE_JOINT_INDEX`/`ATTRIBUTE_JOINT_WEIGHT` à la géométrie M2 dès
/// que le modèle a des bones (fix bind-pose figée de TSK-286) -- et Bevy
/// dérive la clé de spécialisation "skinned" du pipeline PBR **directement
/// du layout du vertex buffer du mesh** (`bevy_pbr::render::mesh::is_skinned`),
/// indépendamment de la présence du composant `SkinnedMesh` sur l'entité au
/// moment de l'extraction. Un système différé (même mis juste après le
/// spawn dans le même `Update`, sans `.chain()`) ne peut pas garantir que
/// `SkinnedMesh` soit posé sur l'entité mesh avant que `Extract` ne tourne
/// pour cette même frame -- d'où un crash wgpu "bind group incompatible
/// avec skinned_mesh_layout" garanti dès la toute première frame de rendu
/// de chaque PNJ/mob M2 animé, quel que soit l'ordre relatif des systèmes.
///
/// Cette fonction construit donc la hiérarchie d'os + `SkinnedMesh` de
/// façon **synchrone**, dans le même lot de `Commands` que le spawn du mesh
/// lui-même (`net_entities.rs`), pour que les deux soient appliqués au même
/// point de synchronisation, avant tout `Extract` -- garantissant qu'aucune
/// frame ne voit jamais un mesh à attributs de joints sans `SkinnedMesh`
/// assorti.
///
/// Construit la hiérarchie de joints (un par `M2JointNode`, dans le même
/// ordre que `ATTRIBUTE_JOINT_INDEX` référence les bones M2), calcule les
/// matrices de bind pose inverses (composition cumulative des transforms
/// locaux le long de la chaîne de parenté -- l'ordre M2 garantit
/// `parent_idx < i`), les enregistre dans `Assets<SkinnedMeshInverseBindposes>`,
/// attache le `SkinnedMesh` correspondant sur `mesh_entity`, et spawn un
/// unique `AnimationPlayer` en enfant direct de `root` (qui porte déjà
/// `RemoteAnimations` le cas échéant) afin que
/// `attach_remote_animation_player_system` (`net_entities.rs`, qui remonte
/// les parents à la recherche de `RemoteAnimations`) le détecte et branche
/// le graphe d'animation, sans dupliquer cette logique ici. Retourne
/// l'entité `AnimationPlayer` créée.
pub fn build_m2_skeleton(
    commands: &mut Commands,
    root: Entity,
    mesh_entity: Entity,
    joints: &[M2JointNode],
    inverse_bindposes_assets: &mut Assets<SkinnedMeshInverseBindposes>,
) -> Entity {
    build_m2_skeleton_with_attachments(commands, root, &[mesh_entity], joints, &[], &[], inverse_bindposes_assets)
}

/// Construit la hiérarchie d'os et attache `SkinnedMesh` à une ou plusieurs entités de maillage (batches multi-matériaux)
pub fn build_m2_skeleton_multi(
    commands: &mut Commands,
    root: Entity,
    mesh_entities: &[Entity],
    joints: &[M2JointNode],
    inverse_bindposes_assets: &mut Assets<SkinnedMeshInverseBindposes>,
) -> Entity {
    build_m2_skeleton_with_attachments(commands, root, mesh_entities, joints, &[], &[], inverse_bindposes_assets)
}

/// TSK-1188 : comme `build_m2_skeleton_multi`, et rend aussi l'entite de chaque os (indice M2), pour
/// y rattacher les halos des os panneaux.
pub fn build_m2_skeleton_avec_os(
    commands: &mut Commands,
    root: Entity,
    mesh_entities: &[Entity],
    joints: &[M2JointNode],
    inverse_bindposes_assets: &mut Assets<SkinnedMeshInverseBindposes>,
) -> (Entity, Vec<Entity>) {
    let mut os = Vec::new();
    let lecteur = construire_le_squelette(commands, root, mesh_entities, joints, &[], &[], inverse_bindposes_assets, &mut os);
    (lecteur, os)
}

/// TSK-404: Construit la hiérarchie d'os et instancie les points d'attachement M2 (mains, boucliers, dos/fourreau)
pub fn build_m2_skeleton_with_attachments(
    commands: &mut Commands,
    root: Entity,
    mesh_entities: &[Entity],
    joints: &[M2JointNode],
    attachments: &[quest3d_formats::m2::M2Attachment],
    bones: &[quest3d_formats::m2::M2Bone],
    inverse_bindposes_assets: &mut Assets<SkinnedMeshInverseBindposes>,
) -> Entity {
    construire_le_squelette(commands, root, mesh_entities, joints, attachments, bones, inverse_bindposes_assets, &mut Vec::new())
}

#[allow(clippy::too_many_arguments)]
fn construire_le_squelette(
    commands: &mut Commands,
    root: Entity,
    mesh_entities: &[Entity],
    joints: &[M2JointNode],
    attachments: &[quest3d_formats::m2::M2Attachment],
    bones: &[quest3d_formats::m2::M2Bone],
    inverse_bindposes_assets: &mut Assets<SkinnedMeshInverseBindposes>,
    os_rendus: &mut Vec<Entity>,
) -> Entity {
    let player_entity = commands.spawn((
        AnimationPlayer::default(),
        Transform::from_rotation(crate::coords::zup_rotation()),
        Visibility::default(),
    )).id();
    commands.entity(root).add_child(player_entity);

    let mut joint_entities: Vec<Entity> = Vec::with_capacity(joints.len());
    let mut world_bind_mats: Vec<Mat4> = Vec::with_capacity(joints.len());
    for joint_node in joints {
        let local_mat = joint_node.local_bind_transform.to_matrix();
        let world_mat = match joint_node.parent_idx {
            Some(p) if p < world_bind_mats.len() => world_bind_mats[p] * local_mat,
            _ => local_mat,
        };
        world_bind_mats.push(world_mat);

        let target_id = AnimationTargetId::from_iter([&joint_node.name]);
        let joint_entity = commands
            .spawn((
                joint_node.local_bind_transform,
                Name::new(joint_node.name.clone()),
                target_id,
                AnimatedBy(player_entity),
            ))
            .id();
        if let Some((cote, pose)) = joint_node.doigt {
            commands.entity(joint_entity).insert(DoigtM2 { cote, pose, repos: joint_node.local_bind_transform, ferme: false });
        }
        let parent_entity = match joint_node.parent_idx {
            Some(p) => joint_entities.get(p).copied().unwrap_or(player_entity),
            None => player_entity,
        };
        commands.entity(parent_entity).add_child(joint_entity);
        joint_entities.push(joint_entity);
    }

    // TSK-404: Instanciation des points d'attachement M2 pour l'équipement.
    // att.position est en coordonnées absolues de modèle M2. Comme joint_entity
    // est déjà positionné au pivot du bone (bone.pivot), la translation locale
    // de l'attachement sous joint_entity doit être relative au pivot (att.position - bone.pivot).
    for att in attachments {
        if let Some(&joint_entity) = joint_entities.get(att.bone as usize) {
            let att_name = match att.id {
                0 => "attach_shield",
                1 => "attach_hand_right",
                2 => "attach_hand_left",
                26 => "attach_sheath_main",
                27 => "attach_sheath_off",
                28 => "attach_sheath_shield",
                other => format!("attach_{other}").leak() as &str,
            };
            let bone_pivot = bones
                .get(att.bone as usize)
                .map(|b| Vec3::from_array(b.pivot))
                .unwrap_or(Vec3::ZERO);
            let local_att_pos = Vec3::from_array(att.position) - bone_pivot;
            let att_entity = commands
                .spawn((
                    Transform::from_translation(local_att_pos),
                    Name::new(att_name.to_string()),
                    Visibility::default(),
                ))
                .id();
            match att.id {
                1 => { commands.entity(att_entity).insert(AttacheDeMain(0)); }
                0 | 2 => { commands.entity(att_entity).insert(AttacheDeMain(1)); }
                _ => {}
            }
            commands.entity(joint_entity).add_child(att_entity);
        }
    }

    // `joints` (donc `joint_entities`) est vide quand le mesh n'a PAS reçu
    // d'attributs de squelettage (`m2_loader::has_skin_attrs` false, cf.
    // `build_bevy_mesh`/`static_variant_of`) -- typiquement un modèle animé
    // (créature/PNJ) sans le moindre bone. Attacher `SkinnedMesh` dans ce
    // cas force Bevy à spécialiser le pipeline PBR en mode skinné
    // (`skinned_mesh_layout`) alors que le mesh utilise le bind group
    // "model only" (pas d'attribut joint) -- même crash wgpu que celui déjà
    // documenté pour les doodads statiques (TSK-290/TSK-293), mais côté
    // entités animées cette fois.
    if !joint_entities.is_empty() {
        let inverse_bindposes: Vec<Mat4> = world_bind_mats.iter().map(|m| m.inverse()).collect();
        let inverse_bindposes_handle = inverse_bindposes_assets.add(SkinnedMeshInverseBindposes::from(inverse_bindposes));

        for &mesh_entity in mesh_entities {
            commands.entity(mesh_entity).insert(SkinnedMesh {
                inverse_bindposes: inverse_bindposes_handle.clone(),
                joints: joint_entities.clone(),
            });
        }
    }
    *os_rendus = joint_entities;

    player_entity
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-1029 : un modele qui a Walkbackwards (13), SitGround (97), Spell (2) et Dead (6) : assis et mort
    /// au sol choisissent les animations du client, pas les premieres trouvees.
    #[test]
    fn tsk1029_assis_et_mort_suivent_animation_data() {
        let m2 = quest3d_formats::m2::M2Model {
            animations: [0u16, 2, 6, 8, 9, 13, 14, 15, 19, 97, 100, 115]
                .iter()
                .map(|&id| quest3d_formats::m2::M2Sequence { id, ..Default::default() })
                .collect(),
            ..Default::default()
        };
        let id = |e| m2.animations[resolve_m2_sequence_idx(&m2, e).unwrap()].id;
        assert_eq!(
            [id(AvatarAnimState::Sit), id(AvatarAnimState::Sleep), id(AvatarAnimState::Kneel), id(AvatarAnimState::Wound), id(AvatarAnimState::Dead)],
            [97, 100, 115, 9, 6]
        );
    }

    #[test]
    fn test_core_animations_table() {
        assert!(CORE_M2_ANIMATIONS.contains(&ANIM_STAND));
        assert!(CORE_M2_ANIMATIONS.contains(&ANIM_WALK));
        assert!(CORE_M2_ANIMATIONS.contains(&ANIM_RUN));
    }

    #[test]
    fn test_creature_animation_evaluation() {
        let cache = crate::m2_loader::M2ModelCache::new();
        let Some(ref mpq) = cache.mpq_set else { return; };
        let norm_path = r"Character\Troll\Female\TrollFemale.m2";
        let Some(m2_bytes) = mpq.read(norm_path) else { return; };
        let Ok(m2_model) = quest3d_formats::m2::M2Model::parse(&m2_bytes) else { return; };
        let joints = build_joint_hierarchy(&m2_model);

        let mut clips = Assets::<AnimationClip>::default();
        let mut graphs = Assets::<AnimationGraph>::default();

        let (_graph_handle, anim_nodes, default_node) = build_animation_graph(
            &m2_model,
            &m2_bytes,
            &joints,
            &mut clips,
            &mut graphs,
            &CORE_M2_ANIMATIONS,
        );

        println!("TrollFemale joints: {}, anim_nodes: {:?}, default_node: {:?}", joints.len(), anim_nodes, default_node);
        assert!(!joints.is_empty());
    }

    /// TSK-1449 : une cle au-dela de la duree est coupee, avec une valeur interpolee a la duree.
    #[test]
    fn tsk1449_une_piste_est_bornee_a_la_sequence() {
        let mut k = quest3d_formats::m2::AnimKeyframes { timestamps_ms: vec![0, 500, 2000], values_f32: vec![[0.0; 4], [1.0; 4], [4.0; 4]], value_dim: 3 };
        borner_a_la_sequence(&mut k, 1000);
        assert_eq!((k.timestamps_ms, k.values_f32), (vec![0, 500, 1000], vec![[0.0; 4], [1.0; 4], [2.0; 4]]));
        let mut k = quest3d_formats::m2::AnimKeyframes { timestamps_ms: vec![0, 1000], values_f32: vec![[0.0; 4], [1.0; 4]], value_dim: 3 };
        borner_a_la_sequence(&mut k, 1000);
        assert_eq!(k.timestamps_ms, vec![0, 1000]);
    }

    /// TSK-1449 : pour les 20 modeles de joueur du client, les clips d'attente et de marche durent
    /// exactement leur sequence (la marche du tauren durait 689 s : pistes a sequence globale).
    #[test]
    fn tsk1449_les_clips_des_joueurs_durent_leur_sequence() {
        let cache = crate::m2_loader::M2ModelCache::new();
        let Some(ref mpq) = cache.mpq_set else { eprintln!("client WotLK absent : test ignore"); return };
        let mut verifies = 0;
        for race in [1u8, 2, 3, 4, 5, 6, 7, 8, 10, 11] {
            for sexe in [0u8, 1] {
                let chemin = crate::m2_loader::character_m2_path(race, sexe);
                let Some(mut octets) = mpq.read(&chemin) else { continue };
                let m2 = M2Model::parse(&octets).expect("parse");
                let racine = &chemin[..chemin.len() - 3];
                m2.integrer_les_anims_externes(&mut octets, |id, v| mpq.read(&format!("{racine}{id:04}-{v:02}.anim")));
                let joints = build_joint_hierarchy(&m2);
                let (mut clips, mut graphes) = (Assets::<AnimationClip>::default(), Assets::<AnimationGraph>::default());
                for id in [ANIM_STAND, ANIM_WALK] {
                    let (_, noeuds, _) = build_animation_graph(&m2, &octets, &joints, &mut clips, &mut graphes, &[id]);
                    assert!(noeuds.contains_key(&id), "{chemin} : pas de clip {id}");
                    let (_, clip) = clips.iter().next().expect("clip");
                    let duree = m2.animations.iter().find(|a| a.id == id).unwrap().duration as f32 / 1000.0;
                    assert!((clip.duration() - duree).abs() < 1e-3, "{chemin} anim {id} : clip {} s, sequence {duree} s", clip.duration());
                    clips = Assets::default();
                    verifies += 1;
                }
            }
        }
        assert_eq!(verifies, 40, "clips verifies");
    }

    /// TSK-1036 : le modele humain a 10 os de doigts par main, avec une pose fermee.
    #[test]
    fn tsk1036_doigts_du_modele_humain() {
        let cache = crate::m2_loader::M2ModelCache::new();
        let Some(ref mpq) = cache.mpq_set else { return; };
        let Some(b) = mpq.read(r"Character\Human\Male\HumanMale.m2") else { return; };
        let m = M2Model::parse(&b).expect("parse");
        let mut joints = build_joint_hierarchy(&m);
        marquer_les_doigts(&mut joints, &m, &b);
        let n = |c: u8| joints.iter().filter(|j| j.doigt.is_some_and(|(x, _)| x == c)).count();
        assert_eq!((n(0), n(1)), (10, 10));
        let (_, pose) = joints.iter().find_map(|j| j.doigt.map(|d| (j, d.1))).unwrap();
        assert!(pose.rotation.angle_between(Quat::IDENTITY) > 0.05, "pose fermee identique au repos");
    }

    /// TSK-1036 : seule la main qui tient un objet se ferme, et elle se rouvre une fois vide.
    #[test]
    fn tsk1036_la_main_qui_tient_se_ferme() {
        let mut app = App::new();
        app.add_systems(Update, fermer_les_mains_system);
        let joueur = app.world_mut().spawn_empty().id();
        let pose = Transform::from_rotation(Quat::from_rotation_x(1.0));
        let repos = Transform::IDENTITY;
        let poignet = app.world_mut().spawn(AnimatedBy(joueur)).id();
        let attache = app.world_mut().spawn(AttacheDeMain(0)).id();
        app.world_mut().entity_mut(poignet).add_child(attache);
        let droit = app.world_mut().spawn((DoigtM2 { cote: 0, pose, repos, ferme: false }, AnimatedBy(joueur), repos)).id();
        let gauche = app.world_mut().spawn((DoigtM2 { cote: 1, pose, repos, ferme: false }, AnimatedBy(joueur), repos)).id();
        let arme = app.world_mut().spawn_empty().id();
        app.world_mut().entity_mut(attache).add_child(arme);
        app.update();
        let rot = |app: &App, e| app.world().get::<Transform>(e).unwrap().rotation;
        assert_eq!(rot(&app, droit), pose.rotation);
        assert_eq!(rot(&app, gauche), repos.rotation);
        app.world_mut().entity_mut(arme).despawn();
        app.update();
        assert_eq!(rot(&app, droit), repos.rotation);
    }
    /// TSK-1444 : chez l'orc, le haut du corps est la colonne (os cle 4) et ses descendants : bras, epaules
    /// et tete en sont, Root, les hanches et les jambes non. Le graphe recoit une copie masquee par clip.
    #[test]
    fn tsk1444_haut_du_corps_et_melange_de_l_orc() {
        let cache = crate::m2_loader::M2ModelCache::new();
        let Some(ref mpq) = cache.mpq_set else { return; };
        let Some(b) = mpq.read(r"Character\Orc\Male\OrcMale.m2") else { return; };
        let m = M2Model::parse(&b).expect("parse");
        let haut = os_du_haut_du_corps(&m);
        let cle = |k: i32| m.bones.iter().position(|o| o.key_bone_id == k).unwrap();
        for k in [0, 1, 2, 3, 4, 6] {
            assert!(haut[cle(k)], "os cle {k} hors du haut du corps");
        }
        assert!(!haut[cle(26)], "Root dans le haut du corps");
        let jambes = (0..m.bones.len()).filter(|&i| m.bones[i].parent_bone == 2).count();
        assert!(jambes >= 2 && !haut[2], "hanches (os 2) ou jambes absentes");
        let joints = build_joint_hierarchy(&m);
        let (mut clips, mut graphes) = (Assets::<AnimationClip>::default(), Assets::<AnimationGraph>::default());
        let (h, nodes) = build_avatar_animation_graph(&m, &b, &joints, &mut clips, &mut graphes);
        let mut g = graphes.get_mut(&h).unwrap();
        let avant = g.nodes().count();
        // C04 : le graphe commun (PNJ, joueurs distants) reste sans masque ; seul l'avatar l'ajoute.
        assert!(g.mask_groups.is_empty() && g.nodes().all(|i| g.get(i).unwrap().mask == 0));
        let melange = ajouter_le_melange(&m, &joints, &mut g, &nodes).expect("melange");
        let uniques = nodes.iter().collect::<std::collections::HashSet<_>>().len();
        assert_eq!(g.nodes().count(), avant + 2 * uniques);
        let course = melange.bas[AvatarAnimState::Run as usize];
        let attaque = melange.haut[AvatarAnimState::Attack as usize];
        assert_eq!((g.get(course).unwrap().mask, g.get(attaque).unwrap().mask), (1 << GROUPE_HAUT, 1 << GROUPE_BAS));
        assert_eq!(g.mask_groups.len(), joints.len());
    }
}
