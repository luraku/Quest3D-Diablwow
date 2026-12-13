//! TSK-1202 : adresse du relais WebSocket <-> TCP (`quest3d-relais`) vue du navigateur. Le navigateur
//! n'ouvre pas de TCP : l'authentification et le monde passent par `<base>?host=<h>&port=<p>`.

/// Port d'ecoute par defaut de `quest3d-relais`.
pub const PORT_DU_RELAIS: u16 = 8090;

/// Base du relais : le parametre `relais=` de l'adresse de la page, sinon `/relay` sur l'hote et le port
/// de la page, que `quest3d-relais --page` sert lui-meme (`wss` si la page est en https).
pub fn base_depuis(protocole: &str, hote: &str, recherche: &str) -> String {
    let parametre = recherche
        .trim_start_matches('?')
        .split('&')
        .find_map(|p| p.strip_prefix("relais="))
        .filter(|v| !v.is_empty());
    match parametre {
        Some(v) => v.to_string(),
        None => {
            let schema = if protocole == "https:" { "wss" } else { "ws" };
            if hote.is_empty() {
                return format!("{schema}://127.0.0.1:{PORT_DU_RELAIS}/relay");
            }
            format!("{schema}://{hote}/relay")
        }
    }
}

pub fn url_depuis(base: &str, host: &str, port: u16) -> String {
    format!("{base}?host={host}&port={port}")
}

/// URL du relais vers `host:port`, d'apres l'adresse de la page courante.
#[cfg(target_arch = "wasm32")]
pub fn url_du_relais(host: &str, port: u16) -> String {
    let lieu = web_sys::window().map(|w| w.location());
    let lire = |f: fn(&web_sys::Location) -> Result<String, wasm_bindgen::JsValue>| {
        lieu.as_ref().and_then(|l| f(l).ok()).unwrap_or_default()
    };
    let base = base_depuis(&lire(web_sys::Location::protocol), &lire(web_sys::Location::host), &lire(web_sys::Location::search));
    url_depuis(&base, host, port)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_relais_vient_de_la_page_ou_de_son_hote() {
        assert_eq!(base_depuis("http:", "localhost:8090", ""), "ws://localhost:8090/relay");
        assert_eq!(base_depuis("https:", "jeu.example.org", "?x=1"), "wss://jeu.example.org/relay");
        assert_eq!(base_depuis("http:", "a", "?x=1&relais=wss://r.example.org/relay"), "wss://r.example.org/relay");
        assert_eq!(base_depuis("file:", "", "?relais="), "ws://127.0.0.1:8090/relay");
        assert_eq!(url_depuis("ws://h:8090/relay", "127.0.0.1", 3724), "ws://h:8090/relay?host=127.0.0.1&port=3724");
    }
}
