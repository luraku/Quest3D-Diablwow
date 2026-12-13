//! TSK-780 -- armes et boucliers des joueurs distants.
//!
//! Le joueur local garde ses armes par `avatar_equipment` (ressources du joueur,
//! rengainage). Un joueur distant n'a que `NameplateStats::objets_visibles`, que
//! les `UpdateFields` tiennent a jour : ce systeme attache l'arme de la main
//! droite (slot 15), de la main gauche (16) et le bouclier aux points
//! d'attache de son squelette (`attach_hand_right`, `attach_hand_left`,
//! `attach_shield`), et les remplace quand l'objet change, sans recreer le
//! joueur.
//!
//! TSK-1040 : une creature tient ses armes par `UNIT_VIRTUAL_ITEM_SLOT_ID` (entrees d'objet). Elles
//! sont resolues par `Item.dbc` du client, sans requete, puis attachees aux memes points.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use bevy::prelude::*;
use std::collections::HashMap;

use crate::m2_loader::ObjetDbc;

use crate::avatar_equipment::{mainhand_display_id, offhand_display_id, AttachedWeaponProp};
use crate::net_entities::{EquipementDistant, NameCache, NameKey, NameplateStats, RemoteEntity};

/// Ce qui est attache a un joueur distant, pour ne remplacer que ce qui change.
#[derive(Component, Default)]
pub struct ArmesDistantes {
    main: u32,
    secondaire: u32,
    entites: [Option<Entity>; 2],
}

/// TSK-780 : casque (slot 0) et epaulieres (slot 2), memes principes.
#[derive(Component, Default)]
pub struct CasqueEpaulesDistants {
    casque: u32,
    epaules: u32,
    entites: Vec<Entity>,
}

/// Suffixe `_HuM` des modeles de casque et d'epaulieres (WoWee `raceGenderSuffix`).
fn suffixe_race(race: u8, sexe: u8) -> &'static str {
    let (h, f) = match race {
        1 => ("_HuM", "_HuF"),
        2 => ("_OrM", "_OrF"),
        3 => ("_DwM", "_DwF"),
        4 => ("_NiM", "_NiF"),
        5 => ("_ScM", "_ScF"),
        6 => ("_TaM", "_TaF"),
        7 => ("_GnM", "_GnF"),
        8 => ("_TrM", "_TrF"),
        10 => ("_BeM", "_BeF"),
        11 => ("_DrM", "_DrF"),
        _ => return "",
    };
    if sexe == 0 { h } else { f }
}

fn sans_extension(nom: &str) -> &str {
    nom.rsplit_once('.').map_or(nom, |(base, _)| base)
}

