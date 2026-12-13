//! Vue du dessus facon Diablo (TSK-1439, decisions DEC-050 du 2026-12-04).
//!
//! La camera se pose par-dessus le mode de suivi existant (`follow_camera_system` du binaire), sans
//! le modifier : angle fixe a 55 degres, lacet fixe (nord en haut), aucune rotation. A l'interieur
//! d'un groupe WMO interieur, en instance ou en vol, la vue redevient normale (suspension).
//!
//! Le crate ne depend que de Bevy : il porte la ressource [`VueDessus`] et les fonctions pures
//! (pose, zoom, lissage, occultants, hysteresis, preregleur). Le binaire (`src/vue_dessus.rs`)
//! garde les systemes, la CVar, la touche et les branchements (plan lointain).
//!
//! Organisation :
//! - [`clic`] : clic gauche facon Diablo (suivre le curseur, approcher et attaquer ou interagir), E4 ;
//! - [`deux`] : deux joueurs en ecran partage, camera commune et laisse (E7, TSK-1447) ;
//! - [`camera`] : pose de la camera, zoom, lissage de la hauteur, tangage contre la falaise, ombres ;
//! - [`fondu`] : fondu trame des occultants (materiau etendu, niveau dans le `MeshTag`) et silhouette du joueur ;
//! - [`interface`] : plaques, halo au sol, textes de combat flottants du mode, fleche hors champ (E5) ;
//! - [`occultation`] : occultants entre la camera et le joueur (segment et boites), hysteresis ;
//! - [`prereglage`] : preregleur graphique de la vue, par-dessus le classique ;
//! - [`visee`] : visee assistee au stick droit, debit des `SET_FACING` en mouvement (E2).

use bevy::prelude::*;

pub mod camera;
pub mod clic;
pub mod deux;
pub mod fondu;
pub mod interface;
pub mod occultation;
pub mod prereglage;
pub mod visee;

/// Duree de la transition entre la vue normale et la vue du dessus (s).
pub const DUREE_TRANSITION_S: f32 = 0.4;
/// Hysteresis de la detection d'interieur : entree apres 0,3 s continue dedans, sortie apres 0,8 s dehors.
pub const ENTREE_INTERIEUR_S: f32 = 0.3;
pub const SORTIE_INTERIEUR_S: f32 = 0.8;

/// Etat de la vue du dessus. Toujours presente dans le binaire ; sans effet tant que
/// [`VueDessus::en_effet`] est faux (vue normale strictement inchangee).
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct VueDessus {
    /// Choix du joueur en jeu libre (CVar `quest3dVueDessus`, 0 par defaut).
    pub choix_libre: bool,
    /// Choix du joueur en survie (CVar `quest3dVueDessusSurvie`) : 1 par defaut, sauf Android et Steam Deck.
    pub choix_survie: bool,
    /// Visee assistee au stick droit (CVar `quest3dVueDessusVisee`, active par defaut : decision 6).
    pub visee_assistee: bool,
    /// Voulue a cette image (choix du contexte, survie ou jeu libre).
    pub active: bool,
    /// Vue normale imposee (interieur, instance, vol, vehicule...).
    pub suspendue: bool,
    /// Avancement de la transition, 0 (vue normale) a 1 (vue du dessus).
    pub melange: f32,
    /// Hauteur lissee du pivot (yd de scene), `None` avant la premiere image.
    pub pivot_y: Option<f32>,
    /// Tangage courant (radians), lisse vers celui que demande le relief.
    pub tangage: f32,
    pub interieur: DetecteurInterieur,
    /// Reglages d'ombres d'avant la vue (distance, premiere borne, cascades), restaures a la sortie.
    pub ombres_avant: Option<(f32, f32, usize)>,
    /// Le ciel a ete masque par la vue (restaure a la sortie).
    pub ciel_masque: bool,
}

impl VueDessus {
    /// `defaut_survie` : faux sur Android et sur le Steam Deck (decision 4).
    pub fn nouvelle(defaut_survie: bool) -> Self {
        Self {
            choix_libre: false,
            choix_survie: defaut_survie,
            visee_assistee: true,
            active: false,
            suspendue: false,
            melange: 0.0,
            pivot_y: None,
            tangage: camera::TANGAGE,
            interieur: DetecteurInterieur::default(),
            ombres_avant: None,
            ciel_masque: false,
        }
    }

    /// La vue du dessus commande la camera et l'intention (ni suspendue ni coupee).
    pub fn en_vigueur(&self) -> bool {
        self.active && !self.suspendue
    }

    /// La camera est (au moins en partie) celle du dessus : transition comprise.
    pub fn en_effet(&self) -> bool {
        self.melange > 0.0
    }

    /// Le choix du contexte courant (pour la touche de bascule).
    pub fn choix_mut(&mut self, en_survie: bool) -> &mut bool {
        if en_survie {
            &mut self.choix_survie
        } else {
            &mut self.choix_libre
        }
    }

    /// Avance la transition vers la vue voulue ; rend le facteur adouci (0..1) a appliquer a la pose.
    pub fn avancer_la_transition(&mut self, dt: f32) -> f32 {
        let cible = if self.en_vigueur() { 1.0 } else { 0.0 };
        let pas = dt / DUREE_TRANSITION_S;
        self.melange = if self.melange < cible { (self.melange + pas).min(cible) } else { (self.melange - pas).max(cible) };
        adoucir(self.melange)
    }
}

