//! Décodeur BLTE (Block Table Encoded), format de conteneur NGDP pour le
//! contenu compressé. Cf. `cascette-rs/docs/src/compression/blte.md`.
//!
//! Types de bloc gérés : `N` (aucune compression), `Z` (zlib), `F` (BLTE
//! imbriqué, profondeur bornée par [`MAX_NESTING`]) et `E` (chiffré, TSK-1101).
//!
//! Bloc `E`, disposition reprise de CascLib (`CascDecrypt.cpp`, `CascDecrypt`)
//! et de `cascette-rs` (`blte.md`, `salsa20.md`) :
//! `[taille du nom de clé:1 = 8] [nom de clé:8, u64 petit-boutiste]
//!  [taille de l'IV:1 = 4 ou 8] [IV] [type:1 = 'S' Salsa20 | 'A' ARC4] [données]`.
//! L'IV est complété de zéros jusqu'à 8 octets, puis ses 4 premiers octets sont
//! xorés avec l'index du bloc dans le fichier (petit-boutiste). Salsa20 :
//! 20 tours, clé de 16 octets (constantes « expand 16-byte k »). ARC4 : clé de
//! 16 octets seule, IV non utilisé (comme `cascette-rs` ; CascLib ne le gère
//! pas, format abandonné). Le contenu déchiffré commence par un nouveau type de
//! bloc, décodé à son tour (`E` dans `E` refusé).
//!
//! Les clés viennent d'un fichier fourni par l'utilisateur (variable
//! `QUEST3D_TACT_KEYS`, une ligne `nom_hex clé_hex`) : aucune clé réelle n'est
//! écrite dans ce code.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::{Mutex, OnceLock};

use flate2::read::ZlibDecoder;

/// Profondeur maximale des blocs `F` imbriqués.
pub const MAX_NESTING: usize = 4;

/// Variable d'environnement donnant le chemin du fichier de clés TACT.
pub const TACT_KEYS_ENV: &str = "QUEST3D_TACT_KEYS";

#[derive(Debug)]
pub enum BlteError {
    TooShort,
    BadMagic,
    UnsupportedChunkType(u8),
    Zlib(std::io::Error),
    /// Bloc `E` dont la clé n'est pas dans le fichier de clés : le fichier est
    /// illisible, l'appelant peut l'ignorer et continuer.
    MissingKey(u64),
    /// Bloc `E` mal formé (tailles de nom de clé / IV inattendues, `E` dans `E`).
    BadEncryptedHeader,
    /// Type de chiffrement autre que `S` ou `A`.
    UnsupportedEncryption(u8),
    /// Blocs `F` imbriqués au-delà de [`MAX_NESTING`].
    NestingTooDeep,
}

impl std::fmt::Display for BlteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooShort => write!(f, "fichier BLTE tronqué"),
            Self::BadMagic => write!(f, "magic BLTE invalide"),
            Self::UnsupportedChunkType(t) => write!(f, "type de chunk BLTE non géré: {:#x}", t),
            Self::Zlib(e) => write!(f, "erreur zlib: {e}"),
            Self::MissingKey(k) => write!(f, "clé TACT manquante 0x{k:016X}"),
            Self::BadEncryptedHeader => write!(f, "en-tête de bloc BLTE chiffré invalide"),
            Self::UnsupportedEncryption(t) => {
                write!(f, "type de chiffrement BLTE non géré: {:#x}", t)
            }
            Self::NestingTooDeep => write!(f, "blocs BLTE imbriqués trop profonds"),
        }
    }
}

impl std::error::Error for BlteError {}

/// Clés TACT : nom de clé (u64) -> clé de 16 octets.
#[derive(Debug, Default, Clone)]
pub struct TactKeys {
    keys: HashMap<u64, [u8; 16]>,
}

