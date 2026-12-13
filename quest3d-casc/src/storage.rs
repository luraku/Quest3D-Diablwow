//! Point d'entrée : ouvre une installation CASC locale (`.build.info` +
//! `Data/{config,data}`) et permet de lire un fichier par FileDataID ou par
//! chemin logique WoW (via le hash de nom du root, quand présent).

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use crate::blte;
use crate::build_info;
use crate::encoding::EncodingFile;
use crate::idx::IdxTable;
use crate::jenkins::hashlittle2;
use crate::listfile::{Listfile, LISTFILE_ENV};
use crate::root::RootFile;

/// TSK-1100 : variable d'environnement qui choisit le produit dans `.build.info`
/// (ex. `wowf` pour WoW Forever, `wow_classic_beta` pour la bêta).
pub const PRODUCT_ENV: &str = "QUEST3D_CASC_PRODUCT";

#[derive(Debug)]
pub enum CascError {
    Io(std::io::Error),
    BuildInfoMissing,
    BuildInfoUnparseable,
    ConfigFieldMissing(&'static str),
    ConfigFileNotFound(String),
    Idx(crate::idx::IdxError),
    EKeyNotIndexed,
    Blte(blte::BlteError),
    Encoding(crate::encoding::EncodingError),
    Root(crate::root::RootError),
    CKeyNotInEncoding,
    NotFound,
    ProductNotFound(String),
    Listfile(PathBuf, std::io::Error),
}

impl std::fmt::Display for CascError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "erreur I/O: {e}"),
            Self::BuildInfoMissing => write!(f, ".build.info introuvable"),
            Self::BuildInfoUnparseable => write!(f, ".build.info illisible"),
            Self::ConfigFieldMissing(k) => write!(f, "champ BuildConfig manquant: {k}"),
            Self::ConfigFileNotFound(h) => write!(f, "fichier de config introuvable: {h}"),
            Self::Idx(e) => write!(f, "{e}"),
            Self::EKeyNotIndexed => write!(f, "EKey absente des .idx locaux"),
            Self::Blte(e) => write!(f, "{e}"),
            Self::Encoding(e) => write!(f, "{e}"),
            Self::Root(e) => write!(f, "{e}"),
            Self::CKeyNotInEncoding => write!(f, "CKey absente du fichier encoding"),
            Self::NotFound => write!(f, "fichier introuvable dans le root"),
            Self::ProductNotFound(p) => write!(f, "produit {p} absent de .build.info"),
            Self::Listfile(p, e) => write!(f, "listfile {} : {e}", p.display()),
        }
    }
}

impl std::error::Error for CascError {}

impl From<std::io::Error> for CascError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<crate::idx::IdxError> for CascError {
    fn from(e: crate::idx::IdxError) -> Self {
        Self::Idx(e)
    }
}

pub struct CascStorage {
    data_dir: PathBuf,
    idx: IdxTable,
    encoding: EncodingFile,
    root: RootFile,
    listfile: Option<Listfile>,
    /// TSK-1386 : repli sur le CDN de Blizzard, au build de l'installation, pour un fichier connu de la racine mais
    /// absent du disque (client telecharge en jouant). Seulement avec `QUEST3D_CASC_CDN=1`.
    #[cfg(not(target_arch = "wasm32"))]
    cdn: Option<CdnDeSecours>,
}

/// TSK-1386 : de quoi ouvrir le CDN au build de l'installation, ouvert a la premiere lecture manquante.
#[cfg(not(target_arch = "wasm32"))]
struct CdnDeSecours {
    produit: String,
    region: String,
    build_config: String,
    cdn_config: String,
    version: String,
    stockage: std::sync::OnceLock<Option<crate::cdn::CascRemoteStorage>>,
}

/// TSK-1100 : options d'ouverture. `product` choisit la ligne de `.build.info`,
/// `listfile` charge une table chemin -> FileDataID (racine sans noms).
#[derive(Default, Clone, Debug)]
pub struct CascOpenOptions {
    pub product: Option<String>,
    pub listfile: Option<PathBuf>,
}

impl CascOpenOptions {
    /// Lit `QUEST3D_CASC_PRODUCT` et `QUEST3D_CASC_LISTFILE` (vides = absents).
    pub fn from_env() -> Self {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
        Self { product: var(PRODUCT_ENV), listfile: var(LISTFILE_ENV).map(PathBuf::from) }
    }
}

