//! TSK-1050 : partie solo. `quest3d --solo [--solo-zone elwynn] [--solo-bots N]` heberge le monde
//! (`quest3d-serveur`) dans le processus du client, sur des ports choisis par le systeme : pas de
//! serveur a lancer, pas de port a regler, pas de conflit avec un autre serveur de la machine.
//! L'avant-jeu (`glue_lua`) s'authentifie en silence aupres de ce monde, rejoint son seul royaume
//! et entre en jeu avec le premier personnage.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::path::PathBuf;

use bevy::prelude::*;

/// Le compte du monde interne : jamais saisi, jamais ecrit dans `connection.json`.
pub const COMPTE: (&str, &str) = ("quest3d", "quest3d");

/// Ce que demande la ligne de commande.
#[derive(Debug, PartialEq)]
pub struct OptionsSolo {
    pub zone: String,
    pub bots: u32,
}

/// `--solo` et ses options, ou rien.
pub fn lire_les_options(args: &[String]) -> Option<OptionsSolo> {
    if !args.iter().any(|a| a == "--solo") {
        return None;
    }
    let valeur = |nom: &str| args.iter().position(|a| a == nom).and_then(|i| args.get(i + 1)).filter(|v| !v.starts_with("--")).cloned();
    Some(OptionsSolo {
        zone: valeur("--solo-zone").unwrap_or_else(|| "elwynn".into()),
        bots: valeur("--solo-bots").and_then(|v| v.parse().ok()).unwrap_or(0),
    })
}

/// La partie en cours : le monde vit tant que la ressource vit (son `Drop` ferme les ports).
#[derive(Resource)]
pub struct PartieSolo {
    pub port_auth: u16,
    /// TSK-1046 : race du personnage cree pour la survie, nee dans la zone du monde solo.
    pub race_de_depart: u8,
    _monde: quest3d_serveur::Serveur,
}

/// TSK-1046 : race dont la zone de depart est celle du monde solo (orc a Durotar, humain sinon).
pub fn race_de_la_zone(zone: &str) -> u8 {
    match zone {
        "durotar" => 2,
        _ => 1,
    }
}

/// Demarre le monde de la partie solo. Base : `QUEST3D_SERVEUR_BASE`, sinon la base complete
/// `<donnees>/monde_complet.sqlite` (TSK-1427 suite : vrais ennemis des donjons et raids de la survie),
/// sinon `<donnees>/<zone>.sqlite`, avec `<donnees>` = `QUEST3D_SERVEUR_DONNEES` ou
/// `<racine>/tests_data/acore` (comme `quest3d-serveur --zone`) ; personnages
/// dans `<racine>/WTF/serveur/personnages.json`, ceux du serveur local du lanceur.
pub fn demarrer(options: &OptionsSolo) -> std::io::Result<PartieSolo> {
    let racine = crate::chemins::racine();
    let donnees = quest3d_plateforme::env::var("QUEST3D_SERVEUR_DONNEES").map(PathBuf::from).unwrap_or_else(|_| racine.join("tests_data/acore"));
    let base = quest3d_serveur::choisir_la_base(&donnees, &options.zone);
    let config = quest3d_serveur::Config {
        port_auth: 0,
        port_monde: 0,
        comptes: vec![(COMPTE.0.into(), COMPTE.1.into())],
        fichier_des_personnages: racine.join("WTF/serveur/personnages.json"),
        base: base.est_fichier().then_some(base),
        bots: options.bots,
        // TSK-1065 / TSK-1063 : le monde lit dans le client la hauteur du terrain (bots et
        // creatures poses au sol) et les sorts du joueur.
        client: crate::world_source::resolve_mpq_client_dir(),
        carte: Some(quest3d_serveur::carte_de_la_zone(&options.zone)),
        ..Default::default()
    };
    let monde = quest3d_serveur::Serveur::demarrer(config)?;
    Ok(PartieSolo { port_auth: monde.port_auth(), race_de_depart: race_de_la_zone(&options.zone), _monde: monde })
}

/// Preuve de rendu (TSK-1050), comme `QUEST3D_CAPTURE_CHARGEMENT` : `QUEST3D_CAPTURE_EN_JEU=<chemin>`
/// photographie l'ecran 10 s apres l'entree en jeu, sans toucher au clavier ni au focus.
pub fn capture_en_jeu_system(commands: Commands, time: Res<Time>, depuis: Local<f32>, faite: Local<bool>) {
    capture_differee(commands, &time, depuis, faite, 10.0, "QUEST3D_CAPTURE_EN_JEU");
}

/// TSK-1050 C02b : `QUEST3D_CAPTURE_AVANT_JEU=<chemin>` photographie l'avant-jeu 25 s apres le
/// lancement : sans personnage, la partie solo s'y arrete sur la creation.
pub fn capture_avant_jeu_system(commands: Commands, time: Res<Time>, depuis: Local<f32>, faite: Local<bool>) {
    capture_differee(commands, &time, depuis, faite, 25.0, "QUEST3D_CAPTURE_AVANT_JEU");
}

fn capture_differee(mut commands: Commands, time: &Time, mut depuis: Local<f32>, mut faite: Local<bool>, delai: f32, variable: &str) {
    if *faite {
        return;
    }
    *depuis += time.delta_secs();
    if *depuis < delai {
        return;
    }
    *faite = true;
    if let Ok(chemin) = quest3d_plateforme::env::var(variable) {
        info!("[solo] capture ({variable}) : {chemin}");
        commands.spawn(bevy::render::view::screenshot::Screenshot::primary_window()).observe(bevy::render::view::screenshot::save_to_disk(chemin));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn tsk1050_les_options_solo_se_lisent() {
        assert_eq!(lire_les_options(&args(&["--ui-lua"])), None);
        assert_eq!(lire_les_options(&args(&["--solo"])), Some(OptionsSolo { zone: "elwynn".into(), bots: 0 }));
        assert_eq!(lire_les_options(&args(&["--solo", "--solo-zone", "durotar", "--solo-bots", "4"])), Some(OptionsSolo { zone: "durotar".into(), bots: 4 }));
        assert_eq!(lire_les_options(&args(&["--solo", "--solo-bots", "--hidden-window"])), Some(OptionsSolo { zone: "elwynn".into(), bots: 0 }));
        // TSK-1046 : le personnage de survie nait dans la zone du monde solo.
        assert_eq!((race_de_la_zone("durotar"), race_de_la_zone("elwynn")), (2, 1));
    }

    /// Le monde interne ecoute sur des ports libres et se ferme avec la partie.
    #[test]
    fn tsk1050_le_monde_interne_ecoute_puis_se_ferme() {
        let partie = demarrer(&OptionsSolo { zone: "inexistante".into(), bots: 0 }).expect("monde");
        let port = partie.port_auth;
        assert_ne!(port, 0);
        assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_ok());
        drop(partie);
        std::thread::sleep(quest3d_plateforme::time::Duration::from_millis(300));
        assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_err(), "port ferme avec la partie");
    }
}
