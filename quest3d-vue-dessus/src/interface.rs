//! Etape E5 (decision 5, etude § 5) : interface vue du dessus. Portee des plaques mesuree depuis le heros,
//! halo de la cible pose sur le sol, textes de combat flottants propres au mode (montee a l'ecran, pas en Y
//! monde, qui ne bouge presque pas vu d'en haut), fleche au bord de l'ecran vers la cible hors champ.

use bevy::prelude::*;

/// Le halo de la cible est agrandi d'autant vu du dessus (repere principal de la cible).
pub const ECHELLE_HALO: f32 = 1.6;
/// Le halo est pose a cette hauteur au-dessus du sol (pas de scintillement avec le terrain).
pub const HALO_AU_SOL: f32 = 0.08;
/// Montee d'un texte de combat a l'ecran (unites d'interface, ecran virtuel de 768 de haut).
pub const MONTEE_TEXTE: f32 = 60.0;
/// Ecart lateral a l'ecran par yard d'ecart lateral du texte (`offset_x` de `quest3d-vfx`).
pub const ECART_TEXTE_PAR_YD: f32 = 24.0;
/// Marge de la fleche hors champ au bord de l'ecran (unites d'interface).
pub const MARGE_FLECHE: f32 = 40.0;

/// Point d'ou se mesure la portee des plaques de nom. Hors de la vue du dessus : la camera, inchange ; vu du
/// dessus, le heros (la camera est a 36..50 yd : mesuree depuis elle, la portee de 60 effacerait les plaques
/// du haut de l'ecran).
pub fn origine_des_plaques(en_effet: bool, camera: Vec3, heros: Option<Vec3>) -> Vec3 {
    heros.filter(|_| en_effet).unwrap_or(camera)
}

/// Pose du halo de la cible vu du dessus : sur le sol mesure sous la cible (`sol` : hauteur et normale),
/// incline selon la pente, agrandi ; sans sol mesure, a la hauteur des pieds de la cible.
pub fn halo_au_sol(cible: Vec3, sol: Option<(f32, Vec3)>) -> Transform {
    let (y, normale) = sol.unwrap_or((cible.y, Vec3::Y));
    Transform::from_translation(Vec3::new(cible.x, y + HALO_AU_SOL, cible.z))
        .with_rotation(Quat::from_rotation_arc(Vec3::Y, normale.normalize_or(Vec3::Y)))
        .with_scale(Vec3::splat(ECHELLE_HALO))
}

/// Un texte de combat flottant du mode : point du monde de depart, montee a l'ecran.
#[derive(Debug, Clone, PartialEq)]
pub struct TexteFlottant {
    pub texte: String,
    pub couleur: Color,
    pub monde: Vec3,
    pub age: f32,
    pub duree: f32,
    pub critique: bool,
    /// Ecart lateral (yd), tire au hasard par `quest3d-vfx` pour separer les textes d'une meme cible.
    pub ecart: f32,
    /// Entite `Text2d` qui le dessine, posee par le binaire.
    pub entite: Option<Entity>,
}

/// Animation d'un texte a l'age `age` : decalage a l'ecran (unites, y vers le haut), opacite, echelle.
/// Montee rapide qui ralentit, apparition en 0,15 de la duree, disparition sur le dernier tiers ; un
/// critique grossit puis revient a 1,3.
pub fn animation(age: f32, duree: f32, critique: bool, ecart: f32) -> (Vec2, f32, f32) {
    let p = (age / duree.max(1e-3)).clamp(0.0, 1.0);
    let montee = p * (2.0 - p) * MONTEE_TEXTE;
    let alpha = if p > 0.65 { ((1.0 - p) / 0.35).clamp(0.0, 1.0) } else { (p / 0.15).clamp(0.0, 1.0) };
    let echelle = if critique { 1.3 + 0.7 * (1.0 - (p / 0.2).min(1.0)) } else { 1.0 };
    (Vec2::new(ecart * ECART_TEXTE_PAR_YD * (1.0 - p * 0.3), montee), alpha, echelle)
}

/// Les textes de combat flottants du mode.
#[derive(Resource, Debug, Default)]
pub struct TextesDeCombat(pub Vec<TexteFlottant>);

impl TextesDeCombat {
    /// Vieillit les textes ; rend les entites des textes finis (a retirer).
    pub fn avancer(&mut self, dt: f32) -> Vec<Entity> {
        let mut finies = Vec::new();
        self.0.retain_mut(|t| {
            t.age += dt;
            let fini = t.age >= t.duree;
            if fini {
                finies.extend(t.entite);
            }
            !fini
        });
        finies
    }
}

