//! Crate conteneur `quest3d-mpq` -- Moteur de lecture et de streaming d'archives MPQ de World of Warcraft.
//! TSK-1425 : les decodeurs de formats sont dans `quest3d-formats`.
//! TSK-226 : Décodage Mmap, déchiffrement Blizzard Storm, décompression multi-secteurs et gestion des priorités de patchs.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
#[cfg(not(target_arch = "wasm32"))]
use quest3d_plateforme::fs::File;
use std::borrow::Cow;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use flate2::read::ZlibDecoder;
#[cfg(not(target_arch = "wasm32"))]
use memmap2::Mmap;

/// Octets d'une archive : projection en memoire sur le bureau.
#[cfg(not(target_arch = "wasm32"))]
type Source = Mmap;

/// TSK-1202 : dans le navigateur, un fichier du dossier `Data` choisi par le joueur, lu par tranches
/// (`quest3d_plateforme::lire_tranche`) : le navigateur ne projette pas de fichier en memoire.
#[cfg(target_arch = "wasm32")]
struct Source {
    id: u32,
    taille: u64,
}

#[cfg(not(target_arch = "wasm32"))]
fn tranche(source: &Source, debut: usize, fin: usize) -> Cow<'_, [u8]> {
    Cow::Borrowed(&source[debut..fin])
}

#[cfg(not(target_arch = "wasm32"))]
fn longueur(source: &Source) -> usize {
    source.len()
}

#[cfg(target_arch = "wasm32")]
fn tranche(source: &Source, debut: usize, fin: usize) -> Cow<'_, [u8]> {
    Cow::Owned(quest3d_plateforme::lire_tranche(source.id, debut as u64, fin - debut))
}

#[cfg(target_arch = "wasm32")]
fn longueur(source: &Source) -> usize {
    source.taille as usize
}

/// TSK-1009 : ecriture d'archives minimales (tests du generateur d'assets).
pub mod ecriture;

/// Dossier qui regroupe les clients et les depots voisins (`clients/`, `quest-manager/`...) sur la
/// machine courante : `QUEST3D_WOW_ROOT`, sinon le parent du dossier `clients` qui contient
/// `QUEST3D_MPQ_CLIENT`. Aucun chemin propre a une machine n'est ecrit dans le code (TSK-1117 C00).
pub fn racine_wow() -> Option<std::path::PathBuf> {
    if let Some(r) = quest3d_plateforme::env::var_os("QUEST3D_WOW_ROOT").filter(|v| !v.is_empty()) {
        return Some(r.into());
    }
    let client = std::path::PathBuf::from(quest3d_plateforme::env::var_os("QUEST3D_MPQ_CLIENT")?);
    client.ancestors().find(|a| a.file_name().is_some_and(|n| n == "clients")).and_then(|c| c.parent()).map(|p| p.to_path_buf())
}

/// `rel` sous [`racine_wow`] ; sans racine connue, un chemin `<wow>/rel` qui n'existe pas (les tests qui
/// en dependent s'ignorent eux-memes, comme avant).
pub fn wow(rel: &str) -> String {
    racine_wow().map(|r| r.join(rel).to_string_lossy().into_owned()).unwrap_or_else(|| format!("<wow>/{rel}"))
}
/// TSK-969 : pack de textures (couche de fichiers consultee avant les archives).
pub mod remplacements;
// TSK-1425 : les decodeurs de formats (ADT, M2, WMO, BLP, DDS, DBC, DB2, DBD, Light) sont dans
// `quest3d-formats` ; ce crate ne garde que l'archive MPQ.
use quest3d_formats::blp;
#[cfg(test)]
use quest3d_formats::dbc;

pub(crate) const MPQ_HASH_TABLE_OFFSET: usize = 0;
pub(crate) const MPQ_HASH_NAME_A: usize = 1;
pub(crate) const MPQ_HASH_NAME_B: usize = 2;
pub(crate) const MPQ_HASH_FILE_KEY: usize = 3;

const MPQ_FILE_COMPRESS: u32 = 0x00000200;
const MPQ_FILE_SINGLE_UNIT: u32 = 0x01000000;
const MPQ_FILE_SECTOR_CRC: u32 = 0x04000000;
pub(crate) const MPQ_FILE_EXISTS: u32 = 0x80000000;

static CRYPT_TABLE: OnceLock<[u32; 1280]> = OnceLock::new();

pub(crate) fn get_crypt_table() -> &'static [u32; 1280] {
    CRYPT_TABLE.get_or_init(|| {
        let mut table = [0u32; 1280];
        let mut seed: u32 = 0x00100001;

        for i in 0..256 {
            let mut index = i;
            for _ in 0..5 {
                seed = (seed.wrapping_mul(125).wrapping_add(3)) % 0x2AAAAB;
                let temp1 = (seed & 0xFFFF) << 0x10;

                seed = (seed.wrapping_mul(125).wrapping_add(3)) % 0x2AAAAB;
                let temp2 = seed & 0xFFFF;

                table[index] = temp1 | temp2;
                index += 0x100;
            }
        }
        table
    })
}

pub fn hash_string(s: &str, hash_type: usize) -> u32 {
    let table = get_crypt_table();
    let mut seed1: u32 = 0x7FED7FED;
    let mut seed2: u32 = 0xEEEEEEEE;

    for b in s.bytes() {
        let ch = b.to_ascii_uppercase() as usize;
        let value = table[(hash_type << 8) + ch];
        seed1 = value ^ (seed1.wrapping_add(seed2));
        seed2 = (ch as u32)
            .wrapping_add(seed1)
            .wrapping_add(seed2)
            .wrapping_add(seed2 << 5)
            .wrapping_add(3);
    }

    seed1
}

fn decrypt_bytes(data: &mut [u8], key: u32) {
    let table = get_crypt_table();
    let mut seed1 = key;
    let mut seed2: u32 = 0xEEEEEEEE;

    let len = data.len() / 4;
    for i in 0..len {
        seed2 = seed2.wrapping_add(table[0x400 + (seed1 as usize & 0xFF)]);
        let offset = i * 4;
        let orig = u32::from_le_bytes([
            data[offset],
            data[offset + 1],
            data[offset + 2],
            data[offset + 3],
        ]);
        let value = orig ^ (seed1.wrapping_add(seed2));

        seed1 = ((!seed1 << 0x15).wrapping_add(0x11111111)) | (seed1 >> 0x0B);
        seed1 &= 0xFFFFFFFF;
        seed2 = (value)
            .wrapping_add(seed2)
            .wrapping_add(seed2 << 5)
            .wrapping_add(3);

        let bytes = value.to_le_bytes();
        data[offset..offset + 4].copy_from_slice(&bytes);
    }
}

