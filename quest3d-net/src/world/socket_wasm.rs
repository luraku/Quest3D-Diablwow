//! TSK-132 -- pendant asynchrone (WebSocket) du handshake world-socket
//! bloquant de `socket.rs` (natif, strictement inchangé -- ce fichier est
//! `#[cfg(target_arch = "wasm32")]` uniquement, jamais lié à Quest3D/Bevy,
//! voir `world/mod.rs`). Réutilise exactement les mêmes fonctions pures de
//! RC4/framing/parsing que `socket.rs` (rendues `pub(crate)` en TSK-132,
//! visibilité uniquement, aucun comportement changé côté natif) -- seule
//! la lecture/écriture d'octets change (`WsByteStream` au lieu de
//! `TcpStream` bloquant).

use crate::packet::Packet;
use crate::wasm_transport::WsByteStream;

use super::opcodes;
use super::personnage::{self, Apparence, EvenementPersonnage};
use super::socket::{
    build_auth_session, build_char_create, build_char_delete, hmac_sha1, parse_auth_challenge, parse_char_enum,
    parse_login_verify_world, CharCreateRequest, CharCreateResult, CharDeleteResult, CharacterSummary, Rc4, WorldEntryPoint,
    WorldError, DECRYPT_KEY, ENCRYPT_KEY,
};

struct WorldSocketWasm {
    stream: WsByteStream,
    encrypt: Option<Rc4>,
    decrypt: Option<Rc4>,
}

impl WorldSocketWasm {
    async fn connect(relay_url: &str) -> Result<Self, WorldError> {
        let stream = WsByteStream::connect(relay_url).await.map_err(WorldError::Io)?;
        Ok(Self { stream, encrypt: None, decrypt: None })
    }

    fn enable_encryption(&mut self, session_key: &[u8]) {
        let encrypt_hash = hmac_sha1(&ENCRYPT_KEY, session_key);
        let decrypt_hash = hmac_sha1(&DECRYPT_KEY, session_key);
        self.encrypt = Some(Rc4::new(&encrypt_hash));
        self.decrypt = Some(Rc4::new(&decrypt_hash));
    }

    fn send(&mut self, opcode: u16, payload: &[u8]) -> Result<(), WorldError> {
        let mut framed = frame_header(opcode, payload.len(), self.encrypt.as_mut());
        framed.extend_from_slice(payload);
        self.stream.write_all(&framed).map_err(WorldError::Io)
    }

    async fn recv(&mut self) -> Result<Packet, WorldError> {
        let mut header = self.stream.read_exact(4).await.map_err(WorldError::Io)?;
        if let Some(rc4) = self.decrypt.as_mut() {
            rc4.process(&mut header);
        }
        let size = u16::from_be_bytes([header[0], header[1]]) as usize;
        let opcode = u16::from_le_bytes([header[2], header[3]]);
        let body_len = size.saturating_sub(2);
        let body = if body_len > 0 { self.stream.read_exact(body_len).await.map_err(WorldError::Io)? } else { Vec::new() };
        Ok(Packet::with_data(opcode, body))
    }

    fn split(self) -> (WorldReadHalfWasm, WorldWriteHalfWasm) {
        let ws = self.stream.ws.clone();
        (
            WorldReadHalfWasm { stream: self.stream, decrypt: self.decrypt },
            WorldWriteHalfWasm { ws, encrypt: self.encrypt },
        )
    }
}

/// Même en-tête CMSG 6 octets (taille BE + opcode LE) que
/// `WorldSocket::send`/`WorldWriteHalf::send` côté natif -- dupliqué ici
/// plutôt que réutilisé car ces méthodes natives sont liées à un
/// `TcpStream` (écrivent directement dessus), pas des fonctions pures ;
/// seul ce calcul d'en-tête (5 lignes) est répété, tout le reste
/// (RC4/parsing) est partagé.
fn frame_header(opcode: u16, payload_len: usize, encrypt: Option<&mut Rc4>) -> Vec<u8> {
    let size_field = (payload_len as u16).wrapping_add(4);
    let mut header = vec![(size_field >> 8) as u8, size_field as u8, opcode as u8, (opcode >> 8) as u8, 0, 0];
    if let Some(rc4) = encrypt {
        rc4.process(&mut header);
    }
    header
}

pub struct WorldReadHalfWasm {
    stream: WsByteStream,
    decrypt: Option<Rc4>,
}

