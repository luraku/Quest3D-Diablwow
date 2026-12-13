// TSK-762 C05 -- sonde sans fenêtre : un compte GM s'effraie (`.aura 5782`, Peur). AC retire
// alors le contrôle (`SMSG_CLIENT_CONTROL_UPDATE`, allow_move = 0, `Unit::SetFeared`) puis le
// rend à la fin de l'aura (`.unaura 5782`, allow_move = 1). L'étourdissement, lui, n'envoie
// pas ce message. La sonde attend les deux événements.
//
// Elle prouve le format reçu d'un vrai AC ; pas le câblage Bevy (`net_movement.rs`).
// Usage : cargo run -p quest3d-net --example tsk762_control_probe -- \
//   <hote> <port_auth> <port_monde> <compte> <mot_de_passe> [royaume]
use quest3d_net as net;
use net::world::dispatch::{WorldCommand, WorldEvent};
use std::time::{Duration, Instant};

fn dire(handle: &net::world::WorldHandle, texte: &str) {
    println!("> {texte}");
    let _ = handle.commands_tx.send(WorldCommand::SendChatMessage {
        chat_type: 1,
        language: 7,
        target: None,
        text: texte.to_string(),
    });
}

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
    let (mut etape, mut retire, mut rendu) = (0u8, false, false);
    let mut depuis: Option<Instant> = None;
    while debut.elapsed() < Duration::from_secs(30) {
        match handle.events_rx.recv_timeout(Duration::from_millis(500)) {
            Ok(WorldEvent::Characters(c)) => {
                if let Some(p) = c.first() {
                    let _ = handle.commands_tx.send(WorldCommand::SelectCharacter(p.guid));
                }
            }
            Ok(WorldEvent::Connected { .. }) => {
                std::thread::sleep(Duration::from_secs(2));
                dire(&handle, ".aura 5782");
                etape = 1;
                depuis = Some(Instant::now());
            }
            Ok(WorldEvent::ClientControlUpdate { guid, allow_move }) => {
                println!("controle : guid 0x{guid:X} allow_move = {allow_move}");
                if allow_move { rendu = true } else { retire = true }
            }
            Ok(WorldEvent::Disconnected(m)) => {
                println!("DECONNECTE : {m}");
                break;
            }
            _ => {}
        }
        if etape == 1 && depuis.is_some_and(|t| t.elapsed() > Duration::from_secs(3)) {
            dire(&handle, ".unaura 5782");
            etape = 2;
            depuis = Some(Instant::now());
        } else if etape == 2 && depuis.is_some_and(|t| t.elapsed() > Duration::from_secs(3)) {
            break;
        }
    }
    println!("controle retire = {retire}, controle rendu = {rendu}");
    std::process::exit(if retire && rendu { 0 } else { 1 });
}