#[derive(Debug, Clone, Copy)]
struct HashTableEntry {
    hash_a: u32,
    hash_b: u32,
    #[allow(dead_code)]
    locale: u16,
    #[allow(dead_code)]
    platform: u16,
    block_index: u32,
}

#[derive(Debug, Clone, Copy)]
struct BlockTableEntry {
    offset: u32,
    archived_size: u32,
    size: u32,
    flags: u32,
}

#[derive(Debug)]
pub struct MpqHeader {
    pub header_offset: u64,
    pub header_size: u32,
    pub archive_size: u32,
    pub format_version: u16,
    pub sector_size_shift: u16,
    pub hash_table_offset: u32,
    pub block_table_offset: u32,
    pub hash_table_entries: u32,
    pub block_table_entries: u32,
}

pub struct MpqArchive {
    mmap: Source,
    header: MpqHeader,
    hash_table: Vec<HashTableEntry>,
    block_table: Vec<BlockTableEntry>,
}

impl MpqArchive {
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        #[cfg(not(target_arch = "wasm32"))]
        let mmap = {
            let file = File::open(path)?;
            unsafe { Mmap::map(&file)? }
        };
        #[cfg(target_arch = "wasm32")]
        let mmap = {
            let path = path.as_ref();
            let (id, taille) = quest3d_plateforme::source_du_navigateur(path)
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("{} absent du dossier choisi", path.display())))?;
            Source { id, taille }
        };

        if longueur(&mmap) < 32 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "Fichier MPQ trop court"));
        }

        let mut header_offset: u64 = 0;
        let mut found = false;

        // Recherche du header MPQ par blocs de 512 octets
        for offset in (0..longueur(&mmap).saturating_sub(32)).step_by(512) {
            let debut = tranche(&mmap, offset, offset + 16);
            if &debut[..4] == b"MPQ\x1A" {
                header_offset = offset as u64;
                found = true;
                break;
            } else if &debut[..4] == b"MPQ\x1B" {
                // User data header
                let _user_data_size = u32::from_le_bytes(debut[4..8].try_into().unwrap()) as usize;
                let mpq_offset = u32::from_le_bytes(debut[12..16].try_into().unwrap()) as usize;
                let target = offset + mpq_offset;
                if target + 32 <= longueur(&mmap) && &*tranche(&mmap, target, target + 4) == b"MPQ\x1A" {
                    header_offset = target as u64;
                    found = true;
                    break;
                }
            }
        }

        if !found {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "Signature MPQ valide non trouvée"));
        }

        let h_bytes = tranche(&mmap, header_offset as usize, header_offset as usize + 32);
        let header = MpqHeader {
            header_offset,
            header_size: u32::from_le_bytes(h_bytes[4..8].try_into().unwrap()),
            archive_size: u32::from_le_bytes(h_bytes[8..12].try_into().unwrap()),
            format_version: u16::from_le_bytes(h_bytes[12..14].try_into().unwrap()),
            sector_size_shift: u16::from_le_bytes(h_bytes[14..16].try_into().unwrap()),
            hash_table_offset: u32::from_le_bytes(h_bytes[16..20].try_into().unwrap()),
            block_table_offset: u32::from_le_bytes(h_bytes[20..24].try_into().unwrap()),
            hash_table_entries: u32::from_le_bytes(h_bytes[24..28].try_into().unwrap()),
            block_table_entries: u32::from_le_bytes(h_bytes[28..32].try_into().unwrap()),
        };

        // Lecture et déchiffrement de la Hash Table
        let hash_table_key = hash_string("(hash table)", MPQ_HASH_FILE_KEY);
        let hash_table_start = (header.header_offset + header.hash_table_offset as u64) as usize;
        let hash_table_len = (header.hash_table_entries as usize).saturating_mul(16);
        if hash_table_start.saturating_add(hash_table_len) > longueur(&mmap) {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "Hash table en dehors de l'archive"));
        }

        let mut hash_data = tranche(&mmap, hash_table_start, hash_table_start + hash_table_len).into_owned();
        decrypt_bytes(&mut hash_data, hash_table_key);

        let mut hash_table = Vec::with_capacity(header.hash_table_entries as usize);
        for chunk in hash_data.as_chunks::<16>().0.iter() {
            hash_table.push(HashTableEntry {
                hash_a: u32::from_le_bytes(chunk[0..4].try_into().unwrap()),
                hash_b: u32::from_le_bytes(chunk[4..8].try_into().unwrap()),
                locale: u16::from_le_bytes(chunk[8..10].try_into().unwrap()),
                platform: u16::from_le_bytes(chunk[10..12].try_into().unwrap()),
                block_index: u32::from_le_bytes(chunk[12..16].try_into().unwrap()),
            });
        }

        // Lecture et déchiffrement de la Block Table
        let block_table_key = hash_string("(block table)", MPQ_HASH_FILE_KEY);
        let block_table_start = (header.header_offset + header.block_table_offset as u64) as usize;
        let block_table_len = (header.block_table_entries as usize).saturating_mul(16);
        if block_table_start.saturating_add(block_table_len) > longueur(&mmap) {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "Block table en dehors de l'archive"));
        }

        let mut block_data = tranche(&mmap, block_table_start, block_table_start + block_table_len).into_owned();
        decrypt_bytes(&mut block_data, block_table_key);

        let mut block_table = Vec::with_capacity(header.block_table_entries as usize);
        for chunk in block_data.as_chunks::<16>().0.iter() {
            block_table.push(BlockTableEntry {
                offset: u32::from_le_bytes(chunk[0..4].try_into().unwrap()),
                archived_size: u32::from_le_bytes(chunk[4..8].try_into().unwrap()),
                size: u32::from_le_bytes(chunk[8..12].try_into().unwrap()),
                flags: u32::from_le_bytes(chunk[12..16].try_into().unwrap()),
            });
        }

        Ok(Self {
            mmap,
            header,
            hash_table,
            block_table,
        })
    }

    fn find_hash_entry(&self, filename: &str) -> Option<&HashTableEntry> {
        let norm_name = filename.replace('/', "\\");
        let hash_offset = hash_string(&norm_name, MPQ_HASH_TABLE_OFFSET) as usize & (self.header.hash_table_entries as usize - 1);
        let hash_a = hash_string(&norm_name, MPQ_HASH_NAME_A);
        let hash_b = hash_string(&norm_name, MPQ_HASH_NAME_B);

        for i in 0..self.hash_table.len() {
            let idx = (hash_offset + i) % self.hash_table.len();
            let entry = &self.hash_table[idx];
            if entry.block_index == 0xFFFFFFFF {
                // Slot vide et jamais utilisé -> fichier absent
                return None;
            }
            if entry.block_index != 0xFFFFFFFE && entry.hash_a == hash_a && entry.hash_b == hash_b {
                return Some(entry);
            }
        }
        None
    }

    pub fn has_file(&self, filename: &str) -> bool {
        self.find_hash_entry(filename).is_some()
    }

    pub fn read_file(&self, filename: &str) -> io::Result<Option<Vec<u8>>> {
        let Some(hash_entry) = self.find_hash_entry(filename) else {
            return Ok(None);
        };

        let block_idx = hash_entry.block_index as usize;
        if block_idx >= self.block_table.len() {
            return Ok(None);
        }

        let block = &self.block_table[block_idx];
        if block.flags & MPQ_FILE_EXISTS == 0 || block.archived_size == 0 {
            return Ok(None);
        }

        let file_start = (self.header.header_offset + block.offset as u64) as usize;
        let file_len = block.archived_size as usize;
        if file_start.saturating_add(file_len) > longueur(&self.mmap) {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "Données de fichier hors limites MPQ"));
        }

        let raw_data = tranche(&self.mmap, file_start, file_start + file_len);
        let raw_data: &[u8] = &raw_data;

        // Fichier compressé en Single Unit
        if block.flags & MPQ_FILE_SINGLE_UNIT != 0 {
            if block.flags & MPQ_FILE_COMPRESS != 0 && block.size > block.archived_size {
                return decompress_sector(raw_data).map(Some);
            }
            return Ok(Some(raw_data.to_vec()));
        }

        // Fichier multi-secteurs (Streaming standard WoW)
        let sector_size = 512 << self.header.sector_size_shift;
        let num_sectors = (block.size as usize).div_ceil(sector_size);
        let has_crc = (block.flags & MPQ_FILE_SECTOR_CRC) != 0;
        let pos_count = num_sectors + 1 + if has_crc { 1 } else { 0 };

        // TSK-312 : un fichier NON compressé multi-secteurs n'a PAS de table de
        // positions — les données sont stockées contiguës (ex : MP3 de patch-V.mpq,
        // ~233 fichiers du client). Le code d'origine lisait les premiers octets
        // comme des positions et échouait avec « Positions de secteurs invalides ».
        if block.flags & MPQ_FILE_COMPRESS == 0 {
            let take = (block.size as usize).min(raw_data.len());
            return Ok(Some(raw_data[..take].to_vec()));
        }

        if raw_data.len() < pos_count * 4 {
            // Pas de table de secteur explicite -> fichier non-compressé brut
            return Ok(Some(raw_data.to_vec()));
        }

        let mut positions = Vec::with_capacity(pos_count);
        for chunk in raw_data[..pos_count * 4].as_chunks::<4>().0.iter() {
            positions.push(u32::from_le_bytes(*chunk) as usize);
        }

        let mut output = Vec::with_capacity(block.size as usize);
        let sector_count = num_sectors;

        for i in 0..sector_count {
            if i + 1 >= positions.len() {
                break;
            }
            let s_start = positions[i];
            let s_end = positions[i + 1];
            if s_start > s_end || s_end > raw_data.len() {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "Positions de secteurs invalides"));
            }

            let sector_bytes = &raw_data[s_start..s_end];
            // TSK-312 : un secteur n'est compressé que si sa taille stockée est
            // STRICTEMENT inférieure à sa taille décompressée attendue (et non à
            // `sector_size` : le dernier secteur, ou un petit fichier mono-secteur,
            // est plus petit tout en étant stocké BRUT — 159 faux positifs détectés
            // par l'audit comparatif, ex. 1er octet 0x89 = magic PNG).
            let expected_plain = sector_size.min(block.size as usize - i * sector_size);
            if block.flags & MPQ_FILE_COMPRESS != 0 && sector_bytes.len() < expected_plain {
                let decompressed = decompress_sector(sector_bytes)?;
                output.extend_from_slice(&decompressed);
            } else {
                output.extend_from_slice(sector_bytes);
            }
        }

        output.truncate(block.size as usize);
        Ok(Some(output))
    }
}

