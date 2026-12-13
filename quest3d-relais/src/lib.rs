//! TSK-1202 : relais WebSocket <-> TCP. Le navigateur n'ouvre pas de socket TCP : le client Quest3D
//! compile en wasm (`quest3d-net`, `wasm_api.rs`) ouvre `ws://<relais>/relay?host=H&port=P`, et le
//! relais recopie les octets entre ce WebSocket (trames binaires) et `H:P` en TCP. Aucun protocole
//! WoW ici : SRP6, RC4 et les paquets restent dans le client. Meme contrat que le relais Python de
//! quest-manager (TSK-127), qu'il remplace : refus par fermeture 4403.
//!
//! Securite : seules les paires `hote:port` de la liste blanche sont joignables, sinon le relais
//! serait un proxy TCP ouvert. Hors de `localhost`, le mettre derriere TLS (`wss://`).

use futures_util::{SinkExt, StreamExt};
use std::collections::HashSet;
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::Message;

/// Code de fermeture d'une cible refusee (celui du relais Python).
pub const REFUS: u16 = 4403;

/// Les cibles autorisees, `hote:port` exacts.
#[derive(Clone, Debug, Default)]
pub struct ListeBlanche(HashSet<(String, u16)>);

impl ListeBlanche {
    /// `"127.0.0.1:3724,127.0.0.1:8085"`.
    pub fn depuis(texte: &str) -> Result<Self, String> {
        let mut l = HashSet::new();
        for e in texte.split(',').map(str::trim).filter(|e| !e.is_empty()) {
            let (h, p) = e.rsplit_once(':').ok_or_else(|| format!("cible sans port : {e}"))?;
            let p: u16 = p.parse().map_err(|_| format!("port invalide : {e}"))?;
            l.insert((h.to_ascii_lowercase(), p));
        }
        Ok(Self(l))
    }

    pub fn autorise(&self, hote: &str, port: u16) -> bool {
        self.0.contains(&(hote.to_ascii_lowercase(), port))
    }
}

/// `host` et `port` de `/relay?host=H&port=P`.
pub fn cible_de(chemin_et_requete: &str) -> Option<(String, u16)> {
    let (chemin, requete) = chemin_et_requete.split_once('?')?;
    if chemin.trim_end_matches('/') != "/relay" {
        return None;
    }
    let (mut hote, mut port) = (None, None);
    for (k, v) in requete.split('&').filter_map(|kv| kv.split_once('=')) {
        match k {
            "host" => hote = Some(v.to_string()),
            "port" => port = v.parse().ok(),
            _ => {}
        }
    }
    Some((hote?, port?))
}

/// Ecoute sur `ecoute` jusqu'a la fin du processus.
pub async fn servir(ecoute: TcpListener, liste: ListeBlanche) {
    servir_avec_pages(ecoute, liste, Pages::default()).await
}

/// TSK-1202 : dossiers servis en HTTP a cote du relais (page du client, module wasm, `assets/`), par
/// prefixe d'URL, le plus long d'abord. Chaque reponse porte COOP/COEP : la page lit les fichiers du
/// joueur par un worker et une memoire partagee (`SharedArrayBuffer`), qui l'exigent.
#[derive(Clone, Debug, Default)]
pub struct Pages(Vec<(String, std::path::PathBuf)>);

impl Pages {
    /// `prefixe` (`/`, `/assets/`) servi depuis `dossier`.
    pub fn ajouter(mut self, prefixe: &str, dossier: impl Into<std::path::PathBuf>) -> Self {
        self.0.push((prefixe.to_string(), dossier.into()));
        self.0.sort_by_key(|(p, _)| std::cmp::Reverse(p.len()));
        self
    }

    /// Fichier d'un chemin d'URL ; `None` hors des dossiers ou avec `..`.
    pub fn fichier(&self, chemin: &str) -> Option<std::path::PathBuf> {
        let chemin = chemin.split(['?', '#']).next()?.replace("%20", " ");
        let (prefixe, dossier) = self.0.iter().find(|(p, _)| chemin.starts_with(p.as_str()))?;
        let reste = &chemin[prefixe.len()..];
        if reste.starts_with('/') || reste.split('/').any(|c| c == ".." || c.contains('\\') || c.contains(':')) {
            return None;
        }
        Some(dossier.join(if reste.is_empty() || reste.ends_with('/') { format!("{reste}index.html") } else { reste.to_string() }))
    }
}

/// Comme `servir`, et sert aussi `pages` en HTTP (toute requete hors de `/relay`).
pub async fn servir_avec_pages(ecoute: TcpListener, liste: ListeBlanche, pages: Pages) {
    loop {
        let Ok((flux, pair)) = ecoute.accept().await else { continue };
        let liste = liste.clone();
        let pages = pages.clone();
        tokio::spawn(async move {
            let ligne = premiere_ligne(&flux).await.unwrap_or_default();
            let chemin = ligne.split(' ').nth(1).unwrap_or("").to_string();
            let resultat = if pages.0.is_empty() || chemin.starts_with("/relay") {
                relayer(flux, pair, &liste).await
            } else {
                servir_un_fichier(flux, &pages, &chemin).await
            };
            if let Err(e) = resultat {
                eprintln!("[relais] {pair} : {e}");
            }
        });
    }
}

