// QN-2 -- WorldSocket : TCP bloquant + chiffrement RC4 des en-têtes
// post-authentification, + assez de la suite du handshake (CMSG_AUTH_SESSION
// / SMSG_AUTH_RESPONSE / CMSG_CHAR_ENUM / CMSG_PLAYER_LOGIN /
// SMSG_LOGIN_VERIFY_WORLD) pour arriver "in world" -- prérequis dur pour
// QN-6/QN-7/QN-8 (rien à dispatcher/parser tant qu'on n'a pas de connexion
// monde authentifiée). TSK-1451 : formats d'après AzerothCore (`WorldSocket::HandleAuthSession`,
// `WorldSocket::SendAuthChallenge`, `AuthCrypt`, `Player::BuildEnumData`) -- même flux bloquant que
// `net/auth/handler.rs` (pas de tokio ici non plus, cf. sa note de tête).

use std::io::{self, Read, Write};
use std::net::TcpStream;
use quest3d_plateforme::time::Duration;

use sha1::{Digest, Sha1};

use super::opcodes;
use crate::packet::Packet;

fn sha1(data: &[u8]) -> [u8; 20] {
    let mut hasher = Sha1::new();
    hasher.update(data);
    hasher.finalize().into()
}

/// HMAC-SHA1 (RFC 2104) : H((K xor opad) | H((K xor ipad) | message)), blocs de 64 octets ; une clé plus longue
/// qu'un bloc est d'abord hachée. Écrit ici pour l'unique usage de la dérivation des clés RC4 du monde.
pub fn hmac_sha1(key: &[u8], message: &[u8]) -> [u8; 20] {
    const BLOC: usize = 64;
    let mut cle = [0u8; BLOC];
    if key.len() > BLOC {
        cle[..20].copy_from_slice(&sha1(key));
    } else {
        cle[..key.len()].copy_from_slice(key);
    }
    let masquee = |masque: u8| -> Vec<u8> { cle.iter().map(|o| o ^ masque).collect() };
    let interne = sha1(&[masquee(0x36), message.to_vec()].concat());
    sha1(&[masquee(0x5c), interne.to_vec()].concat())
}

/// RC4 (ARC4) : préparation de la table par la clé, puis flux d'octets combiné par ou exclusif. Le monde WotLK
/// jette les 1024 premiers octets du flux (« ARC4-drop1024 », AzerothCore `AuthCrypt::Init`).
pub struct Rc4 {
    table: [u8; 256],
    i: u8,
    j: u8,
}

impl Rc4 {
    pub fn new(key: &[u8]) -> Self {
        let mut table: [u8; 256] = std::array::from_fn(|n| n as u8);
        let mut j = 0u8;
        for n in 0..256 {
            j = j.wrapping_add(table[n]).wrapping_add(key[n % key.len()]);
            table.swap(n, j as usize);
        }
        let mut flux = Self { table, i: 0, j: 0 };
        flux.process(&mut [0u8; 1024]);
        flux
    }

    /// Chiffre ou déchiffre `data` sur place (même opération dans les deux sens).
    pub fn process(&mut self, data: &mut [u8]) {
        for octet in data {
            self.i = self.i.wrapping_add(1);
            self.j = self.j.wrapping_add(self.table[self.i as usize]);
            self.table.swap(self.i as usize, self.j as usize);
            let rang = self.table[self.i as usize].wrapping_add(self.table[self.j as usize]);
            *octet ^= self.table[rang as usize];
        }
    }
}

/// Clés HMAC fixes du client 3.3.5a pour dériver les clés RC4 des en-têtes (AzerothCore `AuthCrypt::Init` :
/// `ServerDecryptionKey`, qui déchiffre ce que le client chiffre, et `ServerEncryptionKey`).
pub const ENCRYPT_KEY: [u8; 16] = [
    0xC2, 0xB3, 0x72, 0x3C, 0xC6, 0xAE, 0xD9, 0xB5, 0x34, 0x3C, 0x53, 0xEE, 0x2F, 0x43, 0x67, 0xCE,
];
pub const DECRYPT_KEY: [u8; 16] = [
    0xCC, 0x98, 0xAE, 0x04, 0xE8, 0x97, 0xEA, 0xCA, 0x12, 0xDD, 0xC0, 0x93, 0x42, 0x91, 0x53, 0x57,
];

#[derive(Debug)]
pub enum WorldError {
    Io(String),
    UnexpectedOpcode(u16),
    AuthFailed(u8),
    NoCharacters,
    Truncated(&'static str),
    /// TSK-990 suite : `SMSG_CHARACTER_LOGIN_FAILED` pendant l'entree en jeu (code du serveur).
    LoginRefuse(u8),
}

impl std::fmt::Display for WorldError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WorldError::Io(e) => write!(f, "erreur réseau : {e}"),
            WorldError::UnexpectedOpcode(op) => write!(f, "opcode inattendu : 0x{op:04X}"),
            WorldError::AuthFailed(code) => write!(f, "CMSG_AUTH_SESSION refusé (code 0x{code:02X})"),
            WorldError::NoCharacters => write!(f, "aucun personnage sur ce compte pour ce royaume"),
            WorldError::Truncated(what) => write!(f, "paquet tronqué : {what}"),
            WorldError::LoginRefuse(code) => write!(f, "entrée en jeu refusée (code 0x{code:02X})"),
        }
    }
}

