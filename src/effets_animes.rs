//! TSK-1094 -- modeles d'effet de sort animes. Le catalogue VFX ne garde des modeles `.m2` que leur
//! geometrie en pose de repos : un effet dont les os portent le mouvement restait fige. Benediction
//! de puissance (`BlessingofMight_Base.m2`) : le symbole monte de 1,94 m au-dessus de la tete et les
//! colonnes de lumiere s'etirent (x48) en 1,9 s ; fige, le symbole restait plaque sur le torse.
//!
//! Ici, a la naissance d'une instance de VFX, chaque modele dont la sequence `Stand` anime des os
//! est charge avec son squelette (comme les decors animes, TSK-989) et joue a la place de sa
//! geometrie figee. Impact, incantation : une fois, puis le modele s'efface ; aura persistante : en
//! boucle. Les particules et rubans du catalogue ne changent pas.
//! `QUEST3D_EFFETS_ANIMES=0` revient a la geometrie figee.

use std::collections::HashMap;

use bevy::animation::graph::{AnimationGraph, AnimationGraphHandle, AnimationNodeIndex};
use bevy::animation::AnimationPlayer;
use bevy::prelude::*;

use crate::m2_anim_loader::{M2JointNode, ANIM_STAND};
use quest3d_vfx::{SpellVfxCatalog, SpellVisualIdentity, VfxPartieDeModele, VfxPhase};

type Graphe = (Handle<AnimationGraph>, AnimationNodeIndex, Vec<M2JointNode>, f32);

/// Graphe de `Stand` et duree par modele (`None` : rien a animer).
#[derive(Resource)]
pub struct EffetsAnimes {
    pub actif: bool,
    graphes: HashMap<String, Option<Graphe>>,
}

impl Default for EffetsAnimes {
    fn default() -> Self {
        Self { actif: quest3d_plateforme::env::var("QUEST3D_EFFETS_ANIMES").map(|v| v != "0").unwrap_or(true), graphes: HashMap::new() }
    }
}

/// Un modele d'effet anime : son graphe, s'il boucle, et le temps qui lui reste (une seule lecture).
#[derive(Component)]
pub struct EffetAnime {
    pub graph: Handle<AnimationGraph>,
    pub noeud: AnimationNodeIndex,
    pub en_boucle: bool,
    pub reste: f32,
}

/// TSK-1188 : opacite animee d'un morceau d'effet (fondu du client), sur sa propre copie du materiau.
#[derive(Component)]
pub struct OpaciteAnimee {
    pub piste: crate::m2_loader::OpaciteDuLot,
    pub alpha_de_base: f32,
    pub age_ms: f32,
    pub en_boucle: bool,
}

/// Le materiau d'un morceau d'effet : une copie propre a l'instance si son opacite est animee.
fn materiau_de_l_instance(
    cache: &mut crate::m2_loader::M2ModelCache,
    materials: &mut Assets<StandardMaterial>,
    materiau: &Handle<StandardMaterial>,
    en_boucle: bool,
) -> (Handle<StandardMaterial>, Option<OpaciteAnimee>) {
    let Some(piste) = cache.opacites_animees.get(&materiau.id()).cloned() else { return (materiau.clone(), None) };
    let Some(copie) = materials.get(materiau).cloned() else { return (materiau.clone(), None) };
    let alpha_de_base = copie.base_color.alpha();
    let mut copie = copie;
    copie.base_color.set_alpha(alpha_de_base * piste.a(0.0));
    let copie = materials.add(copie);
    // TSK-1191 : la copie garde le defilement de ses UV (les rubans de Mort et decomposition restaient figes).
    if let Some(uv) = cache.animations_uv.get(&materiau.id()).cloned() {
        cache.animations_uv.insert(copie.id(), uv);
    }
    (copie, Some(OpaciteAnimee { piste, alpha_de_base, age_ms: 0.0, en_boucle }))
}

