//! Monde charge autour des deux joueurs (TSK-991 etape 4 revisee, decision 6 du 2026-12-02 : pas de
//! laisse de distance). Fonctions pures deplacees de `src/tiles.rs` le 2026-12-02, sans changement ;
//! `stream_tiles_system` (binaire) les appelle avec la liste des centres (un seul a un joueur).

use std::collections::HashSet;

use bevy::prelude::{Resource, Vec3};

/// TSK-991 etape 4 : position (scene) de l'avatar du joueur 2 en ecran partage, quand il est sur la
/// meme carte que le joueur 1 ; le streaming charge alors le monde autour des deux joueurs. `None`
/// a un joueur (comportement d'avant, un seul centre).
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq)]
pub struct CentreDuJoueur2(pub Option<Vec3>);

/// La tuile est-elle dans le carre de rayon `radius` autour de `centre` ? Copie de
/// `tiles::tuile_a_portee` (binaire), qui reste aussi la-bas pour la couronne des placements.
fn tuile_a_portee(centre: (i32, i32), radius: i32, tuile: (i32, i32)) -> bool {
    (tuile.0 - centre.0).abs().max((tuile.1 - centre.1).abs()) <= radius
}

/// TSK-991 : la tuile est-elle a portee d'au moins un des centres ?
pub fn a_portee_d_un(centres: &[(i32, i32)], radius: i32, tuile: (i32, i32)) -> bool {
    centres.iter().any(|c| tuile_a_portee(*c, radius, tuile))
}

fn distance2(a: (i32, i32), b: (i32, i32)) -> i32 {
    (a.0 - b.0).pow(2) + (a.1 - b.1).pow(2)
}

/// TSK-991 : distance (carre, en tuiles) de la tuile au plus proche des centres.
pub fn distance2_au_plus_proche(centres: &[(i32, i32)], tuile: (i32, i32)) -> i32 {
    centres.iter().map(|c| distance2(*c, tuile)).min().unwrap_or(0)
}

/// TSK-991 : le centre le plus proche de la tuile (le premier a egalite).
pub fn centre_le_plus_proche(centres: &[(i32, i32)], tuile: (i32, i32)) -> (i32, i32) {
    centres.iter().copied().min_by_key(|c| distance2(*c, tuile)).unwrap_or(tuile)
}

/// TSK-991 : tuiles voulues autour des centres (union des carres de rayon `radius`), de la plus
/// proche d'un centre a la plus lointaine. A un centre : la liste d'avant, dans le meme ordre.
pub fn tuiles_voulues(centres: &[(i32, i32)], radius: i32) -> Vec<(i32, i32)> {
    let mut wanted: Vec<(i32, i32)> = Vec::new();
    let mut vues = HashSet::new();
    for c in centres {
        for dx in -radius..=radius {
            for dy in -radius..=radius {
                let t = (c.0 + dx, c.1 + dy);
                if vues.insert(t) {
                    wanted.push(t);
                }
            }
        }
    }
    wanted.sort_by_key(|t| distance2_au_plus_proche(centres, *t));
    wanted
}

/// TSK-991 : rayon de chaque joueur pour tenir la memoire : le plus grand rayon (au plus
/// `radius`, au moins 1) dont l'union des carres ne compte pas plus de tuiles qu'un joueur seul
/// au rayon `radius` plus une rangee (`(2r+1)(2r+2)`). Deux joueurs ensemble, meme sur deux tuiles
/// voisines, gardent le rayon entier ; separes, il se reduit (rayon 3 : 49 tuiles pour un joueur
/// seul, 56 au plus a deux, soit 2 x 25 = 50 au rayon 2 pour deux joueurs eloignes).
pub fn rayon_par_joueur(radius: i32, centres: &[(i32, i32)]) -> i32 {
    if centres.len() <= 1 {
        return radius;
    }
    let budget = ((2 * radius + 1) * (2 * radius + 2)) as usize;
    (1..=radius).rev().find(|r| tuiles_voulues(centres, *r).len() <= budget).unwrap_or(1).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Partie pure de `tiles::tests::tsk991_un_seul_centre_donne_la_liste_d_avant` (le test du
    /// binaire reste : il compare aussi le niveau de terrain).
    #[test]
    fn un_seul_centre_donne_la_liste_d_avant() {
        for (centre, radius) in [((32, 48), 2), ((10, 10), 3), ((0, 0), 1), ((5, 7), 4)] {
            let mut avant = Vec::new();
            for dx in -radius..=radius {
                for dy in -radius..=radius {
                    avant.push((centre.0 + dx, centre.1 + dy));
                }
            }
            avant.sort_by_key(|&(tx, ty): &(i32, i32)| (tx - centre.0).pow(2) + (ty - centre.1).pow(2));
            assert_eq!(tuiles_voulues(&[centre], radius), avant);
            assert_eq!(rayon_par_joueur(radius, &[centre]), radius);
        }
    }

    /// Partie pure de `tiles::tests::tsk991_l_union_des_tuiles_des_deux_joueurs`.
    #[test]
    fn l_union_des_tuiles_des_deux_joueurs() {
        let j1 = (32, 48);
        let j2 = (40, 48);
        assert_eq!(rayon_par_joueur(3, &[j1, (33, 48)]), 3, "tuiles voisines : 7x8 = 56, rayon entier");
        assert_eq!(rayon_par_joueur(3, &[j1, (33, 49)]), 2, "voisines en diagonale : 64 > 56");
        let r = rayon_par_joueur(3, &[j1, j2]);
        assert_eq!(r, 2);
        let union = tuiles_voulues(&[j1, j2], r);
        assert_eq!(union.len(), 50, "deux carres 5x5 disjoints");
        assert_eq!(rayon_par_joueur(1, &[j1, j2]), 1, "jamais sous 1");
        assert!(union.contains(&j1) && union.contains(&j2) && union.contains(&(41, 49)) && union.contains(&(31, 47)));
        assert!(!union.contains(&(36, 48)), "rien entre les deux");
        assert_eq!(union[..2].iter().copied().collect::<HashSet<_>>(), [j1, j2].into_iter().collect());
        let proches = tuiles_voulues(&[j1, (34, 48)], 2);
        let uniques: HashSet<_> = proches.iter().collect();
        assert_eq!(uniques.len(), proches.len());
        assert_eq!(proches.len(), 5 * 7);
        assert!(a_portee_d_un(&[j1, j2], 1, (41, 47)) && !a_portee_d_un(&[j1, j2], 1, (36, 48)));
        assert_eq!(centre_le_plus_proche(&[j1, j2], (39, 50)), j2);
        assert_eq!(distance2_au_plus_proche(&[j1, j2], (39, 48)), 1);
    }
}
