//! TSK-989 -- decors M2 animes : les decors poses dont la sequence `Stand` anime des os (moulins,
//! drapeaux, bannieres, roues) recoivent leur squelette apres coup et jouent `Stand` en boucle a
//! portee de la camera, figes au-dela.
//!
//! `placements.rs` pose chaque decor avec des maillages sans attributs de squelettage (TSK-293,
//! perf). Ici, une fois par modele, on lit le M2, on construit le graphe de `Stand` ; s'il a des
//! courbes, les enfants du decor reprennent les maillages squelettes du cache et un squelette est
//! construit. Le feuillage (vent par shader) et les emetteurs de particules restent statiques.
//! `QUEST3D_DECORS_ANIMES=0` desactive, `QUEST3D_DECORS_ANIMES_MAX` plafonne les decors actifs ;
//! TSK-989 suite 2 : les CVars `quest3dDecorsAnimes` et `quest3dDecorsAnimesMax` du panneau d'options
//! les reglent en jeu (le plafond s'applique au tour suivant, l'activation aux decors poses ensuite).

use std::collections::HashMap;

use bevy::animation::graph::{AnimationGraph, AnimationGraphHandle, AnimationNodeIndex};
use bevy::animation::AnimationPlayer;
use bevy::prelude::*;

use crate::m2_anim_loader::M2JointNode;
use crate::sons_des_doodads::ModeleDeDoodad;

/// Distance (yards de scene) au-dela de laquelle un decor anime est fige ; reprise a 90 %.
pub const PORTEE_DES_DECORS_ANIMES: f32 = 70.0;
const PLAFOND_PAR_DEFAUT: usize = 48;

/// Graphe de `Stand` par chemin de modele (`None` : rien a animer).
#[derive(Resource)]
#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
pub struct DecorsAnimes {
    pub actif: bool,
    pub plafond: usize,
    pub graphes: HashMap<String, Option<(Handle<AnimationGraph>, AnimationNodeIndex, Vec<M2JointNode>)>>,
}

impl Default for DecorsAnimes {
    fn default() -> Self {
        let actif = quest3d_plateforme::env::var("QUEST3D_DECORS_ANIMES").map(|v| v != "0").unwrap_or(true);
        let plafond = quest3d_plateforme::env::var("QUEST3D_DECORS_ANIMES_MAX").ok().and_then(|v| v.parse().ok()).unwrap_or(PLAFOND_PAR_DEFAUT);
        Self { actif, plafond, graphes: HashMap::new() }
    }
}

/// Un decor anime : son graphe, ses lecteurs, et s'il est fige.
#[derive(Component)]
pub struct DecorAnime {
    pub graph: Handle<AnimationGraph>,
    pub noeud: AnimationNodeIndex,
    pub joueurs: Vec<Entity>,
    pub en_pause: bool,
}

/// Un modele merite une animation : ni feuillage ni emetteur de particules.
pub fn modele_animable(chemin: &str) -> bool {
    !crate::foliage::is_foliage_like(chemin) && !crate::light_fx::is_particle_only_mesh(chemin)
}

