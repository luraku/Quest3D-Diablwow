//! TSK-1107 (poste 9) -- resolution de rendu reduite sous Android.
//!
//! Le telephone rend a une fraction de sa resolution native (0,5 par defaut : 3120x1440 -> 1560x720)
//! et le compositeur d'Android agrandit l'image sans rien couter au GPU du jeu. La reduction est
//! faite cote Java (`MainActivity.appliquerEchelle` : `SurfaceHolder.setFixedSize` sur la
//! `SurfaceView` de `GameActivity`) ; winit voit alors une fenetre de 1560x720 pixels physiques.
//!
//! Ce qui en decoule cote Rust, pour que rien d'autre ne change :
//! - le facteur d'echelle de la fenetre est multiplie par l'echelle (`facteur_d_echelle_fenetre`) :
//!   la taille *logique* reste celle d'avant (3120x1440 avec `QUEST3D_SCALE_FACTOR=1`), donc
//!   l'interface, les boutons tactiles et le texte gardent leur taille physique a l'ecran ;
//! - winit rapporte les doigts en pixels de la *vue* (l'ecran entier, `MotionEvent.getX`), pas de
//!   la surface reduite, et Bevy les divise par le facteur d'echelle : ils arrivent donc multiplies
//!   par `1 / echelle` en coordonnees logiques. `position_du_toucher` les ramene (TSK-1104).
//!
//! Reglage : `QUEST3D_ECHELLE_RENDU` (0,25 a 1 ; 1 = natif), pose par `MainActivity` a partir de
//! l'extra `echelle_rendu` de l'Intent (ecran de demarrage, ou `adb shell am start ... --es
//! echelle_rendu 1`). Sur le bureau l'echelle vaut toujours 1 : aucun effet.

use bevy::math::Vec2;

pub const VARIABLE: &str = "QUEST3D_ECHELLE_RENDU";
/// Echelle par defaut sous Android (decision de l'utilisateur, 2026-11-30).
pub const DEFAUT_ANDROID: f32 = 0.5;
/// En deca, l'image devient illisible ; borne identique dans `MainActivity.echelle`.
pub const MINIMUM: f32 = 0.25;

/// Lit la valeur du reglage, avec les memes regles que `MainActivity.echelle` (Java) :
/// virgule ou point, absent ou illisible -> defaut Android, borne a [0,25 ; 1].
pub fn lire(valeur: Option<&str>) -> f32 {
    let Some(e) = valeur.and_then(|v| v.trim().replace(',', ".").parse::<f32>().ok()) else {
        return DEFAUT_ANDROID;
    };
    if e.is_nan() {
        return DEFAUT_ANDROID;
    }
    e.clamp(MINIMUM, 1.0)
}

/// Echelle de rendu de ce processus : celle du reglage sous Android, 1 ailleurs.
pub fn echelle_rendu() -> f32 {
    if cfg!(target_os = "android") {
        static ECHELLE: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
        *ECHELLE.get_or_init(|| lire(quest3d_plateforme::env::var(VARIABLE).ok().as_deref()))
    } else {
        1.0
    }
}

/// Facteur d'echelle a imposer a la fenetre : le facteur demande (`QUEST3D_SCALE_FACTOR`, 1 sous
/// Android) multiplie par l'echelle de rendu, pour que la taille logique ne bouge pas.
/// `None` (aucun facteur demande) avec l'echelle 1 laisse celui du systeme, comme avant ; avec une
/// echelle < 1 on part de 1, ce que `lib.rs` pose de toute facon sous Android.
pub fn facteur_d_echelle_fenetre(demande: Option<f32>, echelle: f32) -> Option<f32> {
    match demande {
        Some(f) => Some(f * echelle),
        None if echelle < 1.0 => Some(echelle),
        None => None,
    }
}

/// Position logique d'un doigt rapportee par Bevy -> position logique dans la fenetre.
/// Bevy divise des pixels de l'ecran par un facteur qui suppose des pixels de la surface (reduite) :
/// il faut remultiplier par l'echelle.
pub fn position_du_toucher(brute: Vec2, echelle: f32) -> Vec2 {
    brute * echelle
}