/// Courbe douce (smoothstep) de la transition.
pub fn adoucir(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// La vue du dessus est-elle voulue ? En survie, le choix de survie ; ailleurs, celui du jeu libre.
pub fn vue_voulue(en_survie: bool, choix_libre: bool, choix_survie: bool) -> bool {
    if en_survie {
        choix_survie
    } else {
        choix_libre
    }
}

/// Raisons d'imposer la vue normale (decision 3 : instances en vue normale ; etude § 2.3).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Suspension {
    /// Le mode de camera n'est pas le suivi (orbite, FPS, cinema).
    pub hors_suivi: bool,
    pub en_instance: bool,
    /// Detection d'interieur (apres hysteresis).
    pub interieur: bool,
    pub en_vol: bool,
    /// Vehicule, trajectoire imposee (taxi), cinematique, point de vue a distance.
    pub controle_externe: bool,
}

impl Suspension {
    pub fn suspend(&self) -> bool {
        self.hors_suivi || self.en_instance || self.interieur || self.en_vol || self.controle_externe
    }
}

/// Detection d'interieur avec hysteresis temporelle : entree apres [`ENTREE_INTERIEUR_S`] de
/// mesures « dedans » continues, sortie apres [`SORTIE_INTERIEUR_S`] de mesures « dehors ».
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DetecteurInterieur {
    pub dedans: bool,
    /// Temps continu passe dans l'etat contraire a `dedans`.
    contraire_s: f32,
}

impl DetecteurInterieur {
    pub fn maj(&mut self, mesure_dedans: bool, dt: f32) -> bool {
        if mesure_dedans == self.dedans {
            self.contraire_s = 0.0;
            return self.dedans;
        }
        self.contraire_s += dt;
        let seuil = if self.dedans { SORTIE_INTERIEUR_S } else { ENTREE_INTERIEUR_S };
        if self.contraire_s >= seuil {
            self.dedans = mesure_dedans;
            self.contraire_s = 0.0;
        }
        self.dedans
    }
}

/// Intention de mouvement vue du dessus (etude § 3.1) : des qu'on bouge, « avant » seul ; ni pas de
/// cote ni recul (l'avatar s'oriente deja dans la direction du deplacement). Rend
/// (avant, arriere, gauche, droite).
pub fn vers_l_avant(avant: bool, arriere: bool, gauche: bool, droite: bool) -> (bool, bool, bool, bool) {
    (avant || arriere || gauche || droite, false, false, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_vue_suit_le_choix_du_contexte() {
        assert!(vue_voulue(true, false, true), "survie : choix de survie");
        assert!(!vue_voulue(false, false, true), "jeu libre : choix libre");
        assert!(vue_voulue(false, true, false));
        let mut v = VueDessus::nouvelle(false);
        *v.choix_mut(true) = true;
        assert!(v.choix_survie && !v.choix_libre);
    }

    #[test]
    fn par_defaut_rien_ne_change() {
        let v = VueDessus::nouvelle(true);
        assert!(!v.active && !v.en_vigueur() && !v.en_effet(), "la ressource seule n'a aucun effet");
        assert!(!v.choix_libre && v.choix_survie);
    }

    #[test]
    fn la_transition_dure_0_4_s_et_revient() {
        let mut v = VueDessus::nouvelle(true);
        v.active = true;
        let mut s = 0.0;
        for _ in 0..4 {
            s = v.avancer_la_transition(0.1);
        }
        assert!((v.melange - 1.0).abs() < 1e-5 && (s - 1.0).abs() < 1e-5);
        v.suspendue = true;
        v.avancer_la_transition(0.2);
        assert!((v.melange - 0.5).abs() < 1e-5);
        assert!((adoucir(0.5) - 0.5).abs() < 1e-6 && adoucir(0.25) < 0.25, "courbe douce");
        v.avancer_la_transition(1.0);
        assert_eq!(v.melange, 0.0);
        assert!(!v.en_effet());
    }

    #[test]
    fn l_interieur_entre_apres_0_3_s_et_sort_apres_0_8_s() {
        let mut d = DetecteurInterieur::default();
        assert!(!d.maj(true, 0.2));
        assert!(!d.maj(false, 0.1), "une mesure dehors remet le compte a zero");
        assert!(!d.maj(true, 0.2));
        assert!(d.maj(true, 0.15), "0,35 s continues dedans");
        assert!(d.maj(false, 0.5));
        assert!(d.maj(true, 0.1));
        assert!(d.maj(false, 0.5));
        assert!(!d.maj(false, 0.35), "0,85 s continues dehors");
    }

    #[test]
    fn l_intention_passe_en_avant_seul() {
        assert_eq!(vers_l_avant(false, true, false, false), (true, false, false, false));
        assert_eq!(vers_l_avant(false, false, true, true), (true, false, false, false));
        assert_eq!(vers_l_avant(false, false, false, false), (false, false, false, false));
    }

    #[test]
    fn chaque_raison_suspend() {
        assert!(!Suspension::default().suspend());
        assert!(Suspension { en_instance: true, ..default() }.suspend());
        assert!(Suspension { interieur: true, ..default() }.suspend());
        assert!(Suspension { en_vol: true, ..default() }.suspend());
        assert!(Suspension { hors_suivi: true, ..default() }.suspend());
        assert!(Suspension { controle_externe: true, ..default() }.suspend());
    }
}