impl WorldReadHalfWasm {
    pub async fn recv(&mut self) -> Result<Packet, WorldError> {
        let mut header = self.stream.read_exact(4).await.map_err(WorldError::Io)?;
        if let Some(rc4) = self.decrypt.as_mut() {
            rc4.process(&mut header);
        }
        let size = u16::from_be_bytes([header[0], header[1]]) as usize;
        let opcode = u16::from_le_bytes([header[2], header[3]]);
        let body_len = size.saturating_sub(2);
        let body = if body_len > 0 { self.stream.read_exact(body_len).await.map_err(WorldError::Io)? } else { Vec::new() };
        Ok(Packet::with_data(opcode, body))
    }
}

pub struct WorldWriteHalfWasm {
    ws: web_sys::WebSocket,
    encrypt: Option<Rc4>,
}

impl WorldWriteHalfWasm {
    pub fn send(&mut self, opcode: u16, payload: &[u8]) -> Result<(), WorldError> {
        let mut framed = frame_header(opcode, payload.len(), self.encrypt.as_mut());
        framed.extend_from_slice(payload);
        self.ws.send_with_u8_array(&framed).map_err(|e| WorldError::Io(format!("{e:?}")))
    }
}

pub struct PendingWorldSessionWasm {
    socket: WorldSocketWasm,
    pub characters: Vec<CharacterSummary>,
}

impl PendingWorldSessionWasm {
    /// Pendant async de `PendingWorldSession::create_character` (TSK-144,
    /// natif) -- même paire CMSG_CHAR_CREATE/SMSG_CHAR_CREATE, `.await` sur
    /// la lecture au lieu de bloquer. Ne met pas à jour `characters` --
    /// appeler `refresh_char_enum` après un `Success` (TSK-146).
    pub async fn create_character(&mut self, req: &CharCreateRequest) -> Result<CharCreateResult, WorldError> {
        let payload = build_char_create(req);
        self.socket.send(opcodes::CMSG_CHAR_CREATE, &payload)?;
        let mut response = recv_skipping(&mut self.socket, opcodes::SMSG_CHAR_CREATE).await?;
        Ok(CharCreateResult::from_code(response.read_u8()))
    }

    /// TSK-1202 : pendants async de `PendingWorldSession::delete_character`, `rename_character`,
    /// `customize_character` et `change_faction_or_race` (memes paquets, memes lectures).
    pub async fn delete_character(&mut self, guid: u64) -> Result<CharDeleteResult, WorldError> {
        self.socket.send(opcodes::CMSG_CHAR_DELETE, &build_char_delete(guid))?;
        let mut response = recv_skipping(&mut self.socket, opcodes::SMSG_CHAR_DELETE).await?;
        Ok(CharDeleteResult::from_code(response.read_u8()))
    }

    pub async fn rename_character(&mut self, guid: u64, nom: &str) -> Result<EvenementPersonnage, WorldError> {
        self.service(personnage::build_char_rename(guid, nom), opcodes::SMSG_CHAR_RENAME, "SMSG_CHAR_RENAME").await
    }

    pub async fn customize_character(&mut self, guid: u64, nom: &str, apparence: &Apparence) -> Result<EvenementPersonnage, WorldError> {
        self.service(personnage::build_char_customize(guid, nom, apparence), opcodes::SMSG_CHAR_CUSTOMIZE, "SMSG_CHAR_CUSTOMIZE").await
    }

    pub async fn change_faction_or_race(&mut self, faction: bool, guid: u64, nom: &str, apparence: &Apparence, race: u8) -> Result<EvenementPersonnage, WorldError> {
        let p = personnage::build_char_faction_or_race_change(faction, guid, nom, apparence, race);
        self.service(p, opcodes::SMSG_CHAR_FACTION_CHANGE, "SMSG_CHAR_FACTION_CHANGE").await
    }

    async fn service(&mut self, p: Packet, reponse: u16, nom: &'static str) -> Result<EvenementPersonnage, WorldError> {
        self.socket.send(p.opcode, &p.data)?;
        let r = recv_skipping(&mut self.socket, reponse).await?;
        personnage::parse_personnage(r.opcode, r).ok_or(WorldError::Truncated(nom))
    }

    /// Pendant async de `PendingWorldSession::refresh_char_enum`.
    pub async fn refresh_char_enum(&mut self) -> Result<(), WorldError> {
        self.socket.send(opcodes::CMSG_CHAR_ENUM, &[])?;
        let char_enum = recv_skipping(&mut self.socket, opcodes::SMSG_CHAR_ENUM).await?;
        self.characters = parse_char_enum(char_enum);
        Ok(())
    }
}

