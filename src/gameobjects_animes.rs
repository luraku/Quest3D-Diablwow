//! TSK-989 -- objets de jeu animes : etats (portes, coffres, leviers), animations demandees par le
//! serveur et batiments destructibles.
//!
//! Un gameobject M2 dont le modele a des sequences d'ouverture (`Open` 146, `Close` 147, `Opened`
//! 148, `Closed` 149, `Destroy` 150, `Destroyed` 151, `Rebuild` 152, `AnimationData.dbc`) est
//! charge avec son squelette ; `EtatDeGameobject` (octet d'etat et drapeaux de `SMSG_UPDATE_OBJECT`)
//! choisit la transition puis la pose tenue. Les batiments (type 33) changent de modele selon
//! `GO_FLAG_DAMAGED` / `GO_FLAG_DESTROYED` d'apres `DestructibleModelData.dbc`.

use std::collections::{HashMap, VecDeque};

use bevy::animation::graph::{AnimationGraph, AnimationGraphHandle, AnimationNodeIndex};
use bevy::animation::AnimationPlayer;
use bevy::prelude::*;
use quest3d_formats::dbc::DbcTable;
use quest3d_net::world::gameobjects::EvenementGameobject;
use quest3d_net::world::update_object::{ObjectType, ObjectUpdate, Position, UpdateFields};

pub const ANIM_STAND: u16 = 0;
pub const ANIM_OPEN: u16 = 146;
pub const ANIM_CLOSE: u16 = 147;
pub const ANIM_OPENED: u16 = 148;
pub const ANIM_CLOSED: u16 = 149;
pub const ANIM_DESTROY: u16 = 150;
pub const ANIM_DESTROYED: u16 = 151;
pub const ANIM_REBUILD: u16 = 152;
/// Sequences chargees pour un gameobject anime, `Stand` comprise (pose de repli).
/// TSK-989 suite 2 : les sequences d'un gameobject par leur nom `AnimationData.dbc`, avec les
/// identifiants de repli d'un client 3.3.5 (`Custom0..3` suivent `Rebuild`).
const NOMS_DES_SEQUENCES: [(&str, u16); 12] = [
    ("Stand", ANIM_STAND),
    ("Open", ANIM_OPEN),
    ("Close", ANIM_CLOSE),
    ("Opened", ANIM_OPENED),
    ("Closed", ANIM_CLOSED),
    ("Destroy", ANIM_DESTROY),
    ("Destroyed", ANIM_DESTROYED),
    ("Rebuild", ANIM_REBUILD),
    ("Custom0", 153),
    ("Custom1", 154),
    ("Custom2", 155),
    ("Custom3", 156),
];

/// `AnimationData.dbc` lue au demarrage : nom -> identifiant. Vide tant qu'elle n'est pas chargee.
static TABLE_DES_ANIMATIONS: std::sync::OnceLock<HashMap<String, u16>> = std::sync::OnceLock::new();

/// Lit `AnimationData.dbc` (0 identifiant, 1 nom) et signale tout ecart avec les identifiants de repli.
pub fn charger_la_table(mpq: &quest3d_mpq::MpqSet) {
    let Some(table) = mpq.read(r"DBFilesClient\AnimationData.dbc").and_then(|o| DbcTable::parse(&o).ok()) else {
        warn!("[gameobjects] AnimationData.dbc absent ou illisible : identifiants de sequence de repli");
        return;
    };
    let par_nom = table_des_animations(&table);
    for (nom, repli) in NOMS_DES_SEQUENCES {
        match par_nom.get(nom) {
            Some(id) if *id != repli => warn!("[gameobjects] AnimationData.dbc : {nom} = {id} (repli {repli})"),
            None => warn!("[gameobjects] AnimationData.dbc : {nom} absent"),
            _ => {}
        }
    }
    info!("[gameobjects] AnimationData.dbc : {} sequences nommees", par_nom.len());
    let _ = TABLE_DES_ANIMATIONS.set(par_nom);
}

pub fn table_des_animations(table: &DbcTable) -> HashMap<String, u16> {
    (0..table.record_count)
        .filter_map(|i| table.get_row_by_index(i))
        .filter(|_| table.field_count >= 2)
        .map(|r| (r.get_string(1).to_string(), r.get_u32(0) as u16))
        .collect()
}

