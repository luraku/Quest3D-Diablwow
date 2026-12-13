//! TSK-1317 : animation a niveaux de detail. A Hurlevent (distances 8/10/8), 3 400 a 3 600 squelettes
//! animes, presque tous a plus de 250 m, reecrivaient ~20 000 os a chaque image (animation, propagation
//! des transformees, peaux). Un squelette loin ou hors champ (socle `proximite`, TSK-1316) est endormi :
//! son `AnimationGraphHandle` est mis de cote dans `GrapheEndormi`. Sans graphe, `animate_targets` de
//! Bevy saute ses os sans rien ecrire (une pause ne suffirait pas : Bevy reevalue et reecrit la pose
//! d'une animation en pause). Le graphe revient quand le squelette redevient proche ; l'animation
//! reprend ou elle s'etait arretee.

use bevy::animation::graph::AnimationGraphHandle;
use bevy::animation::AnimationPlayer;
use bevy::prelude::*;

use crate::proximite::{actif, Portees, ReferenceDeProximite};

/// Graphe d'animation mis de cote pendant le sommeil du squelette.
#[derive(Component, Clone, Debug)]
pub struct GrapheEndormi(pub AnimationGraphHandle);

/// Toujours anime en dessous de 40 m (meme derriere la camera : ombre, demi-tour, avatar et monture
/// sont toujours sous ce seuil) ; dans le champ jusqu'a 200 m ; au-dela, endormi.
pub const PORTEES_DES_ANIMATIONS: Portees = Portees { proche: 40.0, champ: 200.0 };
/// Rayon pris pour un modele anime (un squelette n'a pas de boite englobante a lui).
const RAYON_D_UN_MODELE: f32 = 4.0;

/// `QUEST3D_ANIMATIONS_LOINTAINES=1` : tout reste anime (comparaison, diagnostic).
fn desactive() -> bool {
    static D: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| quest3d_plateforme::env::var("QUEST3D_ANIMATIONS_LOINTAINES").is_ok_and(|v| v == "1"));
    *D
}

#[allow(clippy::type_complexity)]
pub fn dormance_des_animations_system(
    mut commands: Commands,
    reference: Res<ReferenceDeProximite>,
    eveilles: Query<(Entity, &GlobalTransform, &AnimationGraphHandle), (With<AnimationPlayer>, Without<GrapheEndormi>)>,
    endormis: Query<(Entity, &GlobalTransform, &GrapheEndormi), With<AnimationPlayer>>,
) {
    if desactive() {
        for (e, _, g) in &endormis {
            commands.entity(e).try_insert(g.0.clone()).remove::<GrapheEndormi>();
        }
        return;
    }
    for (e, g, graphe) in &eveilles {
        if !actif(&reference, g.translation(), RAYON_D_UN_MODELE, PORTEES_DES_ANIMATIONS, true) {
            commands.entity(e).try_insert(GrapheEndormi(graphe.clone())).remove::<AnimationGraphHandle>();
        }
    }
    for (e, g, endormi) in &endormis {
        if actif(&reference, g.translation(), RAYON_D_UN_MODELE, PORTEES_DES_ANIMATIONS, false) {
            commands.entity(e).try_insert(endormi.0.clone()).remove::<GrapheEndormi>();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let mut app = App::new();
        app.insert_resource(ReferenceDeProximite { position: Vec3::ZERO, avant: Vec3::NEG_Z, cos_champ: crate::proximite::cos_du_champ(1.0, 16.0 / 9.0), valide: true })
            .add_systems(Update, dormance_des_animations_system);
        app
    }

    fn squelette(app: &mut App, position: Vec3) -> Entity {
        app.world_mut()
            .spawn((AnimationPlayer::default(), AnimationGraphHandle(Handle::default()), GlobalTransform::from_translation(position)))
            .id()
    }

    fn endormi(app: &App, e: Entity) -> bool {
        let w = app.world();
        assert_ne!(w.get::<GrapheEndormi>(e).is_some(), w.get::<AnimationGraphHandle>(e).is_some(), "un seul des deux");
        w.get::<GrapheEndormi>(e).is_some()
    }

    #[test]
    fn un_squelette_lointain_ou_hors_champ_s_endort_et_se_reveille() {
        let mut app = app();
        let proche = squelette(&mut app, Vec3::new(0.0, 0.0, 10.0));
        let devant = squelette(&mut app, Vec3::new(0.0, 0.0, -150.0));
        let loin = squelette(&mut app, Vec3::new(0.0, 0.0, -600.0));
        let derriere = squelette(&mut app, Vec3::new(0.0, 0.0, 120.0));
        app.update();
        assert!(!endormi(&app, proche), "a 10 m : anime (avatar, monture)");
        assert!(!endormi(&app, devant), "a 150 m dans le champ : anime");
        assert!(endormi(&app, loin), "a 600 m : endormi");
        assert!(endormi(&app, derriere), "a 120 m derriere : endormi");
        // La camera se retourne : le squelette de derriere se reveille, celui de devant s'endort.
        app.world_mut().resource_mut::<ReferenceDeProximite>().avant = Vec3::Z;
        app.update();
        assert!(!endormi(&app, derriere));
        assert!(endormi(&app, devant));
        // Le graphe remis est celui mis de cote.
        assert_eq!(app.world().get::<AnimationGraphHandle>(derriere).map(|g| g.0.id()), Some(Handle::<bevy::animation::graph::AnimationGraph>::default().id()));
    }

    #[test]
    fn rien_ne_dort_sans_camera() {
        let mut app = app();
        app.world_mut().insert_resource(ReferenceDeProximite::default());
        let loin = squelette(&mut app, Vec3::splat(5_000.0));
        app.update();
        assert!(!endormi(&app, loin));
    }
}
