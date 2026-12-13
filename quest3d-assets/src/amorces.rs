//! TSK-1009 etape 6 -- les amorces : `creature_entry_to_name.json`, `creature_entry_to_display.json`,
//! `quest_templates.json` et `item_templates.json`. Le client s'en passe (il interroge le serveur et
//! met ses reponses en cache dans `world_cache.db`) ; elles lui donnent seulement des noms, des
//! modeles et des textes de quete des la premiere image. Elles se produisent depuis une base
//! AzerothCore importee par `scripts/importer_acore.py` (`--world-db`, repetable), sinon depuis
//! les bases de zone du depot (`tests_data/acore/*.sqlite`). Plusieurs bases : la premiere qui
//! connait une entree l'emporte. Une table absente laisse son fichier de cote.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde::Serialize;

/// Une quete, au format lu par `net_entities::QuestTitles` et `world_db`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Quete {
    pub title: String,
    pub details: String,
    pub objectives: String,
    pub objective_texts: Vec<String>,
    pub required_items: Vec<(u32, u32)>,
    pub reward_items: Vec<(u32, u32)>,
    pub reward_choice_items: Vec<(u32, u32)>,
    pub reward_money: u32,
    pub reward_xp: u32,
}

/// Un objet, au format lu par `net_entities::NameCache`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Objet {
    pub entry: u32,
    pub class: u32,
    pub subclass: u32,
    pub name: String,
    pub quality: u8,
    pub display_id: u32,
    pub inventory_type: u32,
}

/// Les amorces reunies.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Amorces {
    pub noms: BTreeMap<u32, String>,
    pub modeles: BTreeMap<u32, u32>,
    pub quetes: BTreeMap<u32, Quete>,
    pub objets: BTreeMap<u32, Objet>,
}

/// Les bases de zone du depot, a defaut de `--world-db`.
pub fn bases_par_defaut(racine: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = quest3d_plateforme::fs::read_dir(racine.join("tests_data").join("acore"))
        .map(|d| d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "sqlite")).collect())
        .unwrap_or_default();
    v.sort();
    v
}

fn a_la_table(c: &Connection, t: &str) -> bool {
    c.query_row("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1", [t], |_| Ok(())).is_ok()
}

fn texte(r: &rusqlite::Row<'_>, i: usize) -> String {
    r.get::<_, Option<String>>(i).ok().flatten().unwrap_or_default()
}
fn entier(r: &rusqlite::Row<'_>, i: usize) -> i64 {
    r.get::<_, Option<i64>>(i).ok().flatten().unwrap_or(0)
}
fn paires(r: &rusqlite::Row<'_>, debut: usize, n: usize) -> Vec<(u32, u32)> {
    (0..n).map(|k| (entier(r, debut + 2 * k), entier(r, debut + 2 * k + 1))).filter(|(id, _)| *id > 0).map(|(id, q)| (id as u32, q.max(0) as u32)).collect()
}