/// Taille de la surface pour une vue donnee, arrondie comme `MainActivity.appliquerEchelle`.
pub fn taille_de_surface(largeur: u32, hauteur: u32, echelle: f32) -> (u32, u32) {
    let r = |c: u32| ((c as f32 * echelle).round() as u32).max(1);
    (r(largeur), r(hauteur))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lecture_du_reglage() {
        assert_eq!(lire(None), 0.5);
        assert_eq!(lire(Some("1")), 1.0);
        assert_eq!(lire(Some(" 0,75 ")), 0.75);
        assert_eq!(lire(Some("0.5")), 0.5);
        assert_eq!(lire(Some("1.0")), 1.0); // forme ecrite par Float.toString
        assert_eq!(lire(Some("abc")), 0.5);
        assert_eq!(lire(Some("NaN")), 0.5);
        assert_eq!(lire(Some("0.1")), MINIMUM);
        assert_eq!(lire(Some("2")), 1.0);
        assert_eq!(lire(Some("-1")), MINIMUM);
    }

    #[test]
    fn bureau_sans_effet() {
        if !cfg!(target_os = "android") {
            assert_eq!(echelle_rendu(), 1.0);
        }
        // Echelle 1 : le facteur demande (ou son absence) passe tel quel.
        assert_eq!(facteur_d_echelle_fenetre(None, 1.0), None);
        assert_eq!(facteur_d_echelle_fenetre(Some(2.0), 1.0), Some(2.0));
        assert_eq!(position_du_toucher(Vec2::new(123.0, 45.0), 1.0), Vec2::new(123.0, 45.0));
    }

    #[test]
    fn s26_ultra_moitie() {
        // 3120x1440 : surface 1560x720, taille logique inchangee avec QUEST3D_SCALE_FACTOR=1.
        let (sl, sh) = taille_de_surface(3120, 1440, 0.5);
        assert_eq!((sl, sh), (1560, 720));
        let facteur = facteur_d_echelle_fenetre(Some(1.0), 0.5).unwrap();
        assert_eq!(facteur, 0.5);
        assert_eq!((sl as f32 / facteur, sh as f32 / facteur), (3120.0, 1440.0));
        // Un doigt au coin bas droit de l'ecran (3119, 1439 px de vue) : Bevy rend 6238x2878
        // (pixels de vue / 0,5) ; ramene, il tombe dans la fenetre logique au meme endroit.
        let brute = Vec2::new(3119.0, 1439.0) / facteur;
        assert_eq!(position_du_toucher(brute, 0.5), Vec2::new(3119.0, 1439.0));
        // Le centre de l'ecran reste le centre (joystick a gauche, camera a droite).
        let centre = position_du_toucher(Vec2::new(1560.0, 720.0) / facteur, 0.5);
        assert_eq!(centre, Vec2::new(1560.0, 720.0));
    }

    #[test]
    fn toucher_en_bord_et_proportions() {
        // Quel que soit le facteur systeme, un doigt a la fraction (fx, fy) de l'ecran tombe a la
        // meme fraction de la fenetre logique.
        for (vue, echelle, systeme) in [((3120u32, 1440u32), 0.5f32, 1.0f32), ((2340, 1080), 0.75, 1.0), ((2400, 1080), 0.5, 2.625)] {
            let surface = taille_de_surface(vue.0, vue.1, echelle);
            let facteur = facteur_d_echelle_fenetre(Some(systeme), echelle).unwrap();
            let logique = Vec2::new(surface.0 as f32, surface.1 as f32) / facteur;
            for (fx, fy) in [(0.0f32, 0.0f32), (0.25, 0.8), (1.0, 1.0)] {
                let doigt = Vec2::new(vue.0 as f32 * fx, vue.1 as f32 * fy);
                let p = position_du_toucher(doigt / facteur, echelle);
                assert!((p.x / logique.x - fx).abs() < 1e-3, "{vue:?} {echelle} x {}", p.x);
                assert!((p.y / logique.y - fy).abs() < 1e-3, "{vue:?} {echelle} y {}", p.y);
            }
        }
    }

    #[test]
    fn taille_logique_conservee() {
        // Sans QUEST3D_SCALE_FACTOR : on part de 1 (valeur posee par lib.rs sous Android).
        assert_eq!(facteur_d_echelle_fenetre(None, 0.5), Some(0.5));
        assert_eq!(taille_de_surface(1, 1, 0.25), (1, 1));
    }
}
