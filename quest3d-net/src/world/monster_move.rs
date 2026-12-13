// TSK-088 -- parsing de SMSG_MONSTER_MOVE (0xDD, WotLK 3.3.5a) : la
// trajectoire (spline) qu'un serveur envoie pour faire bouger un mob piloté
// par son IA -- contrairement au joueur, qui envoie lui-même sa position
// pas à pas via MSG_MOVE_* (TSK-087).
//
// Format (TSK-1451 : rattaché à AzerothCore) : `Movement::PacketBuilder::WriteMonsterMove`,
// `WriteCommonMonsterMovePart`, `WriteLinearPath`, `WriteCatmullRomPath`, `WriteCatmullRomCyclicPath`
// (`MovementPacketBuilder.cpp`) ; deltas compressés de `ByteBuffer::appendPackXYZ` (`ByteBuffer.h`).
//
// Layout (après l'en-tête de paquet) :
//   packed GUID du mob mû
//   uint8   unk (bascule MOVEMENTFLAG2_UNK7 -- pas utilisée ici)
//   float x, y, z            -- position de départ (coordonnées serveur)
//   uint32  splineId          -- pas utile côté client (pas de replay/annulation ciblée)
//   uint8   moveType          -- 0=Normal 1=Stop 2=FacingSpot 3=FacingTarget 4=FacingAngle
//   [selon moveType] FacingSpot: float x,y,z / FacingTarget: uint64 / FacingAngle: float
//   uint32  splineFlags (bits WotLK, décalés d'un cran vs. vanilla/TBC)
//   [si ANIMATION]  uint8 animType + uint32 animStartTime
//   uint32  duration (ms)
//   [si PARABOLIC]  float vertAccel + uint32 startTime
//   uint32  pointCount
//   si pointCount>0 : uncompressed (FLYING|CATMULLROM, corrigé TSK-762) -> pointCount-1
//     waypoints absolus (float3) + destination (float3) ; sinon compressé ->
//     destination (float3) puis pointCount-1 deltas compressés (uint32,
//     décodés relativement au milieu départ/destination).
//
// Périmètre V1 (tickets/TSK-088.md) : mob au sol, spline simple -- le format
// binaire ne change pas selon vol/cyclique/transport (seul le sens du
// mouvement en pratique), donc rien n'est explicitement rejeté ; en
// revanche tout paquet trop court ou avec un `pointCount` aberrant est
// silencieusement ignoré (`None`), jamais de panic (même convention que le
// reste de ce module, cf. `update_object.rs`).

use crate::packet::Packet;

use super::update_object::{ObjectUpdate, SplinePoint};

const MOVETYPE_STOP: u8 = 1;
const MOVETYPE_FACING_SPOT: u8 = 2;
const MOVETYPE_FACING_TARGET: u8 = 3;
const MOVETYPE_FACING_ANGLE: u8 = 4;

// Bits WotLK (MoveSplineFlag) -- décalés d'un cran vs. les valeurs
// pré-WotLK (vanilla/TBC) : lire les mauvais bits ne fait pas juste
// rapporter un flag erroné, ça décale la lecture du reste du bloc spline
// (facultatif animation/parabolique) et corrompt tout ce qui suit
// (valeurs de `MoveSplineFlag::eFlags`, AzerothCore `MoveSplineFlag.h`).
const SPLINE_FLAG_PARABOLIC: u32 = 0x0000_0800;
const SPLINE_FLAG_FLYING: u32 = 0x0000_2000;
const SPLINE_FLAG_CATMULLROM: u32 = 0x0004_0000;
const SPLINE_FLAG_CYCLIC: u32 = 0x0008_0000;
const SPLINE_FLAG_ANIMATION: u32 = 0x0020_0000;
/// `MoveSplineFlag::Mask_CatmullRom` (AC `MoveSplineFlag.h`) : chemin en points bruts.
const SPLINE_FLAG_UNCOMPRESSED_MASK: u32 = SPLINE_FLAG_FLYING | SPLINE_FLAG_CATMULLROM;

