//! Client HTTP pour TACT et téléchargements CDN (NGDP).

use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

use crate::cdn::index::{CdnArchiveIndex, CdnIndexError};

#[derive(Debug)]
pub enum CdnError {
    Io(std::io::Error),
    Http(Box<ureq::Error>),
    Parse(String),
    NotFound(String),
    Index(CdnIndexError),
}

impl std::fmt::Display for CdnError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "erreur I/O CDN: {e}"),
            Self::Http(e) => write!(f, "erreur HTTP CDN: {e}"),
            Self::Parse(s) => write!(f, "erreur de parsing CDN: {s}"),
            Self::NotFound(s) => write!(f, "ressource CDN introuvable: {s}"),
            Self::Index(e) => write!(f, "erreur d'index CDN: {e}"),
        }
    }
}

impl std::error::Error for CdnError {}

impl From<std::io::Error> for CdnError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<ureq::Error> for CdnError {
    fn from(e: ureq::Error) -> Self {
        Self::Http(Box::new(e))
    }
}

impl From<CdnIndexError> for CdnError {
    fn from(e: CdnIndexError) -> Self {
        Self::Index(e)
    }
}

#[derive(Debug, Clone)]
pub struct VersionInfo {
    pub region: String,
    pub build_config: String,
    pub cdn_config: String,
    pub build_id: String,
    pub version_name: String,
    pub product_config: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CdnHostInfo {
    pub name: String,
    pub path: String,
    pub hosts: Vec<String>,
    pub config_path: String,
}

/// Découverte de version via TACT HTTPS
pub struct TactClient {
    regions: Vec<&'static str>,
}

impl Default for TactClient {
    fn default() -> Self {
        Self {
            regions: vec!["eu", "us", "kr", "cn", "tw"],
        }
    }
}

impl TactClient {
    pub fn new() -> Self {
        Self::default()
    }

    /// Récupère la version d'un produit (ex: "wow", "wow_classic", "wow_classic_era")
    pub fn query_version(&self, product: &str, target_region: &str) -> Result<VersionInfo, CdnError> {
        let mut last_err = None;
        for region in &self.regions {
            let url = format!("https://{region}.version.battle.net/{product}/versions");
            match ureq::get(&url).timeout(Duration::from_secs(8)).call() {
                Ok(resp) => {
                    let mut text = String::new();
                    if resp.into_reader().read_to_string(&mut text).is_ok() {
                        if let Some(info) = parse_versions_bpsv(&text, target_region) {
                            return Ok(info);
                        }
                    }
                }
                Err(e) => {
                    last_err = Some(e);
                }
            }
        }
        Err(last_err
            .map(|e| CdnError::Http(Box::new(e)))
            .unwrap_or_else(|| CdnError::Parse(format!("Aucune version trouvée pour {product}/{target_region}"))))
    }

