//! Echange des ressources d'un joueur sans marque de changement (TSK-991 etape 6, conception § 2.2).
//!
//! La pile du joueur 2 (`PileJoueur2`) tourne sous le contexte du joueur 2 : les ressources propres a
//! un joueur (`PlayerStats`, `LuaRuntime`, `CurrentTarget`...) sont echangees avec celles du monde,
//! la pile passe, puis on les rend. Un `mem::swap` au travers d'un `ResMut` marquerait chaque
//! ressource comme modifiee, deux fois par image : les systemes du joueur 1 qui testent
//! `is_changed()` / `is_added()` tourneraient alors a chaque image. [`echanger_sans_marque`] echange
//! la valeur sans toucher la detection de changement et echange aussi les marques (ajout, dernier
//! changement) : chaque joueur garde les siennes, le joueur 1 ne voit rien, et les systemes de la
//! pile du joueur 2 voient les changements faits pour le joueur 2.

use std::any::TypeId;
use std::collections::HashMap;

use bevy::ecs::change_detection::{Tick, MAX_CHANGE_AGE};
use bevy::ecs::component::Mutable;
use bevy::prelude::{DetectChanges, DetectChangesMut, Resource, World};

/// Les marques de changement (ajout, dernier changement) des ressources rangees d'un contexte.
#[derive(Default, Debug)]
pub struct Marques(HashMap<TypeId, (Tick, Tick)>);

impl Marques {
    /// Les marques gardees pour `R` (aucune tant que la ressource n'a pas ete echangee).
    pub fn de<R: 'static>(&self) -> Option<(Tick, Tick)> {
        self.0.get(&TypeId::of::<R>()).copied()
    }
}

/// Une marque trop ancienne est ramenee a l'age maximal, comme Bevy le fait pour les ressources du
/// monde (`check_change_ticks`) : rangees hors du monde la plupart du temps, celles du contexte ne
/// passent pas par lui, et une marque qui depasserait l'age maximal paraitrait neuve.
pub fn borner(marque: Tick, maintenant: Tick) -> Tick {
    if maintenant.get().wrapping_sub(marque.get()) > MAX_CHANGE_AGE {
        Tick::new(maintenant.get().wrapping_sub(MAX_CHANGE_AGE))
    } else {
        marque
    }
}

/// Echange `champ` avec la ressource `R` du monde sans la marquer modifiee : la valeur et les marques
/// (ajout, dernier changement) passent du monde au contexte et inversement. Une ressource jamais
/// echangee entre avec la marque de maintenant (vue comme neuve par la pile qui la recoit). Une
/// ressource absente du monde y est creee a partir du champ (le champ recoit `defaut()`), comme avant.
pub fn echanger_sans_marque<R: Resource<Mutability = Mutable>>(world: &mut World, champ: &mut R, marques: &mut Marques, defaut: impl FnOnce() -> R) {
    let maintenant = world.change_tick();
    match world.get_resource_mut::<R>() {
        Some(mut r) => {
            let (ajout, changement) = marques.0.remove(&TypeId::of::<R>()).unwrap_or((maintenant, maintenant));
            let leurs = (r.added(), r.last_changed());
            std::mem::swap(r.bypass_change_detection(), champ);
            r.set_last_added(borner(ajout, maintenant));
            r.set_last_changed(borner(changement, maintenant));
            marques.0.insert(TypeId::of::<R>(), leurs);
        }
        None => {
            let mien = std::mem::replace(champ, defaut());
            world.insert_resource(mien);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::prelude::*;

    #[derive(Resource, Default, Debug, PartialEq)]
    struct Vie(u32);

    #[derive(Resource, Default)]
    struct Vus(Vec<(bool, u32)>);

    /// Le joueur 1 lit `Vie` avec `is_changed()`.
    fn joueur_1(vie: Res<Vie>, mut vus: ResMut<Vus>) {
        vus.0.push((vie.is_changed(), vie.0));
    }

    /// TSK-991 etape 6 : un aller-retour d'echange par image ne declenche pas `is_changed()` chez le
    /// joueur 1 ; sa propre modification, si.
    #[test]
    fn l_echange_ne_marque_pas_la_ressource_du_joueur_1() {
        let mut app = App::new();
        app.insert_resource(Vie(10)).init_resource::<Vus>();
        app.add_systems(Update, joueur_1);
        let mut deux = Vie(70);
        let mut marques = Marques::default();
        app.add_systems(Last, move |world: &mut World| {
            echanger_sans_marque(world, &mut deux, &mut marques, Vie::default);
            assert_eq!(world.resource::<Vie>().0, 70, "pendant la pile : la vie du joueur 2");
            echanger_sans_marque(world, &mut deux, &mut marques, Vie::default);
        });
        app.update();
        app.update();
        app.update();
        app.world_mut().resource_mut::<Vie>().0 = 11;
        app.update();
        let vus = &app.world().resource::<Vus>().0;
        assert_eq!(vus.as_slice(), &[(true, 10), (false, 10), (false, 10), (true, 11)]);
    }

    /// Les marques suivent chaque joueur : un changement fait pendant la pile du joueur 2 n'est vu
    /// que par elle, et une valeur jamais echangee arrive neuve.
    #[test]
    fn chaque_contexte_garde_ses_marques() {
        let mut world = World::new();
        world.insert_resource(Vie(10));
        world.increment_change_tick();
        let avant = world.resource_ref::<Vie>().last_changed();
        let mut deux = Vie(70);
        let mut marques = Marques::default();
        world.increment_change_tick();
        echanger_sans_marque(&mut world, &mut deux, &mut marques, Vie::default);
        assert_eq!(marques.de::<Vie>().map(|m| m.1), Some(avant), "le contexte garde la marque du joueur 1");
        let arrivee = world.resource_ref::<Vie>().last_changed();
        assert!(arrivee.get() > avant.get(), "la vie du joueur 2 arrive neuve");
        world.increment_change_tick();
        world.resource_mut::<Vie>().0 = 69;
        let changee = world.resource_ref::<Vie>().last_changed();
        echanger_sans_marque(&mut world, &mut deux, &mut marques, Vie::default);
        assert_eq!(world.resource::<Vie>().0, 10);
        assert_eq!(world.resource_ref::<Vie>().last_changed(), avant, "le joueur 1 retrouve sa marque");
        assert_eq!(marques.de::<Vie>().map(|m| m.1), Some(changee), "le joueur 2 garde la sienne");
        assert_eq!(deux, Vie(69));
    }

    #[test]
    fn une_marque_trop_ancienne_est_bornee() {
        let maintenant = Tick::new(10);
        assert_eq!(borner(Tick::new(5), maintenant), Tick::new(5));
        let vieille = Tick::new(maintenant.get().wrapping_sub(MAX_CHANGE_AGE + 100));
        assert_eq!(borner(vieille, maintenant), Tick::new(maintenant.get().wrapping_sub(MAX_CHANGE_AGE)));
    }
}
