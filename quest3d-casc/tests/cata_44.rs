//! TSK-1228 : lecture en memoire (CASC + DB2, sans extraction) d'un client Cataclysm Classic 4.4.x.
//! Saute proprement si le client est absent : `QUEST3D_CASC_CLIENT` (dossier avec `.build.info`),
//! `QUEST3D_CASC_LISTFILE` (chemin -> FileDataID, si le root n'a pas de noms).

use std::path::PathBuf;

use quest3d_casc::{CascOpenOptions, CascStorage};
use quest3d_formats::db2::Db2;

fn ouvrir() -> Option<CascStorage> {
    let dir = PathBuf::from(std::env::var("QUEST3D_CASC_CLIENT").ok().filter(|v| !v.trim().is_empty()).or_else(|| { assert!(std::env::var("QUEST3D_EXIGER_CLIENTS").as_deref() != Ok("1"), "QUEST3D_CASC_CLIENT requis"); None })?);
    if !dir.join(".build.info").is_file() {
        eprintln!("saute : pas de .build.info dans {}", dir.display());
        return None;
    }
    Some(CascStorage::open_with(&dir, &CascOpenOptions::from_env()).expect("ouverture CASC 4.4.x"))
}

fn lire(c: &CascStorage, chemin: &str) -> Vec<u8> {
    c.read_by_path(chemin).unwrap_or_else(|e| panic!("{chemin} : {e}"))
}

#[test]
fn db2_en_memoire() {
    let Some(c) = ouvrir() else { return };
    eprintln!("root : {} fichiers, {} nommes, listfile {}", c.root_file_count(), c.root_named_count(), c.listfile_len());
    for t in ["Map", "AreaTable", "CreatureDisplayInfo", "ChrRaces", "ChrClasses", "SpellName"] {
        let f = c.resolve_path(&format!("dbfilesclient/{t}.db2")).unwrap_or_else(|| panic!("{t}.db2 introuvable"));
        let (data, _) = c.read_partiel_by_file_data_id(f).unwrap_or_else(|e| panic!("{t} : {e}"));
        let db2 = Db2::parse(&data).unwrap_or_else(|e| panic!("{t} : {e}"));
        eprintln!("{t} : {} lignes, {} colonnes", db2.rows.len(), db2.field_count);
        assert!(!db2.rows.is_empty(), "{t} vide");
    }
}

#[test]
fn m2_adt_wdt_en_memoire() {
    let Some(c) = ouvrir() else { return };
    let m2 = lire(&c, "creature/murloc/murloc.m2");
    assert!(m2.starts_with(b"MD20") || m2.starts_with(b"MD21"), "M2 : {:?}", &m2[..4]);
    let wdt = lire(&c, "world/maps/azeroth/azeroth.wdt");
    assert!(wdt.starts_with(b"MVER") || wdt.starts_with(b"REVM"), "WDT : {:?}", &wdt[..4]);
    let adt = lire(&c, "world/maps/kalimdor/kalimdor_30_30.adt");
    assert!(adt.starts_with(b"MVER") || adt.starts_with(b"REVM"), "ADT : {:?}", &adt[..4]);
}