impl Amorces {
    /// Ajoute ce qu'une base connait et que les precedentes n'avaient pas.
    pub fn lire(&mut self, base: &Path) -> Result<(), String> {
        let c = Connection::open_with_flags(base, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| format!("{} : {e}", base.display()))?;
        let err = |e: rusqlite::Error| format!("{} : {e}", base.display());
        if a_la_table(&c, "creature_template") {
            let mut q = c.prepare("SELECT entry, name FROM creature_template").map_err(err)?;
            for l in q.query_map([], |r| Ok((entier(r, 0) as u32, texte(r, 1)))).map_err(err)?.flatten() {
                if !l.1.is_empty() {
                    self.noms.entry(l.0).or_insert(l.1);
                }
            }
        }
        if a_la_table(&c, "creature_template_model") {
            let mut q = c.prepare("SELECT CreatureID, CreatureDisplayID FROM creature_template_model ORDER BY CreatureID, Idx").map_err(err)?;
            for (e, d) in q.query_map([], |r| Ok((entier(r, 0) as u32, entier(r, 1) as u32))).map_err(err)?.flatten() {
                if d > 0 {
                    self.modeles.entry(e).or_insert(d);
                }
            }
        }
        if a_la_table(&c, "quest_template") {
            let mut q = c
                .prepare(
                    "SELECT ID, LogTitle, QuestDescription, LogDescription, ObjectiveText1, ObjectiveText2, ObjectiveText3, ObjectiveText4, \
                     RequiredItemId1, RequiredItemCount1, RequiredItemId2, RequiredItemCount2, RequiredItemId3, RequiredItemCount3, \
                     RequiredItemId4, RequiredItemCount4, RequiredItemId5, RequiredItemCount5, RequiredItemId6, RequiredItemCount6, \
                     RewardItem1, RewardAmount1, RewardItem2, RewardAmount2, RewardItem3, RewardAmount3, RewardItem4, RewardAmount4, \
                     RewardChoiceItemID1, RewardChoiceItemQuantity1, RewardChoiceItemID2, RewardChoiceItemQuantity2, \
                     RewardChoiceItemID3, RewardChoiceItemQuantity3, RewardChoiceItemID4, RewardChoiceItemQuantity4, \
                     RewardChoiceItemID5, RewardChoiceItemQuantity5, RewardChoiceItemID6, RewardChoiceItemQuantity6, RewardMoney FROM quest_template",
                )
                .map_err(err)?;
            let lignes = q.query_map([], |r| {
                Ok((
                    entier(r, 0) as u32,
                    Quete {
                        title: texte(r, 1),
                        details: texte(r, 2),
                        objectives: texte(r, 3),
                        objective_texts: (4..8).map(|i| texte(r, i)).collect(),
                        required_items: paires(r, 8, 6),
                        reward_items: paires(r, 20, 4),
                        reward_choice_items: paires(r, 28, 6),
                        reward_money: entier(r, 40).max(0) as u32,
                        reward_xp: 0,
                    },
                ))
            });
            for (id, quete) in lignes.map_err(err)?.flatten() {
                if !quete.title.is_empty() {
                    self.quetes.entry(id).or_insert(quete);
                }
            }
        }
        if a_la_table(&c, "item_template") {
            let mut q = c.prepare("SELECT entry, class, subclass, name, Quality, displayid, InventoryType FROM item_template").map_err(err)?;
            let lignes = q.query_map([], |r| {
                Ok(Objet {
                    entry: entier(r, 0) as u32,
                    class: entier(r, 1) as u32,
                    subclass: entier(r, 2) as u32,
                    name: texte(r, 3),
                    quality: entier(r, 4) as u8,
                    display_id: entier(r, 5) as u32,
                    inventory_type: entier(r, 6) as u32,
                })
            });
            for o in lignes.map_err(err)?.flatten() {
                if !o.name.is_empty() {
                    self.objets.entry(o.entry).or_insert(o);
                }
            }
        }
        Ok(())
    }

    /// Ecrit les fichiers non vides dans `sortie` ; rend leurs noms.
    pub fn ecrire(&self, sortie: &Path) -> Result<Vec<&'static str>, String> {
        quest3d_plateforme::fs::create_dir_all(sortie).map_err(|e| e.to_string())?;
        let mut ecrits = Vec::new();
        let mut poser = |nom: &'static str, vide: bool, json: Result<Vec<u8>, serde_json::Error>| -> Result<(), String> {
            if vide {
                return Ok(());
            }
            quest3d_plateforme::fs::write(sortie.join(nom), json.map_err(|e| e.to_string())?).map_err(|e| format!("{nom} : {e}"))?;
            ecrits.push(nom);
            Ok(())
        };
        poser("creature_entry_to_name.json", self.noms.is_empty(), serde_json::to_vec(&self.noms))?;
        poser("creature_entry_to_display.json", self.modeles.is_empty(), serde_json::to_vec(&self.modeles))?;
        poser("quest_templates.json", self.quetes.is_empty(), serde_json::to_vec(&self.quetes))?;
        poser("item_templates.json", self.objets.is_empty(), serde_json::to_vec(&self.objets))?;
        Ok(ecrits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_bases_du_depot_donnent_noms_modeles_et_quetes() {
        let racine = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let bases = bases_par_defaut(&racine);
        assert!(bases.iter().any(|b| b.ends_with("elwynn.sqlite")), "{bases:?}");
        let mut a = Amorces::default();
        for b in &bases {
            a.lire(b).unwrap();
        }
        assert_eq!(a.noms.get(&6).map(String::as_str), Some("Kobold Vermin"));
        assert!(a.modeles.contains_key(&6));
        let q = a.quetes.values().next().unwrap();
        assert!(!q.title.is_empty() && q.objective_texts.len() == 4);
        let d = quest3d_plateforme::env::temp_dir().join(format!("quest3d-assets-amorces-{}", std::process::id()));
        let ecrits = a.ecrire(&d).unwrap();
        // durotar.sqlite porte `item_template` depuis TSK-1046 (base refaite), elwynn non.
        assert!(ecrits.contains(&"quest_templates.json") && ecrits.contains(&"item_templates.json"), "{ecrits:?}");
        // Les fichiers se relisent au format du client.
        let noms: std::collections::HashMap<u32, String> = serde_json::from_slice(&quest3d_plateforme::fs::read(d.join("creature_entry_to_name.json")).unwrap()).unwrap();
        assert_eq!(noms[&6], "Kobold Vermin");
        let quetes: serde_json::Value = serde_json::from_slice(&quest3d_plateforme::fs::read(d.join("quest_templates.json")).unwrap()).unwrap();
        assert!(quetes.as_object().unwrap().values().all(|q| q["title"].is_string() && q["required_items"].is_array()));
        let _ = quest3d_plateforme::fs::remove_dir_all(d);
    }
}
