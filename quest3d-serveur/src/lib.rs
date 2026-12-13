//! TSK-984 : serveur local 3.3.5a minimal pour jouer hors ligne avec Quest3D, sans AzerothCore.
//! Etape 1 : authentification SRP6, royaume unique, personnages dans un JSON, monde vide
//! (le joueur seul, a sa position). Jamais un serveur de production : ecoute sur l'adresse de
//! bouclage par defaut, un compte en memoire, aucune persistance hors du fichier des personnages.

pub mod auth;
pub mod banque;
pub mod base;
pub mod bots;
pub mod combat;
pub mod familier;
pub mod joueur;
pub mod monde;
pub mod objets;
pub mod personnages;
pub mod peuplement;
pub mod quetes;
pub mod social;
pub mod sol;
pub mod sol_wmo;
pub mod sorts;
pub mod srp6_serveur;
pub mod survie;

use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use auth::{Comptes, Royaume};
use base::Base;
use monde::EtatDuMonde;
use personnages::Personnages;
use peuplement::Peuplement;

pub struct Config {
    /// Adresse d'ecoute, `127.0.0.1` par defaut.
    pub adresse: String,
    /// 0 = port libre choisi par le systeme (tests).
    pub port_auth: u16,
    pub port_monde: u16,
    pub nom_du_royaume: String,
    pub comptes: Vec<(String, String)>,
    pub fichier_des_personnages: PathBuf,
    pub base: Option<PathBuf>,
    /// Joueurs factices crees autour de chaque joueur a son entree en jeu.
    pub bots: u32,
    /// TSK-1063 : dossier `Data` du client, pour lire ses sorts ; sans lui, les sorts du joueur
    /// partent sans degats ni soins (visuel seul).
    pub client: Option<PathBuf>,
    /// TSK-1064 : evenements (`game_event`) dont les apparitions sont montrees ; aucun par defaut.
    pub evenements: Vec<u32>,
    /// TSK-1427 suite : carte du peuplement du monde. Sans elle, celle notee par l'import de la base
    /// (`quest3d_import`) ; une base complete n'en note aucune (carte 0 par defaut).
    pub carte: Option<u32>,
    /// TSK-607 : catalogue de sorts impose (fixture de test), prioritaire sur celui du client.
    pub sorts: Option<sorts::CatalogueDesSorts>,
}

/// TSK-1427 suite (2026-11-30) : nom de la base complete d'AzerothCore (`scripts/importer_acore.py` sans
/// `--zone`), cherchee a cote des bases de zone.
pub const BASE_COMPLETE: &str = "monde_complet.sqlite";

/// TSK-1427 suite : la base du serveur local pour la zone `zone` (`elwynn`, `durotar`) du dossier
/// `donnees` : `QUEST3D_SERVEUR_BASE` si ce fichier existe, sinon la base complete
/// `<donnees>/monde_complet.sqlite` si elle existe, sinon la base de la zone `<donnees>/<zone>.sqlite`
/// (existante ou non : l'appelant decide). La base complete a les creatures de toutes les cartes
/// (instances comprises) : la survie y trouve les vrais ennemis et boss des donjons et raids.
pub fn choisir_la_base(donnees: &std::path::Path, zone: &str) -> PathBuf {
    if let Some(b) = std::env::var_os("QUEST3D_SERVEUR_BASE").map(PathBuf::from).filter(|b| b.is_file()) {
        return b;
    }
    let complete = donnees.join(BASE_COMPLETE);
    if complete.is_file() {
        return complete;
    }
    donnees.join(format!("{zone}.sqlite"))
}

/// TSK-1427 suite : carte du monde d'une zone de depart (`durotar` : Kalimdor, sinon les royaumes de
/// l'Est), pour le peuplement d'une base complete.
pub fn carte_de_la_zone(zone: &str) -> u32 {
    match zone {
        "durotar" => 1,
        _ => 0,
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            adresse: "127.0.0.1".into(),
            port_auth: 3724,
            port_monde: 8085,
            nom_du_royaume: "Quest3D".into(),
            comptes: vec![("quest3d".into(), "quest3d".into())],
            fichier_des_personnages: PathBuf::from("WTF/serveur/personnages.json"),
            base: None,
            bots: 0,
            client: None,
            evenements: Vec::new(),
            carte: None,
            sorts: None,
        }
    }
}

