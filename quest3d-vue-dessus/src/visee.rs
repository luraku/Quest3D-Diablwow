//! Etape E2 (etude § 3.1 et § 3.2) : visee assistee au stick droit (decision 6, active par defaut) et debit des
//! `MSG_MOVE_SET_FACING` envoyes en mouvement.

use std::f32::consts::{PI, TAU};

use bevy::prelude::*;

/// Portee de la visee assistee (yd), celle de `TargetNearestEnemy`.
pub const PORTEE: f32 = 30.0;
/// Demi-cone dans lequel une nouvelle cible est choisie.
pub const CONE: f32 = 30.0 * PI / 180.0;
/// Demi-cone dans lequel la cible douce est gardee (evite de sauter d'une cible a l'autre).
pub const CONE_DOUX: f32 = 45.0 * PI / 180.0;
/// `SET_FACING` en mouvement : au-dela de cet ecart (rad) avec la derniere orientation annoncee...
pub const ECART_FACING: f32 = 0.1;
/// ... et au plus une fois par periode (s).
pub const PERIODE_FACING_S: f32 = 0.1;

/// Ecart angulaire absolu entre deux angles (rad), dans [0, PI].
pub fn ecart(a: f32, b: f32) -> f32 {
    ((a - b + PI).rem_euclid(TAU) - PI).abs()
}

/// Angle (rad) entre la visee et la direction de `origine` vers `point`, dans le plan horizontal.
fn angle_plan(origine: Vec3, visee: Vec3, point: Vec3) -> Option<(f32, f32)> {
    let d = Vec2::new(point.x - origine.x, point.z - origine.z);
    let v = Vec2::new(visee.x, visee.z).normalize_or_zero();
    let distance = d.length();
    if v == Vec2::ZERO {
        return None;
    }
    let angle = if distance < 1e-3 { 0.0 } else { v.angle_to(d / distance).abs() };
    Some((angle, distance))
}

/// Score de visee : plus petit = plus pertinent (angle et distance ramenes a leur borne).
pub fn score(angle: f32, distance: f32) -> f32 {
    angle / CONE + distance / PORTEE
}

/// Cible de la visee assistee : la cible douce `douce` est gardee tant qu'elle reste a portee dans le cone de
/// [`CONE_DOUX`] ; sinon la candidate de plus petit [`score`] dans le cone de [`CONE`], `None` s'il n'y en a pas.
pub fn choisir_la_cible<T: Copy + PartialEq>(origine: Vec3, visee: Vec3, candidats: &[(T, Vec3)], douce: Option<T>) -> Option<T> {
    let mesures = candidats.iter().filter_map(|(id, p)| angle_plan(origine, visee, *p).map(|(a, d)| (*id, a, d))).filter(|(_, _, d)| *d <= PORTEE);
    if let Some(g) = douce {
        if mesures.clone().any(|(id, a, _)| id == g && a <= CONE_DOUX) {
            return Some(g);
        }
    }
    mesures.filter(|(_, a, _)| *a <= CONE).min_by(|x, y| score(x.1, x.2).total_cmp(&score(y.1, y.2))).map(|(id, _, _)| id)
}

/// Debit des `SET_FACING` en mouvement (etude § 3.1) : le serveur extrapole sinon l'ancienne direction jusqu'au
/// battement suivant (0,5 s). Le depart (`START_FORWARD`) porte deja l'orientation : rien a l'image du depart.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DebitOrientation {
    annoncee: Option<f32>,
    depuis: f32,
}

