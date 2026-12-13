//! TSK-1066 -- os panneaux des M2 : les halos des lampes, lampadaires et torches sont des quads
//! rattaches a un os marque panneau (`M2Bone.flags & 0x8`), que le client tourne vers la camera.
//! Fusionnes au maillage statique, ils restaient des plans fixes. Ici, les triangles de ces os
//! sont separes du reste, exprimes autour du pivot de l'os, et orientes chaque image.
//!
//! Le maillage d'un decor reste dans le repere du M2 (X devant, Y gauche, Z haut) ; la racine du
//! decor porte la rotation de pose. Un panneau tourne donc son axe +X vers la camera, Z en haut.

use bevy::prelude::*;
use quest3d_formats::m2::FullMeshGeometry;

/// Drapeau d'os « panneau spherique ».
pub const OS_PANNEAU: u32 = 0x8;
/// TSK-1191 : panneaux cylindriques, axe verrouille X, Y ou Z (wowdev M2 bone flags 0x10/0x20/0x40).
const OS_CYLINDRIQUES: [(u32, Vec3); 3] = [(0x10, Vec3::X), (0x20, Vec3::Y), (0x40, Vec3::Z)];
const OS_PANNEAUX: u32 = OS_PANNEAU | 0x10 | 0x20 | 0x40;

/// Au-dela, un halo n'est plus reoriente (invisible ou minuscule) : cout borne en ville.
const PORTEE_D_ORIENTATION: f32 = 150.0;

/// Un quad (ou groupe de quads) d'un os panneau, sommets relatifs au pivot de l'os.
#[derive(Debug, Clone)]
pub struct GeometrieDePanneau {
    pub pivot: [f32; 3],
    /// Normale du halo au repos (somme des normales de ses triangles), dans le repere du M2.
    pub normale: [f32; 3],
    /// Drapeaux de l'os (spherique ou axe verrouille).
    pub drapeaux: u32,
    pub geometrie: FullMeshGeometry,
}

/// Le panneau a orienter vers la camera (son `Transform` est dans le repere du M2) ; `repos` est
/// le repere (normale, cote, haut) du halo tel que dessine, que l'on amene face a la camera.
#[derive(Component, Debug, Clone, Copy)]
pub struct PanneauM2 {
    pub repos: Quat,
    /// Axe autour duquel seul le panneau tourne (cylindrique) ; `None` : spherique.
    pub verrou: Option<Vec3>,
}

impl PanneauM2 {
    pub fn depuis_la_normale(normale: [f32; 3], drapeaux: u32) -> Self {
        let verrou = OS_CYLINDRIQUES.iter().find(|(b, _)| drapeaux & OS_PANNEAU == 0 && drapeaux & b != 0).map(|(_, a)| *a);
        Self { repos: rotation_vers(Vec3::from(normale)).unwrap_or(Quat::IDENTITY), verrou }
    }

    /// Rotation (repere du M2) du panneau pour une camera en `vers_camera` (depuis le pivot).
    /// Spherique : la face du halo vers la camera. Cylindrique : rotation autour de l'axe seul, qui
    /// amene l'axe X de l'os vers la camera projetee (un disque de runes au sol reste a plat).
    pub fn orientation(&self, vers_camera: Vec3) -> Option<Quat> {
        let Some(a) = self.verrou else { return rotation_vers(vers_camera).map(|r| r * self.repos.inverse()) };
        let plan = |v: Vec3| (v - a * v.dot(a)).try_normalize();
        let reference = if a.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        Some(Quat::from_rotation_arc(plan(reference)?, plan(vers_camera)?))
    }
}

/// Normale d'un groupe de triangles : somme des produits vectoriels, orientee comme les normales
/// des sommets (face visible) ; +X a defaut.
fn normale_du_groupe(g: &FullMeshGeometry) -> [f32; 3] {
    let p = |i: u32| Vec3::from(g.positions[i as usize]);
    let mut n = Vec3::ZERO;
    for t in g.indices.as_chunks::<3>().0.iter() {
        n += (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0]));
    }
    let sommets: Vec3 = g.normals.iter().map(|v| Vec3::from(*v)).sum();
    if n.dot(sommets) < 0.0 {
        n = -n;
    }
    n.try_normalize().unwrap_or(Vec3::X).to_array()
}

/// Os dominant d'un sommet (plus fort poids).
fn os_dominant(geo: &FullMeshGeometry, v: usize) -> Option<u16> {
    let (poids, os) = (geo.bone_weights.get(v)?, geo.bone_indices.get(v)?);
    let k = (0..4).max_by(|&a, &b| poids[a].total_cmp(&poids[b]))?;
    (poids[k] > 0.0).then_some(os[k])
}

