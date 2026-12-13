//! TSK-786 -- declencheurs de zone : le client signale au serveur le portail (ou la zone) que le
//! personnage vient de toucher, comme le client d'origine. Le serveur reverifie la distance et
//! decide seul de la suite ; le refus revient en `EvenementDeclencheur` (voir `social.rs`).

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use quest3d_formats::dbc::DbcTable;
use quest3d_mpq::MpqSet;
use quest3d_net::world::area_trigger::Declencheur;
use quest3d_net::world::WorldCommand;

use crate::net_shared::{PlayerWorldPos, WorldConnection, WorldStatus, WorldStatusRes};

const CHAMPS_AREA_TRIGGER: usize = 10;

/// Distance (yards) entre deux relevés de position au-delà de laquelle on parle de téléportation : la position
/// est relevée toutes les 0,5 s, soit moins de 15 yards à pleine vitesse de monture.
const SAUT_DE_TELEPORTATION: f32 = 25.0;

/// `AreaTrigger.dbc`, classe par carte.
#[derive(Resource, Default)]
pub struct Declencheurs(HashMap<u32, Vec<Declencheur>>);

impl Declencheurs {
    pub fn load(mpq: &MpqSet) -> Self {
        let Some(t) = mpq.read("DBFilesClient\\AreaTrigger.dbc").and_then(|o| DbcTable::parse(&o).ok()) else {
            warn!("[declencheurs] AreaTrigger.dbc illisible");
            return Self::default();
        };
        if t.field_count != CHAMPS_AREA_TRIGGER {
            warn!("[declencheurs] AreaTrigger.dbc : {} colonnes, {CHAMPS_AREA_TRIGGER} attendues", t.field_count);
            return Self::default();
        }
        let mut par_carte: HashMap<u32, Vec<Declencheur>> = HashMap::new();
        for r in (0..t.record_count).filter_map(|i| t.get_row_by_index(i)) {
            par_carte.entry(r.get_u32(1)).or_default().push(Declencheur {
                id: r.get_u32(0),
                carte: r.get_u32(1),
                x: r.get_f32(2),
                y: r.get_f32(3),
                z: r.get_f32(4),
                rayon: r.get_f32(5),
                longueur: r.get_f32(6),
                largeur: r.get_f32(7),
                hauteur: r.get_f32(8),
                lacet: r.get_f32(9),
            });
        }
        info!("[declencheurs] {} declencheurs sur {} cartes", par_carte.values().map(Vec::len).sum::<usize>(), par_carte.len());
        Self(par_carte)
    }

    /// Identifiants des declencheurs qui contiennent la position.
    pub fn touches(&self, carte: u32, x: f32, y: f32, z: f32) -> Vec<u32> {
        self.0.get(&carte).into_iter().flatten().filter(|d| d.contient(carte, x, y, z)).map(|d| d.id).collect()
    }
}

/// Envoie `CMSG_AREATRIGGER` une fois a l'entree dans un declencheur ; il se rearme a la sortie.
pub fn declencheurs_system(
    table: Option<Res<Declencheurs>>,
    status: Res<WorldStatusRes>,
    position: Res<PlayerWorldPos>,
    world_conn: Res<WorldConnection>,
    mut dedans: Local<HashSet<u32>>,
    mut precedent: Local<Option<(u32, Vec3)>>,
) {
    let (Some(table), WorldStatus::InWorld { map_id, .. }, Some(p)) = (table, &status.0, position.0) else {
        return;
    };
    let touches = table.touches(*map_id, p.x, p.y, p.z);
    // Une arrivee par teleportation (saut de position ou changement de carte) ne declenche rien : les
    // volumes qui contiennent le point d'arrivee sont tenus pour « deja dedans » jusqu'a la sortie. Sans cela
    // la tour des mages de Hurlevent renvoyait aussitot le joueur au pied de la tour (702 le monte, puis 704,
    // dont le volume contient son point d'arrivee, le redescend : TSK-826).
    let arrive_par_saut = precedent.is_some_and(|(carte, avant)| carte != *map_id || avant.distance(p) > SAUT_DE_TELEPORTATION);
    *precedent = Some((*map_id, p));
    if arrive_par_saut {
        info!("[declencheurs] arrivee par teleportation en ({:.0}, {:.0}, {:.0}) : {} declencheur(s) tenus pour deja touches", p.x, p.y, p.z, touches.len());
        dedans.extend(touches.iter().copied());
    }
    for id in &touches {
        if dedans.insert(*id) {
            info!("[declencheurs] declencheur {id} touche sur la carte {map_id}");
            world_conn.send(WorldCommand::ToucherDeclencheur(*id));
        }
    }
    dedans.retain(|id| touches.contains(id));
}