impl From<io::Error> for WorldError {
    fn from(e: io::Error) -> Self {
        WorldError::Io(e.to_string())
    }
}

/// Personnage tel que renvoyé par SMSG_CHAR_ENUM -- affiché sur l'écran de
/// sélection (`connection.rs`) pour choisir qui faire entrer en jeu.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CharacterSummary {
    pub guid: u64,
    pub name: String,
    /// TSK-124 -- `Race.dbc` id (1=Human, 2=Orc, 3=Dwarf, 4=NightElf,
    /// 5=Undead, 6=Tauren, 7=Gnome, 8=Troll, 10=BloodElf, 11=Draenei).
    pub race: u8,
    pub class: u8,
    /// 0=Male, 1=Female.
    pub gender: u8,
    pub skin: u8,
    pub face: u8,
    pub hair_style: u8,
    pub hair_color: u8,
    pub facial_hair: u8,
    pub level: u8,
    pub map_id: u32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub equipment: [(u32, u8); 23],
    /// TSK-998 : drapeaux du personnage (0x4000 : a renommer) et services payants disponibles
    /// (1 apparence, 0x10000 faction, 0x100000 race).
    pub flags: u32,
    pub customization: u32,
}

/// Position/carte reçues via SMSG_LOGIN_VERIFY_WORLD -- le serveur peut
/// corriger la position envoyée par SMSG_CHAR_ENUM (téléportation en
/// attente, hearthstone, etc.).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WorldEntryPoint {
    pub map_id: u32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub orientation: f32,
}

/// Socket bas niveau : trame CMSG/SMSG + chiffrement RC4 des en-têtes
/// uniquement (les corps de paquet ne sont jamais chiffrés côté WotLK).
pub struct WorldSocket {
    stream: TcpStream,
    encrypt: Option<Rc4>,
    decrypt: Option<Rc4>,
}

impl WorldSocket {
    fn connect(host: &str, port: u16) -> Result<Self, WorldError> {
        let stream = TcpStream::connect((host, port))?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        stream.set_nodelay(true)?;
        Ok(Self { stream, encrypt: None, decrypt: None })
    }

    /// Clés RC4 = `HMAC_SHA1(ENCRYPT_KEY | DECRYPT_KEY, K)`, flux amputé de 1024 octets (AzerothCore `AuthCrypt::Init`).
    fn enable_encryption(&mut self, session_key: &[u8]) {
        let encrypt_hash = hmac_sha1(&ENCRYPT_KEY, session_key);
        let decrypt_hash = hmac_sha1(&DECRYPT_KEY, session_key);
        self.encrypt = Some(Rc4::new(&encrypt_hash));
        self.decrypt = Some(Rc4::new(&decrypt_hash));
    }

    /// Écrit une trame CMSG complète : en-tête 6 octets (taille BE sur 2
    /// octets = payload+4, puis opcode LE sur 4 octets -- 2 seulement
    /// utilisés, les 2 poids forts sont toujours nuls), en-tête chiffré si
    /// le RC4 est actif, corps toujours en clair.
    fn send(&mut self, opcode: u16, payload: &[u8]) -> Result<(), WorldError> {
        let size_field = (payload.len() as u16).wrapping_add(4);
        let mut header = vec![
            (size_field >> 8) as u8,
            size_field as u8,
            opcode as u8,
            (opcode >> 8) as u8,
            0,
            0,
        ];
        if let Some(rc4) = self.encrypt.as_mut() {
            rc4.process(&mut header);
        }
        self.stream.write_all(&header)?;
        self.stream.write_all(payload)?;
        Ok(())
    }

    /// Lit une trame SMSG complète : en-tête (`lire_en_tete`), déchiffré si le RC4 est actif,
    /// puis le corps (toujours en clair).
    fn recv(&mut self) -> Result<Packet, WorldError> {
        recevoir_une_trame(&mut self.stream, self.decrypt.as_mut())
    }

    /// Sépare le socket en une moitié lecture et une moitié écriture,
    /// chacune sur son propre clone du `TcpStream` avec son propre RC4 (les
    /// deux sens de chiffrement sont indépendants) -- permet à `dispatch.rs`
    /// (QN-6) de faire tourner un thread de lecture bloquante et un thread
    /// d'écriture bloquante séparément, sans avoir à interleaver les deux
    /// sur un seul socket.
    fn split(self) -> Result<(WorldReadHalf, WorldWriteHalf), WorldError> {
        let read_stream = self.stream.try_clone()?;
        let write_stream = self.stream;
        Ok((
            WorldReadHalf { stream: read_stream, decrypt: self.decrypt },
            WorldWriteHalf { stream: write_stream, encrypt: self.encrypt },
        ))
    }
}