/// L'identifiant d'une sequence par son nom : la table du client, sinon le repli.
pub fn sequence(nom: &str) -> u16 {
    TABLE_DES_ANIMATIONS
        .get()
        .and_then(|t| t.get(nom).copied())
        .or_else(|| NOMS_DES_SEQUENCES.iter().find(|(n, _)| *n == nom).map(|(_, id)| *id))
        .unwrap_or(ANIM_STAND)
}

/// Les sequences mises au graphe d'un gameobject anime : les huit d'etat et les quatre personnalisees.
pub fn sequences_du_graphe() -> Vec<u16> {
    NOMS_DES_SEQUENCES.iter().map(|(n, _)| sequence(n)).collect()
}

#[allow(dead_code)]
pub const ETAT_ACTIF: u8 = 0;
pub const ETAT_PRET: u8 = 1;
#[allow(dead_code)]
pub const ETAT_ACTIF_ALTERNATIF: u8 = 2;
pub const DRAPEAU_ENDOMMAGE: u32 = 0x200;
pub const DRAPEAU_DETRUIT: u32 = 0x400;
pub const TYPE_BATIMENT_DESTRUCTIBLE: u8 = 33;
/// `Data18` d'un gabarit de type 33 : l'identifiant `DestructibleModelData.dbc`.
const DONNEE_DU_MODELE_DESTRUCTIBLE: usize = 18;

/// Etat d'un gameobject vu, tenu a jour par les blocs VALUES.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct EtatDeGameobject {
    pub etat: u8,
    pub drapeaux: u32,
    pub genre: u8,
    /// Vrai tant que la pose n'a pas ete appliquee une premiere fois (sans transition).
    pub initial: bool,
}

/// Graphe d'animation d'un gameobject M2 et ses lecteurs.
#[derive(Component)]
pub struct SequencesDeGameobject {
    pub graph: Handle<AnimationGraph>,
    pub noeuds: HashMap<u16, AnimationNodeIndex>,
    /// Duree de chaque sequence, en secondes.
    pub durees: HashMap<u16, f32>,
    pub joueurs: Vec<Entity>,
    /// Pose tenue en boucle.
    pub tenue: Option<u16>,
    /// Transition en cours et temps restant avant la pose tenue.
    pub transition: Option<(u16, Timer)>,
}

impl SequencesDeGameobject {
    /// Le noeud d'une sequence, ou celui de la premiere sequence de repli donnee.
    fn noeud(&self, id: u16, replis: &[u16]) -> Option<(u16, AnimationNodeIndex)> {
        std::iter::once(id).chain(replis.iter().copied()).find_map(|s| self.noeuds.get(&s).map(|n| (s, *n)))
    }
}

/// (transition jouee une fois, pose tenue ensuite) pour un etat et des drapeaux.
pub fn sequences_pour(etat: u8, drapeaux: u32) -> (u16, u16) {
    if drapeaux & DRAPEAU_DETRUIT != 0 {
        (sequence("Destroy"), sequence("Destroyed"))
    } else if drapeaux & DRAPEAU_ENDOMMAGE != 0 {
        (ANIM_STAND, ANIM_STAND)
    } else if etat == ETAT_PRET {
        (sequence("Close"), sequence("Closed"))
    } else {
        (sequence("Open"), sequence("Opened"))
    }
}

/// Un modele M2 a de quoi animer un gameobject : au moins une sequence d'ouverture, de
/// destruction ou personnalisee.
pub fn modele_anime(mut sequences: impl Iterator<Item = u16>) -> bool {
    let connues = sequences_du_graphe();
    sequences.any(|id| connues[1..].contains(&id))
}

/// Etats et drapeaux recus par VALUES, a appliquer aux entites suivies (`net_entities` les pousse).
#[derive(Resource, Default)]
pub struct EtatsRecus(pub Vec<(u64, Option<u8>, Option<u32>)>);

/// Evenements `SMSG_GAMEOBJECT_*` et degats des batiments, pousses par `net_movement`.
#[derive(Resource, Default)]
pub struct EvenementsDeGameobject(pub VecDeque<EvenementGameobject>);

/// Dernier bloc de creation de chaque batiment destructible vu, pour le recreer avec un autre modele.
#[derive(Resource, Default)]
pub struct CreationsDeBatiments(pub HashMap<u64, (Option<Position>, UpdateFields)>);