/// Fleche au bord de l'ecran vers un point hors champ (`point` : unites d'interface, origine au centre,
/// `demi` : demi-taille de l'ecran). Rend la position de la fleche et son angle (rad, depuis +X), `None` si le
/// point est a l'ecran.
pub fn fleche_hors_champ(point: Vec2, demi: Vec2, marge: f32) -> Option<(Vec2, f32)> {
    let borne = (demi - Vec2::splat(marge)).max(Vec2::ONE);
    if point.x.abs() <= borne.x && point.y.abs() <= borne.y {
        return None;
    }
    let d = point.normalize_or_zero();
    let t = [(d.x, borne.x), (d.y, borne.y)].iter().filter(|(c, _)| c.abs() > 1e-6).map(|(c, b)| b / c.abs()).fold(f32::MAX, f32::min);
    Some((d * t, d.y.atan2(d.x)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_plaques_se_mesurent_depuis_le_heros_en_vue_du_dessus_seulement() {
        let (c, h) = (Vec3::new(0.0, 40.0, 30.0), Some(Vec3::new(1.0, 0.0, 2.0)));
        assert_eq!(origine_des_plaques(false, c, h), c, "mode normal : identique");
        assert_eq!(origine_des_plaques(true, c, None), c);
        assert_eq!(origine_des_plaques(true, c, h), h.unwrap());
    }

    #[test]
    fn le_halo_se_pose_sur_la_pente() {
        let t = halo_au_sol(Vec3::new(3.0, 10.0, 4.0), Some((9.5, Vec3::new(0.0, 1.0, 1.0))));
        assert!((t.translation - Vec3::new(3.0, 9.58, 4.0)).length() < 1e-5);
        assert!((t.rotation * Vec3::Y - Vec3::new(0.0, 1.0, 1.0).normalize()).length() < 1e-5, "incline sur la normale");
        assert_eq!(t.scale, Vec3::splat(ECHELLE_HALO));
        assert_eq!(halo_au_sol(Vec3::ONE, None).translation, Vec3::new(1.0, 1.0 + HALO_AU_SOL, 1.0));
    }

    #[test]
    fn le_texte_monte_a_l_ecran_et_s_efface() {
        let (d0, a0, _) = animation(0.0, 1.0, false, 0.0);
        let (d1, a1, _) = animation(0.5, 1.0, false, 0.0);
        let (d2, a2, _) = animation(1.0, 1.0, false, 0.0);
        assert_eq!((d0, a0), (Vec2::ZERO, 0.0));
        assert!(d1.y > 40.0 && d1.y < d2.y && (d2.y - MONTEE_TEXTE).abs() < 1e-4, "monte a l'ecran : {} {}", d1.y, d2.y);
        assert_eq!((a1, a2), (1.0, 0.0));
        let (_, _, e) = animation(0.0, 1.0, true, 0.0);
        let (_, _, e2) = animation(0.5, 1.0, true, 0.0);
        assert!((e - 2.0).abs() < 1e-5 && (e2 - 1.3).abs() < 1e-5, "critique : grossit puis 1,3");
        assert!((animation(0.0, 1.0, false, 0.5).0.x - 12.0).abs() < 1e-4, "ecart lateral");
    }

    #[test]
    fn les_textes_finis_rendent_leur_entite() {
        let t = |duree: f32, e: Option<Entity>| TexteFlottant { texte: "-5".into(), couleur: Color::WHITE, monde: Vec3::ZERO, age: 0.0, duree, critique: false, ecart: 0.0, entite: e };
        let e = Entity::from_raw_u32(7).unwrap();
        let mut textes = TextesDeCombat(vec![t(0.5, Some(e)), t(2.0, None)]);
        assert!(textes.avancer(0.3).is_empty());
        assert_eq!(textes.avancer(0.3), vec![e]);
        assert_eq!(textes.0.len(), 1);
    }

    #[test]
    fn la_fleche_se_pose_au_bord_vers_la_cible() {
        let demi = Vec2::new(512.0, 384.0);
        assert_eq!(fleche_hors_champ(Vec2::new(100.0, -200.0), demi, 40.0), None, "a l'ecran");
        let (p, a) = fleche_hors_champ(Vec2::new(2000.0, 0.0), demi, 40.0).unwrap();
        assert_eq!((p, a), (Vec2::new(472.0, 0.0), 0.0));
        let (p, a) = fleche_hors_champ(Vec2::new(0.0, 1000.0), demi, 40.0).unwrap();
        assert!((p - Vec2::new(0.0, 344.0)).length() < 1e-3 && (a - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        let (p, _) = fleche_hors_champ(Vec2::new(-1000.0, -1000.0), demi, 40.0).unwrap();
        assert!((p - Vec2::new(-344.0, -344.0)).length() < 1e-3, "coin : borne la plus proche ({p})");
    }
}
