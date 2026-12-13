//! TSK-1436 -- Steam Deck : detection de la console et preregleur graphique « Steam Deck ».
//!
//! Detection (`detecter`, pure : le contenu des fichiers est passe en parametre) :
//! - `QUEST3D_STEAMDECK=0|1` force la reponse (0 : jamais, 1 : toujours) ;
//! - sinon la carte mere (`/sys/devices/virtual/dmi/id/board_name`) : « Jupiter » (Deck LCD) ou
//!   « Galileo » (Deck OLED) ;
//! - sinon `SteamDeck=1`, pose par Steam pour les jeux lances sur le Deck ;
//! - sinon `ID=steamos` dans `/etc/os-release` (SteamOS 3 : la console, ou une autre portable sous
//!   SteamOS, aux memes contraintes).
//!
//! Preregleur (`valeurs_a_appliquer`) : sur un Deck seulement, a chaque lancement, les CVars du
//! preregleur que le joueur n'a jamais choisis (absents de `cvars.json`) prennent la valeur Steam
//! Deck avant l'amorce des options (`options_quest3d_system`) : le panneau les affiche, rien n'est
//! enregistre, et un reglage change ensuite par le joueur est enregistre et l'emporte. Hors Deck,
//! la liste est vide : rien ne change.

use std::collections::BTreeMap;
use std::sync::OnceLock;

/// Modele de Deck reconnu par la carte mere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modele {
    /// Carte « Jupiter » : Deck LCD (2022).
    Lcd,
    /// Carte « Galileo » : Deck OLED (2023).
    Oled,
    /// Deck reconnu sans la carte (variable, SteamOS, forcage).
    Inconnu,
}

/// Les indices lus sur la machine (contenu brut, `None` si absent).
#[derive(Debug, Default, Clone, Copy)]
pub struct Indices<'a> {
    /// `QUEST3D_STEAMDECK`.
    pub forcage: Option<&'a str>,
    /// `SteamDeck` (pose par Steam).
    pub variable_steam: Option<&'a str>,
    /// Contenu de `/etc/os-release`.
    pub os_release: Option<&'a str>,
    /// Contenu de `/sys/devices/virtual/dmi/id/board_name`.
    pub carte: Option<&'a str>,
}

/// Le modele selon le nom de la carte mere.
pub fn modele_de_la_carte(carte: &str) -> Option<Modele> {
    match carte.trim().to_ascii_lowercase().as_str() {
        "jupiter" => Some(Modele::Lcd),
        "galileo" => Some(Modele::Oled),
        _ => None,
    }
}

/// `ID=steamos` (guillemets toleres) dans un `os-release`.
pub fn os_release_est_steamos(contenu: &str) -> bool {
    contenu.lines().filter_map(|l| l.trim().strip_prefix("ID=")).any(|v| v.trim().trim_matches(['"', '\'']).eq_ignore_ascii_case("steamos"))
}

fn vaut_un(v: Option<&str>) -> bool {
    v.is_some_and(|v| v.trim() == "1")
}

/// `Some(modele)` sur un Deck, `None` ailleurs.
pub fn detecter(indices: Indices) -> Option<Modele> {
    let carte = indices.carte.and_then(modele_de_la_carte);
    match indices.forcage.map(str::trim) {
        Some("0") => return None,
        Some("1") => return Some(carte.unwrap_or(Modele::Inconnu)),
        _ => {}
    }
    if carte.is_some() {
        return carte;
    }
    if vaut_un(indices.variable_steam) || indices.os_release.is_some_and(os_release_est_steamos) {
        return Some(Modele::Inconnu);
    }
    None
}

