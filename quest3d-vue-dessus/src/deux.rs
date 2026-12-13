//! Vue du dessus a deux joueurs en ecran partage (TSK-1447, etape E7 de TSK-1439, decision 7 de DEC-050) :
//! une camera commune facon Diablo III sur console. Une seule image plein ecran, centree entre les deux heros,
//! dont le zoom suit leur ecart ; une laisse retient les heros en vue du dessus seulement ; deux cartes, ou un
//! ecart au-dela du repli (teleportation), rendent l'ecran partage normal.
//!
//! L'image commune est rendue par les deux cameras de l'ecran partage, chacune dans sa moitie et avec la moitie de
//! la projection commune (`SubCameraView` de Bevy) : les viewports, les interfaces et les reglages de chaque
//! joueur restent ceux de l'ecran partage.

use bevy::prelude::*;

/// Laisse (yd, ecart horizontal) : au-dela, un heros ne s'eloigne plus de l'autre.
pub const LAISSE: f32 = 30.0;
/// Au-dela de cet ecart (teleportation, resurrection au cimetiere), la camera commune cede la place a l'ecran
/// partage normal ; elle revient quand les heros sont de nouveau a portee de laisse.
pub const ECART_DE_REPLI: f32 = 45.0;
/// Recul de la camera par yard d'ecart, et recul le plus grand (yd) : a 30 yd d'ecart et au zoom par defaut
/// (38,6), 53,6 yd ; les deux heros restent a l'ecran avec une marge.
pub const RECUL_PAR_YARD: f32 = 0.5;
pub const ZOOM_COMMUN_MAX: f32 = 65.0;

/// Etat de la camera commune, pose par le binaire a chaque image ; lu par la pose de la camera et les occultants.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq)]
pub struct VueCommune {
    /// La camera commune est en vigueur a cette image.
    pub active: bool,
    /// Milieu des deux heros (pieds).
    pub centre: Vec3,
    /// Ecart horizontal des heros (yd).
    pub ecart: f32,
}

/// Ecart horizontal (plan XZ) de deux positions.
pub fn ecart(a: Vec3, b: Vec3) -> f32 {
    Vec2::new(a.x - b.x, a.z - b.z).length()
}

/// Milieu des deux heros.
pub fn centre(a: Vec3, b: Vec3) -> Vec3 {
    (a + b) * 0.5
}

/// Distance de la camera commune : celle du zoom du joueur 1, reculee selon l'ecart, bornee.
pub fn distance_commune(base: f32, ecart: f32) -> f32 {
    (base + ecart.max(0.0) * RECUL_PAR_YARD).min(ZOOM_COMMUN_MAX.max(base))
}

/// La camera commune est-elle voulue ? Meme carte exigee ; une fois active, elle tient jusqu'a l'ecart de repli,
/// et ne revient qu'a portee de laisse (hysteresis).
pub fn commune_voulue(avant: bool, meme_carte: bool, ecart: f32) -> bool {
    meme_carte && ecart <= if avant { ECART_DE_REPLI } else { LAISSE }
}

/// Ramene `pos` a la laisse de `autre` (dans le plan XZ, hauteur gardee) quand il l'a depassee.
pub fn retenir(pos: Vec3, autre: Vec3) -> Vec3 {
    let d = Vec2::new(pos.x - autre.x, pos.z - autre.z);
    let l = d.length();
    if l <= LAISSE {
        return pos;
    }
    let r = d * (LAISSE / l);
    Vec3::new(autre.x + r.x, pos.y, autre.z + r.y)
}

/// Retire d'un pas (direction dans le plan XZ) sa part qui eloigne `pos` de `autre` quand `pos` est a la laisse :
/// le heros glisse le long du cercle au lieu de s'arreter net.
pub fn pas_retenu(pas: Vec3, pos: Vec3, autre: Vec3) -> Vec3 {
    let d = Vec3::new(pos.x - autre.x, 0.0, pos.z - autre.z);
    let l = d.length();
    if l < LAISSE - 0.05 || l < 1e-4 {
        return pas;
    }
    let n = d / l;
    let sortant = pas.dot(n);
    if sortant <= 0.0 {
        return pas;
    }
    pas - n * sortant
}

/// Sous-vue (pleine taille, decalage, taille) d'une moitie de fenetre dans l'image commune : `position` et `taille`
/// du viewport de la moitie, `fenetre` en pixels physiques.
pub fn sous_vue(fenetre: UVec2, position: UVec2, taille: UVec2) -> bevy::camera::SubCameraView {
    bevy::camera::SubCameraView { full_size: fenetre, offset: position.as_vec2(), size: taille }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_zoom_suit_l_ecart_et_reste_borne() {
        assert_eq!(distance_commune(38.6, 0.0), 38.6);
        assert!((distance_commune(38.6, 30.0) - 53.6).abs() < 1e-4);
        assert_eq!(distance_commune(50.0, 100.0), ZOOM_COMMUN_MAX);
        // Zoom du joueur deja plus loin que la borne : jamais rapproche.
        assert_eq!(distance_commune(70.0, 10.0), 70.0);
    }

    #[test]
    fn la_commune_tient_jusqu_au_repli_et_revient_a_la_laisse() {
        assert!(commune_voulue(false, true, 10.0));
        assert!(!commune_voulue(false, false, 10.0), "deux cartes : ecran partage normal");
        assert!(!commune_voulue(false, true, LAISSE + 1.0), "hors de la laisse : pas de reprise");
        assert!(commune_voulue(true, true, LAISSE + 1.0), "deja active : tient");
        assert!(!commune_voulue(true, true, ECART_DE_REPLI + 0.1), "teleportation : repli");
        assert!(!commune_voulue(true, false, 1.0));
    }

    #[test]
    fn la_laisse_ramene_et_fait_glisser() {
        let autre = Vec3::new(10.0, 5.0, 0.0);
        assert_eq!(retenir(Vec3::new(20.0, 1.0, 0.0), autre), Vec3::new(20.0, 1.0, 0.0));
        let r = retenir(Vec3::new(50.0, 1.0, 0.0), autre);
        assert!((r - Vec3::new(40.0, 1.0, 0.0)).length() < 1e-4, "{r}");
        let pos = Vec3::new(40.0, 0.0, 0.0);
        // Vers l'exterieur : rien ; en biais : la part tangentielle seule ; vers l'autre : inchange.
        assert!(pas_retenu(Vec3::X, pos, autre).length() < 1e-5);
        let p = pas_retenu(Vec3::new(1.0, 0.0, 1.0), pos, autre);
        assert!((p - Vec3::Z).length() < 1e-5, "{p}");
        assert_eq!(pas_retenu(-Vec3::X, pos, autre), -Vec3::X);
        // Loin de la laisse : rien ne change.
        assert_eq!(pas_retenu(Vec3::X, Vec3::new(15.0, 0.0, 0.0), autre), Vec3::X);
    }

    #[test]
    fn les_deux_sous_vues_couvrent_la_fenetre() {
        let f = UVec2::new(1920, 1080);
        let g = sous_vue(f, UVec2::ZERO, UVec2::new(960, 1080));
        let d = sous_vue(f, UVec2::new(960, 0), UVec2::new(960, 1080));
        assert_eq!((g.full_size, g.offset, g.size), (f, Vec2::ZERO, UVec2::new(960, 1080)));
        assert_eq!(d.offset.x + d.size.x as f32, 1920.0);
    }
}
