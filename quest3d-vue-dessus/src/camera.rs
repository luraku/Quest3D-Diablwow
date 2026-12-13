//! Pose de la camera du dessus (etude § 2.1 et § 2.2, angle fixe : decision 2).
//!
//! Meme repere que `placer_la_camera_avec_epaule` du binaire : direction du pivot vers la camera
//! `(cos(t) sin(l), sin(t), cos(t) cos(l))`, tangage positif = camera au-dessus du pivot.

use bevy::prelude::*;

/// Tangage fixe : 55 degres sous l'horizontale.
pub const TANGAGE: f32 = 55.0 * std::f32::consts::PI / 180.0;
/// Tangage le plus releve pour passer par-dessus une falaise.
pub const TANGAGE_MAX: f32 = 75.0 * std::f32::consts::PI / 180.0;
/// Lacet fixe : camera au sud du joueur, le haut de l'ecran est le nord (comme la minicarte).
pub const LACET: f32 = 0.0;
/// Bornes du zoom du dessus (yd). Au plus pres, la camera est a 36 sin(55) + 1 = 30,5 yd au-dessus des pieds :
/// au-dessus des houppiers usuels (Elwynn), qui ne se dessinent pas vus de l'interieur (essai du 2026-12-06).
pub const ZOOM_MIN: f32 = 36.0;
pub const ZOOM_MAX: f32 = 50.0;
/// Bornes de `FollowCamera::distance` dans le binaire (molette, pincement).
pub const SUIVI_MIN: f32 = 3.0;
pub const SUIVI_MAX: f32 = 30.0;
/// Hauteur du pivot au-dessus des pieds : la poitrine, au centre de l'ecran.
pub const HAUTEUR_PIVOT: f32 = 1.0;
/// Lissage vertical du pivot : constante de temps (s) et bande morte (yd).
pub const TAU_HAUTEUR_S: f32 = 0.3;
pub const BANDE_MORTE: f32 = 0.3;
/// Au-dela de cet ecart (teleportation, chute), le pivot saute sans lissage.
pub const SAUT_DE_HAUTEUR: f32 = 20.0;
/// Lissage du tangage contre la falaise (s).
pub const TAU_TANGAGE_S: f32 = 0.5;
/// Marge exigee entre le sol sous la camera et la camera (yd).
pub const MARGE_SOL: f32 = 2.0;
/// Plan lointain de la vue du dessus (yd) : l'horizon n'est jamais a l'ecran.
pub const PLAN_LOINTAIN: f32 = 150.0;

/// Distance du dessus lue depuis `FollowCamera::distance` (3..30 -> 36..50 ; defaut 8 -> 38,6) : la molette et le
/// pincement existants zooment sans nouveau branchement.
pub fn distance_du_dessus(distance_de_suivi: f32) -> f32 {
    let d = distance_de_suivi.clamp(SUIVI_MIN, SUIVI_MAX);
    ZOOM_MIN + (d - SUIVI_MIN) * (ZOOM_MAX - ZOOM_MIN) / (SUIVI_MAX - SUIVI_MIN)
}

/// Direction unitaire du pivot vers la camera.
pub fn direction(tangage: f32, lacet: f32) -> Vec3 {
    Vec3::new(tangage.cos() * lacet.sin(), tangage.sin(), tangage.cos() * lacet.cos())
}

/// Pose de la camera : `pivot + direction * distance`, tournee vers le pivot.
pub fn pose(pivot: Vec3, tangage: f32, lacet: f32, distance: f32) -> Transform {
    Transform::from_translation(pivot + direction(tangage, lacet) * distance).looking_at(pivot, Vec3::Y)
}

/// Approche exponentielle de `cible` avec la constante de temps `tau`.
pub fn approcher(courant: f32, cible: f32, dt: f32, tau: f32) -> f32 {
    courant + (cible - courant) * (1.0 - (-dt / tau.max(1e-4)).exp())
}

/// Hauteur lissee du pivot : rien ne bouge dans la bande morte (marches), au-dela on suit en
/// `TAU_HAUTEUR_S` ; un grand ecart (teleportation) saute.
pub fn lisser_hauteur(courante: Option<f32>, cible: f32, dt: f32) -> f32 {
    let Some(c) = courante else { return cible };
    let e = cible - c;
    if e.abs() > SAUT_DE_HAUTEUR {
        return cible;
    }
    if e.abs() <= BANDE_MORTE {
        return c;
    }
    approcher(c, cible - BANDE_MORTE * e.signum(), dt, TAU_HAUTEUR_S)
}