/// `DestructibleModelData.dbc` : identifiant -> (affichage endommage, detruit, en reconstruction).
#[derive(Resource, Default)]
pub struct ModelesDestructibles {
    pub charge: bool,
    pub par_id: HashMap<u32, (u32, u32, u32)>,
}

impl ModelesDestructibles {
    /// Colonnes 3, 7 et 11 (`State1Wmo`, `State2Wmo`, `State3Wmo` : des `GameObjectDisplayInfo`).
    pub fn depuis_la_table(table: &DbcTable) -> HashMap<u32, (u32, u32, u32)> {
        let mut m = HashMap::new();
        if table.field_count < 12 {
            return m;
        }
        for i in 0..table.record_count {
            if let Some(r) = table.get_row_by_index(i) {
                m.insert(r.get_u32(0), (r.get_u32(3), r.get_u32(7), r.get_u32(11)));
            }
        }
        m
    }

    /// L'affichage d'un batiment selon ses drapeaux ; `intact` sans drapeau ou sans table.
    pub fn affichage(&self, id: u32, drapeaux: u32, intact: u32) -> u32 {
        let Some(&(endommage, detruit, _)) = self.par_id.get(&id) else { return intact };
        if drapeaux & DRAPEAU_DETRUIT != 0 && detruit != 0 {
            detruit
        } else if drapeaux & DRAPEAU_ENDOMMAGE != 0 && endommage != 0 {
            endommage
        } else {
            intact
        }
    }
}

/// Batiments dont le modele doit changer des que leur gabarit est connu.
#[derive(Resource, Default)]
pub struct BatimentsARemplacer(pub Vec<u64>);

/// Applique les etats recus par VALUES aux composants, et retient les batiments a remplacer.
pub fn appliquer_les_etats_recus_system(
    mut recus: ResMut<EtatsRecus>,
    suivis: Res<crate::net_entities::TrackedEntities>,
    mut etats: Query<&mut EtatDeGameobject>,
    mut batiments: ResMut<BatimentsARemplacer>,
) {
    for (guid, etat, drapeaux) in recus.0.drain(..) {
        let Some(&entite) = suivis.0.get(&guid) else { continue };
        let Ok(mut e) = etats.get_mut(entite) else { continue };
        let mut nouveau = e.clone();
        if let Some(etat) = etat {
            nouveau.etat = etat;
        }
        if let Some(d) = drapeaux {
            nouveau.drapeaux = d;
        }
        if nouveau != *e {
            nouveau.initial = false;
            if nouveau.genre == TYPE_BATIMENT_DESTRUCTIBLE && nouveau.drapeaux != e.drapeaux && !batiments.0.contains(&guid) {
                batiments.0.push(guid);
            }
            *e = nouveau;
        }
    }
}

/// Branche le graphe sur chaque `AnimationPlayer` ne sous un gameobject anime, et tient sa pose.
pub fn attacher_les_lecteurs_system(
    mut commands: Commands,
    mut lecteurs: Query<(Entity, &mut AnimationPlayer), Added<AnimationPlayer>>,
    parents: Query<&ChildOf>,
    mut sequences: Query<(&mut SequencesDeGameobject, &EtatDeGameobject)>,
) {
    for (entite, mut lecteur) in &mut lecteurs {
        let mut courant = entite;
        let mut racine = None;
        while let Ok(parent) = parents.get(courant) {
            courant = parent.parent();
            if sequences.contains(courant) {
                racine = Some(courant);
                break;
            }
        }
        let Some(racine) = racine else { continue };
        let Ok((mut s, etat)) = sequences.get_mut(racine) else { continue };
        commands.entity(entite).try_insert(AnimationGraphHandle(s.graph.clone()));
        let (_, pose) = sequences_pour(etat.etat, etat.drapeaux);
        if let Some((id, noeud)) = s.noeud(pose, &[ANIM_STAND]) {
            lecteur.play(noeud).repeat();
            s.tenue = Some(id);
        }
        s.joueurs.push(entite);
    }
}

