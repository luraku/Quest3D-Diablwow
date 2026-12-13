//! TSK-1104 -- regles des commandes tactiles, sans Bevy ni Android : ou tombent les boutons,
//! quel role prend un doigt, ce que le joystick demande, ce qu'est un tap. `tactile.rs` (Android)
//! les applique ; elles sont testees ici sur le bureau.
//!
//! Coordonnees : celles de la fenetre (pixels logiques, origine en haut a gauche, Y vers le bas),
//! comme `TouchInput::position` une fois ramenee par `echelle_rendu::position_du_toucher` (TSK-1107 :
//! surface reduite sous Android, doigts en pixels de l'ecran).

use std::collections::HashSet;

use bevy::math::{Rect, Vec2};

use crate::keybindings::Action;

/// Ce que fait un bouton virtuel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effet {
    /// Tenu tant que le doigt est pose (saut, cible, interaction).
    Action(Action),
    /// Emplacement 1 a 6 de la barre d'action, 7 a 12 quand la page est tournee.
    Sort(u8),
    /// Tourne la page des sorts (1-6 / 7-12).
    Page,
    /// TSK-1110 : lance ou arrete le mode survie (`.survie` / `.survie stop`).
    Survie,
    /// TSK-1448 : bascule la vue du dessus (comme `F6`).
    VueDessus,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Bouton {
    pub zone: Rect,
    pub effet: Effet,
    pub libelle: &'static str,
}

/// Rayon du joystick, en part de la hauteur de l'ecran.
pub const RAYON_JOYSTICK: f32 = 0.11;
/// En deca, le joystick ne demande rien.
pub const ZONE_MORTE: f32 = 0.25;
/// Radians de camera par pixel glisse.
pub const SENSIBILITE_CAMERA: f32 = 0.006;
/// Metres de zoom par pixel de pincement.
pub const SENSIBILITE_ZOOM: f32 = 0.03;

/// Les boutons, en bas a droite (le centre du bas garde la barre d'action du client, le bas a
/// gauche la discussion) : saut dans le coin, cible et interaction a sa gauche, deux rangees de
/// trois sorts au-dessus, la page des sorts a cote.
pub fn disposition(largeur: f32, hauteur: f32) -> Vec<Bouton> {
    let u = hauteur * 0.105; // cote d'un bouton
    let marge = hauteur * 0.03;
    let pas = u * 1.15;
    let droite = largeur - marge;
    let bas = hauteur - marge;
    let carre = |colonne: f32, rangee: f32, taille: f32| {
        let x1 = droite - colonne * pas;
        let y1 = bas - rangee * pas;
        Rect::new(x1 - taille, y1 - taille, x1, y1)
    };
    let mut b = vec![
        Bouton { zone: carre(0.0, 0.0, u * 1.3), effet: Effet::Action(Action::Jump), libelle: "Saut" },
        Bouton { zone: carre(1.3, 0.0, u), effet: Effet::Action(Action::TargetNearestEnemy), libelle: "Cible" },
        Bouton { zone: carre(2.3, 0.0, u), effet: Effet::Action(Action::Interact), libelle: "Agir" },
    ];
    for i in 0..6u8 {
        let (colonne, rangee) = ((i % 3) as f32, 1.3 + (i / 3) as f32);
        b.push(Bouton { zone: carre(colonne, rangee, u), effet: Effet::Sort(i + 1), libelle: ["1", "2", "3", "4", "5", "6"][i as usize] });
    }
    b.push(Bouton { zone: carre(3.0, 1.3, u * 0.8), effet: Effet::Page, libelle: "7-12" });
    // TSK-1110 : au-dessus des sorts, dans la meme colonne de droite.
    b.push(Bouton { zone: carre(0.0, 3.4, u * 0.9), effet: Effet::Survie, libelle: "Survie" });
    // TSK-1448 : a gauche du bouton Survie.
    b.push(Bouton { zone: carre(1.0, 3.4, u * 0.9), effet: Effet::VueDessus, libelle: "Vue" });
    b
}

/// Action de barre d'un emplacement (1 a 12) ; `None` au-dela de ce que la barre lie.
pub fn emplacement(n: u8) -> Option<Action> {
    Some(match n {
        1 => Action::ActionBar1,
        2 => Action::ActionBar2,
        3 => Action::ActionBar3,
        4 => Action::ActionBar4,
        5 => Action::ActionBar5,
        6 => Action::ActionBar6,
        7 => Action::ActionBar7,
        8 => Action::ActionBar8,
        9 => Action::ActionBar9,
        10 => Action::ActionBar10,
        _ => return None,
    })
}

/// Ce que tient un bouton, page comprise.
pub fn action_du_bouton(effet: Effet, page_tournee: bool) -> Option<Action> {
    match effet {
        Effet::Action(a) => Some(a),
        Effet::Sort(n) => emplacement(if page_tournee { n + 6 } else { n }),
        Effet::Page | Effet::Survie | Effet::VueDessus => None,
    }
}

