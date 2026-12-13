//! TSK-987 (fin) -- evenements de la chaine Twitch par EventSub sur WebSocket
//! (`wss://eventsub.wss.twitch.tv/ws`) : nouveaux suiveurs, abonnements, raids, bits, annonces dans
//! le chat du jeu et evenement Lua `QUEST3D_TWITCH_EVENT(genre, pseudo, detail)`. Les abonnements
//! se declarent par l'API Helix avec le jeton utilisateur du chat et l'identifiant d'application
//! (`/stream clientid <id>`) ; les portees manquantes sont rapportees sans faire tomber le reste.
//! Client WebSocket minimal (poignee de main HTTP, trames masquees, ping/pong, texte) sur `rustls`.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use quest3d_plateforme::time::{Duration, Instant};

use bevy::prelude::*;

pub const HOTE: &str = "eventsub.wss.twitch.tv";
pub const CHEMIN: &str = "/ws";
const HELIX: &str = "https://api.twitch.tv/helix";

/// Un evenement de la chaine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Evenement {
    Connecte,
    Abonne { genre: String },
    Refuse { genre: String, raison: String },
    Suiveur { pseudo: String },
    Abonnement { pseudo: String, palier: String, cadeau: bool },
    Raid { pseudo: String, spectateurs: u64 },
    Bits { pseudo: String, nombre: u64, message: String },
    Erreur(String),
    Termine,
}

impl Evenement {
    /// (genre, pseudo, detail) pour Lua et le chat.
    pub fn resume(&self) -> Option<(String, String, String)> {
        match self {
            Evenement::Suiveur { pseudo } => Some(("follow".into(), pseudo.clone(), String::new())),
            Evenement::Abonnement { pseudo, palier, cadeau } => Some(("subscribe".into(), pseudo.clone(), format!("{palier}{}", if *cadeau { " (cadeau)" } else { "" }))),
            Evenement::Raid { pseudo, spectateurs } => Some(("raid".into(), pseudo.clone(), spectateurs.to_string())),
            Evenement::Bits { pseudo, nombre, message } => Some(("cheer".into(), pseudo.clone(), format!("{nombre} bits {message}").trim().to_string())),
            _ => None,
        }
    }
}

/// Identifiants : jeton utilisateur (sans `oauth:`), identifiant d'application, nom de la chaine.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Identite {
    pub jeton: String,
    pub client_id: String,
    pub chaine: String,
}

// ---------------------------------------------------------------------------------------------
// Messages EventSub (JSON).

/// Interprete un message texte du WebSocket : identifiant de session a declarer, URL de
/// reconnexion, ou evenement.
#[derive(Debug, PartialEq, Eq)]
pub enum Message {
    Bienvenue { session: String },
    Reconnexion { url: String },
    Vivant,
    Notification(Evenement),
    Revoque(String),
    Inconnu,
}

pub fn interpreter(texte: &str) -> Message {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(texte) else { return Message::Inconnu };
    let genre = v["metadata"]["message_type"].as_str().unwrap_or("");
    match genre {
        "session_welcome" => Message::Bienvenue { session: v["payload"]["session"]["id"].as_str().unwrap_or("").to_string() },
        "session_reconnect" => Message::Reconnexion { url: v["payload"]["session"]["reconnect_url"].as_str().unwrap_or("").to_string() },
        "session_keepalive" => Message::Vivant,
        "revocation" => Message::Revoque(v["payload"]["subscription"]["type"].as_str().unwrap_or("").to_string()),
        "notification" => {
            let e = &v["payload"]["event"];
            let pseudo = |cle: &str| e[cle].as_str().unwrap_or("?").to_string();
            match v["payload"]["subscription"]["type"].as_str().unwrap_or("") {
                "channel.follow" => Message::Notification(Evenement::Suiveur { pseudo: pseudo("user_name") }),
                "channel.subscribe" => Message::Notification(Evenement::Abonnement { pseudo: pseudo("user_name"), palier: palier(e["tier"].as_str().unwrap_or("")), cadeau: e["is_gift"].as_bool().unwrap_or(false) }),
                "channel.raid" => Message::Notification(Evenement::Raid { pseudo: pseudo("from_broadcaster_user_name"), spectateurs: e["viewers"].as_u64().unwrap_or(0) }),
                "channel.cheer" => Message::Notification(Evenement::Bits { pseudo: if e["is_anonymous"].as_bool().unwrap_or(false) { "anonyme".into() } else { pseudo("user_name") }, nombre: e["bits"].as_u64().unwrap_or(0), message: e["message"].as_str().unwrap_or("").to_string() }),
                _ => Message::Inconnu,
            }
        }
        _ => Message::Inconnu,
    }
}

