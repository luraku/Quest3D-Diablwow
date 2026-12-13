// QN-2 (auth socket, phase non chiffrée) + QN-5 (realm list). TSK-1451 : formats d'après le serveur
// d'authentification d'AzerothCore (`src/server/apps/authserver/Server/AuthSession.cpp`). Flux synchrone/bloquant sur
// `std::net::TcpStream` (choix tranché ici pour ce premier increment --
// cf. QUEST3D_NETWORK_PLAN.md qui laissait le choix bloquant/tokio ouvert ;
// un probe de test n'a pas besoin d'async, à revisiter si QN-9 branche ça
// sur la boucle Bevy).

use std::io::{Read, Write};
use std::net::TcpStream;
use quest3d_plateforme::time::Duration;

use super::srp6::Srp6Client;
use crate::packet::Packet;

pub(crate) const OP_LOGON_CHALLENGE: u8 = 0x00;
pub(crate) const OP_LOGON_PROOF: u8 = 0x01;
pub(crate) const OP_REALM_LIST: u8 = 0x10;

/// Version annoncée au serveur d'authentification : 3.3.5a, build 12340, protocole 8 (ce qu'attendent les
/// serveurs WotLK, quel que soit le système du client).
pub struct ClientInfo {
    pub major: u8,
    pub minor: u8,
    pub patch: u8,
    pub build: u16,
    pub protocol_version: u8,
}

impl Default for ClientInfo {
    fn default() -> Self {
        Self { major: 3, minor: 3, patch: 5, build: 12340, protocol_version: 8 }
    }
}

#[derive(Debug, Clone)]
pub struct Realm {
    pub icon: u8,
    pub lock: u8,
    pub flags: u8,
    pub name: String,
    pub address: String,
    pub population: f32,
    pub characters: u8,
    pub timezone: u8,
    pub id: u8,
}

#[derive(Debug)]
pub enum AuthError {
    Io(String),
    UnexpectedOpcode(u8),
    LogonChallengeFailed(u8),
    LogonProofFailed(u8),
    SecurityExtensionUnsupported(u8),
    ServerProofInvalid,
}

impl std::fmt::Display for AuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AuthError::Io(e) => write!(f, "erreur réseau: {e}"),
            AuthError::UnexpectedOpcode(op) => write!(f, "opcode inattendu: 0x{op:02X}"),
            AuthError::LogonChallengeFailed(code) => write!(f, "LOGON_CHALLENGE refusé (code 0x{code:02X})"),
            AuthError::LogonProofFailed(code) => write!(f, "LOGON_PROOF refusé (code 0x{code:02X})"),
            AuthError::SecurityExtensionUnsupported(flags) => write!(f, "extension de sécurité non supportée (PIN/matrix/authenticator, flags=0x{flags:02X})"),
            AuthError::ServerProofInvalid => write!(f, "preuve serveur (M2) invalide -- login incorrect ou protocole incompatible"),
        }
    }
}

impl From<std::io::Error> for AuthError {
    fn from(e: std::io::Error) -> Self {
        AuthError::Io(e.to_string())
    }
}

/// Champ de quatre caractères de `LOGON_CHALLENGE` : AzerothCore le lit dans un `uint8[4]` qu'il retourne avant
/// de s'en servir (`AuthSession::HandleLogonChallenge` : « its byte order is reversed », `std::reverse` sur `os`) ; le client écrit donc
/// le texte à l'envers, complété de zéros (« WoW » : 'W', 'o', 'W', 0).
fn write_fourcc(packet: &mut Packet, value: &str) {
    let mut champ = [0u8; 4];
    for (case, octet) in champ.iter_mut().zip(value.bytes().take(4).collect::<Vec<_>>().into_iter().rev()) {
        *case = octet;
    }
    packet.write_bytes(&champ);
}

