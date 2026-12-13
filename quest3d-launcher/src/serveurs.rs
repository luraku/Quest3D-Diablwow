//! TSK-1233 : liste de serveurs du launcher. Choisir un serveur pose dans le profil l'adresse, le port,
//! le compte memorise (jamais le mot de passe), le protocole (WotLK 3.3.5a ou Cata 4.4.x) et le port
//! REST Battle.net ; `appliquer` et `environnement_du_client` les passent ensuite au client comme
//! n'importe quel reglage. Les serveurs ajoutes par l'utilisateur vivent dans `<config>/serveurs.json`.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::profils::Profil;
use crate::reglages::{reglage, Cible, Version};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Serveur {
    pub nom: String,
    pub hote: String,
    /// Port d'authentification : 3724 (WotLK) ou Battle.net 1119 (Cata).
    pub port: u16,
    /// `3.3.5` (WotLK 3.3.5a) ou `4.4.2` (Cataclysm Classic 4.4.x).
    pub protocole: String,
    /// Port REST de connexion Battle.net (4.4.x seulement ; absent : 8081).
    #[serde(default)]
    pub port_rest: Option<u16>,
    #[serde(default)]
    pub compte: String,
}

impl Serveur {
    pub fn version(&self) -> Version {
        Version::du_protocole(&self.protocole)
    }

    pub fn libelle(&self) -> String {
        format!("{} - {}:{}", self.nom, self.hote, self.port)
    }
}

/// Les serveurs connus d'office : le WotLK local d'origine (AzerothCore) et le Cata de test.
pub fn par_defaut() -> Vec<Serveur> {
    vec![
        Serveur { nom: "WotLK AzerothCore local".into(), hote: "127.0.0.1".into(), port: 3724, protocole: "3.3.5".into(), port_rest: None, compte: String::new() },
        Serveur { nom: "Cata Classic (test)".into(), hote: "192.168.1.65".into(), port: 1119, protocole: "4.4.2".into(), port_rest: Some(8082), compte: "qatest@admin.com".into() },
    ]
}

