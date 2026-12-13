//! TSK-126 -- bindings `wasm-bindgen` pour consommer `quest3d-net` depuis
//! Babylon.js/Three.js (DEC-001, option 3 : brique réseau partagée avec
//! Quest3D/Bevy, pas de réimplémentation JS du protocole).
//!
//! API volontairement minimale et stable : `connect`/`send_command`/
//! `poll_events`, calquée sur `WorldHandle` (`world/dispatch.rs`) déjà
//! consommé côté Bevy (`net_movement.rs`). Pas de `#[derive(Serialize)]`
//! ajouté sur les ~10 types `WorldEvent`/`WorldCommand` existants (trop
//! dispersé, `ObjectUpdate`/`GossipMessage`/... ne sont pas pensés pour du
//! JSON stable côté wire) -- la conversion vers/depuis JSON est centralisée
//! ici, dans un seul fichier, en `serde_json::Value` construit à la main.
//!
//! Transport (TSK-132, DEC-003) : `connect` passe par un chemin async
//! wasm32-only (`auth::handler_wasm`/`world::socket_wasm`, sur
//! `wasm_transport::WsByteStream`) plutôt que par
//! `auth::handler::authenticate`/`world::spawn` (natifs, bloquants sur
//! `TcpStream` -- incompatibles avec un navigateur, qui n'a ni threads OS
//! ni I/O bloquante). Réutilise les mêmes fonctions pures de
//! framing/RC4/parsing/construction de paquets que le binaire natif
//! Quest3D ; seule la lecture/écriture d'octets diffère. `relay_base` est
//! l'URL WebSocket du relai TSK-127 (`ws://host:port/relay`), à laquelle
//! `host`/`port` de l'auth server puis du world server sont ajoutés en
//! query params.
//!
//! `connect` ne peut pas être synchrone (l'authentification l'est
//! nécessairement) : elle lance la séquence en tâche de fond
//! (`spawn_local`) et retourne immédiatement ; le résultat (succès ou
//! échec) arrive comme `WorldEvent::Connected`/`ConnectFailed` via
//! `pollEvents`, comme documenté dans TSK-126.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use js_sys::Array;
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

use crate::auth::handler_wasm::authenticate_wasm;
use crate::world::combat::CombatEvent;
use crate::world::dispatch::dispatch_packet;
use crate::world::gossip::{
    build_gossip_hello, build_gossip_select_option, build_questgiver_accept_quest, build_questgiver_hello,
    build_questgiver_query_quest, build_questgiver_status_query, GossipMessage, GossipOption, GossipQuestItem,
    QuestDetails, QuestRewardItem,
};
use crate::world::movement::{build_movement_packet, MovementInfo};
use crate::world::opcodes;
use crate::world::socket::{CharCreateRequest, CharCreateResult, CharacterSummary, WorldEntryPoint, WorldError};
use crate::world::socket_wasm::{connect_and_enum_wasm, finish_login_wasm, WorldWriteHalfWasm};
use crate::world::update_object::{ObjectType, ObjectUpdate, Position, SplinePoint, UpdateFields};
use crate::world::{WorldCommand, WorldEvent};
use crate::wasm_transport::yield_now;

#[wasm_bindgen]
pub struct QuestClient {
    events: Rc<RefCell<VecDeque<WorldEvent>>>,
    write_half: Rc<RefCell<Option<WorldWriteHalfWasm>>>,
    player_guid: Rc<RefCell<Option<u64>>>,
    /// Choix de personnage fait côté JS avant la fin du login (avant que
    /// `write_half` existe) -- posé par `sendCommand` (`SelectCharacter`),
    /// lu par la tâche de connexion via une boucle non bloquante
    /// (`yield_now`), pas un chemin chaud (une seule fois par connexion).
    select_guid: Rc<RefCell<Option<u64>>>,
    /// TSK-146 -- même mécanisme que `select_guid` pour `CreateCharacter`
    /// (`CMSG_CHAR_CREATE` doit passer par le `PendingWorldSessionWasm`,
    /// pas encore accessible une fois `write_half` posé) : une demande de
    /// création posée ici est traitée par la boucle d'attente de `connect`,
    /// qui répond via `create_result` puis rafraîchit `Characters`.
    create_request: Rc<RefCell<Option<CharCreateRequest>>>,
}

