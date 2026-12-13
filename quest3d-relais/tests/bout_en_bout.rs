//! TSK-1202 C01 : le relais recopie les octets dans les deux sens, et refuse une cible hors liste.
use futures_util::{SinkExt, StreamExt};
use quest3d_relais::{servir, ListeBlanche, REFUS};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

async fn relais(liste: &str) -> u16 {
    let e = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = e.local_addr().unwrap().port();
    tokio::spawn(servir(e, ListeBlanche::depuis(liste).unwrap()));
    port
}

#[tokio::test]
async fn les_octets_passent_dans_les_deux_sens() {
    // Un « serveur WoW » qui repond par les octets recus, retournes, puis un salut a lui.
    let srv = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port_srv = srv.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut c, _) = srv.accept().await.unwrap();
        c.write_all(&[0xAA, 0x01]).await.unwrap();
        let mut b = [0u8; 4];
        c.read_exact(&mut b).await.unwrap();
        b.reverse();
        c.write_all(&b).await.unwrap();
    });
    let port = relais(&format!("127.0.0.1:{port_srv}")).await;
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/relay?host=127.0.0.1&port={port_srv}")).await.unwrap();
    let premier = ws.next().await.unwrap().unwrap();
    assert_eq!(premier.into_data().to_vec(), vec![0xAA, 0x01], "le serveur parle en premier (comme l'auth)");
    ws.send(Message::Binary(vec![1, 2, 3, 4].into())).await.unwrap();
    let retour = ws.next().await.unwrap().unwrap();
    assert_eq!(retour.into_data().to_vec(), vec![4, 3, 2, 1]);
}

#[tokio::test]
async fn une_cible_hors_liste_est_refusee() {
    let port = relais("127.0.0.1:3724").await;
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/relay?host=127.0.0.1&port=22")).await.unwrap();
    match ws.next().await {
        Some(Ok(Message::Close(Some(f)))) => assert_eq!(u16::from(f.code), REFUS),
        autre => panic!("fermeture 4403 attendue : {autre:?}"),
    }
}

#[test]
fn la_requete_et_la_liste_se_lisent() {
    assert_eq!(quest3d_relais::cible_de("/relay?host=127.0.0.1&port=3724"), Some(("127.0.0.1".into(), 3724)));
    assert_eq!(quest3d_relais::cible_de("/autre?host=a&port=1"), None);
    let l = ListeBlanche::depuis("LocalHost:3724, 127.0.0.1:8085").unwrap();
    assert!(l.autorise("localhost", 3724) && l.autorise("127.0.0.1", 8085) && !l.autorise("127.0.0.1", 3724));
    assert!(ListeBlanche::depuis("sansport").is_err());
}

/// TSK-1202 : avec des pages, le relais sert aussi la page du client (en-tetes COOP/COEP) sur le meme
/// port, et le WebSocket de `/relay` passe toujours.
#[tokio::test]
async fn la_page_et_le_relais_partagent_le_port() {
    let d = std::env::temp_dir().join(format!("quest3d-relais-pages-{}", std::process::id()));
    std::fs::create_dir_all(d.join("assets")).unwrap();
    std::fs::write(d.join("index.html"), "<p>quest3d</p>").unwrap();
    std::fs::write(d.join("assets/a.wgsl"), "fn f() {}").unwrap();
    let srv = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port_srv = srv.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut c, _) = srv.accept().await.unwrap();
        c.write_all(&[7]).await.unwrap();
    });
    let e = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = e.local_addr().unwrap().port();
    let pages = quest3d_relais::Pages::default().ajouter("/", &d).ajouter("/assets/", d.join("assets"));
    tokio::spawn(quest3d_relais::servir_avec_pages(e, ListeBlanche::depuis(&format!("127.0.0.1:{port_srv}")).unwrap(), pages));

    let obtenir = |chemin: &'static str| async move {
        let mut c = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        c.write_all(format!("GET {chemin} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes()).await.unwrap();
        let mut r = String::new();
        c.read_to_string(&mut r).await.unwrap();
        r
    };
    let page = obtenir("/").await;
    assert!(page.starts_with("HTTP/1.1 200") && page.contains("Cross-Origin-Embedder-Policy: require-corp") && page.ends_with("<p>quest3d</p>"), "{page}");
    assert!(obtenir("/assets/a.wgsl").await.ends_with("fn f() {}"));
    assert!(obtenir("/../secret").await.starts_with("HTTP/1.1 404"));
    assert!(obtenir("//etc/hosts").await.starts_with("HTTP/1.1 404"));

    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/relay?host=127.0.0.1&port={port_srv}")).await.unwrap();
    assert_eq!(ws.next().await.unwrap().unwrap().into_data().to_vec(), vec![7]);
    let _ = std::fs::remove_dir_all(d);
}
