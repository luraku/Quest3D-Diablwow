//! Les projections monde -> ecran du joueur 1 en ecran partage (TSK-991, decision du 2026-12-02 sur
//! `role_icons::projeter_au_dessus`).
//!
//! Le binaire place des elements au-dessus des entites du monde en projetant un point avec la camera
//! 3D du joueur 1 (`Camera::world_to_viewport`) : icones de role et fleches de recolte
//! (`role_icons::projeter_au_dessus`), bulles de discussion (`chat_ui`), `!`/`?` des donneurs de
//! quete (`questgiver_status::position_marqueur`), plaques de nom (`nameplates` : cadres
//! `NamePlateN` de l'interface Lua, `Text2d` de l'interface legacy). Chacun rapportait le point au
//! centre (ou a l'origine) de toute la fenetre.
//!
//! En ecran partage, la camera 3D du joueur 1 et sa `GuiCamera` (qui dessine ces `Text2d`/`Sprite`)
//! ont pour viewport la moitie gauche. Sous Bevy 0.20, `world_to_viewport` rend une position de la
//! fenetre (pixels logiques) a laquelle il a deja ajoute l'origine du viewport (`bevy_camera`
//! 0.20.1, `world_to_viewport_core` : `... * target_rect.size() + target_rect.min`) : le point est
//! juste, c'est le repere d'arrivee qui ne l'etait pas. La `GuiCamera` centre son repere 2D sur son
//! viewport et y montre `hauteur_virtuelle` unites sur la hauteur de la moitie : rapporte au centre
//! de la fenetre, l'element etait decale d'un quart de fenetre vers la droite.
//!
//! Chaque conversion a un repli strict : sans zone (hors ecran partage), elle rend exactement le
//! calcul d'avant, expression pour expression (tests). Avec la zone du joueur 1, le point est rapporte
//! a la zone (centre ou origine, echelle de sa hauteur), et `None` hors d'elle : l'element est masque
//! plutot que dessine a cheval sur la moitie du joueur 2.

use bevy::math::Vec2;
use quest3d_gui::ui_scale;

use super::curseur::{zone_vers_interface, ZoneDeLInterface};

/// Repere 2D de la `GuiCamera` (unites d'interface, origine au centre de la vue, y vers le haut) du
/// point `vp` rendu par `world_to_viewport`. Sans zone : le calcul d'avant de
/// `role_icons::projeter_au_dessus` et `questgiver_status::position_marqueur`, sur toute la fenetre.
pub fn au_dessus_en_unites(vp: Vec2, largeur: f32, hauteur: f32, zone: Option<ZoneDeLInterface>) -> Option<Vec2> {
    match zone {
        None => {
            let k = ui_scale::pixels_vers_unites(hauteur);
            Some(Vec2::new((vp.x - largeur * 0.5) * k, (hauteur * 0.5 - vp.y) * k))
        }
        Some(z) => {
            if !z.contient(vp) {
                return None;
            }
            let k = ui_scale::pixels_vers_unites(z.taille.y);
            let centre = z.origine + z.taille * 0.5;
            Some(Vec2::new((vp.x - centre.x) * k, (centre.y - vp.y) * k))
        }
    }
}

/// Comme [`au_dessus_en_unites`], en pixels (sans echelle) : le calcul des plaques `Text2d` de
/// l'interface legacy (`nameplates::nameplate_ui_system`), garde tel quel hors ecran partage.
pub fn au_dessus_en_pixels(vp: Vec2, largeur: f32, hauteur: f32, zone: Option<ZoneDeLInterface>) -> Option<Vec2> {
    match zone {
        None => Some(Vec2::new(vp.x - largeur * 0.5, hauteur * 0.5 - vp.y)),
        Some(z) => {
            if !z.contient(vp) {
                return None;
            }
            let centre = z.origine + z.taille * 0.5;
            Some(Vec2::new(vp.x - centre.x, centre.y - vp.y))
        }
    }
}

