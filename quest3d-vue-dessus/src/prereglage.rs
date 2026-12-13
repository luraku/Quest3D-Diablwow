//! Preregleur graphique de la vue du dessus (etude § 6), impose tant que la vue est active et
//! restaure a sa sortie, comme celui de l'ecran partage. Le binaire l'applique par le registre des
//! CVars (`prereglage_classique::imposer`).

/// Par-dessus le classique : l'horizon n'est jamais a l'ecran (empreinte au sol d'environ 55 x 45 yd
/// au zoom le plus large), une tuile de distance suffit ; les tuiles voisines gardent leurs colliders.
pub const PREREGLAGE_VUE_DESSUS: &[(&str, &str)] = &[
    ("quest3dViewDistance", "1"),
    ("quest3dDetailRadius", "1"),
    ("quest3dPlacementRadius", "1"),
    // E3 : sans passe statique, chaque decor garde son maillage et s'estompe seul (etude § 4.3, limites
    // communes). Les decors deja fusionnes a l'entree restent fusionnes, donc opaques, jusqu'au
    // rechargement de leur tuile. Peu de maillages a l'ecran vu du dessus : la fusion y gagne peu.
    ("quest3dStaticPass", "0"),
];

/// `base` (le classique du binaire), puis [`PREREGLAGE_VUE_DESSUS`] par-dessus.
pub fn par_dessus(base: &[(&'static str, &'static str)]) -> Vec<(&'static str, &'static str)> {
    let mut v: Vec<(&str, &str)> = base.to_vec();
    for (nom, valeur) in PREREGLAGE_VUE_DESSUS {
        match v.iter_mut().find(|(n, _)| n == nom) {
            Some(x) => x.1 = valeur,
            None => v.push((nom, valeur)),
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_vue_du_dessus_se_pose_par_dessus_le_classique() {
        let v = par_dessus(&[("quest3dViewDistance", "4"), ("quest3dShadows", "0"), ("quest3dPlacementRadius", "2")]);
        assert_eq!(v[0], ("quest3dViewDistance", "1"), "remplace sur place");
        assert_eq!(v[1], ("quest3dShadows", "0"), "le reste de la base garde");
        assert_eq!(v[2], ("quest3dPlacementRadius", "1"));
        assert_eq!(v.len(), 5, "le rayon fin et la passe statique s'ajoutent");
        assert!(v.contains(&("quest3dStaticPass", "0")), "pas de fusion : chaque decor s'estompe seul");
        assert!(v.contains(&("quest3dDetailRadius", "1")));
    }
}
