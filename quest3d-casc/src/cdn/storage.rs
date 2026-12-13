//! Stockage CASC distant (Streaming CDN / TACT / NGDP).
//! Permet de streamer et résoudre des assets WoW à la volée sans installation
//! locale complète, avec mise en cache disque automatique.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::blte;
use crate::build_info;
use crate::cdn::client::{CdnDownloader, TactClient, VersionInfo};
use crate::cdn::index::CdnArchiveIndex;
use crate::encoding::EncodingFile;
use crate::jenkins::hashlittle2;
use crate::root::RootFile;
use crate::storage::CascError;

pub struct CascRemoteStorage {
    product: String,
    region: String,
    version_info: VersionInfo,
    downloader: CdnDownloader,
    encoding: EncodingFile,
    root: RootFile,
    archives: Vec<String>,
    file_index: Option<CdnArchiveIndex>,
    archive_indices: Arc<Mutex<HashMap<String, CdnArchiveIndex>>>,
    mem_cache: Arc<Mutex<HashMap<u32, Vec<u8>>>>,
}

impl CascRemoteStorage {
    /// Ouvre un stockage distant pour un produit et une région donnés
    /// (ex: product "wow_classic", "wow_classic_era", "wow", region "eu" ou "us").
    pub fn open(product: &str, region: &str, cache_dir: Option<PathBuf>) -> Result<Self, CascError> {
        let tact = TactClient::new();
        println!("[quest3d-casc] Interrogation TACT pour {product} ({region})...");

        let version_info = tact
            .query_version(product, region)
            .map_err(|e| CascError::Io(std::io::Error::new(std::io::ErrorKind::NotFound, e.to_string())))?;
        println!(
            "[quest3d-casc] Version trouvée: {} (BuildId: {}, BuildConfig: {})",
            version_info.version_name, version_info.build_id, version_info.build_config
        );
        Self::ouvrir(product, region, version_info, cache_dir)
    }

    /// TSK-1385 : un build précis plutôt que la version courante du CDN (banc figé sur un build que Blizzard
    /// remplace). `build_config` et `cdn_config` : clés « Build Key » et « CDN Key » du `.build.info` d'un client.
    pub fn open_build(product: &str, region: &str, build_config: &str, cdn_config: &str, version_name: &str, cache_dir: Option<PathBuf>) -> Result<Self, CascError> {
        let build_id = version_name.rsplit('.').next().unwrap_or_default().to_string();
        let version_info = VersionInfo {
            region: region.to_string(),
            build_config: build_config.to_string(),
            cdn_config: cdn_config.to_string(),
            build_id,
            version_name: version_name.to_string(),
            product_config: None,
        };
        Self::ouvrir(product, region, version_info, cache_dir)
    }