pub struct WorldReadHalf {
    stream: TcpStream,
    decrypt: Option<Rc4>,
}

impl WorldReadHalf {
    pub fn recv(&mut self) -> Result<Packet, WorldError> {
        let p = recevoir_une_trame(&mut self.stream, self.decrypt.as_mut())?;
        super::replay::noter(super::replay::RECU, p.opcode, &p.data);
        Ok(p)
    }
}

/// TSK-918 : en-tête SMSG 3.3.5a. Taille big-endian (opcode compris) sur 2 octets, puis opcode
/// little-endian sur 2 octets ; quand le bit 0x80 du premier octet est posé (paquet de plus de
/// 0x7FFF octets : gros `SMSG_UPDATE_OBJECT`, hauts faits, enchères), la taille tient sur 3 octets
/// et l'en-tête en fait 5 (`ServerPktHeader` d'AzerothCore). Le serveur chiffre l'en-tête entier
/// avec le même flux RC4 : on déchiffre les 4 premiers octets, puis le cinquième dans la foulée.
/// Sans ce cas, un seul gros paquet désynchronisait tout le flux.
fn lire_en_tete<R: Read>(stream: &mut R, mut rc4: Option<&mut Rc4>) -> io::Result<(usize, u16)> {
    let mut header = [0u8; 4];
    stream.read_exact(&mut header)?;
    if let Some(rc4) = rc4.as_deref_mut() {
        rc4.process(&mut header);
    }
    if header[0] & 0x80 != 0 {
        let mut cinquieme = [0u8; 1];
        stream.read_exact(&mut cinquieme)?;
        if let Some(rc4) = rc4 {
            rc4.process(&mut cinquieme);
        }
        let size = ((header[0] & 0x7F) as usize) << 16 | (header[1] as usize) << 8 | header[2] as usize;
        let opcode = u16::from_le_bytes([header[3], cinquieme[0]]);
        Ok((size, opcode))
    } else {
        let size = u16::from_be_bytes([header[0], header[1]]) as usize;
        let opcode = u16::from_le_bytes([header[2], header[3]]);
        Ok((size, opcode))
    }
}

/// En-tête puis corps d'une trame SMSG (le corps est toujours en clair).
fn recevoir_une_trame<R: Read>(stream: &mut R, rc4: Option<&mut Rc4>) -> Result<Packet, WorldError> {
    let (size, opcode) = lire_en_tete(stream, rc4)?;
    let body_len = size.saturating_sub(2);
    let mut body = vec![0u8; body_len];
    if body_len > 0 {
        stream.read_exact(&mut body)?;
    }
    Ok(Packet::with_data(opcode, body))
}

#[cfg(test)]
mod tests_en_tete {
    use super::*;
    use std::io::Cursor;

    fn en_tete_serveur(size: usize, opcode: u16) -> Vec<u8> {
        // Même construction que `ServerPktHeader` d'AzerothCore.
        let mut h = Vec::new();
        if size > 0x7FFF {
            h.push(0x80 | ((size >> 16) & 0xFF) as u8);
        }
        h.push(((size >> 8) & 0xFF) as u8);
        h.push((size & 0xFF) as u8);
        h.push((opcode & 0xFF) as u8);
        h.push((opcode >> 8) as u8);
        h
    }

    #[test]
    fn un_en_tete_classique_tient_sur_quatre_octets() {
        let mut flux = Cursor::new(en_tete_serveur(0x0102, 0x00A9));
        assert_eq!(lire_en_tete(&mut flux, None).unwrap(), (0x0102, 0x00A9));
        assert_eq!(flux.position(), 4);
    }

    #[test]
    fn un_gros_paquet_a_un_en_tete_de_cinq_octets() {
        let mut flux = Cursor::new(en_tete_serveur(0x012345, 0x00A9));
        assert_eq!(lire_en_tete(&mut flux, None).unwrap(), (0x012345, 0x00A9));
        assert_eq!(flux.position(), 5);
    }