impl TactKeys {
    /// Lit le format `nom_hex clé_hex` (une paire par ligne, séparateur espace,
    /// tabulation, `,` ou `;`, préfixe `0x` toléré). Lignes vides, `#` et `//`
    /// ignorées, lignes mal formées ignorées sans erreur.
    pub fn parse(content: &str) -> Self {
        let mut keys = HashMap::new();
        for line in content.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
                continue;
            }
            let mut parts = line
                .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
                .filter(|s| !s.is_empty());
            let (Some(name), Some(key)) = (parts.next(), parts.next()) else {
                continue;
            };
            let name = name.trim_start_matches("0x").trim_start_matches("0X");
            let Ok(name) = u64::from_str_radix(name, 16) else {
                continue;
            };
            if let Some(key) = parse_key16(key) {
                keys.insert(name, key);
            }
        }
        Self { keys }
    }

    /// Charge le fichier désigné par `QUEST3D_TACT_KEYS`. Variable absente ou
    /// fichier illisible : jeu de clés vide (les blocs `E` donneront
    /// [`BlteError::MissingKey`]).
    pub fn from_env() -> Self {
        match std::env::var_os(TACT_KEYS_ENV) {
            Some(path) => match std::fs::read_to_string(&path) {
                Ok(content) => Self::parse(&content),
                Err(e) => {
                    eprintln!(
                        "[casc] {TACT_KEYS_ENV}={} illisible ({e}) : aucune clé TACT",
                        std::path::Path::new(&path).display()
                    );
                    Self::default()
                }
            },
            None => Self::default(),
        }
    }

    pub fn insert(&mut self, name: u64, key: [u8; 16]) {
        self.keys.insert(name, key);
    }

    pub fn get(&self, name: u64) -> Option<&[u8; 16]> {
        self.keys.get(&name)
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }
}

fn parse_key16(hex: &str) -> Option<[u8; 16]> {
    let hex = hex.trim_start_matches("0x").trim_start_matches("0X");
    if hex.len() != 32 || !hex.is_ascii() {
        return None;
    }
    let mut key = [0u8; 16];
    for (i, b) in key.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(key)
}

/// Clés chargées une fois depuis `QUEST3D_TACT_KEYS` (au premier décodage, ou
/// plus tôt si l'application appelle cette fonction au démarrage).
pub fn tact_keys() -> &'static TactKeys {
    static KEYS: OnceLock<TactKeys> = OnceLock::new();
    KEYS.get_or_init(|| {
        let keys = TactKeys::from_env();
        if !keys.is_empty() {
            eprintln!("[casc] {} clé(s) TACT chargée(s)", keys.len());
        }
        keys
    })
}

/// Journalise une seule fois par nom de clé qu'un fichier chiffré est ignoré.
/// Renvoie `true` si le message vient d'être écrit (première occurrence).
pub fn note_missing_key(name: u64) -> bool {
    static SEEN: OnceLock<Mutex<HashSet<u64>>> = OnceLock::new();
    let first = SEEN
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .map(|mut seen| seen.insert(name))
        .unwrap_or(false);
    if first {
        eprintln!("[casc] clé TACT manquante 0x{name:016X} : fichier(s) chiffré(s) ignoré(s)");
    }
    first
}

struct ChunkInfo {
    compressed_size: u32,
    decompressed_size: u32,
}

/// Décode un blob BLTE complet en son contenu brut décompressé, avec les clés
/// de `QUEST3D_TACT_KEYS`. Une clé manquante est journalisée une fois.
pub fn decode(data: &[u8]) -> Result<Vec<u8>, BlteError> {
    let result = decode_with_keys(data, tact_keys());
    if let Err(BlteError::MissingKey(name)) = result {
        note_missing_key(name);
    }
    result
}

/// Comme [`decode`], avec un jeu de clés explicite.
pub fn decode_with_keys(data: &[u8], keys: &TactKeys) -> Result<Vec<u8>, BlteError> {
    decode_nested(data, keys, 0, None)
}

/// TSK-1100 : decodage partiel (wow.export `partialDecrypt`) : un bloc chiffre par une cle inconnue
/// est remplace par des zeros de sa taille decompressee, et les cles manquantes sont rendues. Pour
/// les DB2, dont le lecteur ignore les sections remplies de zeros ; un fichier mono-bloc chiffre reste
/// une erreur (pas de taille connue).
pub fn decode_partiel(data: &[u8]) -> Result<(Vec<u8>, Vec<u64>), BlteError> {
    decode_partiel_with_keys(data, tact_keys())
}