/// Décode un waypoint "delta compressé" (11 bits X, 11 bits Y, 10 bits Z,
/// signés, échelle 0.25, soustraits à `midpoint`) -- inverse de `ByteBuffer::appendPackXYZ`
/// d'AzerothCore, appelé par `WriteLinearPath` avec `milieu - point`.
fn decode_packed_delta(packed: u32, midpoint: (f32, f32, f32)) -> SplinePoint {
    let mut sx = (packed & 0x7FF) as i32;
    if sx & 0x400 != 0 {
        sx |= !0x7FFi32; // sign-extend 11 bits
    }
    let mut sy = ((packed >> 11) & 0x7FF) as i32;
    if sy & 0x400 != 0 {
        sy |= !0x7FFi32;
    }
    let mut sz = ((packed >> 22) & 0x3FF) as i32;
    if sz & 0x200 != 0 {
        sz |= !0x3FFi32; // sign-extend 10 bits
    }
    SplinePoint {
        x: midpoint.0 - sx as f32 * 0.25,
        y: midpoint.1 - sy as f32 * 0.25,
        z: midpoint.2 - sz as f32 * 0.25,
    }
}

/// Orientation finale annoncée par le paquet (`WriteCommonMonsterMovePart`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Facing {
    Aucune,
    Point(f32, f32, f32),
    Cible(u64),
    Angle(f32),
}

/// `SMSG_MONSTER_MOVE` / `SMSG_MONSTER_MOVE_TRANSPORT` décodés en entier (TSK-762 C07).
#[derive(Debug, Clone, PartialEq)]
pub struct MonsterMove {
    pub guid: u64,
    /// Variante transport : GUID du transport et siège. Les positions sont alors locales
    /// au transport, pas au monde.
    pub transport: Option<(u64, i8)>,
    pub start: (f32, f32, f32),
    pub spline_id: u32,
    pub stop: bool,
    pub facing: Facing,
    pub flags: u32,
    pub animation: Option<(u8, u32)>,
    pub duration_ms: u32,
    pub parabolic: Option<(f32, u32)>,
    pub points: Vec<SplinePoint>,
}

