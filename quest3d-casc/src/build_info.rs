//! Parsing de `.build.info` (format BPSV : ligne d'en-tête `Nom!TYPE:taille`
//! séparée par `|`, puis une ligne par build) et de `BuildConfig`
//! (`clé = valeur` texte, une par ligne, valeurs multiples séparées par
//! espace pour les paires CKey/EKey).

use std::collections::HashMap;

pub struct BuildInfoEntry {
    pub fields: HashMap<String, String>,
}

/// Parse `.build.info`, retourne la première entrée active (`Active!DEC:1`
/// == 1) le cas échéant, sinon la première ligne.
pub fn parse_build_info(content: &str) -> Option<BuildInfoEntry> {
    select_build_info(parse_build_info_rows(content), None)
}

/// TSK-1100 : toutes les lignes de `.build.info` (une installation partagée,
/// par exemple WoW Forever `wowf` et la bêta `wow_classic_beta`, en porte
/// plusieurs pour un même `Data/`). Les lignes de commentaire `#` sont ignorées.
pub fn parse_build_info_rows(content: &str) -> Vec<BuildInfoEntry> {
    let mut lines = content.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#'));
    let Some(header) = lines.next() else {
        return Vec::new();
    };
    let columns: Vec<String> = header
        .split('|')
        .map(|c| c.split('!').next().unwrap_or(c).to_string())
        .collect();
    lines
        .map(|line| {
            let fields = columns
                .iter()
                .zip(line.split('|'))
                .map(|(col, val)| (col.clone(), val.trim_end_matches('\r').to_string()))
                .collect();
            BuildInfoEntry { fields }
        })
        .collect()
}

/// TSK-1100 : choisit la ligne de `.build.info`.
/// - `product` donné : la ligne active de ce produit, sinon sa première ligne ;
///   `None` si le produit est absent (pas de repli silencieux sur un autre produit).
/// - sans produit : la première ligne active, sinon la première ligne.
pub fn select_build_info(rows: Vec<BuildInfoEntry>, product: Option<&str>) -> Option<BuildInfoEntry> {
    let is_active = |e: &BuildInfoEntry| e.fields.get("Active").map(|v| v.as_str()) == Some("1");
    let mut candidates: Vec<BuildInfoEntry> = match product {
        Some(p) => rows
            .into_iter()
            .filter(|e| e.fields.get("Product").is_some_and(|v| v.eq_ignore_ascii_case(p)))
            .collect(),
        None => rows,
    };
    let index = candidates.iter().position(is_active).unwrap_or(0);
    (index < candidates.len()).then(|| candidates.swap_remove(index))
}

/// Une paire (`content key`, `encoding key`) telle qu'exposée par
/// `BuildConfig` pour les champs `root`/`encoding`/`install`/...
pub struct CKeyEKeyPair {
    pub ckey: Vec<u8>,
    pub ekey: Option<Vec<u8>>,
}

pub struct BuildConfig {
    pub fields: HashMap<String, Vec<String>>,
}

pub fn parse_build_config(content: &str) -> BuildConfig {
    let mut fields = HashMap::new();
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            let values: Vec<String> = value.split_whitespace().map(String::from).collect();
            fields.insert(key.trim().to_string(), values);
        }
    }
    BuildConfig { fields }
}

impl BuildConfig {
    /// Récupère un champ `clé = ckey [ekey]` sous forme de paire de hash
    /// binaires. `root` n'a qu'un CKey ; `encoding`/`install`/... ont
    /// classiquement CKey+EKey.
    pub fn ckey_ekey(&self, key: &str) -> Option<CKeyEKeyPair> {
        let values = self.fields.get(key)?;
        let ckey = hex_decode(values.first()?)?;
        let ekey = values.get(1).and_then(|s| hex_decode(s));
        Some(CKeyEKeyPair { ckey, ekey })
    }
}

pub fn hex_decode(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}