pub fn decode_partiel_with_keys(data: &[u8], keys: &TactKeys) -> Result<(Vec<u8>, Vec<u64>), BlteError> {
    let mut manquantes = Vec::new();
    let out = decode_nested(data, keys, 0, Some(&mut manquantes))?;
    for k in &manquantes {
        note_missing_key(*k);
    }
    Ok((out, manquantes))
}

fn decode_nested(data: &[u8], keys: &TactKeys, depth: usize, mut partiel: Option<&mut Vec<u64>>) -> Result<Vec<u8>, BlteError> {
    if depth > MAX_NESTING {
        return Err(BlteError::NestingTooDeep);
    }
    if data.len() < 8 || &data[0..4] != b"BLTE" {
        return Err(BlteError::BadMagic);
    }
    let header_size = u32::from_be_bytes([data[4], data[5], data[6], data[7]]) as usize;

    if header_size == 0 {
        // Fichier mono-bloc : pas d'en-tête étendu, tout le reste après les
        // 8 octets d'en-tête est un unique bloc de données.
        return decode_block(&data[8..], 0, keys, depth);
    }

    if data.len() < header_size || header_size < 12 {
        return Err(BlteError::TooShort);
    }

    let _flags = data[8];
    let chunk_count =
        u32::from_be_bytes([0, data[9], data[10], data[11]]) as usize;

    let mut chunks = Vec::with_capacity(chunk_count.min(header_size / 24));
    let mut pos = 12usize;
    for _ in 0..chunk_count {
        if pos + 24 > header_size {
            return Err(BlteError::TooShort);
        }
        let compressed_size =
            u32::from_be_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]]);
        let decompressed_size =
            u32::from_be_bytes([data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]]);
        chunks.push(ChunkInfo { compressed_size, decompressed_size });
        pos += 24;
    }

    let mut out = Vec::new();
    let mut data_pos = header_size;
    for (index, chunk) in chunks.iter().enumerate() {
        let end = data_pos + chunk.compressed_size as usize;
        if end > data.len() {
            return Err(BlteError::TooShort);
        }
        match decode_block(&data[data_pos..end], index, keys, depth) {
            Ok(block) => out.extend_from_slice(&block),
            Err(BlteError::MissingKey(k)) if partiel.is_some() => {
                out.resize(out.len() + chunk.decompressed_size as usize, 0);
                partiel.as_deref_mut().unwrap().push(k);
            }
            Err(e) => return Err(e),
        }
        data_pos = end;
    }
    Ok(out)
}

fn decode_block(
    block: &[u8],
    index: usize,
    keys: &TactKeys,
    depth: usize,
) -> Result<Vec<u8>, BlteError> {
    if block.is_empty() {
        return Ok(Vec::new());
    }
    let chunk_type = block[0];
    let payload = &block[1..];
    match chunk_type {
        b'N' => Ok(payload.to_vec()),
        b'Z' => {
            let mut decoder = ZlibDecoder::new(payload);
            let mut out = Vec::new();
            decoder.read_to_end(&mut out).map_err(BlteError::Zlib)?;
            Ok(out)
        }
        b'F' => decode_nested(payload, keys, depth + 1, None),
        b'E' => {
            let plain = decrypt_chunk(payload, index, keys)?;
            if plain.first() == Some(&b'E') {
                return Err(BlteError::BadEncryptedHeader);
            }
            decode_block(&plain, index, keys, depth)
        }
        other => Err(BlteError::UnsupportedChunkType(other)),
    }
}