/// Separe les triangles des os panneaux (`os` : drapeaux et pivot de chaque os du modele). Rend
/// `None` sans panneau ; sinon le reste du maillage et un groupe par os panneau.
pub fn separer_les_panneaux(geo: &FullMeshGeometry, os: &[(u32, [f32; 3])]) -> Option<(FullMeshGeometry, Vec<GeometrieDePanneau>)> {
    let est_panneau = |b: u16| os.get(b as usize).is_some_and(|(drapeaux, _)| drapeaux & OS_PANNEAUX != 0);
    let mut reste = Vec::with_capacity(geo.indices.len());
    let mut par_os: std::collections::BTreeMap<u16, Vec<u32>> = Default::default();
    for tri in geo.indices.as_chunks::<3>().0.iter() {
        let dominants: Vec<Option<u16>> = tri.iter().map(|&v| os_dominant(geo, v as usize)).collect();
        match dominants[0] {
            Some(b) if est_panneau(b) && dominants.iter().all(|d| *d == Some(b)) => par_os.entry(b).or_default().extend_from_slice(tri),
            _ => reste.extend_from_slice(tri),
        }
    }
    if par_os.is_empty() {
        return None;
    }
    let mut panneaux = Vec::new();
    for (b, indices) in par_os {
        let (drapeaux, pivot) = os[b as usize];
        let mut nouveaux: std::collections::HashMap<u32, u32> = Default::default();
        let mut g = FullMeshGeometry {
            positions: Vec::new(),
            normals: Vec::new(),
            uvs: Vec::new(),
            uv2s: Vec::new(),
            bone_weights: Vec::new(),
            bone_indices: Vec::new(),
            indices: Vec::with_capacity(indices.len()),
        };
        for v in indices {
            let i = *nouveaux.entry(v).or_insert_with(|| {
                let v = v as usize;
                let p = geo.positions[v];
                g.positions.push([p[0] - pivot[0], p[1] - pivot[1], p[2] - pivot[2]]);
                g.normals.push(geo.normals.get(v).copied().unwrap_or([1.0, 0.0, 0.0]));
                g.uvs.push(geo.uvs.get(v).copied().unwrap_or_default());
                g.uv2s.push(geo.uv2s.get(v).copied().unwrap_or_default());
                g.bone_weights.push([1.0, 0.0, 0.0, 0.0]);
                g.bone_indices.push([0; 4]);
                (g.positions.len() - 1) as u32
            });
            g.indices.push(i);
        }
        let normale = normale_du_groupe(&g);
        panneaux.push(GeometrieDePanneau { pivot, normale, drapeaux, geometrie: g });
    }
    let reste = FullMeshGeometry { indices: reste, ..geo.clone() };
    Some((reste, panneaux))
}

/// Rotation (repere local du M2) qui tourne l'axe +X vers `direction`, Z au plus pres du haut.
pub fn rotation_vers(direction: Vec3) -> Option<Quat> {
    let x = direction.try_normalize()?;
    let y = Vec3::Z.cross(x).try_normalize().unwrap_or(Vec3::Y);
    let z = x.cross(y);
    Some(Quat::from_mat3(&Mat3::from_cols(x, y, z)))
}

