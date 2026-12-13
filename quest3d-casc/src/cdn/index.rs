//! Parsing des index d'archives CASC CDN (`.index`).
//! Format : blocs de 4 Ko contenant les entrées (EKey -> taille + offset),
//! suivis de la TOC (Table des matières) et du footer (métadonnées).

use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CdnIndexLocation {
    pub archive_index: Option<u16>,
    pub offset: u64,
    pub size: u32,
}

#[derive(Debug)]
pub enum CdnIndexError {
    TooShort,
    InvalidFooter,
    UnsupportedVersion(u8),
    UnsupportedOffsetBytes(u8),
    UnsupportedKeyLength(u8),
}

impl std::fmt::Display for CdnIndexError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooShort => write!(f, "fichier .index trop court"),
            Self::InvalidFooter => write!(f, "footer .index invalide"),
            Self::UnsupportedVersion(v) => write!(f, "version .index non supportée: {v}"),
            Self::UnsupportedOffsetBytes(b) => write!(f, "taille offset .index non supportée: {b}"),
            Self::UnsupportedKeyLength(l) => write!(f, "longueur EKey .index non supportée: {l}"),
        }
    }
}

impl std::error::Error for CdnIndexError {}

/// Table d'index CDN parsée
#[derive(Default, Debug, Clone)]
pub struct CdnArchiveIndex {
    /// EKey (16 octets) -> emplacement
    entries: HashMap<[u8; 16], CdnIndexLocation>,
}

impl CdnArchiveIndex {
    pub fn parse(data: &[u8]) -> Result<Self, CdnIndexError> {
        if data.len() < 28 {
            return Err(CdnIndexError::TooShort);
        }

        // Lire footer_hash_bytes à offset -13 depuis la fin
        let footer_hash_bytes = data[data.len() - 13];
        let footer_size = 20 + footer_hash_bytes as usize;
        if data.len() < footer_size {
            return Err(CdnIndexError::TooShort);
        }

        let footer_start = data.len() - footer_size;
        let footer_data = &data[footer_start..footer_start + 20];

        let version = footer_data[8];
        if version > 1 {
            return Err(CdnIndexError::UnsupportedVersion(version));
        }

        let page_size_kb = footer_data[11];
        let page_size = if page_size_kb == 0 { 4096 } else { (page_size_kb as usize) * 1024 };
        let offset_bytes = footer_data[12];
        let size_bytes = footer_data[13];
        let ekey_length = footer_data[14];
        let element_count = u32::from_le_bytes([
            footer_data[16],
            footer_data[17],
            footer_data[18],
            footer_data[19],
        ]) as usize;

        if ekey_length != 16 && ekey_length != 9 {
            return Err(CdnIndexError::UnsupportedKeyLength(ekey_length));
        }
        if size_bytes != 4 {
            return Err(CdnIndexError::InvalidFooter);
        }
        if ![4, 5, 6].contains(&offset_bytes) {
            return Err(CdnIndexError::UnsupportedOffsetBytes(offset_bytes));
        }

        let record_size = ekey_length as usize + size_bytes as usize + offset_bytes as usize;
        let records_per_block = page_size / record_size;
        if records_per_block == 0 {
            return Err(CdnIndexError::InvalidFooter);
        }

        let block_count = element_count.div_ceil(records_per_block);

        let mut entries = HashMap::with_capacity(element_count);

        for block_idx in 0..block_count {
            let block_offset = block_idx * page_size;
            if block_offset >= data.len() {
                break;
            }
            let block_end = (block_offset + page_size).min(data.len());
            let block_data = &data[block_offset..block_end];

            let mut pos = 0;
            while pos + record_size <= block_data.len() {
                let rec = &block_data[pos..pos + record_size];
                let key_bytes = &rec[..ekey_length as usize];

                // Fin du bloc si padding à 0
                if key_bytes.iter().all(|&b| b == 0) {
                    break;
                }

                let size_pos = ekey_length as usize;
                let size = u32::from_be_bytes([
                    rec[size_pos],
                    rec[size_pos + 1],
                    rec[size_pos + 2],
                    rec[size_pos + 3],
                ]);

                let off_pos = size_pos + 4;
                let (offset, archive_index) = match offset_bytes {
                    4 => {
                        let off = u32::from_be_bytes([
                            rec[off_pos],
                            rec[off_pos + 1],
                            rec[off_pos + 2],
                            rec[off_pos + 3],
                        ]);
                        (off as u64, None)
                    }
                    5 => {
                        let mut bytes = [0u8; 8];
                        bytes[3..].copy_from_slice(&rec[off_pos..off_pos + 5]);
                        (u64::from_be_bytes(bytes), None)
                    }
                    6 => {
                        let arch_idx = u16::from_be_bytes([rec[off_pos], rec[off_pos + 1]]);
                        let off = u32::from_be_bytes([
                            rec[off_pos + 2],
                            rec[off_pos + 3],
                            rec[off_pos + 4],
                            rec[off_pos + 5],
                        ]);
                        (off as u64, Some(arch_idx))
                    }
                    _ => unreachable!(),
                };

                let mut full_key = [0u8; 16];
                full_key[..ekey_length as usize].copy_from_slice(key_bytes);

                entries.insert(
                    full_key,
                    CdnIndexLocation {
                        archive_index,
                        offset,
                        size,
                    },
                );

                pos += record_size;
            }
        }

        Ok(Self { entries })
    }

    pub fn lookup(&self, ekey: &[u8]) -> Option<CdnIndexLocation> {
        if ekey.len() < 16 {
            let mut full = [0u8; 16];
            full[..ekey.len()].copy_from_slice(ekey);
            return self.entries.get(&full).copied();
        }
        let mut key = [0u8; 16];
        key.copy_from_slice(&ekey[..16]);
        self.entries.get(&key).copied()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn merge(&mut self, other: CdnArchiveIndex) {
        self.entries.extend(other.entries);
    }
}
