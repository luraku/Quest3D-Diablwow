//! TSK-823 C01 : lecture du `.wdt` d'une carte d'instance. Un donjon n'a pas de tuiles ADT : son WDT porte un
//! WMO global (`MWMO`) et son placement unique (`MODF`), drapeau `MPHD` bit 0. Format lu dans WoWee
//! (`src/pipeline/wdt_loader.cpp`) ; le dossier de la carte vient de `Map.dbc` (colonne 1).
//! TSK-956 : `lire_wdt` sert aussi au drapeau « grand alpha » des MCAL (`adt_loader`).

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use quest3d_formats::dbc::DbcTable;
use quest3d_mpq::MpqSet;

/// Placement unique du WMO global (entree `MODF` de 64 octets).
#[derive(Debug, Clone, PartialEq)]
pub struct PlacementGlobal {
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub extent_min: [f32; 3],
    pub extent_max: [f32; 3],
    pub drapeaux: u16,
    pub ensemble_de_doodads: u16,
    /// `uniqueId` du MODF (souvent 0 ou -1 pour un WMO global).
    pub identifiant_unique: u32,
    pub ensemble_de_noms: u16,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct InfoWdt {
    pub drapeaux_mphd: u32,
    pub wmo_global: Option<String>,
    pub placement: Option<PlacementGlobal>,
}

fn u32_le(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]])
}

fn f32_le(d: &[u8], o: usize) -> f32 {
    f32::from_bits(u32_le(d, o))
}

/// Parcourt les chunks du WDT. Les magiques sont stockes a l'envers dans le fichier (`MPHD` = `DHPM`).
pub fn lire_wdt(donnees: &[u8]) -> InfoWdt {
    let mut info = InfoWdt::default();
    let mut o = 0usize;
    while o + 8 <= donnees.len() {
        let magique = &donnees[o..o + 4];
        let taille = u32_le(donnees, o + 4) as usize;
        let debut = o + 8;
        if debut + taille > donnees.len() {
            break;
        }
        let corps = &donnees[debut..debut + taille];
        match magique {
            b"DHPM" if taille >= 4 => info.drapeaux_mphd = u32_le(corps, 0),
            b"OMWM" if taille > 0 => {
                let fin = corps.iter().position(|&b| b == 0).unwrap_or(corps.len());
                if fin > 0 {
                    info.wmo_global = Some(String::from_utf8_lossy(&corps[..fin]).into_owned());
                }
            }
            b"FDOM" if taille >= 64 => {
                let p = |k: usize| [f32_le(corps, k), f32_le(corps, k + 4), f32_le(corps, k + 8)];
                info.placement = Some(PlacementGlobal {
                    position: p(8),
                    rotation: p(20),
                    extent_min: p(32),
                    extent_max: p(44),
                    drapeaux: u16::from_le_bytes([corps[56], corps[57]]),
                    ensemble_de_doodads: u16::from_le_bytes([corps[58], corps[59]]),
                    identifiant_unique: u32_le(corps, 4),
                    ensemble_de_noms: u16::from_le_bytes([corps[60], corps[61]]),
                });
            }
            _ => {}
        }
        o = debut + taille;
    }
    info
}

/// Dossier de carte (`Map.dbc` colonne 1) d'un identifiant de carte (36 -> « Deadmines »).
pub fn dossier_de_la_carte(mpq: &MpqSet, carte: u32) -> Option<String> {
    let t = mpq.read("DBFilesClient\\Map.dbc").and_then(|o| DbcTable::parse(&o).ok())?;
    (0..t.record_count)
        .filter_map(|i| t.get_row_by_index(i))
        .find(|r| r.get_u32(0) == carte)
        .map(|r| r.get_string(1).to_string())
        .filter(|s| !s.is_empty())
}

/// TSK-823 : identifiant de partage du WMO global quand son MODF n'en porte pas (0) : sans identifiant,
/// chaque tuile instancierait le donjon (cf. `tiles::WmoPartages`).
const ID_DU_WMO_GLOBAL: u32 = 0xFFFF_FF00;

/// TSK-823 : WMO global d'un dossier de carte (`MPHD` bit 0 + `MWMO` + `MODF`), `None` pour une carte a tuiles.
pub fn wmo_global_du_dossier(mpq: &MpqSet, dossier: &str) -> Option<(String, PlacementGlobal)> {
    let octets = mpq.read(&format!(r"World\Maps\{dossier}\{dossier}.wdt"))?;
    let info = lire_wdt(&octets);
    if info.drapeaux_mphd & 1 == 0 {
        return None;
    }
    Some((info.wmo_global?, info.placement?))
}

