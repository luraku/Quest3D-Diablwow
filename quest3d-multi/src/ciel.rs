//! Ciel et meteo propres a chaque joueur (TSK-991, decision 17 du 2026-12-03).
//!
//! Chaque vue a son ciel : dome, disque solaire, lumiere directionnelle, emetteurs de meteo (pluie,
//! neige...) du joueur 1 sur [`COUCHE_CIEL_1`], ceux du joueur 2 sur [`COUCHE_CIEL_2`]. La camera 1
//! voit la premiere, jamais la seconde ; la camera 2 l'inverse (que les deux joueurs soient sur la meme
//! carte ou non). Le brouillard et l'ambiante sont des composants de chaque camera (`DistanceFog`,
//! `AmbientLight` en surcharge de `GlobalAmbientLight`). Bevy 0.20 filtre les lumieres directionnelles
//! par vue (`prepare_lights` : couches de la lumiere contre couches de la vue) : chaque vue est
//! eclairee par son seul soleil. Les ombres d'une lumiere ne sont projetees que par les maillages de
//! ses couches : sur une couche de ciel, aucune ombre (l'ecran partage coupe deja les ombres,
//! `prereglage::PREREGLAGE_ECRAN_PARTAGE`).
//!
//! A un joueur, rien de ceci n'existe : le ciel reste sur la couche 0.

use bevy::camera::visibility::RenderLayers;

/// Couche du ciel du joueur 1 en ecran partage (libre : 0 monde, 1-2 mode `Dual`, 3 eau, 7 voile,
/// 10 carte 2, 11 interface 2, 16+ portraits, 28-63 apercus).
pub const COUCHE_CIEL_1: usize = 12;
/// Couche du ciel du joueur 2.
pub const COUCHE_CIEL_2: usize = 13;

/// Les couches d'un element du ciel du joueur `indice` (0 ou 1).
pub fn couches_du_ciel(indice: u8) -> RenderLayers {
    RenderLayers::layer(if indice == 0 { COUCHE_CIEL_1 } else { COUCHE_CIEL_2 })
}

/// Les couches de la camera 1 en ecran partage : les siennes, plus celle de son ciel.
pub fn couches_de_la_camera_1(actuelles: Option<&RenderLayers>) -> RenderLayers {
    actuelles.cloned().unwrap_or_default().with(COUCHE_CIEL_1)
}

/// La camera 1 voit-elle deja son ciel ?
pub fn camera_1_voit_son_ciel(actuelles: Option<&RenderLayers>) -> bool {
    actuelles.is_some_and(|l| l.intersects(&RenderLayers::layer(COUCHE_CIEL_1)))
}

/// Les couches de la camera 2 a partir de celles qu'elle aurait sans ciel propre : jamais le ciel du
/// joueur 1, toujours le sien.
pub fn avec_le_ciel_du_joueur_2(couches: RenderLayers) -> RenderLayers {
    couches.without(COUCHE_CIEL_1).with(COUCHE_CIEL_2)
}

/// La carte dont le joueur 2 recoit l'ambiance : la sienne si elle est connue, celle du joueur 1 sinon.
pub fn carte_du_ciel_2(carte_du_joueur_2: Option<u32>, carte_du_joueur_1: u32) -> u32 {
    carte_du_joueur_2.unwrap_or(carte_du_joueur_1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cartes::{couches_de_la_camera_2, couches_de_la_carte_2};

    /// Chaque camera voit son ciel et jamais celui de l'autre, sur une meme carte comme sur deux.
    #[test]
    fn tsk991_17_chaque_camera_voit_son_seul_ciel() {
        let ciel_1 = couches_du_ciel(0);
        let ciel_2 = couches_du_ciel(1);
        assert!(!ciel_1.intersects(&ciel_2));
        // Camera 1 sans couches (couche 0), puis avec celles du client (0 et l'eau).
        for actuelles in [None, Some(RenderLayers::from_layers(&[0, 3]))] {
            let c1 = couches_de_la_camera_1(actuelles.as_ref());
            assert!(camera_1_voit_son_ciel(Some(&c1)) && !camera_1_voit_son_ciel(actuelles.as_ref()));
            assert!(c1.intersects(&ciel_1) && !c1.intersects(&ciel_2));
            assert!(c1.intersects(&RenderLayers::layer(0)), "le monde reste vu");
            for deux_cartes in [false, true] {
                let c2 = couches_de_la_camera_2(deux_cartes, Some(&c1)).unwrap();
                assert!(c2.intersects(&ciel_2), "la camera 2 voit son ciel");
                assert!(!c2.intersects(&ciel_1), "la camera 2 ne voit pas le ciel du joueur 1");
                assert_eq!(c2.intersects(&couches_de_la_carte_2()), deux_cartes);
                assert_eq!(c2.intersects(&RenderLayers::layer(0)), !deux_cartes, "meme carte : le monde commun");
            }
        }
        assert_eq!(carte_du_ciel_2(Some(571), 0), 571);
        assert_eq!(carte_du_ciel_2(None, 1), 1);
    }
}
