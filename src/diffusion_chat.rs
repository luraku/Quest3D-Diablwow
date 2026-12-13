//! TSK-987 (suite) -- chat Twitch en jeu : IRC sur TLS (`irc.chat.twitch.tv:6697`, `rustls`),
//! jeton OAuth de `WTF/stream.json`, messages du salon relayes dans le chat du jeu (canal
//! « Twitch », violet) et evenement Lua `QUEST3D_TWITCH_CHAT(pseudo, texte)` ; `/twitch <texte>`
//! repond dans le salon. Le jeton n'est jamais ecrit dans un journal.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use quest3d_plateforme::time::{Duration, Instant};

use bevy::prelude::*;

pub const HOTE: &str = "irc.chat.twitch.tv";
pub const PORT: u16 = 6697;

/// Un message recu du salon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Evenement {
    Connecte(String),
    Message { pseudo: String, texte: String },
    Erreur(String),
    Termine,
}

/// Decoupe une ligne IRC : (tags, prefixe, commande, parametres, texte final).
pub fn decouper(ligne: &str) -> (Option<&str>, Option<&str>, &str, Vec<&str>, Option<&str>) {
    let mut reste = ligne.trim_end_matches(['\r', '\n']);
    let mut tags = None;
    if let Some(r) = reste.strip_prefix('@') {
        let (t, suite) = r.split_once(' ').unwrap_or((r, ""));
        tags = Some(t);
        reste = suite;
    }
    let mut prefixe = None;
    if let Some(r) = reste.strip_prefix(':') {
        let (p, suite) = r.split_once(' ').unwrap_or((r, ""));
        prefixe = Some(p);
        reste = suite;
    }
    let (avant, texte) = match reste.split_once(" :") {
        Some((a, t)) => (a, Some(t)),
        None => (reste, None),
    };
    let mut mots = avant.split(' ').filter(|m| !m.is_empty());
    let commande = mots.next().unwrap_or("");
    (tags, prefixe, commande, mots.collect(), texte)
}

/// Le pseudo affiche : tag `display-name`, sinon la partie avant `!` du prefixe.
pub fn pseudo_de(tags: Option<&str>, prefixe: Option<&str>) -> String {
    if let Some(t) = tags {
        for kv in t.split(';') {
            if let Some(v) = kv.strip_prefix("display-name=") {
                if !v.is_empty() {
                    return v.to_string();
                }
            }
        }
    }
    prefixe.unwrap_or("?").split('!').next().unwrap_or("?").to_string()
}

/// Interprete une ligne du serveur : ce qu'il faut renvoyer et ce qu'il faut rapporter.
pub fn interpreter(ligne: &str, chaine: &str) -> (Option<String>, Option<Evenement>) {
    let (tags, prefixe, commande, params, texte) = decouper(ligne);
    match commande {
        "PING" => (Some(format!("PONG :{}\r\n", texte.unwrap_or("tmi.twitch.tv"))), None),
        "PRIVMSG" if params.first().map(|c| c.trim_start_matches('#')) == Some(chaine) => (None, texte.map(|t| Evenement::Message { pseudo: pseudo_de(tags, prefixe), texte: t.to_string() })),
        "NOTICE" if texte.is_some_and(|t| t.contains("authentication failed") || t.contains("Improperly formatted auth")) => (None, Some(Evenement::Erreur(format!("Twitch : {}", texte.unwrap_or(""))))),
        "001" => (None, Some(Evenement::Connecte(params.first().copied().unwrap_or("").to_string()))),
        _ => (None, None),
    }
}

/// Identifiants du chat.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Identite {
    pub pseudo: String,
    pub jeton: String,
    pub chaine: String,
}

fn flux_tls(identite: &Identite) -> Result<rustls::StreamOwned<rustls::ClientConnection, TcpStream>, String> {
    let _ = identite;
    let racines = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = rustls::ClientConfig::builder().with_root_certificates(racines).with_no_client_auth();
    let nom = rustls::pki_types::ServerName::try_from(HOTE).map_err(|e| e.to_string())?;
    let conn = rustls::ClientConnection::new(Arc::new(config), nom).map_err(|e| e.to_string())?;
    let tcp = TcpStream::connect((HOTE, PORT)).map_err(|e| e.to_string())?;
    tcp.set_read_timeout(Some(Duration::from_millis(100))).map_err(|e| e.to_string())?;
    tcp.set_write_timeout(Some(Duration::from_secs(10))).map_err(|e| e.to_string())?;
    Ok(rustls::StreamOwned::new(conn, tcp))
}

