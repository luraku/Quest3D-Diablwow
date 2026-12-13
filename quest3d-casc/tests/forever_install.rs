//! TSK-1100 : installation WoW Forever (`.build.info` à plusieurs produits,
//! dossier `_forever_`) et racine sans noms résolue par listfile. Fixtures
//! synthétiques construites ici, aucun client réel.

use std::fs;
use std::path::PathBuf;

use quest3d_casc::build_info::{parse_build_info, parse_build_info_rows, select_build_info};
use quest3d_casc::jenkins::path_hash;
use quest3d_casc::listfile::Listfile;
use quest3d_casc::root::RootFile;
use quest3d_casc::storage::{resolve_install, resolve_path_in};
use quest3d_casc::{CascError, CascOpenOptions, CascStorage};

const HEADER: &str = "Branch!STRING:0|Active!DEC:1|Build Key!HEX:16|CDN Key!HEX:16|Install Key!HEX:16|IM Size!DEC:4|CDN Path!STRING:0|CDN Hosts!STRING:0|CDN Servers!STRING:0|Tags!STRING:0|Armadillo!STRING:0|Last Activated!STRING:0|Version!STRING:0|KeyRing!HEX:16|Product!STRING:0";

/// Bêta d'abord (active), puis Forever (active) : l'ancien choix « première
/// ligne active » prenait la bêta.
fn build_info_deux_produits() -> String {
    format!(
        "{HEADER}\n\
         ## seqn = 1\n\
         eu|1|bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb|c|i||tpr/wow|h|s|Windows x86_64 EU? enUS speech?:Windows x86_64 EU? enUS text?|||1.15.8.71000||wow_classic_beta\n\
         eu|1|ffffffffffffffffffffffffffffffff|c|i||tpr/wow|h|s|Windows x86_64 EU? enUS speech?:Windows x86_64 EU? enUS text?|||1.60.1.70450||wowf\n"
    )
}

