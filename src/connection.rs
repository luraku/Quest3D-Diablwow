//! Connection screen -- [TSK-212] Flux complet de connexion WoW :
//! 1. Authentification & Login stylisé WoW (Compte / Mot de passe).
//! 2. Sélection de Royaume (Realm List avec statut, population et type).
//! 3. Sélection de Personnage façon WoW (Localisation traduite en clair, Race, Classe, Niveau, Boutons d'action).

#[cfg(not(target_arch = "wasm32"))]
use std::io;
#[cfg(not(target_arch = "wasm32"))]
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Mutex;
use quest3d_plateforme::time::Duration;
#[cfg(not(target_arch = "wasm32"))]
use quest3d_plateforme::time::Instant;

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

#[cfg(not(target_arch = "wasm32"))]
use quest3d_net::auth::handler::authenticate;
use quest3d_net::auth::handler::{AuthSession, Realm};

/// Paramètres de connexion
#[derive(Resource)]
pub struct ConnectionParams {
    pub host: String,
    pub port: String,
    pub username: String,
    pub password: String,
    pub custom_data_dir: String,
    /// TSK-321 (DEC-015) : pipeline de rendu choisi sur l'écran de
    /// connexion ("bake"/"mpq"/"auto"/"dual") -- appliqué au PROCHAIN
    /// lancement (écrit dans `connection.json`, relu par `main()` avant la
    /// résolution `world_source::resolve_data_source()` ; pas de hot-swap
    /// en cours de session, cf. TSK-321).
    pub pipeline_mode: String,
    /// TSK-321 : répertoire client MPQ à utiliser pour le pipeline natif
    /// (canal `mpq`, actif seul ou en mode `dual`) -- pré-rempli avec le
    /// premier candidat existant (`world_source::mpq_client_candidates`).
    pub mpq_dir: String,
    /// TSK-337 (Axe B) : produit CDN (ex: "wow_classic", "wow_classic_era", "wow")
    pub cdn_product: String,
    /// TSK-337 (Axe B) : région CDN (ex: "eu", "us", "kr", "cn", "tw")
    pub cdn_region: String,
    /// TSK-1003 : protocole du serveur, choisi avant le premier paquet (`PROTOCOLE_3_3_5` : SRP6 sur
    /// 3724 ; `PROTOCOLE_4_4_2` : Battle.net REST puis TLS 1119, `quest3d-net-moderne`).
    pub protocole: String,
}

/// TSK-1003 : les protocoles connus de l'ecran de connexion.
pub const PROTOCOLE_3_3_5: &str = "3.3.5";
pub const PROTOCOLE_4_4_2: &str = "4.4.2";
/// TSK-1386 : Retail 12.1.5 (feature `retail`), Battle.net puis monde Retail (`quest3d-client-retail`).
pub const PROTOCOLE_RETAIL: &str = "12.1.5";
#[cfg(not(feature = "retail"))]
pub const PROTOCOLES: &[&str] = &[PROTOCOLE_3_3_5, PROTOCOLE_4_4_2];
#[cfg(feature = "retail")]
pub const PROTOCOLES: &[&str] = &[PROTOCOLE_3_3_5, PROTOCOLE_4_4_2, PROTOCOLE_RETAIL];

/// TSK-1105 : `QUEST3D_SERVEUR` (`hote` ou `hote:port`, pose par l'ecran de demarrage Android)
/// passe avant le serveur sauvegarde.
fn serveur_impose(valeur: Option<&str>) -> Option<(String, Option<String>)> {
    let v = valeur?.trim();
    if v.is_empty() {
        return None;
    }
    Some(match v.rsplit_once(':') {
        Some((hote, port)) if !hote.is_empty() && port.parse::<u16>().is_ok() => (hote.to_string(), Some(port.to_string())),
        _ => (v.to_string(), None),
    })
}

impl Default for ConnectionParams {
    fn default() -> Self {
        let saved = load_saved();
        let impose = serveur_impose(quest3d_plateforme::env::var("QUEST3D_SERVEUR").ok().as_deref());
        let mut params = Self::depuis_la_sauvegarde(saved);
        if let Some((hote, port)) = impose {
            params.host = hote;
            if let Some(p) = port {
                params.port = p;
            }
        }
        params
    }
}