    #[test]
    fn le_cinquieme_octet_est_dechiffre_dans_la_continuite_du_flux() {
        let cle = [7u8; 40];
        // Un gros paquet (corps de 0x8001 octets, en-tête de 5) suivi d'un petit (corps de 3,
        // en-tête de 4) : le flux RC4 doit rester synchronisé après l'en-tête de 5 octets.
        let (taille_1, taille_2) = (0x8003usize, 5usize);
        let mut en_clair = en_tete_serveur(taille_1, 0x1234);
        en_clair.extend(std::iter::repeat_n(0u8, taille_1 - 2));
        let debut_2 = en_clair.len();
        en_clair.extend(en_tete_serveur(taille_2, 0x00AA));
        en_clair.extend_from_slice(&[9, 9, 9]);
        let mut chiffre = en_clair.clone();
        let mut emetteur = Rc4::new(&cle);
        emetteur.process(&mut chiffre[..5]);
        emetteur.process(&mut chiffre[debut_2..debut_2 + 4]);
        let mut rc4 = Rc4::new(&cle);
        let mut flux = Cursor::new(chiffre);
        let premier = recevoir_une_trame(&mut flux, Some(&mut rc4)).unwrap();
        let second = recevoir_une_trame(&mut flux, Some(&mut rc4)).unwrap();
        assert_eq!((premier.opcode, premier.data.len()), (0x1234, taille_1 - 2));
        assert_eq!((second.opcode, second.data), (0x00AA, vec![9, 9, 9]));
    }
}

pub struct WorldWriteHalf {
    stream: TcpStream,
    encrypt: Option<Rc4>,
}

impl WorldWriteHalf {
    /// TSK-607 : ferme le socket dans les deux sens (fin de session voulue par le client).
    pub fn fermer(&mut self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }

    pub fn send(&mut self, opcode: u16, payload: &[u8]) -> Result<(), WorldError> {
        super::replay::noter(super::replay::ENVOYE, opcode, payload);
        let size_field = (payload.len() as u16).wrapping_add(4);
        let mut header = vec![
            (size_field >> 8) as u8,
            size_field as u8,
            opcode as u8,
            (opcode >> 8) as u8,
            0,
            0,
        ];
        if let Some(rc4) = self.encrypt.as_mut() {
            rc4.process(&mut header);
        }
        self.stream.write_all(&header)?;
        self.stream.write_all(payload)?;
        Ok(())
    }
}

/// Résultat de la connexion + login complet : le socket est laissé "in
/// world", prêt à recevoir des SMSG_UPDATE_OBJECT (QN-8) et à envoyer des
/// paquets de mouvement (QN-7).
pub struct WorldSession {
    pub socket: WorldSocket,
    pub player_guid: u64,
    pub entry: WorldEntryPoint,
    pub characters: Vec<CharacterSummary>,
    /// Paquets reçus (et ignorés à l'époque, faute de dispatch générique
    /// pendant le handshake) entre CMSG_PLAYER_LOGIN et
    /// SMSG_LOGIN_VERIFY_WORLD -- le serveur peut y glisser le
    /// SMSG_UPDATE_OBJECT de création du joueur lui-même *avant*
    /// LOGIN_VERIFY_WORLD ; `dispatch.rs` les rejoue dans le thread lecteur
    /// avant de passer en lecture bloquante normale, pour ne pas les perdre.
    pub pending: Vec<Packet>,
}

/// Handshake bloqué juste après SMSG_CHAR_ENUM -- la liste de personnages
/// est connue mais aucun n'est encore choisi. Voir `connect_and_enum`/
/// `finish_login` : le socket reste ouvert en clair-texte RC4 (déjà activé)
/// en attendant le choix fait sur l'écran de connexion (`connection.rs`).
pub struct PendingWorldSession {
    socket: WorldSocket,
    pub characters: Vec<CharacterSummary>,
}

impl PendingWorldSession {
    /// CMSG_CHAR_CREATE -> SMSG_CHAR_CREATE (TSK-144), même style bloquant
    /// que le reste du handshake. Ne met pas à jour `characters` -- appeler
    /// `refresh_char_enum` après un `CharCreateResult::Success` pour voir
    /// apparaître le nouveau personnage sur l'écran de sélection.
    pub fn create_character(&mut self, req: &CharCreateRequest) -> Result<CharCreateResult, WorldError> {
        let payload = build_char_create(req);
        self.socket.send(opcodes::CMSG_CHAR_CREATE, &payload)?;
        let mut response = recv_skipping(&mut self.socket, opcodes::SMSG_CHAR_CREATE)?;
        Ok(CharCreateResult::from_code(response.read_u8()))
    }

    /// CMSG_CHAR_DELETE -> SMSG_CHAR_DELETE (TSK-370), même style bloquant
    /// que `create_character` -- utilisé par le harnais E2E pour nettoyer
    /// les personnages éphémères en fin de run.
    pub fn delete_character(&mut self, guid: u64) -> Result<CharDeleteResult, WorldError> {
        let payload = build_char_delete(guid);
        self.socket.send(opcodes::CMSG_CHAR_DELETE, &payload)?;
        let mut response = recv_skipping(&mut self.socket, opcodes::SMSG_CHAR_DELETE)?;
        Ok(CharDeleteResult::from_code(response.read_u8()))
    }