/// Premiere ligne de la requete (`GET /chemin HTTP/1.1`), lue sans la consommer.
async fn premiere_ligne(flux: &TcpStream) -> Option<String> {
    let mut tampon = [0u8; 2048];
    for _ in 0..200 {
        let n = flux.peek(&mut tampon).await.ok()?;
        if let Some(fin) = tampon[..n].windows(2).position(|w| w == b"\r\n") {
            return Some(String::from_utf8_lossy(&tampon[..fin]).into_owned());
        }
        if n == tampon.len() || n == 0 {
            return None;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    None
}

fn type_de(chemin: &std::path::Path) -> &'static str {
    match chemin.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "wasm" => "application/wasm",
        "json" => "application/json",
        "css" => "text/css",
        "png" => "image/png",
        "wgsl" | "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

async fn servir_un_fichier(mut flux: TcpStream, pages: &Pages, chemin: &str) -> Result<(), String> {
    // En-tetes de la requete consommes jusqu'a la ligne vide.
    let mut lu = Vec::new();
    let mut octet = [0u8; 1];
    while !lu.ends_with(b"\r\n\r\n") && lu.len() < 64 * 1024 {
        if flux.read(&mut octet).await.map_err(|e| e.to_string())? == 0 {
            return Ok(());
        }
        lu.push(octet[0]);
    }
    let fichier = pages.fichier(chemin);
    let contenu = match &fichier {
        Some(f) => tokio::fs::read(f).await.ok(),
        None => None,
    };
    let (etat, type_, corps) = match (&fichier, contenu) {
        (Some(f), Some(c)) => ("200 OK", type_de(f), c),
        _ => ("404 Not Found", "text/plain; charset=utf-8", b"absent".to_vec()),
    };
    let entete = format!(
        "HTTP/1.1 {etat}\r\nContent-Type: {type_}\r\nContent-Length: {}\r\nCross-Origin-Opener-Policy: same-origin\r\nCross-Origin-Embedder-Policy: require-corp\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
        corps.len()
    );
    flux.write_all(entete.as_bytes()).await.map_err(|e| e.to_string())?;
    flux.write_all(&corps).await.map_err(|e| e.to_string())?;
    let _ = flux.shutdown().await;
    Ok(())
}

async fn relayer(flux: TcpStream, pair: SocketAddr, liste: &ListeBlanche) -> Result<(), String> {
    let mut cible: Option<(String, u16)> = None;
    #[allow(clippy::result_large_err)] // TSK-1417 : type d'erreur impose par le rappel de tokio_tungstenite
    let rappel = |req: &Request, rep: Response| -> Result<Response, ErrorResponse> {
        cible = req.uri().path_and_query().and_then(|pq| cible_de(pq.as_str()));
        Ok(rep)
    };
    let mut ws = tokio_tungstenite::accept_hdr_async(flux, rappel).await.map_err(|e| format!("poignee de main : {e}"))?;
    let Some((hote, port)) = cible.filter(|(h, p)| liste.autorise(h, *p)) else {
        let _ = ws.close(Some(CloseFrame { code: CloseCode::from(REFUS), reason: "cible refusee".into() })).await;
        return Err("cible absente ou refusee".into());
    };
    let tcp = match TcpStream::connect((hote.as_str(), port)).await {
        Ok(t) => t,
        Err(e) => {
            let _ = ws.close(Some(CloseFrame { code: CloseCode::Error, reason: "cible injoignable".into() })).await;
            return Err(format!("{hote}:{port} injoignable : {e}"));
        }
    };
    eprintln!("[relais] {pair} -> {hote}:{port}");
    let _ = tcp.set_nodelay(true);
    let (mut tcp_lu, mut tcp_ecrit) = tcp.into_split();
    let (mut ws_ecrit, mut ws_lu) = ws.split();
    let vers_tcp = async {
        while let Some(Ok(m)) = ws_lu.next().await {
            match m {
                Message::Binary(b) => {
                    if tcp_ecrit.write_all(&b).await.is_err() {
                        break;
                    }
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
        let _ = tcp_ecrit.shutdown().await;
    };
    let vers_ws = async {
        let mut tampon = vec![0u8; 16 * 1024];
        loop {
            match tcp_lu.read(&mut tampon).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if ws_ecrit.send(Message::Binary(tampon[..n].to_vec().into())).await.is_err() {
                        break;
                    }
                }
            }
        }
        let _ = ws_ecrit.close().await;
    };
    // Le premier sens qui se ferme termine la session (comme le relais Python).
    tokio::select! { _ = vers_tcp => {}, _ = vers_ws => {} }
    Ok(())
}