/// Oriente chaque panneau vers la camera principale, dans le repere de son parent.
pub fn orienter_les_panneaux_system(
    camera: Query<&GlobalTransform, With<crate::split_screen::PrimaryCamera>>,
    parents: Query<&GlobalTransform, Without<PanneauM2>>,
    mut panneaux: Query<(&mut Transform, &ChildOf, &PanneauM2)>,
) {
    let Some(cam) = camera.iter().next().map(|c| c.translation()) else { return };
    for (mut t, parent, panneau) in &mut panneaux {
        let Ok(gp) = parents.get(parent.parent()) else { continue };
        if gp.translation().distance_squared(cam) > PORTEE_D_ORIENTATION * PORTEE_D_ORIENTATION {
            continue;
        }
        let local = gp.affine().inverse().transform_point3(cam);
        if let Some(r) = panneau.orientation(local - t.translation) {
            if t.rotation.angle_between(r) > 1e-3 {
                t.rotation = r;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad(os: u16, x: f32) -> FullMeshGeometry {
        FullMeshGeometry {
            positions: vec![[x, -1.0, 9.0], [x, 1.0, 9.0], [x, 1.0, 11.0], [x, -1.0, 11.0]],
            normals: vec![[1.0, 0.0, 0.0]; 4],
            uvs: vec![[0.0, 0.0]; 4],
            uv2s: vec![[0.0, 0.0]; 4],
            bone_weights: vec![[1.0, 0.0, 0.0, 0.0]; 4],
            bone_indices: vec![[os, 0, 0, 0]; 4],
            indices: vec![0, 1, 2, 0, 2, 3],
        }
    }

    /// Le quad d'un os panneau sort du maillage, recentre sur le pivot ; le reste reste en place.
    #[test]
    fn les_triangles_d_un_os_panneau_sont_separes_autour_du_pivot() {
        let os = [(0u32, [0.0, 0.0, 0.0]), (OS_PANNEAU, [0.0, 0.0, 10.0])];
        assert!(separer_les_panneaux(&quad(0, 0.0), &os).is_none());
        let mut geo = quad(1, 0.0);
        let poteau = quad(0, 0.5);
        let decalage = geo.positions.len() as u32;
        geo.positions.extend(poteau.positions);
        geo.normals.extend(poteau.normals);
        geo.uvs.extend(poteau.uvs);
        geo.uv2s.extend(poteau.uv2s);
        geo.bone_weights.extend(poteau.bone_weights);
        geo.bone_indices.extend(poteau.bone_indices);
        geo.indices.extend(poteau.indices.iter().map(|i| i + decalage));
        let (reste, panneaux) = separer_les_panneaux(&geo, &os).unwrap();
        assert_eq!(reste.indices.len(), 6);
        assert!(reste.indices.iter().all(|&i| i >= decalage));
        assert_eq!(panneaux.len(), 1);
        assert_eq!(panneaux[0].pivot, [0.0, 0.0, 10.0]);
        assert_eq!(panneaux[0].geometrie.positions[0], [0.0, -1.0, -1.0]);
        assert_eq!(panneaux[0].geometrie.indices.len(), 6);
        // Quad dans le plan YZ, normales des sommets vers +X.
        let n = Vec3::from(panneaux[0].normale);
        assert!((n - Vec3::X).length() < 1e-5, "{n:?}");
    }

    /// Un halo dessine face a +Y, tourne vers une camera en -X, lui presente sa face.
    #[test]
    fn la_normale_du_halo_suit_la_camera() {
        let p = PanneauM2::depuis_la_normale([0.0, 1.0, 0.0], OS_PANNEAU);
        let r = p.orientation(Vec3::new(-4.0, 0.0, 0.0)).unwrap();
        assert!((r * Vec3::Y - Vec3::NEG_X).length() < 1e-5);
        assert!((r * Vec3::Z - Vec3::Z).length() < 1e-5);
    }

    /// TSK-1191 : un os cylindrique (axe Z verrouille, 0x40) est separe comme un panneau, et ne tourne
    /// qu'autour de Z : une camera au-dessus ne le couche pas.
    #[test]
    fn le_panneau_cylindrique_ne_tourne_qu_autour_de_son_axe() {
        let os = [(0u32, [0.0, 0.0, 0.0]), (0x40, [0.0, 0.0, 10.0])];
        let (_, panneaux) = separer_les_panneaux(&quad(1, 0.0), &os).expect("os cylindrique separe");
        assert_eq!(panneaux[0].drapeaux, 0x40);
        let p = PanneauM2::depuis_la_normale(panneaux[0].normale, panneaux[0].drapeaux);
        assert_eq!(p.verrou, Some(Vec3::Z));
        let r = p.orientation(Vec3::new(1.0, 1.0, 50.0)).unwrap();
        assert!((r * Vec3::Z - Vec3::Z).length() < 1e-5, "l'axe reste vertical");
        assert!((r * Vec3::X - Vec3::new(1.0, 1.0, 0.0).normalize()).length() < 1e-5);
        // Un disque au sol (normale +Z) sur un os cylindrique Z reste a plat.
        let sol = PanneauM2::depuis_la_normale([0.0, 0.0, 1.0], 0x40);
        assert!((sol.orientation(Vec3::new(-3.0, 2.0, 10.0)).unwrap() * Vec3::Z - Vec3::Z).length() < 1e-5);
        assert_eq!(PanneauM2::depuis_la_normale([1.0, 0.0, 0.0], OS_PANNEAU | 0x40).verrou, None, "0x8 l'emporte");
    }

    /// L'axe +X du panneau pointe vers la camera, le haut reste vers +Z.
    #[test]
    fn le_panneau_regarde_la_camera() {
        let r = rotation_vers(Vec3::new(0.0, 5.0, 0.0)).unwrap();
        assert!((r * Vec3::X - Vec3::Y).length() < 1e-5);
        assert!((r * Vec3::Z - Vec3::Z).length() < 1e-5);
        let r = rotation_vers(Vec3::new(-3.0, 0.0, 4.0)).unwrap();
        assert!((r * Vec3::X - Vec3::new(-0.6, 0.0, 0.8)).length() < 1e-5);
        assert!(rotation_vers(Vec3::ZERO).is_none());
    }
}