/// TSK-1100 : dossier de saveur d'une installation récente -> code produit.
/// Le dossier du jeu (`_forever_`, `_retail_`...) est à côté de `Data/` et de
/// `.build.info`, qui sont à la racine.
fn product_of_flavor_dir(name: &str) -> Option<&'static str> {
    match name {
        "_forever_" => Some("wowf"),
        "_retail_" => Some("wow"),
        "_classic_" => Some("wow_classic"),
        "_classic_era_" => Some("wow_classic_era"),
        _ => None,
    }
}

/// TSK-1100 : trouve la racine (dossier avec `.build.info`) et la ligne de
/// `.build.info` à utiliser. Accepte la racine ou un dossier de saveur
/// (`_forever_`) ; dans ce dernier cas, sans produit demandé, le produit est
/// déduit du nom du dossier.
pub fn resolve_install(
    install_dir: &Path,
    product: Option<&str>,
) -> Result<(PathBuf, build_info::BuildInfoEntry), CascError> {
    let mut root = install_dir.to_path_buf();
    let mut product = product.map(str::to_string);
    if !root.join(".build.info").is_file() {
        let parent = install_dir.parent().filter(|p| p.join(".build.info").is_file());
        let Some(parent) = parent else {
            return Err(CascError::BuildInfoMissing);
        };
        if product.is_none() {
            product = install_dir
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(product_of_flavor_dir)
                .map(str::to_string);
        }
        root = parent.to_path_buf();
    }
    let content =
        fs::read_to_string(root.join(".build.info")).map_err(|_| CascError::BuildInfoMissing)?;
    let rows = build_info::parse_build_info_rows(&content);
    let entry = build_info::select_build_info(rows, product.as_deref()).ok_or_else(|| match &product {
        Some(p) => CascError::ProductNotFound(p.clone()),
        None => CascError::BuildInfoUnparseable,
    })?;
    Ok((root, entry))
}

/// TSK-1100 : chemin -> FileDataID. Le hachage Jenkins du root d'abord quand
/// le root porte des noms, puis la listfile (FileDataID présent dans le root).
pub fn resolve_path_in(root: &RootFile, listfile: Option<&Listfile>, path: &str) -> Option<u32> {
    if !root.by_name_hash.is_empty() {
        if let Some(fdid) = resolve_name_hash(root, path) {
            return Some(fdid);
        }
    }
    listfile
        .and_then(|lf| lf.file_data_id(path))
        .filter(|fdid| root.by_file_data_id.contains_key(fdid))
}

/// Teste plusieurs conventions d'assemblage de `hashlittle2` (pc/pb) car
/// l'ordre exact des octets stockés n'est pas garanti identique entre
/// implémentations.
fn resolve_name_hash(root: &RootFile, path: &str) -> Option<u32> {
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
    candidates.iter().find_map(|c| root.by_name_hash.get(c).copied())
}

impl CascStorage {
    /// Ouvre une installation CASC locale à partir de son dossier racine
    /// (celui qui contient `.build.info` et `Data/`) ou de son dossier de
    /// saveur (`_forever_`). Options lues dans l'environnement
    /// (`QUEST3D_CASC_PRODUCT`, `QUEST3D_CASC_LISTFILE`).
    pub fn open(install_dir: &Path) -> Result<Self, CascError> {
        Self::open_with(install_dir, &CascOpenOptions::from_env())
    }