/// `LOGON_CHALLENGE`, dans la forme `sAuthLogonChallenge_C` d'AzerothCore (`AuthSession.cpp`) : commande,
/// version du protocole, taille de la suite (`u16`), jeu, version (3 `u8`), build (`u16`), plateforme, système,
/// langue (4 octets chacun), décalage horaire, adresse IP (`u32`), longueur puis texte du compte (majuscules).
pub(crate) fn build_logon_challenge(account: &str, info: &ClientInfo) -> Vec<u8> {
    let compte = account.to_uppercase();
    // Suite après les 4 octets d'en-tête : 4 + 3 + 2 + 3 × 4 + 4 + 4 + 1 = 30 octets, plus le compte.
    let taille = 30 + compte.len() as u16;
    let mut p = Packet::new(0);
    p.write_u8(OP_LOGON_CHALLENGE);
    p.write_u8(info.protocol_version);
    p.write_u16(taille);
    write_fourcc(&mut p, "WoW");
    for v in [info.major, info.minor, info.patch] {
        p.write_u8(v);
    }
    p.write_u16(info.build);
    for champ in ["x86", "Win", "enUS"] {
        write_fourcc(&mut p, champ);
    }
    p.write_u32(0); // decalage horaire
    p.write_u32(0); // adresse IP (le serveur prend celle de la connexion)
    p.write_u8(compte.len() as u8);
    p.write_bytes(compte.as_bytes());
    p.data
}

pub(crate) struct LogonChallengeResponse {
    pub(crate) b: Vec<u8>,
    pub(crate) g: Vec<u8>,
    pub(crate) n: Vec<u8>,
    pub(crate) salt: Vec<u8>,
    pub(crate) security_flags: u8,
}

/// Suite d'une réponse `LOGON_CHALLENGE` réussie (les trois premiers octets sont lus par l'appelant, qui doit
/// connaître le résultat avant de savoir si une suite vient) : B (32 octets), g et N précédés de leur longueur,
/// sel (32), sel de contrôle de version (16), drapeaux de sécurité (AzerothCore `HandleLogonChallenge`).
fn read_logon_challenge_tail(stream: &mut TcpStream) -> Result<LogonChallengeResponse, AuthError> {
    let b = read_exact_vec(stream, 32)?;
    let g = { let n = read_exact_vec(stream, 1)?[0] as usize; read_exact_vec(stream, n)? };
    let n = { let t = read_exact_vec(stream, 1)?[0] as usize; read_exact_vec(stream, t)? };
    let salt = read_exact_vec(stream, 32)?;
    read_exact_vec(stream, 16)?;
    let security_flags = read_exact_vec(stream, 1)?[0];
    Ok(LogonChallengeResponse { b, g, n, salt, security_flags })
}

/// `LOGON_PROOF` (`sAuthLogonProof_C` d'AzerothCore) : commande, A (32), M1 (20), empreinte des fichiers (20 octets
/// nuls : AzerothCore ne la vérifie pas sans fichiers de contrôle), nombre de clés et drapeaux de sécurité à 0.
pub(crate) fn build_logon_proof(a: &[u8; 32], m1: &[u8; 20]) -> Vec<u8> {
    let mut p = Packet::new(0);
    p.write_u8(OP_LOGON_PROOF);
    p.write_bytes(a);
    p.write_bytes(m1);
    p.write_bytes(&[0; 20]);
    p.write_bytes(&[0, 0]);
    p.data
}

/// `REALM_LIST` : commande et un `u32` que le serveur ignore.
pub(crate) fn build_realm_list_request() -> Vec<u8> {
    let mut p = Packet::new(0);
    p.write_u8(OP_REALM_LIST);
    p.write_u32(0);
    p.data
}

/// Réponse `REALM_LIST` sans sa commande (AzerothCore `HandleRealmList`) : `u16` taille, `u32` 0, `u16` nombre de
/// royaumes, puis pour chacun type, verrou, drapeaux (`u8`), nom, adresse, population (`f32`), personnages,
/// fuseau, identifiant (`u8`), et la version (3 `u8` et un `u16`) si le drapeau `SPECIFYBUILD` (0x04) est posé.
pub(crate) fn parse_realm_list_response(data: Vec<u8>) -> Vec<Realm> {
    const PRECISE_LA_VERSION: u8 = 0x04;
    let mut p = Packet::with_data(0, data);
    p.read_u16();
    p.read_u32();
    let nombre = p.read_u16();
    (0..nombre)
        .map(|_| {
            let (icon, lock, flags) = (p.read_u8(), p.read_u8(), p.read_u8());
            let (name, address) = (p.read_string(), p.read_string());
            let population = p.read_f32();
            let (characters, timezone, id) = (p.read_u8(), p.read_u8(), p.read_u8());
            if flags & PRECISE_LA_VERSION != 0 {
                p.read_bytes(5);
            }
            Realm { icon, lock, flags, name, address, population, characters, timezone, id }
        })
        .collect()
}