/// Pose dans l'etat Lua le genre d'instance de la carte courante (`Map.dbc`), pour `IsInInstance`.
pub fn instance_courante_system(
    noms: Option<Res<crate::social::NomsDuClient>>,
    status: Res<WorldStatusRes>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut derniere: Local<Option<u32>>,
) {
    let (Some(noms), WorldStatus::InWorld { map_id, .. }, Some(runtime)) = (noms, &status.0, lua_runtime) else {
        return;
    };
    if *derniere == Some(*map_id) {
        return;
    }
    let Ok(engine) = runtime.0.read() else { return };
    engine.state.write().instance_courante = noms
        .carte(*map_id)
        .filter(|(_, genre)| (1..=4).contains(genre))
        .map(|(nom, genre)| (nom.to_string(), genre));
    *derniere = Some(*map_id);
    let _ = engine.fire_event("UPDATE_INSTANCE_INFO", &[]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touches_ne_retient_que_la_carte_et_la_zone() {
        let d = Declencheur { id: 7, carte: 0, x: 0.0, y: 0.0, z: 0.0, rayon: 3.0, longueur: 0.0, largeur: 0.0, hauteur: 0.0, lacet: 0.0 };
        let t = Declencheurs(HashMap::from([(0, vec![d])]));
        assert_eq!(t.touches(0, 1.0, 1.0, 0.0), vec![7]);
        assert!(t.touches(0, 9.0, 0.0, 0.0).is_empty());
        assert!(t.touches(1, 0.0, 0.0, 0.0).is_empty());
    }

    /// `AreaTrigger.dbc` du client : l'entree de Naxxramas existe (mesure sur archives reelles).
    #[test]
    fn la_table_du_client_contient_des_portails_d_instance() {
        let data = quest3d_mpq::chemin_du_client_de_test();
        if !std::path::Path::new(data).existe() {
            return;
        }
        let enus = format!("{data}/enUS");
        let mpq = MpqSet::open(data, &[enus.as_str()]).expect("mpq");
        let t = Declencheurs::load(&mpq);
        assert!(t.0.values().map(Vec::len).sum::<usize>() > 1000);
        assert!(t.0.get(&580).is_some_and(|v| v.iter().any(|d| d.id == 4937)), "declencheur 4937 sur la carte 580");
    }

    /// Releve (sans verification) : declencheurs proches de l'entree des Mortemines et de la Prison de Hurlevent.
    #[test]
    #[ignore]
    fn releve_des_portails_de_l_est() {
        let data = quest3d_mpq::chemin_du_client_de_test();
        let enus = format!("{data}/enUS");
        let mpq = MpqSet::open(data, &[enus.as_str()]).expect("mpq");
        let t = Declencheurs::load(&mpq);
        for d in t.0.get(&0).into_iter().flatten() {
            let pres = |x: f32, y: f32| ((d.x - x).powi(2) + (d.y - y).powi(2)).sqrt() < 400.0;
            if pres(-11208.0, 1673.0) || pres(-8765.0, 846.0) {
                println!("[releve] declencheur {} carte {} ({:.1}, {:.1}, {:.1}) rayon {:.1} boite {:.1}x{:.1}x{:.1}", d.id, d.carte, d.x, d.y, d.z, d.rayon, d.longueur, d.largeur, d.hauteur);
            }
        }
    }
}
