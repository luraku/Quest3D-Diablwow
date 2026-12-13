//! Les autres lecteurs de la souris du joueur 1 en ecran partage (TSK-991, point 3 des decisions du
//! 2026-12-02).
//!
//! [`super::joueur_1`] rend justes clics, survol et molette de l'interface FrameXML du joueur 1. Le
//! binaire lit aussi la souris ailleurs, en supposant l'interface ou la vue sur toute la fenetre :
//! `GetCursorPosition` (minicarte Lua), objet lache dans le monde, redimensionnement des fenetres de
//! discussion, molette du formateur, doigt sous Android, curseur pose par le harnais, rayon du monde
//! (cible au clic, sort de zone, portails, interaction, survol des noeuds de recolte).
//!
//! Ce module donne a ces lecteurs des conversions a repli strict : sans zone (hors ecran partage,
//! interface sans viewport), elles rendent exactement ce que le binaire calculait avant
//! (`window_to_screen`, `screen_to_window`, position brute) ; avec la zone du joueur 1 (le viewport
//! de sa `GuiCamera`, la moitie gauche), elles rapportent le point a cette zone et rendent `None`
//! hors d'elle : la souris du joueur 1 n'agit pas depuis la moitie du joueur 2 (decision 8).
//!
//! Rayon du monde : sous Bevy 0.20, `Camera::viewport_to_world` et `world_to_viewport` prennent et
//! rendent des positions de la fenetre (pixels logiques) et retirent ou ajoutent eux-memes l'origine
//! du viewport (`bevy_camera` 0.20.1, `viewport_to_ndc` : `viewport_position - target_rect.min`). Le
//! rayon de la camera 1 depuis la moitie gauche est donc juste tel quel (test) ; ce qui manquait est
//! le filtre : un clic dans la moitie droite donnait un rayon hors du champ de la camera 1, qui
//! pouvait cibler une creature hors de sa vue. [`curseur_du_monde`] garde le point dans la zone et
//! rend `None` ailleurs. La zone de la vue 3D du joueur 1 est celle de son interface : les deux
//! viewports sont poses ensemble par `ecran_partage::viewports_system` du binaire.
//!
//! Le signal « ecran partage » est le viewport de la `GuiCamera` : seul l'ecran partage en pose un
//! (le mode `Dual` de TSK-320 pose des viewports sur les cameras 3D, pas sur la `GuiCamera`, et
//! garde donc le comportement d'avant).

use bevy::ecs::system::SystemParam;
use bevy::math::Vec2;
use bevy::prelude::{Camera, Query, Window, With};
use quest3d_gui::GuiCamera;

use super::curseur::{curseur_dans_la_zone, zone_vers_interface, ZoneDeLInterface};
use super::joueur_1::zone_du_joueur_1;

/// Parametre de systeme : la zone du joueur 1 en ecran partage (lecture seule des cameras
/// d'interface).
#[derive(SystemParam)]
pub struct MoitieDuJoueur1<'w, 's> {
    cameras: Query<'w, 's, &'static Camera, With<GuiCamera>>,
}

impl MoitieDuJoueur1<'_, '_> {
    /// La zone de la fenetre du joueur 1, `None` hors ecran partage.
    pub fn zone(&self, fenetre: &Window) -> Option<ZoneDeLInterface> {
        zone_du_joueur_1(&self.cameras, fenetre)
    }
}

/// Le point d'interface (unites, origine bas-gauche) sous `curseur` (pixels logiques de la fenetre).
/// Sans zone : `quest3d_gui::input::window_to_screen`, inchange. Avec la zone du joueur 1 : rapporte
/// a la zone, `None` hors d'elle.
pub fn point_d_interface(curseur: Vec2, largeur: f32, hauteur: f32, zone: Option<ZoneDeLInterface>) -> Option<Vec2> {
    match zone {
        None => Some(quest3d_gui::input::window_to_screen(curseur, largeur, hauteur)),
        Some(zone) => curseur_dans_la_zone(curseur, zone),
    }
}

