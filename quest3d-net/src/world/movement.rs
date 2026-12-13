// QN-7 -- MovementInfo, build_movement_packet, send_movement.
//
// V1 volontairement réduit (au sol, pas de nage/vol/transport/chute) --
// couvre le cas d'usage réel de ce client (caméra Follow/FPS qui marche sur
// le terrain), le reste (natation, vol, spline, transport) est laissé pour
// une itération suivante. TSK-1451 : corps du mouvement écrit dans l'ordre où AzerothCore le relit
// (`WorldSession::ReadMovementInfo`, `src/server/game/Server/WorldSession.cpp`).

use crate::packet::Packet;

/// `MOVEMENTFLAG_ONTRANSPORT` : un bloc transport suit l'orientation.
pub const MOVEMENTFLAG_ONTRANSPORT: u32 = 0x0000_0200;

/// TSK-919 -- `MovementFlags` 3.3.5a (AzerothCore `MovementFlags`) que ce client annonce.
pub mod drapeaux {
    pub const FORWARD: u32 = 0x0000_0001;
    pub const BACKWARD: u32 = 0x0000_0002;
    pub const STRAFE_LEFT: u32 = 0x0000_0004;
    pub const STRAFE_RIGHT: u32 = 0x0000_0008;
    pub const WALKING: u32 = 0x0000_0100;
    pub const FALLING: u32 = 0x0000_1000;
    pub const SWIMMING: u32 = 0x0020_0000;
    pub const ASCENDING: u32 = 0x0040_0000;
    pub const DESCENDING: u32 = 0x0080_0000;
    pub const CAN_FLY: u32 = 0x0100_0000;
    pub const FLYING: u32 = 0x0200_0000;
    /// TSK-995 suite : etats imposes par le serveur.
    pub const DISABLE_GRAVITY: u32 = 0x0000_0400;
    pub const WATERWALKING: u32 = 0x1000_0000;
    pub const FALLING_SLOW: u32 = 0x2000_0000;
    pub const HOVER: u32 = 0x4000_0000;
}

/// TSK-919 -- bloc de saut/chute (`MOVEMENTFLAG_FALLING`) : vitesse verticale, direction
/// horizontale (sin, cos de l'angle monde) et vitesse horizontale, comme `MovementInfo::JumpInfo`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Saut {
    pub vitesse_z: f32,
    pub sin: f32,
    pub cos: f32,
    pub vitesse_xy: f32,
}

/// TSK-819 -- position du joueur sur un transport (navire, zeppelin, ascenseur) : GUID du transport et
/// pose locale dans son repère. Quand elle est posée, `x/y/z/orientation` de `MovementInfo` restent la
/// position monde ; AzerothCore lit la locale et recalcule la monde lui-même.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransportMove {
    pub guid: u64,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub orientation: f32,
    /// Temps du mouvement sur le transport (ms) ; 0 = celui du mouvement (`MovementInfo::time_ms`).
    pub time_ms: u32,
}

/// Sous-ensemble de MovementFlags utilisé par ce client -- 0 pour un
/// personnage simplement debout/en marche au sol.
#[derive(Debug, Clone, Copy, Default)]
pub struct MovementInfo {
    pub time_ms: u32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub orientation: f32,
    pub transport: Option<TransportMove>,
    /// TSK-919 : `MovementFlags` de l'etat courant (`drapeaux::*`) ; 0 = debout au sol.
    pub flags: u32,
    /// TSK-919 : duree de la chute en cours (ms), 0 au sol.
    pub fall_time_ms: u32,
    /// TSK-919 : bloc de saut, ecrit quand `flags` porte `FALLING`.
    pub saut: Option<Saut>,
}

/// TSK-949 : `CMSG_MOVE_SET_CAN_FLY_ACK` (AzerothCore `HandleMoveFlagChangeOpcode`) : GUID packe,
/// compteur, mouvement (avec `CAN_FLY` quand le vol est accorde), `isApplied`.
pub fn build_accuse_de_vol(guid: u64, compteur: u32, info: MovementInfo, autorise: bool) -> Packet {
    let mut packet = Packet::new(super::opcodes::CMSG_MOVE_SET_CAN_FLY_ACK);
    packet.write_packed_guid(guid);
    packet.write_u32(compteur);
    let mut info = info;
    if autorise {
        info.flags |= drapeaux::CAN_FLY;
    } else {
        info.flags &= !(drapeaux::CAN_FLY | drapeaux::FLYING);
    }
    write_movement_info(&mut packet, info);
    packet.write_u32(u32::from(autorise));
    packet
}

