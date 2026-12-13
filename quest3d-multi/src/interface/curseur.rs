//! Position du curseur dans une interface dessinee dans une zone de la fenetre (TSK-991).
//!
//! `quest3d_gui::input::window_to_screen` (`quest3d-gui/src/input.rs:300`) convertit la position
//! du curseur (pixels logiques de la fenetre, origine haut-gauche) en coordonnees d'interface
//! (unites, origine bas-gauche) en supposant l'interface centree dans toute la fenetre : il retire
//! la bande de gauche du format borne (TSK-970). En ecran partage, l'interface du joueur 1 est
//! dessinee dans la moitie gauche (viewport de sa `GuiCamera`, format de la moitie) : la bande
//! retiree (un quart de la fenetre) decalait clics et survol. Decision 5 du 2026-12-02 : on ne
//! modifie pas `quest3d-gui` ; la conversion est dupliquee ici, rapportee a l'origine et a la
//! taille de la zone. Sur toute la fenetre, elle rend exactement `window_to_screen` (test).

use bevy::camera::Viewport;
use bevy::math::Vec2;
use quest3d_gui::ui_scale;

/// Rectangle de la fenetre (pixels logiques, origine haut-gauche) ou une interface est dessinee.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZoneDeLInterface {
    pub origine: Vec2,
    pub taille: Vec2,
}

impl ZoneDeLInterface {
    /// Toute la fenetre (cas d'un seul joueur).
    pub fn fenetre(largeur: f32, hauteur: f32) -> Self {
        Self { origine: Vec2::ZERO, taille: Vec2::new(largeur, hauteur) }
    }

    /// La zone d'un viewport de camera (pixels physiques) dans une fenetre de facteur d'echelle
    /// `facteur` (pixels physiques par pixel logique, celui du curseur).
    pub fn du_viewport(viewport: &Viewport, facteur: f32) -> Self {
        let f = if facteur > 0.0 { facteur } else { 1.0 };
        Self { origine: viewport.physical_position.as_vec2() / f, taille: viewport.physical_size.as_vec2() / f }
    }

    /// Le point (pixels logiques de la fenetre) est-il dans la zone ? Bord gauche et haut compris,
    /// bord droit et bas exclus : le pixel 960 d'une fenetre de 1920 est a la moitie droite.
    pub fn contient(&self, point: Vec2) -> bool {
        let fin = self.origine + self.taille;
        point.x >= self.origine.x && point.y >= self.origine.y && point.x < fin.x && point.y < fin.y
    }
}

/// Duplique `quest3d_gui::input::window_to_screen` (`quest3d-gui/src/input.rs:300`, TSK-594 et
/// TSK-970) pour une interface dessinee dans `zone` : le curseur est rapporte a l'origine de la
/// zone, l'echelle suit la hauteur de la zone, la bande du format borne est celle de la zone.
pub fn zone_vers_interface(curseur: Vec2, zone: ZoneDeLInterface) -> Vec2 {
    let local = curseur - zone.origine;
    let echelle = ui_scale::pixels_vers_unites(zone.taille.y);
    let decalage = ui_scale::decalage_horizontal(zone.taille.x, zone.taille.y);
    Vec2::new((local.x - decalage) * echelle, (zone.taille.y - local.y) * echelle)
}

