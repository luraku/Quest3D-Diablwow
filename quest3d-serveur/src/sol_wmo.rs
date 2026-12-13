//! TSK-1427 : sol et murs des cartes d'instance (donjons, raids) pour le serveur local, lus dans la
//! geometrie de collision des WMO du client. Une instance a WMO global (`MPHD` bit 0 du `.wdt`) n'a pas
//! de tuile ADT : son sol n'est que celui du WMO ; une instance a tuiles (Mortemines, Zul'Farrak) a son
//! terrain ADT et les WMO poses par les `MODF` de ses tuiles.
//!
//! Placement (meme formule que le client, `quest3d-world::coords::placement_rotation`, resolue contre les
//! boites `MODF`) : dans les axes du monde WoW,
//! `monde = Rz(rot[1] + 180) * Ry(rot[0]) * Rx(rot[2]) * local * echelle + position`,
//! ou `position` est la position `MODF` convertie (`17066,67 - p[2]`,
//! `17066,67 - p[0]`, `p[1]`). Un WMO global de position nulle reste a l'origine (convention du client et
//! de TrinityCore : les coordonnees du serveur sont alors celles du WMO tourne de 180 degres).

use std::collections::HashMap;

use quest3d_formats::wmo::{WmoGroup, WmoRoot};
use quest3d_mpq::MpqSet;

/// Demi-cote de la grille des cartes (32 tuiles de 533,33 yards).
const ZERO: f32 = 32.0 * 533.333_3;
/// Cote d'une cellule de la grille d'acceleration (yards).
const CELLULE: f32 = 8.0;
/// Pente maximale d'un sol praticable : composante verticale minimale de la normale (environ 55 degres).
const NORMALE_DE_SOL: f32 = 0.57;

type V3 = [f32; 3];

