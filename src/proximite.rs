//! TSK-1316 : socle de proximite commun. Ce qui est loin de la camera, ou hors de son champ, n'a pas a
//! etre calcule a chaque image (animation des squelettes TSK-1317, effets de decor TSK-1318...). Une
//! ressource tenue a jour une fois par image depuis la camera principale, et une decision pure avec
//! hysteresis : un objet actif le reste un peu au-dela des seuils, pour ne pas basculer a chaque image
//! a la frontiere.

use bevy::prelude::*;

/// Ce que voit la camera principale : position, direction, demi-angle du champ (diagonale).
#[derive(Resource, Clone, Copy, Debug)]
pub struct ReferenceDeProximite {
    pub position: Vec3,
    pub avant: Vec3,
    /// Cosinus du demi-angle diagonal du champ (un point dont le cosinus d'ecart a l'axe est au-dessus
    /// est dans le champ).
    pub cos_champ: f32,
    /// Faux tant qu'aucune camera n'a ete lue : tout reste actif.
    pub valide: bool,
}

impl Default for ReferenceDeProximite {
    fn default() -> Self {
        Self { position: Vec3::ZERO, avant: Vec3::NEG_Z, cos_champ: 0.0, valide: false }
    }
}

/// Seuils d'un consommateur : en dessous de `proche`, toujours actif (meme derriere la camera : une
/// ombre, un demi-tour) ; jusqu'a `champ`, actif s'il est dans le champ ; au-dela, endormi.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Portees {
    pub proche: f32,
    pub champ: f32,
}

/// Marge de sortie : un objet actif ne s'endort qu'au-dela de seuil x 1,2.
pub const HYSTERESIS: f32 = 1.2;
/// Marge angulaire de sortie (cosinus) : le champ s'elargit d'autant pour un objet deja actif.
pub const HYSTERESIS_CHAMP: f32 = 0.08;

/// L'objet en `position`, de rayon `rayon` (m), doit-il etre calcule ? `actif_avant` : son etat
/// precedent (hysteresis).
pub fn actif(r: &ReferenceDeProximite, position: Vec3, rayon: f32, portees: Portees, actif_avant: bool) -> bool {
    if !r.valide {
        return true;
    }
    let marge = if actif_avant { HYSTERESIS } else { 1.0 };
    let ecart = position - r.position;
    let distance = ecart.length();
    if distance <= portees.proche * marge + rayon {
        return true;
    }
    if distance > portees.champ * marge + rayon {
        return false;
    }
    // Dans le champ : l'ecart angulaire, elargi par le rayon apparent de l'objet.
    let cos = ecart.dot(r.avant) / distance.max(1e-3);
    let rayon_apparent = (rayon / distance).min(1.0);
    cos + rayon_apparent >= r.cos_champ - if actif_avant { HYSTERESIS_CHAMP } else { 0.0 }
}

/// Cosinus du demi-angle diagonal d'une projection perspective (`fov` vertical, rapport largeur/hauteur).
pub fn cos_du_champ(fov: f32, aspect: f32) -> f32 {
    let t = (fov * 0.5).tan();
    let diagonale = (t * (1.0 + aspect * aspect).sqrt()).atan();
    diagonale.cos()
}

pub fn mettre_a_jour_la_reference_system(
    camera: Query<(&GlobalTransform, &Projection), With<crate::split_screen::PrimaryCamera>>,
    mut reference: ResMut<ReferenceDeProximite>,
) {
    let Ok((g, projection)) = camera.single() else {
        // Pas de camera principale (menus, chargement) : rien ne s'endort sur une position perimee.
        reference.valide = false;
        return;
    };
    let cos_champ = match projection {
        Projection::Perspective(p) => cos_du_champ(p.fov, p.aspect_ratio),
        // Projection maison (reflet) ou orthographique : on ne coupe que par la distance.
        _ => -1.0,
    };
    *reference = ReferenceDeProximite { position: g.translation(), avant: g.forward().as_vec3(), cos_champ, valide: true };
}

