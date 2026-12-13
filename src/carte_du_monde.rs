//! TSK-755 -- bornes et zones de la carte du monde, lues dans `WorldMapArea.dbc`.
//!
//! Disposition mesuree sur le client 3.3.5a (11 colonnes) : 0 id, 1 `Map.dbc`,
//! 2 `AreaTable.dbc` (0 pour un continent), 3 nom de fichier des tuiles,
//! 4 gauche, 5 droite (Y monde), 6 haut, 7 bas (X monde).

use bevy::log::warn;
use quest3d_lua::state::CarteLua;
use quest3d_formats::dbc::DbcTable;
use quest3d_mpq::MpqSet;

const CHAMPS_WORLD_MAP_AREA: usize = 11;

/// Lit `WorldMapArea.dbc` ; `nom_de_zone` donne le nom d'affichage d'une aire.
pub fn lire(mpq: &MpqSet, nom_de_zone: impl Fn(u32) -> Option<String>) -> Vec<CarteLua> {
    let Some(octets) = mpq.read("DBFilesClient\\WorldMapArea.dbc") else {
        warn!("[carte] WorldMapArea.dbc illisible");
        return Vec::new();
    };
    match DbcTable::parse(&octets) {
        Ok(t) => depuis_table(&t, nom_de_zone),
        Err(e) => {
            warn!("[carte] WorldMapArea.dbc : {e}");
            Vec::new()
        }
    }
}

pub fn depuis_table(t: &DbcTable, nom_de_zone: impl Fn(u32) -> Option<String>) -> Vec<CarteLua> {
    if t.field_count != CHAMPS_WORLD_MAP_AREA {
        warn!("[carte] WorldMapArea.dbc : {} colonnes, {CHAMPS_WORLD_MAP_AREA} attendues", t.field_count);
        return Vec::new();
    }
    (0..t.record_count)
        .filter_map(|i| t.get_row_by_index(i))
        .map(|r| {
            let aire = r.get_u32(2);
            let fichier = r.get_string(3).to_string();
            CarteLua {
                id: r.get_u32(0),
                map_id: r.get_u32(1),
                aire,
                nom: nom_de_zone(aire).filter(|n| !n.is_empty()).unwrap_or_else(|| fichier.clone()),
                fichier,
                gauche: r.get_f32(4),
                droite: r.get_f32(5),
                haut: r.get_f32(6),
                bas: r.get_f32(7),
            }
        })
        .collect()
}

/// `WorldMapOverlay.dbc` 3.3.5a (17 colonnes) : 0 id, 1 `WorldMapArea`, 2..5 `AreaTable` (jusqu'a 4),
/// 6 et 7 point de la carte, 8 nom des tuiles, 9 largeur, 10 hauteur, 11 decalage X, 12 decalage Y,
/// 13..16 zone de survol. `bit_de_zone` donne l'`AreaBit` d'une aire.
pub fn lire_overlays(mpq: &MpqSet, bit_de_zone: impl Fn(u32) -> u32) -> Vec<quest3d_lua::state::OverlayLua> {
    let Some(octets) = mpq.read("DBFilesClient\\WorldMapOverlay.dbc") else {
        warn!("[carte] WorldMapOverlay.dbc illisible");
        return Vec::new();
    };
    match DbcTable::parse(&octets) {
        Ok(t) if t.field_count == 17 => (0..t.record_count)
            .filter_map(|i| t.get_row_by_index(i))
            .filter(|r| !r.get_string(8).is_empty())
            .map(|r| quest3d_lua::state::OverlayLua {
                carte_id: r.get_u32(1),
                texture: r.get_string(8).to_string(),
                largeur: r.get_u32(9),
                hauteur: r.get_u32(10),
                dx: r.get_u32(11) as i32,
                dy: r.get_u32(12) as i32,
                bits: std::array::from_fn(|k| bit_de_zone(r.get_u32(2 + k))),
            })
            .collect(),
        Ok(t) => {
            warn!("[carte] WorldMapOverlay.dbc : {} colonnes, 17 attendues", t.field_count);
            Vec::new()
        }
        Err(e) => {
            warn!("[carte] WorldMapOverlay.dbc : {e}");
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "cata")]
    /// TSK-1262 : client Cata 4.4 seul (sans WorldMapArea) : la carte d'Elwynn est decrite (aire 12,
    /// dossier `Elwynn`, bornes) et sa premiere tuile existe.
    #[test]
    fn tsk1262_la_carte_d_elwynn_vient_d_uimap() {
        let Some(casc) = quest3d_donnees_cata::client_cata_de_test() else { return };
        let set = quest3d_donnees_cata::ouvrir(std::path::Path::new(&casc)).expect("CASC");
        let cartes = lire(&set, |_| None);
        let e = cartes.iter().find(|c| c.aire == 12).expect("Elwynn");
        println!("{} cartes ; Elwynn : {:?} {} {} {} {}", cartes.len(), e.fichier, e.gauche, e.droite, e.haut, e.bas);
        assert_eq!((e.map_id, e.fichier.as_str()), (0, "Elwynn"));
        assert!(e.gauche > e.droite && e.haut > e.bas);
        assert!(set.read(&format!("Interface\\WorldMap\\{0}\\{0}1.blp", e.fichier)).is_some());
    }

    /// Mesure sur le vrai client 3.3.5a : Norfendre existe, avec ses zones.
    #[test]
    #[ignore]
    fn world_map_area_du_client_wotlk() {
        let base = quest3d_mpq::chemin_du_client_de_test();
        let extra = vec![format!("{base}/enUS")];
        let set = MpqSet::open(base, &extra).unwrap();
        let cartes = lire(&set, |_| None);
        assert!(!cartes.is_empty());
        let nord = cartes.iter().find(|c| c.map_id == 571 && c.aire == 0).expect("Northrend");
        assert_eq!(nord.fichier, "Northrend");
        assert!(cartes.iter().any(|c| c.map_id == 571 && c.fichier == "Dragonblight"));
        let tel = cartes.iter().find(|c| c.aire == 141).expect("Teldrassil");
        assert!(tel.gauche > tel.droite && tel.haut > tel.bas);
    }

    /// Mesure sur le vrai client : Teldrassil a des couches de detail dont les tuiles existent.
    #[test]
    #[ignore]
    fn world_map_overlay_du_client_wotlk() {
        let base = quest3d_mpq::chemin_du_client_de_test();
        let set = MpqSet::open(base, &[format!("{base}/enUS")]).unwrap();
        let cartes = lire(&set, |_| None);
        let tel = cartes.iter().find(|c| c.aire == 141).expect("Teldrassil");
        let couches = lire_overlays(&set, |a| a);
        let siennes: Vec<_> = couches.iter().filter(|o| o.carte_id == tel.id).collect();
        println!("TELDRASSIL id={} couches={} {:?}", tel.id, siennes.len(), siennes.first());
        assert!(!siennes.is_empty());
        let o = siennes[0];
        let chemin = format!("Interface\\WorldMap\\{}\\{}1.blp", tel.fichier, o.texture);
        assert!(set.read(&chemin).is_some(), "tuile {chemin}");
    }
}
