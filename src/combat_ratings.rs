//! TSK-619 -- lecture de `gtCombatRatings.dbc` pour la fiche de personnage.
//!
//! Le fichier ne porte qu'une colonne de flottants : la cote a depenser pour
//! valoir un point de pourcentage, pour chacune des 32 cotes et chacun des
//! 100 niveaux, a plat. Tout le travail est donc de verifier la forme et de
//! refuser une table qui ne l'a pas -- une table mal decoupee rendrait des
//! pourcentages plausibles et faux.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::sync::Arc;

use bevy::prelude::*;
use quest3d_lua::CombatRatingRatios;
use quest3d_formats::dbc::DbcTable;
use quest3d_mpq::MpqSet;

/// La table de conversion, telle que le reste du client la voit. Absente de
/// l'ECS quand le fichier n'a pas pu etre lu : les ponts Lua rendent alors
/// zero, et le journal le dit.
#[derive(Resource)]
pub struct CombatRatingTable(pub Arc<CombatRatingRatios>);

impl CombatRatingTable {
    pub fn load(mpq_set: &MpqSet) -> Option<Self> {
        let chemin = r"DBFilesClient\gtCombatRatings.dbc";
        let Some(bytes) = mpq_set.read(chemin) else {
            warn!("combat_ratings: {chemin} introuvable dans les MPQ montes");
            return None;
        };
        let table = match DbcTable::parse(&bytes) {
            Ok(table) => table,
            Err(err) => {
                warn!("combat_ratings: echec du parsing de {chemin} : {err}");
                return None;
            }
        };
        if table.field_count != 1 {
            warn!(
                "combat_ratings: {chemin} porte {} champs, un seul est attendu",
                table.field_count
            );
            return None;
        }
        let ratios: Vec<f32> = (0..table.record_count)
            .filter_map(|i| table.get_row_by_index(i))
            .map(|row| row.get_f32(0))
            .collect();
        match CombatRatingRatios::depuis_valeurs(ratios) {
            Ok(ratios) => {
                info!(
                    "combat_ratings: {} lignes lues depuis {chemin}",
                    table.record_count
                );
                Some(Self(Arc::new(ratios)))
            }
            Err(err) => {
                warn!("combat_ratings: {err}");
                None
            }
        }
    }
}

/// TSK-619 -- tables `gtChanceToMeleeCrit*`, `gtChanceToSpellCrit*` et `gtOCTClassCombatRatingScalar`.
#[derive(Resource)]
pub struct TablesDeConversionRes(pub Arc<quest3d_lua::conversions::TablesDeConversion>);

impl TablesDeConversionRes {
    /// `None` si une des cinq tables manque ou n'a pas la forme attendue : une table de travers
    /// rendrait des pourcentages plausibles et faux.
    pub fn load(mpq_set: &MpqSet) -> Option<Self> {
        use quest3d_lua::conversions::{TablesDeConversion, CLASSES, NIVEAUX};
        let lire = |nom: &str, lignes: usize| -> Option<Vec<f32>> {
            let chemin = format!(r"DBFilesClient\{nom}.dbc");
            let table = mpq_set.read(&chemin).and_then(|o| DbcTable::parse(&o).ok());
            let Some(table) = table.filter(|t| t.field_count == 1 && t.record_count == lignes) else {
                warn!("combat_ratings: {chemin} absente ou d'une autre forme ({lignes} lignes d'un flottant attendues)");
                return None;
            };
            Some((0..table.record_count).filter_map(|i| table.get_row_by_index(i)).map(|r| r.get_f32(0)).collect())
        };
        let crit_melee = lire("gtChanceToMeleeCrit", CLASSES * NIVEAUX)?;
        let crit_melee_base = lire("gtChanceToMeleeCritBase", CLASSES)?;
        let crit_sort = lire("gtChanceToSpellCrit", CLASSES * NIVEAUX)?;
        let crit_sort_base = lire("gtChanceToSpellCritBase", CLASSES)?;
        // Celle-ci porte un identifiant puis le flottant (AC : format « df »).
        let chemin = r"DBFilesClient\gtOCTClassCombatRatingScalar.dbc";
        let scalaires: std::collections::HashMap<u32, f32> = match mpq_set.read(chemin).and_then(|o| DbcTable::parse(&o).ok()) {
            Some(t) if t.field_count == 2 => (0..t.record_count)
                .filter_map(|i| t.get_row_by_index(i))
                .map(|r| (r.get_u32(0), r.get_f32(1)))
                .collect(),
            _ => {
                warn!("combat_ratings: {chemin} absente ou d'une autre forme : multiplicateurs de classe a 1");
                Default::default()
            }
        };
        info!("combat_ratings: tables de critique et {} multiplicateurs de classe lus", scalaires.len());
        Some(Self(Arc::new(TablesDeConversion { crit_melee, crit_melee_base, crit_sort, crit_sort_base, scalaires })))
    }
}

