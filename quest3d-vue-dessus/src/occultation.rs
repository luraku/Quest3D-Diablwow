//! Occultants entre la camera du dessus et le joueur (etude § 4.1 et § 4.2) : arbres et groupes
//! WMO dont la boite coupe le cylindre camera-poitrine (rayon 1,2 yd) ou les segments vers les
//! pieds et la tete. Calcul analytique segment-boite, a 10 Hz, avec hysteresis.

use bevy::prelude::*;

/// Rayon du cylindre camera-poitrine (yd).
pub const RAYON_CYLINDRE: f32 = 1.2;
/// Rayon autour du joueur ou l'on cherche les occultants (yd).
pub const RAYON_CANDIDATS: f32 = 40.0;
/// Demi-diagonale minimale de la boite d'un decor M2 candidat (yd) : les doodads des WMO
/// (cheminees, enseignes) sont choisis par leur propre boite, ils ne sont pas rattaches a leur groupe.
pub const RAYON_MIN_DOODAD: f32 = 1.0;
/// Periode de la selection (s) : 10 Hz.
pub const PERIODE_S: f32 = 0.1;
/// Hauteurs des points vises au-dessus des pieds : pieds, poitrine, tete.
pub const HAUTEUR_PIEDS: f32 = 0.1;
pub const HAUTEUR_POITRINE: f32 = 1.0;
pub const HAUTEUR_TETE: f32 = 2.0;

/// Boite monde (alignee sur les axes, conservatrice) d'une boite locale transformee : les huit
/// coins (copie de `wmo_group_world_aabb` du binaire, privee).
pub fn boite_monde(gt: &GlobalTransform, min: Vec3, max: Vec3) -> (Vec3, Vec3) {
    let mut a = Vec3::splat(f32::MAX);
    let mut b = Vec3::splat(f32::MIN);
    for i in 0..8 {
        let coin = Vec3::new(
            if i & 1 == 0 { min.x } else { max.x },
            if i & 2 == 0 { min.y } else { max.y },
            if i & 4 == 0 { min.z } else { max.z },
        );
        let p = gt.transform_point(coin);
        a = a.min(p);
        b = b.max(p);
    }
    (a, b)
}

/// Le segment `a`-`b` traverse-t-il la boite (methode des dalles) ?
pub fn segment_coupe_boite(a: Vec3, b: Vec3, min: Vec3, max: Vec3) -> bool {
    let d = b - a;
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for k in 0..3 {
        if d[k].abs() < 1e-8 {
            if a[k] < min[k] || a[k] > max[k] {
                return false;
            }
            continue;
        }
        let (mut ta, mut tb) = ((min[k] - a[k]) / d[k], (max[k] - a[k]) / d[k]);
        if ta > tb {
            std::mem::swap(&mut ta, &mut tb);
        }
        t0 = t0.max(ta);
        t1 = t1.min(tb);
        if t0 > t1 {
            return false;
        }
    }
    true
}

/// Distance horizontale (plan XZ) d'un point a une boite (0 dedans).
pub fn distance_horizontale(p: Vec3, min: Vec3, max: Vec3) -> f32 {
    let dx = (min.x - p.x).max(0.0).max(p.x - max.x);
    let dz = (min.z - p.z).max(0.0).max(p.z - max.z);
    (dx * dx + dz * dz).sqrt()
}

/// La boite contient-elle le point ?
pub fn contient(min: Vec3, max: Vec3, p: Vec3) -> bool {
    p.cmpge(min).all() && p.cmple(max).all()
}

/// La boite cache-t-elle le joueur (pieds a `pieds`) vu de `camera` ? Cylindre camera-poitrine
/// (boite elargie du rayon), plus les segments vers les pieds et la tete.
pub fn occulte(camera: Vec3, pieds: Vec3, min: Vec3, max: Vec3) -> bool {
    let poitrine = pieds + Vec3::Y * HAUTEUR_POITRINE;
    let r = Vec3::splat(RAYON_CYLINDRE);
    segment_coupe_boite(camera, poitrine, min - r, max + r)
        || segment_coupe_boite(camera, pieds + Vec3::Y * HAUTEUR_PIEDS, min, max)
        || segment_coupe_boite(camera, pieds + Vec3::Y * HAUTEUR_TETE, min, max)
}