impl ConnectionParams {
    fn depuis_la_sauvegarde(saved: Option<SavedConnectionParams>) -> Self {
        Self {
            host: saved
                .as_ref()
                .map(|s| s.host.clone())
                .unwrap_or_else(|| "127.0.0.1".to_string()),
            port: saved
                .as_ref()
                .map(|s| s.port.to_string())
                .unwrap_or_else(|| "3724".to_string()),
            username: saved.as_ref().map(|s| s.username.clone()).unwrap_or_default(),
            password: String::new(),
            custom_data_dir: saved
                .as_ref()
                .and_then(|s| s.custom_data_dir.clone())
                .unwrap_or_else(|| quest3d_plateforme::env::var("QUEST3D_OBJECTS_DIR").unwrap_or_else(|_| crate::chemins::objets_par_defaut())),
            pipeline_mode: saved
                .as_ref()
                .and_then(|s| s.pipeline_mode.clone())
                // TSK-321 (décision utilisateur) : défaut = `mpq` (pas
                // `auto`/`bake` comme avant DEC-015) tant que l'utilisateur
                // n'a jamais touché ce sélecteur.
                .unwrap_or_else(|| "mpq".to_string()),
            mpq_dir: saved
                .as_ref()
                .and_then(|s| s.mpq_dir.clone())
                .unwrap_or_else(|| {
                    crate::world_source::resolve_mpq_client_dir()
                        .map(|p| p.to_string_lossy().to_string())
                        .unwrap_or_default()
                }),
            cdn_product: saved
                .as_ref()
                .and_then(|s| s.cdn_product.clone())
                .unwrap_or_else(|| "wow_classic".to_string()),
            cdn_region: saved
                .as_ref()
                .and_then(|s| s.cdn_region.clone())
                .unwrap_or_else(|| "eu".to_string()),
            protocole: protocole_de(saved.as_ref()).to_string(),
        }
    }
}

/// TSK-1233 : `QUEST3D_PROTOCOLE`, puis le choix sauvegarde, puis un client 4.4.x detecte, sinon WotLK.
fn protocole_de(saved: Option<&SavedConnectionParams>) -> &'static str {
    crate::mode_cata::choisir_le_protocole(
        quest3d_plateforme::env::var("QUEST3D_PROTOCOLE").ok().as_deref(),
        saved.and_then(|s| s.protocole.as_deref()),
        quest3d_plateforme::env::var("QUEST3D_CASC_CLIENT").ok().filter(|v| !v.trim().is_empty()).map(std::path::PathBuf::from).as_deref(),
    )
}

/// TSK-1283 : le protocole de depart seul. `mode_cata::actif()` s'en sert : passer par `ConnectionParams::default()`
/// resolvait `mpq_dir`, qui rappelle `actif()` pendant son initialisation (interblocage sans `QUEST3D_MPQ_CLIENT`).
pub fn protocole_de_depart() -> &'static str {
    protocole_de(load_saved().as_ref())
}

#[derive(Serialize, Deserialize)]
struct SavedConnectionParams {
    host: String,
    port: u16,
    username: String,
    custom_data_dir: Option<String>,
    pipeline_mode: Option<String>,
    mpq_dir: Option<String>,
    cdn_product: Option<String>,
    cdn_region: Option<String>,
    /// TSK-1003 : protocole (absent : 3.3.5).
    protocole: Option<String>,
}

fn config_path() -> Option<std::path::PathBuf> {
    Some(dirs::config_dir()?.join("quest3d").join("connection.json"))
}

fn load_saved() -> Option<SavedConnectionParams> {
    let data = quest3d_plateforme::fs::read_to_string(config_path()?).ok()?;
    serde_json::from_str(&data).ok()
}

pub fn saved_pipeline_choice_full() -> Option<(String, String, String, String, String)> {
    let saved = load_saved()?;
    Some((
        saved.pipeline_mode.unwrap_or_default(),
        saved.mpq_dir.unwrap_or_default(),
        saved.custom_data_dir.unwrap_or_default(),
        saved.cdn_product.unwrap_or_else(|| "wow_classic".to_string()),
        saved.cdn_region.unwrap_or_else(|| "eu".to_string()),
    ))
}

