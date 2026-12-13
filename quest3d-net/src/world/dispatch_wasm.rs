//! TSK-1202 : `world::spawn` du navigateur. Meme contrat que le fil TCP du bureau (`dispatch::spawn`) :
//! un `WorldHandle` dont le client Bevy lit les evenements et ou il pousse ses commandes. La poignee
//! de main, la lecture et l'ecriture tournent en taches `spawn_local` sur le WebSocket du relais, avec
//! les memes fonctions de decodage (`dispatch_packet`) et d'encodage (`executer_commande`).

use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};

use web_time::{Duration, Instant};

use super::dispatch::{dispatch_packet, executer_commande, message_de_session, Ecrivain, EnvoiMonde, WorldCommand, WorldEvent, WorldHandle};
use super::movement::MovementInfo;
use super::personnage::{EvenementPersonnage, REPONSE_SUCCES};
use super::socket::{CharCreateResult, CharDeleteResult, WorldError};
use super::socket_wasm::{connect_and_enum_wasm, finish_login_wasm, PendingWorldSessionWasm, WorldWriteHalfWasm};
use crate::wasm_transport::yield_now;

impl EnvoiMonde for WorldWriteHalfWasm {
    fn send(&mut self, opcode: u16, payload: &[u8]) -> Result<(), WorldError> {
        WorldWriteHalfWasm::send(self, opcode, payload)
    }
}

pub fn spawn(host: String, port: u16, account_name: String, session_key: Vec<u8>, realm_id: u32) -> WorldHandle {
    let (events_tx, events_rx) = channel::<WorldEvent>();
    let (commands_tx, commands_rx) = channel::<WorldCommand>();
    let commandes_session = commands_tx.clone();
    wasm_bindgen_futures::spawn_local(session(host, port, account_name, session_key, realm_id, events_tx, commands_rx, commandes_session));
    WorldHandle { events_rx, commands_tx }
}