/// Lit `n` octets de la connexion d'authentification : ses réponses n'ont pas toutes une longueur en tête, chaque
/// étape lit donc la forme qu'elle attend.
fn read_exact_vec(stream: &mut TcpStream, n: usize) -> Result<Vec<u8>, AuthError> {
    let mut buf = vec![0u8; n];
    stream.read_exact(&mut buf)?;
    Ok(buf)
}

/// Result of a successful auth handshake: the 40-byte session key (needed
/// for RC4 world-socket header encryption, not yet wired up) and the realm
/// list.
pub struct AuthSession {
    pub session_key: Vec<u8>,
    pub realms: Vec<Realm>,
}

/// Échange complet LOGON_CHALLENGE -> LOGON_PROOF -> REALM_LIST, bloquant, dans l'ordre où AzerothCore
/// (`AuthSession`) répond ; sans code PIN, matrice ni authentificateur (drapeaux de sécurité refusés).
pub fn authenticate(host: &str, port: u16, username: &str, password: &str) -> Result<AuthSession, AuthError> {
    let mut stream = TcpStream::connect((host, port))?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_nodelay(true)?;

    let info = ClientInfo::default();
    stream.write_all(&build_logon_challenge(username, &info))?;

    // LOGON_CHALLENGE response: opcode(1) + reserved(1) + result(1), then
    // (if result==0) the variable-length challenge payload.
    let mut head = [0u8; 3];
    stream.read_exact(&mut head)?;
    if head[0] != OP_LOGON_CHALLENGE {
        return Err(AuthError::UnexpectedOpcode(head[0]));
    }
    if head[2] != 0 {
        return Err(AuthError::LogonChallengeFailed(head[2]));
    }
    let challenge = read_logon_challenge_tail(&mut stream)?;

    if challenge.security_flags != 0 {
        // PIN/matrix/authenticator extensions -- not needed against a bare
        // AzerothCore account, and not implemented here.
        return Err(AuthError::SecurityExtensionUnsupported(challenge.security_flags));
    }

    let srp = Srp6Client::new(username, password, &challenge.b, &challenge.g, &challenge.n, &challenge.salt);
    stream.write_all(&build_logon_proof(&srp.a_public(), &srp.m1()))?;

    let mut proof_head = [0u8; 2];
    stream.read_exact(&mut proof_head)?;
    if proof_head[0] != OP_LOGON_PROOF {
        return Err(AuthError::UnexpectedOpcode(proof_head[0]));
    }
    if proof_head[1] != 0 {
        return Err(AuthError::LogonProofFailed(proof_head[1]));
    }
    let m2 = read_exact_vec(&mut stream, 20)?;
    if !srp.verify_server_proof(&m2) {
        return Err(AuthError::ServerProofInvalid);
    }
    // Trailing account flags(4)/survey id(4)/unknown flags(2) -- not needed.
    let _ = read_exact_vec(&mut stream, 10);

    stream.write_all(&build_realm_list_request())?;
    let mut rl_head = [0u8; 3];
    stream.read_exact(&mut rl_head)?;
    if rl_head[0] != OP_REALM_LIST {
        return Err(AuthError::UnexpectedOpcode(rl_head[0]));
    }
    let packet_size = u16::from_le_bytes([rl_head[1], rl_head[2]]);
    let body = read_exact_vec(&mut stream, packet_size as usize)?;
    let mut full_rl = rl_head[1..].to_vec();
    full_rl.extend(body);
    let realms = parse_realm_list_response(full_rl);

    Ok(AuthSession { session_key: srp.session_key.clone(), realms })
}