/// Un changement d'etat joue la transition une fois, puis la pose tenue ; la pose initiale est
/// tenue sans transition.
pub fn jouer_les_etats_system(
    time: Res<Time>,
    mut objets: Query<(&mut EtatDeGameobject, &mut SequencesDeGameobject)>,
    mut lecteurs: Query<&mut AnimationPlayer>,
) {
    for (mut etat, mut s) in &mut objets {
        if let Some((_, minuterie)) = s.transition.as_mut() {
            minuterie.tick(time.delta());
            if minuterie.is_finished() {
                s.transition = None;
                let (_, pose) = sequences_pour(etat.etat, etat.drapeaux);
                if let Some((id, noeud)) = s.noeud(pose, &[ANIM_STAND]) {
                    for &l in &s.joueurs {
                        if let Ok(mut lecteur) = lecteurs.get_mut(l) {
                            lecteur.stop_all();
                            lecteur.play(noeud).repeat();
                        }
                    }
                    s.tenue = Some(id);
                }
            }
            continue;
        }
        if !etat.is_changed() || s.joueurs.is_empty() {
            continue;
        }
        let (transition, pose) = sequences_pour(etat.etat, etat.drapeaux);
        if etat.initial {
            etat.initial = false;
            if let Some((id, noeud)) = s.noeud(pose, &[ANIM_STAND]) {
                if s.tenue != Some(id) {
                    for &l in &s.joueurs {
                        if let Ok(mut lecteur) = lecteurs.get_mut(l) {
                            lecteur.stop_all();
                            lecteur.play(noeud).repeat();
                        }
                    }
                    s.tenue = Some(id);
                }
            }
            continue;
        }
        match s.noeud(transition, &[]) {
            Some((id, noeud)) => {
                for &l in &s.joueurs {
                    if let Ok(mut lecteur) = lecteurs.get_mut(l) {
                        lecteur.stop_all();
                        lecteur.play(noeud);
                    }
                }
                let duree = s.durees.get(&id).copied().unwrap_or(0.5).max(0.05);
                s.transition = Some((id, Timer::from_seconds(duree, TimerMode::Once)));
            }
            None => {
                if let Some((id, noeud)) = s.noeud(pose, &[ANIM_STAND]) {
                    for &l in &s.joueurs {
                        if let Ok(mut lecteur) = lecteurs.get_mut(l) {
                            lecteur.stop_all();
                            lecteur.play(noeud).repeat();
                        }
                    }
                    s.tenue = Some(id);
                }
            }
        }
    }
}

/// Animations demandees par le serveur et degats des batiments.
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn evenements_de_gameobject_system(
    mut evenements: ResMut<EvenementsDeGameobject>,
    suivis: Res<crate::net_entities::TrackedEntities>,
    mut objets: Query<(&mut EtatDeGameobject, &mut SequencesDeGameobject)>,
    mut lecteurs: Query<&mut AnimationPlayer>,
    mut journal: Option<ResMut<crate::net_entities::CombatLog>>,
    noms: Option<Res<crate::net_entities::NameCache>>,
    positions: Query<&GlobalTransform>,
    mut textes: Option<ResMut<quest3d_vfx::FloatingTextManager>>,
) {
    use EvenementGameobject as E;
    for ev in evenements.0.drain(..) {
        let jouer = |guid: u64, ids: &[u16], boucle: bool, objets: &mut Query<(&mut EtatDeGameobject, &mut SequencesDeGameobject)>, lecteurs: &mut Query<&mut AnimationPlayer>| {
            let Some(&entite) = suivis.0.get(&guid) else { return };
            let Ok((_, mut s)) = objets.get_mut(entite) else { return };
            let Some((id, noeud)) = s.noeud(ids[0], &ids[1..]) else { return };
            for &l in &s.joueurs {
                if let Ok(mut lecteur) = lecteurs.get_mut(l) {
                    lecteur.stop_all();
                    let a = lecteur.play(noeud);
                    if boucle {
                        a.repeat();
                    }
                }
            }
            if boucle {
                s.tenue = Some(id);
            } else {
                let duree = s.durees.get(&id).copied().unwrap_or(0.5).max(0.05);
                s.transition = Some((id, Timer::from_seconds(duree, TimerMode::Once)));
            }
        };
        match ev {
            // TSK-989 suite 2 : l'animation personnalisee n (`Custom0..3` d'`AnimationData.dbc`), a
            // defaut l'ouverture puis la pose de repos (flotteur, piege).
            E::AnimationPersonnalisee { guid, animation } => {
                let personnalisee = sequence(&format!("Custom{}", animation.min(3)));
                jouer(guid, &[personnalisee, sequence("Open"), ANIM_STAND], false, &mut objets, &mut lecteurs)
            }
            E::Disparition(guid) => jouer(guid, &[sequence("Close"), sequence("Destroy")], false, &mut objets, &mut lecteurs),
            E::EtatRemis(guid) => {
                if let Some(&entite) = suivis.0.get(&guid) {
                    if let Ok((mut etat, _)) = objets.get_mut(entite) {
                        etat.initial = true;
                        etat.set_changed();
                    }
                }
            }
            E::TexteDePage(_) => {}
            E::DegatsDeBatiment { batiment, attaquant, degats, .. } => {
                if let Some(j) = journal.as_mut() {
                    let qui = noms.as_ref().and_then(|n| n.players.get(&attaquant).cloned()).unwrap_or_else(|| format!("0x{attaquant:X}"));
                    j.push(format!("{qui} inflige {degats} points de degats a un batiment (0x{batiment:X})"), crate::net_entities::CombatLogKind::Info);
                }
                // TSK-989 suite 2 : le chiffre flotte sur le batiment, comme sur une creature.
                if let (Some(t), Some(&entite)) = (textes.as_mut(), suivis.0.get(&batiment)) {
                    if let Ok(gt) = positions.get(entite) {
                        t.spawn_damage(gt.translation() + Vec3::Y * 4.0, degats as i32, false, quest3d_combat::SpellSchool::Physical, false);
                    }
                }
            }
        }
    }
}