pub(crate) fn save(params: &ConnectionParams) {
    let Ok(port) = params.port.parse::<u16>() else {
        return;
    };
    let Some(path) = config_path() else {
        return;
    };
    let Some(dir) = path.parent() else {
        return;
    };
    if quest3d_plateforme::fs::create_dir_all(dir).is_err() {
        return;
    }
    let saved = SavedConnectionParams {
        host: params.host.clone(),
        port,
        username: params.username.clone(),
        custom_data_dir: if params.custom_data_dir.is_empty() { None } else { Some(params.custom_data_dir.clone()) },
        pipeline_mode: if params.pipeline_mode.is_empty() { None } else { Some(params.pipeline_mode.clone()) },
        mpq_dir: if params.mpq_dir.is_empty() { None } else { Some(params.mpq_dir.clone()) },
        cdn_product: if params.cdn_product.is_empty() { None } else { Some(params.cdn_product.clone()) },
        cdn_region: if params.cdn_region.is_empty() { None } else { Some(params.cdn_region.clone()) },
        protocole: if params.protocole.is_empty() { None } else { Some(params.protocole.clone()) },
    };
    if let Ok(json) = serde_json::to_string_pretty(&saved) {
        let _ = quest3d_plateforme::fs::write(path, json);
    }
}

pub(crate) type TestResult = Result<Duration, String>;
/// TSK-550 : l'erreur garde son code, que l'avant-jeu du client traduit en
/// ses propres messages (`LOGIN_UNKNOWN_ACCOUNT`...).
pub(crate) type ConnectResult = Result<AuthSession, quest3d_net::auth::handler::AuthError>;

#[derive(Resource, Default)]
pub struct ConnectionChannels {
    pub(crate) test_rx: Mutex<Option<Receiver<TestResult>>>,
    pub(crate) connect_rx: Mutex<Option<Receiver<ConnectResult>>>,
    /// TSK-1233 : reponse de la connexion 4.4.x (royaume et personnages, ou phrase d'erreur).
    pub(crate) moderne_rx: Mutex<Option<Receiver<Result<crate::mode_cata::ListeCata, String>>>>,
}

#[derive(Default)]
pub enum ConnectionStatus {
    #[default]
    Idle,
    Testing,
    TestOk(Duration),
    TestFailed(String),
    Connecting,
    Connected { realms: Vec<Realm>, session_key: Vec<u8> },
    ConnectFailed(String),
}

#[derive(Resource, Default)]
pub struct ConnectionState {
    pub status: ConnectionStatus,
    pub selected_character_guid: Option<u64>,
    #[allow(dead_code)]
    /// TSK-418 -- GUID en attente de confirmation de suppression (affiche un
    /// dialogue "Confirmer/Annuler" avant d'envoyer `WorldCommand::DeleteCharacter`).
    pub delete_confirm_guid: Option<u64>,
    /// TSK-421 -- nom du royaume rejoint, affiché sur la carte personnage de
    /// l'écran de sélection (façon Ascension), renseigné au clic sur "Rejoindre".
    pub connected_realm_name: Option<String>,
}

pub struct CharCreateForm {
    pub open: bool,
    pub name: String,
    pub race: u8,
    pub class: u8,
    pub gender: u8,
}

impl Default for CharCreateForm {
    fn default() -> Self {
        Self { open: false, name: String::new(), race: 1, class: 1, gender: 0 }
    }
}

#[derive(Resource, Default)]
pub struct CharCreateFormRes(pub CharCreateForm);

pub const RACES: &[(u8, &str)] = &[
    (1, "Humain"),
    (2, "Orc"),
    (3, "Nain"),
    (4, "Elfe de la nuit"),
    (5, "Mort-vivant"),
    (6, "Tauren"),
    (7, "Gnome"),
    (8, "Troll"),
    (10, "Elfe de sang"),
    (11, "Draeneï"),
];

pub const CLASSES: &[(u8, &str)] = &[
    (1, "Guerrier"),
    (2, "Paladin"),
    (3, "Chasseur"),
    (4, "Voleur"),
    (5, "Prêtre"),
    (6, "Chevalier de la mort"),
    (7, "Chaman"),
    (8, "Mage"),
    (9, "Démoniste"),
    (11, "Druide"),
];

pub fn class_name_and_color(class_id: u8) -> (&'static str, Color) {
    match class_id {
        1 => ("Guerrier", Color::srgb_u8(199, 156, 110)),
        2 => ("Paladin", Color::srgb_u8(245, 140, 186)),
        3 => ("Chasseur", Color::srgb_u8(171, 212, 115)),
        4 => ("Voleur", Color::srgb_u8(255, 245, 105)),
        5 => ("Prêtre", Color::srgb_u8(255, 255, 255)),
        6 => ("Chevalier de la mort", Color::srgb_u8(196, 30, 59)),
        7 => ("Chaman", Color::srgb_u8(0, 112, 222)),
        8 => ("Mage", Color::srgb_u8(105, 204, 240)),
        9 => ("Démoniste", Color::srgb_u8(148, 130, 201)),
        11 => ("Druide", Color::srgb_u8(255, 125, 10)),
        _ => ("Aventurier", Color::WHITE),
    }
}

