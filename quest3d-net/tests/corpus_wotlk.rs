//! TSK-1239 : corpus de vrais paquets WotLK 3.3.5 (AzerothCore) rejoue dans `dispatch_packet`, compare a une
//! reference figee. La reference est la sortie du code d'optim au 2026-11-14 : elle fige le comportement
//! actuel (elle ne prouve pas qu'il soit juste). Regeneration explicite :
//!   QUEST3D_CORPUS_REGEN=1 cargo test -p quest3d-net --test corpus_wotlk -- --nocapture
//! Nouveau corpus (journal `paquets.q3p` d'une session, secrets exclus) :
//!   QUEST3D_CORPUS_SOURCE=<paquets.q3p> cargo test -p quest3d-net --test corpus_wotlk extraire_le_corpus -- --ignored --nocapture
//! puis regenerer la reference.

use quest3d_net::packet::Packet;
use quest3d_net::world::dispatch::dispatch_packet;
use quest3d_net::world::replay::{lire_le_journal, nom_de_l_opcode, RECU};
use std::collections::BTreeMap;
use std::path::PathBuf;

fn racine() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}
fn corpus() -> PathBuf {
    racine().join("tests/corpus_wotlk/paquets_recus.q3p")
}
fn reference() -> PathBuf {
    racine().join("tests/corpus_wotlk/reference.txt")
}

/// La famille d'un opcode, d'apres son nom ; `None` hors des familles verrouillees.
fn famille(nom: &str) -> Option<&'static str> {
    if matches!(nom, "SMSG_UPDATE_OBJECT" | "SMSG_COMPRESSED_UPDATE_OBJECT" | "SMSG_DESTROY_OBJECT") {
        Some("objets")
    } else if nom.contains("QUEST") {
        Some("quete")
    } else if nom == "SMSG_MESSAGECHAT" {
        Some("chat")
    } else if nom.contains("MOVE") || nom.contains("SPLINE") {
        Some("mouvement")
    } else if nom.contains("ATTACK") || nom.contains("SPELL") || nom.contains("AURA") || nom.contains("THREAT") || nom == "SMSG_POWER_UPDATE" {
        Some("combat")
    } else if matches!(
        nom,
        "SMSG_LOGIN_VERIFY_WORLD" | "SMSG_INITIAL_SPELLS" | "SMSG_ACTION_BUTTONS" | "SMSG_INIT_WORLD_STATES" | "SMSG_MOTD" | "SMSG_INITIALIZE_FACTIONS" | "SMSG_ALL_ACHIEVEMENT_DATA"
    ) {
        Some("connexion")
    } else {
        None
    }
}

/// Rejoue le corpus (dans l'ordre, un seul fil : `dispatch_packet` garde un etat global) et rend le texte de reference.
fn rejouer() -> (String, BTreeMap<&'static str, (usize, usize)>) {
    let octets = std::fs::read(corpus()).expect("corpus illisible");
    let entrees = lire_le_journal(&octets).expect("corpus : pas un journal Q3P1");
    let mut corps = String::new();
    let mut familles: BTreeMap<&'static str, (usize, usize)> = BTreeMap::new();
    let (mut paquets, mut evenements) = (0usize, 0usize);
    for (i, e) in entrees.iter().enumerate() {
        let nom = nom_de_l_opcode(e.opcode);
        let evts = dispatch_packet(Packet::with_data(e.opcode, e.donnees.clone()));
        corps.push_str(&format!("#{i} {nom} (0x{:03X}) {} octets -> {} WorldEvent\n", e.opcode, e.donnees.len(), evts.len()));
        for ev in &evts {
            corps.push_str(&format!("  {ev:?}\n"));
        }
        paquets += 1;
        evenements += evts.len();
        if let Some(f) = famille(&nom) {
            let c = familles.entry(f).or_default();
            c.0 += 1;
            c.1 += evts.len();
        }
    }
    let mut texte = format!("# TSK-1239 reference : {paquets} paquets, {evenements} WorldEvent\n");
    for (f, (p, ev)) in &familles {
        texte.push_str(&format!("# famille {f} : {p} paquets, {ev} WorldEvent\n"));
    }
    texte.push_str(&corps);
    (texte, familles)
}

#[test]
fn le_corpus_wotlk_rejoue_donne_la_reference_figee() {
    let (texte, familles) = rejouer();
    for f in ["connexion", "objets", "mouvement", "combat", "chat", "quete"] {
        let (p, ev) = familles.get(f).copied().unwrap_or_default();
        println!("famille {f} : {p} paquets, {ev} WorldEvent");
        assert!(p >= 1, "aucun paquet de la famille {f} dans le corpus");
    }
    println!("{}", texte.lines().next().unwrap());
    if std::env::var("QUEST3D_CORPUS_REGEN").map(|v| v == "1").unwrap_or(false) {
        std::fs::write(reference(), &texte).unwrap();
        println!("reference regeneree : {}", reference().display());
        return;
    }
    let attendu = std::fs::read_to_string(reference()).expect("reference absente (QUEST3D_CORPUS_REGEN=1 pour la produire)");
    if attendu != texte {
        let (a, b): (Vec<_>, Vec<_>) = (attendu.lines().collect(), texte.lines().collect());
        let i = (0..a.len().max(b.len())).find(|&i| a.get(i) != b.get(i)).unwrap_or(0);
        panic!("difference avec la reference a la ligne {} :\n  attendu : {:?}\n  obtenu  : {:?}", i + 1, a.get(i), b.get(i));
    }
}

/// Extrait du journal d'une session les seuls paquets recus, sans horodatage ni paquet d'authentification.
#[test]
#[ignore]
fn extraire_le_corpus() {
    let source = std::env::var("QUEST3D_CORPUS_SOURCE").expect("QUEST3D_CORPUS_SOURCE=<paquets.q3p>");
    let entrees = lire_le_journal(&std::fs::read(source).unwrap()).expect("pas un journal Q3P1");
    let mut sortie = b"Q3P1".to_vec();
    let mut n = 0;
    for e in entrees.iter().filter(|e| e.genre == RECU && !nom_de_l_opcode(e.opcode).contains("AUTH")) {
        sortie.push(RECU);
        sortie.extend(0u32.to_le_bytes());
        sortie.extend(e.opcode.to_le_bytes());
        sortie.extend((e.donnees.len() as u32).to_le_bytes());
        sortie.extend(&e.donnees);
        n += 1;
    }
    std::fs::write(corpus(), sortie).unwrap();
    println!("corpus : {n} paquets -> {}", corpus().display());
}