/// Position d'une plaque `NamePlateN` (interface Lua, unites, origine bas-gauche de l'ecran
/// virtuel), `None` hors de l'ecran. Sans zone : le calcul d'avant de `nameplates::plaques_lua_system`
/// (`v * ecran / fenetre`, bornes de `ecran_virtuel` de la fenetre). Avec la zone du joueur 1 : la
/// conversion du curseur dans la zone (`zone_vers_interface`, bande du format borne comprise), bornee
/// par l'ecran virtuel de la moitie, et `None` hors de la moitie.
pub fn plaque(v: Vec2, largeur: f32, hauteur: f32, zone: Option<ZoneDeLInterface>) -> Option<Vec2> {
    let (p, ecran) = match zone {
        None => {
            let ecran = ui_scale::ecran_virtuel(largeur, hauteur);
            let (vers_x, vers_y) = (ecran.w / largeur.max(1.0), ecran.h / hauteur.max(1.0));
            (Vec2::new(v.x * vers_x, (hauteur - v.y) * vers_y), ecran)
        }
        Some(z) => {
            if !z.contient(v) {
                return None;
            }
            (zone_vers_interface(v, z), ui_scale::ecran_virtuel(z.taille.x, z.taille.y))
        }
    };
    // Hors de l'ecran : pas de plaque (elle deborderait sur le bord).
    if p.x < 0.0 || p.x > ecran.w || p.y < 0.0 || p.y > ecran.h {
        return None;
    }
    Some(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::curseur::tests::GLOBAL;

    const L: f32 = 1920.0;
    const H: f32 = 1080.0;

    fn moitie_gauche() -> ZoneDeLInterface {
        ZoneDeLInterface { origine: Vec2::ZERO, taille: Vec2::new(960.0, H) }
    }

    fn proche(a: Vec2, b: Vec2) -> bool {
        (a - b).length() < 1e-3
    }

    /// Hors ecran partage : les trois conversions rendent bit pour bit les calculs d'avant, format
    /// libre ou borne, fenetres 4:3, 16:9, 21:9, points dedans et dehors.
    #[test]
    fn hors_ecran_partage_le_calcul_est_celui_d_avant() {
        let _g = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        for borne in [None, Some(16.0 / 9.0), Some(4.0 / 3.0)] {
            ui_scale::borner_le_format(borne);
            for (l, h) in [(L, H), (1024.0, 768.0), (3440.0, 1440.0)] {
                for vp in [Vec2::ZERO, Vec2::new(l * 0.5, h * 0.5), Vec2::new(l - 1.0, h - 1.0), Vec2::new(1500.0, 20.0), Vec2::new(-30.0, h + 40.0)] {
                    // `role_icons::projeter_au_dessus` et `questgiver_status::position_marqueur` d'avant.
                    let k = ui_scale::pixels_vers_unites(h);
                    let avant = Vec2::new((vp.x - l * 0.5) * k, (h * 0.5 - vp.y) * k);
                    assert_eq!(au_dessus_en_unites(vp, l, h, None), Some(avant));
                    // `nameplates::nameplate_ui_system` d'avant.
                    assert_eq!(au_dessus_en_pixels(vp, l, h, None), Some(Vec2::new(vp.x - l * 0.5, h * 0.5 - vp.y)));
                    // `nameplates::plaques_lua_system` d'avant.
                    let ecran = ui_scale::ecran_virtuel(l, h);
                    let (vers_x, vers_y) = (ecran.w / l.max(1.0), ecran.h / h.max(1.0));
                    let (x, y) = (vp.x * vers_x, (h - vp.y) * vers_y);
                    let avant = (!(x < 0.0 || x > ecran.w || y < 0.0 || y > ecran.h)).then_some(Vec2::new(x, y));
                    assert_eq!(plaque(vp, l, h, None), avant, "{vp} {l}x{h} {borne:?}");
                }
            }
        }
        ui_scale::borner_le_format(None);
    }

    /// En ecran partage, le centre de la moitie gauche est le centre du repere de la `GuiCamera` du
    /// joueur 1, ses bords sont a une demi-hauteur et une demi-largeur virtuelles ; l'ancien calcul
    /// le decalait d'un quart de fenetre.
    #[test]
    fn en_ecran_partage_la_projection_tombe_dans_la_moitie_gauche() {
        let _g = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        ui_scale::borner_le_format(Some(960.0 / H));
        let zone = Some(moitie_gauche());
        let hv = ui_scale::hauteur_virtuelle();
        let k = hv / H;
        let demi_l = 480.0 * k;
        // Centre.
        assert!(proche(au_dessus_en_unites(Vec2::new(480.0, 540.0), L, H, zone).unwrap(), Vec2::ZERO));
        assert!(proche(au_dessus_en_pixels(Vec2::new(480.0, 540.0), L, H, zone).unwrap(), Vec2::ZERO));
        let ancien = au_dessus_en_unites(Vec2::new(480.0, 540.0), L, H, None).unwrap();
        assert!(proche(ancien, Vec2::new(-480.0 * k, 0.0)), "ancien calcul : un quart de fenetre a gauche : {ancien}");
        // Bords (bord gauche et haut compris, droit et bas exclus).
        assert!(proche(au_dessus_en_unites(Vec2::new(0.0, 0.0), L, H, zone).unwrap(), Vec2::new(-demi_l, hv * 0.5)));
        assert!(proche(au_dessus_en_unites(Vec2::new(959.0, 1079.0), L, H, zone).unwrap(), Vec2::new(479.0 * k, -539.0 * k)));
        assert!(proche(au_dessus_en_pixels(Vec2::new(0.0, 1079.0), L, H, zone).unwrap(), Vec2::new(-480.0, -539.0)));
        // Plaque Lua : centre de la moitie au centre de l'ecran virtuel du joueur 1.
        let ecran = ui_scale::ecran_virtuel(960.0, H);
        let p = plaque(Vec2::new(480.0, 540.0), L, H, zone).unwrap();
        assert!(proche(p, Vec2::new(ecran.w * 0.5, ecran.h * 0.5)), "{p} {ecran:?}");
        let coin = plaque(Vec2::new(0.0, 1079.0), L, H, zone).unwrap();
        assert!(proche(coin, Vec2::new(0.0, k)), "{coin}");
        ui_scale::borner_le_format(None);
    }

    /// En ecran partage, un point projete hors de la moitie gauche (moitie du joueur 2, au-dessus,
    /// au-dessous) masque l'element.
    #[test]
    fn en_ecran_partage_hors_de_la_moitie_l_element_est_masque() {
        let _g = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        ui_scale::borner_le_format(Some(960.0 / H));
        let zone = Some(moitie_gauche());
        for dehors in [Vec2::new(960.0, 540.0), Vec2::new(1500.0, 10.0), Vec2::new(1919.0, 1079.0), Vec2::new(-1.0, 540.0), Vec2::new(480.0, -5.0), Vec2::new(480.0, 1080.0)] {
            assert_eq!(au_dessus_en_unites(dehors, L, H, zone), None, "{dehors}");
            assert_eq!(au_dessus_en_pixels(dehors, L, H, zone), None, "{dehors}");
            assert_eq!(plaque(dehors, L, H, zone), None, "{dehors}");
            // Hors ecran partage, le meme point de la fenetre etait place (sauf hors fenetre).
            if (0.0..L).contains(&dehors.x) && (0.0..H).contains(&dehors.y) {
                assert!(au_dessus_en_unites(dehors, L, H, None).is_some());
            }
        }
        ui_scale::borner_le_format(None);
    }

    /// TSK-991 etape 9 : la meme conversion sert au joueur 2, avec la zone de sa moitie droite : le
    /// centre de la moitie droite au centre du repere de sa camera d'interface, ses bords a une
    /// demi-largeur et une demi-hauteur virtuelles ; un point de la moitie gauche (vue du joueur 1) est
    /// masque, et un point de la moitie droite l'est pour le joueur 1.
    #[test]
    fn tsk991_9_la_projection_du_joueur_2_tombe_dans_la_moitie_droite() {
        let _g = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        let droite = ZoneDeLInterface { origine: Vec2::new(960.0, 0.0), taille: Vec2::new(960.0, H) };
        let k = ui_scale::pixels_vers_unites(H);
        let hv = ui_scale::hauteur_virtuelle();
        assert!(proche(au_dessus_en_unites(Vec2::new(1440.0, 540.0), L, H, Some(droite)).unwrap(), Vec2::ZERO));
        assert!(proche(au_dessus_en_unites(Vec2::new(960.0, 0.0), L, H, Some(droite)).unwrap(), Vec2::new(-480.0 * k, hv * 0.5)));
        assert!(proche(au_dessus_en_unites(Vec2::new(1919.0, 1079.0), L, H, Some(droite)).unwrap(), Vec2::new(479.0 * k, -539.0 * k)));
        for gauche in [Vec2::new(480.0, 540.0), Vec2::new(959.0, 10.0), Vec2::ZERO] {
            assert_eq!(au_dessus_en_unites(gauche, L, H, Some(droite)), None, "{gauche}");
        }
        assert_eq!(au_dessus_en_unites(Vec2::new(1440.0, 540.0), L, H, Some(moitie_gauche())), None);
    }
}