/// TSK-944 : `CMSG_MOVE_SPLINE_DONE`, envoye quand une trajectoire imposee au joueur (vol en taxi,
/// `SMSG_MONSTER_MOVE` pour son GUID) est parcourue : GUID packe, mouvement, compteur de spline
/// (`HandleMoveSplineDoneOpcode` d'AzerothCore).
pub fn build_spline_done(player_guid: u64, info: MovementInfo, compteur: u32) -> Packet {
    let mut packet = Packet::new(super::opcodes::CMSG_MOVE_SPLINE_DONE);
    packet.write_packed_guid(player_guid);
    write_movement_info(&mut packet, info);
    packet.write_u32(compteur);
    packet
}

/// Construit le payload (sans en-tête CMSG) d'un paquet de mouvement :
/// packed GUID du joueur local + flags(4)=0 + flags2(2)=0 + time(4) +
/// position(12) + orientation(4) + fallTime(4)=0 -- fallTime est toujours
/// présent (le serveur le lit inconditionnellement), même à 0.
pub fn build_movement_packet(opcode: u16, player_guid: u64, info: MovementInfo) -> Packet {
    let mut packet = Packet::new(opcode);
    packet.write_packed_guid(player_guid);
    write_movement_info(&mut packet, info);
    packet
}

/// Corps d'un `MovementInfo` WotLK réduit (sans le GUID) : flags(4)=0 + flags2(2)=0 +
/// time(4) + position(12) + orientation(4) + fallTime(4)=0. Partagé avec les accusés
/// de vitesse (TSK-762), dont AC relit le même corps (`ReadMovementInfo`).
pub fn write_movement_info(packet: &mut Packet, info: MovementInfo) {
    write_movement_info_avec_flags(packet, info, 0);
}

/// Comme `write_movement_info`, avec les `MovementFlags` à annoncer (ex. `ROOT` : AC relaie ce
/// corps tel quel aux autres joueurs).
///
/// Ordre de `ReadMovementInfo` : drapeaux (`u32`), drapeaux 2 (`u16`, toujours 0 ici), temps, position et
/// orientation ; si `ONTRANSPORT`, GUID packé du transport, pose locale, temps et siège (`u8`, 0xFF : aucun siège de
/// véhicule, donc jamais de second temps) ; le tangage en nage ou en vol (0) ; la durée de chute ; le saut si
/// `FALLING`.
pub fn write_movement_info_avec_flags(packet: &mut Packet, info: MovementInfo, flags: u32) {
    let mut drapeaux = flags | info.flags;
    if info.transport.is_some() {
        drapeaux |= MOVEMENTFLAG_ONTRANSPORT;
    }
    packet.write_u32(drapeaux);
    packet.write_u16(0);
    packet.write_u32(info.time_ms);
    for v in [info.x, info.y, info.z, info.orientation] {
        packet.write_f32(v);
    }
    if let Some(t) = info.transport {
        packet.write_packed_guid(t.guid);
        for v in [t.x, t.y, t.z, t.orientation] {
            packet.write_f32(v);
        }
        // TSK-819 : 0 = temps du mouvement, horodate par le thread ecrivain.
        packet.write_u32(if t.time_ms == 0 { info.time_ms } else { t.time_ms });
        packet.write_u8(0xFF);
    }
    if drapeaux & (drapeaux::SWIMMING | drapeaux::FLYING) != 0 {
        packet.write_f32(0.0);
    }
    packet.write_u32(info.fall_time_ms);
    if drapeaux & drapeaux::FALLING != 0 {
        let saut = info.saut.unwrap_or_default();
        for v in [saut.vitesse_z, saut.sin, saut.cos, saut.vitesse_xy] {
            packet.write_f32(v);
        }
    }
}

/// TSK-919 -- projection imposee par le serveur (`SMSG_MOVE_KNOCK_BACK`, `Unit::KnockbackFrom`
/// d'AC : GUID packe, compteur, cos, sin, vitesse horizontale, -vitesse verticale).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Projection {
    pub guid: u64,
    pub compteur: u32,
    pub cos: f32,
    pub sin: f32,
    pub vitesse_xy: f32,
    /// Vitesse verticale vers le haut (le paquet porte son oppose).
    pub vitesse_z: f32,
}

pub fn parse_knock_back(packet: &mut Packet) -> Option<Projection> {
    if !packet.has_remaining(1) {
        return None;
    }
    let guid = packet.read_packed_guid();
    if !packet.has_remaining(4 + 16) {
        return None;
    }
    let compteur = packet.read_u32();
    let cos = packet.read_f32();
    let sin = packet.read_f32();
    let vitesse_xy = packet.read_f32();
    let vitesse_z = -packet.read_f32();
    if ![cos, sin, vitesse_xy, vitesse_z].iter().all(|v| v.is_finite()) {
        return None;
    }
    Some(Projection { guid, compteur, cos, sin, vitesse_xy, vitesse_z })
}