// TSK-312 : plus aucun retour silencieux de données non décodées.
// Soit Ok(données décodées), soit Err(cause explicite). Le type de compression
// MPQ est un bitmask ; seuls 0x00 (brut) et 0x02 (zlib) sont implémentés —
// tout le reste (PKWARE 0x08, bzip2 0x10, Huffman 0x01, ADPCM 0x40/0x80,
// combinaisons) devient une erreur explicite au lieu d'octets bruts renvoyés
// comme s'ils étaient décodés.
fn decompress_sector(data: &[u8]) -> io::Result<Vec<u8>> {
    if data.is_empty() {
        return Ok(Vec::new());
    }

    let compression_type = data[0];
    match compression_type {
        0x00 => Ok(data.to_vec()),
        0x02 => {
            // Zlib
            let mut decoder = ZlibDecoder::new(&data[1..]);
            let mut out = Vec::new();
            decoder.read_to_end(&mut out)?;
            Ok(out)
        }
        other => Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!(
                "Type de compression MPQ non supporté : 0x{other:02X} (secteur de {} octets)",
                data.len()
            ),
        )),
    }
}

/// Clé de tri de priorité d'archive MPQ (plus grand = chargé plus tard = surcharge les précédents)
///
/// TSK-678 : ordre du client (et de WoWee, `discoverArchives`) : pour chaque
/// palier (`""`, `-2`..`-9`, `-a`..`-z`), le correctif de `Data` puis celui de
/// la langue (`patch-enUS-3` apres `patch-3`). Les correctifs de langue avaient
/// tous le meme rang (`patch-enUS*` lus comme la lettre `e`) : l'ordre de
/// lecture du dossier tranchait, et `patch-enUS.MPQ` -- le plus ancien --
/// servait ses DBC 3.0 a la place de ceux de `patch-enUS-3.MPQ` (3.3.5a).
fn archive_priority(filename: &str) -> (u32, u32) {
    let lower = filename.to_ascii_lowercase();
    if lower == "patch.mpq" {
        return (1, 2);
    }
    let Some(tag) = lower.strip_prefix("patch-").and_then(|t| t.strip_suffix(".mpq")) else {
        return (0, 0);
    };
    // `enus`, `enus-3` : une langue (quatre lettres) suivie ou non d'un palier.
    let est_langue = |l: &str| l.len() == 4 && l.chars().all(|c| c.is_ascii_alphabetic());
    let (langue, palier) = match tag.split_once('-') {
        Some((l, p)) if est_langue(l) => (true, p),
        None if est_langue(tag) => (true, ""),
        _ => (false, tag),
    };
    let rang = match palier.chars().next() {
        None => 1,
        Some(c) if c.is_ascii_digit() => c.to_digit(10).unwrap_or(0),
        Some(c) if c.is_ascii_alphabetic() => 10 + (c.to_ascii_lowercase() as u32 - 'a' as u32),
        _ => 0,
    };
    (1, rang * 2 + langue as u32)
}