/// Déchiffre la charge d'un bloc `E` (sans l'octet `E`). `index` = rang du bloc
/// dans le fichier BLTE, xoré dans l'IV.
fn decrypt_chunk(payload: &[u8], index: usize, keys: &TactKeys) -> Result<Vec<u8>, BlteError> {
    let mut p = payload;
    let mut take = |n: usize| -> Result<&[u8], BlteError> {
        if p.len() < n {
            return Err(BlteError::TooShort);
        }
        let (head, rest) = p.split_at(n);
        p = rest;
        Ok(head)
    };
    let name_size = take(1)?[0] as usize;
    if name_size != 8 {
        return Err(BlteError::BadEncryptedHeader);
    }
    let name = u64::from_le_bytes(take(8)?.try_into().unwrap());
    let iv_size = take(1)?[0] as usize;
    if iv_size != 4 && iv_size != 8 {
        return Err(BlteError::BadEncryptedHeader);
    }
    let mut iv = [0u8; 8];
    iv[..iv_size].copy_from_slice(take(iv_size)?);
    let kind = take(1)?[0];
    let data = p;

    if kind != b'S' && kind != b'A' {
        return Err(BlteError::UnsupportedEncryption(kind));
    }
    let key = keys.get(name).ok_or(BlteError::MissingKey(name))?;
    for (i, b) in iv.iter_mut().take(4).enumerate() {
        *b ^= ((index >> (i * 8)) & 0xFF) as u8;
    }
    let mut out = data.to_vec();
    match kind {
        b'S' => salsa20_xor(key, &iv, &mut out),
        _ => arc4_xor(key, &mut out),
    }
    Ok(out)
}

/// Salsa20/20, clé de 16 octets (constantes tau), nonce de 8 octets, compteur
/// de bloc 64 bits partant de 0. Chiffrement et déchiffrement identiques.
fn salsa20_xor(key: &[u8; 16], nonce: &[u8; 8], data: &mut [u8]) {
    const TAU: [u32; 4] = [0x6170_7865, 0x3120_646e, 0x7962_2d36, 0x6b20_6574];
    let w = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    let k: [u32; 4] = [w(&key[0..]), w(&key[4..]), w(&key[8..]), w(&key[12..])];
    let mut state = [
        TAU[0], k[0], k[1], k[2], k[3], TAU[1], w(&nonce[0..]), w(&nonce[4..]), 0, 0, TAU[2],
        k[0], k[1], k[2], k[3], TAU[3],
    ];
    for chunk in data.chunks_mut(64) {
        let mut x = state;
        for _ in 0..10 {
            for &(a, b, c, d) in &[
                (0, 4, 8, 12),
                (5, 9, 13, 1),
                (10, 14, 2, 6),
                (15, 3, 7, 11),
                (0, 1, 2, 3),
                (5, 6, 7, 4),
                (10, 11, 8, 9),
                (15, 12, 13, 14),
            ] {
                x[b] ^= x[a].wrapping_add(x[d]).rotate_left(7);
                x[c] ^= x[b].wrapping_add(x[a]).rotate_left(9);
                x[d] ^= x[c].wrapping_add(x[b]).rotate_left(13);
                x[a] ^= x[d].wrapping_add(x[c]).rotate_left(18);
            }
        }
        let mut stream = [0u8; 64];
        for i in 0..16 {
            stream[i * 4..i * 4 + 4].copy_from_slice(&x[i].wrapping_add(state[i]).to_le_bytes());
        }
        for (b, s) in chunk.iter_mut().zip(stream.iter()) {
            *b ^= s;
        }
        state[8] = state[8].wrapping_add(1);
        if state[8] == 0 {
            state[9] = state[9].wrapping_add(1);
        }
    }
}