#[wasm_bindgen]
impl QuestClient {
    #[wasm_bindgen(constructor)]
    pub fn new() -> QuestClient {
        QuestClient {
            events: Rc::new(RefCell::new(VecDeque::new())),
            write_half: Rc::new(RefCell::new(None)),
            player_guid: Rc::new(RefCell::new(None)),
            select_guid: Rc::new(RefCell::new(None)),
            create_request: Rc::new(RefCell::new(None)),
        }
    }

    /// Authentifie (SRP6a) puis se connecte au premier royaume renvoyé et
    /// entre en jeu -- même séquence que `connection.rs` côté Quest3D
    /// natif, réduite (pas d'écran de sélection de royaume ici, hors scope
    /// MVP de ce ticket), via le relai WebSocket<->TCP (TSK-127).
    #[wasm_bindgen(js_name = connect)]
    pub fn connect(&mut self, relay_base: String, host: String, auth_port: u16, world_port: u16, username: String, password: String) {
        let events = self.events.clone();
        let write_half = self.write_half.clone();
        let player_guid_cell = self.player_guid.clone();
        let select_guid = self.select_guid.clone();
        let create_request = self.create_request.clone();

        wasm_bindgen_futures::spawn_local(async move {
            let auth_url = relay_url(&relay_base, &host, auth_port);
            let session = match authenticate_wasm(&auth_url, &username, &password).await {
                Ok(session) => session,
                Err(e) => {
                    events.borrow_mut().push_back(WorldEvent::ConnectFailed(e.to_string()));
                    return;
                }
            };
            let Some(realm) = session.realms.first() else {
                events
                    .borrow_mut()
                    .push_back(WorldEvent::ConnectFailed("aucun royaume renvoyé par le serveur d'auth".to_string()));
                return;
            };
            let realm_id = realm.id as u32;

            let world_url = relay_url(&relay_base, &host, world_port);
            let mut pending = match connect_and_enum_wasm(&world_url, &username, &session.session_key, realm_id).await {
                Ok(pending) => pending,
                Err(e) => {
                    events.borrow_mut().push_back(WorldEvent::ConnectFailed(e.to_string()));
                    return;
                }
            };
            events.borrow_mut().push_back(WorldEvent::Characters(pending.characters.clone()));

            let chosen_guid = loop {
                // TSK-146 -- traite une demande de création posée par
                // `sendCommand` avant que le login ne soit terminé (seul
                // moment où `PendingWorldSessionWasm` est accessible).
                if let Some(req) = create_request.borrow_mut().take() {
                    match pending.create_character(&req).await {
                        Ok(result) => {
                            let success = result == CharCreateResult::Success;
                            events.borrow_mut().push_back(WorldEvent::CharCreateResult(result));
                            if success {
                                match pending.refresh_char_enum().await {
                                    Ok(()) => events
                                        .borrow_mut()
                                        .push_back(WorldEvent::Characters(pending.characters.clone())),
                                    Err(e) => events.borrow_mut().push_back(WorldEvent::ConnectFailed(e.to_string())),
                                }
                            }
                        }
                        Err(e) => {
                            events.borrow_mut().push_back(WorldEvent::ConnectFailed(e.to_string()));
                        }
                    }
                }
                if let Some(guid) = select_guid.borrow_mut().take() {
                    break guid;
                }
                yield_now().await;
            };

            let session = match finish_login_wasm(pending, chosen_guid).await {
                Ok(session) => session,
                Err(e) => {
                    events.borrow_mut().push_back(WorldEvent::ConnectFailed(e.to_string()));
                    return;
                }
            };
            let player_guid = session.player_guid;
            let entry = session.entry;
            let characters = session.characters.clone();
            let (mut read_half, write) = session.split();
            *write_half.borrow_mut() = Some(write);
            *player_guid_cell.borrow_mut() = Some(player_guid);

            events.borrow_mut().push_back(WorldEvent::Connected { entry, player_guid, characters });

            loop {
                match read_half.recv().await {
                    Ok(packet) => {
                        for event in dispatch_packet(packet) {
                            events.borrow_mut().push_back(event);
                        }
                    }
                    Err(e) => {
                        events.borrow_mut().push_back(WorldEvent::Disconnected(e.to_string()));
                        break;
                    }
                }
            }
        });
    }

