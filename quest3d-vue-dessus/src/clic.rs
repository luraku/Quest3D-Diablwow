//! Etape E4 (decision 1, etude § 3.3) : clic gauche facon Diablo. Clic maintenu sur le sol : le heros suit le
//! curseur ; clic sur un ennemi : il s'en approche puis attaque ; clic sur un PNJ ou un objet : il s'en approche
//! puis interagit. Deplacement en ligne droite (le glissement du suivi contourne les angles legers), arret a
//! l'arrivee ou sur blocage.

use bevy::prelude::*;

/// Arret a cette distance (yd, plan horizontal) d'un point du sol.
pub const ARRET_SOL: f32 = 0.5;
/// Distance d'arret devant un ennemi (sous la portee de melee de 5 yd du serveur).
pub const PORTEE_ATTAQUE: f32 = 3.0;
/// Distance d'arret devant un PNJ ou un objet (sous la portee d'interaction).
pub const PORTEE_INTERACTION: f32 = 3.0;
/// Blocage : l'avatar a fait moins de [`PROGRES_MIN`] yd en [`BLOCAGE_S`] s.
pub const BLOCAGE_S: f32 = 0.5;
pub const PROGRES_MIN: f32 = 0.25;
/// Rayon de la sphere de clic autour d'une unite (celui de `mouse_target_picking_system`) et hauteur de son centre.
pub const RAYON_UNITE: f32 = 1.5;
pub const CENTRE_UNITE: f32 = 1.0;

/// Ce que fait le heros arrive pres de l'unite cliquee.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum But {
    Attaquer,
    Interagir,
}

/// Ce que vise le clic.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Geste {
    /// Point du sol (suivi du curseur tant que le bouton est tenu).
    Sol(Vec3),
    /// Unite ou objet du monde (GUID), et ce qu'on en fait a l'arrivee.
    Unite(u64, But),
    /// Unite seulement ciblee (autre joueur) : pas de deplacement.
    Cibler(u64),
}

/// Ce que l'ordre demande a cette image.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pas {
    /// Marcher dans cette direction (unitaire, horizontale).
    Avancer(Vec3),
    /// Arrive : `Some(but)` devant une unite, `None` au point du sol.
    Arrive(Option<But>),
    /// L'avatar n'avance plus (mur, falaise) : l'ordre s'arrete.
    Bloque,
    /// L'unite visee a disparu.
    Perdu,
}

/// Ordre de deplacement en cours, issu d'un clic.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ordre {
    pub geste: Geste,
    repere: Option<Vec3>,
    depuis: f32,
}

impl Ordre {
    /// `None` pour un geste sans deplacement ([`Geste::Cibler`]).
    pub fn nouveau(geste: Geste) -> Option<Self> {
        (!matches!(geste, Geste::Cibler(_))).then_some(Self { geste, repere: None, depuis: 0.0 })
    }

    /// Le point du sol suivi change (bouton tenu) ; le blocage n'est pas remis a zero.
    pub fn viser_le_sol(&mut self, point: Vec3) {
        self.geste = Geste::Sol(point);
    }

    /// Pas de l'image : `avatar` (pieds), `unite` la position de l'unite visee (`None` si elle a disparu).
    pub fn pas(&mut self, avatar: Vec3, unite: Option<Vec3>, dt: f32) -> Pas {
        let (but, seuil, cible) = match self.geste {
            Geste::Sol(p) => (None, ARRET_SOL, p),
            Geste::Unite(_, b) => match unite {
                Some(p) => (Some(b), if b == But::Attaquer { PORTEE_ATTAQUE } else { PORTEE_INTERACTION }, p),
                None => return Pas::Perdu,
            },
            Geste::Cibler(_) => return Pas::Arrive(None),
        };
        let ecart = Vec3::new(cible.x - avatar.x, 0.0, cible.z - avatar.z);
        if ecart.length() <= seuil {
            return Pas::Arrive(but);
        }
        match self.repere {
            Some(r) if Vec2::new(avatar.x - r.x, avatar.z - r.z).length() < PROGRES_MIN => {
                self.depuis += dt;
                if self.depuis >= BLOCAGE_S {
                    return Pas::Bloque;
                }
            }
            _ => {
                self.repere = Some(avatar);
                self.depuis = 0.0;
            }
        }
        Pas::Avancer(ecart.normalize())
    }
}