pub fn race_name(race_id: u8) -> &'static str {
    match race_id {
        1 => "Humain",
        2 => "Orc",
        3 => "Nain",
        4 => "Elfe de la nuit",
        5 => "Mort-vivant",
        6 => "Tauren",
        7 => "Gnome",
        8 => "Troll",
        10 => "Elfe de sang",
        11 => "Draeneï",
        _ => "Inconnu",
    }
}


/// TSK-1202 : le navigateur n'ouvre pas de TCP ; le test de connexion passe par la vraie authentification.
#[cfg(target_arch = "wasm32")]
pub(crate) fn spawn_test(_host: String, _port: u16, tx: Sender<TestResult>) {
    let _ = tx.send(Err("test TCP indisponible dans le navigateur".to_string()));
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn spawn_test(host: String, port: u16, tx: Sender<TestResult>) {
    std::thread::spawn(move || {
        info!(target: "net", "spawn_test: tentative de connexion TCP vers {}:{}...", host, port);
        let result = (|| -> Result<Duration, String> {
            let addr = (host.as_str(), port)
                .to_socket_addrs()
                .map_err(|e: io::Error| e.to_string())?
                .next()
                .ok_or_else(|| "aucune adresse résolue pour cet host".to_string())?;
            let start = Instant::now();
            TcpStream::connect_timeout(&addr, Duration::from_secs(5)).map_err(|e| e.to_string())?;
            Ok(start.elapsed())
        })();
        match &result {
            Ok(elapsed) => info!(target: "net", "spawn_test: succès, latence = {} ms", elapsed.as_millis()),
            Err(e) => warn!(target: "net", "spawn_test: échec : {}", e),
        }
        let _ = tx.send(result);
    });
}

/// TSK-1202 : dans le navigateur, SRP6 sur le WebSocket du relais (`quest3d-relais`), en tache locale.
#[cfg(target_arch = "wasm32")]
pub(crate) fn spawn_connect(host: String, port: u16, username: String, password: String, tx: Sender<ConnectResult>) {
    wasm_bindgen_futures::spawn_local(async move {
        let url = quest3d_net::relais_web::url_du_relais(&host, port);
        info!(target: "net", "spawn_connect: authentification SRP6 vers {}:{} par le relais {}", host, port, url);
        let result = quest3d_net::auth::handler_wasm::authenticate_wasm(&url, &username, &password).await;
        if let Err(e) = &result {
            error!(target: "net", "spawn_connect: échec d'authentification : {}", e);
        }
        let _ = tx.send(result);
    });
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn spawn_connect(
    host: String,
    port: u16,
    username: String,
    password: String,
    tx: Sender<ConnectResult>,
) {
    std::thread::spawn(move || {
        info!(
            target: "net",
            "spawn_connect: démarrage de l'authentification SRP6 vers {}:{} pour '{}'...",
            host, port, username
        );
        let result = authenticate(&host, port, &username, &password);
        match &result {
            Ok(session) => {
                info!(
                    target: "net",
                    "spawn_connect: authentification réussie, session obtenue ({} royaume(s))",
                    session.realms.len()
                );
            }
            Err(e) => {
                error!(target: "net", "spawn_connect: échec d'authentification : {}", e);
            }
        }
        let _ = tx.send(result);
    });
}


#[cfg(test)]
mod tests_serveur_impose {
    use super::serveur_impose;

    /// TSK-1105 : l'ecran de demarrage Android impose le serveur par `QUEST3D_SERVEUR`.
    #[test]
    fn hote_seul_ou_hote_et_port() {
        assert_eq!(serveur_impose(Some("192.168.1.20:3725")), Some(("192.168.1.20".into(), Some("3725".into()))));
        assert_eq!(serveur_impose(Some(" logon.example.org ")), Some(("logon.example.org".into(), None)));
        assert_eq!(serveur_impose(Some("hote:pas-un-port")), Some(("hote:pas-un-port".into(), None)));
        assert_eq!(serveur_impose(Some("")), None);
        assert_eq!(serveur_impose(None), None);
    }
}
