//! Parsing du fichier `encoding` NGDP : table CKey -> EKey(s), organisée en
//! pages triées avec un index de pages. Cf.
//! `cascette-rs/docs/src/formats/encoding.md`.

use std::collections::HashMap;

#[derive(Debug)]
pub enum EncodingError {
    TooShort,
    BadMagic,
    UnsupportedVersion(u8),
}

impl std::fmt::Display for EncodingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooShort => write!(f, "fichier encoding tronqué"),
            Self::BadMagic => write!(f, "magic encoding invalide"),
            Self::UnsupportedVersion(v) => write!(f, "version encoding non gérée: {v}"),
        }
    }
}

impl std::error::Error for EncodingError {}

pub struct EncodingFile {
    /// CKey (16 octets) -> première EKey (16 octets) associée.
    ckey_to_ekey: HashMap<[u8; 16], [u8; 16]>,
    /// TSK-1100 : EKey suivantes des CKey qui en ont plusieurs (une seule peut etre sur disque).
    autres_ekeys: HashMap<[u8; 16], Vec<[u8; 16]>>,
}

impl EncodingFile {
    pub fn parse(data: &[u8]) -> Result<Self, EncodingError> {
        if data.len() < 22 {
            return Err(EncodingError::TooShort);
        }
        if &data[0..2] != b"EN" {
            return Err(EncodingError::BadMagic);
        }
        let version = data[2];
        if version != 1 {
            return Err(EncodingError::UnsupportedVersion(version));
        }
        let ckey_size = data[3] as usize;
        let ekey_size = data[4] as usize;
        let ckey_page_size_kb = u16::from_be_bytes([data[5], data[6]]) as usize;
        let _ekey_page_size_kb = u16::from_be_bytes([data[7], data[8]]) as usize;
        let ckey_page_count = u32::from_be_bytes([data[9], data[10], data[11], data[12]]) as usize;
        let _ekey_page_count = u32::from_be_bytes([data[13], data[14], data[15], data[16]]) as usize;
        let espec_size = u32::from_be_bytes([data[18], data[19], data[20], data[21]]) as usize;

        let mut pos = 22 + espec_size;

        // Index des pages CKey : ckey_size + 16 (md5) par page.
        let page_index_entry_size = ckey_size + 16;
        let ckey_page_index_end = pos + ckey_page_count * page_index_entry_size;
        if ckey_page_index_end > data.len() {
            return Err(EncodingError::TooShort);
        }
        pos = ckey_page_index_end;

        let ckey_page_bytes = ckey_page_size_kb * 1024;
        let mut ckey_to_ekey = HashMap::new();
        let mut autres_ekeys = HashMap::new();

        for _ in 0..ckey_page_count {
            if pos + ckey_page_bytes > data.len() {
                return Err(EncodingError::TooShort);
            }
            let page = &data[pos..pos + ckey_page_bytes];
            parse_ckey_page(page, ckey_size, ekey_size, &mut ckey_to_ekey, &mut autres_ekeys);
            pos += ckey_page_bytes;
        }

        Ok(Self { ckey_to_ekey, autres_ekeys })
    }

    pub fn lookup(&self, ckey: &[u8]) -> Option<[u8; 16]> {
        if ckey.len() != 16 {
            return None;
        }
        let mut key = [0u8; 16];
        key.copy_from_slice(ckey);
        self.ckey_to_ekey.get(&key).copied()
    }

    /// Toutes les EKey de `ckey`, la premiere d'abord.
    pub fn lookup_all(&self, ckey: &[u8; 16]) -> Vec<[u8; 16]> {
        let mut v: Vec<[u8; 16]> = self.ckey_to_ekey.get(ckey).copied().into_iter().collect();
        v.extend(self.autres_ekeys.get(ckey).into_iter().flatten().copied());
        v
    }

    pub fn len(&self) -> usize {
        self.ckey_to_ekey.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ckey_to_ekey.is_empty()
    }
}

fn parse_ckey_page(
    page: &[u8],
    ckey_size: usize,
    ekey_size: usize,
    out: &mut HashMap<[u8; 16], [u8; 16]>,
    autres: &mut HashMap<[u8; 16], Vec<[u8; 16]>>,
) {
    let mut pos = 0;
    while pos < page.len() {
        let ekey_count = page[pos] as usize;
        if ekey_count == 0 {
            // Entrée de bourrage/fin de page.
            break;
        }
        let entry_end = pos + 1 + 5 + ckey_size + ekey_size * ekey_count;
        if entry_end > page.len() {
            break;
        }
        let ckey_bytes = &page[pos + 1 + 5..pos + 1 + 5 + ckey_size];
        let first_ekey = &page[pos + 1 + 5 + ckey_size..pos + 1 + 5 + ckey_size + ekey_size];

        if ckey_size == 16 && ekey_size == 16 {
            let mut ckey = [0u8; 16];
            ckey.copy_from_slice(ckey_bytes);
            let mut ekey = [0u8; 16];
            ekey.copy_from_slice(first_ekey);
            out.insert(ckey, ekey);
            for k in 1..ekey_count {
                let debut = pos + 1 + 5 + ckey_size + ekey_size * k;
                let mut e = [0u8; 16];
                e.copy_from_slice(&page[debut..debut + 16]);
                autres.entry(ckey).or_default().push(e);
            }
        }

        pos = entry_end;
    }
}