/// TSK-1030 : `patch-4.mpq` a `patch-9.mpq` et `patch-a.mpq` a `patch-z.mpq` : correctifs ajoutes au client
/// 3.3.5a (pack HD), absents d'une installation d'origine.
fn est_un_correctif_hd(nom: &str) -> bool {
    let bas = nom.to_ascii_lowercase();
    let Some(tag) = bas.strip_prefix("patch-").and_then(|t| t.strip_suffix(".mpq")) else { return false };
    let mut c = tag.chars();
    matches!((c.next(), c.next()), (Some(x), None) if x.is_ascii_lowercase() || ('4'..='9').contains(&x))
}

/// `enUS`, `frFR`... : quatre lettres, deux minuscules puis deux majuscules.
pub fn est_un_dossier_de_langue(p: &Path) -> bool {
    let n = p.file_name().unwrap_or_default().to_string_lossy().to_string();
    let c: Vec<char> = n.chars().collect();
    c.len() == 4 && c[0].is_ascii_lowercase() && c[1].is_ascii_lowercase() && c[2].is_ascii_uppercase() && c[3].is_ascii_uppercase()
}

/// Langue du client : `SET locale "xxYY"` de `WTF/Config.wtf`, a cote de
/// `Data` ; `enUS` a defaut. TSK-1009 : publique pour le generateur d'assets.
pub fn langue_du_client(data_dir: &Path) -> String {
    let candidats = [data_dir.join("../WTF/Config.wtf"), data_dir.join("WTF/Config.wtf")];
    for c in candidats {
        let Ok(texte) = quest3d_plateforme::fs::read_to_string(&c) else { continue };
        for ligne in texte.lines() {
            let mut mots = ligne.split_whitespace();
            if mots.next().is_some_and(|m| m.eq_ignore_ascii_case("SET")) && mots.next().is_some_and(|m| m.eq_ignore_ascii_case("locale")) {
                if let Some(v) = mots.next() {
                    return v.trim_matches('"').to_string();
                }
            }
        }
    }
    "enUS".to_string()
}

/// TSK-931 : chemin du dossier `Data` du client WotLK pour les tests qui lisent les vraies
/// archives. Il vient de `QUEST3D_MPQ_CLIENT` ; sans elle, un chemin qui n'existe pas, et le
/// test se signale ignore (`[ignore]` sur stderr) au lieu de passer en silence.
/// TSK-1222 : un nom d'objet de `ItemDisplayInfo` fabrique depuis une DB2 4.4 est `fdid:<n>` : c'est deja le
/// chemin lisible par `MpqSet::read`. Sinon (3.3.5), `composer` donne les chemins candidats a partir du nom.
pub fn chemins_d_objet(nom: &str, composer: impl FnOnce(&str) -> Vec<String>) -> Vec<String> {
    if nom.starts_with("fdid:") {
        vec![nom.to_string()]
    } else {
        composer(nom)
    }
}

pub fn chemin_du_client_de_test() -> &'static str {
    static CACHE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| {
            quest3d_plateforme::env::var("QUEST3D_MPQ_CLIENT").ok().filter(|v| !v.trim().is_empty()).unwrap_or_else(|| {
                eprintln!("[ignore] QUEST3D_MPQ_CLIENT absent : les tests qui lisent le client WotLK ne verifient rien");
                "/QUEST3D_MPQ_CLIENT-absent/Data".to_string()
            })
        })
        .as_str()
}

/// TSK-931 : sous-dossier `enUS` du client de test.
pub fn chemin_enus_du_client_de_test() -> &'static str {
    static CACHE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| format!("{}/enUS", chemin_du_client_de_test())).as_str()
}

/// Ensemble de priorité d'archives MPQ montées
/// TSK-1192 : certains clients reconditionnes (WotLK HD) livrent une texture en `.tga` la ou les modeles
/// nomment un `.blp` (`RUGS\\BearRug`, tapis de la caserne de Hurlevent, dessine en aplat bleu). Le `.blp`
/// absent est alors fabrique depuis le `.tga` voisin.
fn blp_depuis_tga(name: &str, lire: impl Fn(&str) -> Option<Vec<u8>>) -> Option<Vec<u8>> {
    let base = name.strip_suffix(".blp").or_else(|| name.strip_suffix(".BLP")).or_else(|| name.strip_suffix(".Blp"))?;
    let tga = lire(&format!("{base}.tga"))?;
    let img = image::load_from_memory_with_format(&tga, image::ImageFormat::Tga).ok()?.to_rgba8();
    Some(blp::encoder_blp_rgba(img.as_raw(), img.width(), img.height()))
}

pub struct MpqSet {
    archives: Vec<(PathBuf, Arc<MpqArchive>)>,
    /// TSK-969 : pack de textures consulte avant les archives.
    /// TSK-969 : pack de textures, rechargeable a chaud (`recharger_les_remplacements`).
    remplacements: std::sync::RwLock<Option<remplacements::Remplacements>>,
    /// TSK-1276 : source d'un client moderne (CASC, `quest3d-donnees-cata`), consultee apres les archives
    /// (ou avant : `casc_devant`) ; sert aussi les noms `fdid:<n>`. Cette crate ne connait pas le CASC.
    casc: Option<Arc<dyn SourceModerne>>,
    /// TSK-1222 : le CASC est consulte avant les archives (ses fichiers masquent ceux du client 3.3.5).
    casc_devant: bool,
}

/// TSK-1276 (DEC-043) : fichiers d'un client moderne, fournis par `quest3d-donnees-cata` (CASC, DB2, DBC
/// fabriques, tuiles par `MAID`). `quest3d-mpq` reste la crate des archives MPQ (formats : `quest3d-formats`).
pub trait SourceModerne: Send + Sync {
    /// Un fichier par son nom (y compris les DBC 3.3.5 fabriques et les tuiles sans nom).
    fn lire(&self, nom: &str) -> Option<Vec<u8>>;
    fn contient(&self, nom: &str) -> bool;
    fn lire_fdid(&self, fdid: u32) -> Option<Vec<u8>>;
    fn contient_fdid(&self, fdid: u32) -> bool;
    /// FileDataID de la minicarte de la tuile (x, y) de `carte`.
    fn fdid_de_minicarte(&self, _carte: &str, _x: usize, _y: usize) -> Option<u32> {
        None
    }
}

/// TSK-313 : détecte les archives de sauvegarde locales (`backup-*.MPQ`,
/// ex. `backup-enUS.MPQ`) qui ne doivent jamais être montées en mode MPQ
/// forcé -- elles masqueraient les données officielles (recommandation
/// annexe TSK-311).
pub fn is_backup_archive(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .map(|n| n.to_ascii_lowercase().starts_with("backup-"))
        .unwrap_or(false)
}

