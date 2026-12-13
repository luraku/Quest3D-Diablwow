//! Échelle de l'interface (TSK-594).
//!
//! Le FrameXML de WoW n'est pas écrit en pixels d'écran : il est écrit dans un
//! espace virtuel dont la hauteur vaut toujours [`HAUTEUR_VIRTUELLE`], et le
//! client met cet espace à l'échelle de la fenêtre. C'est pour cela que la
//! barre d'action fait 1024 unités de large quelle que soit la résolution.
//!
//! Sans cette mise à l'échelle, une fenêtre plus petite que l'espace virtuel
//! rejette les cadres hors cadre au lieu de les réduire : en 640x480 la barre
//! d'action débordait des deux côtés et le sac à dos sortait par la droite
//! (mesure : `quest-manager/audits/TSK-593/run8/apres_changement.jpg`).

use std::sync::atomic::{AtomicU32, Ordering};

use crate::widget::Rect;

/// TSK-970 : format (largeur / hauteur) au plus de l'espace virtuel ; 0 = suit la fenetre.
/// En 21:9 ou 32:9, borner a 16:9 garde les barres d'action au centre au lieu de les etirer.
static FORMAT_MAX: AtomicU32 = AtomicU32::new(0);

pub fn borner_le_format(max: Option<f32>) {
    FORMAT_MAX.store(max.filter(|m| *m > 0.0).map(f32::to_bits).unwrap_or(0), Ordering::Relaxed);
}

pub fn format_max() -> Option<f32> {
    match FORMAT_MAX.load(Ordering::Relaxed) {
        0 => None,
        bits => Some(f32::from_bits(bits)),
    }
}

/// Le format effectif de l'espace virtuel pour une fenetre donnee (borne par `format_max`).
pub fn format_effectif(largeur_fenetre: f32, hauteur_fenetre: f32) -> f32 {
    let format = if hauteur_fenetre > 0.0 { largeur_fenetre / hauteur_fenetre } else { 4.0 / 3.0 };
    match format_max() {
        Some(m) => format.min(m),
        None => format,
    }
}

/// Bande inutilisee a gauche (et a droite) de l'interface, en pixels, quand le format est borne.
pub fn decalage_horizontal(largeur_fenetre: f32, hauteur_fenetre: f32) -> f32 {
    ((largeur_fenetre - hauteur_fenetre * format_effectif(largeur_fenetre, hauteur_fenetre)) * 0.5).max(0.0)
}

/// Hauteur de l'espace virtuel FrameXML, en unités d'interface. Valeur du
/// client d'origine, qui compose son interface pour 1024x768.
pub const HAUTEUR_VIRTUELLE: f32 = 768.0;

/// TSK-976 : echelle globale de l'interface (0,5 a 2) ; l'espace virtuel fait
/// `HAUTEUR_VIRTUELLE / echelle` unites de haut, donc une echelle de 2 double tout.
static ECHELLE: AtomicU32 = AtomicU32::new(1065353216); // 1.0f32

pub fn regler_l_echelle(echelle: f32) {
    ECHELLE.store(echelle.clamp(0.5, 2.0).to_bits(), Ordering::Relaxed);
}

pub fn echelle() -> f32 {
    f32::from_bits(ECHELLE.load(Ordering::Relaxed))
}

/// Hauteur effective de l'espace virtuel (`HAUTEUR_VIRTUELLE` a l'echelle 1).
pub fn hauteur_virtuelle() -> f32 {
    HAUTEUR_VIRTUELLE / echelle()
}

/// Rectangle racine (`UIParent`) à passer au solveur de mise en page : hauteur
/// fixe, largeur déduite du format de la fenêtre pour ne pas déformer les
/// cadres. Une fenêtre large donne un espace large, comme dans le client.
pub fn ecran_virtuel(largeur_fenetre: f32, hauteur_fenetre: f32) -> Rect {
    let format = format_effectif(largeur_fenetre, hauteur_fenetre);
    Rect {
        x: 0.0,
        y: 0.0,
        w: (hauteur_virtuelle() * format).max(1.0),
        h: hauteur_virtuelle(),
    }
}

