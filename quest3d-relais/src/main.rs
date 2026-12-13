//! `quest3d-relais [--ecoute 127.0.0.1:8090] [--autoriser 127.0.0.1:3724,127.0.0.1:8085] [--page DOSSIER] [--assets DOSSIER]`
use quest3d_relais::{servir_avec_pages, ListeBlanche, Pages};

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let valeur = |nom: &str| args.iter().position(|a| a == nom).and_then(|i| args.get(i + 1)).cloned();
    if args.iter().any(|a| a == "--aide" || a == "--help") {
        println!("quest3d-relais [--ecoute ADRESSE:PORT] [--autoriser HOTE:PORT,...] [--page DOSSIER] [--assets DOSSIER]");
        println!("Relais WebSocket <-> TCP du client web : ws://ADRESSE:PORT/relay?host=H&port=P");
        println!("--page : sert la page du client (index.html, module wasm) sur http://ADRESSE:PORT/ ; --assets : sur /assets/");
        return;
    }
    let ecoute = valeur("--ecoute").unwrap_or_else(|| "127.0.0.1:8090".into());
    let liste = match ListeBlanche::depuis(&valeur("--autoriser").unwrap_or_else(|| "127.0.0.1:3724,127.0.0.1:8085".into())) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("[relais] {e}");
            std::process::exit(2);
        }
    };
    let ecouteur = match tokio::net::TcpListener::bind(&ecoute).await {
        Ok(e) => e,
        Err(e) => {
            eprintln!("[relais] ecoute {ecoute} impossible : {e}");
            std::process::exit(1);
        }
    };
    let mut pages = Pages::default();
    if let Some(d) = valeur("--page") {
        println!("[relais] page : http://{ecoute}/ ({d})");
        pages = pages.ajouter("/", d);
    }
    if let Some(d) = valeur("--assets") {
        pages = pages.ajouter("/assets/", d);
    }
    println!("[relais] ws://{ecoute}/relay, cibles : {liste:?}");
    servir_avec_pages(ecouteur, liste, pages).await;
}