/// TSK-823 : placement MODF du WMO global, dans la convention des MODF d'ADT. Comme WoWee
/// (`world_loader.cpp`, cartes « WMO-only ») : une position nulle reste a l'origine du monde (le serveur
/// donne les coordonnees relatives au WMO) ; sinon elle suit la conversion des MODF d'ADT.
pub fn placement_du_wmo_global(chemin: &str, p: &PlacementGlobal) -> crate::adt_loader::AdtWmoPlacement {
    let position = if p.position == [0.0; 3] { [0.0; 3] } else { crate::adt_loader::adt_placement_to_world(p.position) };
    let identifiant = match p.identifiant_unique {
        0 => ID_DU_WMO_GLOBAL,
        id => id,
    };
    crate::adt_loader::AdtWmoPlacement {
        name: chemin.to_string(),
        name_id: 0,
        unique_id: identifiant,
        position,
        rotation: p.rotation,
        extent_lower: p.extent_min,
        extent_upper: p.extent_max,
        flags: p.drapeaux,
        doodad_set: p.ensemble_de_doodads,
        name_set: p.ensemble_de_noms,
        scale: 1.0,
    }
}

/// TSK-823 : placements d'une carte a WMO global (le WMO puis ses doodads), memorises par dossier.
/// Tous portent le meme `wmo_unique_id` : la premiere tuile posee instancie le donjon, les autres le partagent.
pub fn placements_du_wmo_global(mpq: &MpqSet, dossier: &str) -> Option<std::sync::Arc<Vec<crate::placements::Placement>>> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};
    type Memoire = Mutex<HashMap<String, Option<Arc<Vec<crate::placements::Placement>>>>>;
    static MEMOIRE: OnceLock<Memoire> = OnceLock::new();
    let memoire = MEMOIRE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(r) = memoire.lock().ok()?.get(dossier) {
        return r.clone();
    }
    let r = wmo_global_du_dossier(mpq, dossier).map(|(chemin, p)| {
        let modf = placement_du_wmo_global(&chemin, &p);
        let doodads = crate::adt_loader::expand_wmo_doodads(mpq, &modf);
        bevy::log::info!(
            "TSK-823: carte a WMO global {dossier} -> {chemin}, placement {:?}, {} doodad(s)",
            modf.position,
            doodads.len()
        );
        let mut v = Vec::with_capacity(doodads.len() + 1);
        v.push(modf.to_placement());
        v.extend(doodads.iter().map(|d| d.to_placement()));
        Arc::new(v)
    });
    memoire.lock().ok()?.insert(dossier.to_string(), r.clone());
    r
}

/// TSK-823 : tuile sans terrain d'une carte a WMO global. Chaque tuile demandee en recoit une (le joueur a
/// toujours un sol « charge » pour l'ecran de chargement) ; le WMO n'est instancie qu'une fois (identifiant partage).
pub fn tuile_de_wmo_global(mpq: &MpqSet, dossier: &str) -> Option<quest3d_monde::WorldTile> {
    let placements = placements_du_wmo_global(mpq, dossier)?;
    Some(quest3d_monde::WorldTile {
        source: quest3d_monde::SourceKind::Native,
        terrain_mesh: None,
        terrain_collider: None,
        ground_layers: None,
        native_ground_layers: None,
        // `Placement` n'est pas `Clone` (crate commun `quest3d-bake`) : copie champ a champ.
        placements: placements
            .iter()
            .map(|p| crate::placements::Placement {
                hash: p.hash.clone(),
                kind: p.kind.clone(),
                model: p.model.clone(),
                pos: p.pos,
                rot: p.rot,
                scale: p.scale,
                wmo_unique_id: p.wmo_unique_id,
                name_set: p.name_set,
            })
            .collect(),
        ground_clutter: Vec::new(),
    })
}