impl DebitOrientation {
    /// Rend vrai quand un `SET_FACING` doit partir a cette image.
    pub fn maj(&mut self, orientation: f32, en_mouvement: bool, dt: f32) -> bool {
        self.depuis += dt;
        if !en_mouvement {
            self.annoncee = None;
            return false;
        }
        let Some(a) = self.annoncee else {
            self.annoncee = Some(orientation);
            self.depuis = 0.0;
            return false;
        };
        if ecart(orientation, a) > ECART_FACING && self.depuis >= PERIODE_FACING_S {
            self.annoncee = Some(orientation);
            self.depuis = 0.0;
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NORD: Vec3 = Vec3::NEG_Z;

    #[test]
    fn le_score_prefere_l_axe_puis_la_proximite() {
        // A : dans l'axe a 20 yd ; B : 20 degres a 8 yd ; C : 40 degres a 5 yd (hors cone) ; D : dans l'axe a 35 yd.
        let a = Vec3::new(0.0, 0.0, -20.0);
        let b = Vec3::new(8.0 * 20f32.to_radians().sin(), 0.0, -8.0 * 20f32.to_radians().cos());
        let c = Vec3::new(5.0 * 40f32.to_radians().sin(), 0.0, -5.0 * 40f32.to_radians().cos());
        let d = Vec3::new(0.0, 0.0, -35.0);
        let cands = [(1, a), (2, b), (3, c), (4, d)];
        // score A = 0 + 0,67 ; B = 0,67 + 0,27 = 0,93 : A l'emporte.
        assert_eq!(choisir_la_cible(Vec3::ZERO, NORD, &cands, None), Some(1));
        assert_eq!(choisir_la_cible(Vec3::ZERO, NORD, &[(2, b), (3, c), (4, d)], None), Some(2));
        assert_eq!(choisir_la_cible(Vec3::ZERO, NORD, &[(3, c), (4, d)], None), None, "hors cone ou hors portee");
        assert_eq!(choisir_la_cible(Vec3::ZERO, Vec3::ZERO, &cands, None), None, "sans visee");
        assert!((score(CONE, PORTEE) - 2.0).abs() < 1e-6);
    }

    #[test]
    fn la_cible_douce_tient_jusqu_a_45_degres() {
        let pres = Vec3::new(0.0, 0.0, -10.0);
        let cote = Vec3::new(10.0 * 40f32.to_radians().sin(), 0.0, -10.0 * 40f32.to_radians().cos());
        let cands = [(1, pres), (2, cote)];
        assert_eq!(choisir_la_cible(Vec3::ZERO, NORD, &cands, Some(2)), Some(2), "40 degres : gardee");
        let loin = Vec3::new(10.0 * 50f32.to_radians().sin(), 0.0, -10.0 * 50f32.to_radians().cos());
        assert_eq!(choisir_la_cible(Vec3::ZERO, NORD, &[(1, pres), (2, loin)], Some(2)), Some(1), "50 degres : lachee");
        assert_eq!(choisir_la_cible(Vec3::ZERO, NORD, &[(1, pres)], Some(9)), Some(1), "douce disparue");
    }

    #[test]
    fn le_set_facing_part_au_plus_a_10_hz_au_dela_de_0_1_rad() {
        let mut d = DebitOrientation::default();
        assert!(!d.maj(0.0, false, 0.016), "a l'arret : rien (send_movement_system s'en charge)");
        assert!(!d.maj(0.0, true, 0.016), "depart : START_FORWARD porte l'orientation");
        assert!(!d.maj(0.05, true, 0.2), "ecart sous 0,1 rad");
        assert!(d.maj(0.3, true, 0.016), "ecart de 0,3 rad apres 0,2 s");
        assert!(!d.maj(0.6, true, 0.05), "moins de 0,1 s apres l'envoi");
        assert!(d.maj(0.6, true, 0.06));
        // Rotation continue d'un demi-tour en une seconde a 60 i/s : au plus 10 envois.
        let mut n = 0;
        for i in 0..60 {
            n += d.maj(0.6 + PI * i as f32 / 60.0, true, 1.0 / 60.0) as u32;
        }
        assert!((5..=10).contains(&n), "{n} envois");
        assert!(ecart(0.05, TAU - 0.05) < 0.11, "ecart a travers 2 PI");
        assert!(!d.maj(1.0, false, 0.1));
        assert!(!d.maj(2.0, true, 0.5), "nouveau depart : rien");
    }
}
