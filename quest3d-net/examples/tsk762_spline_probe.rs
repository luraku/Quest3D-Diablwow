// TSK-762 C08 -- sonde sans fenêtre : écoute 25 s les `WorldEvent::UnitMoveState` d'AC
// (`SMSG_SPLINE_MOVE_*`). Ces messages ne concernent que des unités non contrôlées par un
// joueur (PNJ) : la faune qui nage ou change d'allure près du point d'entrée suffit (rien n'est provoqué). Le
// Sans événement reçu, la sonde sort en erreur : aucune preuve.
// Usage : cargo run -p quest3d-net --example tsk762_spline_probe -- \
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
    let (debut, mut vus) = (Instant::now(), 0u32);
    while debut.elapsed() < Duration::from_secs(25) {
        match handle.events_rx.recv_timeout(Duration::from_millis(500)) {
            Ok(WorldEvent::Characters(c)) => {
                if let Some(p) = c.first() {
                    let _ = handle.commands_tx.send(WorldCommand::SelectCharacter(p.guid));
                }
            }
            Ok(WorldEvent::UnitMoveState { guid, etat, actif }) => {
                vus += 1;
                println!("unite 0x{guid:X} : {etat:?} = {actif}");
            }
            Ok(WorldEvent::Disconnected(m)) => {
                println!("DECONNECTE : {m}");
                break;
            }
            _ => {}
        }
    }
    println!("etats de mouvement d'unites vus = {vus}");
    std::process::exit(if vus > 0 { 0 } else { 1 });
}
