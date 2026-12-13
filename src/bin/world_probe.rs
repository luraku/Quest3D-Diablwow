// Standalone CLI probe for QN-2 (world socket handshake)/QN-6 (dispatch)/
// QN-7 (mouvement)/QN-8 (UpdateObject) -- même principe que `auth_probe.rs` :
// teste tout le protocole contre un vrai serveur sans passer par Bevy.
// Usage:
//   cargo run --bin world_probe -- <host> <auth_port> <world_port> <username> <password> [realm_index]

use quest3d_net as net;
use net::world::dispatch::WorldEvent;

fn main() {
    let args: Vec<String> = quest3d_plateforme::env::args().collect();
    if args.len() < 6 {
        eprintln!(
            "usage: {} <host> <auth_port> <world_port> <username> <password> [realm_index]",
            args[0]
        );
        std::process::exit(2);
    }
    let host = args[1].clone();
    let auth_port: u16 = args[2].parse().expect("auth_port invalide");
    let world_port: u16 = args[3].parse().expect("world_port invalide");
    let username = args[4].clone();
    let password = args[5].clone();
    let realm_index: usize = args.get(6).map(|s| s.parse().expect("realm_index invalide")).unwrap_or(0);

    println!("Auth à {host}:{auth_port}...");
    let session = match net::auth::handler::authenticate(&host, auth_port, &username, &password) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Échec de l'authentification : {e}");
            std::process::exit(1);
        }
    };
    println!("Authentifié -- {} realm(s)", session.realms.len());
    let Some(realm) = session.realms.get(realm_index) else {
        eprintln!("realm_index {realm_index} hors limites ({} realms)", session.realms.len());
        std::process::exit(1);
    };
    println!("Royaume choisi : {} ({}) id={}", realm.name, realm.address, realm.id);

    let handle = net::world::spawn(
        host,
        world_port,
        username,
        session.session_key.clone(),
        realm.id as u32,
    );

    let mut object_updates = 0u32;
    let start = quest3d_plateforme::time::Instant::now();
    while start.elapsed() < quest3d_plateforme::time::Duration::from_secs(20) {
        match handle.events_rx.recv_timeout(quest3d_plateforme::time::Duration::from_secs(1)) {
            Ok(WorldEvent::Characters(chars)) => {
                println!("{} personnage(s) trouvé(s) sur ce compte :", chars.len());
                for c in &chars {
                    println!("  - {} (guid=0x{:X}, niv {}) map={} pos=({:.1},{:.1},{:.1})", c.name, c.guid, c.level, c.map_id, c.x, c.y, c.z);
                }
                if let Some(first) = chars.first() {
                    println!("Sélection du personnage {} (guid=0x{:X})...", first.name, first.guid);
                    let _ = handle.commands_tx.send(net::world::WorldCommand::SelectCharacter(first.guid));
                }
            }
            Ok(WorldEvent::Connected { entry, player_guid, characters: _ }) => {
                println!(
                    "In world -- guid=0x{player_guid:X} map={} pos=({:.1},{:.1},{:.1}) o={:.2}",
                    entry.map_id, entry.x, entry.y, entry.z, entry.orientation
                );

                // Heartbeat de mouvement immédiat
                let _ = handle.commands_tx.send(net::world::WorldCommand::Move(
                    net::world::movement::MovementInfo {
                        time_ms: 0,
                        x: entry.x,
                        y: entry.y,
                        z: entry.z,
                        orientation: entry.orientation,
                        transport: None, ..Default::default() },
                ));

                // Test d'émission de SplitItem (CMSG_SPLIT_ITEM 0x10E)
                println!("Envoi test WorldCommand::SplitItem {{ src_bag: 255, src_slot: 23, dst_bag: 19, dst_slot: 0, count: 5 }}");
                let _ = handle.commands_tx.send(net::world::WorldCommand::SplitItem {
                    src_bag: 255,
                    src_slot: 23,
                    dst_bag: 19,
                    dst_slot: 0,
                    count: 5,
                });
            }
            Ok(WorldEvent::ConnectFailed(e)) => {
                eprintln!("Échec de connexion monde : {e}");
                std::process::exit(1);
            }
            Ok(WorldEvent::Object(update)) => {
                object_updates += 1;
                if object_updates <= 20 {
                    println!("  update #{object_updates}: {update:?}");
                }
            }
            Ok(WorldEvent::Combat(event)) => {
                println!("  combat: {event:?}");
            }
            Ok(WorldEvent::Disconnected(e)) => {
                println!("Déconnecté : {e}");
                break;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                println!("... ({object_updates} update(s) reçue(s) jusqu'ici)");
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            Ok(_) => {}
        }
    }
    println!("Fin du probe -- {object_updates} update(s) d'objet reçue(s) au total.");
}
