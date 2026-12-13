// TSK-762 C01/C02 -- sonde sans fenêtre : AC envoie SMSG_TIME_SYNC_REQ (compteur 0 après
// ~5 s, puis toutes les 10 s). La sonde compte les requêtes reçues en regardant
// `smsg.log`-équivalent via `WorldEvent::Pong` pour le ping, et envoie un `Ping`
// à la demande. Le client répond seul à la requête de temps (thread lecteur).
//
// Elle prouve que le client reçoit le ping et en mesure la latence sur un vrai AC ;
// la réponse de temps n'a pas de témoin côté serveur (AC ne journalise rien en INFO).
// Usage : cargo run -p quest3d-net --example tsk762_session_probe -- \
//   <hote> <port_auth> <port_monde> <compte> <mot_de_passe> [royaume]
use quest3d_net as net;
use net::world::dispatch::{WorldCommand, WorldEvent};
use std::time::{Duration, Instant};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 6 {
        eprintln!("usage: {} <hote> <port_auth> <port_monde> <compte> <mdp> [royaume]", a[0]);
        std::process::exit(2);
    }
    let session = net::auth::handler::authenticate(&a[1], a[2].parse().unwrap(), &a[4], &a[5]).expect("auth");
    let realm = &session.realms[a.get(6).map(|s| s.parse().unwrap()).unwrap_or(0)];
    let handle = net::world::spawn(a[1].clone(), a[3].parse().unwrap(), a[4].clone(), session.session_key.clone(), realm.id as u32);

    let debut = Instant::now();
    let (mut en_jeu, mut pings, mut pongs) = (false, 0u32, 0u32);
    let mut dernier_ping = Instant::now();
    while debut.elapsed() < Duration::from_secs(30) {
        if en_jeu && dernier_ping.elapsed() > Duration::from_secs(5) {
            pings += 1;
            let _ = handle.commands_tx.send(WorldCommand::Ping { counter: 1000 + pings });
            println!("ping #{pings} envoye");
            dernier_ping = Instant::now();
        }
        match handle.events_rx.recv_timeout(Duration::from_millis(500)) {
            Ok(WorldEvent::Characters(c)) => {
                if let Some(p) = c.first() {
                    let _ = handle.commands_tx.send(WorldCommand::SelectCharacter(p.guid));
                }
            }
            Ok(WorldEvent::Connected { .. }) => {
                en_jeu = true;
                println!("en jeu apres {:.1} s", debut.elapsed().as_secs_f32());
            }
            Ok(WorldEvent::Pong { counter, latency_ms }) => {
                pongs += 1;
                println!("PONG #{counter} : latence {latency_ms} ms");
            }
            Ok(WorldEvent::Disconnected(m)) => {
                println!("DECONNECTE : {m}");
                break;
            }
            _ => {}
        }
    }
    println!("pings envoyes = {pings}, pongs recus = {pongs} (le ping periodique du client, compteur 1, peut en ajouter un), duree = {:.1} s", debut.elapsed().as_secs_f32());
    std::process::exit(if pings > 0 && pongs >= pings { 0 } else { 1 });
}