/// Facteur pixel d'écran -> unité d'interface. Sert à convertir la position du
/// curseur, qui arrive en pixels, avant tout test de survol sur l'arène.
pub fn pixels_vers_unites(hauteur_fenetre: f32) -> f32 {
    if hauteur_fenetre > 0.0 {
        hauteur_virtuelle() / hauteur_fenetre
    } else {
        1.0
    }
}

/// Facteur unité d'interface -> pixel d'écran, inverse de
/// [`pixels_vers_unites`]. Sert à placer un curseur réel sur un widget dont on
/// ne connaît que la géométrie résolue (harnais de test).
pub fn unites_vers_pixels(hauteur_fenetre: f32) -> f32 {
    if hauteur_fenetre > 0.0 {
        hauteur_fenetre / hauteur_virtuelle()
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_hauteur_virtuelle_ne_depend_pas_de_la_fenetre() {
        for (w, h) in [(640.0, 480.0), (1280.0, 720.0), (3840.0, 2160.0)] {
            assert_eq!(ecran_virtuel(w, h).h, HAUTEUR_VIRTUELLE);
        }
    }

    #[test]
    fn la_largeur_virtuelle_suit_le_format_de_la_fenetre() {
        // 4:3 -> l'espace 1024x768 du client d'origine, au pixel pres.
        assert_eq!(ecran_virtuel(640.0, 480.0).w, 1024.0);
        // 16:9 -> plus large, jamais plus haut : les cadres gardent leurs
        // proportions au lieu d'etre etires.
        let large = ecran_virtuel(1280.0, 720.0);
        assert!((large.w - 1365.333).abs() < 0.01, "{large:?}");
    }

    #[test]
    fn une_fenetre_degeneree_ne_produit_pas_un_ecran_nul() {
        // Bevy publie une hauteur nulle le temps d'une frame a la creation de
        // la fenetre ; un ecran de largeur 0 replierait toute l'interface sur
        // un point sans qu'aucune erreur ne soit levee.
        let degenere = ecran_virtuel(0.0, 0.0);
        assert!(degenere.w >= 1.0 && degenere.h == HAUTEUR_VIRTUELLE);
        assert_eq!(pixels_vers_unites(0.0), 1.0);
    }

    #[test]
    fn la_conversion_du_curseur_est_l_inverse_de_l_echelle() {
        // Un clic au milieu de la hauteur doit tomber au milieu de l'espace
        // virtuel, quelle que soit la taille de la fenetre.
        for h in [480.0, 720.0, 2160.0] {
            let milieu = pixels_vers_unites(h) * (h / 2.0);
            assert!((milieu - HAUTEUR_VIRTUELLE / 2.0).abs() < 0.01, "{h} -> {milieu}");
        }
    }
}

#[cfg(test)]
mod tests_tsk970 {
    use super::*;

    #[test]
    fn format_borne_et_decalage() {
        borner_le_format(None);
        assert!((ecran_virtuel(3440.0, 1440.0).w - 768.0 * 3440.0 / 1440.0).abs() < 0.01);
        assert_eq!(decalage_horizontal(3440.0, 1440.0), 0.0);
        borner_le_format(Some(16.0 / 9.0));
        let e = ecran_virtuel(3440.0, 1440.0);
        assert!((e.w - 768.0 * 16.0 / 9.0).abs() < 0.01, "{}", e.w);
        // (3440 - 1440 * 16/9) / 2 = 440 px de chaque cote.
        assert!((decalage_horizontal(3440.0, 1440.0) - 440.0).abs() < 0.01);
        // Une fenetre 4:3 n'est pas touchee par une borne 16:9.
        assert_eq!(ecran_virtuel(1024.0, 768.0).w, 1024.0);
        assert_eq!(decalage_horizontal(1024.0, 768.0), 0.0);
        borner_le_format(None);
    }
}
