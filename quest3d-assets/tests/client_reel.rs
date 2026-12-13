//! TSK-1009 etape 8 -- generation complete sur le vrai client, quand `QUEST3D_MPQ_CLIENT` pointe son
//! dossier `Data` (sans lui, le test le dit et ne verifie rien : aucun chemin propre a une machine,
//! TSK-708). Avec `QUEST3D_ASSETS_REFERENCE` (un dossier `assets` produit ailleurs, par exemple sur
//! le Mac), l'interface est comparee a la sienne et le resume imprime.
//!
//! `QUEST3D_MPQ_CLIENT=<Data> cargo test --release -p quest3d-assets --test client_reel -- --nocapture`

use std::path::PathBuf;

use quest3d_assets::{executer, Demande, Etape};

#[test]
fn toutes_les_etapes_sur_le_vrai_client() {
    let Some(client) = std::env::var_os("QUEST3D_MPQ_CLIENT").map(PathBuf::from).filter(|p| p.is_dir()) else {
        eprintln!("QUEST3D_MPQ_CLIENT absent : generation sur le vrai client non verifiee");
        return;
    };
    let sortie = std::env::temp_dir().join(format!("quest3d-assets-client-reel-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&sortie);
    let demande = Demande {
        client,
        profil: "wotlk-hd".into(),
        sortie: sortie.clone(),
        etapes: Etape::TOUTES.to_vec(),
        forcer: true,
        constater: false,
        retouches: None,
        bases_du_monde: vec![PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests_data/acore/elwynn.sqlite")],
    };
    let mut journal = Vec::new();
    let bilan = executer(&demande, &mut |l| {
        println!("{l}");
        journal.push(l);
    })
    .expect("generation");
    assert_eq!(bilan.echecs, 0, "{journal:#?}");
    assert!(bilan.reussi(), "{:?}", bilan.diagnostic);

    let pack = sortie.join("ui/compiled_lua/wotlk-hd/Interface");
    assert!(pack.join("FrameXML/UIParent.xml.lua").is_file() && pack.join("GlueXML/AccountLogin.xml.lua").is_file());
    for police in ["frizqt__.ttf", "arialn.ttf", "friends.ttf", "morpheus.ttf", "skurri.ttf"] {
        assert!(sortie.join("fonts").join(police).is_file(), "{police}");
    }
    let modeles: Vec<serde_json::Value> = serde_json::from_slice(&std::fs::read(sortie.join("objects/modeles-natifs.json")).unwrap()).unwrap();
    assert!(modeles.iter().all(|m| m["ok"] == true), "{modeles:?}");
    let manifeste: serde_json::Value = serde_json::from_slice(&std::fs::read(sortie.join("vfx/wotlk-hd/manifest.json")).unwrap()).unwrap();
    let couverture = &manifeste["coverage"];
    println!("vfx : {} sorts, {} geometries, {} textures", couverture["spells"], couverture["geometry_models"], couverture["textures"]);
    // Le jeu du Mac (client HD) : 26 185 sorts, 1 088 geometries, 1 692 textures.
    assert!(couverture["spells"].as_u64().unwrap() > 20_000);
    assert!(couverture["geometry_models"].as_u64().unwrap() > 500);
    assert!(couverture["textures"].as_u64().unwrap() > 1_000);

    if let Some(reference) = std::env::var_os("QUEST3D_ASSETS_REFERENCE").map(PathBuf::from) {
        let c = quest3d_assets::interface::comparer(&pack, &reference.join("ui/compiled_lua/wotlk-hd/Interface"));
        println!("comparaison de l'interface : {}", c.resume());
    }
    let _ = std::fs::remove_dir_all(sortie);
}