#[allow(clippy::too_many_arguments)]
async fn session(
    host: String,
    port: u16,
    account_name: String,
    session_key: Vec<u8>,
    realm_id: u32,
    events_tx: Sender<WorldEvent>,
    commands_rx: Receiver<WorldCommand>,
    commandes_session: Sender<WorldCommand>,
) {
    let url = crate::relais_web::url_du_relais(&host, port);
    let mut pending = match connect_and_enum_wasm(&url, &account_name, &session_key, realm_id).await {
        Ok(p) => p,
        Err(e) => {
            let _ = events_tx.send(WorldEvent::ConnectFailed(e.to_string()));
            return;
        }
    };
    if events_tx.send(WorldEvent::Characters(pending.characters.clone())).is_err() {
        return;
    }

    // Attente du choix de personnage (ecran de selection), comme le fil du bureau.
    let chosen_guid = loop {
        match commands_rx.try_recv() {
            Ok(WorldCommand::SelectCharacter(guid)) => break guid,
            Ok(WorldCommand::CreateCharacter(req)) => match pending.create_character(&req).await {
                Ok(result) => {
                    let success = result == CharCreateResult::Success;
                    if events_tx.send(WorldEvent::CharCreateResult(result)).is_err() {
                        return;
                    }
                    if success
                        && pending.refresh_char_enum().await.is_ok()
                        && events_tx.send(WorldEvent::Characters(pending.characters.clone())).is_err()
                    {
                        return;
                    }
                }
                Err(e) => {
                    if events_tx.send(WorldEvent::ConnectFailed(e.to_string())).is_err() {
                        return;
                    }
                }
            },
            // Services de personnage (TSK-998), comme le fil du bureau : la liste est rafraichie apres un succes.
            Ok(WorldCommand::RenameCharacter { guid, nom }) => {
                let r = pending.rename_character(guid, &nom).await;
                if !service_de_personnage(&mut pending, r, &events_tx).await {
                    return;
                }
            }
            Ok(WorldCommand::CustomizeCharacter { guid, nom, apparence }) => {
                let r = pending.customize_character(guid, &nom, &apparence).await;
                if !service_de_personnage(&mut pending, r, &events_tx).await {
                    return;
                }
            }
            Ok(WorldCommand::ChangeFactionOrRace { faction, guid, nom, apparence, race }) => {
                let r = pending.change_faction_or_race(faction, guid, &nom, &apparence, race).await;
                if !service_de_personnage(&mut pending, r, &events_tx).await {
                    return;
                }
            }
            Ok(WorldCommand::DeleteCharacter(guid)) => match pending.delete_character(guid).await {
                Ok(result) => {
                    let success = result == CharDeleteResult::Success;
                    if events_tx.send(WorldEvent::CharDeleteResult(result)).is_err() {
                        return;
                    }
                    if success
                        && pending.refresh_char_enum().await.is_ok()
                        && events_tx.send(WorldEvent::Characters(pending.characters.clone())).is_err()
                    {
                        return;
                    }
                }
                Err(e) => {
                    if events_tx.send(WorldEvent::ConnectFailed(e.to_string())).is_err() {
                        return;
                    }
                }
            },
            Ok(_) => continue,
            Err(TryRecvError::Empty) => yield_now().await,
            Err(TryRecvError::Disconnected) => return,
        }
    };

    let mut session = match finish_login_wasm(pending, chosen_guid).await {
        Ok(s) => s,
        Err(e) => {
            let _ = events_tx.send(WorldEvent::ConnectFailed(e.to_string()));
            return;
        }
    };
    let player_guid = session.player_guid;
    let entry = session.entry;
    let derniere_info = MovementInfo { time_ms: 0, x: entry.x, y: entry.y, z: entry.z, orientation: entry.orientation, transport: None, ..Default::default() };
    let characters = session.characters.clone();
    let en_attente = std::mem::take(&mut session.pending);
    let _ = events_tx.send(WorldEvent::Connected { entry, player_guid, characters });
    let (mut read_half, mut write_half) = session.split();
    for packet in en_attente {
        for event in dispatch_packet(packet) {
            if events_tx.send(event).is_err() {
                return;
            }
        }
    }

    let mut ecrivain = Ecrivain {
        player_guid,
        derniere_info,
        debut_horloge: Instant::now(),
        pings_en_attente: Default::default(),
        derniere_latence_ms: Default::default(),
    };
    let pings = ecrivain.pings_en_attente.clone();
    let latence = ecrivain.derniere_latence_ms.clone();
    let events_lecteur = events_tx.clone();
    wasm_bindgen_futures::spawn_local(async move {
        loop {
            match read_half.recv().await {
                Ok(mut packet) => {
                    if message_de_session(&mut packet, &commandes_session, &pings, &latence, &events_lecteur) {
                        continue;
                    }
                    for event in dispatch_packet(packet) {
                        if events_lecteur.send(event).is_err() {
                            return;
                        }
                    }
                }
                Err(e) => {
                    let _ = events_lecteur.send(WorldEvent::Disconnected(e.to_string()));
                    return;
                }
            }
        }
    });

    // Ecrivain et ping toutes les 30 s (comme le client officiel).
    // shortcut: la file des commandes est relevee a chaque tour de la boucle d'evenements (setTimeout 0),
    // pas sur reveil ; passer a un canal asynchrone si la charge du fil principal le demande.
    let mut prochain_ping = Instant::now() + Duration::from_secs(30);
    let mut compteur = 1u32;
    loop {
        loop {
            match commands_rx.try_recv() {
                Ok(commande) => {
                    if executer_commande(&mut write_half, &mut ecrivain, commande).is_err() {
                        return;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        if Instant::now() >= prochain_ping {
            if executer_commande(&mut write_half, &mut ecrivain, WorldCommand::Ping { counter: compteur }).is_err() {
                return;
            }
            compteur = compteur.wrapping_add(1);
            prochain_ping += Duration::from_secs(30);
        }
        yield_now().await;
    }
}

/// Pendant async de `dispatch::service_de_personnage` : publie le resultat et, sur un succes, la liste
/// rafraichie. Rend `false` si l'hote n'ecoute plus.
async fn service_de_personnage(pending: &mut PendingWorldSessionWasm, resultat: Result<EvenementPersonnage, WorldError>, events_tx: &Sender<WorldEvent>) -> bool {
    use EvenementPersonnage as E;
    match resultat {
        Ok(e) => {
            let succes = matches!(&e, E::Renomme { code, .. } | E::Personnalise { code, .. } | E::FactionOuRaceChangee { code, .. } if *code == REPONSE_SUCCES);
            if events_tx.send(WorldEvent::Personnage(e)).is_err() {
                return false;
            }
            if succes && pending.refresh_char_enum().await.is_ok() && events_tx.send(WorldEvent::Characters(pending.characters.clone())).is_err() {
                return false;
            }
            true
        }
        Err(e) => events_tx.send(WorldEvent::ConnectFailed(e.to_string())).is_ok(),
    }
}