    /// TSK-998 : `CMSG_CHAR_RENAME` -> `SMSG_CHAR_RENAME`, bloquant comme `create_character`.
    pub fn rename_character(&mut self, guid: u64, nom: &str) -> Result<super::personnage::EvenementPersonnage, WorldError> {
        let p = super::personnage::build_char_rename(guid, nom);
        self.socket.send(p.opcode, &p.data)?;
        let r = recv_skipping(&mut self.socket, opcodes::SMSG_CHAR_RENAME)?;
        super::personnage::parse_personnage(r.opcode, r).ok_or(WorldError::Truncated("SMSG_CHAR_RENAME"))
    }

    /// TSK-998 : `CMSG_CHAR_CUSTOMIZE` -> `SMSG_CHAR_CUSTOMIZE`.
    pub fn customize_character(&mut self, guid: u64, nom: &str, apparence: &super::personnage::Apparence) -> Result<super::personnage::EvenementPersonnage, WorldError> {
        let p = super::personnage::build_char_customize(guid, nom, apparence);
        self.socket.send(p.opcode, &p.data)?;
        let r = recv_skipping(&mut self.socket, opcodes::SMSG_CHAR_CUSTOMIZE)?;
        super::personnage::parse_personnage(r.opcode, r).ok_or(WorldError::Truncated("SMSG_CHAR_CUSTOMIZE"))
    }

    /// TSK-998 : `CMSG_CHAR_FACTION_CHANGE` ou `CMSG_CHAR_RACE_CHANGE` -> `SMSG_CHAR_FACTION_CHANGE`.
    pub fn change_faction_or_race(&mut self, faction: bool, guid: u64, nom: &str, apparence: &super::personnage::Apparence, race: u8) -> Result<super::personnage::EvenementPersonnage, WorldError> {
        let p = super::personnage::build_char_faction_or_race_change(faction, guid, nom, apparence, race);
        self.socket.send(p.opcode, &p.data)?;
        let r = recv_skipping(&mut self.socket, opcodes::SMSG_CHAR_FACTION_CHANGE)?;
        super::personnage::parse_personnage(r.opcode, r).ok_or(WorldError::Truncated("SMSG_CHAR_FACTION_CHANGE"))
    }

    /// Relance CMSG_CHAR_ENUM et remplace `characters` en place -- à
    /// appeler après une création réussie (ou une future suppression) pour
    /// re-synchroniser la liste sans reconnecter le socket.
    pub fn refresh_char_enum(&mut self) -> Result<(), WorldError> {
        self.socket.send(opcodes::CMSG_CHAR_ENUM, &[])?;
        let char_enum = recv_skipping(&mut self.socket, opcodes::SMSG_CHAR_ENUM)?;
        self.characters = parse_char_enum(char_enum);
        Ok(())
    }
}

/// Enchaîne le protocole depuis un socket TCP neuf jusqu'à la liste de
/// personnages : SMSG_AUTH_CHALLENGE -> CMSG_AUTH_SESSION -> SMSG_AUTH_RESPONSE
/// (active le RC4 juste après l'envoi de CMSG_AUTH_SESSION, comme wowee) ->
/// CMSG_CHAR_ENUM -> SMSG_CHAR_ENUM (les autres paquets reçus entre-temps
/// sont ignorés -- pas de dispatch générique à ce stade du handshake).
pub fn connect_and_enum(
    host: &str,
    port: u16,
    account_name: &str,
    session_key: &[u8],
    realm_id: u32,
) -> Result<PendingWorldSession, WorldError> {
    const BUILD: u32 = 12340;

    let mut socket = WorldSocket::connect(host, port)?;

    // SMSG_AUTH_CHALLENGE (non chiffré -- le RC4 n'est activé qu'après
    // l'envoi de CMSG_AUTH_SESSION).
    let challenge = socket.recv()?;
    if challenge.opcode != opcodes::SMSG_AUTH_CHALLENGE {
        return Err(WorldError::UnexpectedOpcode(challenge.opcode));
    }
    let (client_seed, server_seed) = parse_auth_challenge(challenge);

    let auth_session = build_auth_session(BUILD, account_name, client_seed, session_key, server_seed, realm_id);
    socket.send(opcodes::CMSG_AUTH_SESSION, &auth_session)?;
    socket.enable_encryption(session_key);

    // AzerothCore peut envoyer SMSG_WARDEN_DATA avant (ou entre) la
    // SMSG_AUTH_RESPONSE si l'anticheat Warden est activé côté serveur --
    // on l'ignore comme le reste des paquets annexes du handshake (voir
    // `recv_skipping`), Warden lui-même n'est pas géré par ce client.
    // TSK-760 : sous AC, un royaume plein répond AUTH_WAIT_QUEUE (position dans
    // la file) puis un second SMSG_AUTH_RESPONSE AUTH_OK une fois la file écoulée.
    loop {
        let mut response = recv_skipping(&mut socket, opcodes::SMSG_AUTH_RESPONSE)?;
        match super::messages_p0::parse_auth_response(&mut response) {
            Some(super::messages_p0::AuthResponse::Ok) => break,
            Some(super::messages_p0::AuthResponse::WaitQueue { position }) => {
                tracing::info!("SMSG_AUTH_RESPONSE : file de connexion, position {position}");
            }
            Some(super::messages_p0::AuthResponse::Refuse(code)) => return Err(WorldError::AuthFailed(code)),
            None => return Err(WorldError::Truncated("SMSG_AUTH_RESPONSE")),
        }
    }

    socket.send(opcodes::CMSG_CHAR_ENUM, &[])?;
    let char_enum = recv_skipping(&mut socket, opcodes::SMSG_CHAR_ENUM)?;
    // Un compte neuf n'a pas de personnage : le vrai client y ouvre l'ecran
    // de creation, il ne coupe pas la session. La couper interdisait aussi la
    // creation du personnage ephemere du harnais E2E sur un compte de QA
    // dedie, qui est vide par construction.
    Ok(PendingWorldSession { socket, characters: parse_char_enum(char_enum) })
}

