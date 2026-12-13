//! TSK-1100 : listfile communautaire (chemin -> FileDataID). Une racine CASC
//! récente (8.2+, dont WoW Forever) ne porte plus les hachages de noms : un
//! chemin ne se résout qu'avec cette table externe. Format : une ligne
//! `id;chemin`, chemin insensible à la casse, séparateur `/` ou `\`.

use std::collections::HashMap;
use std::path::Path;

/// Variable d'environnement qui désigne le fichier listfile à charger.
pub const LISTFILE_ENV: &str = "QUEST3D_CASC_LISTFILE";

#[derive(Default)]
pub struct Listfile {
    by_path: HashMap<String, u32>,
}

/// Clé de recherche : minuscules, séparateur `/`.
pub fn normalize_path(path: &str) -> String {
    path.trim().replace('\\', "/").to_lowercase()
}

impl Listfile {
    /// Lit le texte d'une listfile ; les lignes vides ou mal formées sont
    /// ignorées. Pour un chemin en double, la première ligne gagne.
    pub fn parse(content: &str) -> Self {
        let mut by_path = HashMap::new();
        for line in content.lines() {
            let Some((id, path)) = line.split_once(';') else {
                continue;
            };
            let Ok(id) = id.trim().parse::<u32>() else {
                continue;
            };
            let path = normalize_path(path);
            if !path.is_empty() {
                by_path.entry(path).or_insert(id);
            }
        }
        Self { by_path }
    }

    pub fn load(path: &Path) -> std::io::Result<Self> {
        Ok(Self::parse(&std::fs::read_to_string(path)?))
    }

    pub fn file_data_id(&self, path: &str) -> Option<u32> {
        self.by_path.get(&normalize_path(path)).copied()
    }

    pub fn len(&self) -> usize {
        self.by_path.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_path.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listfile_insensible_a_la_casse_et_aux_separateurs() {
        let lf = Listfile::parse(
            "1349477;dbfilesclient/map.db2\n\
             123;World/Maps/Azeroth/Azeroth_32_48.adt\r\n\
             \n\
             pas une ligne\n\
             abc;ignore/cette/ligne\n\
             999;dbfilesclient/map.db2\n",
        );
        assert_eq!(lf.len(), 2);
        assert_eq!(lf.file_data_id("DBFilesClient\\Map.db2"), Some(1_349_477));
        assert_eq!(lf.file_data_id("dbfilesclient/MAP.DB2"), Some(1_349_477));
        assert_eq!(lf.file_data_id("world\\maps\\azeroth\\azeroth_32_48.ADT"), Some(123));
        assert_eq!(lf.file_data_id("ignore/cette/ligne"), None);
        assert_eq!(lf.file_data_id("absent.m2"), None);
    }
}