pub struct ProximitePlugin;

impl Plugin for ProximitePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ReferenceDeProximite>().add_systems(PreUpdate, mettre_a_jour_la_reference_system);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference() -> ReferenceDeProximite {
        // Camera a l'origine regardant vers -Z, champ de 60 degres en vertical, 16/9.
        ReferenceDeProximite { position: Vec3::ZERO, avant: Vec3::NEG_Z, cos_champ: cos_du_champ(60f32.to_radians(), 16.0 / 9.0), valide: true }
    }
    const P: Portees = Portees { proche: 40.0, champ: 200.0 };

    #[test]
    fn proche_toujours_actif_meme_derriere() {
        assert!(actif(&reference(), Vec3::new(0.0, 0.0, 30.0), 1.0, P, false), "30 m derriere : proche");
    }

    #[test]
    fn dans_le_champ_jusqu_a_la_portee() {
        let r = reference();
        assert!(actif(&r, Vec3::new(0.0, 0.0, -150.0), 1.0, P, false), "150 m devant");
        assert!(!actif(&r, Vec3::new(0.0, 0.0, -260.0), 1.0, P, false), "260 m devant : trop loin");
        assert!(!actif(&r, Vec3::new(0.0, 0.0, 100.0), 1.0, P, false), "100 m derriere : hors champ");
        assert!(!actif(&r, Vec3::new(150.0, 0.0, -10.0), 1.0, P, false), "a 86 degres de l'axe : hors champ");
    }

    #[test]
    fn un_gros_objet_au_bord_du_champ_reste_actif() {
        let r = reference();
        // A 55 degres de l'axe, hors du demi-angle diagonal (~49,7 degres en 16/9) : un rayon de 40 m le fait entrer.
        let p = Vec3::new(55f32.to_radians().sin(), 0.0, -55f32.to_radians().cos()) * 120.0;
        assert!(!actif(&r, p, 1.0, P, false));
        assert!(actif(&r, p, 40.0, P, false));
    }

    #[test]
    fn l_hysteresis_evite_les_bascules_a_la_frontiere() {
        let r = reference();
        let p = Vec3::new(0.0, 0.0, -210.0);
        assert!(!actif(&r, p, 0.0, P, false), "endormi : ne se reveille pas a 210 m");
        assert!(actif(&r, p, 0.0, P, true), "actif : reste actif jusqu'a 240 m");
        assert!(!actif(&r, Vec3::new(0.0, 0.0, -250.0), 0.0, P, true), "au-dela de 240 m : s'endort");
        let derriere = Vec3::new(0.0, 0.0, 45.0);
        assert!(!actif(&r, derriere, 0.0, P, false) && actif(&r, derriere, 0.0, P, true), "proche : 40 m, 48 m pour un actif");
    }

    #[test]
    fn sans_camera_tout_reste_actif() {
        assert!(actif(&ReferenceDeProximite::default(), Vec3::splat(10_000.0), 0.0, P, false));
    }

    #[test]
    fn la_reference_suit_la_camera_principale() {
        let mut app = App::new();
        app.add_plugins(ProximitePlugin);
        app.world_mut().spawn((
            crate::split_screen::PrimaryCamera,
            GlobalTransform::from(Transform::from_xyz(5.0, 0.0, 0.0).looking_to(Vec3::X, Vec3::Y)),
            Projection::Perspective(PerspectiveProjection { fov: 1.0, aspect_ratio: 1.0, ..default() }),
        ));
        app.update();
        let r = *app.world().resource::<ReferenceDeProximite>();
        assert!(r.valide && r.position == Vec3::new(5.0, 0.0, 0.0) && r.avant.abs_diff_eq(Vec3::X, 1e-5));
        assert!((r.cos_champ - cos_du_champ(1.0, 1.0)).abs() < 1e-6);
    }
}