/// Termine le login une fois le personnage choisi sur l'écran de connexion
/// (`connection.rs`) : CMSG_PLAYER_LOGIN avec le guid choisi ->
/// SMSG_LOGIN_VERIFY_WORLD -- c'est cette position renvoyée par le serveur
/// (pas une téléportation locale/`.tp`) qui sert ensuite à repositionner la
/// scène (`ServerLoginPos`, `net_movement.rs`).
pub fn finish_login(pending: PendingWorldSession, chosen_guid: u64) -> Result<WorldSession, WorldError> {
    let PendingWorldSession { mut socket, characters } = pending;
    let chosen = characters
        .iter()
        .find(|c| c.guid == chosen_guid)
        .cloned()
        .ok_or(WorldError::NoCharacters)?;

    let mut login_payload = Vec::with_capacity(8);
    login_payload.extend_from_slice(&chosen.guid.to_le_bytes());
    socket.send(opcodes::CMSG_PLAYER_LOGIN, &login_payload)?;

    // Le SMSG_UPDATE_OBJECT de création du joueur lui-même arrive souvent
    // *avant* SMSG_LOGIN_VERIFY_WORLD -- on garde tout ce qui est skip ici
    // pour le rejouer une fois "in world" (voir `WorldSession::pending`).
    let mut pending_packets = Vec::new();
    let verify = recv_skipping_collecting(&mut socket, opcodes::SMSG_LOGIN_VERIFY_WORLD, &mut pending_packets)?;
    if let Some(refus) = pending_packets.iter().find(|p| p.opcode == opcodes::SMSG_CHARACTER_LOGIN_FAILED) {
        return Err(WorldError::LoginRefuse(refus.data.first().copied().unwrap_or(0)));
    }
    let entry = parse_login_verify_world(verify)?;

    Ok(WorldSession { socket, player_guid: chosen.guid, entry, characters, pending: pending_packets })
}

/// Consomme et ignore les paquets reçus jusqu'à tomber sur `wanted` --
/// pendant le handshake, le serveur peut envoyer des paquets annexes
/// (temps, motd, tutoriaux...) avant celui qu'on attend ; aucun dispatch
/// générique n'existe encore à ce stade (c'est QN-6, branché seulement une
/// fois "in world").
fn recv_skipping(socket: &mut WorldSocket, wanted: u16) -> Result<Packet, WorldError> {
    let mut ignored = Vec::new();
    recv_skipping_collecting(socket, wanted, &mut ignored)
}

/// Comme `recv_skipping`, mais garde les paquets ignorés dans `collected`
/// plutôt que de les jeter -- voir `WorldSession::pending`.
fn recv_skipping_collecting(socket: &mut WorldSocket, wanted: u16, collected: &mut Vec<Packet>) -> Result<Packet, WorldError> {
    loop {
        let packet = socket.recv()?;
        if packet.opcode == wanted {
            return Ok(packet);
        }
        // TSK-990 suite : un refus d'entree en jeu n'est jamais suivi du paquet attendu.
        if wanted == opcodes::SMSG_LOGIN_VERIFY_WORLD && packet.opcode == opcodes::SMSG_CHARACTER_LOGIN_FAILED {
            return Err(WorldError::LoginRefuse(packet.data.first().copied().unwrap_or(0)));
        }
        collected.push(packet);
    }
}