fn dossier_temporaire(nom: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("quest3d-casc-tsk1100-{nom}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn build_info_choisit_la_ligne_du_produit() {
    let rows = parse_build_info_rows(&build_info_deux_produits());
    assert_eq!(rows.len(), 2, "la ligne de commentaire ## est ignorée");

    let wowf = select_build_info(rows, Some("wowf")).expect("ligne wowf");
    assert_eq!(wowf.fields["Version"], "1.60.1.70450");
    assert_eq!(wowf.fields["Build Key"], "ffffffffffffffffffffffffffffffff");

    let rows = parse_build_info_rows(&build_info_deux_produits());
    let beta = select_build_info(rows, Some("WOW_CLASSIC_BETA")).expect("ligne bêta, casse ignorée");
    assert_eq!(beta.fields["Version"], "1.15.8.71000");

    let rows = parse_build_info_rows(&build_info_deux_produits());
    assert!(select_build_info(rows, Some("wow")).is_none(), "produit absent : pas de repli");

    // Sans produit : première ligne active (comportement d'avant conservé).
    let defaut = parse_build_info(&build_info_deux_produits()).unwrap();
    assert_eq!(defaut.fields["Product"], "wow_classic_beta");
}

#[test]
fn build_info_prefere_la_ligne_active_du_produit() {
    let contenu = format!(
        "{HEADER}\n\
         eu|0|11111111111111111111111111111111|c|i||p|h|s|t|||1.59.0.1||wowf\n\
         eu|1|22222222222222222222222222222222|c|i||p|h|s|t|||1.60.1.70450||wowf\n"
    );
    let e = select_build_info(parse_build_info_rows(&contenu), Some("wowf")).unwrap();
    assert_eq!(e.fields["Build Key"], "22222222222222222222222222222222");

    let inactifs = format!("{HEADER}\neu|0|33333333333333333333333333333333|c|i||p|h|s|t|||1.0||wowf\n");
    let e = select_build_info(parse_build_info_rows(&inactifs), Some("wowf")).unwrap();
    assert_eq!(e.fields["Build Key"], "33333333333333333333333333333333", "aucune active : première du produit");
}

#[test]
fn installation_forever_racine_et_dossier_de_saveur() {
    let racine = dossier_temporaire("install");
    fs::write(racine.join(".build.info"), build_info_deux_produits()).unwrap();
    let forever = racine.join("_forever_");
    fs::create_dir_all(&forever).unwrap();

    // Racine + produit demandé.
    let (r, e) = resolve_install(&racine, Some("wowf")).unwrap();
    assert_eq!(r, racine);
    assert_eq!(e.fields["Product"], "wowf");

    // Dossier `_forever_` sans produit : produit déduit (wowf), racine = parent.
    let (r, e) = resolve_install(&forever, None).unwrap();
    assert_eq!(r, racine);
    assert_eq!(e.fields["Product"], "wowf");

    // Dossier `_forever_` avec un produit explicite : le paramètre gagne.
    let (_, e) = resolve_install(&forever, Some("wow_classic_beta")).unwrap();
    assert_eq!(e.fields["Product"], "wow_classic_beta");

    // Produit absent : erreur nommée, pas d'ouverture d'un autre produit.
    match resolve_install(&racine, Some("wow")) {
        Err(CascError::ProductNotFound(p)) => assert_eq!(p, "wow"),
        Err(e) => panic!("erreur inattendue : {e}"),
        Ok(_) => panic!("le produit wow n'existe pas"),
    }

    // L'ouverture passe bien par la ligne wowf : elle échoue ensuite sur la
    // config de SA Build Key (fff...), pas sur celle de la bêta (bbb...).
    let opts = CascOpenOptions { product: Some("wowf".into()), listfile: None };
    match CascStorage::open_with(&racine, &opts) {
        Err(CascError::ConfigFileNotFound(h)) => assert_eq!(h, "ffffffffffffffffffffffffffffffff"),
        Err(e) => panic!("erreur inattendue : {e}"),
        Ok(_) => panic!("aucun Data/ synthétique : l'ouverture ne peut pas aboutir"),
    }
    match CascStorage::open_with(&forever, &CascOpenOptions::default()) {
        Err(CascError::ConfigFileNotFound(h)) => assert_eq!(h, "ffffffffffffffffffffffffffffffff"),
        Err(e) => panic!("erreur inattendue : {e}"),
        Ok(_) => panic!("aucun Data/ synthétique"),
    }
    let _ = fs::remove_dir_all(&racine);
}

#[test]
fn listfile_introuvable_est_une_erreur_nommee() {
    let racine = dossier_temporaire("listfile-absente");
    fs::write(racine.join(".build.info"), build_info_deux_produits()).unwrap();
    let opts = CascOpenOptions {
        product: Some("wowf".into()),
        listfile: Some(racine.join("absente.csv")),
    };
    assert!(matches!(CascStorage::open_with(&racine, &opts), Err(CascError::Listfile(..))));
    let _ = fs::remove_dir_all(&racine);
}

/// Root MFST synthétique (8.2 à 10.x : en-tête `total, named`, blocs de 12 octets
/// `num_records, content_flags, locale_flags`) : un bloc, FileDataID croissants,
/// CKey bidon, hachages de noms seulement si `noms` est fourni.
fn root_synthetique(fdids: &[u32], noms: Option<&[u64]>) -> Vec<u8> {
    let mut d = b"MFST".to_vec();
    d.extend_from_slice(&(fdids.len() as u32).to_le_bytes()); // total
    d.extend_from_slice(&(noms.map_or(0, |n| n.len()) as u32).to_le_bytes()); // named
    d.extend_from_slice(&(fdids.len() as u32).to_le_bytes()); // num_records
    let content_flags: u32 = if noms.is_some() { 0 } else { 0x1000_0000 };
    d.extend_from_slice(&content_flags.to_le_bytes());
    d.extend_from_slice(&0x2u32.to_le_bytes()); // locale enUS
    blocs(&mut d, fdids, noms);
    d
}

/// Root `TSFM` version 2, celle de la vraie installation Forever (1.60.1.70450) :
/// en-tête de 24 octets, blocs de 17 octets dont le drapeau `NoNameHash` est dans
/// le second mot (`80 00 00 00 | 00 00 00 12 | 04` mesurés sur le premier bloc).
/// Deux blocs : le premier sans noms, le second nommé.
fn root_tsfm_v2(sans_noms: &[u32], nommes: &[(u32, u64)]) -> Vec<u8> {
    let mut d = b"TSFM".to_vec();
    for v in [24u32, 2, (sans_noms.len() + nommes.len()) as u32, nommes.len() as u32, 0] {
        d.extend_from_slice(&v.to_le_bytes());
    }
    for (fdids, noms, unk2) in [(sans_noms.to_vec(), None, 0x1200_0000u32), (nommes.iter().map(|n| n.0).collect(), Some(nommes.iter().map(|n| n.1).collect::<Vec<_>>()), 0)] {
        d.extend_from_slice(&(fdids.len() as u32).to_le_bytes());
        d.extend_from_slice(&0x173f6u32.to_le_bytes()); // locales
        d.extend_from_slice(&0x80u32.to_le_bytes()); // unk1
        d.extend_from_slice(&unk2.to_le_bytes());
        d.push(4); // unk3
        blocs(&mut d, &fdids, noms.as_deref());
    }
    d
}

fn blocs(d: &mut Vec<u8>, fdids: &[u32], noms: Option<&[u64]>) {
    let mut precedent: i64 = -1;
    for &f in fdids {
        d.extend_from_slice(&((i64::from(f) - precedent - 1) as i32).to_le_bytes());
        precedent = i64::from(f);
    }
    for (i, _) in fdids.iter().enumerate() {
        d.extend_from_slice(&[i as u8 + 1; 16]);
    }
    if let Some(noms) = noms {
        for h in noms {
            d.extend_from_slice(&h.to_le_bytes());
        }
    }
}

#[test]
fn racine_tsfm_v2_lit_tous_les_blocs() {
    let nom = path_hash("Interface\\FrameXML\\FrameXML.toc");
    let root = RootFile::parse(&root_tsfm_v2(&[100, 1_349_477, 2_000_000], &[(5_000_000, nom)])).unwrap();
    assert_eq!(root.by_file_data_id.len(), 4, "les deux blocs");
    assert!(root.by_file_data_id.contains_key(&1_349_477));
    assert_eq!(root.by_name_hash.len(), 1, "seul le second bloc porte des noms");
    assert_eq!(root.by_name_hash.get(&nom), Some(&5_000_000));
}

#[test]
fn racine_sans_noms_resolue_par_listfile() {
    let root = RootFile::parse(&root_synthetique(&[1_349_477, 2_000_000], None)).unwrap();
    assert_eq!(root.by_file_data_id.len(), 2);
    assert!(root.by_name_hash.is_empty(), "racine sans noms");

    let lf = Listfile::parse(
        "1349477;dbfilesclient/map.db2\n\
         2000000;Creature\\Murloc\\Murloc.m2\n\
         7;absent/du/root.m2\n",
    );
    assert_eq!(resolve_path_in(&root, None, "DBFilesClient\\Map.db2"), None, "sans listfile : rien");
    assert_eq!(resolve_path_in(&root, Some(&lf), "DBFilesClient\\Map.db2"), Some(1_349_477));
    assert_eq!(resolve_path_in(&root, Some(&lf), "creature/murloc/MURLOC.M2"), Some(2_000_000));
    assert_eq!(resolve_path_in(&root, Some(&lf), "absent/du/root.m2"), None, "FileDataID hors root");
    assert_eq!(resolve_path_in(&root, Some(&lf), "inconnu.m2"), None);
}

#[test]
fn racine_avec_noms_jenkins_avant_listfile() {
    let chemin = "DBFilesClient\\Map.db2";
    let root = RootFile::parse(&root_synthetique(&[10, 20], Some(&[path_hash(chemin), path_hash("Autre\\Fichier.m2")]))).unwrap();
    assert_eq!(root.by_name_hash.len(), 2);

    // La listfile contredit le root pour ce chemin : Jenkins gagne.
    let lf = Listfile::parse("20;dbfilesclient/map.db2\n10;seulement/listfile.m2\n");
    assert_eq!(resolve_path_in(&root, Some(&lf), chemin), Some(10));
    assert_eq!(resolve_path_in(&root, None, "dbfilesclient/map.db2"), Some(10), "casse et / normalisés");
    // Chemin absent des hachages : repli sur la listfile.
    assert_eq!(resolve_path_in(&root, Some(&lf), "seulement/listfile.m2"), Some(10));
}