    /// Envoie une commande côté serveur -- `command_json` doit correspondre
    /// à la forme produite par `command_to_json`/documentée en tête de ce
    /// fichier (ex. `{"type":"Move","time_ms":0,"x":1.0,"y":2.0,"z":3.0,
    /// "orientation":0.0}`).
    #[wasm_bindgen(js_name = sendCommand)]
    pub fn send_command(&mut self, command_json: &str) -> Result<(), JsValue> {
        let value: Value = serde_json::from_str(command_json)
            .map_err(|e| JsValue::from_str(&format!("JSON de commande invalide : {e}")))?;
        let command = json_to_command(&value).map_err(|e| JsValue::from_str(&e))?;

        if let WorldCommand::SelectCharacter(guid) = command {
            if self.write_half.borrow().is_none() {
                *self.select_guid.borrow_mut() = Some(guid);
                return Ok(());
            }
            // Déjà "in world" -- no-op si reçu en double, même comportement
            // que le chemin natif (`dispatch.rs`).
            return Ok(());
        }
        if let WorldCommand::CreateCharacter(req) = command {
            // Comme `SelectCharacter` : seule fenêtre valide avant que
            // `write_half` existe (le socket est encore "pending", géré par
            // la tâche de `connect`). No-op si déjà "in world".
            if self.write_half.borrow().is_none() {
                *self.create_request.borrow_mut() = Some(req);
            }
            return Ok(());
        }

        let mut write_half = self.write_half.borrow_mut();
        if let Some(write_half) = write_half.as_mut() {
            let player_guid = self.player_guid.borrow().unwrap_or(0);
            let _ = send_world_command(write_half, player_guid, command);
        }
        Ok(())
    }

    /// Draine tous les `WorldEvent` reçus depuis le dernier appel, chacun
    /// sérialisé en chaîne JSON (même pattern queue que
    /// `PendingObjectUpdates` côté Bevy) -- appelé une fois par frame côté
    /// JS.
    #[wasm_bindgen(js_name = pollEvents)]
    pub fn poll_events(&mut self) -> Array {
        let out = Array::new();
        while let Some(event) = self.events.borrow_mut().pop_front() {
            out.push(&JsValue::from_str(&event_to_json(event).to_string()));
        }
        out
    }
}

impl Default for QuestClient {
    fn default() -> Self {
        Self::new()
    }
}

fn relay_url(relay_base: &str, host: &str, port: u16) -> String {
    format!("{relay_base}?host={host}&port={port}")
}