/// Inverse de [`super::curseur::zone_vers_interface`] (duplique `quest3d_gui::input::screen_to_window`,
/// `quest3d-gui/src/input.rs:313`, pour une interface dessinee dans `zone`).
pub fn interface_vers_zone(point: Vec2, zone: ZoneDeLInterface) -> Vec2 {
    let echelle = quest3d_gui::ui_scale::unites_vers_pixels(zone.taille.y);
    let decalage = quest3d_gui::ui_scale::decalage_horizontal(zone.taille.x, zone.taille.y);
    Vec2::new(zone.origine.x + point.x * echelle + decalage, zone.origine.y + zone.taille.y - point.y * echelle)
}

/// La position de la fenetre ou poser le curseur pour viser `point` de l'interface (harnais). Sans
/// zone : `quest3d_gui::input::screen_to_window`, inchange.
pub fn point_en_fenetre(point: Vec2, largeur: f32, hauteur: f32, zone: Option<ZoneDeLInterface>) -> Vec2 {
    match zone {
        None => quest3d_gui::input::screen_to_window(point, largeur, hauteur),
        Some(zone) => interface_vers_zone(point, zone),
    }
}

/// L'aire de l'interface (unites carrees) : celle que `tactile::sur_interface` du binaire calculait
/// sur toute la fenetre (coins convertis par `window_to_screen`), ou celle de la zone.
pub fn aire_de_l_interface(largeur: f32, hauteur: f32, zone: Option<ZoneDeLInterface>) -> f32 {
    let (coin, origine) = match zone {
        None => (
            quest3d_gui::input::window_to_screen(Vec2::new(largeur, 0.0), largeur, hauteur),
            quest3d_gui::input::window_to_screen(Vec2::new(0.0, hauteur), largeur, hauteur),
        ),
        Some(z) => (
            zone_vers_interface(Vec2::new(z.origine.x + z.taille.x, z.origine.y), z),
            zone_vers_interface(Vec2::new(z.origine.x, z.origine.y + z.taille.y), z),
        ),
    };
    ((coin.x - origine.x) * (coin.y - origine.y)).abs().max(1.0)
}