fn palier(tier: &str) -> String {
    match tier {
        "1000" => "palier 1".into(),
        "2000" => "palier 2".into(),
        "3000" => "palier 3".into(),
        autre => autre.to_string(),
    }
}

/// Les abonnements demandes : (type, version, condition JSON pour `broadcaster` et `moderateur`).
pub fn abonnements(broadcaster: &str) -> Vec<(&'static str, &'static str, serde_json::Value)> {
    vec![
        ("channel.follow", "2", serde_json::json!({ "broadcaster_user_id": broadcaster, "moderator_user_id": broadcaster })),
        ("channel.subscribe", "1", serde_json::json!({ "broadcaster_user_id": broadcaster })),
        ("channel.raid", "1", serde_json::json!({ "to_broadcaster_user_id": broadcaster })),
        ("channel.cheer", "1", serde_json::json!({ "broadcaster_user_id": broadcaster })),
    ]
}

/// Corps de la requete Helix `POST /eventsub/subscriptions` pour une session WebSocket.
pub fn corps_d_abonnement(genre: &str, version: &str, condition: &serde_json::Value, session: &str) -> serde_json::Value {
    serde_json::json!({ "type": genre, "version": version, "condition": condition, "transport": { "method": "websocket", "session_id": session } })
}

// ---------------------------------------------------------------------------------------------
// WebSocket minimal.

/// Une trame WebSocket client (masquee), `opcode` 1 texte, 8 fermeture, 9 ping, 10 pong.
pub fn trame(opcode: u8, charge: &[u8]) -> Vec<u8> {
    use rand::Rng;
    let mut t = vec![0x80 | (opcode & 0x0F)];
    let n = charge.len();
    if n < 126 {
        t.push(0x80 | n as u8);
    } else if n < 65_536 {
        t.push(0x80 | 126);
        t.extend_from_slice(&(n as u16).to_be_bytes());
    } else {
        t.push(0x80 | 127);
        t.extend_from_slice(&(n as u64).to_be_bytes());
    }
    let mut masque = [0u8; 4];
    rand::rng().fill_bytes(&mut masque);
    t.extend_from_slice(&masque);
    t.extend(charge.iter().enumerate().map(|(i, o)| o ^ masque[i % 4]));
    t
}

/// Decoupe une trame serveur (non masquee) en tete d'un tampon : (opcode, charge, octets consommes).
pub fn decouper(tampon: &[u8]) -> Option<(u8, Vec<u8>, usize)> {
    if tampon.len() < 2 {
        return None;
    }
    let opcode = tampon[0] & 0x0F;
    let masque = tampon[1] & 0x80 != 0;
    let mut n = (tampon[1] & 0x7F) as usize;
    let mut i = 2;
    if n == 126 {
        if tampon.len() < 4 {
            return None;
        }
        n = u16::from_be_bytes([tampon[2], tampon[3]]) as usize;
        i = 4;
    } else if n == 127 {
        if tampon.len() < 10 {
            return None;
        }
        n = u64::from_be_bytes(tampon[2..10].try_into().ok()?) as usize;
        i = 10;
    }
    let mut cle = [0u8; 4];
    if masque {
        if tampon.len() < i + 4 {
            return None;
        }
        cle.copy_from_slice(&tampon[i..i + 4]);
        i += 4;
    }
    if tampon.len() < i + n {
        return None;
    }
    let charge: Vec<u8> = tampon[i..i + n].iter().enumerate().map(|(k, o)| if masque { o ^ cle[k % 4] } else { *o }).collect();
    Some((opcode, charge, i + n))
}

fn cle_de_poignee() -> String {
    use rand::Rng;
    let mut octets = [0u8; 16];
    rand::rng().fill_bytes(&mut octets);
    base64(&octets)
}