pub struct WorldSessionWasm {
    socket: WorldSocketWasm,
    pub player_guid: u64,
    pub entry: WorldEntryPoint,
    pub characters: Vec<CharacterSummary>,
    pub pending: Vec<Packet>,
}

impl WorldSessionWasm {
    pub fn split(self) -> (WorldReadHalfWasm, WorldWriteHalfWasm) {
        self.socket.split()
    }
}

/// Pendant async de `socket::connect_and_enum` -- mêmes opcodes/ordre,
/// mêmes fonctions pures de parsing/construction, uniquement `.await` sur
/// chaque lecture au lieu de bloquer le thread (indisponible en wasm32).
pub async fn connect_and_enum_wasm(
    relay_url: &str,
    account_name: &str,
    session_key: &[u8],
    realm_id: u32,
) -> Result<PendingWorldSessionWasm, WorldError> {
    const BUILD: u32 = 12340;

    let mut socket = WorldSocketWasm::connect(relay_url).await?;

    let challenge = socket.recv().await?;
    if challenge.opcode != opcodes::SMSG_AUTH_CHALLENGE {
        return Err(WorldError::UnexpectedOpcode(challenge.opcode));
    }
    let (client_seed, server_seed) = parse_auth_challenge(challenge);

    let auth_session = build_auth_session(BUILD, account_name, client_seed, session_key, server_seed, realm_id);
    socket.send(opcodes::CMSG_AUTH_SESSION, &auth_session)?;
    socket.enable_encryption(session_key);

    // TSK-760 : AUTH_WAIT_QUEUE (file de connexion) puis AUTH_OK une fois la file écoulée.
    loop {
        let mut response = recv_skipping(&mut socket, opcodes::SMSG_AUTH_RESPONSE).await?;
        match super::messages_p0::parse_auth_response(&mut response) {
            Some(super::messages_p0::AuthResponse::Ok) => break,
            Some(super::messages_p0::AuthResponse::WaitQueue { .. }) => {}
            Some(super::messages_p0::AuthResponse::Refuse(code)) => return Err(WorldError::AuthFailed(code)),
            None => return Err(WorldError::Truncated("SMSG_AUTH_RESPONSE")),
        }
    }

    socket.send(opcodes::CMSG_CHAR_ENUM, &[])?;
    let char_enum = recv_skipping(&mut socket, opcodes::SMSG_CHAR_ENUM).await?;
    // TSK-1202 : un compte sans personnage passe, comme sur le bureau (creation depuis l'ecran de selection).
    let characters = parse_char_enum(char_enum);

    Ok(PendingWorldSessionWasm { socket, characters })
}

/// Pendant async de `socket::finish_login`.
pub async fn finish_login_wasm(pending: PendingWorldSessionWasm, chosen_guid: u64) -> Result<WorldSessionWasm, WorldError> {
    let PendingWorldSessionWasm { mut socket, characters } = pending;
    let chosen = characters.iter().find(|c| c.guid == chosen_guid).cloned().ok_or(WorldError::NoCharacters)?;

    let mut login_payload = Vec::with_capacity(8);
    login_payload.extend_from_slice(&chosen.guid.to_le_bytes());
    socket.send(opcodes::CMSG_PLAYER_LOGIN, &login_payload)?;

    let mut pending_packets = Vec::new();
    let verify = recv_skipping_collecting(&mut socket, opcodes::SMSG_LOGIN_VERIFY_WORLD, &mut pending_packets).await?;
    let entry = parse_login_verify_world(verify)?;

    Ok(WorldSessionWasm { socket, player_guid: chosen.guid, entry, characters, pending: pending_packets })
}

async fn recv_skipping(socket: &mut WorldSocketWasm, wanted: u16) -> Result<Packet, WorldError> {
    let mut ignored = Vec::new();
    recv_skipping_collecting(socket, wanted, &mut ignored).await
}

async fn recv_skipping_collecting(socket: &mut WorldSocketWasm, wanted: u16, collected: &mut Vec<Packet>) -> Result<Packet, WorldError> {
    loop {
        let packet = socket.recv().await?;
        if packet.opcode == wanted {
            return Ok(packet);
        }
        collected.push(packet);
    }
}