/// Unite sous le rayon du curseur : la plus proche de la camera dont la sphere ([`RAYON_UNITE`], centre a
/// [`CENTRE_UNITE`] au-dessus des pieds) coupe le rayon a moins de `t_max`.
pub fn unite_sous_le_rayon<T: Copy>(origine: Vec3, direction: Vec3, unites: impl IntoIterator<Item = (T, Vec3)>, t_max: f32) -> Option<T> {
    unites
        .into_iter()
        .filter_map(|(id, pieds)| {
            let centre = pieds + Vec3::Y * CENTRE_UNITE;
            let t = (centre - origine).dot(direction);
            (t > 0.2 && t <= t_max && centre.distance(origine + direction * t) <= RAYON_UNITE).then_some((id, t))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}

/// Point du sol sous le curseur : l'impact du rayon sur les colliders (distance `impact`), sinon le plan
/// horizontal `plan_y` (hauteur des pieds), `None` si le rayon ne descend pas.
pub fn point_au_sol(origine: Vec3, direction: Vec3, impact: Option<f32>, plan_y: f32) -> Option<Vec3> {
    if let Some(t) = impact {
        return Some(origine + direction * t);
    }
    (direction.y < -1e-4).then(|| origine + direction * ((plan_y - origine.y) / direction.y))
}

/// Etat du bouton gauche capte par la vue du dessus : un appui hors de l'interface ouvre un geste, qui dure
/// tant que le bouton est tenu (suivi du curseur sur le sol).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BoutonCapte {
    /// Un geste est ouvert.
    pub capte: bool,
    /// Le geste vient de s'ouvrir a cette image.
    pub nouveau: bool,
}

impl BoutonCapte {
    /// `appui` : le bouton est vu enfonce (avant d'etre efface pour le reste du jeu) ; `tenu` : il l'est encore
    /// physiquement ; `sur_interface` : un cadre est sous le curseur (le clic lui reste) ; `en_vigueur` : la vue
    /// du dessus commande. Rend vrai si le bouton doit etre efface pour le reste du jeu.
    pub fn maj(&mut self, appui: bool, tenu: bool, sur_interface: bool, en_vigueur: bool) -> bool {
        self.nouveau = false;
        if !en_vigueur {
            self.capte = false;
            return false;
        }
        if self.capte {
            self.capte = tenu;
            return appui;
        }
        if appui && !sur_interface {
            self.capte = true;
            self.nouveau = true;
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_heros_va_au_point_puis_s_arrete() {
        let mut o = Ordre::nouveau(Geste::Sol(Vec3::new(0.0, 3.0, -10.0))).unwrap();
        match o.pas(Vec3::ZERO, None, 0.016) {
            Pas::Avancer(d) => assert!((d - Vec3::NEG_Z).length() < 1e-5, "horizontal : {d}"),
            p => panic!("{p:?}"),
        }
        assert_eq!(o.pas(Vec3::new(0.0, 0.0, -9.6), None, 0.016), Pas::Arrive(None));
        assert!(Ordre::nouveau(Geste::Cibler(4)).is_none(), "cibler un joueur : pas d'ordre");
    }

    #[test]
    fn le_suivi_du_curseur_change_de_point() {
        let mut o = Ordre::nouveau(Geste::Sol(Vec3::new(0.0, 0.0, -10.0))).unwrap();
        o.pas(Vec3::ZERO, None, 0.016);
        o.viser_le_sol(Vec3::new(10.0, 0.0, 0.0));
        assert_eq!(o.pas(Vec3::new(0.0, 0.0, -0.5), None, 0.016), Pas::Avancer(Vec3::new(10.0, 0.0, 0.5).normalize()));
    }

    #[test]
    fn approcher_puis_attaquer_ou_interagir() {
        let mut o = Ordre::nouveau(Geste::Unite(7, But::Attaquer)).unwrap();
        assert!(matches!(o.pas(Vec3::ZERO, Some(Vec3::new(10.0, 0.0, 0.0)), 0.016), Pas::Avancer(_)));
        assert_eq!(o.pas(Vec3::new(7.5, 0.0, 0.0), Some(Vec3::new(10.0, 0.0, 0.0)), 0.016), Pas::Arrive(Some(But::Attaquer)));
        let mut o = Ordre::nouveau(Geste::Unite(8, But::Interagir)).unwrap();
        assert_eq!(o.pas(Vec3::ZERO, Some(Vec3::new(0.0, 2.0, 2.9)), 0.016), Pas::Arrive(Some(But::Interagir)));
        assert_eq!(o.pas(Vec3::ZERO, None, 0.016), Pas::Perdu, "unite disparue");
    }

    #[test]
    fn arret_sur_blocage() {
        let mut o = Ordre::nouveau(Geste::Sol(Vec3::new(0.0, 0.0, -20.0))).unwrap();
        let mut p = Vec3::ZERO;
        for _ in 0..20 {
            assert!(matches!(o.pas(p, None, 0.05), Pas::Avancer(_)), "avance");
            p.z -= 0.5;
        }
        let mut n = 0;
        while o.pas(p, None, 0.05) != Pas::Bloque {
            p.z -= 0.01; // contre un mur : quelques centimetres de glissement
            n += 1;
            assert!(n < 20);
        }
        assert!((9..=11).contains(&n), "bloque apres 0,5 s : {n} images");
    }

    #[test]
    fn unite_sous_le_rayon_et_point_au_sol() {
        let (o, d) = (Vec3::new(0.0, 30.0, 20.0), Vec3::new(0.0, -30.0, -20.0).normalize());
        // Le rayon passe au centre de l'unite 1 (pieds a l'origine, centre a +1) a peu de chose pres.
        let unites = [(1, Vec3::new(0.3, 0.0, 0.0)), (2, Vec3::new(5.0, 0.0, 0.0)), (3, Vec3::new(0.0, 0.0, 30.0))];
        assert_eq!(unite_sous_le_rayon(o, d, unites, 100.0), Some(1));
        assert_eq!(unite_sous_le_rayon(o, d, unites, 10.0), None, "trop loin de la camera");
        assert_eq!(unite_sous_le_rayon(o, d, [(2, Vec3::new(5.0, 0.0, 0.0))], 100.0), None);
        let p = point_au_sol(o, d, None, 0.0).unwrap();
        assert!(p.length() < 1e-4, "plan des pieds : {p}");
        assert_eq!(point_au_sol(o, d, Some(10.0), 0.0), Some(o + d * 10.0), "impact du collider d'abord");
        assert_eq!(point_au_sol(o, Vec3::Z, None, 0.0), None, "rayon qui ne descend pas");
    }

    #[test]
    fn le_bouton_reste_a_l_interface_et_au_mode_normal() {
        let mut b = BoutonCapte::default();
        assert!(!b.maj(true, true, false, false), "hors vue du dessus : jamais capte");
        assert!(!b.maj(true, true, true, true) && !b.capte, "sur un cadre : a l'interface");
        assert!(b.maj(true, true, false, true) && b.capte && b.nouveau, "appui dans le monde : capte");
        assert!(!b.maj(false, true, true, true) && b.capte && !b.nouveau, "tenu, meme passe sur un cadre");
        assert!(!b.maj(false, false, false, true) && !b.capte, "relache");
        // Harnais : appui pose sans evenement brut (jamais « tenu ») : un clic simple.
        assert!(b.maj(true, false, false, true) && b.nouveau);
        assert!(!b.maj(false, false, false, true) && !b.capte);
    }
}