    fn ouvrir(product: &str, region: &str, version_info: VersionInfo, cache_dir: Option<PathBuf>) -> Result<Self, CascError> {
        let tact = TactClient::new();
        let cdn_info = tact
            .query_cdns(product, region)
            .map_err(|e| CascError::Io(std::io::Error::new(std::io::ErrorKind::NotFound, e.to_string())))?;
        println!(
            "[quest3d-casc] CDN info: path={}, hosts={:?}",
            cdn_info.path, cdn_info.hosts
        );

        // TSK-1386 : `QUEST3D_CDN_CACHE` (dossier durable) avant le cache de l'utilisateur.
        let base_cache = cache_dir.or_else(|| std::env::var("QUEST3D_CDN_CACHE").ok().filter(|v| !v.trim().is_empty()).map(|d| PathBuf::from(d).join(product))).unwrap_or_else(|| {
            dirs::cache_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("quest3d")
                .join("cdn")
                .join(product)
        });

        let downloader = CdnDownloader::new(cdn_info.hosts, cdn_info.path, base_cache);

        println!("[quest3d-casc] Téléchargement BuildConfig ({})...", version_info.build_config);
        let build_config_bytes = downloader
            .download_config(&version_info.build_config)
            .map_err(|e| CascError::ConfigFileNotFound(e.to_string()))?;
        let build_config_str = String::from_utf8_lossy(&build_config_bytes);
        let build_config = build_info::parse_build_config(&build_config_str);

        println!("[quest3d-casc] Téléchargement CDNConfig ({})...", version_info.cdn_config);
        let cdn_config_bytes = downloader
            .download_config(&version_info.cdn_config)
            .map_err(|e| CascError::ConfigFileNotFound(e.to_string()))?;
        let cdn_config_str = String::from_utf8_lossy(&cdn_config_bytes);
        let cdn_config = build_info::parse_build_config(&cdn_config_str);

        let archives: Vec<String> = cdn_config
            .fields
            .get("archives")
            .cloned()
            .unwrap_or_default();
        let _archive_group_hash = cdn_config
            .fields
            .get("archive-group")
            .and_then(|v| v.first().cloned());

        println!("[quest3d-casc] {} archives CDN cataloguées.", archives.len());

        let encoding_pair = build_config
            .ckey_ekey("encoding")
            .ok_or(CascError::ConfigFieldMissing("encoding"))?;
        let encoding_ekey = encoding_pair
            .ekey
            .ok_or(CascError::ConfigFieldMissing("encoding (EKey)"))?;

        let encoding_hex = hex_string(&encoding_ekey);
        println!("[quest3d-casc] Téléchargement encoding ({encoding_hex})...");
        let encoding_blte = downloader
            .download_data(&encoding_hex)
            .map_err(|e| CascError::ConfigFileNotFound(e.to_string()))?;
        let encoding_data = blte::decode(&encoding_blte).map_err(CascError::Blte)?;
        let encoding = EncodingFile::parse(&encoding_data).map_err(CascError::Encoding)?;
        println!("[quest3d-casc] Fichier encoding parsé avec succès.");

        let root_pair = build_config
            .ckey_ekey("root")
            .ok_or(CascError::ConfigFieldMissing("root"))?;
        let root_ekey = encoding
            .lookup(&root_pair.ckey)
            .ok_or(CascError::CKeyNotInEncoding)?;
        let root_hex = hex_string(&root_ekey);
        println!("[quest3d-casc] Téléchargement root ({root_hex})...");
        let root_blte = downloader
            .download_data(&root_hex)
            .map_err(|e| CascError::ConfigFileNotFound(e.to_string()))?;
        let root_data = blte::decode(&root_blte).map_err(CascError::Blte)?;
        let root = RootFile::parse(&root_data).map_err(CascError::Root)?;
        println!(
            "[quest3d-casc] Fichier root parsé : {} FileDataIDs, {} chemins nommés.",
            root.by_file_data_id.len(),
            root.by_name_hash.len()
        );

        let file_index_hash = cdn_config
            .fields
            .get("file-index")
            .and_then(|v| v.first().cloned());

        let mut file_index = None;
        if let Some(ref fidx_hash) = file_index_hash {
            println!("[quest3d-casc] Téléchargement du file-index ({fidx_hash})...");
            if let Ok(idx) = downloader.download_archive_index(fidx_hash) {
                println!("[quest3d-casc] File-index chargé: {} entrées.", idx.len());
                file_index = Some(idx);
            }
        }

        Ok(Self {
            product: product.to_string(),
            region: region.to_string(),
            version_info,
            downloader,
            encoding,
            root,
            archives,
            file_index,
            archive_indices: Arc::new(Mutex::new(HashMap::new())),
            mem_cache: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub fn product(&self) -> &str {
        &self.product
    }

    pub fn region(&self) -> &str {
        &self.region
    }

    pub fn version_name(&self) -> &str {
        &self.version_info.version_name
    }

    pub fn build_id(&self) -> &str {
        &self.version_info.build_id
    }

    pub fn root_file_count(&self) -> usize {
        self.root.by_file_data_id.len()
    }

    pub fn root_named_count(&self) -> usize {
        self.root.by_name_hash.len()
    }

    /// Résout un chemin logique WoW en FileDataID via le root
    pub fn resolve_path(&self, path: &str) -> Option<u32> {
        let normalized = path.to_uppercase().replace('/', "\\");
        let (pc, pb) = hashlittle2(normalized.as_bytes(), 0, 0);
        let candidates = [
            (u64::from(pc) << 32) | u64::from(pb),
            (u64::from(pb) << 32) | u64::from(pc),
            u64::from_le_bytes([
                (pc & 0xff) as u8,
                (pc >> 8 & 0xff) as u8,
                (pc >> 16 & 0xff) as u8,
                (pc >> 24 & 0xff) as u8,
                (pb & 0xff) as u8,
                (pb >> 8 & 0xff) as u8,
                (pb >> 16 & 0xff) as u8,
                (pb >> 24 & 0xff) as u8,
            ]),
        ];
        for candidate in candidates {
            if let Some(&fdid) = self.root.by_name_hash.get(&candidate) {
                return Some(fdid);
            }
        }
        None
    }

    /// Lit un fichier par son chemin logique WoW
    pub fn read_by_path(&self, path: &str) -> Result<Vec<u8>, CascError> {
        let fdid = self.resolve_path(path).ok_or(CascError::NotFound)?;
        self.read_by_file_data_id(fdid)
    }

    /// Lit un fichier par son FileDataID
    pub fn read_by_file_data_id(&self, fdid: u32) -> Result<Vec<u8>, CascError> {
        if let Some(cached) = self.mem_cache.lock().unwrap().get(&fdid).cloned() {
            return Ok(cached);
        }
        let data = blte::decode(&self.blte_brut(fdid)?).map_err(CascError::Blte)?;
        self.mem_cache.lock().unwrap().insert(fdid, data.clone());
        Ok(data)
    }

    /// TSK-1100 : comme `read_by_file_data_id`, mais un bloc chiffre par une cle inconnue devient des
    /// zeros (wow.export `partialDecrypt`, pour les DB2 dont seules des sections sont chiffrees).
    /// Rend aussi les cles manquantes.
    pub fn read_partiel_by_file_data_id(&self, fdid: u32) -> Result<(Vec<u8>, Vec<u64>), CascError> {
        blte::decode_partiel(&self.blte_brut(fdid)?).map_err(CascError::Blte)
    }

    /// Les octets BLTE du fichier, sans decodage. TSK-1386 : gardes sur disque par EKey (`<cache>/blte/`), pour ne
    /// telecharger chaque fichier qu'une fois (un BLTE est immuable pour sa cle).
    fn blte_brut(&self, fdid: u32) -> Result<Vec<u8>, CascError> {
        let ckey = self
            .root
            .by_file_data_id
            .get(&fdid)
            .ok_or(CascError::NotFound)?;
        let ekey = self.encoding.lookup(ckey).ok_or(CascError::CKeyNotInEncoding)?;
        let ekey_hex = hex_string(&ekey);
        let chemin = self.downloader.cache_dir.join("blte").join(&ekey_hex[..2]).join(&ekey_hex);
        if let Ok(o) = std::fs::read(&chemin) {
            if o.starts_with(b"BLTE") {
                return Ok(o);
            }
        }
        let o = self.blte_distant(&ekey, &ekey_hex)?;
        if let Some(d) = chemin.parent() {
            let _ = std::fs::create_dir_all(d);
            // Ecriture puis renommage : un lancement interrompu ne laisse pas de fichier tronque.
            let tmp = chemin.with_extension("tmp");
            if std::fs::write(&tmp, &o).is_ok() {
                let _ = std::fs::rename(&tmp, &chemin);
            }
        }
        Ok(o)
    }

    fn blte_distant(&self, ekey: &[u8; 16], ekey_hex: &str) -> Result<Vec<u8>, CascError> {
        let ekey = *ekey;
        let telecharger = |archive_hash: &str, offset, size| {
            self.downloader
                .download_archive_range(archive_hash, offset, size)
                .map_err(|e| CascError::Io(std::io::Error::other(e.to_string())))
        };

        // 1. Essayer dans file_index
        if let Some(ref fidx) = self.file_index {
            if let Some(loc) = fidx.lookup(&ekey) {
                if let Some(arch_idx) = loc.archive_index {
                    if let Some(archive_hash) = self.archives.get(arch_idx as usize) {
                        return telecharger(archive_hash, loc.offset, loc.size);
                    }
                }
            }
        }

        // 2. Vérifier les indices individuels déjà chargés
        {
            let loaded = self.archive_indices.lock().unwrap();
            for (archive_hash, idx) in loaded.iter() {
                if let Some(loc) = idx.lookup(&ekey) {
                    return telecharger(archive_hash, loc.offset, loc.size);
                }
            }
        }

        // 3. Essayer en téléchargement direct de fichier standalone
        if let Ok(blte_bytes) = self.downloader.download_data(ekey_hex) {
            if blte_bytes.starts_with(b"BLTE") {
                return Ok(blte_bytes);
            }
        }

        // 4. Charger et tester les indices d'archives non encore scannés
        for archive_hash in &self.archives {
            let mut loaded = self.archive_indices.lock().unwrap();
            if !loaded.contains_key(archive_hash) {
                if let Ok(idx) = self.downloader.download_archive_index(archive_hash) {
                    let trouve = idx.lookup(&ekey);
                    loaded.insert(archive_hash.clone(), idx);
                    if let Some(loc) = trouve {
                        return telecharger(archive_hash, loc.offset, loc.size);
                    }
                }
            }
        }

        Err(CascError::EKeyNotIndexed)
    }
}

fn hex_string(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
