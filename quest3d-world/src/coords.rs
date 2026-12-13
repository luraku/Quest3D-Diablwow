use glam::{Quat, Vec3};

/// ADT tile size in yards (1 unit = 1 yard in this app, same as the JS viewer).
pub const ADT_TILE_YD: f32 = 533.333_3;

/// World-space center of an ADT tile, in WoW mangos coordinates.
pub fn tile_center_world(tile_x: i32, tile_y: i32) -> (f32, f32) {
    let cx = (32.0 - tile_x as f32) * ADT_TILE_YD - ADT_TILE_YD / 2.0;
    let cy = (32.0 - tile_y as f32) * ADT_TILE_YD - ADT_TILE_YD / 2.0;
    (cx, cy)
}

/// Converts a WoW world position (mangos x/y/z, Z-up) into this app's scene
/// space (Bevy Y-up), centered on `(center_x, center_y)`.
pub fn to_scene(wx: f32, wy: f32, wz: f32, center_x: f32, center_y: f32) -> Vec3 {
    Vec3::new(-(wy - center_y), wz, -(wx - center_x))
}

/// Inverse of `to_scene` for the horizontal plane (x/y only — used to find
/// which tile a scene-space position, e.g. the camera, falls into).
pub fn to_world(scene_x: f32, scene_z: f32, center_x: f32, center_y: f32) -> (f32, f32) {
    (center_x - scene_z, center_y - scene_x)
}

/// Tile containing a given WoW world position (inverse of `tile_center_world`).
pub fn world_to_tile(wx: f32, wy: f32) -> (i32, i32) {
    (
        (32.0 - wx / ADT_TILE_YD).floor() as i32,
        (32.0 - wy / ADT_TILE_YD).floor() as i32,
    )
}

/// Converts a model's Z-up local space (as authored/exported) into this
/// app's Y-up scene space — applied before any placement rotation.
pub fn zup_rotation() -> Quat {
    Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2)
}

/// Rotation d'un placement MDDF (M2) ou MODF (WMO) : degres tels que stockes, modele dans ses
/// axes de fichier (Z en haut).
///
/// TSK-1062 : formule de WoWee (`placement_transform.hpp`), resolue contre les boites englobantes
/// que MODF stocke pour chaque placement (1469 placements inclines de 3.3.5a, erreur nulle) :
/// dans les axes monde WoW, Z puis Y puis X sur `(rot[2], rot[0], rot[1] + 180)` ; puis le
/// passage monde -> scene de `to_scene`. M2 et WMO la partagent. Les formules precedentes
/// (lacet seul pour les M2, tangage/roulis permutes pour les WMO) couchaient des colonnes et
/// des statues selon les cas, d'ou des correctifs par nom de modele.
pub fn placement_rotation(rot: [f32; 3], _kind: &str) -> Quat {
    let monde = Quat::from_rotation_z((rot[1] + 180.0).to_radians())
        * Quat::from_rotation_y(rot[0].to_radians())
        * Quat::from_rotation_x(rot[2].to_radians());
    monde_vers_scene() * monde
}

/// TSK-1062 : l'inverse exact de `placement_rotation` : les degres MDDF/MODF qui donnent la
/// rotation `r` (modele -> scene). Sert aux doodads internes d'un WMO, places par quaternion.
pub fn degres_de_placement(r: Quat) -> [f32; 3] {
    let (z, y, x) = (monde_vers_scene().inverse() * r).to_euler(glam::EulerRot::ZYX);
    [y.to_degrees(), z.to_degrees() - 180.0, x.to_degrees()]
}