/// Un groupe WMO sur ou dans lequel se tient le joueur (sol, pont, place) n'est pas un occultant :
/// le masquer ferait disparaitre le sol sous ses pieds. Les vrais interieurs repassent en vue normale.
pub fn porte_le_joueur(pieds: Vec3, min: Vec3, max: Vec3) -> bool {
    contient(min, max, pieds + Vec3::Y * HAUTEUR_PIEDS)
}

/// Hysteresis d'un occultant : marque apres 2 tests positifs de suite, demarque apres 3 negatifs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Hysteresis {
    pub marque: bool,
    suite: u8,
}

impl Hysteresis {
    pub fn maj(&mut self, touche: bool) -> bool {
        if touche == self.marque {
            self.suite = 0;
            return self.marque;
        }
        self.suite += 1;
        if self.suite >= if touche { 2 } else { 3 } {
            self.marque = touche;
            self.suite = 0;
        }
        self.marque
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_arbre_entre_camera_et_joueur_est_occultant() {
        let pieds = Vec3::ZERO;
        let camera = Vec3::new(0.0, 18.0, 12.6);
        // Houppier a mi-chemin.
        assert!(occulte(camera, pieds, Vec3::new(-2.0, 6.0, 4.0), Vec3::new(2.0, 12.0, 8.0)));
        // Arbre a cote, a 6 yd du segment.
        assert!(!occulte(camera, pieds, Vec3::new(6.0, 0.0, 4.0), Vec3::new(9.0, 12.0, 8.0)));
        // Derriere le joueur (au nord) : ne cache rien.
        assert!(!occulte(camera, pieds, Vec3::new(-3.0, 0.0, -10.0), Vec3::new(3.0, 12.0, -4.0)));
        // Le cylindre de 1,2 yd attrape un tronc qui frole le segment.
        assert!(occulte(camera, pieds, Vec3::new(1.0, 0.0, 6.0), Vec3::new(1.5, 14.0, 6.5)));
    }

    #[test]
    fn le_segment_et_la_boite() {
        let (min, max) = (Vec3::splat(-1.0), Vec3::splat(1.0));
        assert!(segment_coupe_boite(Vec3::new(-5.0, 0.0, 0.0), Vec3::new(5.0, 0.0, 0.0), min, max));
        assert!(!segment_coupe_boite(Vec3::new(-5.0, 2.0, 0.0), Vec3::new(5.0, 2.0, 0.0), min, max));
        assert!(!segment_coupe_boite(Vec3::new(-5.0, 0.0, 0.0), Vec3::new(-2.0, 0.0, 0.0), min, max), "s'arrete avant");
        assert!(segment_coupe_boite(Vec3::ZERO, Vec3::new(0.0, 9.0, 0.0), min, max), "part de dedans");
    }

    #[test]
    fn le_sol_sous_le_joueur_n_est_pas_masque() {
        let pieds = Vec3::new(0.0, 5.0, 0.0);
        assert!(porte_le_joueur(pieds, Vec3::new(-10.0, 0.0, -10.0), Vec3::new(10.0, 8.0, 10.0)));
        assert!(!porte_le_joueur(pieds, Vec3::new(-10.0, 0.0, 3.0), Vec3::new(10.0, 8.0, 10.0)));
    }

    #[test]
    fn la_boite_monde_suit_la_rotation() {
        let gt = GlobalTransform::from(Transform::from_xyz(10.0, 0.0, 0.0).with_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2)));
        let (a, b) = boite_monde(&gt, Vec3::new(0.0, 0.0, 0.0), Vec3::new(4.0, 1.0, 1.0));
        assert!((a - Vec3::new(10.0, 0.0, -4.0)).length() < 1e-4 && (b - Vec3::new(11.0, 1.0, 0.0)).length() < 1e-4, "{a} {b}");
        assert!((distance_horizontale(Vec3::new(14.0, 50.0, 0.0), a, b) - 3.0).abs() < 1e-4);
    }

    #[test]
    fn l_hysteresis_marque_apres_2_et_demarque_apres_3() {
        let mut h = Hysteresis::default();
        assert!(!h.maj(true));
        assert!(!h.maj(false), "remet a zero");
        assert!(!h.maj(true));
        assert!(h.maj(true));
        assert!(h.maj(false) && h.maj(false));
        assert!(!h.maj(false));
    }
}
