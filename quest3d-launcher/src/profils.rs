//! TSK-988 : profils de reglages (fichiers JSON) et ecriture vers ce que le client lit.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::reglages::{cle_de_profil, rattachement, reglage, Categorie, Cible, Rattachement, Reglage, Version, NON_ENREGISTRES, REGLAGES};

/// TSK-1288 : prefixe des valeurs Cata d'un reglage `ParVersion` (celles de WotLK gardent la cle d'origine).
const CATA: &str = "cata|";

/// Un jeu de reglages nomme : cle de profil (`cible:cle`) -> valeur.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Profil {
    pub nom: String,
    #[serde(default)]
    pub valeurs: BTreeMap<String, String>,
}

impl Profil {
    pub fn nouveau(nom: &str) -> Self {
        Self { nom: nom.to_string(), valeurs: BTreeMap::new() }
    }

    /// La valeur d'un reglage, ou son defaut.
    pub fn valeur(&self, r: &crate::reglages::Reglage) -> String {
        self.valeurs.get(&cle_de_profil(r)).cloned().unwrap_or_else(|| r.defaut.to_string())
    }

    pub fn poser(&mut self, r: &crate::reglages::Reglage, valeur: String) {
        if valeur == r.defaut {
            self.valeurs.remove(&cle_de_profil(r));
        } else {
            self.valeurs.insert(cle_de_profil(r), valeur);
        }
    }

    /// TSK-1288 : la version active, portee par `QUEST3D_PROTOCOLE` (vide : WotLK).
    pub fn version(&self) -> Version {
        Version::du_protocole(&self.valeur(protocole()))
    }

    pub fn choisir_version(&mut self, v: Version) {
        self.poser(protocole(), v.protocole().to_string());
    }

    /// La valeur d'un reglage dans le parcours `v` (les reglages `ParVersion` ont une valeur par version).
    pub fn valeur_de(&self, v: Version, r: &Reglage) -> String {
        match cle_pour(v, r) {
            Some(k) => self.valeurs.get(&k).cloned().unwrap_or_else(|| r.defaut.to_string()),
            None => self.valeur(r),
        }
    }

    pub fn poser_de(&mut self, v: Version, r: &Reglage, valeur: String) {
        match cle_pour(v, r) {
            Some(k) if valeur == r.defaut => {
                self.valeurs.remove(&k);
            }
            Some(k) => {
                self.valeurs.insert(k, valeur);
            }
            None => self.poser(r, valeur),
        }
    }

    /// TSK-1288 : ce que voit le client lance dans la version active : ses reglages et les communs, les
    /// valeurs de sa version pour les reglages `ParVersion`, le protocole toujours explicite. Rien de l'autre
    /// version n'y reste. TSK-991 etape 10 : un lancement a un joueur n'emporte rien de « Deux joueurs »
    /// (ni compte, ni mot de passe, ni ecran partage du joueur 2) : seul `projete_a_deux` les transmet.
    pub fn projete(&self) -> Profil {
        self.projete_avec(false)
    }

    /// TSK-991 etape 10 : « Jouer a deux » (WotLK seulement) : la projection WotLK, plus le groupe « Deux
    /// joueurs », disposition explicite (verticale, seule proposee : decision 1 du 2026-12-02).
    pub fn projete_a_deux(&self) -> Profil {
        let mut wotlk = self.clone();
        wotlk.choisir_version(Version::Wotlk);
        let mut p = wotlk.projete_avec(true);
        let disposition = reglage(Cible::Env, "QUEST3D_ECRAN_PARTAGE").expect("QUEST3D_ECRAN_PARTAGE");
        if p.valeur(disposition).is_empty() {
            p.valeurs.insert(cle_de_profil(disposition), "verticale".into());
        }
        p
    }