/// Donne un squelette et `Stand` aux decors nouvellement poses dont le modele s'anime.
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn animer_les_decors_system(
    mut commands: Commands,
    mut decors: ResMut<DecorsAnimes>,
    nouveaux: Query<(Entity, Ref<ModeleDeDoodad>)>,
    enfants_de: Query<&Children>,
    maillages: Query<&Mesh3d>,
    m2_cache: Option<ResMut<crate::m2_loader::M2ModelCache>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut clips: ResMut<Assets<AnimationClip>>,
    mut graphes: ResMut<Assets<AnimationGraph>>,
    mut inverse_bindposes: ResMut<Assets<bevy::render::mesh::skinning::SkinnedMeshInverseBindposes>>,
) {
    if !decors.actif {
        return;
    }
    let ajoutes = crate::ajouts_rapides::ajoutes(&nouveaux);
    if ajoutes.is_empty() {
        return;
    }
    let Some(mut cache) = m2_cache else { return };
    for racine in ajoutes {
        let (Ok((_, modele)), Ok(enfants)) = (nouveaux.get(racine), enfants_de.get(racine)) else { continue };
        if !modele_animable(&modele.0) {
            continue;
        }
        let chemin = modele.0.clone();
        if !decors.graphes.contains_key(&chemin) {
            let entree = cache.modele_m2_brut(&chemin).and_then(|(m2, octets)| {
                let joints = crate::m2_anim_loader::build_joint_hierarchy(&m2);
                if joints.is_empty() {
                    return None;
                }
                let (graph, noeuds, _) = crate::m2_anim_loader::build_animation_graph(&m2, &octets, &joints, &mut clips, &mut graphes, &[crate::m2_anim_loader::ANIM_STAND]);
                let noeud = *noeuds.get(&crate::m2_anim_loader::ANIM_STAND)?;
                Some((graph, noeud, joints))
            });
            if entree.is_some() {
                debug!("[decors] {chemin} : sequence Stand animee");
            }
            if quest3d_plateforme::env::var("QUEST3D_DIAG_DECORS").is_ok() {
                info!("[decors] {chemin} : {}", if entree.is_some() { "anime" } else { "fige" });
            }
            decors.graphes.insert(chemin.clone(), entree);
        }
        let Some(Some((graph, noeud, joints))) = decors.graphes.get(&chemin).cloned() else { continue };
        let Some(charge) = cache.load_m2_model(&chemin, None, &mut meshes, &mut materials, &mut images) else { continue };
        // Les enfants porteurs d'un maillage, dans l'ordre de `placements` (une partie par enfant).
        let porteurs: Vec<Entity> = enfants.iter().filter(|e| maillages.contains(*e)).collect();
        let squelettes: Vec<Handle<Mesh>> = if charge.parts.is_empty() { vec![charge.mesh.clone()] } else { charge.parts.iter().map(|(m, _)| m.clone()).collect() };
        let squelettes: Vec<Handle<Mesh>> = squelettes
            .into_iter()
            .filter(|m| meshes.get(m).is_some_and(|m| m.count_vertices() > 0))
            .collect();
        if porteurs.len() != squelettes.len() || porteurs.is_empty() {
            continue;
        }
        let mut avec_os = Vec::new();
        for (porteur, maillage) in porteurs.iter().zip(squelettes) {
            if meshes.get(&maillage).is_some_and(|m| m.attribute(Mesh::ATTRIBUTE_JOINT_INDEX).is_some()) {
                commands.entity(*porteur).insert(Mesh3d(maillage));
                avec_os.push(*porteur);
            }
        }
        if avec_os.is_empty() {
            continue;
        }
        let lecteur = crate::m2_anim_loader::build_m2_skeleton_multi(&mut commands, racine, &avec_os, &joints, &mut inverse_bindposes);
        // TSK-1062 : le squelette porte la conversion Z -> Y (faite pour les personnages, dont la
        // racine n'en a pas) ; la racine d'un decor l'a deja dans sa rotation de placement. Gardee,
        // elle couchait les decors animes (tentures de l'entree de l'abbaye de Northshire).
        commands.entity(lecteur).insert(Transform::IDENTITY);
        commands.entity(racine).insert(DecorAnime { graph, noeud, joueurs: Vec::new(), en_pause: true });
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        crate::foliage::compter_palier(&N, "decors animes (Stand)", &chemin);
    }
}

/// Branche le graphe sur les lecteurs des decors animes, figes en attendant la portee.
pub fn attacher_les_lecteurs_des_decors_system(
    mut commands: Commands,
    mut lecteurs: Query<(Entity, &mut AnimationPlayer), Added<AnimationPlayer>>,
    parents: Query<&ChildOf>,
    mut decors: Query<&mut DecorAnime>,
) {
    for (entite, mut lecteur) in &mut lecteurs {
        let mut courant = entite;
        let mut racine = None;
        while let Ok(parent) = parents.get(courant) {
            courant = parent.parent();
            if decors.contains(courant) {
                racine = Some(courant);
                break;
            }
        }
        let Some(racine) = racine else { continue };
        let Ok(mut d) = decors.get_mut(racine) else { continue };
        commands.entity(entite).try_insert(AnimationGraphHandle(d.graph.clone()));
        lecteur.play(d.noeud).repeat();
        lecteur.pause_all();
        d.en_pause = true;
        d.joueurs.push(entite);
    }
}

/// A portee de la camera (hysteresis), au plus `plafond` decors jouent ; les autres sont figes.
pub fn cadencer_les_decors_system(
    decors_animes: Res<DecorsAnimes>,
    camera: Query<&GlobalTransform, (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    mut decors: Query<(&GlobalTransform, &mut DecorAnime)>,
    mut lecteurs: Query<&mut AnimationPlayer>,
) {
    let Ok(cam) = camera.single() else { return };
    let c = cam.translation();
    // Les decors a portee (hysteresis : un decor fige reprend sous 90 % de la portee), les plus
    // proches d'abord ; l'indice d'iteration sert de cle, la requete etant parcourue deux fois.
    let mut proches = Vec::new();
    for (i, (gt, d)) in decors.iter().enumerate() {
        let distance = gt.translation().distance(c);
        let seuil = if d.en_pause { PORTEE_DES_DECORS_ANIMES * 0.9 } else { PORTEE_DES_DECORS_ANIMES };
        if distance <= seuil {
            proches.push((distance, i));
        }
    }
    proches.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut actifs: std::collections::HashSet<usize> = proches.iter().take(decors_animes.plafond).map(|(_, i)| *i).collect();
    for (indice, (_, mut d)) in decors.iter_mut().enumerate() {
        let doit_jouer = actifs.remove(&indice);
        if doit_jouer == d.en_pause {
            d.en_pause = !doit_jouer;
            for &l in &d.joueurs {
                if let Ok(mut lecteur) = lecteurs.get_mut(l) {
                    if doit_jouer {
                        lecteur.resume_all();
                    } else {
                        lecteur.pause_all();
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_modeles_animables_excluent_feuillage_et_particules() {
        assert!(modele_animable("World\\Azeroth\\Elwynn\\PassiveDoodads\\Windmill\\Windmill.m2"));
        assert!(!modele_animable("World\\Azeroth\\Elwynn\\PassiveDoodads\\Trees\\ElwynnTree01.m2"));
    }
}
