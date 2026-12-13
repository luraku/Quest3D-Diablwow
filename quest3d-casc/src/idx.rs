//! Lecture des fichiers `.idx` locaux (IDX Journal v7) : mappent une clé
//! d'encodage tronquée à 9 octets vers un emplacement (archive `data.NNN` +
//! offset). Cf. `cascette-rs/docs/src/client/local-storage.md`.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy)]
pub struct ArchiveLocation {
    pub archive_id: u16,
    pub archive_offset: u32,
    pub size: u32,
}

/// Table de correspondance EKey (préfixe 9 octets) -> emplacement d'archive,
/// fusionnée depuis tous les fichiers `.idx` d'une installation.
#[derive(Default)]
pub struct IdxTable {
    entries: HashMap<[u8; 9], ArchiveLocation>,
}

#[derive(Debug)]
pub enum IdxError {
    Io(std::io::Error),
    TooShort,
    UnsupportedKeySize(u8),
}

impl std::fmt::Display for IdxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "erreur I/O: {e}"),
            Self::TooShort => write!(f, "fichier .idx tronqué"),
            Self::UnsupportedKeySize(n) => write!(f, "taille de clé .idx non gérée: {n}"),
        }
    }
}

impl std::error::Error for IdxError {}

impl IdxTable {
    /// Charge tous les `.idx` d'un dossier `Data/data` et fusionne leurs
    /// entrées (les fichiers plus récents, triés par nom, écrasent les plus
    /// anciens en cas de collision de clé, comme le ferait le client).
    pub fn load_dir(data_dir: &Path) -> Result<Self, IdxError> {
        let mut idx_paths: Vec<_> = fs::read_dir(data_dir)
            .map_err(IdxError::Io)?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("idx"))
            .collect();
        idx_paths.sort();

        let mut table = IdxTable::default();
        for path in idx_paths {
            table.load_file(&path)?;
        }
        Ok(table)
    }

    fn load_file(&mut self, path: &Path) -> Result<(), IdxError> {
        let data = fs::read(path).map_err(IdxError::Io)?;
        if data.len() < 8 + 16 {
            return Err(IdxError::TooShort);
        }

        // [GuardedBlockHeader header] (8) + [IndexHeaderV2] (16, little-endian) :
        // version(2) bucket(1) extra_bytes(1) encoded_size_length(1)
        // storage_offset_length(1) ekey_length(1) file_offset_bits(1) segment_size(8)
        let header_block_size = u32::from_le_bytes([data[0], data[1], data[2], data[3]]) as usize;
        let ekey_length = data[8 + 6];
        if ekey_length != 9 && ekey_length != 16 {
            return Err(IdxError::UnsupportedKeySize(ekey_length));
        }
        let entry_size = ekey_length as usize + 5 + 4;

        // Après le header guardé (8 + header_block_size), 8 octets de
        // padding/hash, puis le [GuardedBlockHeader entries] (8) suivi des
        // entrées elles-mêmes.
        let mut pos = 8 + header_block_size;
        if pos + 8 + 8 > data.len() {
            return Err(IdxError::TooShort);
        }
        pos += 8; // padding
        let entry_block_size = u32::from_le_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]]) as usize;
        pos += 8; // guarded header des entrées (taille + hash)

        if pos + entry_block_size > data.len() {
            return Err(IdxError::TooShort);
        }
        let entry_data = &data[pos..pos + entry_block_size];

        let mut off = 0;
        while off + entry_size <= entry_data.len() {
            let key_bytes = &entry_data[off..off + ekey_length as usize];
            if key_bytes.iter().any(|&b| b != 0) {
                let loc_off = off + ekey_length as usize;
                let archive_id_hi = entry_data[loc_off] as u16;
                let packed = u32::from_be_bytes([
                    entry_data[loc_off + 1],
                    entry_data[loc_off + 2],
                    entry_data[loc_off + 3],
                    entry_data[loc_off + 4],
                ]);
                let archive_id = (archive_id_hi << 2) | u16::try_from(packed >> 30).unwrap_or(0);
                let archive_offset = packed & 0x3FFF_FFFF;
                let size_off = loc_off + 5;
                let size = u32::from_le_bytes([
                    entry_data[size_off],
                    entry_data[size_off + 1],
                    entry_data[size_off + 2],
                    entry_data[size_off + 3],
                ]);

                let mut key = [0u8; 9];
                key.copy_from_slice(&key_bytes[..9]);
                self.entries.insert(
                    key,
                    ArchiveLocation {
                        archive_id,
                        archive_offset,
                        size,
                    },
                );
            }
            off += entry_size;
        }

        Ok(())
    }

    pub fn lookup(&self, ekey: &[u8]) -> Option<ArchiveLocation> {
        if ekey.len() < 9 {
            return None;
        }
        let mut key = [0u8; 9];
        key.copy_from_slice(&ekey[..9]);
        self.entries.get(&key).copied()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}