    fn projete_avec(&self, a_deux: bool) -> Profil {
        let v = self.version();
        let mut p = Profil::nouveau(&self.nom);
        for r in REGLAGES.iter().filter(|r| crate::reglages::pour_la_version(r, v) && (a_deux || r.categorie != Categorie::DeuxJoueurs)) {
            if let Some(val) = self.valeurs.get(&cle_pour(v, r).unwrap_or_else(|| cle_de_profil(r))) {
                p.valeurs.insert(cle_de_profil(r), val.clone());
            }
        }
        p.valeurs.insert(cle_de_profil(protocole()), v.protocole().to_string());
        p
    }

    /// TSK-1288 : un profil d'avant la separation (adresse Cata sous les cles communes, protocole 4.4.2) range
    /// ses valeurs de connexion du cote Cata ; un profil sans protocole reste WotLK. Rien n'est perdu.
    pub fn migrer(&mut self) {
        if self.version() != Version::Cata || self.valeurs.keys().any(|k| k.starts_with(CATA)) {
            return;
        }
        for r in REGLAGES.iter().filter(|r| rattachement(r) == Rattachement::ParVersion) {
            if let Some(v) = self.valeurs.remove(&cle_de_profil(r)) {
                self.valeurs.insert(format!("{CATA}{}", cle_de_profil(r)), v);
            }
        }
    }

    /// Les valeurs d'une cible, par cle brute.
    pub fn de_la_cible(&self, cible: Cible) -> BTreeMap<String, String> {
        REGLAGES.iter().filter(|r| r.cible == cible).map(|r| (r.cle.to_string(), self.valeur(r))).collect()
    }
}

fn protocole() -> &'static Reglage {
    reglage(Cible::Env, "QUEST3D_PROTOCOLE").expect("QUEST3D_PROTOCOLE")
}

/// La cle de la valeur Cata d'un reglage `ParVersion` ; `None` : la cle d'origine.
fn cle_pour(v: Version, r: &Reglage) -> Option<String> {
    (v == Version::Cata && rattachement(r) == Rattachement::ParVersion).then(|| format!("{CATA}{}", cle_de_profil(r)))
}

fn lu(mut p: Profil) -> Profil {
    p.migrer();
    p
}

/// Dossiers du launcher et du client.
pub struct Emplacements {
    /// `quest3d/` du dossier de configuration de l'utilisateur.
    pub config: PathBuf,
    /// Racine de Quest3D (`WTF/`, `assets/`), `BEVY_ASSET_ROOT` ou le dossier courant.
    pub racine: PathBuf,
}

impl Emplacements {
    pub fn detecter() -> Self {
        let config = dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("quest3d");
        let racine = std::env::var("BEVY_ASSET_ROOT").ok().filter(|v| !v.trim().is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        Self { config, racine }
    }

    pub fn dossier_des_profils(&self) -> PathBuf {
        self.config.join("launcher")
    }
    pub fn cvars(&self) -> PathBuf {
        self.config.join("cvars.json")
    }
    pub fn connexion(&self) -> PathBuf {
        self.config.join("connection.json")
    }
    pub fn wtf(&self) -> PathBuf {
        self.racine.join("WTF")
    }
}

/// Les profils enregistres, par ordre de nom.
pub fn lister(dossier: &Path) -> Vec<Profil> {
    let mut profils: Vec<Profil> = std::fs::read_dir(dossier)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_str(&std::fs::read_to_string(e.path()).ok()?).ok().map(lu))
        .collect();
    profils.sort_by(|a, b| a.nom.cmp(&b.nom));
    profils
}

fn nom_de_fichier(nom: &str) -> String {
    let propre: String = nom.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    format!("{}.json", if propre.is_empty() { "profil" } else { &propre })
}

/// TSK-991 etape 4 bis : le profil tel qu'il s'ecrit sur disque, sans les reglages `NON_ENREGISTRES`
/// (mot de passe du joueur 2).
pub fn a_enregistrer(profil: &Profil) -> Profil {
    let mut p = profil.clone();
    for (cible, cle) in NON_ENREGISTRES {
        if let Some(r) = reglage(*cible, cle) {
            p.valeurs.remove(&cle_de_profil(r));
        }
    }
    p
}