/// Les serveurs d'office, puis ceux de `<dossier>/serveurs.json` (un nom deja connu est remplace).
pub fn lister(dossier: &Path) -> Vec<Serveur> {
    let mut liste = par_defaut();
    let ajoutes: Vec<Serveur> = std::fs::read_to_string(dossier.join("serveurs.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    for s in ajoutes {
        match liste.iter_mut().find(|e| e.nom == s.nom) {
            Some(e) => *e = s,
            None => liste.push(s),
        }
    }
    liste
}

/// TSK-1288 : les serveurs d'une version (onglet Compte de son parcours).
pub fn de_la_version(liste: &[Serveur], v: Version) -> Vec<Serveur> {
    liste.iter().filter(|s| s.version() == v).cloned().collect()
}

/// Pose le serveur dans le profil, du cote de sa version, et rend cette version active. Le protocole est
/// toujours explicite : un choix WotLK ne doit pas laisser un `4.4.2` sauvegarde l'emporter.
pub fn appliquer(profil: &mut Profil, s: &Serveur) {
    let v = s.version();
    let poser = |p: &mut Profil, cible, cle: &str, val: String| p.poser_de(v, reglage(cible, cle).expect("reglage du serveur"), val);
    poser(profil, Cible::Connexion, "host", s.hote.clone());
    poser(profil, Cible::Connexion, "port", s.port.to_string());
    poser(profil, Cible::Connexion, "username", s.compte.clone());
    if v == Version::Cata {
        poser(profil, Cible::Env, "QUEST3D_REST_PORT", s.port_rest.map(|p| p.to_string()).unwrap_or_default());
    }
    profil.choisir_version(v);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lancement::{arguments_du_client, environnement_du_client};
    use crate::profils::{appliquer as ecrire, Emplacements};

    fn serveur(nom: &str) -> Serveur {
        par_defaut().into_iter().find(|s| s.nom.starts_with(nom)).unwrap()
    }

    #[test]
    fn la_liste_propose_wotlk_et_cata_et_accepte_des_ajouts() {
        let d = std::env::temp_dir().join(format!("q3d-serveurs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let l = lister(&d);
        assert_eq!(l.iter().map(Serveur::version).collect::<Vec<_>>(), [Version::Wotlk, Version::Cata]);
        std::fs::write(d.join("serveurs.json"), r#"[{"nom":"Autre","hote":"h","port":3725,"protocole":"3.3.5"},{"nom":"Cata Classic (test)","hote":"z","port":1119,"protocole":"4.4.2","port_rest":9}]"#).unwrap();
        let l = lister(&d);
        assert_eq!(l.len(), 3);
        assert_eq!(l[1].hote, "z", "un nom connu est remplace");
        assert_eq!(l[2].nom, "Autre");
        // TSK-1288 C02 : chaque parcours ne propose que les serveurs de sa version.
        assert_eq!(de_la_version(&l, Version::Wotlk).iter().map(|s| s.nom.as_str()).collect::<Vec<_>>(), ["WotLK AzerothCore local", "Autre"]);
        assert_eq!(de_la_version(&l, Version::Cata).iter().map(|s| s.nom.as_str()).collect::<Vec<_>>(), ["Cata Classic (test)"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn cata_donne_le_protocole_les_ports_et_le_compte_au_client() {
        let mut p = Profil::nouveau("t");
        appliquer(&mut p, &serveur("Cata"));
        assert_eq!(p.version(), Version::Cata);
        let p = p.projete();
        let env = environnement_du_client(&p);
        assert_eq!(env.get("QUEST3D_PROTOCOLE").map(String::as_str), Some("4.4.2"));
        assert_eq!(env.get("QUEST3D_REST_PORT").map(String::as_str), Some("8082"));
        assert_eq!(p.de_la_cible(Cible::Connexion).get("host").map(String::as_str), Some("192.168.1.65"));
        assert_eq!(p.de_la_cible(Cible::Connexion).get("port").map(String::as_str), Some("1119"));
        assert_eq!(p.de_la_cible(Cible::Connexion).get("username").map(String::as_str), Some("qatest@admin.com"));
        assert!(p.valeurs.values().all(|v| v != "qatest"), "aucun mot de passe dans le profil");
        // TSK-1288 C03 : en Cata, pas de profil d'interface 3.3.5 (`--profile wotlk-stock`).
        assert_eq!(arguments_du_client(&p), ["--decor-avant-jeu", "origine"]);
    }

    #[test]
    fn wotlk_ne_change_rien_et_reprend_la_main_apres_cata() {
        // Profil neuf : seul le protocole WotLK, explicite.
        let neuf = environnement_du_client(&Profil::nouveau("t").projete());
        assert_eq!(neuf.into_iter().collect::<Vec<_>>(), [("QUEST3D_PROTOCOLE".to_string(), "3.3.5".to_string())]);
        let mut p = Profil::nouveau("t");
        appliquer(&mut p, &serveur("Cata"));
        appliquer(&mut p, &serveur("WotLK"));
        let w = p.projete();
        let env = environnement_du_client(&w);
        assert_eq!(env.get("QUEST3D_PROTOCOLE").map(String::as_str), Some("3.3.5"));
        assert!(!env.contains_key("QUEST3D_REST_PORT"), "port REST absent du lancement WotLK");
        let c = w.de_la_cible(Cible::Connexion);
        assert_eq!((c["host"].as_str(), c["port"].as_str(), c["username"].as_str()), ("127.0.0.1", "3724", ""));
        // Le choix Cata reste memorise de son cote, et revient tel quel.
        appliquer(&mut p, &serveur("Cata"));
        let c = p.projete();
        assert_eq!(environnement_du_client(&c).get("QUEST3D_REST_PORT").map(String::as_str), Some("8082"));
        assert_eq!(c.de_la_cible(Cible::Connexion)["host"], "192.168.1.65");
    }

    #[test]
    fn le_serveur_choisi_s_ecrit_dans_connection_json() {
        // `Q3D_DUMP_DIR` : garde le resultat (config, env.txt) pour lancer le client avec exactement ce que produit le launcher.
        let garde = std::env::var_os("Q3D_DUMP_DIR").map(std::path::PathBuf::from);
        let d = garde.clone().unwrap_or_else(|| std::env::temp_dir().join(format!("q3d-serveurs-ecrit-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&d);
        let e = Emplacements { config: d.join("cfg"), racine: d.join("racine") };
        let mut p = Profil::nouveau("t");
        appliquer(&mut p, &serveur("Cata"));
        if let Ok(mpq) = std::env::var("QUEST3D_MPQ_CLIENT") {
            p.poser(reglage(Cible::Env, "QUEST3D_MPQ_CLIENT").unwrap(), mpq);
        }
        // TSK-1288 C07 : le client Cata du profil ; la projection Cata ecarte le MPQ ci-dessus.
        if let Ok(casc) = std::env::var("QUEST3D_CASC_CLIENT") {
            p.poser(reglage(Cible::Env, "QUEST3D_CASC_CLIENT").unwrap(), casc);
        }
        let p = p.projete();
        ecrire(&p, &e).unwrap();
        let j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(e.connexion()).unwrap()).unwrap();
        assert_eq!((j["host"].as_str(), j["port"].as_u64(), j["username"].as_str()), (Some("192.168.1.65"), Some(1119), Some("qatest@admin.com")));
        if garde.is_some() {
            let env: String = environnement_du_client(&p).iter().map(|(k, v)| format!("{k}={v}\n")).collect();
            std::fs::write(d.join("env.txt"), env).unwrap();
        } else {
            let _ = std::fs::remove_dir_all(&d);
        }
    }
}
