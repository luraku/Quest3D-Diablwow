// TSK-760 C03 -- sonde sans fenêtre : SMSG_NEW_WORLD réel d'AzerothCore puis
// MSG_MOVE_WORLDPORT_ACK. Un compte GM se téléporte sur une autre carte
// (`.go xyz`) ; la sonde compte les SMSG_UPDATE_OBJECT reçus AVANT d'envoyer
// l'ACK (témoin : AC ne doit rien envoyer tant que le transfert n'est pas
// acquitté) puis APRÈS. Elle ramène ensuite le personnage où il était.
//
// Elle prouve le format reçu et l'acceptation de la commande `WorldportAck` par
// AC ; elle ne prouve PAS le câblage Bevy (`net_movement.rs`), qu'elle rejoue.
// Usage : cargo run -p quest3d-net --example tsk760_worldport_probe -- \
//   <hote> <port_auth> <port_monde> <compte> <mot_de_passe> [royaume]
use quest3d_net as net;
use net::world::dispatch::{WorldCommand, WorldEvent};
use std::time::{Duration, Instant};

fn dire(handle: &net::world::WorldHandle, texte: &str) {
    println!("> {texte}");
    let _ = handle.commands_tx.send(WorldCommand::SendChatMessage {
        chat_type: 1,
        language: std::env::var("PROBE_LANG").ok().and_then(|v| v.parse().ok()).unwrap_or(7),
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

    let (mut origine, mut etape) = (None::<(u32, f32, f32, f32)>, 0u8);
    let (mut objets, mut objets_avant_ack, mut new_world_vus) = (0u32, None::<u32>, 0u32);
    let mut attente_ack: Option<Instant> = None;
    let debut = Instant::now();
    while debut.elapsed() < Duration::from_secs(60) {
        let ev = match handle.events_rx.recv_timeout(Duration::from_millis(500)) {
            Ok(e) => e,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if let Some(t) = attente_ack {
                    if t.elapsed() > Duration::from_secs(3) && objets_avant_ack.is_none() {
                        objets_avant_ack = Some(objets);
                        println!("ACK envoye apres 3 s ; objets recus avant = {objets}");
                        let _ = handle.commands_tx.send(WorldCommand::WorldportAck);
                        objets = 0;
                    }
                }
                if objets_avant_ack.is_some() && attente_ack.is_some_and(|t| t.elapsed() > Duration::from_secs(8)) && etape == 1 {
                    println!("objets recus apres l'ACK = {objets}");
                    let (m, x, y, z) = origine.unwrap();
                    dire(&handle, &format!(".go xyz {x} {y} {z} {m}"));
                    etape = 2;
                    attente_ack = None;
                }
                continue;
            }
            Err(_) => break,
        };
        match ev {
            WorldEvent::Characters(c) => {
                if let Some(p) = c.first() {
                    let _ = handle.commands_tx.send(WorldCommand::SelectCharacter(p.guid));
                }
            }
            WorldEvent::Connected { entry, .. } => {
                println!("en jeu : map={} pos=({:.1},{:.1},{:.1})", entry.map_id, entry.x, entry.y, entry.z);
                origine = Some((entry.map_id, entry.x, entry.y, entry.z));
                let (dest, x, y, z) = if entry.map_id == 0 { (1, 1629.0, -4373.0, 34.0) } else { (0, -9449.0, 64.0, 56.0) };
                std::thread::sleep(Duration::from_secs(2));
                dire(&handle, &format!(".go xyz {x} {y} {z} {dest}"));
                etape = 1;
            }
            WorldEvent::TeleportNewWorld { map_id, x, y, z, orientation } => {
                new_world_vus += 1;
                println!("SMSG_NEW_WORLD #{new_world_vus} : map={map_id} pos=({x:.1},{y:.1},{z:.1}) o={orientation:.3}");
                objets = 0;
                if etape == 1 {
                    attente_ack = Some(Instant::now());
                } else if etape == 2 {
                    let _ = handle.commands_tx.send(WorldCommand::WorldportAck);
                    println!("retour a l'origine acquitte");
                    std::thread::sleep(Duration::from_secs(3));
                    break;
                }
            }
            WorldEvent::Object(_) => objets += 1,
            WorldEvent::ConnectFailed(e) => {
                eprintln!("connexion monde echouee : {e}");
                std::process::exit(1);
            }
            _ => {}
        }
    }
    println!("RESULTAT new_world={new_world_vus} avant_ack={objets_avant_ack:?}");
}
