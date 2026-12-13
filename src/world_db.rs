//! TSK-287 — Base de données SQLite locale embarquée & synchronisation dynamique des quêtes / templates.
//!
//! Remplace le chargement monolithique de gros fichiers JSON (quest_templates.json, item_templates.json)
//! par une base de données relationnelle locale B-Tree ultra-rapide (rusqlite embarqué sans serveur).
//! Gère la persistance à chaud de toutes les quêtes et objets reçus du serveur en direct.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use bevy::prelude::*;
use rusqlite::{params, Connection, OptionalExtension};

use crate::net_entities::{ItemInfo, QuestText};

/// DTO (Data Transfer Object) représentant une quête sérialisée en base de données locale
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct QuestTemplateDto {
    pub id: u32,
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

impl From<QuestTemplateDto> for QuestText {
    fn from(dto: QuestTemplateDto) -> Self {
        Self {
            title: dto.title,
            details: dto.details,
            objectives: dto.objectives,
            objective_texts: dto.objective_texts,
            required_items: dto.required_items,
            reward_items: dto.reward_items,
            reward_choice_items: dto.reward_choice_items,
            reward_money: dto.reward_money,
            reward_xp: dto.reward_xp,
        }
    }
}

impl From<(u32, &QuestText)> for QuestTemplateDto {
    fn from((id, q): (u32, &QuestText)) -> Self {
        Self {
            id,
            title: q.title.clone(),
            details: q.details.clone(),
            objectives: q.objectives.clone(),
            objective_texts: q.objective_texts.clone(),
            required_items: q.required_items.clone(),
            reward_items: q.reward_items.clone(),
            reward_choice_items: q.reward_choice_items.clone(),
            reward_money: q.reward_money,
            reward_xp: q.reward_xp,
        }
    }
}

/// DTO (Data Transfer Object) représentant un objet (Item) sérialisé en base de données locale
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ItemTemplateDto {
    pub id: u32,
    pub name: String,
    pub quality: u8,
    pub class: u32,
    pub subclass: u32,
    pub inventory_type: u32,
    pub display_id: u32,
}

impl From<ItemTemplateDto> for ItemInfo {
    fn from(dto: ItemTemplateDto) -> Self {
        Self {
            name: dto.name,
            quality: dto.quality,
            class: dto.class,
            subclass: dto.subclass,
            inventory_type: dto.inventory_type,
            display_id: dto.display_id,
            // TSK-632 : la base locale ne stocke pas encore la suite du
            // modele (niveau, caracteristiques, durabilite). Elle ne sert
            // qu'aux display ids ; ce qui manque reste `None`.
            ..Default::default()
        }
    }
}

impl From<(u32, &ItemInfo)> for ItemTemplateDto {
    fn from((id, it): (u32, &ItemInfo)) -> Self {
        Self {
            id,
            name: it.name.clone(),
            quality: it.quality,
            class: it.class,
            subclass: it.subclass,
            inventory_type: it.inventory_type,
            display_id: it.display_id,
        }
    }
}

/// Ressource globale Bevy enveloppant la connexion SQLite locale
#[derive(Resource, Clone)]
pub struct WorldDatabase {
    conn: Arc<Mutex<Connection>>,
    db_path: PathBuf,
}

/// TSK-1117 : une base deja presente (`assets/...`) sert toujours ; sinon la base va dans le cache
/// de l'utilisateur, pas dans les sources (un clone neuf ecrivait `assets/world_cache.db`).
fn chemin_de_la_base(candidats: &[PathBuf], existe: impl Fn(&std::path::Path) -> bool, cache: &std::path::Path) -> PathBuf {
    candidats.iter().find(|p| existe(p)).cloned().unwrap_or_else(|| cache.join("world_cache.db"))
}

impl WorldDatabase {
    /// Ouvre ou crée la base SQLite locale (par défaut `assets/data/world_cache.db` ou `world_cache.db`)
    pub fn open_or_create() -> Self {
        let candidates = [
            PathBuf::from("assets/data/world_cache.db"),
            PathBuf::from("assets/world_cache.db"),
            PathBuf::from("./world_cache.db"),
        ];

        let db_path = chemin_de_la_base(&candidates, |p| p.existe(), &crate::zero_extraction::dossier_de_cache());

        if let Some(parent) = db_path.parent() {
            let _ = quest3d_plateforme::fs::create_dir_all(parent);
        }

        let is_new = !db_path.existe();
        let conn = Connection::open(&db_path).unwrap_or_else(|e| {
            warn!("WorldDatabase: Impossible d'ouvrir {}, bascule en mémoire : {e}", db_path.display());
            Connection::open_in_memory().expect("SQLite in-memory fallback failed")
        });

        // Activation du mode WAL pour des performances maximales
        let _ = conn.execute_batch("
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA temp_store = MEMORY;
        ");

        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
            db_path,
        };

        db.initialize_schema();

        if is_new || db.is_table_empty("quest_template") {
            db.seed_from_json_fallbacks();
        }

        info!("WorldDatabase: Base SQLite opérationnelle sur {}", db.db_path.display());
        db
    }

    /// Initialise les tables et index SQLite si inexistants
    fn initialize_schema(&self) {
        let Ok(conn) = self.conn.lock() else { return; };

        let schema = "
            CREATE TABLE IF NOT EXISTS quest_template (
                id INTEGER PRIMARY KEY,
                title TEXT NOT NULL,
                details TEXT,
                objectives TEXT,
                objective_texts TEXT,
                required_items TEXT,
                reward_items TEXT,
                reward_choice_items TEXT,
                reward_money INTEGER DEFAULT 0,
                reward_xp INTEGER DEFAULT 0,
                updated_at INTEGER DEFAULT (strftime('%s', 'now'))
            );
            CREATE INDEX IF NOT EXISTS idx_quest_title ON quest_template(title);

            CREATE TABLE IF NOT EXISTS item_template (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                quality INTEGER DEFAULT 1,
                class INTEGER DEFAULT 0,
                subclass INTEGER DEFAULT 0,
                inventory_type INTEGER DEFAULT 0,
                display_id INTEGER DEFAULT 0,
                updated_at INTEGER DEFAULT (strftime('%s', 'now'))
            );
            CREATE INDEX IF NOT EXISTS idx_item_name ON item_template(name);

            CREATE TABLE IF NOT EXISTS creature_template (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                subname TEXT,
                display_id1 INTEGER DEFAULT 0,
                model_data_id INTEGER DEFAULT 0,
                updated_at INTEGER DEFAULT (strftime('%s', 'now'))
            );
        ";

        if let Err(e) = conn.execute_batch(schema) {
            error!("WorldDatabase: Échec de l'initialisation du schéma SQLite : {e}");
        }
    }

    /// Vérifie si une table est vide
    pub fn is_table_empty(&self, table: &str) -> bool {
        let Ok(conn) = self.conn.lock() else { return true; };
        let query = format!("SELECT COUNT(*) FROM {table}");
        let count: i64 = conn.query_row(&query, [], |r| r.get(0)).unwrap_or(0);
        count == 0
    }

    /// Pré-remplit la base SQLite depuis les fichiers JSON existants si présents (migration unique frame-0)
    fn seed_from_json_fallbacks(&self) {
        // 1. Quêtes
        let quest_candidates = ["assets/quest_templates.json", "quest_templates.json"];
        for path in &quest_candidates {
            if let Ok(content) = quest3d_plateforme::fs::read_to_string(path) {
                #[derive(serde::Deserialize)]
                struct RawQuest {
                    title: String,
                    details: String,
                    objectives: String,
                    #[serde(default)]
                    objective_texts: Vec<String>,
                    #[serde(default)]
                    required_items: Vec<(u32, u32)>,
                    #[serde(default)]
                    reward_items: Vec<(u32, u32)>,
                    #[serde(default)]
                    reward_choice_items: Vec<(u32, u32)>,
                    #[serde(default)]
                    reward_money: u32,
                    #[serde(default)]
                    reward_xp: u32,
                }
                if let Ok(map) = serde_json::from_str::<std::collections::HashMap<u32, RawQuest>>(&content) {
                    info!("WorldDatabase: Migration de {} quêtes depuis {path} vers SQLite...", map.len());
                    let Ok(mut conn) = self.conn.lock() else { break; };
                    let tx = match conn.transaction() {
                        Ok(tx) => tx,
                        Err(_) => break,
                    };
                    for (id, q) in map {
                        let obj_txts = serde_json::to_string(&q.objective_texts).unwrap_or_default();
                        let req_items = serde_json::to_string(&q.required_items).unwrap_or_default();
                        let rew_items = serde_json::to_string(&q.reward_items).unwrap_or_default();
                        let rew_choice = serde_json::to_string(&q.reward_choice_items).unwrap_or_default();

                        let _ = tx.execute(
                            "INSERT OR REPLACE INTO quest_template (
                                id, title, details, objectives, objective_texts,
                                required_items, reward_items, reward_choice_items,
                                reward_money, reward_xp
                            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                            params![
                                id,
                                q.title,
                                q.details,
                                q.objectives,
                                obj_txts,
                                req_items,
                                rew_items,
                                rew_choice,
                                q.reward_money,
                                q.reward_xp
                            ],
                        );
                    }
                    let _ = tx.commit();
                    info!("WorldDatabase: Quêtes migrées avec succès dans SQLite.");
                    break;
                }
            }
        }

        // 2. Items
        let item_candidates = ["assets/item_templates.json", "item_templates.json"];
        for path in &item_candidates {
            if let Ok(content) = quest3d_plateforme::fs::read_to_string(path) {
                #[derive(serde::Deserialize)]
                struct RawItem {
                    name: String,
                    #[serde(default = "default_one")]
                    quality: u8,
                    #[serde(default)]
                    class: u32,
                    #[serde(default)]
                    subclass: u32,
                    #[serde(default)]
                    inventory_type: u32,
                    #[serde(default)]
                    display_id: u32,
                }
                fn default_one() -> u8 { 1 }

                if let Ok(map) = serde_json::from_str::<std::collections::HashMap<u32, RawItem>>(&content) {
                    info!("WorldDatabase: Migration de {} objets depuis {path} vers SQLite...", map.len());
                    let Ok(mut conn) = self.conn.lock() else { break; };
                    let tx = match conn.transaction() {
                        Ok(tx) => tx,
                        Err(_) => break,
                    };
                    for (id, it) in map {
                        let _ = tx.execute(
                            "INSERT OR REPLACE INTO item_template (
                                id, name, quality, class, subclass, inventory_type, display_id
                            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                            params![id, it.name, it.quality, it.class, it.subclass, it.inventory_type, it.display_id],
                        );
                    }
                    let _ = tx.commit();
                    info!("WorldDatabase: Objets migrés avec succès dans SQLite.");
                    break;
                }
            }
        }
    }

    /// Enregistre ou met à jour une quête à chaud dans la base SQLite locale
    pub fn save_quest(&self, quest_id: u32, quest: &QuestText) {
        let Ok(conn) = self.conn.lock() else { return; };

        let obj_txts = serde_json::to_string(&quest.objective_texts).unwrap_or_default();
        let req_items = serde_json::to_string(&quest.required_items).unwrap_or_default();
        let rew_items = serde_json::to_string(&quest.reward_items).unwrap_or_default();
        let rew_choice = serde_json::to_string(&quest.reward_choice_items).unwrap_or_default();

        let _ = conn.execute(
            "INSERT OR REPLACE INTO quest_template (
                id, title, details, objectives, objective_texts,
                required_items, reward_items, reward_choice_items,
                reward_money, reward_xp, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, strftime('%s', 'now'))",
            params![
                quest_id,
                quest.title,
                quest.details,
                quest.objectives,
                obj_txts,
                req_items,
                rew_items,
                rew_choice,
                quest.reward_money,
                quest.reward_xp
            ],
        );
    }

    /// Récupère un objet par son identifiant unique
    pub fn get_item(&self, item_id: u32) -> Option<ItemInfo> {
        let Ok(conn) = self.conn.lock() else { return None; };

        conn.query_row(
            "SELECT name, quality, class, subclass, inventory_type, display_id FROM item_template WHERE id = ?1",
            params![item_id],
            |row| {
                Ok(ItemInfo {
                    name: row.get(0)?,
                    quality: row.get(1).unwrap_or(1),
                    class: row.get(2).unwrap_or(0),
                    subclass: row.get(3).unwrap_or(0),
                    inventory_type: row.get(4).unwrap_or(0),
                    display_id: row.get(5).unwrap_or(0),
                    ..Default::default()
                })
            },
        ).optional().ok().flatten()
    }

    /// Enregistre ou met à jour un objet à chaud dans la base SQLite locale
    pub fn save_item(&self, item_id: u32, item: &ItemInfo) {
        let Ok(conn) = self.conn.lock() else { return; };

        let _ = conn.execute(
            "INSERT OR REPLACE INTO item_template (
                id, name, quality, class, subclass, inventory_type, display_id, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, strftime('%s', 'now'))",
            params![item_id, item.name, item.quality, item.class, item.subclass, item.inventory_type, item.display_id],
        );
    }
}

#[cfg(test)]
mod tests_chemin_de_la_base {
    use super::*;

    #[test]
    fn la_base_va_dans_le_cache_sauf_si_elle_existe_deja() {
        let candidats = [PathBuf::from("assets/data/world_cache.db"), PathBuf::from("assets/world_cache.db")];
        let cache = std::path::Path::new("/cache/quest3d");
        assert_eq!(chemin_de_la_base(&candidats, |_| false, cache), cache.join("world_cache.db"));
        assert_eq!(chemin_de_la_base(&candidats, |p| p.ends_with("assets/world_cache.db"), cache), candidats[1]);
    }
}
