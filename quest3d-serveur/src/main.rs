//! `quest3d-serveur --zone elwynn` : serveur local 3.3.5a pour Quest3D (TSK-984).
//! Options : `--compte NOM:MOTDEPASSE` (defaut quest3d:quest3d, repetable pour plusieurs sessions), `--port-auth 3724`,
//! `--port-monde 8085`, `--adresse 127.0.0.1`, `--personnages WTF/serveur/personnages.json`,
//! `--base chemin.sqlite` (sinon `QUEST3D_SERVEUR_BASE`, puis la base complete
//! `tests_data/acore/monde_complet.sqlite` si elle existe, puis `tests_data/acore/<zone>.sqlite` ;
//! `QUEST3D_SERVEUR_DONNEES` remplace `tests_data/acore`), `--bots N` (joueurs factices),
//! `--client <Data>` (sinon `QUEST3D_MPQ_CLIENT`) pour jouer les sorts du joueur (TSK-1063).

use std::path::PathBuf;

use quest3d_serveur::{Config, Serveur};

fn main() {
    let mut config = Config::default();
    let mut zone: Option<String> = None;
    let mut comptes_donnes = false;
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        let mut valeur = || arguments.next();
        match argument.as_str() {
            "--zone" => zone = valeur(),
            "--base" => config.base = valeur().map(PathBuf::from),
            "--adresse" => config.adresse = valeur().unwrap_or(config.adresse),
            "--port-auth" => config.port_auth = valeur().and_then(|v| v.parse().ok()).unwrap_or(config.port_auth),
            "--port-monde" => config.port_monde = valeur().and_then(|v| v.parse().ok()).unwrap_or(config.port_monde),
            "--personnages" => config.fichier_des_personnages = valeur().map(PathBuf::from).unwrap_or(config.fichier_des_personnages),
            "--royaume" => config.nom_du_royaume = valeur().unwrap_or(config.nom_du_royaume),
            // TSK-1063 : dossier Data du client, pour ses sorts (defaut : QUEST3D_MPQ_CLIENT).
            "--client" => config.client = valeur().map(PathBuf::from),
            // TSK-1064 : montrer les apparitions d'un evenement (repetable), ecartees sinon.
            "--evenement" => config.evenements.extend(valeur().and_then(|v| v.parse::<u32>().ok())),
            "--bots" => config.bots = valeur().and_then(|v| v.parse().ok()).unwrap_or(0),
            // TSK-990 : repetable, un compte par session (le premier remplace le compte par defaut).
            "--compte" => {
                if let Some((nom, mot_de_passe)) = valeur().as_deref().and_then(|v| v.split_once(':')) {
                    if comptes_donnes {
                        config.comptes.push((nom.to_string(), mot_de_passe.to_string()));
                    } else {
                        config.comptes = vec![(nom.to_string(), mot_de_passe.to_string())];
                        comptes_donnes = true;
                    }
                }
            }
            "--aide" | "--help" | "-h" => {
                println!("quest3d-serveur [--zone elwynn|durotar] [--base x.sqlite] [--compte NOM:MDP]... [--port-auth N] [--port-monde N] [--adresse A] [--personnages f.json] [--bots N] [--client Data] [--evenement N]...");
                return;
            }
            autre => eprintln!("argument ignore : {autre}"),
        }
    }
    if config.client.is_none() {
        config.client = std::env::var_os("QUEST3D_MPQ_CLIENT").map(PathBuf::from);
    }
    if config.base.is_none() {
        if let Some(zone) = &zone {
            let racine = std::env::var("QUEST3D_SERVEUR_DONNEES").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("tests_data/acore"));
            // TSK-1427 suite : la base complete si elle est la, sinon celle de la zone.
            config.base = Some(quest3d_serveur::choisir_la_base(&racine, zone));
        }
    }
    if let Some(zone) = &zone {
        config.carte = Some(quest3d_serveur::carte_de_la_zone(zone));
    }
    let debut = std::time::Instant::now();
    let serveur = match Serveur::demarrer(config) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("demarrage impossible : {e}");
            std::process::exit(1);
        }
    };
    if let Some(base) = &serveur.etat.base {
        let (zone, carte) = base.zone_et_carte();
        let peuplement = &serveur.etat.peuplement;
        println!(
            "base : zone {zone}, carte {carte}{}, {} creatures et {} objets charges, {} chemins, en {:.1} s",
            if base.complete() { " (base complete)" } else { "" },
            peuplement.creatures.len(),
            peuplement.objets.len(),
            peuplement.chemins.len(),
            debut.elapsed().as_secs_f32()
        );
        let _ = base.nombre_de_creatures();
    }
    println!("authentification sur le port {}, monde sur le port {} ; Ctrl-C pour arreter", serveur.port_auth(), serveur.port_monde());
    loop {
        std::thread::park();
    }
}