/// Base64 standard, pour la cle de poignee de main (pas de dependance).
pub fn base64(octets: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for bloc in octets.chunks(3) {
        let b = [bloc[0], *bloc.get(1).unwrap_or(&0), *bloc.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        s.push(T[(n >> 18) as usize & 63] as char);
        s.push(T[(n >> 12) as usize & 63] as char);
        s.push(if bloc.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if bloc.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    s
}

type FluxTls = rustls::StreamOwned<rustls::ClientConnection, TcpStream>;

fn ouvrir_le_websocket(hote: &str, chemin: &str) -> Result<FluxTls, String> {
    let racines = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = rustls::ClientConfig::builder().with_root_certificates(racines).with_no_client_auth();
    let nom = rustls::pki_types::ServerName::try_from(hote.to_string()).map_err(|e| e.to_string())?;
    let conn = rustls::ClientConnection::new(Arc::new(config), nom).map_err(|e| e.to_string())?;
    let tcp = TcpStream::connect((hote, 443)).map_err(|e| e.to_string())?;
    tcp.set_read_timeout(Some(Duration::from_millis(200))).map_err(|e| e.to_string())?;
    tcp.set_write_timeout(Some(Duration::from_secs(10))).map_err(|e| e.to_string())?;
    let mut flux = rustls::StreamOwned::new(conn, tcp);
    let requete = format!("GET {chemin} HTTP/1.1\r\nHost: {hote}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {}\r\nSec-WebSocket-Version: 13\r\n\r\n", cle_de_poignee());
    flux.write_all(requete.as_bytes()).map_err(|e| e.to_string())?;
    // Reponse HTTP : jusqu'a la ligne vide.
    let debut = Instant::now();
    let mut reponse = Vec::new();
    let mut tampon = [0u8; 1024];
    while debut.elapsed() < Duration::from_secs(10) {
        match flux.read(&mut tampon) {
            Ok(0) => return Err("connexion fermee pendant la poignee de main".into()),
            Ok(n) => {
                reponse.extend_from_slice(&tampon[..n]);
                if let Some(fin) = reponse.windows(4).position(|w| w == b"\r\n\r\n") {
                    let en_tete = String::from_utf8_lossy(&reponse[..fin]).to_string();
                    if !en_tete.starts_with("HTTP/1.1 101") {
                        return Err(format!("poignee de main refusee : {}", en_tete.lines().next().unwrap_or("")));
                    }
                    return Ok(flux);
                }
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("poignee de main sans reponse".into())
}

/// Identifiant Twitch d'une chaine (Helix `GET /users?login=`).
fn identifiant_de_la_chaine(identite: &Identite) -> Result<String, String> {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(15)).build();
    let reponse = agent
        .get(&format!("{HELIX}/users?login={}", identite.chaine.to_lowercase()))
        .set("Authorization", &format!("Bearer {}", identite.jeton))
        .set("Client-Id", &identite.client_id)
        .call()
        .map_err(|e| e.to_string())?;
    let v: serde_json::Value = reponse.into_json().map_err(|e| e.to_string())?;
    v["data"][0]["id"].as_str().map(|s| s.to_string()).ok_or_else(|| format!("chaine inconnue : {}", identite.chaine))
}

fn declarer_les_abonnements(identite: &Identite, broadcaster: &str, session: &str, rapport: &Sender<Evenement>) {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(15)).build();
    for (genre, version, condition) in abonnements(broadcaster) {
        let corps = corps_d_abonnement(genre, version, &condition, session);
        let resultat = agent
            .post(&format!("{HELIX}/eventsub/subscriptions"))
            .set("Authorization", &format!("Bearer {}", identite.jeton))
            .set("Client-Id", &identite.client_id)
            .set("Content-Type", "application/json")
            .send_string(&corps.to_string());
        let e = match resultat {
            Ok(_) => Evenement::Abonne { genre: genre.to_string() },
            Err(ureq::Error::Status(code, r)) => {
                let detail = r.into_string().unwrap_or_default();
                let raison = serde_json::from_str::<serde_json::Value>(&detail).ok().and_then(|v| v["message"].as_str().map(|s| s.to_string())).unwrap_or(detail);
                Evenement::Refuse { genre: genre.to_string(), raison: format!("{code} {raison}") }
            }
            Err(e) => Evenement::Refuse { genre: genre.to_string(), raison: e.to_string() },
        };
        let _ = rapport.send(e);
    }
}

fn fil_des_evenements(identite: Identite, arret: Receiver<()>, rapport: Sender<Evenement>) {
    let broadcaster = match identifiant_de_la_chaine(&identite) {
        Ok(id) => id,
        Err(e) => {
            let _ = rapport.send(Evenement::Erreur(format!("Helix : {e}")));
            let _ = rapport.send(Evenement::Termine);
            return;
        }
    };
    let (mut hote, mut chemin) = (HOTE.to_string(), CHEMIN.to_string());
    'connexion: loop {
        let mut flux = match ouvrir_le_websocket(&hote, &chemin) {
            Ok(f) => f,
            Err(e) => {
                let _ = rapport.send(Evenement::Erreur(format!("EventSub : {e}")));
                break;
            }
        };
        let mut tampon = Vec::new();
        let mut morceau = [0u8; 4096];
        let mut dernier_signe = Instant::now();
        loop {
            if arret.try_recv().is_ok() {
                let _ = flux.write_all(&trame(8, &[]));
                break 'connexion;
            }
            if dernier_signe.elapsed() > Duration::from_secs(60) {
                let _ = rapport.send(Evenement::Erreur("EventSub : plus de signe de vie, reconnexion".into()));
                continue 'connexion;
            }
            match flux.read(&mut morceau) {
                Ok(0) => {
                    let _ = rapport.send(Evenement::Erreur("EventSub : connexion fermee".into()));
                    break 'connexion;
                }
                Ok(n) => tampon.extend_from_slice(&morceau[..n]),
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue,
                Err(e) => {
                    let _ = rapport.send(Evenement::Erreur(format!("EventSub : {e}")));
                    break 'connexion;
                }
            }
            while let Some((opcode, charge, consommes)) = decouper(&tampon) {
                tampon.drain(..consommes);
                dernier_signe = Instant::now();
                match opcode {
                    9 => {
                        let _ = flux.write_all(&trame(10, &charge));
                    }
                    8 => break 'connexion,
                    1 => match interpreter(&String::from_utf8_lossy(&charge)) {
                        Message::Bienvenue { session } => {
                            let _ = rapport.send(Evenement::Connecte);
                            declarer_les_abonnements(&identite, &broadcaster, &session, &rapport);
                        }
                        Message::Reconnexion { url } => {
                            if let Some(r) = url.strip_prefix("wss://") {
                                let (h, c) = r.split_once('/').unwrap_or((r, "ws"));
                                hote = h.to_string();
                                chemin = format!("/{c}");
                                continue 'connexion;
                            }
                        }
                        Message::Notification(e) => {
                            let _ = rapport.send(e);
                        }
                        Message::Revoque(genre) => {
                            let _ = rapport.send(Evenement::Refuse { genre, raison: "revoque par Twitch".into() });
                        }
                        Message::Vivant | Message::Inconnu => {}
                    },
                    _ => {}
                }
            }
        }
    }
    let _ = rapport.send(Evenement::Termine);
}

pub struct SessionEvenements {
    pub arret: Sender<()>,
    pub reception: std::sync::Mutex<Receiver<Evenement>>,
    pub fil: Option<std::thread::JoinHandle<()>>,
}

#[derive(Resource, Default)]
pub struct EvenementsTwitch {
    pub en_cours: Option<SessionEvenements>,
}

impl EvenementsTwitch {
    pub fn demarrer(&mut self, identite: Identite) -> Result<(), String> {
        if identite.jeton.trim().is_empty() || identite.client_id.trim().is_empty() || identite.chaine.trim().is_empty() {
            return Err("jeton, identifiant d'application et salon requis : /stream token, /stream clientid, /stream channel".to_string());
        }
        let jeton = identite.jeton.trim_start_matches("oauth:").to_string();
        let identite = Identite { jeton, ..identite };
        let (arret, recevoir_l_arret) = channel::<()>();
        let (rapport, reception) = channel::<Evenement>();
        let fil = std::thread::Builder::new().name("quest3d-eventsub".into()).spawn(move || fil_des_evenements(identite, recevoir_l_arret, rapport)).map_err(|e| e.to_string())?;
        self.en_cours = Some(SessionEvenements { arret, reception: std::sync::Mutex::new(reception), fil: Some(fil) });
        Ok(())
    }

    pub fn arreter(&mut self) -> bool {
        let Some(mut s) = self.en_cours.take() else { return false };
        let _ = s.arret.send(());
        if let Some(f) = s.fil.take() {
            let _ = f.join();
        }
        true
    }
}

/// Texte d'annonce d'un evenement dans le chat du jeu.
pub fn annonce(e: &Evenement) -> Option<String> {
    Some(match e {
        Evenement::Connecte => "evenements Twitch connectes".into(),
        Evenement::Abonne { genre } => format!("evenements Twitch : {genre} suivi"),
        Evenement::Refuse { genre, raison } => format!("evenements Twitch : {genre} refuse ({raison})"),
        Evenement::Suiveur { pseudo } => format!("{pseudo} suit la chaine !"),
        Evenement::Abonnement { pseudo, palier, cadeau } => format!("{pseudo} s'abonne ({palier}{}) !", if *cadeau { ", cadeau" } else { "" }),
        Evenement::Raid { pseudo, spectateurs } => format!("raid de {pseudo} avec {spectateurs} spectateurs !"),
        Evenement::Bits { pseudo, nombre, message } => format!("{pseudo} envoie {nombre} bits {message}").trim_end().to_string(),
        Evenement::Erreur(e) => e.clone(),
        Evenement::Termine => "evenements Twitch deconnectes".into(),
    })
}

pub fn relais_system(mut evenements: ResMut<EvenementsTwitch>, mut chat: Option<ResMut<crate::chat_ui::ChatLog>>, lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>) {
    let mut recus = Vec::new();
    let mut termine = false;
    if let Some(s) = evenements.en_cours.as_mut() {
        let Ok(reception) = s.reception.lock() else { return };
        while let Ok(e) = reception.try_recv() {
            if matches!(e, Evenement::Termine) {
                termine = true;
            }
            recus.push(e);
        }
    }
    for e in recus {
        if let Some(texte) = annonce(&e) {
            info!("[stream] {texte}");
            if let Some(c) = chat.as_deref_mut() {
                c.push_system(&format!("Direct : {texte}"));
            }
        }
        if let (Some((genre, pseudo, detail)), Some(rt)) = (e.resume(), lua_runtime.as_ref()) {
            if let Ok(engine) = rt.0.read() {
                let _ = engine.fire_event("QUEST3D_TWITCH_EVENT", &[genre.as_str(), pseudo.as_str(), detail.as_str()]);
            }
        }
    }
    if termine {
        evenements.arreter();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_messages_eventsub_sont_interpretes() {
        let bienvenue = r#"{"metadata":{"message_type":"session_welcome"},"payload":{"session":{"id":"AQoQ","status":"connected"}}}"#;
        assert_eq!(interpreter(bienvenue), Message::Bienvenue { session: "AQoQ".into() });
        let suivi = r#"{"metadata":{"message_type":"notification"},"payload":{"subscription":{"type":"channel.follow"},"event":{"user_name":"Ronnie"}}}"#;
        assert_eq!(interpreter(suivi), Message::Notification(Evenement::Suiveur { pseudo: "Ronnie".into() }));
        let raid = r#"{"metadata":{"message_type":"notification"},"payload":{"subscription":{"type":"channel.raid"},"event":{"from_broadcaster_user_name":"Bob","viewers":42}}}"#;
        assert_eq!(interpreter(raid), Message::Notification(Evenement::Raid { pseudo: "Bob".into(), spectateurs: 42 }));
        let abo = r#"{"metadata":{"message_type":"notification"},"payload":{"subscription":{"type":"channel.subscribe"},"event":{"user_name":"Al","tier":"2000","is_gift":true}}}"#;
        assert_eq!(annonce(&match interpreter(abo) { Message::Notification(e) => e, _ => panic!() }).unwrap(), "Al s'abonne (palier 2, cadeau) !");
        assert_eq!(interpreter(r#"{"metadata":{"message_type":"session_keepalive"}}"#), Message::Vivant);
        assert_eq!(interpreter("pas du json"), Message::Inconnu);
        let corps = corps_d_abonnement("channel.raid", "1", &serde_json::json!({"to_broadcaster_user_id": "1"}), "S");
        assert_eq!(corps["transport"]["session_id"], "S");
        assert_eq!(abonnements("12").len(), 4);
    }

    #[test]
    fn trames_websocket() {
        let t = trame(1, b"salut");
        assert_eq!(t[0], 0x81);
        assert_eq!(t[1], 0x80 | 5);
        assert_eq!(t.len(), 2 + 4 + 5);
        // Une trame serveur non masquee, puis une masquee (la notre), lues en tete du tampon.
        let mut serveur = vec![0x81, 3];
        serveur.extend_from_slice(b"abc");
        serveur.extend_from_slice(&t);
        let (op, charge, n) = decouper(&serveur).unwrap();
        assert_eq!((op, charge.as_slice(), n), (1, &b"abc"[..], 5));
        let (op, charge, _) = decouper(&serveur[n..]).unwrap();
        assert_eq!((op, charge.as_slice()), (1, &b"salut"[..]));
        assert!(decouper(&serveur[..3]).is_none());
        let longue = vec![0u8; 300];
        let (_, charge, _) = decouper(&trame(2, &longue)).unwrap();
        assert_eq!(charge.len(), 300);
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(cle_de_poignee().len(), 24);
    }
}
