//! TSK-730 -- sons de melee, pris dans les tables du client.
//!
//! - **swing** : taille de l'arme (`ItemSubClass.dbc` colonne 9 : 0 legere,
//!   1 moyenne, 2 lourde) et critique -> `WeaponSwingSounds2` ;
//! - **impact** : sous-classe de l'arme -> `WeaponImpactSounds` (10 emplacements
//!   d'impact, 10 de critique ; le premier est la chair).
//!
//! Non traites : type d'armure de la cible (chaine, plaque : emplacements 1 et
//! 2), sons de voix des creatures (`CreatureSoundData`), parade.

use std::collections::HashMap;

use bevy::prelude::*;
use quest3d_formats::dbc::DbcTable;

/// Classe d'objet des armes.
pub const CLASSE_ARME: u32 = 2;
/// Sous-classe « armes de pugilat » : ce que porte quelqu'un sans arme.
pub const SOUS_CLASSE_POING: u32 = 13;

const AUCUN: u32 = 0xFFFF_FFFF;

#[derive(Resource, Default)]
pub struct SonsDeMelee {
    /// `(taille de swing, critique)` -> id `SoundEntries`.
    swing: HashMap<(u32, bool), u32>,
    /// Sous-classe d'arme -> taille de swing.
    taille: HashMap<u32, u32>,
    /// Sous-classe d'arme -> (impacts normaux, impacts critiques).
    impact: HashMap<u32, ([u32; 10], [u32; 10])>,
}

impl SonsDeMelee {
    /// `None` si l'une des trois tables est illisible.
    pub fn depuis_dbc(swing: &[u8], sous_classes: &[u8], impacts: &[u8]) -> Option<Self> {
        let mut t = Self::default();
        let sw = DbcTable::parse(swing).ok()?;
        for i in 0..sw.record_count {
            let Some(r) = sw.get_row_by_index(i) else { continue };
            // (ID, type de swing, critique, SoundID)
            t.swing.insert((r.get_u32(1), r.get_u32(2) != 0), r.get_u32(3));
        }
        let isc = DbcTable::parse(sous_classes).ok()?;
        for i in 0..isc.record_count {
            let Some(r) = isc.get_row_by_index(i) else { continue };
            if r.get_u32(0) == CLASSE_ARME {
                t.taille.insert(r.get_u32(1), r.get_u32(9));
            }
        }
        let wi = DbcTable::parse(impacts).ok()?;
        for i in 0..wi.record_count {
            let Some(r) = wi.get_row_by_index(i) else { continue };
            // (ID, sous-classe, parade, 10 impacts, 10 impacts critiques)
            let mut normaux = [0u32; 10];
            let mut critiques = [0u32; 10];
            for k in 0..10 {
                normaux[k] = r.get_u32(3 + k);
                critiques[k] = r.get_u32(13 + k);
            }
            t.impact.entry(r.get_u32(1)).or_insert((normaux, critiques));
        }
        (!t.swing.is_empty()).then_some(t)
    }

    /// Son du swing d'une arme de cette sous-classe.
    pub fn swing(&self, sous_classe: u32, critique: bool) -> Option<u32> {
        let taille = self.taille.get(&sous_classe).copied().unwrap_or(1);
        self.swing.get(&(taille, critique)).copied().filter(|&s| s != 0 && s != AUCUN)
    }

    /// Son d'impact d'une arme de cette sous-classe sur de la chair.
    pub fn impact(&self, sous_classe: u32, critique: bool) -> Option<u32> {
        let (normaux, critiques) = self.impact.get(&sous_classe)?;
        let id = if critique { critiques[0] } else { normaux[0] };
        (id != 0 && id != AUCUN).then_some(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dbc(champs: usize, lignes: &[Vec<u32>]) -> Vec<u8> {
        let mut o = Vec::new();
        o.extend_from_slice(b"WDBC");
        o.extend_from_slice(&(lignes.len() as u32).to_le_bytes());
        o.extend_from_slice(&(champs as u32).to_le_bytes());
        o.extend_from_slice(&((champs * 4) as u32).to_le_bytes());
        o.extend_from_slice(&1u32.to_le_bytes());
        for l in lignes {
            let mut l = l.clone();
            l.resize(champs, 0);
            for v in l {
                o.extend_from_slice(&v.to_le_bytes());
            }
        }
        o.push(0);
        o
    }

    fn tables() -> SonsDeMelee {
        let swing = dbc(4, &[vec![1, 0, 0, 233], vec![2, 0, 1, 234], vec![3, 1, 0, 235], vec![4, 1, 1, 236], vec![5, 2, 0, 237], vec![6, 2, 1, 238]]);
        // Classe 2 : sous-classe 1 (hache a deux mains) lourde, 13 (poing) legere.
        let mut hache2 = vec![0u32; 12]; hache2[0] = 2; hache2[1] = 1; hache2[9] = 2;
        let mut poing = vec![0u32; 12]; poing[0] = 2; poing[1] = 13; poing[9] = 0;
        let mut autre_classe = vec![0u32; 12]; autre_classe[0] = 4; autre_classe[1] = 1; autre_classe[9] = 2;
        let sc = dbc(12, &[hache2, poing, autre_classe]);
        let mut i1 = vec![0u32; 23]; i1[1] = 1; i1[3] = 157; i1[13] = 158;
        let mut i13 = vec![0u32; 23]; i13[1] = 13; i13[3] = 900; i13[13] = AUCUN;
        SonsDeMelee::depuis_dbc(&swing, &sc, &dbc(23, &[i1, i13])).unwrap()
    }

    /// TSK-730 : la taille du swing vient de la sous-classe (colonne 9 de
    /// `ItemSubClass`), le critique change le son.
    #[test]
    fn le_swing_suit_la_taille_de_l_arme() {
        let t = tables();
        assert_eq!(t.swing(1, false), Some(237), "hache a deux mains : lourde");
        assert_eq!(t.swing(1, true), Some(238));
        assert_eq!(t.swing(13, false), Some(233), "poing : leger");
        assert_eq!(t.swing(99, false), Some(235), "sous-classe inconnue : moyenne");
    }

    #[test]
    fn l_impact_suit_la_sous_classe_et_le_critique() {
        let t = tables();
        assert_eq!(t.impact(1, false), Some(157));
        assert_eq!(t.impact(1, true), Some(158));
        assert_eq!(t.impact(13, true), None, "0xFFFFFFFF = aucun son");
        assert_eq!(t.impact(7, false), None, "sous-classe absente");
    }

    #[test]
    fn des_tables_illisibles_ne_donnent_rien() {
        assert!(SonsDeMelee::depuis_dbc(b"x", b"x", b"x").is_none());
    }
}
