//! TSK-730 -- sons des sorts, pris dans les tables du client.
//!
//! Chaine mesuree sur Fireball, Frostbolt, Healing Touch, Lightning Bolt,
//! Shadow Bolt, Smite et Wrath :
//! `Spell.dbc` (champ 131) -> `SpellVisual` -> (colonne 11 : son du missile en
//! vol ; colonnes 1, 2, 3 : kits de precast, de lancement et d'impact) ->
//! `SpellVisualKit` colonne 15 (`SoundID`) -> `SoundEntries`.
//!
//! Un sort sans son dans ces tables reste silencieux, comme dans le client :
//! l'ancien choix d'un son par ecole de magie (noms devines) n'existe plus.

use std::collections::HashMap;

use bevy::prelude::*;
use quest3d_formats::dbc::DbcTable;

const AUCUN: u32 = 0xFFFF_FFFF;

/// Identifiants `SoundEntries` d'un visuel de sort (0 = pas de son).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SonsDuVisuel {
    /// Boucle jouee pendant le vol du missile.
    pub missile: u32,
    /// Debut de l'incantation.
    pub precast: u32,
    /// Lancement du sort.
    pub lancement: u32,
    /// Impact sur la cible.
    pub impact: u32,
}

#[derive(Resource, Default)]
pub struct SonsDesSorts {
    par_visuel: HashMap<u32, SonsDuVisuel>,
    /// TSK-984 lot C : kit (`SpellVisualKit`) -> (visuel, phase 0 precast, 1 lancement, 2 impact),
    /// pour retrouver le sort d'un `SMSG_PLAY_SPELL_VISUAL` / `SMSG_PLAY_SPELL_IMPACT`.
    par_kit: HashMap<u32, (u32, u8)>,
    /// TSK-1139 : visuel -> `AnimID` (colonne 2) de son kit de precast, l'animation tenue pendant l'incantation.
    anim_de_precast: HashMap<u32, u32>,
}

impl SonsDesSorts {
    /// `None` si `SpellVisual.dbc` ou `SpellVisualKit.dbc` est illisible.
    pub fn depuis_dbc(spell_visual: &[u8], spell_visual_kit: &[u8]) -> Option<Self> {
        let sv = DbcTable::parse(spell_visual).ok()?;
        let kits = DbcTable::parse(spell_visual_kit).ok()?;
        // Champ 15 du kit : `SoundID`.
        let son_du_kit = |kit: u32| -> u32 {
            if kit == 0 || kit == AUCUN {
                return 0;
            }
            match kits.get_row(kit) {
                Some(r) if kits.field_count > 15 => r.get_u32(15).replace_aucun(),
                _ => 0,
            }
        };
        let mut t = Self::default();
        for i in 0..sv.record_count {
            let Some(r) = sv.get_row_by_index(i) else { continue };
            if sv.field_count <= 11 {
                break;
            }
            let sons = SonsDuVisuel {
                missile: r.get_u32(11).replace_aucun(),
                precast: son_du_kit(r.get_u32(1)),
                lancement: son_du_kit(r.get_u32(2)),
                impact: son_du_kit(r.get_u32(3)),
            };
            if sons != SonsDuVisuel::default() {
                t.par_visuel.insert(r.get_u32(0), sons);
            }
            if let Some(anim) = kits.get_row(r.get_u32(1).replace_aucun()).map(|k| k.get_u32(2).replace_aucun()).filter(|a| *a != 0) {
                t.anim_de_precast.insert(r.get_u32(0), anim);
            }
            for (phase, colonne) in [(0u8, 1usize), (1, 2), (2, 3)] {
                let kit = r.get_u32(colonne).replace_aucun();
                if kit != 0 {
                    t.par_kit.entry(kit).or_insert((r.get_u32(0), phase));
                }
            }
        }
        Some(t)
    }

    /// Le visuel et la phase (0 precast, 1 lancement, 2 impact) d'un kit, `None` si inconnu.
    pub fn visuel_du_kit(&self, kit: u32) -> Option<(u32, u8)> {
        self.par_kit.get(&kit).copied()
    }

    pub fn anim_de_precast(&self, visuel: u32) -> Option<u32> {
        self.anim_de_precast.get(&visuel).copied()
    }

    pub fn du_visuel(&self, visuel: u32) -> Option<SonsDuVisuel> {
        self.par_visuel.get(&visuel).copied()
    }
}

trait RemplaceAucun {
    fn replace_aucun(self) -> u32;
}
impl RemplaceAucun for u32 {
    /// `0xFFFFFFFF` est l'absence de valeur dans ces tables.
    fn replace_aucun(self) -> u32 {
        if self == AUCUN { 0 } else { self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// DBC minimal : `champs` u32 par enregistrement.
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

    /// Visuel 100 : kits 10 (precast), 11 (lancement), 12 (impact), missile 4000.
    fn tables() -> SonsDesSorts {
        let mut visuel = vec![0u32; 12];
        visuel[0] = 100;
        visuel[1] = 10;
        visuel[2] = 11;
        visuel[3] = 12;
        visuel[11] = 4000;
        let sv = dbc(12, &[visuel]);
        let mut k10 = vec![0u32; 16]; k10[0] = 10; k10[15] = 5001;
        let mut k11 = vec![0u32; 16]; k11[0] = 11; k11[15] = 5002;
        let mut k12 = vec![0u32; 16]; k12[0] = 12; k12[15] = AUCUN;
        let sk = dbc(16, &[k10, k11, k12]);
        SonsDesSorts::depuis_dbc(&sv, &sk).unwrap()
    }

    /// TSK-730 : les quatre sons d'un visuel viennent de la colonne 11 du visuel
    /// et du champ 15 de chaque kit ; `0xFFFFFFFF` compte pour « aucun ».
    #[test]
    fn les_sons_du_visuel_suivent_les_kits() {
        let t = tables();
        assert_eq!(
            t.du_visuel(100),
            Some(SonsDuVisuel { missile: 4000, precast: 5001, lancement: 5002, impact: 0 })
        );
        assert_eq!(t.du_visuel(999), None, "visuel inconnu");
    }

    #[test]
    fn des_tables_illisibles_ne_donnent_rien() {
        assert!(SonsDesSorts::depuis_dbc(b"vide", b"vide").is_none());
    }

    /// TSK-1139 : Portail : Dalaran (visuel 23585) se tient en `ReadySpellOmni` (52), Boule de feu (23465) en
    /// `ReadySpellDirected` (51), d'apres le kit de precast du client (`SpellVisualKit` colonne 2).
    #[test]
    fn tsk1139_l_animation_de_precast_vient_du_kit() {
        let mut v1 = vec![0u32; 12];
        v1[0] = 23585;
        v1[1] = 23978;
        let mut v2 = vec![0u32; 12];
        v2[0] = 23465;
        v2[1] = 23442;
        let sv = dbc(12, &[v1, v2]);
        let kits = dbc(38, &[vec![23978, u32::MAX, 52], vec![23442, u32::MAX, 51]]);
        let t = SonsDesSorts::depuis_dbc(&sv, &kits).unwrap();
        assert_eq!((t.anim_de_precast(23585), t.anim_de_precast(23465), t.anim_de_precast(1)), (Some(52), Some(51), None));
    }
}
