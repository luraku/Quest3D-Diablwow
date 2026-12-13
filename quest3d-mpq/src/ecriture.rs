//! TSK-1009 -- ecriture d'une archive MPQ minimale (format 1, fichiers non compresses, `(listfile)`
//! compris) : sert aux tests du generateur d'assets, qui n'ont pas de client sous la main.

use crate::{get_crypt_table, hash_string, MPQ_FILE_EXISTS, MPQ_HASH_FILE_KEY, MPQ_HASH_NAME_A, MPQ_HASH_NAME_B, MPQ_HASH_TABLE_OFFSET};

fn chiffrer(donnees: &mut [u8], cle: u32) {
    let table = get_crypt_table();
    let mut seed1 = cle;
    let mut seed2: u32 = 0xEEEE_EEEE;
    for mot in donnees.as_chunks_mut::<4>().0.iter_mut() {
        seed2 = seed2.wrapping_add(table[0x400 + (seed1 as usize & 0xFF)]);
        let clair = u32::from_le_bytes([mot[0], mot[1], mot[2], mot[3]]);
        let chiffre = clair ^ seed1.wrapping_add(seed2);
        seed1 = ((!seed1) << 0x15).wrapping_add(0x1111_1111) | (seed1 >> 0x0B);
        seed2 = clair.wrapping_add(seed2).wrapping_add(seed2 << 5).wrapping_add(3);
        mot.copy_from_slice(&chiffre.to_le_bytes());
    }
}

/// Une archive contenant `fichiers` (nom avec `\`, contenu non vide) et leur `(listfile)`.
pub fn ecrire_une_archive(fichiers: &[(&str, &[u8])]) -> Vec<u8> {
    let liste: String = fichiers.iter().map(|(n, _)| format!("{n}\r\n")).collect();
    let mut tous: Vec<(String, Vec<u8>)> = fichiers.iter().map(|(n, d)| (n.to_string(), d.to_vec())).collect();
    tous.push(("(listfile)".into(), liste.into_bytes()));
    let mut taille_table = 16usize;
    while taille_table < tous.len() * 2 {
        taille_table *= 2;
    }
    let mut corps = Vec::new();
    let mut blocs = Vec::new();
    for (_, d) in &tous {
        blocs.push((32 + corps.len() as u32, d.len() as u32));
        corps.extend_from_slice(d);
    }
    let mut hachage = vec![[0xFFFF_FFFFu32; 4]; taille_table];
    for (i, (nom, _)) in tous.iter().enumerate() {
        let mut j = hash_string(nom, MPQ_HASH_TABLE_OFFSET) as usize & (taille_table - 1);
        while hachage[j][3] != 0xFFFF_FFFF {
            j = (j + 1) % taille_table;
        }
        hachage[j] = [hash_string(nom, MPQ_HASH_NAME_A), hash_string(nom, MPQ_HASH_NAME_B), 0, i as u32];
    }
    let mut table_h: Vec<u8> = hachage.iter().flat_map(|e| e.iter().flat_map(|v| v.to_le_bytes())).collect();
    chiffrer(&mut table_h, hash_string("(hash table)", MPQ_HASH_FILE_KEY));
    let mut table_b: Vec<u8> = blocs.iter().flat_map(|(o, t)| [*o, *t, *t, MPQ_FILE_EXISTS].into_iter().flat_map(|v| v.to_le_bytes())).collect();
    chiffrer(&mut table_b, hash_string("(block table)", MPQ_HASH_FILE_KEY));
    let off_h = 32 + corps.len() as u32;
    let off_b = off_h + table_h.len() as u32;
    let total = off_b + table_b.len() as u32;
    let mut a = b"MPQ\x1A".to_vec();
    for v in [32u32, total] {
        a.extend_from_slice(&v.to_le_bytes());
    }
    a.extend_from_slice(&0u16.to_le_bytes());
    a.extend_from_slice(&3u16.to_le_bytes());
    for v in [off_h, off_b, taille_table as u32, blocs.len() as u32] {
        a.extend_from_slice(&v.to_le_bytes());
    }
    a.extend(corps);
    a.extend(table_h);
    a.extend(table_b);
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn une_archive_ecrite_se_relit() {
        let d = quest3d_plateforme::env::temp_dir().join(format!("quest3d-mpq-ecriture-{}", std::process::id()));
        let _ = quest3d_plateforme::fs::remove_dir_all(&d);
        quest3d_plateforme::fs::create_dir_all(&d).unwrap();
        quest3d_plateforme::fs::write(d.join("common.MPQ"), ecrire_une_archive(&[("Interface\\FrameXML\\A.lua", b"print(1)"), ("DBFilesClient\\X.dbc", b"WDBC")])).unwrap();
        quest3d_plateforme::fs::write(d.join("patch.MPQ"), ecrire_une_archive(&[("Interface\\FrameXML\\A.lua", b"print(2)")])).unwrap();
        let set = crate::MpqSet::open(&d, &[] as &[&std::path::Path]).unwrap();
        assert_eq!(set.read("Interface\\FrameXML\\A.lua").as_deref(), Some(&b"print(2)"[..]), "le correctif l'emporte");
        assert_eq!(set.read("interface/framexml/a.lua").as_deref(), Some(&b"print(2)"[..]), "casse et separateur indifferents");
        let mut liste = set.liste_des_fichiers();
        liste.sort();
        assert_eq!(liste, ["DBFilesClient\\X.dbc", "Interface\\FrameXML\\A.lua"]);
        let _ = quest3d_plateforme::fs::remove_dir_all(&d);
    }
}