/// Lit `DestructibleModelData.dbc` une fois, puis recree les batiments dont les drapeaux ont change
/// avec leur modele endommage, detruit ou intact.
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn remplacer_les_batiments_system(
    mut modeles: ResMut<ModelesDestructibles>,
    cache_m2: Option<Res<crate::m2_loader::M2ModelCache>>,
    gabarits: Option<Res<crate::noeuds_recolte::GabaritsObjets>>,
    mut a_remplacer: ResMut<BatimentsARemplacer>,
    mut creations: ResMut<CreationsDeBatiments>,
    suivis: Res<crate::net_entities::TrackedEntities>,
    etats: Query<&EtatDeGameobject>,
    mut en_attente: ResMut<crate::net_entities::PendingObjectUpdates>,
) {
    if a_remplacer.0.is_empty() {
        return;
    }
    if !modeles.charge {
        let Some(mpq) = cache_m2.as_ref().and_then(|c| c.mpq_set.clone()) else { return };
        modeles.charge = true;
        if let Some(table) = mpq.read(r"DBFilesClient\DestructibleModelData.dbc").and_then(|o| DbcTable::parse(&o).ok()) {
            modeles.par_id = ModelesDestructibles::depuis_la_table(&table);
            info!("[gameobjects] DestructibleModelData.dbc : {} modeles", modeles.par_id.len());
        } else {
            warn!("[gameobjects] DestructibleModelData.dbc illisible : les batiments gardent leur modele intact");
        }
    }
    let Some(gabarits) = gabarits else { return };
    let mut restants = Vec::new();
    for guid in a_remplacer.0.drain(..) {
        let Some(&entite) = suivis.0.get(&guid) else { continue };
        let Ok(etat) = etats.get(entite) else { continue };
        let Some((position, champs)) = creations.0.get(&guid).cloned() else { continue };
        let Some(entree) = champs.entry else { continue };
        let Some(gabarit) = gabarits.par_entree.get(&entree) else {
            // Le gabarit arrive par `SMSG_GAMEOBJECT_QUERY_RESPONSE` : on repasse plus tard.
            restants.push(guid);
            continue;
        };
        let intact = gabarit.display_id;
        let voulu = modeles.affichage(gabarit.data[DONNEE_DU_MODELE_DESTRUCTIBLE], etat.drapeaux, intact);
        if champs.display_id == Some(voulu) {
            continue;
        }
        let mut nouveaux = champs.clone();
        nouveaux.display_id = Some(voulu);
        nouveaux.gameobject_flags = Some(etat.drapeaux);
        nouveaux.gameobject_state = Some(etat.etat);
        creations.0.insert(guid, (position, nouveaux.clone()));
        en_attente.0.push_back(ObjectUpdate::OutOfRange(vec![guid]));
        en_attente.0.push_back(ObjectUpdate::Create { guid, object_type: ObjectType::GameObject, position, fields: nouveaux });
        info!("[gameobjects] batiment 0x{guid:X} : drapeaux 0x{:X}, affichage {voulu}", etat.drapeaux);
    }
    a_remplacer.0 = restants;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_etats_choisissent_transition_et_pose() {
        assert_eq!(sequences_pour(ETAT_PRET, 0), (ANIM_CLOSE, ANIM_CLOSED));
        assert_eq!(sequences_pour(ETAT_ACTIF, 0), (ANIM_OPEN, ANIM_OPENED));
        assert_eq!(sequences_pour(ETAT_ACTIF_ALTERNATIF, 0), (ANIM_OPEN, ANIM_OPENED));
        assert_eq!(sequences_pour(ETAT_PRET, DRAPEAU_ENDOMMAGE), (ANIM_STAND, ANIM_STAND));
        assert_eq!(sequences_pour(ETAT_PRET, DRAPEAU_DETRUIT | DRAPEAU_ENDOMMAGE), (ANIM_DESTROY, ANIM_DESTROYED));
        assert!(modele_anime([0u16, 146].into_iter()));
        assert!(modele_anime([0u16, 153].into_iter()), "Custom0 suffit");
        assert!(!modele_anime([0u16, 4, 5].into_iter()));
    }

    /// TSK-989 suite 2 : sans table, les noms rendent les identifiants de repli ; une table
    /// synthetique (0 identifiant, 1 nom) se lit par nom.
    #[test]
    fn les_sequences_se_nomment_par_animation_data() {
        assert_eq!((sequence("Open"), sequence("Custom2"), sequence("Inconnue")), (ANIM_OPEN, 155, ANIM_STAND));
        assert_eq!(sequences_du_graphe().len(), 12);
        let mut octets = b"WDBC".to_vec();
        octets.extend_from_slice(&2u32.to_le_bytes());
        octets.extend_from_slice(&2u32.to_le_bytes());
        octets.extend_from_slice(&8u32.to_le_bytes());
        let chaines = b"\0Open\0Custom0\0";
        octets.extend_from_slice(&(chaines.len() as u32).to_le_bytes());
        octets.extend_from_slice(&146u32.to_le_bytes());
        octets.extend_from_slice(&1u32.to_le_bytes());
        octets.extend_from_slice(&153u32.to_le_bytes());
        octets.extend_from_slice(&6u32.to_le_bytes());
        octets.extend_from_slice(chaines);
        let table = table_des_animations(&DbcTable::parse(&octets).expect("dbc"));
        assert_eq!((table.get("Open"), table.get("Custom0")), (Some(&146), Some(&153)));
    }

    /// Une table synthetique de 19 colonnes : l'affichage suit les drapeaux, l'intact sinon.
    #[test]
    fn la_table_des_destructibles_donne_l_affichage() {
        let colonnes = 19u32;
        let mut octets = Vec::new();
        octets.extend_from_slice(b"WDBC");
        octets.extend_from_slice(&1u32.to_le_bytes());
        octets.extend_from_slice(&colonnes.to_le_bytes());
        octets.extend_from_slice(&(colonnes * 4).to_le_bytes());
        octets.extend_from_slice(&1u32.to_le_bytes());
        let mut ligne = vec![0u32; colonnes as usize];
        ligne[0] = 5;
        ligne[3] = 8800;
        ligne[7] = 8801;
        ligne[11] = 8802;
        for v in ligne {
            octets.extend_from_slice(&v.to_le_bytes());
        }
        octets.push(0);
        let table = DbcTable::parse(&octets).unwrap();
        let m = ModelesDestructibles { charge: true, par_id: ModelesDestructibles::depuis_la_table(&table) };
        assert_eq!(m.par_id.get(&5), Some(&(8800, 8801, 8802)));
        assert_eq!(m.affichage(5, 0, 100), 100);
        assert_eq!(m.affichage(5, DRAPEAU_ENDOMMAGE, 100), 8800);
        assert_eq!(m.affichage(5, DRAPEAU_DETRUIT, 100), 8801);
        assert_eq!(m.affichage(6, DRAPEAU_DETRUIT, 100), 100);
    }
}
