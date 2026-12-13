// TSK-762 C03 -- sonde sans fenêtre : un compte GM règle sa propre vitesse
// (`.modify speed all 2`), AC envoie SMSG_FORCE_*_SPEED_CHANGE, la sonde renvoie l'accusé
// (`WorldCommand::SpeedAck`, comme `net_movement.rs`) puis vérifie que la connexion tient
// 5 s de plus (AC kicke un accusé à vitesse fausse). Elle remet la vitesse à 1 ensuite.
//
// Elle rejoue le câblage Bevy (`net_movement.rs`) : celui-ci reste à prouver par un run
// avec fenêtre. Usage : cargo run -p quest3d-net --example tsk762_speed_probe -- \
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
    let mut etape = 0u8;
    let (mut recus, mut acquittes) = (0u32, 0u32);
    let mut fin_attente: Option<Instant> = None;
    let mut deconnecte = false;
    while debut.elapsed() < Duration::from_secs(40) {
        match handle.events_rx.recv_timeout(Duration::from_millis(500)) {
            Ok(WorldEvent::Characters(c)) => {
                if let Some(p) = c.first() {
                    let _ = handle.commands_tx.send(WorldCommand::SelectCharacter(p.guid));
                }
            }
            Ok(WorldEvent::Connected { .. }) => {
                std::thread::sleep(Duration::from_secs(2));
                dire(&handle, ".modify speed all 2");
                etape = 1;
            }
            Ok(WorldEvent::ForcedSpeedChange(c)) => {
                recus += 1;
                println!("vitesse imposee : {:?} = {} (compteur {})", c.type_vitesse, c.vitesse, c.compteur);
                let _ = handle.commands_tx.send(WorldCommand::SpeedAck(c));
                acquittes += 1;
                if fin_attente.is_none() {
                    fin_attente = Some(Instant::now());
                }
            }
            Ok(WorldEvent::Disconnected(m)) => {
                println!("DECONNECTE : {m}");
                deconnecte = true;
                break;
            }
            _ => {}
        }
        if etape == 1 && fin_attente.is_some_and(|t| t.elapsed() > Duration::from_secs(5)) {
            dire(&handle, ".modify speed all 1");
            etape = 2;
            fin_attente = Some(Instant::now());
        } else if etape == 2 && fin_attente.is_some_and(|t| t.elapsed() > Duration::from_secs(4)) {
            break;
        }
    }
    println!("changements recus = {recus}, accuses envoyes = {acquittes}, deconnecte = {deconnecte}");
    std::process::exit(if recus >= 2 && acquittes == recus && !deconnecte { 0 } else { 1 });
}