/// TSK-619 : les tables du client reel, comparees aux constantes publiees de 3.3.5a. Muet sans client.
#[cfg(test)]
mod tsk619_tables_de_critique_du_client {
    use super::*;

    #[test]
    fn les_tables_du_client_rendent_les_valeurs_publiees() {
        let Some(client_dir) = crate::world_source::resolve_mpq_client_dir() else { return };
        let extra: Vec<_> = ["enUS", "frFR"].iter().map(|l| client_dir.join(l)).filter(|p| p.is_dir()).collect();
        let extra_refs: Vec<&std::path::Path> = extra.iter().map(|p| p.as_path()).collect();
        let Ok(mpq) = MpqSet::open(&client_dir, &extra_refs) else { return };
        let t = TablesDeConversionRes::load(&mpq).expect("tables gtChanceTo*Crit* du client").0;
        // Voleur 80 : 83,33 d'agilite pour 1 % de critique (constante publiee 3.3.5a) ; base -0,295 %.
        let un_pour_cent = t.critique_de_l_agilite(4, 80, 83.33).unwrap() - t.critique_de_l_agilite(4, 80, 0.0).unwrap();
        assert!((un_pour_cent - 1.0).abs() < 0.01, "voleur 80 : {un_pour_cent} % pour 83,33 d'agilite");
        // Mage 80 : 166,67 d'intelligence pour 1 % de critique des sorts.
        let sort = t.critique_de_l_intelligence(8, 80, 166.67).unwrap() - t.critique_de_l_intelligence(8, 80, 0.0).unwrap();
        assert!((sort - 1.0).abs() < 0.01, "mage 80 : {sort} %");
        // Hybrides : 30 % de hate de melee en plus (cote 18 = CR_HASTE_MELEE) pour chaman, paladin,
        // chevalier de la mort et druide ; 1 pour le guerrier.
        for classe in [2u8, 6, 7, 11] {
            assert!((t.scalaire(classe, 18) - 1.3).abs() < 1e-3, "classe {classe} : {}", t.scalaire(classe, 18));
        }
        assert!((t.scalaire(1, 18) - 1.0).abs() < 1e-3);
        assert!(!t.scalaires.is_empty());
    }
}

/// TSK-542 -- les textures de fond des emplacements d'equipement existent-elles ?
///
/// La table de `quest3d-lua` ne peut pas se valider seule : un test qui la relit
/// ne prouve que sa propre coherence. Ici on demande les fichiers a l'archive du
/// client, qui n'a rien a voir avec nous. Le test se tait si aucun client n'est
/// monte, comme les autres tests adosses aux MPQ.
#[cfg(test)]
mod tsk542_les_textures_demandees_existent_dans_le_client {
    #[test]
    fn chaque_emplacement_demande_une_texture_presente_dans_l_archive() {
        let Some(client_dir) = crate::world_source::resolve_mpq_client_dir() else {
            return;
        };
        let extra_dirs: Vec<_> = ["enUS", "frFR", "deDE", "esES", "ruRU"]
            .iter()
            .map(|loc| client_dir.join(loc))
            .filter(|d| d.is_dir())
            .collect();
        let Ok(mpq) = quest3d_mpq::MpqSet::open(&client_dir, &extra_dirs) else {
            return;
        };

        let mut absentes = Vec::new();
        for (cle, _, texture) in quest3d_lua::api::item::EMPLACEMENTS_DINVENTAIRE {
            let present = mpq.read(&format!("{texture}.blp")).is_some() || mpq.read(texture).is_some();
            if !present {
                absentes.push(format!("{cle} -> {texture}"));
            }
        }
        assert!(
            absentes.is_empty(),
            "des emplacements demandent une texture que le client n'a pas : {absentes:#?}"
        );
    }
}
