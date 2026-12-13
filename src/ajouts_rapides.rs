//! TSK-1161 : detection des composants nouvellement ajoutes, table par table (Bevy 0.20, change
//! ticks par colonne). Un filtre `Added<T>` compare le tick de chaque entite a chaque image ; pour
//! un composant pose sur des milliers d'entites et jamais modifie ensuite (decor de tuile,
//! flamme, effet de sort), `ajoutes` saute d'un coup les tables ou rien n'a change depuis le
//! dernier passage. Le composant doit porter `#[component(summary_tick)]` (sinon `ajoutes` lit
//! tout, comme `Added`).

use bevy::ecs::change_detection::ContiguousRef;
use bevy::ecs::query::ArchetypeFilter;
use bevy::prelude::*;

/// Les entites de `requete` dont `T` a ete ajoute depuis le dernier passage du systeme.
pub fn ajoutes<T: Component, F: ArchetypeFilter>(requete: &Query<(Entity, Ref<T>), F>) -> Vec<Entity> {
    // TSK-1161 C01 : mesure avant/apres sur le meme binaire. `QUEST3D_SANS_RESUME=1` : entite par
    // entite, comme `Added` ; le temps est sous « ajoutes » dans `[profil]` (QUEST3D_PROFIL_SYSTEMES=1).
    static SANS_RESUME: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| quest3d_plateforme::env::var("QUEST3D_SANS_RESUME").is_ok_and(|v| v == "1"));
    let _chrono = crate::profil_systemes::Chrono::demarrer("ajoutes");
    let mut sortie = Vec::new();
    let tables = if *SANS_RESUME { Err(()) } else { requete.contiguous_iter().map_err(|_| ()) };
    let Ok(tables) = tables else {
        // Stockage non dense : entite par entite.
        return requete.iter().filter(|(_, r)| r.is_added()).map(|(e, _)| e).collect();
    };
    for (entites, valeurs) in tables {
        let (_, ticks) = ContiguousRef::split(valeurs);
        if ticks.summary_tick_is_changed() == Some(false) {
            continue;
        }
        sortie.extend(entites.iter().zip(ticks.is_added_iter()).filter(|(_, a)| *a).map(|(e, _)| *e));
    }
    sortie
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Component)]
    #[component(summary_tick)]
    struct Resume(#[allow(dead_code)] u32);

    #[derive(Component)]
    struct SansResume(#[allow(dead_code)] u32);

    #[derive(Resource, Default)]
    struct Vus(Vec<usize>);

    /// Memes entites vues que `Added`, image apres image, ajouts et nouvelles tables compris.
    #[test]
    fn ajoutes_rend_ce_que_rend_added() {
        let mut app = App::new();
        app.init_resource::<Vus>();
        app.add_systems(Update, |q: Query<(Entity, Ref<Resume>)>, a: Query<Entity, Added<Resume>>, mut vus: ResMut<Vus>| {
            let mut x = ajoutes(&q);
            let mut y: Vec<Entity> = a.iter().collect();
            x.sort();
            y.sort();
            assert_eq!(x, y);
            vus.0.push(x.len());
        });
        for i in 0..100 {
            app.world_mut().spawn(Resume(i));
        }
        app.update();
        app.update();
        app.world_mut().spawn((Resume(1), Name::new("autre table")));
        app.world_mut().spawn(Resume(2));
        app.update();
        app.update();
        assert_eq!(app.world().resource::<Vus>().0, vec![100, 0, 2, 0]);
    }

    /// TSK-1161 C01 (sans fenetre) : 50 000 decors poses, aucun ajout ; le passage par tables avec
    /// resume est plus rapide que `Added` entite par entite. Les temps sont ecrits (`--nocapture`).
    #[test]
    fn le_resume_saute_les_tables_inchangees() {
        use quest3d_plateforme::time::Instant;
        const N: u32 = 50_000;
        const IMAGES: u32 = 200;
        fn mesurer(app: &mut App) -> f64 {
            app.update();
            let t = Instant::now();
            for _ in 0..IMAGES {
                app.update();
            }
            t.elapsed().as_secs_f64() * 1e6 / IMAGES as f64
        }
        let mut avec = App::new();
        avec.add_systems(Update, |q: Query<(Entity, Ref<Resume>)>| {
            std::hint::black_box(ajoutes(&q));
        });
        avec.world_mut().spawn_batch((0..N).map(Resume));
        let mut sans = App::new();
        sans.add_systems(Update, |q: Query<Entity, Added<SansResume>>| {
            std::hint::black_box(q.iter().collect::<Vec<_>>());
        });
        sans.world_mut().spawn_batch((0..N).map(SansResume));
        let mut vide = App::new();
        vide.add_systems(Update, || {});
        // Minimum de cinq mesures alternees : la suite lance ses tests en parallele, une mesure seule
        // pouvait tomber sur un pic de charge et inverser l'ordre.
        let (mut t_avec, mut t_sans, mut t_vide) = (f64::MAX, f64::MAX, f64::MAX);
        for _ in 0..5 {
            t_avec = t_avec.min(mesurer(&mut avec));
            t_sans = t_sans.min(mesurer(&mut sans));
            t_vide = t_vide.min(mesurer(&mut vide));
        }
        println!(
            "[TSK-1161] {N} entites, aucun ajout : ajoutes+resume {:.1} us/image, Added {:.1} us/image (cout fixe d'une image retire : {t_vide:.1} us)",
            t_avec - t_vide,
            t_sans - t_vide
        );
        assert!(t_avec < t_sans, "resume {t_avec:.1} us >= Added {t_sans:.1} us");
    }
}
