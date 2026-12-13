//! Parsing du fichier `root` NGDP : catalogue FileDataID/nom -> CKey,
//! organisé en blocs par (locale, content_flags). Cf.
//! `cascette-rs/docs/src/formats/root.md`. Gère les versions 2 à 4
//! (magic `MFST`/`TSFM`) — la version 1 (pré-30080, sans magic) n'est pas
//! implémentée, non rencontrée sur les builds CASC modernes.

use std::collections::HashMap;

#[derive(Debug)]
pub enum RootError {
    TooShort,
    UnsupportedFormat,
}

impl std::fmt::Display for RootError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooShort => write!(f, "fichier root tronqué"),
            Self::UnsupportedFormat => write!(f, "format root non reconnu (pas de magic MFST/TSFM)"),
        }
    }
}

impl std::error::Error for RootError {}

pub struct RootFile {
    /// FileDataID -> CKey (16 octets)
    pub by_file_data_id: HashMap<u32, [u8; 16]>,
    /// name_hash (Jenkins96) -> FileDataID, pour les blocs qui portent des
    /// noms (flag `NoNameHash` absent).
    pub by_name_hash: HashMap<u64, u32>,
    /// TSK-1100 : les autres CKey d'un meme FileDataID (un bloc par langue : une installation
    /// frFR n'a sur disque que sa variante, pas forcement celle du premier bloc).
    pub variantes: HashMap<u32, Vec<[u8; 16]>>,
}

const FLAG_NO_NAME_HASH: u32 = 0x1000_0000;