/// TSK-1188 : joue les fondus des morceaux d'effet (alpha de couleur et poids de transparence du M2).
pub fn animer_les_opacites_system(
    time: Res<Time>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut q: Query<(&MeshMaterial3d<StandardMaterial>, &mut OpaciteAnimee)>,
) {
    for (m, mut o) in &mut q {
        o.age_ms += time.delta_secs() * 1000.0;
        let duree = o.piste.duree_ms() as f32;
        let t = if o.en_boucle && duree > 0.0 { o.age_ms.rem_euclid(duree) } else { o.age_ms };
        let a = o.alpha_de_base * o.piste.a(t);
        let teinte = o.piste.teinte(t);
        if let Some(mut mat) = materials.get_mut(&m.0) {
            match teinte {
                // TSK-1191 : la teinte animee (Mort et decomposition : orange puis violet sombre).
                Some([r, g, b]) => mat.base_color = Color::linear_rgba(r, g, b, a),
                None => mat.base_color.set_alpha(a),
            }
        }
    }
}

/// Une aura persistante boucle ; les autres phases jouent la sequence une fois.
pub fn joue_en_boucle(phase: VfxPhase) -> bool {
    matches!(phase, VfxPhase::Sustained)
}

/// Remplace la geometrie figee des nouvelles instances de VFX par les modeles animes.
#[allow(clippy::too_many_arguments)]
pub fn animer_les_effets_de_sort_system(
    mut commands: Commands,
    mut etat: ResMut<EffetsAnimes>,
    nouveaux: Query<(Entity, Ref<SpellVisualIdentity>)>,
    enfants_de: Query<&Children>,
    parties: Query<&VfxPartieDeModele>,
    catalogue: Res<SpellVfxCatalog>,
    m2_cache: Option<ResMut<crate::m2_loader::M2ModelCache>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut clips: ResMut<Assets<AnimationClip>>,
    mut graphes: ResMut<Assets<AnimationGraph>>,
    mut inverse_bindposes: ResMut<Assets<bevy::render::mesh::skinning::SkinnedMeshInverseBindposes>>,
) {
    if !etat.actif {
        return;
    }
    let ajoutes = crate::ajouts_rapides::ajoutes(&nouveaux);
    if ajoutes.is_empty() {
        return;
    }
    let Some(mut cache) = m2_cache else { return };
    for racine in ajoutes {
        let Ok((_, identite)) = nouveaux.get(racine) else { continue };
        let enfants = enfants_de.get(racine).ok();
        let chemins: Vec<String> = catalogue.model_paths_for_spell(&identite.spell_id.to_string(), identite.phase).into_iter().map(str::to_string).collect();
        // TSK-480 : un modele joue aux deux mains revient deux fois ; ses parties figees ne s'effacent qu'une
        // fois (la seconde destruction visait des entites deja detruites : 16 erreurs par Colere du druide).
        let mut figees_effacees = std::collections::HashSet::new();
        for chemin in chemins {
            if !etat.graphes.contains_key(&chemin) {
                let entree = cache.modele_m2_brut(&chemin).and_then(|(m2, octets)| {
                    if !crate::m2_anim_loader::a_une_sequence_stand(&m2, &octets) {
                        return None;
                    }
                    let joints = crate::m2_anim_loader::build_joint_hierarchy(&m2);
                    let duree = m2.animations.iter().find(|a| a.id == ANIM_STAND)?.duration as f32 / 1000.0;
                    let (graph, noeuds, _) = crate::m2_anim_loader::build_animation_graph(&m2, &octets, &joints, &mut clips, &mut graphes, &[ANIM_STAND]);
                    Some((graph, *noeuds.get(&ANIM_STAND)?, joints, duree))
                });
                if entree.is_some() {
                    debug!("[effets] {chemin} : sequence Stand animee");
                }
                etat.graphes.insert(chemin.clone(), entree);
            }
            let Some(Some((graph, noeud, joints, duree))) = etat.graphes.get(&chemin).cloned() else {
                // TSK-1188 : modele sans os animes mais avec des os panneaux (halos, eclats, anneaux
                // face camera) : ses morceaux du chargeur complet, halos orientes chaque image,
                // remplacent la geometrie figee ou ces quads restaient des carres a plat.
                if let Some(charge) = cache.load_m2_model(&chemin, None, &mut meshes, &mut materials, &mut images) {
                    if charge.panneaux.iter().any(Option::is_some) {
                        let modele = commands
                            .spawn((Transform::from_rotation(crate::coords::zup_rotation()), Visibility::default(), ChildOf(racine)))
                            .id();
                        for (i, (maillage, materiau)) in charge.parts.iter().enumerate() {
                            let decoupe = charge.panneaux.get(i).cloned().flatten();
                            let reste = decoupe.as_ref().map_or_else(|| maillage.clone(), |(r, _)| r.clone());
                            for (halo, pivot, normale, drapeaux) in decoupe.iter().flat_map(|(_, h)| h.iter()) {
                                let halo = cache.static_variant_of(halo, &mut meshes);
                                commands.spawn((
                                    Mesh3d(halo),
                                    MeshMaterial3d(materiau.clone()),
                                    Transform::from_translation(Vec3::from(*pivot)),
                                    crate::panneaux_m2::PanneauM2::depuis_la_normale(*normale, *drapeaux),
                                    bevy::light::NotShadowCaster,
                                    ChildOf(modele),
                                ));
                            }
                            let reste = cache.static_variant_of(&reste, &mut meshes);
                            if meshes.get(&reste).is_some_and(|m| m.count_vertices() > 0) {
                                commands.spawn((Mesh3d(reste), MeshMaterial3d(materiau.clone()), Transform::default(), bevy::light::NotShadowCaster, ChildOf(modele)));
                            }
                        }
                        if figees_effacees.insert(chemin.clone()) {
                            for enfant in enfants.into_iter().flatten() {
                                if parties.get(*enfant).is_ok_and(|p| p.0 == chemin) {
                                    commands.entity(*enfant).despawn();
                                }
                            }
                        }
                    }
                }
                continue;
            };
            let Some(charge) = cache.load_m2_model(&chemin, None, &mut meshes, &mut materials, &mut images) else { continue };
            // TSK-1188 : les halos des os panneaux sont separes du maillage, rattaches a leur os anime et
            // tournes vers la camera ; dans le maillage skinne, ils restaient des carres a plat.
            #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
            let mut halos: Vec<(Handle<Mesh>, Handle<StandardMaterial>, [f32; 3], [f32; 3], u32)> = Vec::new();
            let morceaux: Vec<(Handle<Mesh>, Handle<StandardMaterial>)> = if charge.parts.is_empty() {
                vec![(charge.mesh.clone(), charge.material.clone())]
            } else {
                charge.parts.iter().enumerate().map(|(i, (m, mat))| match charge.panneaux.get(i).cloned().flatten() {
                    Some((reste, h)) => {
                        halos.extend(h.into_iter().map(|(hm, pivot, normale, drapeaux)| (hm, mat.clone(), pivot, normale, drapeaux)));
                        (reste, mat.clone())
                    }
                    None => (m.clone(), mat.clone()),
                }).collect()
            };
            let morceaux: Vec<_> = morceaux.into_iter().filter(|(m, _)| meshes.get(m).is_some_and(|m| m.count_vertices() > 0)).collect();
            let avec_os = |m: &Handle<Mesh>| meshes.get(m).is_some_and(|m| m.attribute(Mesh::ATTRIBUTE_JOINT_INDEX).is_some());
            if !morceaux.iter().any(|(m, _)| avec_os(m)) {
                continue;
            }
            // Le modele porte la conversion Z -> Y ; le squelette n'en ajoute pas (comme les decors).
            let modele = commands
                .spawn((Transform::from_rotation(crate::coords::zup_rotation()), Visibility::default(), ChildOf(racine)))
                .id();
            let mut porteurs = Vec::new();
            let en_boucle = joue_en_boucle(identite.phase);
            for (maillage, materiau) in &morceaux {
                let (materiau, fondu) = materiau_de_l_instance(&mut cache, &mut materials, materiau, en_boucle);
                let e = commands.spawn((Transform::default(), Visibility::default(), Mesh3d(maillage.clone()), MeshMaterial3d(materiau), bevy::light::NotShadowCaster, ChildOf(modele))).id();
                if let Some(f) = fondu {
                    commands.entity(e).insert(f);
                }
                if avec_os(maillage) {
                    porteurs.push(e);
                }
            }
            let (lecteur, os) = crate::m2_anim_loader::build_m2_skeleton_avec_os(&mut commands, modele, &porteurs, &joints, &mut inverse_bindposes);
            if !halos.is_empty() {
                let pivots: Vec<[f32; 3]> = cache.modele_m2_brut(&chemin).map(|(m2, _)| m2.bones.iter().map(|b| b.pivot).collect()).unwrap_or_default();
                for (halo, materiau, pivot, normale, drapeaux) in halos {
                    let halo = cache.static_variant_of(&halo, &mut meshes);
                    let parent = pivots.iter().position(|p| *p == pivot).and_then(|b| os.get(b).copied());
                    let (parent, t) = match parent {
                        Some(o) => (o, Transform::IDENTITY),
                        None => (lecteur, Transform::from_translation(Vec3::from(pivot))),
                    };
                    let (materiau, fondu) = materiau_de_l_instance(&mut cache, &mut materials, &materiau, en_boucle);
                    let h = commands.spawn((Mesh3d(halo), MeshMaterial3d(materiau), t, Visibility::default(), crate::panneaux_m2::PanneauM2::depuis_la_normale(normale, drapeaux), bevy::light::NotShadowCaster, ChildOf(parent))).id();
                    if let Some(f) = fondu {
                        commands.entity(h).insert(f);
                    }
                }
            }
            commands.entity(lecteur).insert(Transform::IDENTITY);
            commands.entity(modele).insert(EffetAnime { graph, noeud, en_boucle, reste: duree });
            // La geometrie figee de ce modele s'efface (une fois par chemin, cf. TSK-480).
            if figees_effacees.insert(chemin.clone()) {
                for enfant in enfants.into_iter().flatten() {
                    if parties.get(*enfant).is_ok_and(|p| p.0 == chemin) {
                        commands.entity(*enfant).despawn();
                    }
                }
            }
        }
    }
}