    /// TSK-1100 : comme `open`, options explicites.
    pub fn open_with(install_dir: &Path, options: &CascOpenOptions) -> Result<Self, CascError> {
        let (install_dir, entry) = resolve_install(install_dir, options.product.as_deref())?;
        let install_dir = install_dir.as_path();
        let listfile = match &options.listfile {
            Some(p) => Some(Listfile::load(p).map_err(|e| CascError::Listfile(p.clone(), e))?),
            None => None,
        };
        let build_key = entry
            .fields
            .get("Build Key")
            .ok_or(CascError::ConfigFieldMissing("Build Key"))?;
        let build_key = build_info::hex_decode(build_key).ok_or(CascError::ConfigFieldMissing("Build Key"))?;

        let data_dir = install_dir.join("Data").join("data");
        let config_dir = install_dir.join("Data").join("config");

        let build_config_path = config_hash_path(&config_dir, &build_key);
        let build_config_content = fs::read_to_string(&build_config_path)
            .map_err(|_| CascError::ConfigFileNotFound(hex_string(&build_key)))?;
        let build_config = build_info::parse_build_config(&build_config_content);

        let idx = IdxTable::load_dir(&data_dir)?;

        let encoding_pair = build_config
            .ckey_ekey("encoding")
            .ok_or(CascError::ConfigFieldMissing("encoding"))?;
        let encoding_ekey = encoding_pair
            .ekey
            .ok_or(CascError::ConfigFieldMissing("encoding (EKey)"))?;
        let encoding_data = read_by_ekey(&data_dir, &idx, &encoding_ekey)?;
        let encoding = EncodingFile::parse(&encoding_data).map_err(CascError::Encoding)?;

        let root_pair = build_config
            .ckey_ekey("root")
            .ok_or(CascError::ConfigFieldMissing("root"))?;
        let root_ekey = encoding
            .lookup(&root_pair.ckey)
            .ok_or(CascError::CKeyNotInEncoding)?;
        let root_data = read_by_ekey(&data_dir, &idx, &root_ekey)?;
        let root = RootFile::parse(&root_data).map_err(CascError::Root)?;
        #[cfg(not(target_arch = "wasm32"))]
        let cdn = (std::env::var("QUEST3D_CASC_CDN").ok().as_deref() == Some("1"))
            .then(|| {
                let champ = |n: &str| entry.fields.get(n).cloned();
                Some(CdnDeSecours {
                    produit: champ("Product").unwrap_or_else(|| options.product.clone().unwrap_or_else(|| "wow".into())),
                    region: champ("Branch").unwrap_or_else(|| "eu".into()),
                    build_config: champ("Build Key")?,
                    cdn_config: champ("CDN Key")?,
                    version: champ("Version")?,
                    stockage: std::sync::OnceLock::new(),
                })
            })
            .flatten();

        Ok(Self {
            data_dir,
            idx,
            encoding,
            root,
            listfile,
            #[cfg(not(target_arch = "wasm32"))]
            cdn,
        })
    }

    pub fn idx_entry_count(&self) -> usize {
        self.idx.len()
    }

    pub fn root_file_count(&self) -> usize {
        self.root.by_file_data_id.len()
    }

    pub fn root_named_count(&self) -> usize {
        self.root.by_name_hash.len()
    }

    pub fn root_file_data_ids(&self) -> impl Iterator<Item = (&u32, &[u8; 16])> {
        self.root.by_file_data_id.iter()
    }

    /// TSK-1222 : presence d'un FileDataID dans la racine, sans la parcourir.
    pub fn contient_le_file_data_id(&self, fdid: u32) -> bool {
        self.root.by_file_data_id.contains_key(&fdid)
    }

    /// TSK-1100 : la premiere variante (langue) presente sur disque ; sinon l'erreur de la premiere.
    pub fn read_by_file_data_id(&self, fdid: u32) -> Result<Vec<u8>, CascError> {
        self.lire(fdid, false).map(|(o, _)| o)
    }

    /// TSK-1100 : comme `read_by_file_data_id`, les blocs chiffres par une cle inconnue remplis de
    /// zeros (DB2 dont seules des sections sont chiffrees, wow.export `partialDecrypt`).
    pub fn read_partiel_by_file_data_id(&self, fdid: u32) -> Result<(Vec<u8>, Vec<u64>), CascError> {
        self.lire(fdid, true)
    }

    /// TSK-1336 (diagnostic) : pour chaque EKey d'un FileDataID, l'emplacement indexe (archive, position, taille) et les
    /// 40 premiers octets trouves a cet endroit (en-tete local de 30 octets puis debut du bloc, `BLTE` attendu).
    pub fn emplacements_bruts(&self, fdid: u32) -> Vec<(String, Option<crate::idx::ArchiveLocation>, Vec<u8>)> {
        let Some(ckey) = self.root.by_file_data_id.get(&fdid) else { return Vec::new() };
        self.encoding
            .lookup_all(ckey)
            .iter()
            .map(|ekey| {
                let hex: String = ekey.iter().map(|b| format!("{b:02x}")).collect();
                let loc = self.idx.lookup(ekey);
                let octets = loc
                    .and_then(|l| {
                        let mut f = fs::File::open(self.data_dir.join(format!("data.{:03}", l.archive_id))).ok()?;
                        f.seek(SeekFrom::Start(u64::from(l.archive_offset))).ok()?;
                        let mut o = vec![0u8; 40];
                        let n = f.read(&mut o).ok()?;
                        o.truncate(n);
                        Some(o)
                    })
                    .unwrap_or_default();
                (hex, loc, octets)
            })
            .collect()
    }