/// La detection sur cette machine, faite une fois.
pub fn modele() -> Option<Modele> {
    static MODELE: OnceLock<Option<Modele>> = OnceLock::new();
    *MODELE.get_or_init(|| {
        let forcage = quest3d_plateforme::env::var("QUEST3D_STEAMDECK").ok();
        let variable = quest3d_plateforme::env::var("SteamDeck").ok();
        let lire = |p: &str| -> Option<String> {
            #[cfg(target_os = "linux")]
            {
                quest3d_plateforme::fs::read_to_string(p).ok()
            }
            #[cfg(not(target_os = "linux"))]
            {
                let _ = p;
                None
            }
        };
        let os_release = lire("/etc/os-release");
        let carte = lire("/sys/devices/virtual/dmi/id/board_name");
        detecter(Indices {
            forcage: forcage.as_deref(),
            variable_steam: variable.as_deref(),
            os_release: os_release.as_deref(),
            carte: carte.as_deref(),
        })
    })
}

pub fn est_steam_deck() -> bool {
    modele().is_some()
}

/// Le preregleur Steam Deck, par-dessus le classique (`prereglage_classique`) : ni ombres en cascades,
/// ni SSAO, ni bloom, ni volumetrique (le GPU RDNA2 a 8 unites de calcul et partage 16 Go avec le
/// processeur) ; FXAA (une passe a 1280x800) ; distance de vue moderee ; 40 images/s (l'ecran LCD et
/// l'OLED se reglent a 40 Hz dans Steam : cadence reguliere, batterie menagee) ; manette active.
pub const PREREGLAGE_STEAMDECK: &[(&str, &str)] = &[
    ("quest3dViewDistance", "3"),
    ("quest3dDetailRadius", "1"),
    ("quest3dPlacementRadius", "2"),
    ("quest3dDecorsAnimesMax", "8"),
    ("quest3dMaxFps", "40"),
    // Hors focus (menu Steam ouvert) : la console chauffe pour rien.
    ("quest3dBackgroundFps", "15"),
    ("quest3dWaterQuality", "1"),
    ("quest3dGamepad", "1"),
];

/// Le preregleur complet : le classique, puis les valeurs Steam Deck par-dessus.
pub fn prereglage_steamdeck() -> Vec<(&'static str, &'static str)> {
    let mut v: Vec<(&str, &str)> = crate::prereglage_classique::PREREGLAGE_CLASSIQUE.to_vec();
    for (nom, valeur) in PREREGLAGE_STEAMDECK {
        match v.iter_mut().find(|(n, _)| n == nom) {
            Some(x) => x.1 = valeur,
            None => v.push((nom, valeur)),
        }
    }
    v
}

/// Ce que le Deck applique a ce lancement : rien hors Deck ; sur le Deck, le preregleur sans les
/// CVars deja enregistres (choisis par le joueur).
pub fn valeurs_a_appliquer(deck: bool, enregistrees: &BTreeMap<String, String>) -> Vec<(&'static str, &'static str)> {
    if !deck {
        return Vec::new();
    }
    prereglage_steamdeck().into_iter().filter(|(nom, _)| !enregistrees.contains_key(*nom)).collect()
}

/// La cadence de depart sur le Deck (ecrans d'avant-jeu, avant l'amorce des options) : 40 images/s
/// sauf si le joueur a enregistre la sienne.
pub fn cadence_de_depart(deck: bool, enregistrees: &BTreeMap<String, String>) -> Option<u32> {
    valeurs_a_appliquer(deck, enregistrees).iter().find(|(n, _)| *n == "quest3dMaxFps").and_then(|(_, v)| v.parse().ok())
}