/// Décode un `SMSG_MONSTER_MOVE` (`transport = false`) ou `SMSG_MONSTER_MOVE_TRANSPORT`
/// (`transport = true`) selon `MoveSplineInit::Launch` / `PacketBuilder::WriteMonsterMove`
/// (AC `MoveSplineInit.cpp:119`, `MovementPacketBuilder.cpp:142`). Rend `None` sur tout
/// paquet tronqué : un chemin partiel ferait avancer une unité vers un faux point.
///
/// Le chemin « points bruts » est choisi par `Flying | Catmullrom` (`Mask_CatmullRom`) ; sinon
/// c'est le chemin linéaire compressé. Un chemin cyclique porte un point factice : en tête
/// s'il vole, en queue (vecteur nul) au sol ; il est retiré ici.
pub fn decode_monster_move(packet: &mut Packet, transport: bool) -> Option<MonsterMove> {
    if !packet.has_remaining(1) {
        return None;
    }
    let guid = packet.read_packed_guid();
    if guid == 0 {
        return None;
    }
    let transport_info = if transport {
        if !packet.has_remaining(1) {
            return None;
        }
        let transport_guid = packet.read_packed_guid();
        if !packet.has_remaining(1) {
            return None;
        }
        Some((transport_guid, packet.read_u8() as i8))
    } else {
        None
    };

    if !packet.has_remaining(1 + 12 + 4 + 1) {
        return None;
    }
    packet.read_u8(); // bascule MOVEMENTFLAG2_UNK7
    let start = (packet.read_f32(), packet.read_f32(), packet.read_f32());
    let spline_id = packet.read_u32();
    let move_type = packet.read_u8();

    let mut resultat = MonsterMove {
        guid,
        transport: transport_info,
        start,
        spline_id,
        stop: false,
        facing: Facing::Aucune,
        flags: 0,
        animation: None,
        duration_ms: 0,
        parabolic: None,
        points: Vec::new(),
    };

    match move_type {
        0 => {}
        MOVETYPE_STOP => {
            resultat.stop = true;
            return Some(resultat);
        }
        MOVETYPE_FACING_SPOT => {
            if !packet.has_remaining(12) {
                return None;
            }
            resultat.facing = Facing::Point(packet.read_f32(), packet.read_f32(), packet.read_f32());
        }
        MOVETYPE_FACING_TARGET => {
            if !packet.has_remaining(8) {
                return None;
            }
            resultat.facing = Facing::Cible(packet.read_u64());
        }
        MOVETYPE_FACING_ANGLE => {
            if !packet.has_remaining(4) {
                return None;
            }
            resultat.facing = Facing::Angle(packet.read_f32());
        }
        _ => return None,
    }

    if !packet.has_remaining(4) {
        return None;
    }
    let flags = packet.read_u32();
    resultat.flags = flags;

    if flags & SPLINE_FLAG_ANIMATION != 0 {
        if !packet.has_remaining(5) {
            return None;
        }
        resultat.animation = Some((packet.read_u8(), packet.read_u32()));
    }
    if !packet.has_remaining(4) {
        return None;
    }
    resultat.duration_ms = packet.read_u32();
    if flags & SPLINE_FLAG_PARABOLIC != 0 {
        if !packet.has_remaining(8) {
            return None;
        }
        resultat.parabolic = Some((packet.read_f32(), packet.read_u32()));
    }

    if !packet.has_remaining(4) {
        return None;
    }
    let point_count = packet.read_u32();
    if point_count == 0 || point_count > 1000 {
        return None;
    }

    let mut points: Vec<SplinePoint> = Vec::with_capacity(point_count as usize);
    if flags & SPLINE_FLAG_UNCOMPRESSED_MASK != 0 {
        if !packet.has_remaining(12 * point_count as usize) {
            return None;
        }
        for _ in 0..point_count {
            points.push(SplinePoint { x: packet.read_f32(), y: packet.read_f32(), z: packet.read_f32() });
        }
        if flags & SPLINE_FLAG_CYCLIC != 0 {
            if flags & SPLINE_FLAG_FLYING != 0 {
                points.remove(0);
            } else {
                points.pop();
            }
        }
    } else {
        // Linéaire : destination, puis `point_count - 1` points intermédiaires compressés.
        if !packet.has_remaining(12 + 4 * (point_count as usize - 1)) {
            return None;
        }
        let dest = SplinePoint { x: packet.read_f32(), y: packet.read_f32(), z: packet.read_f32() };
        let midpoint = ((start.0 + dest.x) * 0.5, (start.1 + dest.y) * 0.5, (start.2 + dest.z) * 0.5);
        for _ in 1..point_count {
            points.push(decode_packed_delta(packet.read_u32(), midpoint));
        }
        points.push(dest);
    }
    if points.is_empty() {
        return None;
    }
    resultat.points = points;
    Some(resultat)
}

/// Parse un `SMSG_MONSTER_MOVE` au sol vers l'événement de trajectoire du client. `None` pour
/// un paquet tronqué ; les variantes transport sont décodées par [`decode_monster_move`] mais
/// pas appliquées ici (positions locales au transport).
pub fn parse_monster_move(mut packet: Packet) -> Option<ObjectUpdate> {
    let m = decode_monster_move(&mut packet, false)?;
    if m.stop {
        // Le mob s'arrête là où il est : un seul point de durée nulle recale l'entité.
        return Some(ObjectUpdate::Spline {
            guid: m.guid,
            points: vec![SplinePoint { x: m.start.0, y: m.start.1, z: m.start.2 }],
            duration_ms: 0,
        });
    }
    Some(ObjectUpdate::Spline { guid: m.guid, points: m.points, duration_ms: m.duration_ms })
}