    fn lire(&self, fdid: u32, partiel: bool) -> Result<(Vec<u8>, Vec<u64>), CascError> {
        let premiere = self.root.by_file_data_id.get(&fdid).ok_or(CascError::NotFound)?;
        let autres = self.root.variantes.get(&fdid).map_or(&[][..], Vec::as_slice);
        let mut erreur = None;
        for ckey in std::iter::once(premiere).chain(autres) {
            let ekeys = self.encoding.lookup_all(ckey);
            let mut lu = Err(CascError::CKeyNotInEncoding);
            for ekey in &ekeys {
                lu = read_blte_by_ekey(&self.data_dir, &self.idx, ekey).and_then(|b| {
                    if partiel {
                        blte::decode_partiel(&b).map_err(CascError::Blte)
                    } else {
                        blte::decode(&b).map(|o| (o, Vec::new())).map_err(CascError::Blte)
                    }
                });
                if lu.is_ok() {
                    break;
                }
            }
            match lu {
                Ok(o) => return Ok(o),
                Err(e) => {
                    erreur.get_or_insert(e);
                }
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(c) = &self.cdn {
            let distant = c.stockage.get_or_init(|| {
                crate::cdn::CascRemoteStorage::open_build(&c.produit, &c.region, &c.build_config, &c.cdn_config, &c.version, None)
                    .inspect_err(|e| eprintln!("[quest3d-casc] CDN de secours indisponible : {e}"))
                    .ok()
            });
            if let Some(Ok(o)) = distant.as_ref().map(|d| d.read_by_file_data_id(fdid)) {
                return Ok((o, Vec::new()));
            }
        }
        Err(erreur.unwrap_or(CascError::NotFound))
    }

    /// Lit un fichier par son chemin logique WoW (ex.
    /// `DBFilesClient\Map.dbc`), via le hash de nom du root.
    pub fn read_by_path(&self, path: &str) -> Result<Vec<u8>, CascError> {
        let fdid = self.resolve_path(path).ok_or(CascError::NotFound)?;
        self.read_by_file_data_id(fdid)
    }

    /// Résout un chemin logique WoW en FileDataID : hash de nom du root
    /// (quand il en porte), puis listfile (TSK-1100).
    pub fn resolve_path(&self, path: &str) -> Option<u32> {
        resolve_path_in(&self.root, self.listfile.as_ref(), path)
    }

    pub fn listfile_len(&self) -> usize {
        self.listfile.as_ref().map_or(0, Listfile::len)
    }
}

fn config_hash_path(config_dir: &Path, hash: &[u8]) -> PathBuf {
    let hex = hex_string(hash);
    config_dir.join(&hex[0..2]).join(&hex[2..4]).join(&hex)
}

fn hex_string(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn read_by_ekey(data_dir: &Path, idx: &IdxTable, ekey: &[u8]) -> Result<Vec<u8>, CascError> {
    blte::decode(&read_blte_by_ekey(data_dir, idx, ekey)?).map_err(CascError::Blte)
}

/// Les octets BLTE d'une EKey, sans decodage.
fn read_blte_by_ekey(data_dir: &Path, idx: &IdxTable, ekey: &[u8]) -> Result<Vec<u8>, CascError> {
    let location = idx.lookup(ekey).ok_or(CascError::EKeyNotIndexed)?;
    let archive_path = data_dir.join(format!("data.{:03}", location.archive_id));
    let mut file = fs::File::open(&archive_path)?;
    file.seek(SeekFrom::Start(u64::from(location.archive_offset)))?;

    // En-tête local de 30 octets (0x1E) avant les données BLTE : EKey (16,
    // ordre inversé), taille totale (4, little-endian malgré la doc
    // cascette-rs qui l'annonce BE -- vérifié empiriquement sur un vrai
    // client), flags (2), checksums (8).
    let mut header = [0u8; 30];
    file.read_exact(&mut header)?;
    let total_size = u32::from_le_bytes([header[16], header[17], header[18], header[19]]) as usize;
    let blte_size = total_size.saturating_sub(30);

    let mut blte_data = vec![0u8; blte_size];
    file.read_exact(&mut blte_data)?;
    Ok(blte_data)
}

