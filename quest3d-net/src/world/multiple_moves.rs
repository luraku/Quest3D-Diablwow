// TSK-101 -- SMSG_MULTIPLE_MOVES (0x51E) / SMSG_COMPRESSED_MOVES (0x2FB) :
// conteneur qui regroupe plusieurs sous-paquets de mouvement en un seul
// envoi (optimisation serveur pour diffuser en rafale le mouvement de
// plusieurs mobs proches à la fois, plutôt qu'un SMSG_MONSTER_MOVE par mob).
// Root cause de TSK-100 (aucun lapin/loup/sanglier/PNJ visible malgré un
// serveur qui les fait bouger) : cet opcode était complètement absent de la
// table de dispatch, donc silencieusement ignoré.
//
// Format confirmé dans wowee (`src/game/movement_handler.cpp`,
// `MovementHandler::handleCompressedMoves`, utilisée pour les deux opcodes
// -- même wire format) :
// - wrapper zlib optionnel : si `data[4] == 0x78` et `data[5]` dans
//   `{0x01, 0x9C, 0xDA, 0x5E}` (signature zlib), les 4 premiers octets sont
//   `decompressedSize` (u32 LE) et le reste est le flux zlib à décompresser
//   (même fonction `zlib_decompress` déjà utilisée pour
//   SMSG_COMPRESSED_UPDATE_OBJECT). Sinon, les octets sont déjà en clair.
// - boucle de sous-paquets sur les octets (compressés ou non) :
//   - subSize (u8) -- 0 = fin de la liste.
//   - subOpcode (u16 LE).
//   - payload = subSize - 2 octets (le compte inclut les 2 octets d'opcode).
//   - fallback si cette interprétation déborde du buffer : retente avec
//     payloadLen = subSize (sans soustraire 2) -- certains coeurs ne
//     comptent que le payload dans subSize.
// - chaque sous-paquet reconstruit est dispatché comme un paquet normal :
//   SMSG_MONSTER_MOVE (`parse_monster_move`) et les MSG_MOVE_* "autres
//   joueurs" (`parse_incoming_movement`, même liste que
//   `dispatch::is_incoming_move_opcode`). SMSG_MONSTER_MOVE_TRANSPORT et
//   tout sous-opcode inconnu sont ignorés (pas de transport dans ce
//   viewer, cf. `dispatch.rs`) : seuls les 13 MSG_MOVE_* déjà gérés +
//   SMSG_MONSTER_MOVE sont portés ici (suffisant pour le symptôme observé
//   -- faune/PNJ au sol -- les 29 sous-opcodes wowee incluent des cas
//   natation/vol/root hors scope immédiat).

use crate::packet::Packet;

use super::dispatch::is_incoming_move_opcode;
use super::monster_move::parse_monster_move;
use super::opcodes::SMSG_MONSTER_MOVE;
use super::socket::zlib_decompress;
use super::update_object::{parse_incoming_movement, ObjectUpdate};

/// Découpe `data` en sous-paquets `(subOpcode, payload)`. `include_opcode`
/// sélectionne l'interprétation de `subSize` (avec ou sans les 2 octets
/// d'opcode inclus) -- retourne `None` si un sous-paquet réclame plus
/// d'octets qu'il n'en reste (interprétation invalide sur ce buffer).
fn split_sub_packets(data: &[u8], include_opcode: bool) -> Option<Vec<(u16, Vec<u8>)>> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < data.len() {
        let sub_size = data[pos] as usize;
        pos += 1;
        if sub_size == 0 {
            break;
        }
        let payload_len = if include_opcode { sub_size.checked_sub(2)? } else { sub_size };
        if pos + 2 + payload_len > data.len() {
            return None;
        }
        let sub_opcode = u16::from_le_bytes([data[pos], data[pos + 1]]);
        pos += 2;
        let payload = data[pos..pos + payload_len].to_vec();
        pos += payload_len;
        out.push((sub_opcode, payload));
    }
    Some(out)
}

/// Décompresse `data` si le wrapper zlib optionnel est présent, sinon la
/// retourne telle quelle (déjà en clair).
fn decompress_if_needed(data: Vec<u8>) -> Vec<u8> {
    if data.len() >= 6 && data[4] == 0x78 && matches!(data[5], 0x01 | 0x9C | 0xDA | 0x5E) {
        let decompressed_size = u32::from_le_bytes([data[0], data[1], data[2], data[3]]) as usize;
        if let Some(out) = zlib_decompress(&data[4..], decompressed_size) {
            return out;
        }
    }
    data
}