fn sous(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn vect(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn scal(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Rotation d'un placement `MODF` (degres tels que stockes) en matrice 3x3, axes du monde WoW.
pub fn rotation_de_placement(rot: V3) -> [[f32; 3]; 3] {
    let rz = |a: f32| [[a.cos(), -a.sin(), 0.0], [a.sin(), a.cos(), 0.0], [0.0, 0.0, 1.0]];
    let ry = |a: f32| [[a.cos(), 0.0, a.sin()], [0.0, 1.0, 0.0], [-a.sin(), 0.0, a.cos()]];
    let rx = |a: f32| [[1.0, 0.0, 0.0], [0.0, a.cos(), -a.sin()], [0.0, a.sin(), a.cos()]];
    let mul = |a: [[f32; 3]; 3], b: [[f32; 3]; 3]| {
        let mut m = [[0.0; 3]; 3];
        for (i, ligne) in m.iter_mut().enumerate() {
            for (j, c) in ligne.iter_mut().enumerate() {
                *c = (0..3).map(|k| a[i][k] * b[k][j]).sum();
            }
        }
        m
    };
    mul(mul(rz((rot[1] + 180.0).to_radians()), ry(rot[0].to_radians())), rx(rot[2].to_radians()))
}

/// Position `MODF` brute (espace des tuiles) en coordonnees du monde.
pub fn position_de_placement(p: V3) -> V3 {
    [ZERO - p[2], ZERO - p[0], p[1]]
}

/// Transformation d'un WMO pose : rotation, echelle, translation (monde WoW).
#[derive(Debug, Clone, Copy)]
pub struct Pose {
    pub rotation: [[f32; 3]; 3],
    pub echelle: f32,
    pub position: V3,
}

impl Pose {
    pub fn depuis_modf(position_brute: V3, rot: V3, echelle: f32) -> Self {
        let position = if position_brute == [0.0; 3] { [0.0; 3] } else { position_de_placement(position_brute) };
        Self { rotation: rotation_de_placement(rot), echelle, position }
    }

    pub fn appliquer(&self, v: V3) -> V3 {
        let r = &self.rotation;
        let mut o = [0.0; 3];
        for (i, c) in o.iter_mut().enumerate() {
            *c = (r[i][0] * v[0] + r[i][1] * v[1] + r[i][2] * v[2]) * self.echelle + self.position[i];
        }
        o
    }

    fn tourner(&self, v: V3) -> V3 {
        let r = &self.rotation;
        [0, 1, 2].map(|i| r[i][0] * v[0] + r[i][1] * v[1] + r[i][2] * v[2])
    }
}

/// Triangle de collision en coordonnees du monde ; `sol` : praticable (normale vers le haut, pente douce).
#[derive(Debug, Clone, Copy)]
struct Triangle {
    a: V3,
    b: V3,
    c: V3,
    sol: bool,
}

/// Geometrie de collision d'une carte d'instance, rangee dans une grille horizontale.
#[derive(Default)]
pub struct Collision {
    triangles: Vec<Triangle>,
    grille: HashMap<(i32, i32), Vec<u32>>,
    /// Boite englobante (min, max) de toute la geometrie.
    pub boite: Option<(V3, V3)>,
}

fn cellule(x: f32, y: f32) -> (i32, i32) {
    ((x / CELLULE).floor() as i32, (y / CELLULE).floor() as i32)
}

impl Collision {
    pub fn nombre_de_triangles(&self) -> usize {
        self.triangles.len()
    }

    /// Ajoute les triangles de collision du WMO `chemin` (racine et groupes lus dans `archives`), poses par `pose`.
    /// Rend le nombre de triangles ajoutes (0 si le WMO est illisible).
    pub fn ajouter_wmo(&mut self, archives: &MpqSet, chemin: &str, pose: &Pose) -> usize {
        let Some(racine) = archives.read(chemin).and_then(|o| WmoRoot::parse(&o).ok()) else { return 0 };
        let avant = self.triangles.len();
        for i in 0..racine.header.n_groups as usize {
            let Some(g) = archives.read(&racine.chemin_du_groupe(chemin, i)).and_then(|o| WmoGroup::parse(&o).ok()) else { continue };
            self.ajouter_groupe(&g, pose);
        }
        self.triangles.len() - avant
    }

    fn ajouter_groupe(&mut self, g: &WmoGroup, pose: &Pose) {
        let n = if g.polygons.is_empty() { g.indices.len() / 3 } else { g.polygons.len() };
        for i in 0..n {
            if g.polygons.get(i).is_some_and(|p| !p.is_collision()) {
                continue;
            }
            let Some(idx) = g.indices.get(i * 3..i * 3 + 3) else { break };
            let (Some(&va), Some(&vb), Some(&vc)) = (g.vertices.get(idx[0] as usize), g.vertices.get(idx[1] as usize), g.vertices.get(idx[2] as usize)) else { continue };
            let (a, b, c) = (pose.appliquer(va), pose.appliquer(vb), pose.appliquer(vc));
            let normale = vect(sous(b, a), sous(c, a));
            let longueur = scal(normale, normale).sqrt();
            if longueur < 1e-6 {
                continue;
            }
            // Sens de la face : celui des normales de sommets (`MONR`) quand le groupe en a ; l'ordre des
            // sommets seul ne dit pas toujours le dessus.
            let nz = normale[2] / longueur;
            let haut = match (g.normals.get(idx[0] as usize), g.normals.get(idx[1] as usize), g.normals.get(idx[2] as usize)) {
                (Some(na), Some(nb), Some(nc)) => pose.tourner([na[0] + nb[0] + nc[0], na[1] + nb[1] + nc[1], na[2] + nb[2] + nc[2]])[2] > 0.0,
                _ => nz > 0.0,
            };
            let sol = nz.abs() >= NORMALE_DE_SOL && haut;
            self.ajouter_triangle(Triangle { a, b, c, sol });
        }
    }

    fn ajouter_triangle(&mut self, t: Triangle) {
        let id = self.triangles.len() as u32;
        let min = [0, 1, 2].map(|k| t.a[k].min(t.b[k]).min(t.c[k]));
        let max = [0, 1, 2].map(|k| t.a[k].max(t.b[k]).max(t.c[k]));
        let (c0, c1) = (cellule(min[0], min[1]), cellule(max[0], max[1]));
        for cx in c0.0..=c1.0 {
            for cy in c0.1..=c1.1 {
                self.grille.entry((cx, cy)).or_default().push(id);
            }
        }
        self.boite = Some(match self.boite {
            None => (min, max),
            Some((a, b)) => ([0, 1, 2].map(|k| a[k].min(min[k])), [0, 1, 2].map(|k| b[k].max(max[k]))),
        });
        self.triangles.push(t);
    }

    /// Hauteurs des sols praticables a la verticale de `(x, y)`, dans l'ordre croissant.
    pub fn sols(&self, x: f32, y: f32) -> Vec<f32> {
        let mut h: Vec<f32> = self
            .grille
            .get(&cellule(x, y))
            .into_iter()
            .flatten()
            .map(|&i| self.triangles[i as usize])
            .filter(|t| t.sol)
            .filter_map(|t| hauteur_sur_le_triangle(&t, x, y))
            .collect();
        h.sort_by(f32::total_cmp);
        h.dedup_by(|a, b| (*a - *b).abs() < 0.05);
        h
    }

    /// Le segment `p`-`q` traverse-t-il un triangle (mur, plafond, sol) ?
    pub fn coupe(&self, p: V3, q: V3) -> bool {
        let (c0, c1) = (cellule(p[0].min(q[0]), p[1].min(q[1])), cellule(p[0].max(q[0]), p[1].max(q[1])));
        let mut vus = std::collections::HashSet::new();
        for cx in c0.0..=c1.0 {
            for cy in c0.1..=c1.1 {
                for &i in self.grille.get(&(cx, cy)).into_iter().flatten() {
                    if vus.insert(i) && segment_triangle(p, q, &self.triangles[i as usize]) {
                        return true;
                    }
                }
            }
        }
        false
    }
}

/// Hauteur du plan du triangle a la verticale de `(x, y)` si le point s'y projette.
fn hauteur_sur_le_triangle(t: &Triangle, x: f32, y: f32) -> Option<f32> {
    let (a, b, c) = (t.a, t.b, t.c);
    let d = (b[1] - c[1]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[1] - c[1]);
    if d.abs() < 1e-9 {
        return None;
    }
    let l1 = ((b[1] - c[1]) * (x - c[0]) + (c[0] - b[0]) * (y - c[1])) / d;
    let l2 = ((c[1] - a[1]) * (x - c[0]) + (a[0] - c[0]) * (y - c[1])) / d;
    let l3 = 1.0 - l1 - l2;
    const E: f32 = -1e-4;
    (l1 >= E && l2 >= E && l3 >= E).then(|| l1 * a[2] + l2 * b[2] + l3 * c[2])
}

/// Moller-Trumbore borne au segment.
fn segment_triangle(p: V3, q: V3, t: &Triangle) -> bool {
    let d = sous(q, p);
    let (e1, e2) = (sous(t.b, t.a), sous(t.c, t.a));
    let h = vect(d, e2);
    let a = scal(e1, h);
    if a.abs() < 1e-8 {
        return false;
    }
    let f = 1.0 / a;
    let s = sous(p, t.a);
    let u = f * scal(s, h);
    if !(0.0..=1.0).contains(&u) {
        return false;
    }
    let qv = vect(s, e1);
    let v = f * scal(d, qv);
    if v < 0.0 || u + v > 1.0 {
        return false;
    }
    let k = f * scal(e2, qv);
    (1e-4..=1.0 - 1e-4).contains(&k)
}

/// Ce qu'un `.wdt` dit d'une carte : WMO global (chemin, position brute, rotation) et tuiles presentes.
#[derive(Debug, Default, Clone)]
pub struct Wdt {
    pub drapeaux: u32,
    pub wmo_global: Option<(String, V3, V3)>,
    /// Tuiles `(tx, ty)` du chunk `MAIN` (64 x 64, drapeau bit 0), dans la convention de `Sol` : le
    /// fichier est `Carte_{ty}_{tx}.adt` (`tuile_du_point`).
    pub tuiles: Vec<(i32, i32)>,
}

pub fn lire_wdt(o: &[u8]) -> Wdt {
    let u32_ = |d: &[u8], k: usize| u32::from_le_bytes([d[k], d[k + 1], d[k + 2], d[k + 3]]);
    let f32_ = |d: &[u8], k: usize| f32::from_bits(u32_(d, k));
    let mut w = Wdt::default();
    let mut nom = None;
    let mut placement = None;
    let mut i = 0;
    while i + 8 <= o.len() {
        let taille = u32_(o, i + 4) as usize;
        let debut = i + 8;
        if debut + taille > o.len() {
            break;
        }
        let corps = &o[debut..debut + taille];
        match &o[i..i + 4] {
            b"DHPM" if taille >= 4 => w.drapeaux = u32_(corps, 0),
            b"NIAM" => {
                for (k, e) in corps.as_chunks::<8>().0.iter().enumerate() {
                    if u32_(e, 0) & 1 != 0 {
                        // Entree k = ligne * 64 + colonne ; le fichier est `Carte_<colonne>_<ligne>.adt`.
                        w.tuiles.push(((k / 64) as i32, (k % 64) as i32));
                    }
                }
            }
            b"OMWM" if taille > 0 => {
                let fin = corps.iter().position(|&b| b == 0).unwrap_or(corps.len());
                if fin > 0 {
                    nom = Some(String::from_utf8_lossy(&corps[..fin]).into_owned());
                }
            }
            b"FDOM" if taille >= 64 => placement = Some(([f32_(corps, 8), f32_(corps, 12), f32_(corps, 16)], [f32_(corps, 20), f32_(corps, 24), f32_(corps, 28)])),
            _ => {}
        }
        i = debut + taille;
    }
    if let (Some(n), Some((p, r)), true) = (nom, placement, w.drapeaux & 1 != 0) {
        w.wmo_global = Some((n, p, r));
    }
    w
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_triangle_porte_son_sol_et_coupe_un_segment() {
        let mut c = Collision::default();
        c.ajouter_triangle(Triangle { a: [0.0, 0.0, 5.0], b: [10.0, 0.0, 5.0], c: [0.0, 10.0, 5.0], sol: true });
        // Un mur vertical en x = 20.
        c.ajouter_triangle(Triangle { a: [20.0, -10.0, 0.0], b: [20.0, 10.0, 0.0], c: [20.0, 0.0, 20.0], sol: false });
        assert_eq!(c.sols(2.0, 2.0), vec![5.0]);
        assert!(c.sols(9.0, 9.0).is_empty(), "hors du triangle");
        assert!(c.coupe([15.0, 0.0, 5.0], [25.0, 0.0, 5.0]), "le mur coupe");
        assert!(!c.coupe([15.0, 0.0, 5.0], [19.0, 0.0, 5.0]));
        assert!(c.coupe([2.0, 2.0, 6.0], [2.0, 2.0, 4.0]), "le sol coupe un segment vertical");
    }

    #[test]
    fn la_pose_suit_la_convention_du_client() {
        // Rotation nulle : le WMO est tourne de 180 degres autour de Z.
        let p = Pose::depuis_modf([0.0; 3], [0.0; 3], 1.0);
        let v = p.appliquer([10.0, 5.0, 3.0]);
        assert!((v[0] + 10.0).abs() < 1e-4 && (v[1] + 5.0).abs() < 1e-4 && (v[2] - 3.0).abs() < 1e-4, "{v:?}");
        // Position brute convertie comme `adt_placement_to_world`.
        let q = Pose::depuis_modf([100.0, 20.0, 200.0], [0.0, 180.0, 0.0], 1.0);
        let o = q.appliquer([0.0; 3]);
        assert!((o[0] - (ZERO - 200.0)).abs() < 1e-2 && (o[1] - (ZERO - 100.0)).abs() < 1e-2 && (o[2] - 20.0).abs() < 1e-4);
        let w = q.appliquer([1.0, 0.0, 0.0]);
        assert!((w[0] - o[0] - 1.0).abs() < 1e-4, "lacet de 180 + 180 : axe x conserve");
    }
}