    /// Récupère les serveurs CDN d'un produit
    pub fn query_cdns(&self, product: &str, target_region: &str) -> Result<CdnHostInfo, CdnError> {
        let mut last_err = None;
        for region in &self.regions {
            let url = format!("https://{region}.version.battle.net/{product}/cdns");
            match ureq::get(&url).timeout(Duration::from_secs(8)).call() {
                Ok(resp) => {
                    let mut text = String::new();
                    if resp.into_reader().read_to_string(&mut text).is_ok() {
                        if let Some(info) = parse_cdns_bpsv(&text, target_region) {
                            return Ok(info);
                        }
                    }
                }
                Err(e) => {
                    last_err = Some(e);
                }
            }
        }
        Err(last_err
            .map(|e| CdnError::Http(Box::new(e)))
            .unwrap_or_else(|| CdnError::Parse(format!("Aucun CDN trouvé pour {product}/{target_region}"))))
    }
}

fn parse_versions_bpsv(content: &str, target_region: &str) -> Option<VersionInfo> {
    let mut lines = content.lines();
    let header = lines.next()?;
    let columns: Vec<&str> = header
        .split('|')
        .map(|c| c.split('!').next().unwrap_or(c).trim())
        .collect();

    let mut fallback = None;
    for line in lines {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let values: Vec<&str> = line.split('|').map(|s| s.trim()).collect();
        let mut map = std::collections::HashMap::new();
        for (col, val) in columns.iter().zip(values.iter()) {
            map.insert(col.to_ascii_lowercase(), (*val).to_string());
        }

        let region = map.get("region").cloned().unwrap_or_default();
        let info = VersionInfo {
            region: region.clone(),
            build_config: map.get("buildconfig").cloned().unwrap_or_default(),
            cdn_config: map.get("cdnconfig").cloned().unwrap_or_default(),
            build_id: map.get("buildid").cloned().unwrap_or_default(),
            version_name: map.get("versionsname").cloned().unwrap_or_default(),
            product_config: map.get("productconfig").cloned(),
        };

        if region.eq_ignore_ascii_case(target_region) {
            return Some(info);
        }
        if fallback.is_none() {
            fallback = Some(info);
        }
    }
    fallback
}

fn parse_cdns_bpsv(content: &str, target_region: &str) -> Option<CdnHostInfo> {
    let mut lines = content.lines();
    let header = lines.next()?;
    let columns: Vec<&str> = header
        .split('|')
        .map(|c| c.split('!').next().unwrap_or(c).trim())
        .collect();

    let mut fallback = None;
    for line in lines {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let values: Vec<&str> = line.split('|').map(|s| s.trim()).collect();
        let mut map = std::collections::HashMap::new();
        for (col, val) in columns.iter().zip(values.iter()) {
            map.insert(col.to_ascii_lowercase(), (*val).to_string());
        }

        let name = map.get("name").cloned().unwrap_or_default();
        let path = map.get("path").cloned().unwrap_or_else(|| "tpr/wow".to_string());
        let hosts_str = map.get("hosts").cloned().unwrap_or_default();
        let config_path = map.get("configpath").cloned().unwrap_or_else(|| "tpr/configs/data".to_string());

        let hosts: Vec<String> = hosts_str
            .split_whitespace()
            .map(|h| h.trim().to_string())
            .filter(|h| !h.is_empty())
            .collect();

        let info = CdnHostInfo {
            name: name.clone(),
            path,
            hosts,
            config_path,
        };

        if name.eq_ignore_ascii_case(target_region) {
            return Some(info);
        }
        if fallback.is_none() {
            fallback = Some(info);
        }
    }
    fallback
}

/// Client de téléchargement et cache CDN
pub struct CdnDownloader {
    hosts: Vec<String>,
    path: String,
    pub(crate) cache_dir: PathBuf,
}

impl CdnDownloader {
    pub fn new(hosts: Vec<String>, path: String, cache_dir: PathBuf) -> Self {
        fs::create_dir_all(&cache_dir).ok();
        Self {
            hosts,
            path: path.trim_end_matches('/').to_string(),
            cache_dir,
        }
    }

    /// Télécharge un fichier de configuration (BuildConfig ou CDNConfig)
    pub fn download_config(&self, hash_hex: &str) -> Result<Vec<u8>, CdnError> {
        let clean_hash = hash_hex.trim().to_ascii_lowercase();
        if clean_hash.len() < 4 {
            return Err(CdnError::Parse(format!("Hash invalide: {clean_hash}")));
        }

        let cache_path = self
            .cache_dir
            .join("config")
            .join(&clean_hash[0..2])
            .join(&clean_hash[2..4])
            .join(&clean_hash);

        if cache_path.exists() {
            if let Ok(data) = fs::read(&cache_path) {
                return Ok(data);
            }
        }

        let sub_path = format!("config/{}/{}/{}", &clean_hash[0..2], &clean_hash[2..4], clean_hash);
        let data = self.fetch_with_fallback(&sub_path)?;

        if let Some(parent) = cache_path.parent() {
            fs::create_dir_all(parent).ok();
        }
        fs::write(&cache_path, &data).ok();

        Ok(data)
    }

    /// Télécharge un fichier data complet (ex: encoding ou root)
    pub fn download_data(&self, hash_hex: &str) -> Result<Vec<u8>, CdnError> {
        let clean_hash = hash_hex.trim().to_ascii_lowercase();
        if clean_hash.len() < 4 {
            return Err(CdnError::Parse(format!("Hash invalide: {clean_hash}")));
        }

        let cache_path = self
            .cache_dir
            .join("data")
            .join(&clean_hash[0..2])
            .join(&clean_hash[2..4])
            .join(&clean_hash);

        if cache_path.exists() {
            if let Ok(data) = fs::read(&cache_path) {
                return Ok(data);
            }
        }

        let sub_path = format!("data/{}/{}/{}", &clean_hash[0..2], &clean_hash[2..4], clean_hash);
        let data = self.fetch_with_fallback(&sub_path)?;

        if let Some(parent) = cache_path.parent() {
            fs::create_dir_all(parent).ok();
        }
        fs::write(&cache_path, &data).ok();

        Ok(data)
    }