impl MpqSet {
    pub fn open(data_dir: impl AsRef<Path>, extra_dirs: &[impl AsRef<Path>]) -> io::Result<Self> {
        Self::open_impl(data_dir, extra_dirs, false)
    }

    /// TSK-313 : variante de `open` excluant les archives `backup-*.MPQ` du
    /// montage -- utilisée par le mode `--data-source mpq` du client, où la
    /// source native doit être strictement celle des archives officielles.
    pub fn open_without_backups(data_dir: impl AsRef<Path>, extra_dirs: &[impl AsRef<Path>]) -> io::Result<Self> {
        Self::open_impl(data_dir, extra_dirs, true)
    }

    fn open_impl(data_dir: impl AsRef<Path>, extra_dirs: &[impl AsRef<Path>], exclude_backups: bool) -> io::Result<Self> {
        let mut dirs = vec![data_dir.as_ref().to_path_buf()];
        let direct_data = data_dir.as_ref().join("Data");
        if direct_data.existe() && direct_data.est_dossier() {
            dirs.push(direct_data);
        }
        let langue = langue_du_client(data_dir.as_ref());
        for ed in extra_dirs {
            // TSK-678 : les appelants passent tous les dossiers de langue
            // presents (`enUS`, `esES`...) ; seul celui du client est monte.
            let ed = ed.as_ref();
            if est_un_dossier_de_langue(ed) && !langue.eq_ignore_ascii_case(&ed.file_name().unwrap_or_default().to_string_lossy()) {
                continue;
            }
            dirs.push(ed.to_path_buf());
        }

        let mut paths = Vec::new();
        for dir in dirs {
            if let Ok(entries) = quest3d_plateforme::fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.est_fichier() && p.extension().map(|e| e.eq_ignore_ascii_case("mpq")).unwrap_or(false) {
                        if exclude_backups && is_backup_archive(&p) {
                            continue;
                        }
                        paths.push(p);
                    } else if p.est_dossier() {
                        // TSK-678 : le client ne monte que le dossier de sa
                        // langue (`SET locale` de `WTF/Config.wtf`). Monter
                        // aussi `esES` servait des tables espagnoles.
                        if est_un_dossier_de_langue(&p) && !langue.eq_ignore_ascii_case(&p.file_name().unwrap_or_default().to_string_lossy()) {
                            continue;
                        }
                        // Scan des sous-dossiers de locale (enUS, frFR...)
                        if let Ok(sub_entries) = quest3d_plateforme::fs::read_dir(&p) {
                            for sub in sub_entries.flatten() {
                                let sp = sub.path();
                                if sp.est_fichier() && sp.extension().map(|e| e.eq_ignore_ascii_case("mpq")).unwrap_or(false) {
                                    if exclude_backups && is_backup_archive(&sp) {
                                        continue;
                                    }
                                    paths.push(sp);
                                }
                            }
                        }
                    }
                }
            }
        }

        // Tri par priorité décroissante (le patch le plus haut est interrogé en premier)
        paths.sort_by(|a, b| {
            let name_a = a.file_name().unwrap_or_default().to_string_lossy();
            let name_b = b.file_name().unwrap_or_default().to_string_lossy();
            archive_priority(&name_b).cmp(&archive_priority(&name_a))
        });

        let mut archives = Vec::with_capacity(paths.len());
        for p in paths {
            match MpqArchive::open(&p) {
                Ok(archive) => {
                    archives.push((p, Arc::new(archive)));
                }
                Err(err) => {
                    eprintln!("Avertissement : Impossible d'ouvrir l'archive MPQ {:?} : {}", p, err);
                }
            }
        }

        // TSK-931 : un dossier absent ou sans la moindre archive n'est pas un client. Rendre `Ok`
        // avec zero archive laissait passer les gardes « client absent » des tests (qui
        // paniquaient ensuite sur la premiere lecture) et masquait une mauvaise configuration.
        if archives.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("aucune archive MPQ sous {}", data_dir.as_ref().display()),
            ));
        }

        Ok(Self { archives, remplacements: std::sync::RwLock::new(None), casc: None, casc_devant: false })
    }

    /// TSK-969 : monte le pack de textures de `dossier` (ignore s'il n'existe pas).
    pub fn avec_remplacements(self, dossier: &Path) -> Self {
        self.recharger_les_remplacements(dossier);
        self
    }

    /// TSK-969 (fin) : rebatit l'index du pack depuis `dossier` (vide ou absent : plus aucun
    /// remplacement) ; rend le nombre de fichiers du pack. Les textures deja chargees par les
    /// caches des chargeurs ne sont pas relues.
    pub fn recharger_les_remplacements(&self, dossier: &Path) -> usize {
        let r = remplacements::Remplacements::charger(dossier);
        let n = r.nombre();
        *self.remplacements.write().unwrap_or_else(|e| e.into_inner()) = (n > 0).then_some(r);
        n
    }

    /// Nombre de textures remplacees par le pack.
    pub fn nombre_de_remplacements(&self) -> usize {
        self.remplacements.read().unwrap_or_else(|e| e.into_inner()).as_ref().map(|r| r.nombre()).unwrap_or(0)
    }

    /// TSK-1276 : un jeu de fichiers fait du seul client moderne, sans archive MPQ (`quest3d_donnees_cata::ouvrir`).
    pub fn depuis_source_moderne(source: Arc<dyn SourceModerne>) -> Self {
        Self { archives: Vec::new(), remplacements: std::sync::RwLock::new(None), casc: Some(source), casc_devant: true }
    }

    /// TSK-1276 : ajoute un client moderne derriere les archives MPQ (`quest3d_donnees_cata::monter`).
    pub fn monter_source_moderne(&mut self, source: Arc<dyn SourceModerne>) {
        self.casc = Some(source);
    }

    /// TSK-1222 : le CASC passe devant les archives MPQ (fichiers Cata d'abord, 3.3.5 en repli).
    pub fn casc_devant(mut self) -> Self {
        self.casc_devant = true;
        self
    }

    /// TSK-1274 : le jeu de fichiers est un client moderne seul (CASC, aucune archive MPQ) : mode Cata. C'est la
    /// source qui le dit, pas le contenu d'une table (une table WotLK vide ne bascule plus vers la branche Cata).
    pub fn est_un_client_moderne(&self) -> bool {
        self.archives.is_empty() && self.casc.is_some()
    }

    pub fn a_un_casc(&self) -> bool {
        self.casc.is_some()
    }

    /// TSK-982 : un fichier par FileDataID (CASC seulement).
    pub fn read_fdid(&self, fdid: u32) -> Option<Vec<u8>> {
        self.casc.as_ref()?.lire_fdid(fdid)
    }

    pub fn read(&self, name: &str) -> Option<Vec<u8>> {
        self.read_brut(name).or_else(|| blp_depuis_tga(name, |t| self.read_brut(t)))
    }

    fn read_brut(&self, name: &str) -> Option<Vec<u8>> {
        if let Some(id) = name.strip_prefix("fdid:").and_then(|n| n.parse::<u32>().ok()) {
            return self.read_fdid(id);
        }
        if let Some(r) = self.remplacements.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
            if let Some(octets) = r.lire(name) {
                return Some(octets);
            }
        }
        if self.casc_devant {
            if let Some(o) = self.lire_dans_le_casc(name) {
                return Some(o);
            }
        }
        for (_, archive) in &self.archives {
            if let Ok(Some(data)) = archive.read_file(name) {
                return Some(data);
            }
        }
        if self.casc_devant {
            return None;
        }
        self.lire_dans_le_casc(name)
    }

    /// TSK-1386 : un fichier des seules archives MPQ (sans le CASC monte devant ou derriere).
    pub fn read_dans_les_archives(&self, name: &str) -> Option<Vec<u8>> {
        self.archives.iter().find_map(|(_, a)| a.read_file(name).ok().flatten())
    }

    fn lire_dans_le_casc(&self, name: &str) -> Option<Vec<u8>> {
        self.casc.as_ref()?.lire(name)
    }

    /// TSK-1260 : FileDataID de la minicarte de la tuile (x, y) de `carte` (client moderne).
    pub fn fdid_de_minicarte(&self, carte: &str, x: usize, y: usize) -> Option<u32> {
        self.casc.as_ref()?.fdid_de_minicarte(carte, x, y)
    }

    pub fn has_file(&self, name: &str) -> bool {
        if let Some(id) = name.strip_prefix("fdid:").and_then(|n| n.parse::<u32>().ok()) {
            return self.casc.as_ref().is_some_and(|c| c.contient_fdid(id));
        }
        self.remplacements.read().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|r| r.contient(name))
            || self.archives.iter().any(|(_, a)| a.has_file(name))
            || self.casc.as_ref().is_some_and(|c| c.contient(name))
    }

    pub fn archive_count(&self) -> usize {
        self.archives.len()
    }

    /// TSK-1009 : union des `(listfile)` des archives montees (noms tels que l'archive les donne,
    /// separateur `\\`), sans doublon a la casse pres.
    pub fn liste_des_fichiers(&self) -> Vec<String> {
        let mut vus = std::collections::HashSet::new();
        let mut noms = Vec::new();
        for (_, a) in &self.archives {
            let Ok(Some(liste)) = a.read_file("(listfile)") else { continue };
            for ligne in String::from_utf8_lossy(&liste).lines() {
                let nom = ligne.split(';').next().unwrap_or("").trim().replace('/', "\\");
                if !nom.is_empty() && vus.insert(nom.to_ascii_lowercase()) {
                    noms.push(nom);
                }
            }
        }
        noms
    }

    /// TSK-1009 : chemins des archives montees, de la plus prioritaire a la moins prioritaire.
    pub fn chemins_des_archives(&self) -> Vec<&Path> {
        self.archives.iter().map(|(p, _)| p.as_path()).collect()
    }

    /// TSK-1030 : le meme jeu sans les correctifs HD (`patch-4..9`, `patch-a..z` hors langue), comme le
    /// profil `wotlk-stock` du compilateur Python (`calculate_mpq_priority`, `is_hd=False`).
    pub fn sans_correctifs_hd(&self) -> Self {
        let archives = self.archives.iter().filter(|(p, _)| !est_un_correctif_hd(&p.file_name().unwrap_or_default().to_string_lossy())).cloned().collect();
        Self { archives, remplacements: std::sync::RwLock::new(None), casc: self.casc.clone(), casc_devant: self.casc_devant }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-1192 : un `.blp` absent se lit depuis le `.tga` du meme nom, en vraie texture BLP.
    #[test]
    fn un_blp_absent_se_lit_depuis_son_tga() {
        let mut tga = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(4, 2, image::Rgba([120, 80, 40, 255])).write_to(&mut tga, image::ImageFormat::Tga).unwrap();
        let tga = tga.into_inner();
        let lire = |n: &str| (n == r"RUGS\BearRug.tga").then(|| tga.clone());
        let blp = blp_depuis_tga(r"RUGS\BearRug.blp", lire).expect("blp fabrique");
        let (rgba, w, h) = blp::decode_blp(&blp).unwrap();
        assert_eq!((w, h, &rgba[0..4]), (4, 2, &[120, 80, 40, 255][..]));
        assert!(blp_depuis_tga(r"RUGS\Autre.blp", |n: &str| (n == r"RUGS\BearRug.tga").then(|| tga.clone())).is_none());
    }

    #[test]
    fn tsk1030_correctifs_hd_reconnus() {
        for n in ["patch-4.mpq", "patch-9.MPQ", "patch-a.mpq", "patch-G.mpq", "patch-z.mpq"] {
            assert!(est_un_correctif_hd(n), "{n}");
        }
        for n in ["patch.MPQ", "patch-2.MPQ", "patch-3.MPQ", "patch-enUS-3.MPQ", "patch-enUS.MPQ", "common.MPQ", "patch-j.mpq.disabled"] {
            assert!(!est_un_correctif_hd(n), "{n}");
        }
    }

    /// TSK-678 : ordre du client, du moins prioritaire au plus prioritaire.
    #[test]
    fn les_correctifs_de_langue_suivent_leur_palier() {
        let ordre = [
            "common.MPQ", "patch.MPQ", "patch-enUS.MPQ", "patch-2.MPQ", "patch-enUS-2.MPQ",
            "patch-3.MPQ", "patch-enUS-3.MPQ", "patch-a.mpq", "patch-G.mpq", "patch-z.mpq",
        ];
        for paire in ordre.windows(2) {
            assert!(archive_priority(paire[0]) < archive_priority(paire[1]), "{} doit ceder a {}", paire[0], paire[1]);
        }
    }

    #[test]
    fn test_read_real_wotlk_mpq() {
        let wotlk_data = crate::chemin_du_client_de_test();
        let wotlk_enus = crate::chemin_enus_du_client_de_test();

        if !Path::new(wotlk_data).existe() {
            eprintln!("Dossier WotLK non trouvé sur ce poste, test ignoré");
            return;
        }

        let mpq_set = MpqSet::open(wotlk_data, &[wotlk_enus]).expect("Ouverture MpqSet WotLK");
        println!("Archives MPQ ouvertes : {}", mpq_set.archive_count());
        assert!(mpq_set.archive_count() > 0);

        // Test de lecture de CreatureDisplayInfo.dbc
        let dbc_bytes = mpq_set.read(r"DBFilesClient\CreatureDisplayInfo.dbc");
        assert!(dbc_bytes.is_some(), "CreatureDisplayInfo.dbc doit être lu depuis les MPQ");
        let dbc = dbc_bytes.unwrap();
        assert_eq!(&dbc[0..4], b"WDBC");
        let dbc_table = dbc::DbcTable::parse(&dbc).expect("Parsing CreatureDisplayInfo.dbc");
        println!("DBC parsé : {} enregistrements, {} champs par ligne (taille ligne: {} octets)", dbc_table.record_count, dbc_table.field_count, dbc_table.record_size);
        assert!(dbc_table.record_count > 10000);
        let row_opt = dbc_table.get_row(4124); // Wolf Diseased display_id
        assert!(row_opt.is_some(), "Le display_id 4124 doit être présent dans CreatureDisplayInfo.dbc");
        let row = row_opt.unwrap();
        println!("Display 4124 ModelData ID: {}, Skin: '{}'", row.get_u32(1), row.get_string(6));

        // Test de lecture de la texture du loup malade
        let tex_bytes = mpq_set.read(r"Creature\Wolf\WolfSkinDiseased.blp");
        assert!(tex_bytes.is_some(), "WolfSkinDiseased.blp doit être lu depuis les MPQ");
        let tex = tex_bytes.unwrap();
        assert_eq!(&tex[0..4], b"BLP2");
        println!("WolfSkinDiseased.blp lu avec succès : {} octets", tex.len());

        // Test de lecture de Spell.dbc (3.3.5a, 234 colonnes : nom enUS en 136, TSK-678)
        let spell_dbc_bytes = mpq_set.read(r"DBFilesClient\Spell.dbc").expect("Spell.dbc présent");
        let spell_table = dbc::DbcTable::parse(&spell_dbc_bytes).expect("Parsing Spell.dbc");
        println!("Spell.dbc parsé : {} sorts, {} champs", spell_table.record_count, spell_table.field_count);
        if let Some(row) = spell_table.get_row(100) { // Charge
            println!("Sort 100 Nom: '{}', Rang: '{}', Desc: '{}'", row.get_string(136), row.get_string(153), row.get_string(170));
            assert_eq!(row.get_string(136), "Charge");
        }
        if let Some(row) = spell_table.get_row(772) { // Rend
            println!("Sort 772 Nom: '{}', Rang: '{}'", row.get_string(136), row.get_string(153));
            assert_eq!(row.get_string(136), "Rend");
        }
        if let Some(row) = spell_table.get_row(78) { // Heroic Strike
            println!("Sort 78 Nom: '{}', Rang: '{}'", row.get_string(136), row.get_string(153));
            assert_eq!(row.get_string(136), "Heroic Strike");
        }

        // Test de lecture de SpellIcon.dbc
        if let Some(icon_dbc_bytes) = mpq_set.read(r"DBFilesClient\SpellIcon.dbc") {
            let icon_table = dbc::DbcTable::parse(&icon_dbc_bytes).expect("Parsing SpellIcon.dbc");
            println!("SpellIcon.dbc parsé : {} entrées, {} champs", icon_table.record_count, icon_table.field_count);
            if let Some(row) = icon_table.get_row_by_index(0) {
                println!("SpellIcon row 0: ID={}, f1='{}'", row.get_u32(0), row.get_string(1));
            }
            if let Some(row) = icon_table.get_row(1) {
                println!("SpellIcon ID 1: f1='{}'", row.get_string(1));
            }
            if let Some(spell_row) = spell_table.get_row(100) { // Charge
                let icon_id = spell_row.get_u32(133);
                println!("Charge SpellIconID: {}", icon_id);
                if let Some(icon_row) = icon_table.get_row(icon_id) {
                    let path = icon_row.get_string(1);
                    println!("Charge icon path: '{}'", path);
                    let full_path = format!("{}.blp", path);
                    let blp_data = mpq_set.read(&full_path);
                    println!("Read {}: is_some={}", full_path, blp_data.is_some());
                    if let Some(b) = blp_data {
                        let parsed = blp::BlpImage::parse(&b).expect("Parse charge icon");
                        println!("Charge icon parsed: {}x{}, format={:?}", parsed.width, parsed.height, parsed.format);
                    }
                }
            }
        }



        // Test de lecture de ItemDisplayInfo.dbc
        if let Some(item_dbc_bytes) = mpq_set.read(r"DBFilesClient\ItemDisplayInfo.dbc") {
            let item_table = dbc::DbcTable::parse(&item_dbc_bytes).expect("Parsing ItemDisplayInfo.dbc");
            println!("ItemDisplayInfo.dbc parsé : {} entrées, {} champs", item_table.record_count, item_table.field_count);
            for idx in 0..30 {
                if let Some(row) = item_table.get_row_by_index(idx) {
                    let icon_name = row.get_string(5);
                    if !icon_name.is_empty() {
                        let full_path = format!(r"Interface\Icons\{}.blp", icon_name);
                        let exists = mpq_set.has_file(&full_path);
                        println!("ItemDisplay row {} (ID={}) icon: '{}', full='{}', exists={}", idx, row.get_u32(0), icon_name, full_path, exists);
                    }
                }
            }

        }


        // Test de lecture des icônes PaperDoll
        let paperdoll_head = mpq_set.read(r"Interface\PaperDoll\UI-PaperDoll-Slot-Head.blp");
        println!("PaperDoll UI-PaperDoll-Slot-Head.blp lu : is_some={}", paperdoll_head.is_some());
        if let Some(b) = paperdoll_head {
            let parsed = blp::BlpImage::parse(&b).expect("Parse PaperDoll head");
            println!("PaperDoll head: {}x{}, format={:?}", parsed.width, parsed.height, parsed.format);
        }

        let blp = blp::BlpImage::parse(&tex).expect("Décodage BLP WolfSkinDiseased");
        println!("Texture décodée : {}x{}, format={:?}, {} octets VRAM", blp.width, blp.height, blp.format, blp.mip_data.len());
        assert_eq!(blp.width, 512);
        assert_eq!(blp.height, 512);
        assert_eq!(blp.format, blp::BlpFormat::Dxt3);
    }

    /// TSK-313 : les archives `backup-*.MPQ` (casse quelconque) sont détectées
    /// pour exclusion du montage en mode MPQ forcé ; les archives officielles
    /// et les `.disabled` ne sont pas concernées.
    #[test]
    fn test_is_backup_archive() {
        assert!(is_backup_archive(Path::new("/Data/enUS/backup-enUS.MPQ")));
        assert!(is_backup_archive(Path::new("/Data/Backup-Common.mpq")));
        assert!(!is_backup_archive(Path::new("/Data/common.MPQ")));
        assert!(!is_backup_archive(Path::new("/Data/patch-V.mpq")));
        assert!(!is_backup_archive(Path::new("/Data/patch-j.mpq.disabled")));
    }

    /// TSK-312 (b) : un type de compression inconnu doit être rejeté par une
    /// erreur explicite — plus aucun fallback renvoyant les octets bruts.
    #[test]
    fn test_unknown_compression_type_is_rejected() {
        let err = decompress_sector(&[0x10, 0xAA, 0xBB, 0xCC]).expect_err("bzip2 (0x10) non supporté doit être une erreur");
        assert_eq!(err.kind(), io::ErrorKind::Unsupported);
        assert!(err.to_string().contains("0x10"));

        for unknown in [0x01u8, 0x08, 0x40, 0x80, 0x12] {
            assert!(
                decompress_sector(&[unknown, 0x00, 0x01]).is_err(),
                "le type de compression 0x{unknown:02X} doit être rejeté"
            );
        }

        // Les types gérés restent acceptés.
        assert_eq!(decompress_sector(&[0x00, 1, 2, 3]).unwrap(), vec![0x00, 1, 2, 3]);
    }

    /// TSK-312 (a) : rejeu du cas multi-secteurs NON compressé — les MP3 de
    /// patch-V.mpq n'ont pas de table de positions et doivent se lire en
    /// contigu (avant : « Positions de secteurs invalides »).
    #[test]
    fn test_uncompressed_multisector_patch_v() {
        let patch_v = format!("{}/patch-V.mpq", crate::chemin_du_client_de_test());
        if !Path::new(&patch_v).existe() {
            eprintln!("patch-V.mpq non trouvé sur ce poste, test ignoré");
            return;
        }

        let archive = MpqArchive::open(patch_v).expect("Ouverture patch-V.mpq");

        // Repère les MP3 via le (listfile) interne de l'archive.
        let Some(listfile) = archive.read_file("(listfile)").expect("Lecture (listfile)") else {
            eprintln!("Pas de (listfile) dans patch-V.mpq, test ignoré");
            return;
        };
        let mp3s: Vec<String> = listfile
            .split(|&b| b == b'\n')
            .filter_map(|line| {
                let s = String::from_utf8_lossy(line).trim().trim_matches('\r').to_string();
                if s.to_ascii_lowercase().ends_with(".mp3") { Some(s) } else { None }
            })
            .collect();
        assert!(!mp3s.is_empty(), "patch-V.mpq doit contenir des MP3 dans son (listfile)");

        let mut checked = 0;
        for name in mp3s.iter().take(10) {
            let data = archive
                .read_file(name)
                .unwrap_or_else(|e| panic!("Lecture de {name} (multi-secteurs non compressé) : {e}"))
                .unwrap_or_else(|| panic!("{name} listé mais illisible"));
            assert!(!data.is_empty(), "{name} lu vide");
            checked += 1;
        }
        println!("patch-V.mpq : {} MP3 multi-secteurs non compressés lus sans erreur", checked);
        assert!(checked > 0);
    }
}