pub struct Serveur {
    port_auth: u16,
    port_monde: u16,
    adresse: String,
    arret: Arc<AtomicBool>,
    pub etat: Arc<EtatDuMonde>,
}

impl Serveur {
    /// Ouvre les deux ports et lance les boucles d'acceptation sur leurs threads.
    pub fn demarrer(config: Config) -> std::io::Result<Self> {
        let ecoute_monde = TcpListener::bind((config.adresse.as_str(), config.port_monde))?;
        let ecoute_auth = TcpListener::bind((config.adresse.as_str(), config.port_auth))?;
        let port_monde = ecoute_monde.local_addr()?.port();
        let port_auth = ecoute_auth.local_addr()?.port();

        let base = match &config.base {
            Some(chemin) => Some(Arc::new(Base::ouvrir(chemin).map_err(std::io::Error::other)?)),
            None => None,
        };
        // Le peuplement de la carte de la zone importee, charge une fois (quelques milliers de lignes ;
        // TSK-1427 suite : une carte entiere d'une base complete, ~30 000 creatures, 1 a 2 s).
        let mut peuplement = match &base {
            Some(b) => {
                if !b.indexee() {
                    eprintln!("base : sans index, le chargement d'une base complete est tres lent ; `python3 scripts/importer_acore.py --indexer <base>`");
                }
                Peuplement::charger_avec_les_evenements(b, config.carte.unwrap_or_else(|| b.zone_et_carte().1), &config.evenements)
            }
            None => Peuplement::vide(),
        };
        // TSK-1063 : les sorts du joueur, lus dans le client s'il est donne.
        if let Some(client) = &config.client {
            match sol::Sol::depuis_le_client(client) {
                Ok(s) => peuplement.sol = Some(Arc::new(s)),
                Err(e) => eprintln!("sol : {e} ; les bots garderont la hauteur du joueur"),
            }
            match sorts::CatalogueDesSorts::depuis_le_client(client) {
                Ok(c) => {
                    println!("sorts : {} lus dans {}", c.sorts.len(), client.display());
                    peuplement.sorts = Arc::new(c);
                }
                Err(e) => eprintln!("sorts : {e} ; les sorts du joueur n'auront que leur visuel"),
            }
            // TSK-1082 : prix des emplacements de sac de banque.
            match banque::prix_depuis_le_client(client) {
                Ok(p) => peuplement.prix_de_banque = p,
                Err(e) => eprintln!("banque : {e} ; aucun emplacement de sac de banque a vendre"),
            }
        }
        if let Some(catalogue) = config.sorts {
            peuplement.sorts = Arc::new(catalogue);
        }
        let peuplement = Arc::new(peuplement);
        let comptes = Arc::new(Comptes::nouveaux(&config.comptes));
        let personnages = Arc::new(Mutex::new(Personnages::charger(&config.fichier_des_personnages)));
        let arret = Arc::new(AtomicBool::new(false));
        let etat = Arc::new(EtatDuMonde::nouveau(comptes.clone(), personnages, base, peuplement, config.bots, arret.clone()));
        // TSK-990 : un seul thread avance les mobiles du monde pour toutes les sessions.
        let etat_du_monde = etat.clone();
        std::thread::spawn(move || monde::simuler_le_monde(etat_du_monde));

        let royaume = Royaume { nom: config.nom_du_royaume.clone(), adresse: format!("{}:{}", config.adresse, port_monde) };
        let arret_auth = arret.clone();
        std::thread::spawn(move || auth::servir(ecoute_auth, comptes, royaume, arret_auth));
        let etat_monde = etat.clone();
        std::thread::spawn(move || monde::servir(ecoute_monde, etat_monde));

        Ok(Self { port_auth, port_monde, adresse: config.adresse, arret, etat })
    }

    pub fn port_auth(&self) -> u16 {
        self.port_auth
    }

    pub fn port_monde(&self) -> u16 {
        self.port_monde
    }

    /// Arrete les boucles d'acceptation (les sessions ouvertes se terminent avec leur socket).
    pub fn arreter(&self) {
        self.arret.store(true, Ordering::SeqCst);
        let _ = std::net::TcpStream::connect((self.adresse.as_str(), self.port_auth));
        let _ = std::net::TcpStream::connect((self.adresse.as_str(), self.port_monde));
    }
}

impl Drop for Serveur {
    fn drop(&mut self) {
        self.arreter();
    }
}