/// Traduit un `WorldCommand` en paquet CMSG et l'envoie -- même table que
/// la boucle de commandes native (`world::dispatch::spawn`), dupliquée ici
/// plutôt que partagée car celle-ci écrit sur un `WorldWriteHalf` (natif,
/// `TcpStream`) et non un `WorldWriteHalfWasm`.
fn send_world_command(write_half: &mut WorldWriteHalfWasm, player_guid: u64, command: WorldCommand) -> Result<(), WorldError> {
    match command {
        WorldCommand::Move(info) => {
            let packet = build_movement_packet(opcodes::MSG_MOVE_HEARTBEAT, player_guid, info);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::SelectCharacter(_) => Ok(()),
        WorldCommand::CreateCharacter(_) => Ok(()),
        WorldCommand::GossipHello(npc_guid) => {
            let packet = build_gossip_hello(npc_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::QuestgiverHello(npc_guid) => {
            let packet = build_questgiver_hello(npc_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::GossipSelectOption { npc_guid, menu_id, option_id } => {
            let packet = build_gossip_select_option(npc_guid, menu_id, option_id, None);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::QuestgiverQueryQuest { npc_guid, quest_id } => {
            let packet = build_questgiver_query_quest(npc_guid, quest_id);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::QuestgiverStatusQuery(npc_guid) => {
            let packet = build_questgiver_status_query(npc_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::QuestgiverAcceptQuest { npc_guid, quest_id } => {
            let packet = build_questgiver_accept_quest(npc_guid, quest_id);
            write_half.send(packet.opcode, &packet.data)
        }
        // TSK-1202 : l'API JSON du visualiseur web ne traduit que ces commandes ; le client Bevy wasm passe par `world::dispatch`.
        _ => Ok(()),
    }
}

fn character_json(c: &CharacterSummary) -> Value {
    json!({
        "guid": c.guid.to_string(),
        "name": c.name,
        "race": c.race,
        "gender": c.gender,
        "level": c.level,
        "map_id": c.map_id,
        "x": c.x, "y": c.y, "z": c.z,
    })
}

fn entry_json(e: &WorldEntryPoint) -> Value {
    json!({
        "map_id": e.map_id,
        "x": e.x, "y": e.y, "z": e.z,
        "orientation": e.orientation,
    })
}

fn position_json(p: &Position) -> Value {
    json!({ "x": p.x, "y": p.y, "z": p.z, "orientation": p.orientation })
}

fn spline_point_json(p: &SplinePoint) -> Value {
    json!({ "x": p.x, "y": p.y, "z": p.z })
}

fn object_type_str(t: ObjectType) -> &'static str {
    match t {
        ObjectType::Object => "Object",
        ObjectType::Item => "Item",
        ObjectType::Container => "Container",
        ObjectType::Unit => "Unit",
        ObjectType::Player => "Player",
        ObjectType::GameObject => "GameObject",
        ObjectType::DynamicObject => "DynamicObject",
        ObjectType::Corpse => "Corpse",
        ObjectType::Unknown(_) => "Unknown",
    }
}

fn fields_json(f: &UpdateFields) -> Value {
    json!({
        "entry": f.entry,
        "display_id": f.display_id,
        "health": f.health,
        "max_health": f.max_health,
    })
}

fn object_update_json(update: &ObjectUpdate) -> Value {
    match update {
        ObjectUpdate::Create { guid, object_type, position, fields } => json!({
            "kind": "Create",
            "guid": guid.to_string(),
            "object_type": object_type_str(*object_type),
            "position": position.as_ref().map(position_json),
            "fields": fields_json(fields),
        }),
        ObjectUpdate::Movement { guid, position } => json!({
            "kind": "Movement",
            "guid": guid.to_string(),
            "position": position_json(position),
        }),
        ObjectUpdate::Values { guid, fields } => json!({
            "kind": "Values",
            "guid": guid.to_string(),
            "fields": fields_json(fields),
        }),
        ObjectUpdate::OutOfRange(guids) => json!({
            "kind": "OutOfRange",
            "guids": guids.iter().map(|g| g.to_string()).collect::<Vec<_>>(),
        }),
        ObjectUpdate::TransportProgress { guid, progress_ms, .. } => json!({
            "kind": "TransportProgress",
            "guid": guid.to_string(),
            "progress_ms": progress_ms,
        }),
        ObjectUpdate::SplineSurTransport { guid, transport, points, duration_ms } => json!({
            "kind": "SplineSurTransport",
            "guid": guid.to_string(),
            "transport": transport.to_string(),
            "points": points.iter().map(spline_point_json).collect::<Vec<_>>(),
            "duration_ms": duration_ms,
        }),
        ObjectUpdate::Spline { guid, points, duration_ms } => json!({
            "kind": "Spline",
            "guid": guid.to_string(),
            "points": points.iter().map(spline_point_json).collect::<Vec<_>>(),
            "duration_ms": duration_ms,
        }),
    }
}

fn combat_json(event: &CombatEvent) -> Value {
    match event {
        CombatEvent::AttackStart { attacker_guid, victim_guid } => json!({
            "kind": "AttackStart",
            "attacker_guid": attacker_guid.to_string(),
            "victim_guid": victim_guid.to_string(),
        }),
        CombatEvent::AttackStop { attacker_guid, victim_guid } => json!({
            "kind": "AttackStop",
            "attacker_guid": attacker_guid.to_string(),
            "victim_guid": victim_guid.to_string(),
        }),
        other => json!({ "kind": "NonTraduit", "debug": format!("{other:?}") }),
    }
}

fn gossip_option_json(o: &GossipOption) -> Value {
    json!({
        "id": o.id, "icon": o.icon, "is_coded": o.is_coded,
        "box_money": o.box_money, "text": o.text, "box_text": o.box_text,
    })
}

fn gossip_quest_json(q: &GossipQuestItem) -> Value {
    json!({
        "quest_id": q.quest_id, "quest_icon": q.quest_icon, "quest_level": q.quest_level,
        "quest_flags": q.quest_flags, "is_repeatable": q.is_repeatable, "title": q.title,
    })
}

fn gossip_message_json(m: &GossipMessage) -> Value {
    json!({
        "npc_guid": m.npc_guid.to_string(),
        "menu_id": m.menu_id,
        "title_text_id": m.title_text_id,
        "options": m.options.iter().map(gossip_option_json).collect::<Vec<_>>(),
        "quests": m.quests.iter().map(gossip_quest_json).collect::<Vec<_>>(),
    })
}

fn reward_item_json(r: &QuestRewardItem) -> Value {
    json!({ "item_id": r.item_id, "count": r.count, "display_info_id": r.display_info_id })
}

fn quest_details_json(d: &QuestDetails) -> Value {
    json!({
        "npc_guid": d.npc_guid.to_string(),
        "quest_id": d.quest_id,
        "title": d.title,
        "details": d.details,
        "objectives": d.objectives,
        "suggested_players": d.suggested_players,
        "reward_choice_items": d.reward_choice_items.iter().map(reward_item_json).collect::<Vec<_>>(),
        "reward_items": d.reward_items.iter().map(reward_item_json).collect::<Vec<_>>(),
        "reward_money": d.reward_money,
        "reward_xp": d.reward_xp,
    })
}

fn event_to_json(event: WorldEvent) -> Value {
    match event {
        WorldEvent::Characters(characters) => json!({
            "type": "Characters",
            "characters": characters.iter().map(character_json).collect::<Vec<_>>(),
        }),
        WorldEvent::Connected { entry, player_guid, characters } => json!({
            "type": "Connected",
            "entry": entry_json(&entry),
            "player_guid": player_guid.to_string(),
            "characters": characters.iter().map(character_json).collect::<Vec<_>>(),
        }),
        WorldEvent::ConnectFailed(e) => json!({ "type": "ConnectFailed", "error": e }),
        WorldEvent::Object(update) => json!({ "type": "Object", "update": object_update_json(&update) }),
        WorldEvent::Combat(event) => json!({ "type": "Combat", "event": combat_json(&event) }),
        WorldEvent::Gossip(message) => json!({ "type": "Gossip", "message": gossip_message_json(&message) }),
        WorldEvent::GossipComplete => json!({ "type": "GossipComplete" }),
        WorldEvent::QuestDetails(details) => json!({ "type": "QuestDetails", "details": quest_details_json(&details) }),
        WorldEvent::QuestgiverStatus { npc_guid, status } => json!({
            "type": "QuestgiverStatus",
            "npc_guid": npc_guid.to_string(),
            "status": status,
        }),
        WorldEvent::Disconnected(e) => json!({ "type": "Disconnected", "error": e }),
        WorldEvent::CharCreateResult(result) => json!({
            "type": "CharCreateResult",
            "result": char_create_result_str(result),
        }),
        _ => json!({ "type": "NonTraduit" }),
    }
}

fn char_create_result_str(result: CharCreateResult) -> Value {
    match result {
        CharCreateResult::Success => json!("Success"),
        CharCreateResult::NameInUse => json!("NameInUse"),
        CharCreateResult::Disabled => json!("Disabled"),
        CharCreateResult::Failed => json!("Failed"),
        CharCreateResult::Other(code) => json!({ "Other": code }),
    }
}

fn u64_field(value: &Value, field: &str) -> Result<u64, String> {
    value
        .get(field)
        .and_then(|v| v.as_str().and_then(|s| s.parse::<u64>().ok()).or_else(|| v.as_u64()))
        .ok_or_else(|| format!("champ `{field}` manquant/invalide (u64 attendu, en string ou nombre)"))
}

fn u32_field(value: &Value, field: &str) -> Result<u32, String> {
    value
        .get(field)
        .and_then(|v| v.as_u64())
        .map(|v| v as u32)
        .ok_or_else(|| format!("champ `{field}` manquant/invalide (u32 attendu)"))
}

fn u8_field(value: &Value, field: &str) -> Result<u8, String> {
    value
        .get(field)
        .and_then(|v| v.as_u64())
        .map(|v| v as u8)
        .ok_or_else(|| format!("champ `{field}` manquant/invalide (u8 attendu)"))
}

fn f32_field(value: &Value, field: &str) -> Result<f32, String> {
    value
        .get(field)
        .and_then(|v| v.as_f64())
        .map(|v| v as f32)
        .ok_or_else(|| format!("champ `{field}` manquant/invalide (nombre attendu)"))
}

/// Traduit un JSON `{"type": "...", ...}` (produit côté JS, voir la doc en
/// tête de fichier) vers `WorldCommand`.
fn json_to_command(value: &Value) -> Result<WorldCommand, String> {
    let kind = value.get("type").and_then(|v| v.as_str()).ok_or("champ `type` manquant")?;
    match kind {
        "Move" => Ok(WorldCommand::Move(MovementInfo {
            time_ms: u32_field(value, "time_ms")?,
            x: f32_field(value, "x")?,
            y: f32_field(value, "y")?,
            z: f32_field(value, "z")?,
            orientation: f32_field(value, "orientation")?,
            transport: None, ..Default::default() })),
        "SelectCharacter" => Ok(WorldCommand::SelectCharacter(u64_field(value, "guid")?)),
        "CreateCharacter" => Ok(WorldCommand::CreateCharacter(CharCreateRequest {
            name: value.get("name").and_then(|v| v.as_str()).ok_or("champ `name` manquant")?.to_string(),
            race: u8_field(value, "race")?,
            class: u8_field(value, "class")?,
            gender: u8_field(value, "gender")?,
            skin: value.get("skin").and_then(|v| v.as_u64()).unwrap_or(0) as u8,
            face: value.get("face").and_then(|v| v.as_u64()).unwrap_or(0) as u8,
            hair_style: value.get("hair_style").and_then(|v| v.as_u64()).unwrap_or(0) as u8,
            hair_color: value.get("hair_color").and_then(|v| v.as_u64()).unwrap_or(0) as u8,
            facial_hair: value.get("facial_hair").and_then(|v| v.as_u64()).unwrap_or(0) as u8,
        })),
        "GossipHello" => Ok(WorldCommand::GossipHello(u64_field(value, "npc_guid")?)),
        "QuestgiverHello" => Ok(WorldCommand::QuestgiverHello(u64_field(value, "npc_guid")?)),
        "GossipSelectOption" => Ok(WorldCommand::GossipSelectOption {
            npc_guid: u64_field(value, "npc_guid")?,
            menu_id: u32_field(value, "menu_id")?,
            option_id: u32_field(value, "option_id")?,
        }),
        "QuestgiverQueryQuest" => Ok(WorldCommand::QuestgiverQueryQuest {
            npc_guid: u64_field(value, "npc_guid")?,
            quest_id: u32_field(value, "quest_id")?,
        }),
        "QuestgiverAcceptQuest" => Ok(WorldCommand::QuestgiverAcceptQuest {
            npc_guid: u64_field(value, "npc_guid")?,
            quest_id: u32_field(value, "quest_id")?,
        }),
        "QuestgiverStatusQuery" => Ok(WorldCommand::QuestgiverStatusQuery(u64_field(value, "npc_guid")?)),
        other => Err(format!("type de commande inconnu : {other}")),
    }
}