#[cfg(test)]
mod sonde_tsk678 {
    use super::*;
    /// `SONDE_TABLE=Spell SONDE_IDS=100,772 SONDE_COLS=0,133,136,153` :
    /// valeur brute (entier) et chaine de chaque colonne.
    #[test]
    #[ignore]
    fn colonnes() {
        let base = crate::chemin_du_client_de_test();
        let set = MpqSet::open(base, &[] as &[&str]).unwrap();
        let table = quest3d_plateforme::env::var("SONDE_TABLE").unwrap();
        let o = set.read(&format!("DBFilesClient\\{table}.dbc")).unwrap();
        let t = dbc::DbcTable::parse(&o).unwrap();
        let cols: Vec<usize> = match quest3d_plateforme::env::var("SONDE_COLS") {
            Ok(c) => c.split(',').map(|x| x.parse().unwrap()).collect(),
            Err(_) => (0..t.field_count).collect(),
        };
        let ids: Vec<Option<u32>> = match quest3d_plateforme::env::var("SONDE_IDS") {
            Ok(c) => c.split(',').map(|x| x.parse().ok()).collect(),
            Err(_) => (0..3).map(|_| None).collect(),
        };
        println!("TABLE {table} {}x{}", t.field_count, t.record_count);
        for (n, id) in ids.iter().enumerate() {
            let r = match id { Some(i) => t.get_row(*i), None => t.get_row_by_index(n) };
            let Some(r) = r else { println!("LIGNE {id:?} absente"); continue };
            let v: Vec<String> = cols.iter().map(|&c| {
                let s = r.get_string(c);
                if !s.is_empty() && s.len() < 80 && s.chars().all(|x| !x.is_control()) { format!("{c}={}|'{}'", r.get_i32(c), s) } else { format!("{c}={}", r.get_i32(c)) }
            }).collect();
            println!("LIGNE {}", v.join(" "));
        }
    }

