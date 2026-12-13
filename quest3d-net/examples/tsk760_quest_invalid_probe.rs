// TSK-760 C05b -- sonde sans fenêtre : se placer devant Marshal Dughan (entrée 240,
// Elwynn) puis demander à accepter une quête que ce PNJ ne propose pas / que
// QATEST ne peut pas prendre ; consigner tout QUEST_INVALID reçu.
// Usage : <hote> <port_auth> <port_monde> <compte> <mdp> <quete> [entree_pnj]
use quest3d_net as net;
use net::world::dispatch::{WorldCommand, WorldEvent};
use net::world::update_object::ObjectUpdate;
use std::time::{Duration, Instant};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let session = net::auth::handler::authenticate(&a[1], a[2].parse().unwrap(), &a[4], &a[5]).expect("auth");
    let realm = &session.realms[0];
    let handle = net::world::spawn(a[1].clone(), a[3].parse().unwrap(), a[4].clone(), session.session_key.clone(), realm.id as u32);
    let quete: u32 = a[6].parse().unwrap();
    let entree: u64 = a.get(7).map(|s| s.parse().unwrap()).unwrap_or(240);
    let (mut teleporte, mut envoye, mut pnj) = (None::<Instant>, false, None::<u64>);
    let debut = Instant::now();
    while debut.elapsed() < Duration::from_secs(40) {
        match handle.events_rx.recv_timeout(Duration::from_millis(500)) {
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if let (Some(g), false) = (pnj, envoye) {
                    println!("accept quete {quete} pnj=0x{g:X}");
                    let _ = handle.commands_tx.send(WorldCommand::QuestgiverStatusQuery(g));
                    let _ = handle.commands_tx.send(WorldCommand::QuestgiverAcceptQuest { npc_guid: g, quest_id: quete });
                    envoye = true;
                }
                if teleporte.is_some_and(|t| t.elapsed() > Duration::from_secs(3)) && pnj.is_none() { println!("pnj introuvable"); }
            }
            Err(_) => break,
            Ok(WorldEvent::Characters(c)) => { if let Some(p) = c.first() { let _ = handle.commands_tx.send(WorldCommand::SelectCharacter(p.guid)); } }
            Ok(WorldEvent::Connected { .. }) => {
                std::thread::sleep(Duration::from_secs(2));
                let _ = handle.commands_tx.send(WorldCommand::SendChatMessage { chat_type: 1, language: 7, target: None, text: std::env::var("PROBE_GO").unwrap_or(".go xyz -9465 63 56 0".into()) });
                teleporte = Some(Instant::now());
            }
            Ok(WorldEvent::TeleportNewWorld { .. }) => { let _ = handle.commands_tx.send(WorldCommand::WorldportAck); }
            Ok(WorldEvent::Object(u)) => {
                if let ObjectUpdate::Create { guid, .. } = *u {
                    if guid >> 48 == 0xF130 { let _ = handle.commands_tx.send(WorldCommand::QuestgiverStatusQuery(guid)); }
                    if guid >> 48 == 0xF130 && (guid >> 24) & 0xFF_FFFF == entree { pnj = Some(guid); }
                }
            }
            Ok(WorldEvent::QuestgiverStatus { npc_guid, status }) => { println!("STATUT guid=0x{npc_guid:X} statut={status}"); }
            Ok(WorldEvent::QuestInvalid { reason }) => { println!("QUEST_INVALID motif={reason}"); }
            Ok(_) => {}
        }
    }
    println!("fin pnj={pnj:?} envoye={envoye}");
}
