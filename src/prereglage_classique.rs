//! TSK-1060 etape 1 -- preregleur graphique « classique » : les reglages qui rapprochent le rendu
//! du pipeline fixe du jeu d'origine et allegent le plus la trame, sans nouveau shader. Il coupe ce
//! que le client de 2008 n'avait pas (ombres en cascades, SSAO, bloom, brouillard volumetrique,
//! nuages volumetriques), remplace le MSAA par FXAA, raccourcit la distance de vue et les rayons de
//! detail, plafonne les decors animes et garde l'eau a vagues simples.
//!
//! Deux usages :
//! - `--solo` (ou `--graphismes classique`) l'applique pour la session, apres les valeurs
//!   enregistrees, sans les remplacer (`--graphismes libre` l'evite) ;
//! - le CVar `quest3dGraphicsPreset` (panneau Rendu, launcher) l'ecrit dans les CVars, qui sont
//!   alors appliques et enregistres comme un choix fait a la main.

use bevy::prelude::*;
use quest3d_features::FeatureCvarRegistry;

/// Les valeurs du preregleur, par CVar du registre (`options_quest3d::registre`).
pub const PREREGLAGE_CLASSIQUE: &[(&str, &str)] = &[
    ("quest3dShadows", "0"),
    ("quest3dSoftShadows", "0"),
    ("quest3dSSAO", "0"),
    ("quest3dBloom", "0"),
    ("quest3dTonemapping", "0"),
    ("quest3dVolumetric", "0"),
    ("quest3dVolumetricClouds", "0"),
    ("quest3dVolumetricLights", "0"), // TSK-743
    ("quest3dVolumetricLightShadows", "0"),
    // FXAA : une passe plein ecran au lieu d'un rendu multi-echantillonne.
    ("quest3dAntiAliasing", "4"),
    ("quest3dViewDistance", "4"),
    ("quest3dDetailRadius", "1"),
    ("quest3dPlacementRadius", "2"),
    ("quest3dDecorsAnimesMax", "16"),
    ("quest3dStaticPass", "1"), // TSK-1060 etape 4
    ("quest3dWaterQuality", "2"), // profondeur : l'eau translucide laisse voir les poissons (cout GPU seul)
];

/// TSK-1152 : preregleur « moderne », l'inverse du classique : tout ce que Quest3D sait ajouter au
/// rendu d'origine (ombres douces en cascades, SSAO, bloom naturel, TonyMcMapface, volumetrique, nuages, eau a
/// reflets, SMAA). Les rayons et la distance de vue ne bougent pas : affaire de fluidite, pas de rendu.
pub const PREREGLAGE_MODERNE: &[(&str, &str)] = &[
    ("quest3dShadows", "1"),
    ("quest3dSoftShadows", "1"),
    ("quest3dSSAO", "2"),
    ("quest3dBloom", "1"),
    // TSK-1178 : TonyMcMapface (2) plutot qu'AgX (1) : la nuit, AgX ecrase les basses lumieres
    // (luminance 12,3 contre 20,3 a Dolanaar, defaut 18,3).
    ("quest3dTonemapping", "2"),
    ("quest3dVolumetric", "1"),
    ("quest3dVolumetricClouds", "1"),
    // SMAA : le MSAA serait ramene a FXAA par la SSAO (`mode_d_anticrenelage_effectif`).
    ("quest3dAntiAliasing", "5"),
    ("quest3dWaterQuality", "3"),
];