    #[test]
    #[ignore]
    fn qui_sert_quoi() {
        let base = crate::chemin_du_client_de_test();
        let extra: Vec<String> = ["enUS", "frFR", "deDE", "esES", "ruRU"].iter().map(|l| format!("{base}/{l}")).collect();
        let set = MpqSet::open(base, &extra).unwrap();
        let noms = "AnimationData AreaTable BankBagSlotPrices BattlemasterList CharacterFacialHairStyles CharHairGeosets CharSections ChrClasses ChrRaces CreatureDisplayInfo CreatureDisplayInfoExtra CreatureModelData Faction GameObjectDisplayInfo GlyphProperties gtCombatRatings HelmetGeosetVisData ItemDisplayInfo LFGDungeons Map QuestSort SkillLine SkillLineAbility SoundEntries Spell SpellIcon Stationery Talent TalentTab TaxiNodes ZoneMusic SpellVisual SpellVisualKit SpellVisualEffectName SpellVisualKitModelAttach WorldMapArea WorldMapContinent WorldMapOverlay ItemSet Item";
        for nom in noms.split_whitespace() {
            let f = format!("DBFilesClient\\{nom}.dbc");
            let mut qui = None;
            for (p, a) in &set.archives {
                if let Ok(Some(o)) = a.read_file(&f) {
                    let t = dbc::DbcTable::parse(&o).unwrap();
                    qui = Some(format!("{} {}x{}", p.file_name().unwrap().to_string_lossy(), t.field_count, t.record_count));
                    break;
                }
            }
            println!("SERT {nom}: {qui:?}");
        }
    }
}