/// Parse un `SMSG_MULTIPLE_MOVES`/`SMSG_COMPRESSED_MOVES` en 0..n
/// `ObjectUpdate` (un par sous-paquet de mouvement reconnu).
pub fn parse_multiple_moves(packet: Packet) -> Vec<ObjectUpdate> {
    let bytes = decompress_if_needed(packet.data);
    let sub_packets =
        split_sub_packets(&bytes, true).or_else(|| split_sub_packets(&bytes, false)).unwrap_or_default();

    let mut updates = Vec::new();
    for (sub_opcode, payload) in sub_packets {
        if sub_opcode == SMSG_MONSTER_MOVE {
            if let Some(update) = parse_monster_move(Packet::with_data(sub_opcode, payload)) {
                updates.push(update);
            }
        } else if is_incoming_move_opcode(sub_opcode) {
            let mut p = Packet::with_data(sub_opcode, payload);
            if let Some((guid, position)) = parse_incoming_movement(&mut p) {
                updates.push(ObjectUpdate::Movement { guid, position });
            }
        }
        // sinon (SMSG_MONSTER_MOVE_TRANSPORT ou sous-opcode inconnu) :
        // ignoré, hors scope.
    }
    updates
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Construit un sous-paquet MSG_MOVE_HEARTBEAT minimal (assez pour
    /// `parse_incoming_movement`) : mêmes champs que
    /// `movement::build_movement_packet`, guid + move_flags(u32) +
    /// move_flags2(u16) + time(u32) + x/y/z/orientation(4*f32) + fallTime(u32).
    fn heartbeat_bytes(guid: u64, x: f32, y: f32, z: f32) -> Vec<u8> {
        let mut p = Packet::new(0);
        p.write_packed_guid(guid);
        p.write_u32(0); // move_flags
        p.write_u16(0); // move_flags2
        p.write_u32(0); // time
        p.write_f32(x);
        p.write_f32(y);
        p.write_f32(z);
        p.write_f32(0.0); // orientation
        p.write_u32(0); // fallTime
        p.data
    }

    fn monster_move_bytes(guid: u64) -> Vec<u8> {
        let mut p = Packet::new(0);
        p.write_packed_guid(guid);
        p.write_u8(0); // unk
        p.write_f32(1.0);
        p.write_f32(2.0);
        p.write_f32(3.0);
        p.write_u32(1); // splineId
        p.write_u8(1); // MOVETYPE_STOP -- un seul point, aucun bloc optionnel
        p.data
    }

    /// Encode `data` en sous-paquets `[subSize(u8) subOpcode(u16 LE) payload]`
    /// avec `subSize = payload.len() + 2` (interprétation "primaire"),
    /// terminé par un `0`.
    fn encode_sub_packets(subs: &[(u16, Vec<u8>)]) -> Vec<u8> {
        let mut out = Vec::new();
        for (opcode, payload) in subs {
            out.push((payload.len() + 2) as u8);
            out.extend_from_slice(&opcode.to_le_bytes());
            out.extend_from_slice(payload);
        }
        out.push(0);
        out
    }

    #[test]
    fn uncompressed_container_dispatches_monster_move_and_heartbeat() {
        use super::super::opcodes::{MSG_MOVE_HEARTBEAT, SMSG_MONSTER_MOVE};

        let subs = vec![
            (SMSG_MONSTER_MOVE, monster_move_bytes(0x1)),
            (MSG_MOVE_HEARTBEAT, heartbeat_bytes(0x2, 10.0, 20.0, 30.0)),
        ];
        let packet = Packet::with_data(0x51E, encode_sub_packets(&subs));
        let updates = parse_multiple_moves(packet);

        assert_eq!(updates.len(), 2);
        match &updates[0] {
            ObjectUpdate::Spline { guid, .. } => assert_eq!(*guid, 0x1),
            other => panic!("expected Spline, got {other:?}"),
        }
        match &updates[1] {
            ObjectUpdate::Movement { guid, position } => {
                assert_eq!(*guid, 0x2);
                assert!((position.x - 10.0).abs() < 0.01);
            }
            other => panic!("expected Movement, got {other:?}"),
        }
    }

    #[test]
    fn unknown_sub_opcode_is_skipped_without_desyncing_the_rest() {
        use super::super::opcodes::MSG_MOVE_HEARTBEAT;

        let subs = vec![
            (0x2AE /* SMSG_MONSTER_MOVE_TRANSPORT, hors scope */, vec![0xAA, 0xBB, 0xCC]),
            (MSG_MOVE_HEARTBEAT, heartbeat_bytes(0x3, 1.0, 2.0, 3.0)),
        ];
        let packet = Packet::with_data(0x51E, encode_sub_packets(&subs));
        let updates = parse_multiple_moves(packet);

        assert_eq!(updates.len(), 1);
        match &updates[0] {
            ObjectUpdate::Movement { guid, .. } => assert_eq!(*guid, 0x3),
            other => panic!("expected Movement, got {other:?}"),
        }
    }

    #[test]
    fn empty_container_returns_no_updates() {
        let packet = Packet::with_data(0x51E, vec![0]); // subSize=0 -- fin de liste immédiate
        assert!(parse_multiple_moves(packet).is_empty());
    }
}