/// Parse un `SMSG_MONSTER_MOVE_TRANSPORT` : trajectoire d'un passager, en coordonnees locales du transport
/// (TSK-819). `None` pour un paquet tronque.
pub fn parse_monster_move_transport(mut packet: Packet) -> Option<ObjectUpdate> {
    let m = decode_monster_move(&mut packet, true)?;
    let (transport, _siege) = m.transport?;
    if m.stop {
        return Some(ObjectUpdate::SplineSurTransport {
            guid: m.guid,
            transport,
            points: vec![SplinePoint { x: m.start.0, y: m.start.1, z: m.start.2 }],
            duration_ms: 0,
        });
    }
    Some(ObjectUpdate::SplineSurTransport { guid: m.guid, transport, points: m.points, duration_ms: m.duration_ms })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_packet(guid: u64, start: (f32, f32, f32), flags: u32, duration_ms: u32, waypoints: &[(f32, f32, f32)], dest: (f32, f32, f32)) -> Packet {
        let mut p = Packet::new(0xDD);
        p.write_packed_guid(guid);
        p.write_u8(0); // unk
        p.write_f32(start.0);
        p.write_f32(start.1);
        p.write_f32(start.2);
        p.write_u32(1); // splineId
        p.write_u8(0); // moveType Normal
        p.write_u32(flags);
        p.write_u32(duration_ms);
        p.write_u32((waypoints.len() + 1) as u32); // pointCount (waypoints + dest)
        for wp in waypoints {
            p.write_f32(wp.0);
            p.write_f32(wp.1);
            p.write_f32(wp.2);
        }
        p.write_f32(dest.0);
        p.write_f32(dest.1);
        p.write_f32(dest.2);
        p
    }

    #[test]
    fn parses_simple_uncompressed_ground_spline() {
        let packet = build_packet(
            0x1234,
            (10.0, 20.0, 30.0),
            SPLINE_FLAG_CATMULLROM, // force uncompressed pour ce test simple
            1500,
            &[(15.0, 20.0, 30.0)],
            (20.0, 20.0, 30.0),
        );
        let update = parse_monster_move(packet).expect("should parse");
        match update {
            ObjectUpdate::Spline { guid, points, duration_ms } => {
                assert_eq!(guid, 0x1234);
                assert_eq!(duration_ms, 1500);
                assert_eq!(points.len(), 2);
                assert!((points[0].x - 15.0).abs() < 0.01);
                assert!((points[1].x - 20.0).abs() < 0.01);
            }
            other => panic!("expected Spline, got {other:?}"),
        }
    }

    #[test]
    fn stop_emits_single_point_zero_duration() {
        let mut p = Packet::new(0xDD);
        p.write_packed_guid(0x42);
        p.write_u8(0);
        p.write_f32(1.0);
        p.write_f32(2.0);
        p.write_f32(3.0);
        p.write_u32(1); // splineId
        p.write_u8(MOVETYPE_STOP);
        let update = parse_monster_move(p).expect("should parse");
        match update {
            ObjectUpdate::Spline { points, duration_ms, .. } => {
                assert_eq!(duration_ms, 0);
                assert_eq!(points.len(), 1);
            }
            other => panic!("expected Spline, got {other:?}"),
        }
    }

    #[test]
    fn truncated_packet_returns_none() {
        let mut p = Packet::new(0xDD);
        p.write_packed_guid(0x99);
        // rien d'autre -- coupé juste après le GUID
        assert!(parse_monster_move(p).is_none());
    }

    // --- TSK-762 C07 : fixtures bâties comme le sérialiseur AC -------------------------------

    /// Entête commun (`WriteCommonMonsterMovePart`) : unk, départ, id de spline, type, facing,
    /// flags, animation, durée, parabole.
    struct Fixture {
        octets: Vec<u8>,
    }

    impl Fixture {
        fn commun(guid: u64, transport: Option<(u64, i8)>, start: (f32, f32, f32), move_type: u8) -> Self {
            let mut p = Packet::new(0);
            p.write_packed_guid(guid);
            if let Some((t, seat)) = transport {
                p.write_packed_guid(t);
                p.write_u8(seat as u8);
            }
            p.write_u8(0);
            p.write_f32(start.0);
            p.write_f32(start.1);
            p.write_f32(start.2);
            p.write_u32(77);
            p.write_u8(move_type);
            Self { octets: p.data }
        }
        fn u8(mut self, v: u8) -> Self { self.octets.push(v); self }
        fn u32(mut self, v: u32) -> Self { self.octets.extend(v.to_le_bytes()); self }
        fn u64(mut self, v: u64) -> Self { self.octets.extend(v.to_le_bytes()); self }
        fn f32(mut self, v: f32) -> Self { self.octets.extend(v.to_le_bytes()); self }
        fn v3(self, v: (f32, f32, f32)) -> Self { self.f32(v.0).f32(v.1).f32(v.2) }
        fn paquet(&self) -> Packet {
            let mut p = Packet::new(0xDD);
            p.data = self.octets.clone();
            p
        }
    }

    /// `ByteBuffer::appendPackXYZ` : x et y sur 11 bits, z sur 10, pas de 0,25.
    fn pack_xyz(x: f32, y: f32, z: f32) -> u32 {
        ((x / 0.25) as i32 as u32 & 0x7FF) | (((y / 0.25) as i32 as u32 & 0x7FF) << 11) | (((z / 0.25) as i32 as u32 & 0x3FF) << 22)
    }

    #[test]
    fn tsk762_chemin_lineaire_ac_avec_points_intermediaires_compresses() {
        let (start, dest) = ((0.0, 0.0, 0.0), (20.0, 10.0, 4.0));
        let milieu = (10.0, 5.0, 2.0);
        // AC écrit `milieu - point` ; ici deux points intermédiaires.
        let intermediaires = [(5.0f32, 2.0f32, 1.0f32), (15.0, 8.0, 3.0)];
        let mut f = Fixture::commun(0x1234, None, start, 0).u32(0).u32(1200).u32(3).v3(dest);
        for (x, y, z) in intermediaires {
            f = f.u32(pack_xyz(milieu.0 - x, milieu.1 - y, milieu.2 - z));
        }
        let m = decode_monster_move(&mut f.paquet(), false).expect("décodé");
        assert_eq!(m.spline_id, 77);
        assert_eq!(m.duration_ms, 1200);
        assert_eq!(m.points.len(), 3);
        for (obtenu, (x, y, z)) in m.points.iter().zip([intermediaires[0], intermediaires[1], dest]) {
            assert!((obtenu.x - x).abs() < 0.3 && (obtenu.y - y).abs() < 0.3 && (obtenu.z - z).abs() < 0.3, "{obtenu:?}");
        }
    }

    #[test]
    fn tsk762_point_final_cible_et_angle_sont_decodes() {
        let spot = Fixture::commun(1, None, (0.0, 0.0, 0.0), 2).v3((9.0, 8.0, 7.0)).u32(0).u32(500).u32(1).v3((1.0, 1.0, 1.0));
        assert_eq!(decode_monster_move(&mut spot.paquet(), false).unwrap().facing, Facing::Point(9.0, 8.0, 7.0));
        let cible = Fixture::commun(1, None, (0.0, 0.0, 0.0), 3).u64(0xF130_0000_0000_0042).u32(0).u32(500).u32(1).v3((1.0, 1.0, 1.0));
        assert_eq!(decode_monster_move(&mut cible.paquet(), false).unwrap().facing, Facing::Cible(0xF130_0000_0000_0042));
        let angle = Fixture::commun(1, None, (0.0, 0.0, 0.0), 4).f32(1.5).u32(0).u32(500).u32(1).v3((1.0, 1.0, 1.0));
        assert_eq!(decode_monster_move(&mut angle.paquet(), false).unwrap().facing, Facing::Angle(1.5));
        let normal = Fixture::commun(1, None, (0.0, 0.0, 0.0), 0).u32(0).u32(500).u32(1).v3((1.0, 1.0, 1.0));
        assert_eq!(decode_monster_move(&mut normal.paquet(), false).unwrap().facing, Facing::Aucune);
    }

    #[test]
    fn tsk762_un_mob_qui_vole_est_lu_en_points_bruts() {
        // Flag `Flying` SEUL : `Mask_CatmullRom` impose les points bruts (l'ancien décodeur
        // lisait ce cas comme un chemin compressé et décalait tout le reste du paquet).
        let f = Fixture::commun(5, None, (0.0, 0.0, 0.0), 0)
            .u32(SPLINE_FLAG_FLYING)
            .u32(900)
            .u32(2)
            .v3((1.0, 2.0, 3.0))
            .v3((4.0, 5.0, 6.0));
        let m = decode_monster_move(&mut f.paquet(), false).unwrap();
        assert_eq!(m.points, vec![SplinePoint { x: 1.0, y: 2.0, z: 3.0 }, SplinePoint { x: 4.0, y: 5.0, z: 6.0 }]);
    }

    #[test]
    fn tsk762_le_point_factice_d_un_chemin_cyclique_est_retire() {
        let reels = [(1.0f32, 1.0f32, 1.0f32), (2.0, 2.0, 2.0)];
        // Au sol : points puis vecteur nul factice.
        let sol = Fixture::commun(5, None, (0.0, 0.0, 0.0), 0)
            .u32(SPLINE_FLAG_CATMULLROM | SPLINE_FLAG_CYCLIC)
            .u32(900)
            .u32(3)
            .v3(reels[0]).v3(reels[1]).v3((0.0, 0.0, 0.0));
        let m = decode_monster_move(&mut sol.paquet(), false).unwrap();
        assert_eq!(m.points.len(), 2);
        assert_eq!(m.points[1], SplinePoint { x: 2.0, y: 2.0, z: 2.0 });
        // En vol : point factice en tête.
        let vol = Fixture::commun(5, None, (0.0, 0.0, 0.0), 0)
            .u32(SPLINE_FLAG_FLYING | SPLINE_FLAG_CYCLIC)
            .u32(900)
            .u32(3)
            .v3((9.0, 9.0, 9.0)).v3(reels[0]).v3(reels[1]);
        let m = decode_monster_move(&mut vol.paquet(), false).unwrap();
        assert_eq!(m.points, vec![SplinePoint { x: 1.0, y: 1.0, z: 1.0 }, SplinePoint { x: 2.0, y: 2.0, z: 2.0 }]);
    }

    #[test]
    fn tsk762_animation_et_parabole_sont_conservees() {
        let f = Fixture::commun(5, None, (0.0, 0.0, 0.0), 0)
            .u32(SPLINE_FLAG_ANIMATION | SPLINE_FLAG_PARABOLIC | 0x07)
            .u8(7).u32(250)
            .u32(1000)
            .f32(-9.8).u32(300)
            .u32(1).v3((3.0, 3.0, 3.0));
        let m = decode_monster_move(&mut f.paquet(), false).unwrap();
        assert_eq!(m.animation, Some((7, 250)));
        assert_eq!(m.parabolic, Some((-9.8, 300)));
        assert_eq!(m.points.len(), 1);
    }

    #[test]
    fn tsk762_la_variante_transport_porte_transport_et_siege() {
        let f = Fixture::commun(5, Some((0x77, -1)), (1.0, 2.0, 3.0), 0).u32(0).u32(700).u32(1).v3((4.0, 5.0, 6.0));
        let m = decode_monster_move(&mut f.paquet(), true).unwrap();
        assert_eq!(m.transport, Some((0x77, -1)));
        assert_eq!(m.start, (1.0, 2.0, 3.0));
        assert_eq!(m.points, vec![SplinePoint { x: 4.0, y: 5.0, z: 6.0 }]);
        // Lue comme une variante au sol, la même trame serait décalée : les deux ne se confondent pas.
        assert_ne!(decode_monster_move(&mut f.paquet(), false).map(|m| m.points), Some(m.points));
    }

    #[test]
    fn tsk762_aucun_paquet_tronque_ne_donne_de_chemin() {
        let complets = [
            Fixture::commun(0x1234, None, (0.0, 0.0, 0.0), 0).u32(0).u32(1200).u32(3).v3((20.0, 10.0, 4.0)).u32(0).u32(0),
            Fixture::commun(5, None, (0.0, 0.0, 0.0), 4).f32(1.5).u32(SPLINE_FLAG_CATMULLROM).u32(900).u32(2).v3((1.0, 2.0, 3.0)).v3((4.0, 5.0, 6.0)),
            Fixture::commun(5, None, (0.0, 0.0, 0.0), 0)
                .u32(SPLINE_FLAG_ANIMATION | SPLINE_FLAG_PARABOLIC).u8(7).u32(250).u32(1000).f32(-9.8).u32(300).u32(1).v3((3.0, 3.0, 3.0)),
        ];
        for (i, f) in complets.iter().enumerate() {
            assert!(decode_monster_move(&mut f.paquet(), false).is_some(), "complet {i}");
            for coupe in 0..f.octets.len() {
                let mut p = Packet::new(0xDD);
                p.data = f.octets[..coupe].to_vec();
                assert!(decode_monster_move(&mut p, false).is_none(), "fixture {i} coupée à {coupe}");
            }
        }
        // La variante transport tronquée à chaque octet.
        let t = Fixture::commun(5, Some((0x77, 1)), (1.0, 2.0, 3.0), 0).u32(0).u32(700).u32(1).v3((4.0, 5.0, 6.0));
        for coupe in 0..t.octets.len() {
            let mut p = Packet::new(0xDD);
            p.data = t.octets[..coupe].to_vec();
            assert!(decode_monster_move(&mut p, true).is_none(), "transport coupé à {coupe}");
        }
    }

    #[test]
    fn tsk762_un_type_de_mouvement_inconnu_est_rejete() {
        let f = Fixture::commun(5, None, (0.0, 0.0, 0.0), 9).u32(0).u32(500).u32(1).v3((1.0, 1.0, 1.0));
        assert!(decode_monster_move(&mut f.paquet(), false).is_none());
    }

    #[test]
    fn un_mouvement_de_passager_garde_le_transport_et_les_points_locaux() {
        let mut p = Packet::new(0x2AE);
        p.write_packed_guid(0x42); // passager
        p.write_packed_guid(0x1000_0000_0000_0007); // transport
        p.write_u8(0xFF); // siege
        p.write_u8(0);
        for v in [1.0f32, 2.0, 3.0] {
            p.write_f32(v);
        }
        p.write_u32(9); // splineId
        p.write_u8(0); // moveType
        p.write_u32(SPLINE_FLAG_CATMULLROM);
        p.write_u32(800);
        p.write_u32(2);
        for v in [4.0f32, 2.0, 3.0, 6.0, 2.0, 3.0] {
            p.write_f32(v);
        }
        match parse_monster_move_transport(p).expect("parse") {
            ObjectUpdate::SplineSurTransport { guid, transport, points, duration_ms } => {
                assert_eq!((guid, transport, duration_ms, points.len()), (0x42, 0x1000_0000_0000_0007, 800, 2));
                assert!((points[1].x - 6.0).abs() < 1e-6);
            }
            autre => panic!("{autre:?}"),
        }
        // Un paquet de sol n'est jamais lu comme un paquet transport.
        assert!(parse_monster_move_transport(Packet::new(0x2AE)).is_none());
    }
}