/// TSK-1107 C01 : par-dessus le classique, ce qui tient un telephone (Galaxy S26 Ultra : plantages
/// par manque de memoire puis perte du GPU au chargement d'Elwynn, hors cable). Rayons au plus
/// court, 30 images/s, decors animes rares, eau plate, ni meteo, ni personnages HD, ni anticrenelage.
pub const PREREGLAGE_MOBILE: &[(&str, &str)] = &[
    ("quest3dViewDistance", "2"),
    ("quest3dDetailRadius", "1"),
    ("quest3dPlacementRadius", "1"),
    ("quest3dDecorsAnimesMax", "4"),
    // Pas de `quest3dRenderScale` : sur le telephone la scene reduite n'etait pas agrandie (elle
    // n'occupait que 75 % de l'ecran, essai du 2026-11-06), defaut suivi dans TSK-1107.
    // TSK-1107 (2026-11-30) : 30 au lieu de 60. Le telephone tenait 40 i/s en jeu : le plafond de 60 ne
    // retenait rien, et un GPU qui tourne sans repos chauffe (hypothese (b) du plantage hors cable).
    ("quest3dMaxFps", "30"),
    ("quest3dWaterQuality", "0"),
    // TSK-1107 (2026-11-30) : particules de meteo (effets Hanabi de pluie et de neige, simules par le GPU)
    // et personnages HD (peaux 2048x1024) coupes ; reglables dans le panneau.
    ("quest3dWeather", "0"),
    ("quest3dPersonnagesHd", "0"),
    // TSK-1107 (2026-11-30) : ni MSAA ni FXAA. L'ecran du telephone (~500 ppp) montre peu le crenelage ;
    // la FXAA du classique coutait une passe plein ecran et une texture intermediaire a 3120x1440.
    ("quest3dAntiAliasing", "0"),
];

/// TSK-991 etape 4 (conception § 2.8, decision de l'utilisateur du 2026-12-02 : impose pendant
/// l'ecran partage, restaure a la sortie) : le preregleur de l'ecran partage, le classique puis
/// `quest3d_multi::prereglage::PREREGLAGE_ECRAN_PARTAGE` par-dessus (valeurs deplacees dans le
/// crate du multi le 2026-12-02).
pub fn prereglage_ecran_partage() -> Vec<(&'static str, &'static str)> {
    quest3d_multi::prereglage::par_dessus(PREREGLAGE_CLASSIQUE)
}

/// TSK-991 : impose des valeurs au monde par le registre (rien n'est enregistre) ; rend les
/// valeurs d'avant de chaque CVar ecrit, pour `restaurer`.
pub fn imposer(world: &mut World, registre: &FeatureCvarRegistry, valeurs: &[(&'static str, &'static str)]) -> Vec<(&'static str, String)> {
    let mut avant = Vec::new();
    for (nom, valeur) in valeurs {
        if let Some(c) = registre.get(nom) {
            avant.push((*nom, (c.lire)(world)));
            (c.ecrire)(world, valeur);
        }
    }
    avant
}

/// TSK-991 : la valeur que chaque CVar impose rend a la lecture juste apres son ecriture (arrondie,
/// bornee ou mise en forme par son `lire`) : la reference de `reimposer`.
pub fn relire(world: &mut World, registre: &FeatureCvarRegistry, valeurs: &[(&'static str, &'static str)]) -> Vec<(&'static str, String)> {
    valeurs.iter().filter_map(|(nom, _)| registre.get(nom).map(|c| (*nom, (c.lire)(world)))).collect()
}

