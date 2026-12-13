//! Preregleur graphique de l'ecran partage (TSK-991 etape 4, decision 7 du 2026-12-02 : impose
//! pendant l'ecran partage, restaure a la sortie). Deplace de `src/prereglage_classique.rs` le
//! 2026-12-02 ; le binaire garde l'application au monde (`imposer`, `reimposer`, `restaurer`) et
//! le preregleur classique sur lequel celui-ci se pose.

/// Par-dessus le classique, ce que coutent deux vues (deux passes de culling, deux jeux d'ombres,
/// deux SSAO) : ni ombres ni SSAO ni volumetrique, FXAA, distance et rayons courts, decors animes
/// plafonnes, eau simple (le reflet ne suit que la camera 1), 60 images/s, interface a 0,65 pour
/// que la barre d'action (1024 unites) tienne dans une moitie de fenetre 16:9 (espace de 1050
/// unites de large).
pub const PREREGLAGE_ECRAN_PARTAGE: &[(&str, &str)] = &[
    ("quest3dShadows", "0"),
    ("quest3dSSAO", "0"),
    ("quest3dVolumetric", "0"),
    ("quest3dVolumetricClouds", "0"),
    ("quest3dAntiAliasing", "4"),
    ("quest3dViewDistance", "3"),
    ("quest3dDetailRadius", "1"),
    ("quest3dPlacementRadius", "1"),
    ("quest3dDecorsAnimesMax", "8"),
    ("quest3dWaterQuality", "1"),
    ("quest3dMaxFps", "60"),
    ("quest3dUIScale", "0.65"),
];

/// Le preregleur de l'ecran partage : `base` (le classique du binaire), puis
/// [`PREREGLAGE_ECRAN_PARTAGE`] par-dessus.
pub fn par_dessus(base: &[(&'static str, &'static str)]) -> Vec<(&'static str, &'static str)> {
    let mut v: Vec<(&str, &str)> = base.to_vec();
    for (nom, valeur) in PREREGLAGE_ECRAN_PARTAGE {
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
    fn l_ecran_partage_se_pose_par_dessus_la_base() {
        let v = par_dessus(&[("quest3dShadows", "1"), ("quest3dGamma", "1.0")]);
        assert_eq!(v[0], ("quest3dShadows", "0"), "remplace sur place");
        assert_eq!(v[1], ("quest3dGamma", "1.0"), "le reste de la base garde");
        assert_eq!(v.len(), 1 + PREREGLAGE_ECRAN_PARTAGE.len());
        assert!(v.contains(&("quest3dUIScale", "0.65")));
    }
}