/// `SMSG_AUTH_CHALLENGE` : graine du serveur, et graine du client à lui renvoyer.
///
/// AzerothCore (`WorldSocket::SendAuthChallenge`) écrit `u32` 1, la graine du serveur (4 octets), puis 32 octets
/// de graines de chiffrement que ce client n'utilise pas. Seule la graine du serveur entre dans la preuve de
/// `CMSG_AUTH_SESSION` ; la graine du client est libre (le serveur la reçoit et la hache, sans autre contrôle) :
/// une constante suffit.
pub(crate) fn parse_auth_challenge(mut packet: Packet) -> (u32, u32) {
    const GRAINE_DU_CLIENT: u32 = 0x1234_5678;
    if packet.data.len() >= 8 {
        packet.read_u32();
    }
    (GRAINE_DU_CLIENT, packet.read_u32())
}

/// Choix faits sur l'écran de création (TSK-145) -- valeurs `.dbc` brutes
/// (`ChrRaces`/`ChrClasses`), aucune validation côté client, le serveur
/// répond avec un `CharCreateResult`.
#[derive(Debug, Clone)]
pub struct CharCreateRequest {
    pub name: String,
    pub race: u8,
    pub class: u8,
    /// 0=Male, 1=Female.
    pub gender: u8,
    pub skin: u8,
    pub face: u8,
    pub hair_style: u8,
    pub hair_color: u8,
    pub facial_hair: u8,
}

/// Résultat de SMSG_CHAR_CREATE (1 octet) -- valeurs WotLK 3.3.5a vérifiées
/// dans wowee (`include/game/world_packets.hpp`, `CharCreateResult`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CharCreateResult {
    Success,
    NameInUse,
    Disabled,
    Failed,
    /// Code brut non mappé -- réponses rares (limite de compte, restriction
    /// race/classe, etc.), pas nécessaires pour TSK-145.
    Other(u8),
}

impl CharCreateResult {
    pub(crate) fn from_code(code: u8) -> Self {
        match code {
            0x2F => CharCreateResult::Success,
            0x31 => CharCreateResult::Failed,
            0x32 => CharCreateResult::NameInUse,
            0x33 => CharCreateResult::Disabled,
            other => CharCreateResult::Other(other),
        }
    }
}

/// CMSG_CHAR_CREATE (WotLK 3.3.5a) : nom + race/classe/genre/apparence,
/// outfitId toujours 0. Pas les 4 octets de padding ajoutés par wowee pour
/// Turtle WoW/1.12.1 -- notre cible est AzerothCore WotLK, format documenté
/// sans padding (`HandleCharCreateOpcode`).
pub(crate) fn build_char_create(req: &CharCreateRequest) -> Vec<u8> {
    let mut packet = Packet::new(opcodes::CMSG_CHAR_CREATE);
    packet.write_string(&req.name);
    packet.write_u8(req.race);
    packet.write_u8(req.class);
    packet.write_u8(req.gender);
    packet.write_u8(req.skin);
    packet.write_u8(req.face);
    packet.write_u8(req.hair_style);
    packet.write_u8(req.hair_color);
    packet.write_u8(req.facial_hair);
    packet.write_u8(0); // outfitId
    packet.data
}

/// Résultat de SMSG_CHAR_DELETE (1 octet) -- WoWee ne mappe pas de code
/// d'échec dédié, il teste juste `result == 0x00 || result == 0x47` pour le
/// succès (`game_handler_packets.cpp:158`), le reste étant un échec brut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CharDeleteResult {
    Success,
    /// Code brut d'échec (guid inconnu, personnage en jeu ailleurs, etc.) --
    /// pas de mapping fin nécessaire pour TSK-370.
    Failed(u8),
}

impl CharDeleteResult {
    pub(crate) fn from_code(code: u8) -> Self {
        match code {
            0x00 | 0x47 => CharDeleteResult::Success,
            other => CharDeleteResult::Failed(other),
        }
    }
}

/// CMSG_CHAR_DELETE (WotLK 3.3.5a) : guid u64 du personnage à supprimer,
/// aucun autre champ (vérifié dans wowee, `GameHandler::deleteCharacter`).
pub(crate) fn build_char_delete(guid: u64) -> Vec<u8> {
    let mut packet = Packet::new(opcodes::CMSG_CHAR_DELETE);
    packet.write_u64(guid);
    packet.data
}

/// `CMSG_AUTH_SESSION`, dans l'ordre que lit AzerothCore (`WorldSocket::HandleAuthSession`) : build, identifiant du
/// serveur de connexion, compte (chaîne), type de serveur de connexion, graine du client, région, groupe de
/// royaumes, royaume, réponse anti-DoS (`u64`), preuve SHA-1 (20 octets), puis les informations d'addons : taille
/// décompressée (`u32`) et flux zlib. Les champs que le serveur ignore valent 0 ; aucun addon n'est annoncé
/// (nombre d'addons et horodatage à 0).
pub(crate) fn build_auth_session(
    build: u32,
    account_name: &str,
    client_seed: u32,
    session_key: &[u8],
    server_seed: u32,
    realm_id: u32,
) -> Vec<u8> {
    let compte = account_name.to_uppercase();
    let preuve = compute_auth_hash(&compte, client_seed, server_seed, session_key);
    let addons = [0u8; 8];

    let mut packet = Packet::new(opcodes::CMSG_AUTH_SESSION);
    packet.write_u32(build);
    packet.write_u32(0);
    packet.write_string(&compte);
    packet.write_u32(0);
    packet.write_u32(client_seed);
    packet.write_u32(0);
    packet.write_u32(0);
    packet.write_u32(realm_id);
    packet.write_u64(0);
    packet.write_bytes(&preuve);
    packet.write_u32(addons.len() as u32);
    packet.write_bytes(&zlib_compress(&addons));
    packet.data
}