pub fn enregistrer(dossier: &Path, profil: &Profil) -> std::io::Result<()> {
    std::fs::create_dir_all(dossier)?;
    std::fs::write(dossier.join(nom_de_fichier(&profil.nom)), serde_json::to_string_pretty(&a_enregistrer(profil)).unwrap_or_default())
}

pub fn supprimer(dossier: &Path, nom: &str) -> std::io::Result<()> {
    std::fs::remove_file(dossier.join(nom_de_fichier(nom)))
}

/// Export et import d'un profil vers un fichier choisi.
pub fn exporter(profil: &Profil, chemin: &Path) -> std::io::Result<()> {
    std::fs::write(chemin, serde_json::to_string_pretty(&a_enregistrer(profil)).unwrap_or_default())
}

pub fn importer(chemin: &Path) -> Option<Profil> {
    serde_json::from_str(&std::fs::read_to_string(chemin).ok()?).ok().map(lu)
}

/// Fusionne des valeurs dans un fichier JSON objet (les autres cles restent).
fn fusionner_json(chemin: &Path, valeurs: &BTreeMap<String, serde_json::Value>) -> std::io::Result<()> {
    let mut objet: serde_json::Map<String, serde_json::Value> = std::fs::read_to_string(chemin)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    for (k, v) in valeurs {
        objet.insert(k.clone(), v.clone());
    }
    if let Some(dir) = chemin.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(chemin, serde_json::to_string_pretty(&serde_json::Value::Object(objet)).unwrap_or_default())
}

/// Ecrit le profil la ou le client le lit : `cvars.json`, `connection.json`, `WTF/texturepack.txt`,
/// `WTF/stream.json`. Renvoie les fichiers ecrits.
pub fn appliquer(profil: &Profil, e: &Emplacements) -> std::io::Result<Vec<PathBuf>> {
    let mut ecrits = Vec::new();
    // CVars : seules les valeurs differentes du defaut du launcher sont posees ; les autres sont
    // retirees pour que le client reprenne les siennes.
    let mut cvars: serde_json::Map<String, serde_json::Value> = std::fs::read_to_string(e.cvars())
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    for r in REGLAGES.iter().filter(|r| r.cible == Cible::Cvar) {
        match profil.valeurs.get(&cle_de_profil(r)) {
            Some(v) => {
                cvars.insert(r.cle.to_string(), serde_json::Value::String(v.clone()));
            }
            None => {
                cvars.remove(r.cle);
            }
        }
    }
    std::fs::create_dir_all(&e.config)?;
    std::fs::write(e.cvars(), serde_json::to_string_pretty(&serde_json::Value::Object(cvars)).unwrap_or_default())?;
    ecrits.push(e.cvars());
    // Connexion : `host`, `port` (nombre), `username`, `pipeline_mode`, `mpq_dir` (= QUEST3D_MPQ_CLIENT).
    let connexion = profil.de_la_cible(Cible::Connexion);
    let mut champs: BTreeMap<String, serde_json::Value> = connexion
        .iter()
        .map(|(k, v)| {
            let valeur = if k == "port" { v.parse::<u64>().map(serde_json::Value::from).unwrap_or(serde_json::Value::from(3724u64)) } else { serde_json::Value::String(v.clone()) };
            (k.clone(), valeur)
        })
        .collect();
    let mpq = profil.de_la_cible(Cible::Env).get("QUEST3D_MPQ_CLIENT").cloned().unwrap_or_default();
    champs.insert("mpq_dir".into(), if mpq.is_empty() { serde_json::Value::Null } else { serde_json::Value::String(mpq) });
    fusionner_json(&e.connexion(), &champs)?;
    ecrits.push(e.connexion());
    // WTF : pack de textures et direct.
    let wtf = profil.de_la_cible(Cible::Wtf);
    std::fs::create_dir_all(e.wtf())?;
    let pack = e.wtf().join("texturepack.txt");
    let valeur = wtf.get("texturepack").cloned().unwrap_or_default();
    if valeur.is_empty() {
        let _ = std::fs::remove_file(&pack);
    } else {
        std::fs::write(&pack, &valeur)?;
        ecrits.push(pack);
    }
    let direct: BTreeMap<String, serde_json::Value> = ["url", "cle", "pseudo", "jeton_chat", "chaine", "client_id"]
        .iter()
        .filter_map(|k| wtf.get(*k).map(|v| (k.to_string(), serde_json::Value::String(v.clone()))))
        .collect();
    if direct.values().any(|v| v.as_str().is_some_and(|s| !s.is_empty())) || e.wtf().join("stream.json").is_file() {
        fusionner_json(&e.wtf().join("stream.json"), &direct)?;
        ecrits.push(e.wtf().join("stream.json"));
    }
    Ok(ecrits)
}

