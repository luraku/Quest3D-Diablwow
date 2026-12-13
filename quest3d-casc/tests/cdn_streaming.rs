use quest3d_casc::cdn::{CascRemoteStorage, TactClient};

#[test]
fn test_tact_query_versions_and_cdns() {
    let tact = TactClient::new();
    let version = tact.query_version("wow_classic", "eu");
    assert!(version.is_ok(), "Doit récupérer la version wow_classic via TACT HTTPS");
    let v = version.unwrap();
    assert!(!v.build_config.is_empty());
    assert!(!v.cdn_config.is_empty());

    let cdns = tact.query_cdns("wow_classic", "eu");
    assert!(cdns.is_ok(), "Doit récupérer les serveurs CDN wow_classic");
    let c = cdns.unwrap();
    assert!(!c.hosts.is_empty());
    assert_eq!(c.path, "tpr/wow");
}

#[test]
#[ignore = "Télécharge en direct depuis le CDN Blizzard (nécessite réseau)"]
fn test_remote_casc_streaming_resolution() {
    // Tester avec wow_classic (WotLK / Era / Classic)
    let storage = CascRemoteStorage::open("wow_classic", "eu", None)
        .expect("Ouverture du stockage distant CASC CDN wow_classic");

    println!("Stockage ouvert: {} v{}", storage.product(), storage.version_name());
    println!("Fichiers root: {}", storage.root_file_count());
    println!("Chemins nommés: {}", storage.root_named_count());

    assert!(storage.root_file_count() > 100_000);

    // Tester la résolution d'un fichier par chemin logique
    let test_path = r"Interface\Icons\INV_Misc_QuestionMark.blp";
    let fdid = storage.resolve_path(test_path);
    println!("Résolution de '{}' -> FileDataID {:?}", test_path, fdid);
    assert!(fdid.is_some());

    // Télécharger et décompresser le fichier
    let bytes = storage.read_by_path(test_path);
    assert!(bytes.is_ok(), "Lecture du fichier BLP depuis le CDN via Range request");
    let blp_data = bytes.unwrap();
    println!("Taille reçue pour INV_Misc_QuestionMark.blp: {} octets", blp_data.len());
    assert!(blp_data.len() > 100);
    assert_eq!(&blp_data[0..4], b"BLP2", "L'en-tête du fichier doit être BLP2");
}
