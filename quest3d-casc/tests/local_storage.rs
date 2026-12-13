//! Test d'intégration Axe A (TSK-337) : ouvre une installation CASC locale
//! réelle (client Cataclysm Classic Whitemane) et vérifie qu'on peut en lire
//! le catalogue root + au moins un fichier.
//!
//! Ignoré par défaut (dépend d'un chemin de poste local) : `cargo test -p
//! quest3d-casc --test local_storage -- --ignored --nocapture`.

use std::path::Path;

use quest3d_casc::CascStorage;

#[test]
#[ignore]
fn open_real_cata_classic_install_and_read_root() {
    let racine = std::env::var("QUEST3D_CASC_CLIENT").expect("QUEST3D_CASC_CLIENT : racine d'une installation CASC");
    let install_dir = Path::new(&racine);
    let storage = CascStorage::open(install_dir).expect("ouverture CASC locale");

    eprintln!("entrées .idx chargées : {}", storage.idx_entry_count());
    eprintln!("fichiers dans le root : {}", storage.root_file_count());
    eprintln!("fichiers nommés dans le root : {}", storage.root_named_count());

    assert!(storage.idx_entry_count() > 0, "aucune entrée .idx chargée");
    assert!(storage.root_file_count() > 0, "root vide");

    let candidates = [
        "DBFilesClient\\Map.dbc",
        "DBFilesClient\\Map.db2",
        "DBFilesClient\\Spell.dbc",
        "DBFilesClient\\Spell.db2",
        "DBFilesClient\\SoundEntries.dbc",
        "DBFilesClient\\SoundEntries.db2",
        "DBFilesClient\\ChrRaces.dbc",
        "DBFilesClient\\ChrRaces.db2",
        "World\\wmo\\Azeroth\\Buildings\\Human_Farm\\Human_Farm.wmo",
        "world\\wmo\\azeroth\\buildings\\human_farm\\human_farm.wmo",
        "Interface\\GLUES\\LOADING\\LOADINGSCREEN.BLP",
        "Interface\\Icons\\INV_Misc_QuestionMark.blp",
        "Interface\\FrameXML\\GlueXML.lua",
        "Interface\\FrameXML\\FrameXML.toc",
        "component.wow.wowapp.manifest",
        "WOW.exe",
    ];
    let mut resolved = None;
    for path in candidates {
        if let Some(fdid) = storage.resolve_path(path) {
            eprintln!("résolu par chemin: {path} -> FileDataID {fdid}");
            match storage.read_by_file_data_id(fdid) {
                Ok(content) => {
                    eprintln!("lu {path} ({fdid}) : {} octets", content.len());
                    resolved = Some((path, fdid, content));
                    break;
                }
                Err(e) => eprintln!("  -> lecture échouée ({e}), candidat suivant"),
            }
        }
    }

    if let Some((_path, _fdid, content)) = resolved {
        assert!(!content.is_empty());
    } else {
        eprintln!(
            "aucun chemin candidat résolu par hash de nom (root probablement sans name_hash) \
             -- repli sur un FileDataID arbitraire du root pour valider le pipeline EKey/BLTE"
        );
        let (&fdid, _) = storage
            .root_file_data_ids()
            .next()
            .expect("root non vide");
        let content = storage.read_by_file_data_id(fdid).expect("lecture par FileDataID");
        eprintln!("lu FileDataID {fdid} : {} octets", content.len());
        assert!(!content.is_empty());
    }
}