/// Le role d'un doigt, fixe a sa pose.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Role {
    /// Sur un bouton virtuel (indice dans `disposition`).
    Bouton(usize),
    /// Sur un cadre de l'interface : le doigt fait la souris.
    Souris,
    /// Moitie gauche, hors interface : joystick flottant centre a la pose.
    Joystick { origine: Vec2 },
    /// Moitie droite, hors interface : camera ; un tap y cible.
    Camera,
}

/// En jeu : bouton d'abord, puis interface, puis la moitie de l'ecran. Hors du jeu (avant-jeu),
/// tout doigt fait la souris.
pub fn role_de(point: Vec2, largeur: f32, boutons: &[Bouton], sur_interface: bool, en_jeu: bool) -> Role {
    if !en_jeu {
        return Role::Souris;
    }
    if let Some(i) = boutons.iter().position(|b| b.zone.contains(point)) {
        return Role::Bouton(i);
    }
    if sur_interface {
        return Role::Souris;
    }
    if point.x < largeur * 0.5 {
        Role::Joystick { origine: point }
    } else {
        Role::Camera
    }
}

/// Deflexion du joystick, bornee au rayon : x vers la droite, y vers l'avant (haut de l'ecran).
pub fn deflexion(origine: Vec2, point: Vec2, rayon: f32) -> Vec2 {
    let d = (point - origine) / rayon.max(1.0);
    let d = Vec2::new(d.x, -d.y);
    if d.length() > 1.0 { d.normalize() } else { d }
}

/// TSK-1448 : en vue du dessus, la deflexion passe telle quelle (analogique, relative a l'ecran) au-dela de la
/// zone morte, comme le stick de la manette.
pub fn stick_du_dessus(deflexion: Vec2) -> Vec2 {
    if deflexion.length() < ZONE_MORTE { Vec2::ZERO } else { deflexion }
}

/// Les deplacements que demande une deflexion (memes seuils que le stick de la manette).
pub fn actions_du_joystick(deflexion: Vec2) -> HashSet<Action> {
    crate::manette::actions_de(deflexion, ZONE_MORTE, |_| false, false)
}

/// Tap simple ou double (doigt de camera leve vite sans bouger).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Geste {
    Tap(Vec2),
    DoubleTap(Vec2),
}

#[derive(Debug, Default, Clone)]
pub struct DetecteurDeTap {
    dernier: Option<(f64, Vec2)>,
}

impl DetecteurDeTap {
    pub const DUREE_MAX: f64 = 0.3;
    pub const ECART_MAX: f64 = 0.35;
    pub const BOUGE_MAX: f32 = 24.0;
    pub const DISTANCE_DOUBLE: f32 = 80.0;

    /// Un doigt pose a `debut` en `depart`, leve a `fin` en `arrivee`.
    pub fn leve(&mut self, debut: f64, fin: f64, depart: Vec2, arrivee: Vec2) -> Option<Geste> {
        if fin - debut > Self::DUREE_MAX || depart.distance(arrivee) > Self::BOUGE_MAX {
            return None;
        }
        if let Some((t, p)) = self.dernier.take() {
            if fin - t <= Self::ECART_MAX && p.distance(arrivee) <= Self::DISTANCE_DOUBLE {
                return Some(Geste::DoubleTap(arrivee));
            }
        }
        self.dernier = Some((fin, arrivee));
        Some(Geste::Tap(arrivee))
    }
}

/// Variation de distance de la camera pour un pincement : ecarter les doigts rapproche.
pub fn zoom_du_pincement(ecart_avant: f32, ecart_apres: f32) -> f32 {
    (ecart_avant - ecart_apres) * SENSIBILITE_ZOOM
}

/// TSK-1110 : ce que dit le bouton « Survie » selon qu'une partie tourne, et le libelle a montrer
/// apres l'appui.
pub fn commande_de_survie(en_cours: bool) -> (&'static str, &'static str) {
    if en_cours { (".survie stop", "Survie") } else { (".survie", "Stop") }
}

/// Rotation de camera pour un glisser (convention de `CameraManette` : lacet += x, tangage -= y).
pub fn rotation_du_glisser(delta: Vec2) -> Vec2 {
    Vec2::new(-delta.x, delta.y) * SENSIBILITE_CAMERA
}

#[cfg(test)]
mod tests {
    use super::*;

    const L: f32 = 2340.0;
    const H: f32 = 1080.0;

    #[test]
    fn les_boutons_tiennent_dans_l_ecran_sans_se_chevaucher() {
        let b = disposition(L, H);
        assert_eq!(b.len(), 12);
        assert_eq!(b.iter().filter(|x| x.effet == Effet::Survie).count(), 1, "un bouton Survie");
        assert_eq!(b.iter().filter(|x| x.effet == Effet::VueDessus).count(), 1, "un bouton Vue (TSK-1448)");
        let ecran = Rect::new(0.0, 0.0, L, H);
        for (i, x) in b.iter().enumerate() {
            assert!(ecran.contains(x.zone.min) && ecran.contains(x.zone.max), "{} hors de l'ecran", x.libelle);
            // A droite du centre : la barre d'action du client et la discussion restent libres.
            assert!(x.zone.min.x > L * 0.6, "{} empiete sur le centre", x.libelle);
            for y in &b[i + 1..] {
                assert!(x.zone.intersect(y.zone).is_empty(), "{} chevauche {}", x.libelle, y.libelle);
            }
        }
    }