/// Le fil du chat : connexion, authentification, boucle de lecture et d'envoi.
fn fil_du_chat(identite: Identite, a_envoyer: Receiver<String>, rapport: Sender<Evenement>) {
    let mut flux = match flux_tls(&identite) {
        Ok(f) => f,
        Err(e) => {
            let _ = rapport.send(Evenement::Erreur(format!("connexion au chat : {e}")));
            let _ = rapport.send(Evenement::Termine);
            return;
        }
    };
    let jeton = if identite.jeton.starts_with("oauth:") { identite.jeton.clone() } else { format!("oauth:{}", identite.jeton) };
    let chaine = identite.chaine.trim_start_matches('#').to_lowercase();
    let entree = format!("PASS {jeton}\r\nNICK {}\r\nCAP REQ :twitch.tv/tags twitch.tv/commands\r\nJOIN #{chaine}\r\n", identite.pseudo.to_lowercase());
    if let Err(e) = flux.write_all(entree.as_bytes()) {
        let _ = rapport.send(Evenement::Erreur(format!("chat : {e}")));
        let _ = rapport.send(Evenement::Termine);
        return;
    }
    let mut tampon = [0u8; 4096];
    let mut reste = String::new();
    let mut dernier_envoi = Instant::now() - Duration::from_secs(2);
    loop {
        match a_envoyer.try_recv() {
            Ok(texte) => {
                // Twitch limite a 20 messages par 30 s : au plus un par 1,5 s ici.
                if dernier_envoi.elapsed() < Duration::from_millis(1500) {
                    std::thread::sleep(Duration::from_millis(1500) - dernier_envoi.elapsed());
                }
                let ligne = format!("PRIVMSG #{chaine} :{}\r\n", texte.replace(['\r', '\n'], " "));
                if let Err(e) = flux.write_all(ligne.as_bytes()) {
                    let _ = rapport.send(Evenement::Erreur(format!("chat : {e}")));
                    break;
                }
                dernier_envoi = Instant::now();
            }
            Err(TryRecvError::Disconnected) => break,
            Err(TryRecvError::Empty) => {}
        }
        match flux.read(&mut tampon) {
            Ok(0) => {
                let _ = rapport.send(Evenement::Erreur("chat : connexion fermee".to_string()));
                break;
            }
            Ok(n) => {
                reste.push_str(&String::from_utf8_lossy(&tampon[..n]));
                while let Some(i) = reste.find('\n') {
                    let ligne = reste[..=i].to_string();
                    reste.drain(..=i);
                    let (reponse, evenement) = interpreter(&ligne, &chaine);
                    if let Some(r) = reponse {
                        if flux.write_all(r.as_bytes()).is_err() {
                            break;
                        }
                    }
                    if let Some(e) = evenement {
                        let fatal = matches!(e, Evenement::Erreur(_));
                        let _ = rapport.send(e);
                        if fatal {
                            let _ = flux.write_all(b"QUIT\r\n");
                            let _ = rapport.send(Evenement::Termine);
                            return;
                        }
                    }
                }
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(e) => {
                let _ = rapport.send(Evenement::Erreur(format!("chat : {e}")));
                break;
            }
        }
    }
    let _ = flux.write_all(b"QUIT\r\n");
    let _ = rapport.send(Evenement::Termine);
}

pub struct SessionChat {
    pub envoi: Sender<String>,
    /// Sous verrou : `Receiver` n'est pas `Sync`, la ressource doit l'etre.
    pub reception: std::sync::Mutex<Receiver<Evenement>>,
    pub fil: Option<std::thread::JoinHandle<()>>,
    pub connecte: bool,
}

#[derive(Resource, Default)]
pub struct ChatTwitch {
    pub en_cours: Option<SessionChat>,
}

impl ChatTwitch {
    pub fn demarrer(&mut self, identite: Identite) -> Result<(), String> {
        if identite.jeton.trim().is_empty() || identite.pseudo.trim().is_empty() {
            return Err("pseudo et jeton requis : /stream nick <pseudo>, /stream token <oauth:...>".to_string());
        }
        let chaine = if identite.chaine.trim().is_empty() { identite.pseudo.clone() } else { identite.chaine.clone() };
        let identite = Identite { chaine, ..identite };
        let (envoi, a_envoyer) = channel::<String>();
        let (rapport, reception) = channel::<Evenement>();
        let fil = std::thread::Builder::new().name("quest3d-twitch".into()).spawn(move || fil_du_chat(identite, a_envoyer, rapport)).map_err(|e| e.to_string())?;
        self.en_cours = Some(SessionChat { envoi, reception: std::sync::Mutex::new(reception), fil: Some(fil), connecte: false });
        Ok(())
    }

    pub fn arreter(&mut self) -> bool {
        let Some(mut s) = self.en_cours.take() else { return false };
        drop(s.envoi);
        if let Some(f) = s.fil.take() {
            let _ = f.join();
        }
        true
    }

    pub fn envoyer(&self, texte: &str) -> Result<(), String> {
        let s = self.en_cours.as_ref().ok_or("chat Twitch non connecte : /stream chat on")?;
        s.envoi.send(texte.to_string()).map_err(|_| "chat Twitch ferme".to_string())
    }
}

/// Relaie les messages du salon dans le chat du jeu et a Lua ; signale les erreurs.
pub fn relais_system(mut chat_twitch: ResMut<ChatTwitch>, mut chat: Option<ResMut<crate::chat_ui::ChatLog>>, lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>) {
    let mut evenements = Vec::new();
    let mut termine = false;
    if let Some(s) = chat_twitch.en_cours.as_mut() {
        let Ok(reception) = s.reception.lock() else { return };
        while let Ok(e) = reception.try_recv() {
            if matches!(e, Evenement::Termine) {
                termine = true;
            }
            if let Evenement::Connecte(_) = e {
                s.connecte = true;
            }
            evenements.push(e);
        }
    }
    for e in evenements {
        let (texte, lua): (String, Option<(String, String)>) = match e {
            Evenement::Connecte(p) => (format!("chat Twitch connecte ({p})"), None),
            Evenement::Message { pseudo, texte } => {
                if let Some(c) = chat.as_deref_mut() {
                    c.push(crate::chat_ui::ChatMessageEntry {
                        sender_name: pseudo.clone(),
                        sender_guid: 0,
                        channel_name: Some("Twitch".to_string()),
                        text: texte.clone(),
                        chat_type: quest3d_net::world::chat::CHAT_MSG_CHANNEL,
                        color: Color::srgb(0.6, 0.4, 1.0),
                        timestamp: crate::chat_ui::chrono_lite_timestamp(),
                    });
                }
                (String::new(), Some((pseudo, texte)))
            }
            Evenement::Erreur(e) => (format!("chat Twitch : {e}"), None),
            Evenement::Termine => ("chat Twitch deconnecte".to_string(), None),
        };
        if let Some((pseudo, message)) = lua {
            if let Some(rt) = lua_runtime.as_ref() {
                if let Ok(engine) = rt.0.read() {
                    let _ = engine.fire_event("QUEST3D_TWITCH_CHAT", &[pseudo.as_str(), message.as_str()]);
                }
            }
        } else if !texte.is_empty() {
            info!("[stream] {texte}");
            if let Some(c) = chat.as_deref_mut() {
                c.push_system(&format!("Direct : {texte}"));
            }
        }
    }
    if termine {
        chat_twitch.arreter();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lignes_irc() {
        let (r, e) = interpreter("PING :tmi.twitch.tv\r\n", "luraku");
        assert_eq!(r.as_deref(), Some("PONG :tmi.twitch.tv\r\n"));
        assert!(e.is_none());
        let (r, e) = interpreter("@badge-info=;display-name=Ronnie;color=#FF0000 :ronnie!ronnie@ronnie.tmi.twitch.tv PRIVMSG #luraku :Salut tout le monde :)\r\n", "luraku");
        assert!(r.is_none());
        assert_eq!(e, Some(Evenement::Message { pseudo: "Ronnie".into(), texte: "Salut tout le monde :)".into() }));
        let (_, e) = interpreter(":ronnie!ronnie@ronnie.tmi.twitch.tv PRIVMSG #autre :x", "luraku");
        assert!(e.is_none(), "autre salon ignore");
        let (_, e) = interpreter(":tmi.twitch.tv NOTICE * :Login authentication failed", "luraku");
        assert!(matches!(e, Some(Evenement::Erreur(_))));
        let (_, e) = interpreter(":tmi.twitch.tv 001 luraku :Welcome, GLHF!", "luraku");
        assert_eq!(e, Some(Evenement::Connecte("luraku".into())));
        assert_eq!(pseudo_de(None, Some("bob!bob@x")), "bob");
    }
}