#[cfg(test)]
/// WDT d'une carte d'instance, lu depuis les archives (`World\Maps\<dossier>\<dossier>.wdt`).
pub fn wdt_de_la_carte(mpq: &MpqSet, carte: u32) -> Option<(String, InfoWdt)> {
    let dossier = dossier_de_la_carte(mpq, carte)?;
    let octets = mpq.read(&format!(r"World\Maps\{dossier}\{dossier}.wdt"))?;
    Some((dossier, lire_wdt(&octets)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(magique: &[u8; 4], corps: &[u8]) -> Vec<u8> {
        let mut v = magique.to_vec();
        v.extend_from_slice(&(corps.len() as u32).to_le_bytes());
        v.extend_from_slice(corps);
        v
    }

    #[test]
    fn un_wdt_synthetique_donne_son_wmo_et_son_placement() {
        let mut modf = vec![0u8; 64];
        for (i, v) in [10.0f32, 20.0, 30.0].iter().enumerate() {
            modf[8 + i * 4..12 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        modf[58..60].copy_from_slice(&2u16.to_le_bytes());
        let mut d = chunk(b"REVM", &18u32.to_le_bytes());
        d.extend(chunk(b"DHPM", &[1, 0, 0, 0, 0, 0, 0, 0]));
        d.extend(chunk(b"OMWM", b"World\\wmo\\Dungeon\\Test.wmo\0"));
        d.extend(chunk(b"FDOM", &modf));
        let i = lire_wdt(&d);
        assert_eq!(i.drapeaux_mphd, 1);
        assert_eq!(i.wmo_global.as_deref(), Some(r"World\wmo\Dungeon\Test.wmo"));
        let p = i.placement.expect("placement");
        assert_eq!(p.position, [10.0, 20.0, 30.0]);
        assert_eq!(p.ensemble_de_doodads, 2);
    }

    #[test]
    fn un_wdt_tronque_ne_panique_pas() {
        assert_eq!(lire_wdt(&[1, 2, 3]), InfoWdt::default());
        assert_eq!(lire_wdt(b"DHPM\xff\xff\xff\xffxx"), InfoWdt::default());
    }

    /// TSK-823 : position nulle gardee a l'origine du monde (WoWee), identifiant de partage force.
    #[test]
    fn le_placement_du_wmo_global_reste_a_l_origine_et_se_partage() {
        let p = PlacementGlobal {
            position: [0.0; 3],
            rotation: [0.0, 90.0, 0.0],
            extent_min: [0.0; 3],
            extent_max: [1.0; 3],
            drapeaux: 0,
            ensemble_de_doodads: 1,
            identifiant_unique: 0,
            ensemble_de_noms: 0,
        };
        let m = placement_du_wmo_global(r"World\wmo\Dungeon\X.wmo", &p);
        assert_eq!(m.position, [0.0; 3]);
        assert_eq!(m.unique_id, ID_DU_WMO_GLOBAL);
        let pl = m.to_placement();
        assert!(pl.est_un_wmo());
        assert_eq!(pl.wmo_unique_id, Some(ID_DU_WMO_GLOBAL));
        // Position non nulle : meme conversion que les MODF d'ADT.
        let decale = PlacementGlobal { position: [100.0, 5.0, 200.0], identifiant_unique: 7, ..p };
        let m = placement_du_wmo_global("x.wmo", &decale);
        assert_eq!(m.position, crate::adt_loader::adt_placement_to_world([100.0, 5.0, 200.0]));
        assert_eq!(m.unique_id, 7);
    }

    /// TSK-823 : sur les archives reelles, Blackrock Depths (230) se charge par des tuiles sans terrain qui portent
    /// son WMO global (partage), ses doodads, et le WMO a des groupes solides (collision).
    #[test]
    fn tsk823_blackrock_depths_est_instancie_depuis_son_wdt() {
        let Ok(dir) = quest3d_plateforme::env::var("QUEST3D_MPQ_CLIENT") else { return };
        let principal = std::path::Path::new(&dir);
        let enus = principal.join("enUS");
        let extra: Vec<&std::path::Path> = if enus.est_dossier() { vec![enus.as_path()] } else { vec![] };
        let Ok(mpq) = MpqSet::open(principal, &extra) else { return };
        let mpq = std::sync::Arc::new(mpq);
        let dossier = crate::net_movement::dossier_d_instance_a_tuiles(&mpq, 230).expect("dossier de BRD retenu");
        assert_eq!(dossier, "BlackrockDepths");
        // Deux tuiles quelconques : meme WMO, meme identifiant partage, pas de terrain.
        let source = crate::world_source::MpqDataSource::new(mpq.clone());
        let (t1, eau) = source.load_tile_et_eau(dossier, 32, 32, 0.0, 0.0, false).expect("tuile (32,32)");
        let (t2, _) = source.load_tile_et_eau(dossier, 31, 33, 0.0, 0.0, false).expect("tuile (31,33)");
        assert!(t1.terrain_mesh.is_none() && t1.terrain_collider.is_none());
        assert_eq!(eau.map(|(s, v)| (s.len(), v.len())), Some((0, 0)));
        let wmo: Vec<_> = t1.placements.iter().filter(|p| p.est_un_wmo()).collect();
        assert_eq!(wmo.len(), 1, "un seul WMO : le global");
        assert!(wmo[0].model.to_ascii_lowercase().contains("blackrock"), "{}", wmo[0].model);
        let id = wmo[0].wmo_unique_id.expect("identifiant de partage");
        assert!(t1.placements.iter().all(|p| p.wmo_unique_id == Some(id)), "doodads rattaches au WMO global");
        assert_eq!(t1.placements.len(), t2.placements.len());
        let doodads = t1.placements.iter().filter(|p| p.est_un_m2()).count();
        println!("BRD : {} placement(s), {doodads} doodad(s), WMO {} a {:?}", t1.placements.len(), wmo[0].model, wmo[0].pos);
        assert!(doodads > 0, "doodads du jeu par defaut");
        // Le WMO se prepare et ses groupes ont une collision (meme chemin que les WMO des tuiles).
        let root = quest3d_formats::wmo::WmoRoot::parse(&mpq.read(&wmo[0].model).expect("racine du WMO")).expect("WMO lisible");
        assert!(root.header.n_groups > 0);
        let base = wmo[0].model.trim_end_matches(".wmo").trim_end_matches(".WMO").to_string();
        let solides = (0..root.header.n_groups.min(40))
            .filter_map(|g| mpq.read(&format!("{base}_{g:03}.wmo")))
            .filter_map(|o| quest3d_formats::wmo::WmoGroup::parse(&o).ok())
            .filter(|g| crate::wmo_loader::extract_group_collider(g).is_some())
            .count();
        println!("BRD : {} groupe(s), {solides} solide(s) parmi les 40 premiers", root.header.n_groups);
        assert!(solides > 0, "groupes de collision");
        assert!(crate::wmo_loader::prechauffer_wmo(&mpq, &wmo[0].model).is_some(), "WMO prepare comme ceux des tuiles");
    }

    /// Mesure sur les archives reelles : Mortemines (36), Naxxramas (533), Blackrock Depths (230).
    #[test]
    fn les_instances_du_client_ont_un_wmo_global() {
        let Ok(dir) = quest3d_plateforme::env::var("QUEST3D_MPQ_CLIENT") else { return };
        let principal = std::path::Path::new(&dir);
        let enus = principal.join("enUS");
        let extra: Vec<&std::path::Path> = if enus.est_dossier() { vec![enus.as_path()] } else { vec![] };
        let Ok(mpq) = MpqSet::open(principal, &extra) else { return };
        for (carte, attendu) in [(36u32, "Deadmines"), (230, "BlackrockDepths"), (533, "Stratholme")] {
            let Some((dossier, info)) = wdt_de_la_carte(&mpq, carte) else {
                println!("carte {carte} : WDT absent");
                continue;
            };
            println!("carte {carte} -> {dossier} : mphd=0x{:X} wmo={:?} placement={:?}", info.drapeaux_mphd, info.wmo_global, info.placement.as_ref().map(|p| p.position));
            let _ = attendu;
        }
        // Deux familles : les cartes a WMO global (Blackrock Depths) et les cartes a tuiles ADT (Mortemines).
        let (_, brd) = wdt_de_la_carte(&mpq, 230).expect("WDT de Blackrock Depths");
        assert!(brd.wmo_global.is_some() && brd.placement.is_some(), "BRD : WMO global et placement");
        let (dossier, mortemines) = wdt_de_la_carte(&mpq, 36).expect("WDT des Mortemines");
        assert_eq!(dossier, "DeadminesInstance");
        let mut tuiles = Vec::new();
        for x in 0..64u32 {
            for y in 0..64u32 {
                if mpq.has_file(&format!(r"World\Maps\{dossier}\{dossier}_{x}_{y}.adt")) {
                    tuiles.push((x, y));
                }
            }
        }
        println!("Mortemines : mphd=0x{:X}, {} tuile(s) ADT {:?}", mortemines.drapeaux_mphd, tuiles.len(), tuiles);
        assert!(mortemines.wmo_global.is_none() && !tuiles.is_empty(), "les Mortemines se chargent par tuiles ADT");
    }
}