/// Branche le graphe sur le lecteur du squelette d'un effet anime.
pub fn attacher_les_lecteurs_des_effets_system(
    mut commands: Commands,
    mut lecteurs: Query<(Entity, &mut AnimationPlayer), Added<AnimationPlayer>>,
    parents: Query<&ChildOf>,
    effets: Query<&EffetAnime>,
) {
    for (entite, mut lecteur) in &mut lecteurs {
        let Some(effet) = parents.iter_ancestors(entite).find_map(|a| effets.get(a).ok()) else { continue };
        commands.entity(entite).try_insert(AnimationGraphHandle(effet.graph.clone()));
        let lecture = lecteur.play(effet.noeud);
        if effet.en_boucle {
            lecture.repeat();
        }
    }
}

/// Un effet joue une fois s'efface a la fin de sa sequence (sa transparence n'est pas animee :
/// garde, la derniere pose resterait affichee jusqu'a la fin de l'instance).
pub fn effacer_les_effets_finis_system(mut commands: Commands, time: Res<Time>, mut effets: Query<(Entity, &mut EffetAnime)>) {
    for (entite, mut effet) in &mut effets {
        if effet.en_boucle {
            continue;
        }
        effet.reste -= time.delta_secs();
        if effet.reste <= 0.0 {
            commands.entity(entite).despawn();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tsk1094_seule_l_aura_boucle() {
        assert!(joue_en_boucle(VfxPhase::Sustained));
        for p in [VfxPhase::Impact, VfxPhase::Cast, VfxPhase::Precast, VfxPhase::Missile] {
            assert!(!joue_en_boucle(p));
        }
    }

    /// Benediction de puissance : la sequence `Stand` du vrai modele anime des os (le symbole
    /// monte, os 7 : +1,94 m), donc l'effet est joue anime et non fige au torse.
    #[test]
    fn tsk1094_la_benediction_de_puissance_s_anime() {
        let cache = crate::m2_loader::M2ModelCache::new();
        let Some(mpq) = cache.mpq_set.clone() else { return };
        let Some(octets) = mpq.read(r"Spells\BlessingofMight_Base.m2") else { return };
        let m2 = quest3d_formats::m2::M2Model::parse(&octets).expect("m2");
        assert!(crate::m2_anim_loader::a_une_sequence_stand(&m2, &octets));
        let d = m2.extract_bone_anim_data(&octets, 7, 0);
        let montee = d.translation.expect("translation de l'os 7").values_f32.iter().map(|v| v[2]).fold(f32::MIN, f32::max);
        assert!(montee > 1.5, "le symbole monte : {montee}");
    }
}