    /// Télécharge et parse un fichier d'index d'archive (`.index`)
    pub fn download_archive_index(&self, archive_hash: &str) -> Result<CdnArchiveIndex, CdnError> {
        let clean_hash = archive_hash.trim().to_ascii_lowercase();
        if clean_hash.len() < 4 {
            return Err(CdnError::Parse(format!("Hash archive invalide: {clean_hash}")));
        }

        let cache_path = self
            .cache_dir
            .join("indices")
            .join(&clean_hash[0..2])
            .join(&clean_hash[2..4])
            .join(format!("{clean_hash}.index"));

        let index_bytes = if cache_path.exists() {
            fs::read(&cache_path)?
        } else {
            let sub_path = format!("data/{}/{}/{}.index", &clean_hash[0..2], &clean_hash[2..4], clean_hash);
            let data = self.fetch_with_fallback(&sub_path)?;
            if let Some(parent) = cache_path.parent() {
                fs::create_dir_all(parent).ok();
            }
            fs::write(&cache_path, &data).ok();
            data
        };

        CdnArchiveIndex::parse(&index_bytes).map_err(CdnError::Index)
    }

    /// Télécharge un segment d'archive via HTTP Range header
    pub fn download_archive_range(
        &self,
        archive_hash: &str,
        offset: u64,
        size: u32,
    ) -> Result<Vec<u8>, CdnError> {
        let clean_hash = archive_hash.trim().to_ascii_lowercase();
        let end = offset + size as u64 - 1;
        let range_header = format!("bytes={offset}-{end}");

        let sub_path = format!("data/{}/{}/{}", &clean_hash[0..2], &clean_hash[2..4], clean_hash);

        let mut last_err = None;
        for host in &self.hosts {
            for scheme in &["http", "https"] {
                let url = format!("{scheme}://{host}/{}/{sub_path}", self.path);
                match ureq::get(&url)
                    .set("Range", &range_header)
                    .timeout(Duration::from_secs(15))
                    .call()
                {
                    Ok(resp) => {
                        let mut bytes = Vec::with_capacity(size as usize);
                        if resp.into_reader().read_to_end(&mut bytes).is_ok() {
                            return Ok(bytes);
                        }
                    }
                    Err(e) => {
                        last_err = Some(e);
                    }
                }
            }
        }

        Err(last_err
            .map(|e| CdnError::Http(Box::new(e)))
            .unwrap_or_else(|| CdnError::NotFound(format!("Échec de lecture range {range_header} sur {archive_hash}"))))
    }

    fn fetch_with_fallback(&self, sub_path: &str) -> Result<Vec<u8>, CdnError> {
        let mut last_err = None;
        for host in &self.hosts {
            for scheme in &["http", "https"] {
                let url = format!("{scheme}://{host}/{}/{sub_path}", self.path);
                match ureq::get(&url).timeout(Duration::from_secs(20)).call() {
                    Ok(resp) => {
                        let mut bytes = Vec::new();
                        if resp.into_reader().read_to_end(&mut bytes).is_ok() {
                            return Ok(bytes);
                        }
                    }
                    Err(e) => {
                        last_err = Some(e);
                    }
                }
            }
        }
        Err(last_err
            .map(|e| CdnError::Http(Box::new(e)))
            .unwrap_or_else(|| CdnError::NotFound(format!("Impossible de télécharger {sub_path}"))))
    }
}

#[cfg(test)]
mod tsk598 {
    use super::*;

    /// TSK-598 -- une enumeration occupe toujours la place de sa plus grosse
    /// variante : tant que `Http` portait un `ureq::Error` par valeur, chaque
    /// `Result<_, CdnError>` reservait 272 octets, y compris dans le cas
    /// passant. Clippy le signale sous `result_large_err`.
    #[test]
    fn l_erreur_cdn_tient_en_quelques_octets() {
        assert!(
            std::mem::size_of::<CdnError>() <= 32,
            "CdnError pese {} octets",
            std::mem::size_of::<CdnError>()
        );
    }
}