/// Preuve de `CMSG_AUTH_SESSION` : SHA-1 du compte, de quatre octets nuls, de la graine du client, de celle du
/// serveur (petit-boutistes) et de la clé de session K, dans l'ordre où AzerothCore la recalcule.
fn compute_auth_hash(account_name: &str, client_seed: u32, server_seed: u32, session_key: &[u8]) -> [u8; 20] {
    sha1(&[account_name.as_bytes(), &[0; 4], &client_seed.to_le_bytes(), &server_seed.to_le_bytes(), session_key].concat())
}

fn zlib_compress(data: &[u8]) -> Vec<u8> {
    use flate2::write::ZlibEncoder;
    use flate2::Compression;
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    let _ = encoder.write_all(data);
    encoder.finish().unwrap_or_default()
}

pub(super) fn zlib_decompress(data: &[u8], expected_size: usize) -> Option<Vec<u8>> {
    use flate2::read::ZlibDecoder;
    let mut decoder = ZlibDecoder::new(data);
    let mut out = Vec::with_capacity(expected_size);
    decoder.read_to_end(&mut out).ok()?;
    Some(out)
}

/// `SMSG_CHAR_ENUM` : `u8` nombre de personnages, puis pour chacun ce qu'écrit AzerothCore
/// (`Player::BuildEnumData`) : GUID (`u64`), nom, race, classe, sexe, peau, visage, coiffure, couleur des
/// cheveux, pilosité, niveau (`u8`), zone, carte (`u32`), position (3 `f32`), guilde, drapeaux, personnalisation
/// (`u32`), première connexion (`u8`), familier (affichage, niveau, famille : 3 `u32`), puis 23 emplacements
/// d'équipement (affichage `u32`, type d'inventaire `u8`, enchantement `u32`).
pub(crate) fn parse_char_enum(mut packet: Packet) -> Vec<CharacterSummary> {
    let nombre = packet.read_u8();
    let mut personnages = Vec::with_capacity(nombre as usize);
    while personnages.len() < nombre as usize && packet.has_data() {
        let guid = packet.read_u64();
        let name = packet.read_string();
        let [race, class, gender, skin, face, hair_style, hair_color, facial_hair, level] = std::array::from_fn(|_| packet.read_u8());
        packet.read_u32(); // zone
        let map_id = packet.read_u32();
        let [x, y, z] = std::array::from_fn(|_| packet.read_f32());
        packet.read_u32(); // guilde
        let flags = packet.read_u32();
        let customization = packet.read_u32();
        packet.read_u8(); // premiere connexion
        packet.read_bytes(3 * 4); // familier
        let equipment = std::array::from_fn(|_| {
            let affichage = packet.read_u32();
            let emplacement = packet.read_u8();
            packet.read_u32(); // enchantement
            (affichage, emplacement)
        });
        personnages.push(CharacterSummary {
            guid, name, race, class, gender, skin, face, hair_style, hair_color, facial_hair, level, map_id, x, y, z,
            equipment, flags, customization,
        });
    }
    personnages
}

pub(crate) fn parse_login_verify_world(mut packet: Packet) -> Result<WorldEntryPoint, WorldError> {
    if !packet.has_remaining(20) {
        return Err(WorldError::Truncated("SMSG_LOGIN_VERIFY_WORLD"));
    }
    let map_id = packet.read_u32();
    let x = packet.read_f32();
    let y = packet.read_f32();
    let z = packet.read_f32();
    let orientation = packet.read_f32();
    Ok(WorldEntryPoint { map_id, x, y, z, orientation })
}

impl WorldSession {
    /// Envoie un paquet CMSG déjà construit (opcode+payload) -- utilisé par
    /// `movement.rs` (QN-7) et par le futur QN-13 (gossip/quest giver).
    pub fn send(&mut self, opcode: u16, payload: &[u8]) -> Result<(), WorldError> {
        self.socket.send(opcode, payload)
    }

    pub fn recv(&mut self) -> Result<Packet, WorldError> {
        self.socket.recv()
    }

    /// Sépare la session en moitié lecture / moitié écriture -- voir
    /// `WorldSocket::split`.
    pub fn split(self) -> Result<(WorldReadHalf, WorldWriteHalf), WorldError> {
        self.socket.split()
    }
}