/// TSK-919 -- `CMSG_MOVE_KNOCK_BACK_ACK` (`HandleMoveKnockBackAck` d'AC) : GUID packe, compteur,
/// puis le `MovementInfo` du joueur projete (`FALLING` et bloc de saut de la projection).
pub fn build_knock_back_ack(guid: u64, compteur: u32, info: MovementInfo) -> Packet {
    let mut packet = Packet::new(super::opcodes::CMSG_MOVE_KNOCK_BACK_ACK);
    packet.write_packed_guid(guid);
    packet.write_u32(compteur);
    write_movement_info(&mut packet, info);
    packet
}

/// TSK-919 -- `SMSG_MOVE_SET_CAN_FLY` / `UNSET` : GUID packe + compteur.
pub fn parse_set_can_fly(packet: &mut Packet) -> Option<(u64, u32)> {
    if !packet.has_remaining(1) {
        return None;
    }
    let guid = packet.read_packed_guid();
    if !packet.has_remaining(4) {
        return None;
    }
    Some((guid, packet.read_u32()))
}

/// TSK-428 -- accusé de réception d'un mouvement forcé (MSG_MOVE_TELEPORT_ACK
/// 0x0C7) : packed guid + counter(u32) + moveTime(u32), pas le payload complet
/// d'un `MovementInfo`. Format vérifié dans wowee
/// (`movement_handler.cpp::handleTeleportAck`) -- WotLK utilise un packed guid
/// ici (contrairement à classic/tbc/turtle qui envoient un u64 brut).
pub fn build_teleport_ack(guid: u64, counter: u32, move_time: u32) -> Packet {
    let mut packet = Packet::new(super::opcodes::MSG_MOVE_TELEPORT_ACK);
    packet.write_packed_guid(guid);
    packet.write_u32(counter);
    packet.write_u32(move_time);
    packet
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-949 : l'accuse de vol porte GUID packe, compteur, mouvement avec CAN_FLY, applique.
    #[test]
    fn l_accuse_de_vol_porte_le_drapeau_et_l_application() {
        let p = build_accuse_de_vol(0x12, 7, MovementInfo::default(), true);
        assert_eq!(p.opcode, super::super::opcodes::CMSG_MOVE_SET_CAN_FLY_ACK);
        assert_eq!(&p.data[0..2], &[0x01, 0x12]);
        assert_eq!(u32::from_le_bytes(p.data[2..6].try_into().unwrap()), 7);
        assert_eq!(u32::from_le_bytes(p.data[6..10].try_into().unwrap()) & drapeaux::CAN_FLY, drapeaux::CAN_FLY);
        assert_eq!(p.data[p.data.len() - 4], 1);
        let p = build_accuse_de_vol(0x12, 8, MovementInfo { flags: drapeaux::FLYING | drapeaux::CAN_FLY, ..Default::default() }, false);
        assert_eq!(u32::from_le_bytes(p.data[6..10].try_into().unwrap()), 0);
        assert_eq!(p.data[p.data.len() - 4], 0);
    }

    /// TSK-919 : en chute, fallTime puis le bloc de saut ; en nage, le tangage avant fallTime.
    #[test]
    fn le_bloc_de_saut_suit_fall_time_et_la_nage_ajoute_le_tangage() {
        let base = MovementInfo { time_ms: 1, x: 1.0, y: 2.0, z: 3.0, orientation: 0.5, ..Default::default() };
        let saut = MovementInfo {
            flags: drapeaux::FALLING | drapeaux::FORWARD,
            fall_time_ms: 250,
            saut: Some(Saut { vitesse_z: 7.2, sin: 0.0, cos: 1.0, vitesse_xy: 7.0 }),
            ..base
        };
        let p = build_movement_packet(0xBB, 0x1234, saut);
        // guid(3) + flags(4) + flags2(2) + time(4) + pos(12) + orient(4) + fallTime(4) + saut(16)
        assert_eq!(p.data.len(), 3 + 4 + 2 + 4 + 12 + 4 + 4 + 16);
        let flags = u32::from_le_bytes(p.data[3..7].try_into().unwrap());
        assert_eq!(flags, drapeaux::FALLING | drapeaux::FORWARD);
        assert_eq!(u32::from_le_bytes(p.data[29..33].try_into().unwrap()), 250);
        assert_eq!(f32::from_le_bytes(p.data[33..37].try_into().unwrap()), 7.2);

        let nage = MovementInfo { flags: drapeaux::SWIMMING, ..base };
        let p = build_movement_packet(0xCA, 0x1234, nage);
        assert_eq!(p.data.len(), 3 + 4 + 2 + 4 + 12 + 4 + 4 + 4);
    }

    /// TSK-919 : projection lue comme AC l'ecrit (vitesse verticale inversee), accuse avec FALLING.
    #[test]
    fn la_projection_se_lit_et_s_accuse() {
        let mut p = Packet::new(0);
        p.write_packed_guid(0x12);
        p.write_u32(3);
        p.write_f32(1.0);
        p.write_f32(0.0);
        p.write_f32(20.0);
        p.write_f32(-9.0);
        let proj = parse_knock_back(&mut p).unwrap();
        assert_eq!((proj.guid, proj.compteur, proj.vitesse_xy, proj.vitesse_z), (0x12, 3, 20.0, 9.0));
        let info = MovementInfo { flags: drapeaux::FALLING, saut: Some(Saut { vitesse_z: 9.0, sin: 0.0, cos: 1.0, vitesse_xy: 20.0 }), ..Default::default() };
        let ack = build_knock_back_ack(0x12, 3, info);
        assert_eq!(ack.opcode, super::super::opcodes::CMSG_MOVE_KNOCK_BACK_ACK);
        assert_eq!(&ack.data[2..6], &3u32.to_le_bytes());
    }

    #[test]
    fn payload_layout() {
        let packet = build_movement_packet(0xEE, 0x1234, MovementInfo {
            time_ms: 1000,
            x: 1.0,
            y: 2.0,
            z: 3.0,
            orientation: 0.5,
            transport: None, ..Default::default() });
        // packed guid (0x34,0x12 -> mask 0b0011 + 2 bytes) + 4+2+4 + 12 + 4 + 4
        assert_eq!(packet.data.len(), 3 + 4 + 2 + 4 + 12 + 4 + 4);
    }

    /// TSK-819 : sur un transport, le drapeau 0x200 est pose et le bloc (GUID packe, pose locale, temps, siege)
    /// s'insere entre l'orientation et fallTime, dans l'ordre que lit `ReadMovementInfo` d'AzerothCore.
    #[test]
    fn sur_un_transport_le_bloc_precede_fall_time() {
        let info = MovementInfo {
            time_ms: 1000,
            x: 1.0,
            y: 2.0,
            z: 3.0,
            orientation: 0.5,
            transport: Some(TransportMove { guid: 0x1234, x: 4.0, y: 5.0, z: 6.0, orientation: 0.25, time_ms: 777 }), ..Default::default() };
        let mut p = Packet::new(0xEE);
        write_movement_info(&mut p, info);
        let d = &p.data;
        assert_eq!(d.len(), 4 + 2 + 4 + 12 + 4 + (3 + 16 + 4 + 1) + 4);
        assert_eq!(u32::from_le_bytes(d[0..4].try_into().unwrap()) & MOVEMENTFLAG_ONTRANSPORT, MOVEMENTFLAG_ONTRANSPORT);
        let b = 4 + 2 + 4 + 12 + 4;
        assert_eq!(&d[b..b + 3], &[0b0011, 0x34, 0x12]);
        let f = |o: usize| f32::from_le_bytes(d[b + 3 + o..b + 7 + o].try_into().unwrap());
        assert_eq!((f(0), f(4), f(8), f(12)), (4.0, 5.0, 6.0, 0.25));
        assert_eq!(u32::from_le_bytes(d[b + 19..b + 23].try_into().unwrap()), 777);
        assert_eq!(d[b + 23], 0xFF);
        assert_eq!(&d[b + 24..], &[0, 0, 0, 0], "fallTime en dernier");
    }

    /// TSK-819 : un temps de transport nul reprend le temps du mouvement (horodate par le thread ecrivain).
    #[test]
    fn le_temps_de_transport_nul_reprend_celui_du_mouvement() {
        let info = MovementInfo {
            time_ms: 4242,
            transport: Some(TransportMove { guid: 0x1234, x: 0.0, y: 0.0, z: 0.0, orientation: 0.0, time_ms: 0 }),
            ..Default::default()
        };
        let mut p = Packet::new(0xEE);
        write_movement_info(&mut p, info);
        let b = 4 + 2 + 4 + 12 + 4 + 3 + 16;
        assert_eq!(u32::from_le_bytes(p.data[b..b + 4].try_into().unwrap()), 4242);
    }

    /// Sans transport, aucun drapeau ni bloc : le paquet reste celui d'avant.
    #[test]
    fn sans_transport_le_drapeau_n_est_pas_pose() {
        let mut p = Packet::new(0xEE);
        write_movement_info(&mut p, MovementInfo::default());
        assert_eq!(u32::from_le_bytes(p.data[0..4].try_into().unwrap()), 0);
        assert_eq!(p.data.len(), 4 + 2 + 4 + 12 + 4 + 4);
    }

    #[test]
    fn teleport_ack_payload_layout() {
        let packet = build_teleport_ack(0x1234, 42, 1000);
        assert_eq!(packet.opcode, super::super::opcodes::MSG_MOVE_TELEPORT_ACK);
        // packed guid (0x34,0x12 -> mask 0b0011 + 2 bytes) + counter(4) + move_time(4)
        assert_eq!(packet.data.len(), 3 + 4 + 4);
    }
}