/// Ecrit les valeurs au monde par les fonctions du registre (rien n'est enregistre). Rend le nombre
/// de CVars appliques.
pub fn appliquer(world: &mut bevy::prelude::World, registre: &quest3d_features::FeatureCvarRegistry, valeurs: &[(&str, &str)]) -> usize {
    let mut n = 0;
    for (nom, valeur) in valeurs {
        if let Some(c) = registre.get(nom) {
            (c.ecrire)(world, valeur);
            n += 1;
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    const OS_STEAMOS: &str = "NAME=\"SteamOS\"\nPRETTY_NAME=\"SteamOS\"\nVERSION_CODENAME=holo\nID=steamos\nID_LIKE=arch\n";
    const OS_UBUNTU: &str = "NAME=\"Ubuntu\"\nID=ubuntu\nID_LIKE=debian\n";

    fn i<'a>(forcage: Option<&'a str>, variable: Option<&'a str>, os: Option<&'a str>, carte: Option<&'a str>) -> Indices<'a> {
        Indices { forcage, variable_steam: variable, os_release: os, carte }
    }

    #[test]
    fn steamdeck_detection_par_la_carte() {
        assert_eq!(detecter(i(None, None, None, Some("Jupiter\n"))), Some(Modele::Lcd));
        assert_eq!(detecter(i(None, None, None, Some("Galileo\n"))), Some(Modele::Oled));
        assert_eq!(detecter(i(None, None, Some(OS_UBUNTU), Some("Jupiter"))), Some(Modele::Lcd), "Deck sous une autre distribution");
        assert_eq!(detecter(i(None, None, None, Some("PRIME B450M-A\n"))), None);
    }

    #[test]
    fn steamdeck_detection_par_steam_et_steamos() {
        assert_eq!(detecter(i(None, Some("1"), None, None)), Some(Modele::Inconnu));
        assert_eq!(detecter(i(None, Some("0"), None, None)), None);
        assert_eq!(detecter(i(None, None, Some(OS_STEAMOS), None)), Some(Modele::Inconnu));
        assert_eq!(detecter(i(None, None, Some("ID='steamos'\n"), None)), Some(Modele::Inconnu));
        assert_eq!(detecter(i(None, None, Some(OS_UBUNTU), None)), None);
        // `ID_LIKE=steamos` n'est pas `ID=steamos`.
        assert_eq!(detecter(i(None, None, Some("ID=holoiso\nID_LIKE=steamos\n"), None)), None);
        assert_eq!(detecter(Indices::default()), None, "PC de bureau ordinaire");
    }

    #[test]
    fn steamdeck_detection_forcee() {
        assert_eq!(detecter(i(Some("0"), Some("1"), Some(OS_STEAMOS), Some("Galileo"))), None, "0 l'emporte sur tout");
        assert_eq!(detecter(i(Some("1"), None, Some(OS_UBUNTU), None)), Some(Modele::Inconnu));
        assert_eq!(detecter(i(Some("1"), None, None, Some("Jupiter"))), Some(Modele::Lcd));
        assert_eq!(detecter(i(Some("oui"), None, None, Some("Jupiter"))), Some(Modele::Lcd), "valeur illisible : detection normale");
        assert_eq!(detecter(i(Some(""), None, None, None)), None);
    }

    #[test]
    fn steamdeck_prereglage_seulement_sur_le_deck() {
        let rien = BTreeMap::new();
        assert!(valeurs_a_appliquer(false, &rien).is_empty(), "hors Deck : rien ne change");
        assert_eq!(cadence_de_depart(false, &rien), None);
        let tout = valeurs_a_appliquer(true, &rien);
        assert_eq!(tout, prereglage_steamdeck());
        assert_eq!(cadence_de_depart(true, &rien), Some(40));
    }

    #[test]
    fn steamdeck_prereglage_n_ecrase_pas_un_choix_du_joueur() {
        let mut choisis = BTreeMap::new();
        choisis.insert("quest3dMaxFps".to_string(), "60".to_string());
        choisis.insert("quest3dShadows".to_string(), "1".to_string());
        let v = valeurs_a_appliquer(true, &choisis);
        assert!(v.iter().all(|(n, _)| *n != "quest3dMaxFps" && *n != "quest3dShadows"));
        assert_eq!(v.len(), prereglage_steamdeck().len() - 2);
        assert_eq!(cadence_de_depart(true, &choisis), None, "60 i/s choisis : le jeu les garde");
    }

    #[test]
    fn steamdeck_prereglage_valeurs() {
        let v = prereglage_steamdeck();
        let val = |n: &str| v.iter().find(|(x, _)| *x == n).map(|(_, y)| *y);
        for (nom, attendu) in [
            ("quest3dShadows", "0"),
            ("quest3dSSAO", "0"),
            ("quest3dBloom", "0"),
            ("quest3dVolumetric", "0"),
            ("quest3dVolumetricClouds", "0"),
            ("quest3dAntiAliasing", "4"),
            ("quest3dViewDistance", "3"),
            ("quest3dMaxFps", "40"),
            ("quest3dGamepad", "1"),
        ] {
            assert_eq!(val(nom), Some(attendu), "{nom}");
        }
        // Aucun doublon : chaque CVar une fois.
        let mut noms: Vec<_> = v.iter().map(|(n, _)| *n).collect();
        noms.sort_unstable();
        noms.dedup();
        assert_eq!(noms.len(), v.len());
        // Chaque CVar existe et reste dans les bornes de son controle.
        let registre = crate::options_quest3d::registre();
        for (nom, valeur) in &v {
            let c = registre.get(nom).unwrap_or_else(|| panic!("{nom} absent du registre"));
            let x: f32 = valeur.parse().unwrap();
            match &c.genre {
                quest3d_features::GenreCvar::Curseur { min, max, .. } => assert!(x >= *min && x <= *max, "{nom}={valeur} hors de [{min}, {max}]"),
                quest3d_features::GenreCvar::Booleen => assert!(x == 0.0 || x == 1.0, "{nom}={valeur}"),
            }
        }
        // 60 i/s possibles depuis le panneau (curseur de 0 a 240).
        assert!(matches!(registre.get("quest3dMaxFps").unwrap().genre, quest3d_features::GenreCvar::Curseur { max, .. } if max >= 60.0));
    }

    #[test]
    fn steamdeck_prereglage_s_applique_au_monde() {
        let registre = crate::options_quest3d::registre();
        let mut w = bevy::prelude::World::new();
        w.insert_resource(crate::tiles::ViewDistance::default());
        w.insert_resource(crate::settings::AntiCrenelage::default());
        w.insert_resource(crate::settings::PostTraitement { ssao: 2, bloom: 2, tonemapping: 1, ombres_douces: 1 });
        w.insert_resource(crate::decors_animes::DecorsAnimes::default());
        w.insert_resource(crate::water::QualiteDeLEau::default());
        w.insert_resource(crate::shadows::ShadowSettings::default());
        w.insert_resource(crate::volumetric::VolumetricSettings::default());
        w.insert_resource(crate::cadence::Cadence::default());
        w.insert_resource(crate::manette::Manette { active: false, ..Default::default() });
        let n = appliquer(&mut w, &registre, &valeurs_a_appliquer(true, &BTreeMap::new()));
        assert_eq!(n, prereglage_steamdeck().len());
        assert_eq!(w.resource::<crate::cadence::Cadence>().max_fps, 40);
        assert_eq!(w.resource::<crate::cadence::Cadence>().fond_fps, 15);
        assert!(w.resource::<crate::manette::Manette>().active);
        assert_eq!(w.resource::<crate::tiles::ViewDistance>().radius, 3);
        let p = w.resource::<crate::settings::PostTraitement>();
        assert_eq!((p.ssao, p.bloom), (0, 0));
    }
    /// `lancer.sh --a-blanc` : environnement et commande retenus, sans lancer le jeu.
    #[cfg(unix)]
    fn lancer_a_blanc(env: &[(&str, &str)], args: &[&str], conf: Option<&str>) -> String {
        let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/steamdeck/lancer.sh");
        let tmp = std::env::temp_dir().join(format!("q3d-steamdeck-{}-{}", std::process::id(), args.len() + env.len() * 10 + conf.map_or(0, str::len) * 100));
        let _ = std::fs::create_dir_all(&tmp);
        let fichier = tmp.join("deck.conf");
        let _ = std::fs::write(&fichier, conf.unwrap_or(""));
        let mut c = std::process::Command::new("bash");
        c.arg(&script).arg("--a-blanc").args(args).env_clear().env("PATH", "/usr/bin:/bin").env("HOME", &tmp).env("QUEST3D_DECK_CONF", &fichier);
        for (k, v) in env {
            c.env(k, v);
        }
        let sortie = c.output().expect("bash");
        assert!(sortie.status.success(), "{}", String::from_utf8_lossy(&sortie.stderr));
        String::from_utf8(sortie.stdout).unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn steamdeck_lancer_sh_arguments() {
        // Bureau : arguments transmis, options de test retirees, Wayland garde.
        let s = lancer_a_blanc(&[("WAYLAND_DISPLAY", "wayland-0"), ("QUEST3D_MPQ_CLIENT", "/x/Data")], &["--solo", "--window-size", "800x600", "--hidden-window"], None);
        assert!(s.contains("MODE=bureau\n"), "{s}");
        assert!(s.contains("WAYLAND_DISPLAY=wayland-0\n"), "{s}");
        assert!(s.contains("QUEST3D_MPQ_CLIENT=/x/Data\n"), "{s}");
        let commande = s.lines().find(|l| l.starts_with("COMMANDE=")).unwrap();
        assert!(commande.ends_with("/quest3d --solo"), "{commande}");
        assert!(s.contains("/scripts/steamdeck/logs"), "journaux a cote du script : {s}");
        // Mode Jeu (gamescope) : X11 par Xwayland, sauf QUEST3D_DECK_WAYLAND=1.
        let s = lancer_a_blanc(&[("XDG_CURRENT_DESKTOP", "gamescope"), ("WAYLAND_DISPLAY", "gamescope-0")], &[], None);
        assert!(s.contains("MODE=jeu\n") && s.contains("WAYLAND_DISPLAY=\n"), "{s}");
        let s = lancer_a_blanc(&[("SteamGamepadUI", "1"), ("WAYLAND_DISPLAY", "gamescope-0"), ("QUEST3D_DECK_WAYLAND", "1")], &[], None);
        assert!(s.contains("MODE=jeu\n") && s.contains("WAYLAND_DISPLAY=gamescope-0\n"), "{s}");
        // Fichier de reglages : lu, sans ecraser une variable deja posee ; QUEST3D_ARGUMENTS passe en tete.
        let conf = "# commentaire\nQUEST3D_SERVEUR=192.168.1.20:3724\nQUEST3D_MPQ_CLIENT=/conf/Data\nQUEST3D_ARGUMENTS=--solo --solo-zone durotar\n";
        let s = lancer_a_blanc(&[("QUEST3D_MPQ_CLIENT", "/env/Data")], &["--solo-bots", "2"], Some(conf));
        assert!(s.contains("QUEST3D_SERVEUR=192.168.1.20:3724\n"), "{s}");
        assert!(s.contains("QUEST3D_MPQ_CLIENT=/env/Data\n"), "l'environnement l'emporte : {s}");
        let commande = s.lines().find(|l| l.starts_with("COMMANDE=")).unwrap();
        assert!(commande.ends_with("/quest3d --solo --solo-zone durotar --solo-bots 2"), "{commande}");
        // Sans variable : recherche du dossier Data (ici sous ~/Games).
        let s = lancer_a_blanc(&[], &[], None);
        assert!(s.contains("QUEST3D_MPQ_CLIENT=\n"), "rien trouve : {s}");
        let maison = std::env::temp_dir().join(format!("q3d-steamdeck-maison-{}", std::process::id()));
        std::fs::create_dir_all(maison.join("Games/World of Warcraft/Data")).unwrap();
        let s = lancer_a_blanc(&[("HOME", maison.to_str().unwrap())], &[], None);
        assert!(s.contains("/Games/World of Warcraft/Data\n"), "trouve sous ~/Games : {s}");
        let _ = std::fs::remove_dir_all(&maison);
    }
}
