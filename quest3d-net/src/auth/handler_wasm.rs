//! TSK-132 -- pendant asynchrone (WebSocket) de `handler::authenticate`
//! (natif, strictement inchangé -- ce fichier est `#[cfg(target_arch =
//! "wasm32")]` uniquement, jamais lié à Quest3D/Bevy, voir `auth/mod.rs`).
//! Réutilise exactement les mêmes fonctions pures de framing/parsing que
//! `handler.rs` (rendues `pub(crate)` en TSK-132, visibilité uniquement,
//! aucun comportement changé côté natif) et le même `Srp6Client` -- seule
//! la lecture/écriture d'octets change (`WsByteStream` au lieu de
//! `TcpStream` bloquant).

use super::srp6::Srp6Client;
use super::handler::{
    build_logon_challenge, build_logon_proof, build_realm_list_request, parse_realm_list_response,
    AuthError, AuthSession, ClientInfo, LogonChallengeResponse, Realm, OP_LOGON_CHALLENGE, OP_LOGON_PROOF,
    OP_REALM_LIST,
};
use crate::wasm_transport::WsByteStream;

async fn read_exact_vec(stream: &mut WsByteStream, n: usize) -> Result<Vec<u8>, AuthError> {
    stream.read_exact(n).await.map_err(AuthError::Io)
}

async fn read_logon_challenge_tail(stream: &mut WsByteStream) -> Result<LogonChallengeResponse, AuthError> {
    let b = read_exact_vec(stream, 32).await?;
    let g_len = read_exact_vec(stream, 1).await?[0] as usize;
    let g = read_exact_vec(stream, g_len).await?;
    let n_len = read_exact_vec(stream, 1).await?[0] as usize;
    let n = read_exact_vec(stream, n_len).await?;
    let salt = read_exact_vec(stream, 32).await?;
    let _checksum_salt = read_exact_vec(stream, 16).await?;
    let security_flags = read_exact_vec(stream, 1).await?[0];
    Ok(LogonChallengeResponse { b, g, n, salt, security_flags })
}

/// Pendant async de `handler::authenticate` -- mêmes opcodes/ordre, mêmes
/// fonctions pures de parsing/construction, uniquement `.await` sur chaque
/// lecture au lieu de bloquer le thread (indisponible en wasm32).
/// `relay_url` pointe vers le relai WebSocket<->TCP (TSK-127), paramétré
/// par `host`/`port` de l'auth server visé.
pub async fn authenticate_wasm(relay_url: &str, username: &str, password: &str) -> Result<AuthSession, AuthError> {
    let mut stream = WsByteStream::connect(relay_url).await.map_err(AuthError::Io)?;

    let info = ClientInfo::default();
    stream.write_all(&build_logon_challenge(username, &info)).map_err(AuthError::Io)?;

    let head = read_exact_vec(&mut stream, 3).await?;
    if head[0] != OP_LOGON_CHALLENGE {
        return Err(AuthError::UnexpectedOpcode(head[0]));
    }
    if head[2] != 0 {
        return Err(AuthError::LogonChallengeFailed(head[2]));
    }
    let challenge = read_logon_challenge_tail(&mut stream).await?;

    if challenge.security_flags != 0 {
        return Err(AuthError::SecurityExtensionUnsupported(challenge.security_flags));
    }

    let srp = Srp6Client::new(username, password, &challenge.b, &challenge.g, &challenge.n, &challenge.salt);
    stream.write_all(&build_logon_proof(&srp.a_public(), &srp.m1())).map_err(AuthError::Io)?;

    let proof_head = read_exact_vec(&mut stream, 2).await?;
    if proof_head[0] != OP_LOGON_PROOF {
        return Err(AuthError::UnexpectedOpcode(proof_head[0]));
    }
    if proof_head[1] != 0 {
        return Err(AuthError::LogonProofFailed(proof_head[1]));
    }
    let m2 = read_exact_vec(&mut stream, 20).await?;
    if !srp.verify_server_proof(&m2) {
        return Err(AuthError::ServerProofInvalid);
    }
    // Trailing account flags(4)/survey id(4)/unknown flags(2) -- not needed.
    let _ = read_exact_vec(&mut stream, 10).await;

    stream.write_all(&build_realm_list_request()).map_err(AuthError::Io)?;
    let rl_head = read_exact_vec(&mut stream, 3).await?;
    if rl_head[0] != OP_REALM_LIST {
        return Err(AuthError::UnexpectedOpcode(rl_head[0]));
    }
    let packet_size = u16::from_le_bytes([rl_head[1], rl_head[2]]);
    let body = read_exact_vec(&mut stream, packet_size as usize).await?;
    let mut full_rl = rl_head[1..].to_vec();
    full_rl.extend(body);
    let realms: Vec<Realm> = parse_realm_list_response(full_rl);

    Ok(AuthSession { session_key: srp.session_key.clone(), realms })
}