fn noeud_nomme(racine: Entity, nom: &str, enfants: &Query<&Children>, noms: &Query<&Name>) -> Option<Entity> {
    let mut pile = vec![racine];
    while let Some(e) = pile.pop() {
        if noms.get(e).is_ok_and(|n| n.as_str() == nom) {
            return Some(e);
        }
        if let Ok(fils) = enfants.get(e) {
            pile.extend(fils.iter());
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
pub fn armes_des_joueurs_distants_system(
    mut commands: Commands,
    mut m2_cache: Option<ResMut<crate::m2_loader::M2ModelCache>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    name_cache: Res<NameCache>,
    mut equipement: ResMut<EquipementDistant>,
    joueurs: Query<(Entity, &RemoteEntity, &NameplateStats, Option<&ArmesDistantes>)>,
    enfants: Query<&Children>,
    noms: Query<&Name>,
) {
    let Some(cache) = m2_cache.as_deref_mut() else { return };
    for (entite, remote, stats, deja) in &joueurs {
        let creature = match remote.name_key {
            Some(NameKey::Player(_)) => false,
            Some(NameKey::Creature(_)) => true,
            _ => continue,
        };
        let (main, second) = if creature {
            (stats.armes_virtuelles[0], stats.armes_virtuelles[1])
        } else {
            (stats.objets_visibles[15], stats.objets_visibles[16])
        };
        let (main_av, second_av) = deja.map_or((u32::MAX, u32::MAX), |d| (d.main, d.secondaire));
        if main == main_av && second == second_av {
            continue;
        }
        // Un objet dont on ignore encore l'affichage : on le demande et on
        // repasse a la prochaine image, sans rien fixer. Une creature n'attend
        // rien : `Item.dbc` est deja en memoire.
        let inconnu = [main, second].into_iter().filter(|e| *e > 0 && !name_cache.items.contains_key(e)).collect::<Vec<_>>();
        if !creature && !inconnu.is_empty() {
            equipement.a_demander.extend(inconnu);
            continue;
        }
        let (affichage_main, affichage_second) = if creature {
            (arme_main_creature(main, &cache.objets_dbc), arme_gauche_creature(second, &cache.objets_dbc))
        } else {
            (mainhand_display_id(main, &name_cache), offhand_display_id(second, &name_cache))
        };
        let mut etat = ArmesDistantes { main, secondaire: second, entites: [None, None] };
        if let Some(d) = deja {
            for e in d.entites.into_iter().flatten() {
                commands.entity(e).try_despawn();
            }
        }
        if main > 0 {
            if let (Some(display), Some(main_attache)) = (
                affichage_main,
                noeud_nomme(entite, "attach_hand_right", &enfants, &noms),
            ) {
                if let Some(arme) = instancier(&mut commands, cache, display, &mut meshes, &mut materials, &mut images) {
                    commands.entity(main_attache).add_child(arme);
                    etat.entites[0] = Some(arme);
                }
            }
        }
        if second > 0 {
            if let Some((display, bouclier)) = affichage_second {
                let parent = if bouclier {
                    noeud_nomme(entite, "attach_shield", &enfants, &noms)
                } else {
                    noeud_nomme(entite, "attach_hand_left", &enfants, &noms)
                };
                if let Some(parent) = parent {
                    if let Some(arme) = instancier(&mut commands, cache, display, &mut meshes, &mut materials, &mut images) {
                        commands.entity(parent).add_child(arme);
                        etat.entites[1] = Some(arme);
                    }
                }
            }
        }
        commands.entity(entite).try_insert(etat);
    }
}

/// TSK-1040 : affichage de l'arme de main droite d'une creature, par `Item.dbc`.
pub fn arme_main_creature(entree: u32, objets: &HashMap<u32, ObjetDbc>) -> Option<u32> {
    objets.get(&entree).map(|o| o.display_id).filter(|d| *d > 0)
}

/// TSK-1040 : main gauche d'une creature, affichage et bouclier ou non. Comme pour un joueur, seuls
/// un bouclier (armure, sous-classe 6, ou emplacement 14) et une arme (classe 2) s'y tiennent.
pub fn arme_gauche_creature(entree: u32, objets: &HashMap<u32, ObjetDbc>) -> Option<(u32, bool)> {
    let o = objets.get(&entree)?;
    if o.display_id == 0 {
        return None;
    }
    let bouclier = (o.classe == 4 && o.sous_classe == 6) || o.emplacement == 14;
    (bouclier || o.classe == 2).then_some((o.display_id, bouclier))
}

fn instancier(
    commands: &mut Commands,
    cache: &mut crate::m2_loader::M2ModelCache,
    display_id: u32,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Option<Entity> {
    crate::avatar_equipment::instancier_arme_publique(commands, cache, display_id, meshes, materials, images)
}

fn _marqueur(_: AttachedWeaponProp) {}

/// Charge un modele de `Item\\ObjectComponents\\<dossier>` avec le suffixe de race
/// d'abord, sans lui ensuite, et sa texture (suffixee si elle existe).
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
fn instancier_composant(
    commands: &mut Commands,
    cache: &mut crate::m2_loader::M2ModelCache,
    dossier: &str,
    modele: &str,
    texture: &str,
    suffixe: &str,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Option<Entity> {
    if modele.is_empty() {
        return None;
    }
    let base = sans_extension(modele);
    let mpq = cache.mpq_set.clone()?;
    let candidats = [format!("{base}{suffixe}"), base.to_string()];
    let chemin = quest3d_mpq::chemins_d_objet(modele, |_| {
        candidats.iter().filter(|c| !suffixe.is_empty() || !c.is_empty()).map(|c| format!(r"Item\ObjectComponents\{dossier}\{c}.m2")).collect()
    })
    .into_iter()
    .find(|c| mpq.has_file(c))?;
    let tex = (!texture.is_empty()).then(|| {
        let racial = format!("{texture}{suffixe}");
        if !texture.starts_with("fdid:") && !suffixe.is_empty() && mpq.has_file(&format!(r"Item\ObjectComponents\{dossier}\{racial}.blp")) {
            racial
        } else {
            texture.to_string()
        }
    });
    let charge = cache.load_m2_model(&chemin, tex.as_deref(), meshes, materials, images)?;
    let racine = commands.spawn((AttachedWeaponProp, Transform::IDENTITY, Visibility::Inherited)).id();
    let parties: Vec<(Handle<Mesh>, Handle<StandardMaterial>)> =
        if charge.parts.is_empty() { vec![(charge.mesh.clone(), charge.material.clone())] } else { charge.parts.clone() };
    for (mesh, materiau) in parties {
        let mesh = cache.static_variant_of(&mesh, meshes);
        if meshes.get(&mesh).is_some_and(|m| m.count_vertices() > 0) {
            let partie = commands.spawn((Mesh3d(mesh), MeshMaterial3d(materiau), Transform::IDENTITY, Visibility::Inherited)).id();
            commands.entity(racine).add_child(partie);
        }
    }
    Some(racine)
}

#[allow(clippy::too_many_arguments)]
pub fn casque_et_epaulieres_distants_system(
    mut commands: Commands,
    mut m2_cache: Option<ResMut<crate::m2_loader::M2ModelCache>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    name_cache: Res<NameCache>,
    mut equipement: ResMut<EquipementDistant>,
    joueurs: Query<(Entity, &RemoteEntity, &NameplateStats, Option<&CasqueEpaulesDistants>)>,
    enfants: Query<&Children>,
    noms: Query<&Name>,
) {
    let Some(cache) = m2_cache.as_deref_mut() else { return };
    for (entite, remote, stats, deja) in &joueurs {
        if !matches!(remote.name_key, Some(NameKey::Player(_))) {
            continue;
        }
        let (casque, epaules) = (stats.objets_visibles[0], stats.objets_visibles[2]);
        let (c_av, e_av) = deja.map_or((u32::MAX, u32::MAX), |d| (d.casque, d.epaules));
        if casque == c_av && epaules == e_av {
            continue;
        }
        let inconnus = [casque, epaules].into_iter().filter(|e| *e > 0 && !name_cache.items.contains_key(e)).collect::<Vec<_>>();
        if !inconnus.is_empty() {
            equipement.a_demander.extend(inconnus);
            continue;
        }
        if let Some(d) = deja {
            for e in &d.entites {
                commands.entity(*e).try_despawn();
            }
        }
        let mut etat = CasqueEpaulesDistants { casque, epaules, entites: Vec::new() };
        let suffixe = suffixe_race(stats.race, stats.sexe);
        let display = |entree: u32| name_cache.items.get(&entree).map(|i| i.display_id).filter(|d| *d > 0);
        let Some(index) = cache.item_display_index.as_ref().map(|i| i.0.clone()) else { continue };
        // Casque : modele gauche, point d'attache 11.
        if let Some(modeles) = (casque > 0).then(|| display(casque)).flatten().and_then(|d| index.get_modeles_objet(d)) {
            if let Some(point) = noeud_nomme(entite, "attach_11", &enfants, &noms) {
                if let Some(e) = instancier_composant(&mut commands, cache, "Head", &modeles[0], &modeles[2], suffixe, &mut meshes, &mut materials, &mut images) {
                    commands.entity(point).add_child(e);
                    etat.entites.push(e);
                }
            }
        }
        // Epaulieres : modele gauche sur le point 5, modele droit sur le point 6.
        if let Some(modeles) = (epaules > 0).then(|| display(epaules)).flatten().and_then(|d| index.get_modeles_objet(d)) {
            for (point_nom, i_modele, i_tex) in [("attach_5", 0usize, 2usize), ("attach_6", 1, 3)] {
                if let Some(point) = noeud_nomme(entite, point_nom, &enfants, &noms) {
                    if let Some(e) = instancier_composant(&mut commands, cache, "Shoulder", &modeles[i_modele], &modeles[i_tex], suffixe, &mut meshes, &mut materials, &mut images) {
                        commands.entity(point).add_child(e);
                        etat.entites.push(e);
                    }
                }
            }
        }
        commands.entity(entite).try_insert(etat);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn objets() -> HashMap<u32, ObjetDbc> {
        HashMap::from([
            (2179, ObjetDbc { display_id: 5202, classe: 2, sous_classe: 7, emplacement: 13 }),  // epee
            (2051, ObjetDbc { display_id: 18662, classe: 4, sous_classe: 6, emplacement: 14 }), // bouclier
            (6256, ObjetDbc { display_id: 20618, classe: 4, sous_classe: 0, emplacement: 23 }), // tenu en main gauche
            (9999, ObjetDbc { display_id: 0, classe: 2, sous_classe: 0, emplacement: 13 }),
        ])
    }

    #[test]
    fn tsk1040_la_main_droite_d_une_creature_vient_d_item_dbc() {
        assert_eq!(arme_main_creature(2179, &objets()), Some(5202));
        assert_eq!(arme_main_creature(0, &objets()), None, "main vide");
        assert_eq!(arme_main_creature(9999, &objets()), None, "sans affichage, rien n'est invente");
        assert_eq!(arme_main_creature(424242, &objets()), None, "entree absente de la table");
    }

    #[test]
    fn tsk1040_la_main_gauche_distingue_bouclier_et_arme() {
        assert_eq!(arme_gauche_creature(2051, &objets()), Some((18662, true)));
        assert_eq!(arme_gauche_creature(2179, &objets()), Some((5202, false)));
        assert_eq!(arme_gauche_creature(6256, &objets()), None, "meme regle que pour un joueur");
        assert_eq!(arme_gauche_creature(0, &objets()), None);
    }

    /// Mesure sur le client reel : la table se lit a ses colonnes 3.3.5a. L'objet 25 (Worn
    /// Shortsword) est une arme de main droite : classe 2, emplacement 21, affichage 1542.
    #[test]
    fn tsk1040_item_dbc_du_client_se_lit_a_ses_colonnes() {
        let Ok(dir) = quest3d_plateforme::env::var("QUEST3D_MPQ_CLIENT") else { return };
        let principal = std::path::Path::new(&dir);
        let enus = principal.join("enUS");
        let extra: Vec<&std::path::Path> = if enus.est_dossier() { vec![enus.as_path()] } else { vec![] };
        let Ok(mpq) = quest3d_mpq::MpqSet::open(principal, &extra) else { return };
        let data = mpq.read(r"DBFilesClient\Item.dbc").expect("Item.dbc dans les archives");
        let table = quest3d_formats::dbc::DbcTable::parse(&data).expect("Item.dbc lisible");
        println!("Item.dbc : {} lignes, {} champs", table.record_count, table.field_count);
        let objets = crate::m2_loader::lire_objets_dbc(&table);
        for e in [25u32, 2361, 1195] {
            println!("{e} -> {:?}", objets.get(&e));
        }
        assert!(objets.len() > 30_000, "table complete : {}", objets.len());
        let epee = objets.get(&25).expect("objet 25 (Worn Shortsword)");
        assert_eq!((epee.classe, epee.emplacement, epee.display_id), (2, 21, 1542));
    }
}