impl RootFile {
    pub fn parse(data: &[u8]) -> Result<Self, RootError> {
        if data.len() < 4 {
            return Err(RootError::TooShort);
        }
        let magic = &data[0..4];
        if magic != b"MFST" && magic != b"TSFM" {
            return Err(RootError::UnsupportedFormat);
        }

        // Heuristique de version (cf. doc) : après le magic, si le 1er u32
        // est dans [16, 100) et le 2e < 10, c'est un header v3+
        // (header_size, version, total, named, padding). Sinon v2
        // (total, named).
        let u32_at = |off: usize| -> u32 {
            u32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]])
        };
        let candidate_header_size = u32_at(4);
        let candidate_version = u32_at(8);
        let is_v3_plus = (16..100).contains(&candidate_header_size) && candidate_version < 10;

        // TSK-1100 (racine Forever reelle, `TSFM` taille 24 version 2) : l'en-tete s'arrete a
        // `header_size` octets du debut ; seule la version 2 a des blocs de 17 octets.
        let mut pos = if is_v3_plus { candidate_header_size as usize } else { 4 + 8 };
        let blocs_v2 = is_v3_plus && candidate_version >= 2;

        let mut by_file_data_id = HashMap::new();
        let mut by_name_hash = HashMap::new();
        let mut variantes: HashMap<u32, Vec<[u8; 16]>> = HashMap::new();
        // TSK-1386 : langue preferee (`QUEST3D_CASC_LANGUE`, ex. `frFR`) : la variante d'un bloc qui la porte passe en
        // tete (sinon la premiere rencontree gagne : coreen pour une carte du monde Retail). Absente : comportement inchange.
        let preferee = std::env::var("QUEST3D_CASC_LANGUE").ok().and_then(|l| masque_de_langue(l.trim()));
        let mut deja_preferes: std::collections::HashSet<u32> = Default::default();

        while pos + 12 <= data.len() {
            let num_records = u32_at(pos) as usize;
            // Blocs (wowdev « TACT Root ») : avant la version 2, `num_records, content_flags,
            // locale_flags` (12 octets) ; en version 2, `num_records, locale_flags, unk1, unk2, unk3`
            // (17 octets) et `content_flags = unk1 | unk2 | unk3 << 17`. La racine Forever porte
            // `NoNameHash` dans `unk2` : lire `unk1` seul faisait croire a des noms, desynchronisait
            // la lecture et arretait le catalogue au premier bloc (3 394 fichiers sur 2 433 304).
            let langues = if blocs_v2 { u32_at(pos + 4) } else { u32_at(pos + 8) };
            let bloc_prefere = preferee.is_some_and(|m| langues & m != 0);
            let content_flags = if blocs_v2 {
                if pos + 17 > data.len() {
                    break;
                }
                let f = u32_at(pos + 8) | u32_at(pos + 12) | (u32::from(data[pos + 16]) << 17);
                pos += 17;
                f
            } else {
                let f = u32_at(pos + 4);
                pos += 12;
                f
            };

            let has_names = content_flags & FLAG_NO_NAME_HASH == 0;

            if pos + num_records * 4 > data.len() {
                break;
            }
            let mut file_data_ids = Vec::with_capacity(num_records);
            let mut fdid: i64 = -1;
            for i in 0..num_records {
                let delta = i32::from_le_bytes([
                    data[pos + i * 4],
                    data[pos + i * 4 + 1],
                    data[pos + i * 4 + 2],
                    data[pos + i * 4 + 3],
                ]);
                fdid += i64::from(delta) + 1;
                file_data_ids.push(fdid as u32);
            }
            pos += num_records * 4;

            if pos + num_records * 16 > data.len() {
                break;
            }
            let mut ckeys = Vec::with_capacity(num_records);
            for i in 0..num_records {
                let mut ckey = [0u8; 16];
                ckey.copy_from_slice(&data[pos + i * 16..pos + i * 16 + 16]);
                ckeys.push(ckey);
            }
            pos += num_records * 16;

            let mut name_hashes = Vec::new();
            if has_names {
                if pos + num_records * 8 > data.len() {
                    break;
                }
                for i in 0..num_records {
                    let hash = u64::from_le_bytes(
                        data[pos + i * 8..pos + i * 8 + 8].try_into().unwrap(),
                    );
                    name_hashes.push(hash);
                }
                pos += num_records * 8;
            }

            for i in 0..num_records {
                if bloc_prefere && deja_preferes.insert(file_data_ids[i]) {
                    if let Some(ancienne) = by_file_data_id.insert(file_data_ids[i], ckeys[i]) {
                        if ancienne != ckeys[i] {
                            let v = variantes.entry(file_data_ids[i]).or_default();
                            v.retain(|c| c != &ckeys[i]);
                            v.insert(0, ancienne);
                        }
                    }
                    if let Some(&hash) = name_hashes.get(i) {
                        by_name_hash.entry(hash).or_insert(file_data_ids[i]);
                    }
                    continue;
                }
                let premiere = *by_file_data_id.entry(file_data_ids[i]).or_insert(ckeys[i]);
                if premiere != ckeys[i] {
                    let v = variantes.entry(file_data_ids[i]).or_default();
                    if !v.contains(&ckeys[i]) {
                        v.push(ckeys[i]);
                    }
                }
                if let Some(&hash) = name_hashes.get(i) {
                    by_name_hash.entry(hash).or_insert(file_data_ids[i]);
                }
            }
        }

        Ok(Self {
            by_file_data_id,
            by_name_hash,
            variantes,
        })
    }
}

/// TSK-1386 : drapeau de langue d'un bloc de racine (wowdev, « TACT Root », `LocaleFlags`).
pub fn masque_de_langue(code: &str) -> Option<u32> {
    Some(match code {
        "enUS" => 0x2,
        "koKR" => 0x4,
        "frFR" => 0x10,
        "deDE" => 0x20,
        "zhCN" => 0x40,
        "esES" => 0x80,
        "zhTW" => 0x100,
        "enGB" => 0x200,
        "esMX" => 0x1000,
        "ruRU" => 0x2000,
        "ptBR" => 0x4000,
        "itIT" => 0x8000,
        _ => return None,
    })
}
