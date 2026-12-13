//! TSK-1100 C03 / TSK-1102 C01 : lecture reelle d'une installation WoW Forever (racine sans noms).
//!
//! `QUEST3D_CASC_CLIENT=<.../World of Warcraft/_forever_> cargo run -p quest3d-mpq --example tsk1100_forever`
//!
//! Les tables sont cherchees par chemin (hachage Jenkins, puis listfile si `QUEST3D_CASC_LISTFILE`),
//! sinon par le FileDataID de la listfile communautaire ; une chaine attendue dans la table confirme
//! que le fichier lu est le bon. Un M2 est cherche dans la racine par son magic `MD21`.

use std::path::PathBuf;

use quest3d_casc::{CascOpenOptions, CascStorage};
use quest3d_formats::db2::Db2;

fn main() {
    let dossier = PathBuf::from(std::env::var("QUEST3D_CASC_CLIENT").expect("QUEST3D_CASC_CLIENT"));
    let stockage = CascStorage::open_with(&dossier, &CascOpenOptions::from_env()).expect("ouverture CASC");
    println!("idx {} ; root {} fichiers dont {} nommes", stockage.idx_entry_count(), stockage.root_file_count(), stockage.root_named_count());

    let tables = [
        ("DBFilesClient\\Map.db2", 1349477, "Azeroth"),
        ("DBFilesClient\\AreaTable.db2", 1353545, "Elwynn"),
        ("DBFilesClient\\ChrRaces.db2", 1305311, "Human"),
        ("DBFilesClient\\ItemDisplayInfo.db2", 1266429, ""),
        ("DBFilesClient\\Light.db2", 1375579, ""),
    ];
    let mut echecs = 0;
    for (chemin, fdid_communautaire, chaine) in tables {
        let (fdid, source) = match stockage.resolve_path(chemin) {
            Some(f) => (f, "chemin"),
            None => (fdid_communautaire, "FileDataID"),
        };
        let octets = match stockage.read_by_file_data_id(fdid) {
            Ok(o) => o,
            Err(e) => {
                println!("{chemin} ({source} {fdid}) : lecture impossible : {e}");
                echecs += 1;
                continue;
            }
        };
        let magic = String::from_utf8_lossy(&octets[..4.min(octets.len())]).to_string();
        match Db2::parse(&octets) {
            Ok(db) => {
                let trouvee = chaine.is_empty() || db.string_block.windows(chaine.len()).any(|w| w == chaine.as_bytes());
                println!(
                    "{chemin} ({source} {fdid}) : {} octets, {magic} v{} « {} », {} lignes x {} colonnes, ids {:?}..{:?}, chaines {} o{}, {} avertissement(s){}",
                    octets.len(),
                    db.version,
                    db.schema,
                    db.rows.len(),
                    db.field_count,
                    db.ids.iter().min(),
                    db.ids.iter().max(),
                    db.string_block.len(),
                    if chaine.is_empty() { String::new() } else { format!(", « {chaine} » {}", if trouvee { "present" } else { "ABSENT" }) },
                    db.avertissements.len(),
                    db.avertissements.first().map(|a| format!(" (premier : {a})")).unwrap_or_default(),
                );
                if !trouvee || db.rows.is_empty() {
                    echecs += 1;
                }
            }
            Err(e) => {
                println!("{chemin} ({source} {fdid}) : {} octets, magic {magic} : lecture DB2 en echec : {e}", octets.len());
                echecs += 1;
            }
        }
    }

    // Un M2 : premier fichier de la racine dont le magic est `MD21` (ordre des FileDataID).
    let mut fdids: Vec<u32> = stockage.root_file_data_ids().map(|(f, _)| *f).collect();
    fdids.sort_unstable();
    let mut lus = 0;
    let mut m2 = None;
    for f in fdids.iter().copied().filter(|f| *f > 100_000) {
        if lus >= 20_000 {
            break;
        }
        lus += 1;
        if let Ok(o) = stockage.read_by_file_data_id(f) {
            if o.starts_with(b"MD21") {
                m2 = Some((f, o));
                break;
            }
        }
    }
    match m2 {
        Some((f, o)) => {
            let version = u32::from_le_bytes(o[12..16].try_into().unwrap());
            println!("M2 : FileDataID {f}, {} octets, MD21, version {version} ({lus} fichiers lus pour le trouver)", o.len());
        }
        None => {
            println!("M2 : aucun MD21 dans les {lus} premiers fichiers");
            echecs += 1;
        }
    }
    // Part des fichiers de la racine presents sur disque (un FileDataID sur 100).
    let (mut ok, mut absents, mut chiffres, mut autres) = (0, 0, 0, 0);
    let mut types: std::collections::HashMap<String, usize> = Default::default();
    for f in fdids.iter().copied().step_by(100) {
        match stockage.read_by_file_data_id(f) {
            Ok(_) => ok += 1,
            Err(quest3d_casc::CascError::EKeyNotIndexed) => absents += 1,
            Err(e) if e.to_string().contains("TACT") => chiffres += 1,
            Err(e) => {
                autres += 1;
                *types.entry(e.to_string().chars().take(60).collect::<String>()).or_insert(0) += 1;
            }
        }
    }
    let mut types: Vec<_> = types.into_iter().collect();
    types.sort_by_key(|t| std::cmp::Reverse(t.1));
    for (t, n) in types.iter().take(5) {
        println!("  {n} x {t}");
    }
    println!("echantillon 1/100 : {ok} lus, {absents} absents des .idx, {chiffres} chiffres, {autres} autres erreurs");
    println!("echecs : {echecs}");
    std::process::exit(if echecs == 0 { 0 } else { 1 });
}