/// La partie lineaire de `to_scene` : monde WoW (x, y, z) -> scene (-y, z, -x).
pub fn monde_vers_scene() -> Quat {
    Quat::from_rotation_y(std::f32::consts::FRAC_PI_2) * zup_rotation()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_center_and_world_to_tile_roundtrip() {
        let (cx, cy) = tile_center_world(32, 32);
        let (tx, ty) = world_to_tile(cx, cy);
        assert_eq!((tx, ty), (32, 32));
    }

    #[test]
    fn to_scene_to_world_roundtrip_on_horizontal_plane() {
        let (center_x, center_y) = (100.0, -50.0);
        let (wx, wy) = (123.0, -60.0);
        let scene = to_scene(wx, wy, 0.0, center_x, center_y);
        let (rx, ry) = to_world(scene.x, scene.z, center_x, center_y);
        assert!((rx - wx).abs() < 1e-4);
        assert!((ry - wy).abs() < 1e-4);
    }

    #[test]
    fn placement_rotation_m2_and_wmo_share_yaw_offset() {
        let rot = [0.0, 90.0, 0.0];
        let m2 = placement_rotation(rot, "m2");
        let wmo = placement_rotation(rot, "wmo");
        // Both kinds apply the same -90° yaw offset before the Z-up correction;
        // WMO additionally folds in pitch/roll (here zero), so at zero
        // pitch/roll the two quaternions must match exactly.
        assert!(m2.abs_diff_eq(wmo, 1e-5));
    }

    /// L'aller-retour degres -> rotation -> degres -> rotation est exact, inclinaisons comprises.
    #[test]
    fn degres_de_placement_inverse_placement_rotation() {
        for rot in [[0.0, 45.0, 0.0], [30.0, -18.5, -30.0], [-90.0, 120.0, 0.0], [15.5, -53.0, 14.5], [0.0, 0.0, 90.0]] {
            let r = placement_rotation(rot, "m2");
            let r2 = placement_rotation(degres_de_placement(r), "m2");
            assert!(r.dot(r2).abs() > 0.99999, "{rot:?}");
        }
    }

    /// Un doodad interne debout (quaternion autour du Z local du WMO) dans un WMO tourne reste
    /// debout une fois repasse par les degres de placement (colonnes de l'abbaye de Northshire).
    #[test]
    fn un_doodad_de_wmo_debout_reste_debout() {
        let wmo = placement_rotation([0.0, 73.0, 0.0], "wmo");
        let doodad = Quat::from_rotation_z(1.2);
        let r = placement_rotation(degres_de_placement(wmo * doodad), "m2");
        assert!((r * Vec3::Z).abs_diff_eq(Vec3::Y, 1e-4), "{:?}", r * Vec3::Z);
    }

    /// `monde_vers_scene` est bien la partie lineaire de `to_scene`.
    #[test]
    fn monde_vers_scene_suit_to_scene() {
        let v = Vec3::new(3.0, -5.0, 7.0);
        let attendu = to_scene(v.x, v.y, v.z, 0.0, 0.0);
        assert!((monde_vers_scene() * v).abs_diff_eq(attendu, 1e-4));
    }

    /// TSK-1062 : quatre placements MODF de 3.3.5a (releves par WoWee, `test_placement_transform.cpp`)
    /// avec tangage ou roulis : la boite du WMO, transformee, retombe sur celle que MODF stocke.
    #[test]
    fn un_placement_retombe_dans_la_boite_que_modf_stocke() {
        const ZP: f32 = 32.0 * ADT_TILE_YD;
        let monde = |a: [f32; 3]| [ZP - a[2], ZP - a[0], a[1]];
        let scene = |a: [f32; 3]| {
            let w = monde(a);
            to_scene(w[0], w[1], w[2], 0.0, 0.0)
        };
        type P = ([f32; 3], [f32; 3], [f32; 3], [f32; 3], [f32; 3], [f32; 3]);
        // TSK-1417 : placements releves dans le client (-0.5236 est une coordonnee, pas PI/6).
        #[allow(clippy::approx_constant)]
        let placements: [(&str, P); 4] = [
            ("DUSKWOODCHASMBRIDGE", ([15_705.883, 46.0014, 16_225.463], [0.5, 90.5, -11.0], [-8.2299, -19.2117, -17.0310], [8.3799, 19.2107, 18.3602], [15_697.34, 25.5453, 16_203.028], [15_714.585, 67.7610, 16_247.644])),
            ("ROPEBRIDGE", ([19_629.648, 78.5727, 19_314.91], [-1.5, -89.5, 3.0], [-53.1423, -6.8178, -16.1714], [49.5833, 6.5153, 10.5978], [19_579.6, 60.6812, 19_307.082], [19_683.107, 90.7912, 19_322.697])),
            ("AHN_QIRAJ_COLUMND", ([15_318.519, 1.7197, 26_873.213], [30.0, -18.5, -30.0], [-11.8378, -15.7256, -0.5236], [11.3757, 10.8036, 58.3235], [15_301.054, -9.0389, 26_862.598], [15_351.143, 58.1906, 26_916.166])),
            ("EXTERIOR_PIECE05", ([15_587.403, 17.8275, 26_724.738], [15.5, -53.0, 14.5], [-71.3477, -107.8577, -25.6549], [45.1630, 107.8576, 34.1682], [15_483.358, -44.1994, 26_594.111], [15_708.558, 94.7943, 26_839.803])),
        ];
        for kind in ["wmo", "m2"] {
            for (nom, (pos, rot, lmin, lmax, wmin, wmax)) in placements {
                let r = placement_rotation(rot, kind);
                let centre = scene(pos);
                let (mut bas, mut haut) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
                for i in 0..8 {
                    let c = Vec3::new(if i & 1 != 0 { lmax[0] } else { lmin[0] }, if i & 2 != 0 { lmax[1] } else { lmin[1] }, if i & 4 != 0 { lmax[2] } else { lmin[2] });
                    let p = centre + r * c;
                    bas = bas.min(p);
                    haut = haut.max(p);
                }
                let (a, b) = (scene(wmin), scene(wmax));
                let (abas, ahaut) = (a.min(b), a.max(b));
                assert!(bas.abs_diff_eq(abas, 0.1) && haut.abs_diff_eq(ahaut, 0.1), "{kind} {nom} : {bas:?}..{haut:?} au lieu de {abas:?}..{ahaut:?}");
            }
        }
    }
}