/// Relit depuis les fichiers du client ce que le launcher peut y retrouver (profil « Actuel »).
pub fn relire(e: &Emplacements) -> Profil {
    let mut p = Profil::nouveau("Actuel");
    let cvars: BTreeMap<String, String> = std::fs::read_to_string(e.cvars()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let connexion: serde_json::Value = std::fs::read_to_string(e.connexion()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(serde_json::Value::Null);
    let direct: serde_json::Value = std::fs::read_to_string(e.wtf().join("stream.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(serde_json::Value::Null);
    let pack = std::fs::read_to_string(e.wtf().join("texturepack.txt")).unwrap_or_default();
    for r in REGLAGES {
        let valeur = match r.cible {
            Cible::Cvar => cvars.get(r.cle).cloned(),
            Cible::Connexion => connexion.get(r.cle).map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())),
            Cible::Env => (r.cle == "QUEST3D_MPQ_CLIENT")
                .then(|| connexion.get("mpq_dir")?.as_str().map(str::to_string))
                .flatten()
                // TSK-1288 : le protocole choisi sur l'ecran de connexion du client.
                .or_else(|| (r.cle == "QUEST3D_PROTOCOLE").then(|| connexion.get("protocole")?.as_str().map(str::to_string)).flatten())
                .or_else(|| std::env::var(r.cle).ok()),
            Cible::Wtf if r.cle == "texturepack" => Some(pack.trim().to_string()).filter(|s| !s.is_empty()),
            Cible::Wtf => direct.get(r.cle).and_then(|v| v.as_str()).map(str::to_string),
            Cible::Arg | Cible::Serveur => None,
        };
        if let Some(v) = valeur {
            p.poser(r, v);
        }
    }
    lu(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reglages::reglage;

    fn temporaire() -> Emplacements {
        // TSK-1121 : un compteur, l'horloge du Mac (microseconde) donnait le meme dossier a deux tests paralleles.
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!("quest3d_launcher_{}_{n}", std::process::id()));
        Emplacements { config: base.join("config"), racine: base.join("racine") }
    }

    #[test]
    fn un_profil_s_enregistre_se_relit_et_ne_garde_que_les_ecarts() {
        let e = temporaire();
        let mut p = Profil::nouveau("Streaming");
        p.poser(reglage(Cible::Cvar, "quest3dShadows").unwrap(), "0".into());
        p.poser(reglage(Cible::Cvar, "quest3dFov").unwrap(), "70".into()); // defaut : retire
        assert_eq!(p.valeurs.len(), 1);
        enregistrer(&e.dossier_des_profils(), &p).unwrap();
        let liste = lister(&e.dossier_des_profils());
        assert_eq!(liste, vec![p.clone()]);
        supprimer(&e.dossier_des_profils(), "Streaming").unwrap();
        assert!(lister(&e.dossier_des_profils()).is_empty());
        let _ = std::fs::remove_dir_all(e.config.parent().unwrap());
    }

    #[test]
    fn appliquer_ecrit_les_cvars_la_connexion_et_le_wtf_puis_relire_les_retrouve() {
        let e = temporaire();
        // Une CVar etrangere au launcher survit a l'ecriture.
        std::fs::create_dir_all(&e.config).unwrap();
        std::fs::write(e.cvars(), r#"{"quest3dShadows":"1","autre":"x"}"#).unwrap();
        let mut p = Profil::nouveau("Test");
        p.poser(reglage(Cible::Cvar, "quest3dShadows").unwrap(), "0".into());
        p.poser(reglage(Cible::Cvar, "quest3dMaxFps").unwrap(), "60".into());
        p.poser(reglage(Cible::Connexion, "host").unwrap(), "logon.exemple.fr".into());
        p.poser(reglage(Cible::Connexion, "port").unwrap(), "3725".into());
        p.poser(reglage(Cible::Env, "QUEST3D_MPQ_CLIENT").unwrap(), "/clients/wotlk/Data".into());
        p.poser(reglage(Cible::Wtf, "texturepack").unwrap(), "/packs/hd".into());
        p.poser(reglage(Cible::Wtf, "url").unwrap(), "rtmps://live.twitch.tv/app".into());
        let ecrits = appliquer(&p, &e).unwrap();
        assert!(ecrits.iter().any(|f| f.ends_with("cvars.json")) && ecrits.iter().any(|f| f.ends_with("stream.json")));
        let cvars: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(e.cvars()).unwrap()).unwrap();
        assert_eq!(cvars["quest3dShadows"], "0");
        assert_eq!(cvars["quest3dMaxFps"], "60");
        assert_eq!(cvars["autre"], "x");
        let connexion: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(e.connexion()).unwrap()).unwrap();
        assert_eq!(connexion["host"], "logon.exemple.fr");
        assert_eq!(connexion["port"], 3725);
        assert_eq!(connexion["mpq_dir"], "/clients/wotlk/Data");
        assert_eq!(std::fs::read_to_string(e.wtf().join("texturepack.txt")).unwrap(), "/packs/hd");
        let relu = relire(&e);
        assert_eq!(relu.valeur(reglage(Cible::Cvar, "quest3dShadows").unwrap()), "0");
        assert_eq!(relu.valeur(reglage(Cible::Connexion, "host").unwrap()), "logon.exemple.fr");
        assert_eq!(relu.valeur(reglage(Cible::Connexion, "port").unwrap()), "3725");
        assert_eq!(relu.valeur(reglage(Cible::Env, "QUEST3D_MPQ_CLIENT").unwrap()), "/clients/wotlk/Data");
        assert_eq!(relu.valeur(reglage(Cible::Wtf, "url").unwrap()), "rtmps://live.twitch.tv/app");
        // Revenir au defaut retire la CVar du fichier.
        p.poser(reglage(Cible::Cvar, "quest3dShadows").unwrap(), "1".into());
        appliquer(&p, &e).unwrap();
        let cvars: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(e.cvars()).unwrap()).unwrap();
        assert!(cvars.get("quest3dShadows").is_none());
        let _ = std::fs::remove_dir_all(e.config.parent().unwrap());
    }

    /// TSK-1288 C04 : un profil d'avant la separation (valeurs Cata sous les cles communes) se relit sans
    /// perte, rattache a Cata ; un profil sans protocole reste WotLK ; chaque version garde ses valeurs.
    #[test]
    fn tsk1288_un_ancien_profil_se_rattache_a_sa_version_sans_perte() {
        let host = reglage(Cible::Connexion, "host").unwrap();
        let mpq = reglage(Cible::Env, "QUEST3D_MPQ_CLIENT").unwrap();
        let casc = reglage(Cible::Env, "QUEST3D_CASC_CLIENT").unwrap();
        let ancien = r#"{"nom":"Melange","valeurs":{"connexion:host":"192.168.1.65","connexion:port":"1119","env:QUEST3D_PROTOCOLE":"4.4.2","env:QUEST3D_REST_PORT":"8082","env:QUEST3D_MPQ_CLIENT":"/wotlk/Data","env:QUEST3D_CASC_CLIENT":"/cata","cvar:quest3dShadows":"0"}}"#;
        let e = temporaire();
        std::fs::create_dir_all(e.dossier_des_profils()).unwrap();
        std::fs::write(e.dossier_des_profils().join("Melange.json"), ancien).unwrap();
        let p = lister(&e.dossier_des_profils()).remove(0);
        assert_eq!(p.version(), Version::Cata);
        assert_eq!(p.valeur_de(Version::Cata, host), "192.168.1.65");
        assert_eq!(p.valeur_de(Version::Wotlk, host), "127.0.0.1", "WotLK reprend son defaut");
        assert_eq!((p.valeur(mpq), p.valeur(casc)), ("/wotlk/Data".to_string(), "/cata".to_string()), "aucune valeur perdue");
        assert_eq!(p.valeurs.len(), 7);
        // Projections : chaque version n'emporte que les siennes et les communes.
        let c = p.projete();
        assert_eq!(c.valeur(host), "192.168.1.65");
        assert_eq!(c.valeur(casc), "/cata");
        assert_eq!(c.valeur(mpq), "", "rien de WotLK en Cata");
        let mut w = p.clone();
        w.choisir_version(Version::Wotlk);
        let w = w.projete();
        assert_eq!((w.valeur(host), w.valeur(mpq), w.valeur(casc)), ("127.0.0.1".to_string(), "/wotlk/Data".to_string(), String::new()));
        assert_eq!(w.valeur(reglage(Cible::Cvar, "quest3dShadows").unwrap()), "0", "les communs passent");
        // Aller-retour : enregistrer puis relire garde tout ; un profil sans protocole est WotLK.
        enregistrer(&e.dossier_des_profils(), &p).unwrap();
        assert_eq!(lister(&e.dossier_des_profils()).remove(0), p);
        assert_eq!(Profil::nouveau("x").version(), Version::Wotlk);
        let _ = std::fs::remove_dir_all(e.config.parent().unwrap());
    }

    /// TSK-991 etape 10 : un profil « Deux joueurs » (deux comptes, personnage et manette du joueur 2) :
    /// « Jouer WotLK » n'emporte rien du joueur 2, « Jouer a deux » emporte tout (disposition verticale
    /// explicite), en WotLK meme si le profil est sur Cata ; le mot de passe du joueur 2 ne s'ecrit jamais.
    #[test]
    fn tsk991_un_profil_deux_joueurs_ne_transmet_que_ce_qui_concerne_chaque_lancement() {
        let r = |c, k| reglage(c, k).unwrap();
        let mut p = Profil::nouveau("Deux joueurs");
        p.poser_de(Version::Wotlk, r(Cible::Connexion, "host"), "logon.acore.exemple".into());
        p.poser_de(Version::Wotlk, r(Cible::Connexion, "username"), "un".into());
        p.poser(r(Cible::Env, "QUEST3D_SESSION2_COMPTE"), "deux".into());
        p.poser(r(Cible::Env, "QUEST3D_SESSION2_MDP"), "secret2".into());
        p.poser(r(Cible::Env, "QUEST3D_SESSION2_PERSONNAGE"), "Mage".into());
        p.poser(r(Cible::Env, "QUEST3D_MANETTE_JOUEUR2"), "2".into());
        p.poser(r(Cible::Env, "QUEST3D_MPQ_CLIENT"), "/wotlk/Data".into());
        let deux_joueurs = ["QUEST3D_SESSION2_COMPTE", "QUEST3D_SESSION2_MDP", "QUEST3D_SESSION2_PERSONNAGE", "QUEST3D_MANETTE_JOUEUR2", "QUEST3D_ECRAN_PARTAGE"];
        // Un joueur : rien du joueur 2 dans l'environnement du client.
        let seul = crate::lancement::environnement_du_client(&p.projete());
        assert!(deux_joueurs.iter().all(|k| !seul.contains_key(*k)), "{seul:?}");
        assert_eq!(seul.get("QUEST3D_MPQ_CLIENT").map(String::as_str), Some("/wotlk/Data"));
        // A deux : tout, disposition verticale par defaut, meme hote et compte 1 que « Jouer WotLK ».
        let a_deux = p.projete_a_deux();
        let env = crate::lancement::environnement_du_client(&a_deux);
        assert_eq!(env.get("QUEST3D_SESSION2_COMPTE").map(String::as_str), Some("deux"));
        assert_eq!(env.get("QUEST3D_SESSION2_MDP").map(String::as_str), Some("secret2"));
        assert_eq!(env.get("QUEST3D_SESSION2_PERSONNAGE").map(String::as_str), Some("Mage"));
        assert_eq!(env.get("QUEST3D_MANETTE_JOUEUR2").map(String::as_str), Some("2"));
        assert_eq!(env.get("QUEST3D_ECRAN_PARTAGE").map(String::as_str), Some("verticale"));
        assert_eq!(env.get("QUEST3D_PROTOCOLE").map(String::as_str), Some("3.3.5"));
        assert_eq!(a_deux.valeur(r(Cible::Connexion, "host")), "logon.acore.exemple");
        assert_eq!(a_deux.valeur(r(Cible::Connexion, "username")), "un");
        // Profil sur Cata : « Jouer a deux » reste WotLK (adresse WotLK, pas celle de Cata).
        let mut cata = p.clone();
        cata.choisir_version(Version::Cata);
        cata.poser_de(Version::Cata, r(Cible::Connexion, "host"), "cata.exemple".into());
        let a_deux = cata.projete_a_deux();
        assert_eq!((a_deux.version(), a_deux.valeur(r(Cible::Connexion, "host"))), (Version::Wotlk, "logon.acore.exemple".to_string()));
        assert!(crate::lancement::environnement_du_client(&cata.projete()).keys().all(|k| !deux_joueurs.contains(&k.as_str())));
        // Le mot de passe du joueur 2 ne s'ecrit ni dans le profil ni a l'export ; le reste, si.
        let e = temporaire();
        enregistrer(&e.dossier_des_profils(), &p).unwrap();
        let ecrit = std::fs::read_to_string(e.dossier_des_profils().join("Deux_joueurs.json")).unwrap();
        assert!(!ecrit.contains("secret2") && ecrit.contains("Mage") && ecrit.contains("deux"), "{ecrit}");
        let relu = lister(&e.dossier_des_profils()).remove(0);
        assert_eq!(relu.valeur(r(Cible::Env, "QUEST3D_SESSION2_MDP")), "");
        assert_eq!(relu.valeur(r(Cible::Env, "QUEST3D_MANETTE_JOUEUR2")), "2");
        let export = e.config.join("export.json");
        exporter(&p, &export).unwrap();
        assert!(!std::fs::read_to_string(&export).unwrap().contains("secret2"));
        // `appliquer` n'ecrit rien du joueur 2 dans les fichiers du client.
        appliquer(&p.projete_a_deux(), &e).unwrap();
        for f in [e.cvars(), e.connexion()] {
            let t = std::fs::read_to_string(&f).unwrap();
            assert!(!t.contains("secret2") && !t.contains("Mage"), "{}", f.display());
        }
        let _ = std::fs::remove_dir_all(e.config.parent().unwrap());
    }
}