/// La position a donner a `Camera::viewport_to_world` de la camera 3D du joueur 1 : la position de
/// la fenetre telle quelle (Bevy 0.20 retire l'origine du viewport), `None` hors de la zone du
/// joueur 1. Sans zone : la position brute, inchangee.
pub fn curseur_du_monde(curseur: Vec2, zone: Option<ZoneDeLInterface>) -> Option<Vec2> {
    match zone {
        None => Some(curseur),
        Some(zone) => zone.contient(curseur).then_some(curseur),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::curseur::tests::GLOBAL;
    use quest3d_gui::ui_scale;

    const L: f32 = 1920.0;
    const H: f32 = 1080.0;

    fn moitie_gauche() -> ZoneDeLInterface {
        ZoneDeLInterface { origine: Vec2::ZERO, taille: Vec2::new(960.0, H) }
    }

    fn proche(a: Vec2, b: Vec2) -> bool {
        (a - b).length() < 1e-3
    }

    /// Hors ecran partage, chaque conversion rend exactement le calcul d'avant ; en ecran partage,
    /// le point de la moitie gauche est rapporte a la moitie, la moitie droite est ignoree.
    #[test]
    fn les_conversions_gardent_le_calcul_d_avant_hors_ecran_partage() {
        let _g = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        for borne in [None, Some(16.0 / 9.0), Some(4.0 / 3.0)] {
            ui_scale::borner_le_format(borne);
            for (l, h) in [(L, H), (1024.0, 768.0), (3440.0, 1440.0)] {
                for p in [Vec2::ZERO, Vec2::new(l * 0.5, h * 0.5), Vec2::new(l - 1.0, h - 1.0), Vec2::new(1500.0, 20.0)] {
                    assert_eq!(point_d_interface(p, l, h, None), Some(quest3d_gui::input::window_to_screen(p, l, h)));
                    assert_eq!(point_en_fenetre(p, l, h, None), quest3d_gui::input::screen_to_window(p, l, h));
                    assert_eq!(curseur_du_monde(p, None), Some(p));
                }
                let avant = {
                    let coin = quest3d_gui::input::window_to_screen(Vec2::new(l, 0.0), l, h);
                    let origine = quest3d_gui::input::window_to_screen(Vec2::new(0.0, h), l, h);
                    ((coin.x - origine.x) * (coin.y - origine.y)).abs().max(1.0)
                };
                assert_eq!(aire_de_l_interface(l, h, None), avant);
            }
        }
        ui_scale::borner_le_format(None);
    }

    #[test]
    fn en_ecran_partage_le_point_est_celui_de_la_moitie_gauche() {
        let _g = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        ui_scale::borner_le_format(Some(960.0 / H));
        let zone = Some(moitie_gauche());
        let e = ui_scale::hauteur_virtuelle() / H;
        let largeur_ui = 960.0 * e;
        // Centre de la moitie gauche : centre de l'interface du joueur 1.
        let centre = point_d_interface(Vec2::new(480.0, 540.0), L, H, zone).unwrap();
        assert!(proche(centre, Vec2::new(largeur_ui * 0.5, ui_scale::hauteur_virtuelle() * 0.5)), "{centre}");
        // Moitie droite : rien, pour l'interface comme pour le monde.
        for dehors in [Vec2::new(960.0, 540.0), Vec2::new(1500.0, 10.0), Vec2::new(1919.0, 1079.0)] {
            assert_eq!(point_d_interface(dehors, L, H, zone), None, "{dehors}");
            assert_eq!(curseur_du_monde(dehors, zone), None, "{dehors}");
        }
        // Le monde : position de la fenetre inchangee dans la moitie gauche.
        assert_eq!(curseur_du_monde(Vec2::new(480.0, 540.0), zone), Some(Vec2::new(480.0, 540.0)));
        // Aller-retour du harnais : le curseur pose retombe sur le point vise.
        for vise in [Vec2::new(largeur_ui * 0.5, 300.0), Vec2::new(10.0, 10.0), Vec2::new(largeur_ui - 5.0, 700.0)] {
            let fenetre = point_en_fenetre(vise, L, H, zone);
            assert!(fenetre.x < 960.0, "le curseur reste dans la moitie gauche : {fenetre}");
            assert!(proche(point_d_interface(fenetre, L, H, zone).unwrap(), vise), "{vise} -> {fenetre}");
        }
        // L'ancien calcul posait le centre de l'interface du joueur 1 au milieu de la fenetre,
        // donc dans la moitie du joueur 2.
        let avant = quest3d_gui::input::screen_to_window(Vec2::new(largeur_ui * 0.5, 300.0), L, H);
        assert!(avant.x >= 960.0, "{avant}");
        // Aire : l'interface de la moitie.
        let aire = aire_de_l_interface(L, H, zone);
        assert!((aire - largeur_ui * ui_scale::hauteur_virtuelle()).abs() < 1.0, "{aire}");
        ui_scale::borner_le_format(None);
    }

    /// Une zone qui ne part pas de l'origine (moitie droite, future interface du joueur 2) : la
    /// conversion inverse tient compte de l'origine.
    #[test]
    fn l_aller_retour_tient_compte_de_l_origine_de_la_zone() {
        let _g = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        ui_scale::borner_le_format(Some(960.0 / H));
        let zone = ZoneDeLInterface { origine: Vec2::new(960.0, 0.0), taille: Vec2::new(960.0, H) };
        let vise = Vec2::new(100.0, 200.0);
        let fenetre = interface_vers_zone(vise, zone);
        assert!(fenetre.x >= 960.0, "{fenetre}");
        assert!(proche(zone_vers_interface(fenetre, zone), vise));
        ui_scale::borner_le_format(None);
    }
}