/// TSK-991 : reecrit les valeurs qui ont quitte celles imposees (choix fait au panneau pendant
/// l'ecran partage) ; rend les noms des CVars reimposes. Un CVar a quitte sa valeur quand sa lecture
/// differe de `lues` (sa lecture juste apres l'imposition, `relire`), pas de la valeur ecrite : le
/// `lire` de `quest3dUIScale` arrondit au dixieme, « 0.65 » se relisait « 0.6 » et etait reimpose
/// toutes les deux secondes (essai du 2026-12-03), l'interface se recalculant a chaque fois.
pub fn reimposer(world: &mut World, registre: &FeatureCvarRegistry, valeurs: &[(&'static str, &'static str)], lues: &[(&'static str, String)]) -> Vec<&'static str> {
    let mut reimposes = Vec::new();
    for (nom, valeur) in valeurs {
        let Some(c) = registre.get(nom) else { continue };
        let reference = lues.iter().find(|(n, _)| n == nom).map_or(*valeur, |(_, v)| v.as_str());
        if differe((c.lire)(world).as_str(), reference) {
            (c.ecrire)(world, valeur);
            reimposes.push(*nom);
        }
    }
    reimposes
}

/// Deux valeurs de CVar different-elles ? Numeriquement quand les deux sont des nombres (« 4 » et
/// « 4.0 », « 0.7 » et « 0.70 » sont egales), sinon au texte pres.
pub fn differe(lu: &str, voulu: &str) -> bool {
    match (quest3d_features::nombre(lu), quest3d_features::nombre(voulu)) {
        (Some(a), Some(b)) => (a - b).abs() > 1e-3,
        _ => lu.trim() != voulu.trim(),
    }
}

/// TSK-991 : remet les valeurs d'avant l'ecran partage.
pub fn restaurer(world: &mut World, registre: &FeatureCvarRegistry, avant: &[(&'static str, String)]) {
    for (nom, valeur) in avant {
        if let Some(c) = registre.get(nom) {
            (c.ecrire)(world, valeur);
        }
    }
}

/// Le preregleur d'une session : le classique, puis sous Android les valeurs mobiles par-dessus.
pub fn prereglage_de_la_session(mobile: bool) -> Vec<(&'static str, &'static str)> {
    let mut v: Vec<(&str, &str)> = PREREGLAGE_CLASSIQUE.to_vec();
    if mobile {
        for (nom, valeur) in PREREGLAGE_MOBILE {
            match v.iter_mut().find(|(n, _)| n == nom) {
                Some(x) => x.1 = valeur,
                None => v.push((nom, valeur)),
            }
        }
    }
    v
}

/// Valeur du CVar `quest3dGraphicsPreset` : 0 libre, 1 classique, 2 moderne (TSK-1152).
#[derive(Resource, Default, Clone, Copy, PartialEq, Eq, Debug)]
pub struct PrereglageGraphique(pub u8);

/// `--solo` ou `--graphismes classique` : a appliquer une fois pour la session, apres l'amorce des CVars.
#[derive(Resource, Debug, PartialEq, Eq)]
pub struct ClassiquePourLaSession;

/// Ce que la ligne de commande demande : `Some(true)` classique pour la session, `Some(false)`
/// libre (rien), `None` sans avis. `--solo` vaut classique sauf `--graphismes libre`.
pub fn classique_demande(args: &[String]) -> bool {
    let choix = args.iter().position(|a| a == "--graphismes").and_then(|i| args.get(i + 1)).map(String::as_str);
    match choix {
        Some("classique") => true,
        Some("libre") => false,
        // TSK-1107 : sous Android, toujours (le telephone ne tient pas les reglages du bureau).
        _ => cfg!(target_os = "android") || args.iter().any(|a| a == "--solo"),
    }
}

/// Applique le preregleur au monde, CVar par CVar, par les fonctions d'ecriture du registre (rien
/// n'est enregistre). Rend les CVars appliques.
pub fn appliquer_au_monde(world: &mut World, registre: &FeatureCvarRegistry) -> Vec<&'static str> {
    let mut appliques = Vec::new();
    // TSK-1436 : sur un Steam Deck, la session (`--solo`) garde le preregleur Steam Deck (classique compris).
    let valeurs = if crate::steamdeck::est_steam_deck() { crate::steamdeck::prereglage_steamdeck() } else { prereglage_de_la_session(cfg!(target_os = "android")) };
    for (nom, valeur) in valeurs {
        if let Some(c) = registre.get(nom) {
            (c.ecrire)(world, valeur);
            appliques.push(nom);
        }
    }
    // TSK-1430 : `QUEST3D_CVARS=nom=valeur;nom=valeur` par-dessus le preregleur (essais sur le telephone).
    for (nom, valeur) in cvars_de_l_environnement(&quest3d_plateforme::env::var("QUEST3D_CVARS").unwrap_or_default()) {
        if let Some(c) = registre.get(nom) {
            (c.ecrire)(world, valeur);
            info!("[options] {nom} = {valeur} (QUEST3D_CVARS)");
        }
    }
    appliques
}

fn cvars_de_l_environnement(texte: &str) -> Vec<(&str, &str)> {
    texte.split(';').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.trim(), v.trim())).filter(|(k, _)| !k.is_empty()).collect()
}

#[test]
fn tsk1430_les_cvars_de_l_environnement_se_lisent() {
    assert_eq!(cvars_de_l_environnement("quest3dViewDistance=1; quest3dMaxFps = 30;;bad"), vec![("quest3dViewDistance", "1"), ("quest3dMaxFps", "30")]);
}

/// Ecrit le preregleur dans la table des CVars du Lua (`__QUEST3D_CVARS__`) : le pont les recopie
/// au monde et les enregistre au passage suivant, comme un choix du panneau.
pub fn ecrire_dans_les_cvars(lua: &quest3d_lua::mlua::Lua, valeurs: &[(&str, &str)]) -> quest3d_lua::mlua::Result<()> {
    let Some(cvars) = lua.globals().get::<Option<quest3d_lua::mlua::Table>>("__QUEST3D_CVARS__")? else { return Ok(()) };
    for (nom, valeur) in valeurs {
        cvars.set(*nom, *valeur)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// TSK-991 etape 4 : le preregleur de l'ecran partage allege le classique, chacun de ses CVars
    /// existe et tient dans ses bornes.
    #[test]
    fn le_preregleur_ecran_partage_allege_le_classique() {
        let v = prereglage_ecran_partage();
        let valeur = |n: &str| v.iter().find(|(x, _)| *x == n).map(|(_, y)| y.parse::<f32>().unwrap());
        assert_eq!(valeur("quest3dShadows"), Some(0.0));
        assert_eq!(valeur("quest3dSSAO"), Some(0.0));
        assert_eq!(valeur("quest3dVolumetric"), Some(0.0));
        assert_eq!(valeur("quest3dAntiAliasing"), Some(4.0), "FXAA");
        assert_eq!(valeur("quest3dViewDistance"), Some(3.0));
        assert_eq!(valeur("quest3dPlacementRadius"), Some(1.0));
        assert_eq!(valeur("quest3dDecorsAnimesMax"), Some(8.0));
        assert_eq!(valeur("quest3dWaterQuality"), Some(1.0));
        assert_eq!(valeur("quest3dMaxFps"), Some(60.0));
        assert_eq!(valeur("quest3dBloom"), Some(0.0), "le classique reste dessous");
        // La barre d'action (1024 unites) tient dans une moitie de 1920x1080 a l'echelle imposee.
        let echelle = valeur("quest3dUIScale").unwrap();
        assert!(768.0 / echelle * (960.0 / 1080.0) >= 1024.0);
        assert_eq!(v.iter().filter(|(n, _)| *n == "quest3dViewDistance").count(), 1, "pas de doublon");
        let registre = crate::options_quest3d::registre();
        for (nom, val) in &v {
            let c = registre.get(nom).unwrap_or_else(|| panic!("{nom} absent du registre"));
            if let quest3d_features::GenreCvar::Curseur { min, max, .. } = &c.genre {
                let x: f32 = val.parse().unwrap();
                assert!(x >= *min && x <= *max, "{nom}={val} hors de [{min}, {max}]");
            }
        }
        assert!(!differe("4.0", "4") && differe("3", "4") && !differe("0.65", "0.650") && differe("oui", "non"));
    }

    /// TSK-991 etape 4 : impose, reimpose apres un changement au panneau, puis restaure.
    #[test]
    fn le_preregleur_impose_est_restaure() {
        #[derive(Resource)]
        struct Valeur(String);
        let mut registre = FeatureCvarRegistry::default();
        registre.ajouter(quest3d_features::CvarFeature {
            nom: "quest3dViewDistance",
            libelle: "",
            panneau: "",
            genre: quest3d_features::GenreCvar::Booleen,
            lire: |w| w.resource::<Valeur>().0.clone(),
            ecrire: |w, v| w.resource_mut::<Valeur>().0 = v.to_string(),
        });
        let mut world = World::new();
        world.insert_resource(Valeur("6".into()));
        let voulu = [("quest3dViewDistance", "3"), ("quest3dAbsent", "1")];
        let avant = imposer(&mut world, &registre, &voulu);
        assert_eq!(avant, vec![("quest3dViewDistance", "6".to_string())], "CVar absent du registre ignore");
        assert_eq!(world.resource::<Valeur>().0, "3");
        let lues = relire(&mut world, &registre, &voulu);
        assert!(reimposer(&mut world, &registre, &voulu, &lues).is_empty());
        world.resource_mut::<Valeur>().0 = "5".into();
        assert_eq!(reimposer(&mut world, &registre, &voulu, &lues), vec!["quest3dViewDistance"]);
        assert_eq!(world.resource::<Valeur>().0, "3");
        restaurer(&mut world, &registre, &avant);
        assert_eq!(world.resource::<Valeur>().0, "6");
    }

    /// TSK-991 (essai du 2026-12-03 : « 1 reglage(s) change(s) pendant l'ecran partage : reimpose(s) »
    /// toutes les 2 s) : avec le vrai registre, le preregleur de l'ecran partage impose puis relu ne se
    /// reimpose pas ; l'ancienne comparaison a la valeur ecrite trouvait `quest3dUIScale` (0.65 relu 0.6).
    /// Les rayons (atomiques globaux, partages avec les autres tests) sont laisses de cote.
    #[test]
    fn tsk991_le_preregleur_de_l_ecran_partage_ne_boucle_pas() {
        let registre = crate::options_quest3d::registre();
        let valeurs: Vec<(&'static str, &'static str)> =
            prereglage_ecran_partage().into_iter().filter(|(n, _)| !matches!(*n, "quest3dDetailRadius" | "quest3dPlacementRadius")).collect();
        let mut world = World::new();
        world.init_resource::<crate::shadows::ShadowSettings>();
        world.init_resource::<crate::settings::PostTraitement>();
        world.init_resource::<crate::sky::GameTimeState>();
        world.init_resource::<crate::volumetric::VolumetricSettings>();
        world.init_resource::<crate::water::QualiteDeLEau>();
        world.init_resource::<crate::settings::AntiCrenelage>();
        world.init_resource::<crate::tiles::ViewDistance>();
        world.init_resource::<crate::decors_animes::DecorsAnimes>();
        world.init_resource::<crate::cadence::Cadence>();
        world.init_resource::<crate::accessibilite::Accessibilite>();
        imposer(&mut world, &registre, &valeurs);
        let ancienne: Vec<&str> = valeurs
            .iter()
            .filter(|(n, v)| registre.get(n).is_some_and(|c| differe((c.lire)(&mut world).as_str(), v)))
            .map(|(n, _)| *n)
            .collect();
        assert_eq!(ancienne, vec!["quest3dUIScale"], "defaut reproduit : la lecture arrondie differe de la valeur ecrite");
        let lues = relire(&mut world, &registre, &valeurs);
        for _ in 0..3 {
            assert_eq!(reimposer(&mut world, &registre, &valeurs, &lues), Vec::<&str>::new(), "rien ne change : rien n'est reimpose");
        }
        assert!((world.resource::<crate::accessibilite::Accessibilite>().echelle_ui - 0.65).abs() < 1e-6, "l'echelle imposee reste 0,65");
        // Un vrai changement au panneau est toujours repris, et nomme.
        world.resource_mut::<crate::accessibilite::Accessibilite>().echelle_ui = 1.0;
        world.resource_mut::<crate::tiles::ViewDistance>().radius = 8;
        assert_eq!(reimposer(&mut world, &registre, &valeurs, &lues), vec!["quest3dViewDistance", "quest3dUIScale"]);
        assert_eq!(world.resource::<crate::tiles::ViewDistance>().radius, 3);
    }

    #[test]
    fn la_ligne_de_commande_choisit_le_preregleur() {
        assert!(classique_demande(&args(&["--solo"])));
        assert!(!classique_demande(&args(&["--solo", "--graphismes", "libre"])));
        assert!(classique_demande(&args(&["--graphismes", "classique"])));
        assert!(!classique_demande(&args(&["--profile", "wotlk-hd"])));
    }

    /// TSK-1107 C01 : le preregleur mobile surcharge le classique et chacun de ses CVars existe,
    /// avec une valeur dans les bornes de son curseur.
    #[test]
    fn le_preregleur_mobile_allege_le_classique() {
        let bureau = prereglage_de_la_session(false);
        let mobile = prereglage_de_la_session(true);
        assert_eq!(bureau, PREREGLAGE_CLASSIQUE.to_vec());
        let valeur = |v: &[(&str, &str)], n: &str| v.iter().find(|(x, _)| *x == n).map(|(_, y)| y.parse::<f32>().unwrap());
        assert!(valeur(&mobile, "quest3dViewDistance") < valeur(&bureau, "quest3dViewDistance"));
        assert_eq!(valeur(&mobile, "quest3dRenderScale"), None, "scene non agrandie sur le telephone");
        assert_eq!(valeur(&mobile, "quest3dMaxFps"), Some(30.0));
        assert_eq!(valeur(&mobile, "quest3dWeather"), Some(0.0));
        assert_eq!(valeur(&mobile, "quest3dAntiAliasing"), Some(0.0), "ni MSAA ni FXAA");
        assert_eq!(valeur(&mobile, "quest3dShadows"), Some(0.0), "le classique reste dessous");
        let registre = crate::options_quest3d::registre();
        for (nom, v) in PREREGLAGE_MOBILE {
            let c = registre.get(nom).unwrap_or_else(|| panic!("{nom} absent du registre"));
            if let quest3d_features::GenreCvar::Curseur { min, max, .. } = &c.genre {
                let x: f32 = v.parse().unwrap();
                assert!(x >= *min && x <= *max, "{nom}={v} hors de [{min}, {max}]");
            }
        }
    }

    /// TSK-1152 : chaque CVar du moderne existe, dans les bornes de son curseur, et l'emporte sur le
    /// classique pour tout ce qu'ils ont en commun (ils s'opposent).
    #[test]
    fn le_preregleur_moderne_active_les_effets() {
        let registre = crate::options_quest3d::registre();
        for (nom, v) in PREREGLAGE_MODERNE {
            let c = registre.get(nom).unwrap_or_else(|| panic!("{nom} absent du registre"));
            let x: f32 = v.parse().unwrap();
            match &c.genre {
                quest3d_features::GenreCvar::Curseur { min, max, .. } => assert!(x >= *min && x <= *max, "{nom}={v} hors de [{min}, {max}]"),
                quest3d_features::GenreCvar::Booleen => assert!(x == 0.0 || x == 1.0, "{nom}={v}"),
            }
            let classique = PREREGLAGE_CLASSIQUE.iter().find(|(n, _)| n == nom).map(|(_, v)| v.parse::<f32>().unwrap());
            if nom != &"quest3dAntiAliasing" {
                assert!(classique.is_none_or(|c| c < x), "{nom} : moderne {x} <= classique {classique:?}");
            }
        }
        assert!(matches!(registre.get("quest3dGraphicsPreset").unwrap().genre, quest3d_features::GenreCvar::Curseur { max: 2.0, .. }));
    }

    #[test]
    fn chaque_cvar_du_preregleur_existe_et_s_applique() {
        let registre = crate::options_quest3d::registre();
        for (nom, _) in PREREGLAGE_CLASSIQUE {
            assert!(registre.get(nom).is_some(), "{nom} absent du registre");
        }
        let mut w = World::new();
        w.insert_resource(crate::tiles::ViewDistance::default());
        w.insert_resource(crate::settings::AntiCrenelage::default());
        w.insert_resource(crate::settings::PostTraitement { ssao: 2, bloom: 2, tonemapping: 1, ombres_douces: 1 });
        w.insert_resource(crate::decors_animes::DecorsAnimes::default());
        w.insert_resource(crate::water::QualiteDeLEau::default());
        w.insert_resource(crate::shadows::ShadowSettings::default());
        w.insert_resource(crate::volumetric::VolumetricSettings::default());
        let appliques = appliquer_au_monde(&mut w, &registre);
        assert_eq!(appliques.len(), PREREGLAGE_CLASSIQUE.len());
        let p = w.resource::<crate::settings::PostTraitement>();
        assert_eq!((p.ssao, p.bloom, p.tonemapping, p.ombres_douces), (0, 0, 0, 0));
        assert_eq!(w.resource::<crate::settings::AntiCrenelage>().0, 4);
        assert_eq!(w.resource::<crate::tiles::ViewDistance>().radius, 4);
        assert_eq!(w.resource::<crate::decors_animes::DecorsAnimes>().plafond, 16);
        assert!(w.resource::<crate::passe_statique::PasseStatique>().0);
    }
}