    #[test]
    fn le_role_suit_bouton_interface_puis_moitie() {
        let b = disposition(L, H);
        let saut = b.iter().position(|x| x.effet == Effet::Action(Action::Jump)).unwrap();
        assert_eq!(role_de(b[saut].zone.center(), L, &b, true, true), Role::Bouton(saut), "le bouton passe avant l'interface");
        assert_eq!(role_de(Vec2::new(300.0, 500.0), L, &b, true, true), Role::Souris);
        assert_eq!(role_de(Vec2::new(300.0, 500.0), L, &b, false, true), Role::Joystick { origine: Vec2::new(300.0, 500.0) });
        assert_eq!(role_de(Vec2::new(1500.0, 300.0), L, &b, false, true), Role::Camera);
        assert_eq!(role_de(b[saut].zone.center(), L, &b, false, false), Role::Souris, "avant le jeu, tout est souris");
    }

    #[test]
    fn le_joystick_avance_recule_et_glisse_au_dela_de_la_zone_morte() {
        let o = Vec2::new(400.0, 600.0);
        let r = RAYON_JOYSTICK * H;
        assert!(actions_du_joystick(deflexion(o, o + Vec2::new(0.0, -r * 0.1), r)).is_empty(), "zone morte");
        let avant = actions_du_joystick(deflexion(o, o + Vec2::new(0.0, -r), r));
        assert_eq!(avant, HashSet::from([Action::MoveForward]));
        let arriere_droite = actions_du_joystick(deflexion(o, o + Vec2::new(r, r), r));
        assert_eq!(arriere_droite, HashSet::from([Action::MoveBackward, Action::StrafeRight]));
        assert!((deflexion(o, o + Vec2::new(0.0, -5.0 * r), r).length() - 1.0).abs() < 1e-5, "bornee au rayon");
    }

    /// TSK-1448 : vue du dessus, deflexion analogique au-dela de la zone morte (360 degres, pas huit directions).
    #[test]
    fn tsk1448_le_joystick_du_dessus_est_analogique() {
        let o = Vec2::new(400.0, 600.0);
        let r = RAYON_JOYSTICK * H;
        assert_eq!(stick_du_dessus(deflexion(o, o + Vec2::new(0.0, -r * 0.1), r)), Vec2::ZERO, "zone morte");
        let d = stick_du_dessus(deflexion(o, o + Vec2::new(r * 0.3, -r * 0.6), r));
        assert!((d - Vec2::new(0.3, 0.6)).length() < 1e-5, "{d}");
    }

    #[test]
    fn tap_double_tap_et_glisser() {
        let mut d = DetecteurDeTap::default();
        let p = Vec2::new(1500.0, 400.0);
        assert_eq!(d.leve(0.0, 0.1, p, p), Some(Geste::Tap(p)));
        assert_eq!(d.leve(0.2, 0.3, p, p + Vec2::new(5.0, 0.0)), Some(Geste::DoubleTap(p + Vec2::new(5.0, 0.0))));
        assert_eq!(d.leve(1.0, 1.1, p, p), Some(Geste::Tap(p)), "apres un double, on repart d'un simple");
        assert_eq!(d.leve(2.0, 2.1, p, p + Vec2::new(100.0, 0.0)), None, "un glisser n'est pas un tap");
        assert_eq!(d.leve(3.0, 3.6, p, p), None, "un appui long n'est pas un tap");
        assert_eq!(d.leve(4.0, 4.1, p, p), Some(Geste::Tap(p)));
        assert_eq!(d.leve(5.0, 5.1, p, p), Some(Geste::Tap(p)), "trop tard pour un double");
    }

    #[test]
    fn la_page_tourne_les_sorts_et_le_pincement_zoome() {
        assert_eq!(action_du_bouton(Effet::Sort(1), false), Some(Action::ActionBar1));
        assert_eq!(action_du_bouton(Effet::Sort(4), true), Some(Action::ActionBar10));
        assert_eq!(action_du_bouton(Effet::Sort(5), true), None, "la barre ne lie que dix emplacements");
        assert_eq!(action_du_bouton(Effet::Page, false), None);
        assert_eq!(action_du_bouton(Effet::Survie, false), None, "le bouton Survie parle, il ne tient pas d'action");
        assert_eq!(action_du_bouton(Effet::VueDessus, false), None, "le bouton Vue bascule, il ne tient pas d'action");
        assert_eq!(commande_de_survie(false), (".survie", "Stop"));
        assert_eq!(commande_de_survie(true), (".survie stop", "Survie"));
        assert!(zoom_du_pincement(100.0, 300.0) < 0.0, "ecarter rapproche la camera");
        assert!(rotation_du_glisser(Vec2::new(100.0, 0.0)).x < 0.0, "glisser a droite tourne comme le stick a droite");
    }
}