/// ARC4 (RC4). Chiffrement et déchiffrement identiques.
fn arc4_xor(key: &[u8], data: &mut [u8]) {
    let mut s: [u8; 256] = std::array::from_fn(|i| i as u8);
    let mut j = 0u8;
    for i in 0..256 {
        j = j.wrapping_add(s[i]).wrapping_add(key[i % key.len()]);
        s.swap(i, j as usize);
    }
    let (mut i, mut j) = (0u8, 0u8);
    for b in data.iter_mut() {
        i = i.wrapping_add(1);
        j = j.wrapping_add(s[i as usize]);
        s.swap(i as usize, j as usize);
        *b ^= s[s[i as usize].wrapping_add(s[j as usize]) as usize];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn hex(s: &str) -> Vec<u8> {
        let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    /// BLTE mono-bloc (header_size = 0).
    fn single(block: &[u8]) -> Vec<u8> {
        let mut v = b"BLTE\0\0\0\0".to_vec();
        v.extend_from_slice(block);
        v
    }

    /// BLTE multi-blocs avec table de blocs (tailles décompressées et sommes
    /// MD5 non vérifiées par le décodeur : laissées à zéro).
    fn multi(blocks: &[Vec<u8>]) -> Vec<u8> {
        let header_size = 12 + 24 * blocks.len();
        let mut v = b"BLTE".to_vec();
        v.extend_from_slice(&(header_size as u32).to_be_bytes());
        v.push(0x0F);
        v.extend_from_slice(&(blocks.len() as u32).to_be_bytes()[1..]);
        for b in blocks {
            v.extend_from_slice(&(b.len() as u32).to_be_bytes());
            v.extend_from_slice(&[0u8; 20]);
        }
        for b in blocks {
            v.extend_from_slice(b);
        }
        v
    }

    fn zlib(data: &[u8]) -> Vec<u8> {
        let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        e.write_all(data).unwrap();
        e.finish().unwrap()
    }

    /// Construit un bloc `E` : chiffre `inner` (bloc complet, type compris)
    /// comme le ferait le serveur, IV xoré avec `index`.
    fn encrypt_block(
        kind: u8,
        name: u64,
        key: &[u8; 16],
        iv: [u8; 4],
        index: usize,
        inner: &[u8],
    ) -> Vec<u8> {
        let mut nonce = [0u8; 8];
        nonce[..4].copy_from_slice(&iv);
        for (i, b) in nonce.iter_mut().take(4).enumerate() {
            *b ^= ((index >> (i * 8)) & 0xFF) as u8;
        }
        let mut body = inner.to_vec();
        match kind {
            b'S' => salsa20_xor(key, &nonce, &mut body),
            _ => arc4_xor(key, &mut body),
        }
        let mut v = vec![b'E', 8];
        v.extend_from_slice(&name.to_le_bytes());
        v.push(4);
        v.extend_from_slice(&iv);
        v.push(kind);
        v.extend_from_slice(&body);
        v
    }

    // Clé de test fabriquée pour ces tests, sans rapport avec une clé réelle.
    const NAME: u64 = 0x0123_4567_89AB_CDEF;
    const KEY: [u8; 16] = *b"quest3d-test-key";

    fn test_keys() -> TactKeys {
        let mut k = TactKeys::default();
        k.insert(NAME, KEY);
        k
    }

    #[test]
    fn tsk1101_salsa20_vecteurs_ecrypt_128_bits() {
        // ECRYPT/eSTREAM Salsa20/20 128 bits, Set 1 vecteur 0, stream[0..63] et [192..255].
        let key: [u8; 16] = hex("80000000000000000000000000000000").try_into().unwrap();
        let mut buf = vec![0u8; 256];
        salsa20_xor(&key, &[0; 8], &mut buf);
        assert_eq!(
            buf[0..64],
            hex("4DFA5E481DA23EA09A31022050859936DA52FCEE218005164F267CB65F5CFD7F
                 2B4F97E0FF16924A52DF269515110A07F9E460BC65EF95DA58F740B7D1DBB0AA")[..]
        );
        assert_eq!(
            buf[192..256],
            hex("DA9C1581F429E0A00F7D67E23B730676783B262E8EB43A25F55FB90B3E753AEF
                 8C6713EC66C51881111593CCB3E8CB8F8DE124080501EEEB389C4BCB6977CF95")[..]
        );
        // Set 6 vecteur 0 : clé et IV non triviaux.
        let key: [u8; 16] = hex("0053A6F94C9FF24598EB3E91E4378ADD").try_into().unwrap();
        let iv: [u8; 8] = hex("0D74DB42A91077DE").try_into().unwrap();
        let mut buf = vec![0u8; 64];
        salsa20_xor(&key, &iv, &mut buf);
        assert_eq!(
            buf,
            hex("05E1E7BEB697D999656BF37C1B978806735D0B903A6007BD329927EFBE1B0E2A
                 8137C1AE291493AA83A821755BEE0B06CD14855A67E46703EBF8F3114B584CBA")
        );
    }

    #[test]
    fn tsk1101_arc4_vecteur_connu() {
        // Vecteur classique RC4 : clé "Key", texte "Plaintext".
        let mut buf = b"Plaintext".to_vec();
        arc4_xor(b"Key", &mut buf);
        assert_eq!(buf, hex("BBF316E8D940AF0AD3"));
    }

    #[test]
    fn tsk1101_bloc_f_imbrique_decode() {
        let inner = multi(&[b"Nbonjour ".to_vec(), [b"Z".as_slice(), &zlib(b"monde")].concat()]);
        let outer = single(&[b"F".as_slice(), &inner].concat());
        assert_eq!(decode_with_keys(&outer, &TactKeys::default()).unwrap(), b"bonjour monde");
        // F dans un fichier multi-blocs, à côté d'un bloc N.
        let outer = multi(&[b"Navant ".to_vec(), [b"F".as_slice(), &single(b"Napres")].concat()]);
        assert_eq!(decode_with_keys(&outer, &TactKeys::default()).unwrap(), b"avant apres");
    }

    #[test]
    fn tsk1101_bloc_f_recursion_bornee() {
        let mut blob = single(b"Nfond");
        for _ in 0..MAX_NESTING {
            blob = single(&[b"F".as_slice(), &blob].concat());
        }
        assert_eq!(decode_with_keys(&blob, &TactKeys::default()).unwrap(), b"fond");
        let trop = single(&[b"F".as_slice(), &blob].concat());
        assert!(matches!(
            decode_with_keys(&trop, &TactKeys::default()),
            Err(BlteError::NestingTooDeep)
        ));
    }

    #[test]
    fn tsk1101_bloc_e_salsa20_dechiffre_puis_decode() {
        let plain =
            b"contenu chiffre en Salsa20, assez long pour depasser un bloc de 64 octets du flux.";
        let z = [b"Z".as_slice(), &zlib(plain)].concat();
        // Mono-bloc (index 0) avec bloc interne zlib.
        let blob = single(&encrypt_block(b'S', NAME, &KEY, [1, 2, 3, 4], 0, &z));
        assert_eq!(decode_with_keys(&blob, &test_keys()).unwrap(), plain);
        // Multi-blocs : l'IV du bloc 1 est xoré avec 1 ; même IV de base partout.
        let blob = multi(&[
            encrypt_block(b'S', NAME, &KEY, [9, 9, 9, 9], 0, b"Npremier/"),
            encrypt_block(b'S', NAME, &KEY, [9, 9, 9, 9], 1, b"Nsecond"),
        ]);
        assert_eq!(decode_with_keys(&blob, &test_keys()).unwrap(), b"premier/second");
        // Un IV non xoré pour le bloc 1 ne redonne pas le texte clair.
        let faux = multi(&[
            encrypt_block(b'S', NAME, &KEY, [9, 9, 9, 9], 0, b"Npremier/"),
            encrypt_block(b'S', NAME, &KEY, [9, 9, 9, 9], 0, b"Nsecond"),
        ]);
        assert_ne!(
            decode_with_keys(&faux, &test_keys()).ok().as_deref(),
            Some(&b"premier/second"[..])
        );
    }

    #[test]
    fn tsk1101_bloc_e_arc4_dechiffre_puis_decode() {
        let blob = single(&encrypt_block(b'A', NAME, &KEY, [5, 6, 7, 8], 0, b"Ntexte ARC4"));
        assert_eq!(decode_with_keys(&blob, &test_keys()).unwrap(), b"texte ARC4");
    }

    /// TSK-1100 : bloc chiffre par une cle inconnue au milieu d'un fichier multi-blocs : zeros de sa
    /// taille decompressee en partiel, erreur en strict ; mono-bloc chiffre : erreur meme en partiel.
    #[test]
    fn tsk1100_decodage_partiel_remplit_de_zeros_le_bloc_sans_cle() {
        let absent: u64 = 0x0DA4_670D_B36F_B2A9;
        let blocs = [b"Ndebut".to_vec(), encrypt_block(b'S', absent, &KEY, [2, 2, 2, 2], 1, b"Nsecret!"), b"Nfin".to_vec()];
        let mut blob = multi(&blocs);
        // Taille decompressee du bloc chiffre (« secret! » = 7 octets), lue par le decodeur partiel.
        blob[12 + 24 + 4..12 + 24 + 8].copy_from_slice(&7u32.to_be_bytes());
        let (data, manquantes) = decode_partiel_with_keys(&blob, &test_keys()).unwrap();
        assert_eq!(data, [&b"debut"[..], &[0u8; 7], &b"fin"[..]].concat());
        assert_eq!(manquantes, vec![absent]);
        assert!(matches!(decode_with_keys(&blob, &test_keys()), Err(BlteError::MissingKey(k)) if k == absent));
        let seul = single(&encrypt_block(b'S', absent, &KEY, [1, 1, 1, 1], 0, b"Nsecret"));
        assert!(matches!(decode_partiel_with_keys(&seul, &test_keys()), Err(BlteError::MissingKey(_))));
    }

    #[test]
    fn tsk1101_bloc_e_sans_cle_erreur_typee_et_chargement_continue() {
        let absent: u64 = 0xFEDC_BA98_7654_3210;
        let chiffre = single(&encrypt_block(b'S', absent, &KEY, [1, 1, 1, 1], 0, b"Nsecret"));
        let clair = single(b"Nlisible");
        let mut lus = Vec::new();
        let mut ignores = Vec::new();
        for f in [&chiffre, &clair, &chiffre] {
            match decode_with_keys(f, &test_keys()) {
                Ok(d) => lus.push(d),
                Err(BlteError::MissingKey(k)) => ignores.push(k),
                Err(e) => panic!("erreur inattendue: {e}"),
            }
        }
        assert_eq!(lus, vec![b"lisible".to_vec()]);
        assert_eq!(ignores, vec![absent, absent]);
        assert_eq!(
            BlteError::MissingKey(absent).to_string(),
            "clé TACT manquante 0xFEDCBA9876543210"
        );
        // Journalisé une seule fois par clé.
        assert!(note_missing_key(absent));
        assert!(!note_missing_key(absent));
    }

    #[test]
    fn tsk1101_fichier_de_cles_lu_et_absence_toleree() {
        let k = TactKeys::parse(
            "# commentaire\n\
             0123456789ABCDEF 717565737433642d746573742d6b6579\n\
             // autre commentaire\n\
             0xFEDCBA9876543210\t00112233445566778899AABBCCDDEEFF\n\
             1111111111111111,ffeeddccbbaa99887766554433221100\n\
             ligne invalide\n\
             2222222222222222 trop_court\n\n",
        );
        assert_eq!(k.len(), 3);
        assert_eq!(k.get(NAME), Some(&KEY));
        assert_eq!(k.get(0xFEDC_BA98_7654_3210).unwrap()[15], 0xFF);
        assert_eq!(k.get(0x1111_1111_1111_1111).unwrap()[0], 0xFF);

        // Chargement depuis la variable d'environnement : fichier présent,
        // fichier absent, variable non définie (seul test qui touche cette variable).
        let dir = std::env::temp_dir().join(format!("tsk1101-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("keys.txt");
        std::fs::write(&path, "0123456789ABCDEF 717565737433642d746573742d6b6579\n").unwrap();
        std::env::set_var(TACT_KEYS_ENV, &path);
        let k = TactKeys::from_env();
        assert_eq!(k.get(NAME), Some(&KEY));
        let blob = single(&encrypt_block(b'S', NAME, &KEY, [3, 1, 4, 1], 0, b"Nvia fichier"));
        assert_eq!(decode_with_keys(&blob, &k).unwrap(), b"via fichier");
        std::env::set_var(TACT_KEYS_ENV, dir.join("absent.txt"));
        assert!(TactKeys::from_env().is_empty());
        std::env::remove_var(TACT_KEYS_ENV);
        assert!(TactKeys::from_env().is_empty());
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }
}