/// Tangage voulu face au relief (etude § 2.2) : le plus petit tangage, de 55 a 75 degres par pas
/// de 5, ou le sol sous la camera reste `MARGE_SOL` sous elle. `sol_sous` rend la hauteur du sol
/// (terrain) a la verticale d'un point, `None` sans sol connu.
pub fn tangage_contre_la_falaise(pivot: Vec3, lacet: f32, distance: f32, mut sol_sous: impl FnMut(Vec3) -> Option<f32>) -> f32 {
    const PAS: usize = 4;
    for i in 0..=PAS {
        let t = TANGAGE + (TANGAGE_MAX - TANGAGE) * i as f32 / PAS as f32;
        let camera = pivot + direction(t, lacet) * distance;
        if sol_sous(camera).is_none_or(|sol| sol + MARGE_SOL <= camera.y) {
            return t;
        }
    }
    TANGAGE_MAX
}

/// Ombres du dessus (etude § 6) : jusqu'au haut de l'ecran (`distance + 30`, 66 a 80 yd), premiere cascade
/// jusqu'au joueur (`distance + 8`), deux cascades. Rend (distance maximale, premiere borne, cascades).
pub fn ombres_du_dessus(distance: f32) -> (f32, f32, usize) {
    (distance + 30.0, distance + 8.0, 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_zoom_suit_la_molette() {
        assert_eq!(distance_du_dessus(3.0), ZOOM_MIN);
        assert_eq!(distance_du_dessus(30.0), ZOOM_MAX);
        assert_eq!(distance_du_dessus(100.0), ZOOM_MAX);
        assert!((distance_du_dessus(16.5) - 43.0).abs() < 1e-4);
    }

    /// Au zoom le plus proche, la camera reste au-dessus des houppiers (30 yd au-dessus des pieds).
    #[test]
    fn la_camera_reste_au_dessus_des_houppiers() {
        for molette in [SUIVI_MIN, 8.0, SUIVI_MAX] {
            let t = pose(Vec3::new(0.0, HAUTEUR_PIVOT, 0.0), TANGAGE, LACET, distance_du_dessus(molette));
            assert!(t.translation.y >= 30.0, "molette {molette} : {} yd", t.translation.y);
        }
    }

    #[test]
    fn la_camera_est_a_55_degres_au_sud_et_regarde_le_joueur() {
        let pivot = Vec3::new(10.0, 5.0, -3.0);
        let t = pose(pivot, TANGAGE, LACET, 22.0);
        let d = t.translation - pivot;
        assert!((d.length() - 22.0).abs() < 1e-3);
        assert!((d.y / 22.0 - TANGAGE.sin()).abs() < 1e-4, "55 degres au-dessus de l'horizontale");
        assert!(d.x.abs() < 1e-4 && d.z > 0.0, "lacet 0 : camera vers +Z, l'avant (-Z) en haut de l'ecran");
        let regard = t.forward();
        assert!((regard.dot(-d.normalize()) - 1.0).abs() < 1e-4, "regarde le pivot");
        assert!((regard.y + TANGAGE.sin()).abs() < 1e-4);
    }

    #[test]
    fn la_hauteur_ignore_les_marches_et_suit_les_pentes() {
        assert_eq!(lisser_hauteur(None, 4.0, 0.016), 4.0);
        assert_eq!(lisser_hauteur(Some(4.0), 4.25, 0.016), 4.0, "bande morte");
        let h = lisser_hauteur(Some(4.0), 6.0, 0.1);
        assert!(h > 4.0 && h < 5.7, "lisse : {h}");
        let mut h = 4.0;
        for _ in 0..200 {
            h = lisser_hauteur(Some(h), 6.0, 0.016);
        }
        assert!((h - 5.7).abs() < 0.01, "converge au bord de la bande : {h}");
        assert_eq!(lisser_hauteur(Some(4.0), 40.0, 0.016), 40.0, "teleportation");
    }

    #[test]
    fn le_tangage_monte_devant_une_falaise() {
        let pivot = Vec3::new(0.0, 1.0, 0.0);
        assert_eq!(tangage_contre_la_falaise(pivot, LACET, 22.0, |_| Some(0.0)), TANGAGE, "terrain plat");
        assert_eq!(tangage_contre_la_falaise(pivot, LACET, 22.0, |_| None), TANGAGE, "sol inconnu");
        // Falaise de 18 yd derriere le joueur (cote camera, z > 5).
        let falaise = |p: Vec3| Some(if p.z > 5.0 { 18.0 } else { 0.0 });
        let t = tangage_contre_la_falaise(pivot, LACET, 22.0, falaise);
        assert!(t > TANGAGE && t <= TANGAGE_MAX, "releve : {}", t.to_degrees());
        let cam = pivot + direction(t, LACET) * 22.0;
        assert!(18.0 + MARGE_SOL <= cam.y);
        assert_eq!(tangage_contre_la_falaise(pivot, LACET, 22.0, |_| Some(100.0)), TANGAGE_MAX, "plafond a 75 degres");
    }

    #[test]
    fn les_ombres_resserrees_couvrent_le_joueur() {
        let (max, premiere, n) = ombres_du_dessus(22.0);
        assert!(premiere > 22.0 && premiere < max && n == 2);
    }
}