/// Le point d'interface sous le curseur, `None` hors de la zone (la souris du joueur 1 n'agit pas
/// sur son interface depuis la moitie du joueur 2, decision 8 du 2026-12-02).
pub fn curseur_dans_la_zone(curseur: Vec2, zone: ZoneDeLInterface) -> Option<Vec2> {
    zone.contient(curseur).then(|| zone_vers_interface(curseur, zone))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use bevy::math::UVec2;
    use std::sync::Mutex;

    /// Le format borne et l'echelle de `quest3d_gui::ui_scale` sont globaux : les tests qui les
    /// posent passent un par un.
    pub(crate) static GLOBAL: Mutex<()> = Mutex::new(());

    const H: f32 = 1080.0;
    const L: f32 = 1920.0;

    fn proche(a: Vec2, b: Vec2) -> bool {
        (a - b).length() < 1e-3
    }

    /// Hors ecran partage : sur toute la fenetre, la conversion est celle de `quest3d-gui`, format
    /// libre ou borne (bande retiree), fenetres 4:3, 16:9, 21:9.
    #[test]
    fn sur_toute_la_fenetre_c_est_window_to_screen() {
        let _g = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        for borne in [None, Some(16.0 / 9.0), Some(4.0 / 3.0)] {
            ui_scale::borner_le_format(borne);
            for (l, h) in [(1024.0, 768.0), (L, H), (3440.0, 1440.0), (800.0, 600.0)] {
                let zone = ZoneDeLInterface::fenetre(l, h);
                for p in [Vec2::ZERO, Vec2::new(l * 0.5, h * 0.5), Vec2::new(l - 1.0, h - 1.0), Vec2::new(123.4, 567.8)] {
                    let attendu = quest3d_gui::input::window_to_screen(p, l, h);
                    assert!(proche(zone_vers_interface(p, zone), attendu), "{borne:?} {l}x{h} {p}");
                    assert_eq!(curseur_dans_la_zone(p, zone).map(|q| proche(q, attendu)), Some(true));
                }
            }
        }
        ui_scale::borner_le_format(None);
    }

    /// Ecran partage 1920x1080 : interface du joueur 1 dans la moitie gauche, au format de sa
    /// moitie (`FormatDuJoueur1`). Centre, coins, et hors de la moitie.
    #[test]
    fn la_moitie_gauche_donne_le_bon_point_et_ignore_la_droite() {
        let _g = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        ui_scale::borner_le_format(Some(960.0 / H));
        let viewport = Viewport { physical_position: UVec2::ZERO, physical_size: UVec2::new(960, 1080), ..Default::default() };
        let zone = ZoneDeLInterface::du_viewport(&viewport, 1.0);
        let e = ui_scale::hauteur_virtuelle() / H;
        let largeur_ui = ui_scale::ecran_virtuel(L, H).w;
        assert!((largeur_ui - 960.0 * e).abs() < 1e-2, "l'interface fait la largeur de la moitie");
        // Centre de la moitie gauche : centre de l'interface.
        let centre = curseur_dans_la_zone(Vec2::new(480.0, 540.0), zone).unwrap();
        assert!(proche(centre, Vec2::new(largeur_ui * 0.5, ui_scale::hauteur_virtuelle() * 0.5)), "{centre}");
        // L'ancienne conversion tombait un quart de fenetre a gauche (480 px retires).
        let avant = quest3d_gui::input::window_to_screen(Vec2::new(480.0, 540.0), L, H);
        assert!((centre.x - avant.x - 480.0 * e).abs() < 1e-2, "avant {avant}, apres {centre}");
        // Coins.
        assert!(proche(curseur_dans_la_zone(Vec2::ZERO, zone).unwrap(), Vec2::new(0.0, ui_scale::hauteur_virtuelle())));
        let bas_droite = curseur_dans_la_zone(Vec2::new(959.5, 1079.5), zone).unwrap();
        assert!(proche(bas_droite, Vec2::new(959.5 * e, 0.5 * e)), "{bas_droite}");
        // Hors de la moitie gauche : rien.
        for dehors in [Vec2::new(960.0, 540.0), Vec2::new(1500.0, 10.0), Vec2::new(1919.0, 1079.0), Vec2::new(100.0, 1080.0)] {
            assert_eq!(curseur_dans_la_zone(dehors, zone), None, "{dehors}");
        }
        ui_scale::borner_le_format(None);
    }

    /// Ecran a haute densite : le viewport est en pixels physiques, le curseur en pixels logiques.
    #[test]
    fn le_viewport_physique_est_ramene_aux_pixels_logiques() {
        let viewport = Viewport { physical_position: UVec2::new(1920, 0), physical_size: UVec2::new(1920, 2160), ..Default::default() };
        let zone = ZoneDeLInterface::du_viewport(&viewport, 2.0);
        assert_eq!(zone, ZoneDeLInterface { origine: Vec2::new(960.0, 0.0), taille: Vec2::new(960.0, 1080.0) });
        assert!(zone.contient(Vec2::new(960.0, 0.0)) && !zone.contient(Vec2::new(959.9, 0.0)));
        assert_eq!(ZoneDeLInterface::du_viewport(&viewport, 0.0).taille, Vec2::new(1920.0, 2160.0), "facteur nul : 1");
    }
}
