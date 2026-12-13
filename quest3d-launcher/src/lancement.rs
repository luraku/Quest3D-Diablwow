//! TSK-988 : lancement du client, du serveur local, d'un replay ou d'un scenario ; journal des
//! processus ; detection des outils.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::profils::Profil;
use crate::reglages::{pour_la_version, reglage, Cible, Genre, Version, REGLAGES};

/// Ce que l'on lance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Programme {
    Client,
    Serveur,
}

impl Programme {
    pub fn executable(self) -> &'static str {
        match self {
            Programme::Client => "quest3d",
            Programme::Serveur => "quest3d-serveur",
        }
    }
}

/// Cherche l'executable : a cote du launcher, puis `target/release`, puis `target/debug` sous la
/// racine, puis le PATH (nom seul).
pub fn trouver(programme: Programme, racine: &Path) -> PathBuf {
    let nom = if cfg!(windows) { format!("{}.exe", programme.executable()) } else { programme.executable().to_string() };
    let mut candidats = Vec::new();
    if let Ok(moi) = std::env::current_exe() {
        if let Some(d) = moi.parent() {
            candidats.push(d.join(&nom));
        }
    }
    candidats.push(racine.join("target").join("release").join(&nom));
    candidats.push(racine.join("target").join("debug").join(&nom));
    candidats.into_iter().find(|p| p.is_file()).unwrap_or_else(|| PathBuf::from(nom))
}

/// Arguments de ligne de commande du client d'apres le profil.
pub fn arguments_du_client(profil: &Profil) -> Vec<String> {
    let mut args = Vec::new();
    let v = profil.version();
    for r in REGLAGES.iter().filter(|r| r.cible == Cible::Arg && pour_la_version(r, v)) {
        let v = profil.valeur(r);
        match r.genre {
            Genre::Booleen => {
                if v == "1" {
                    args.push(format!("--{}", r.cle));
                }
            }
            _ => {
                if !v.is_empty() {
                    args.push(format!("--{}", r.cle));
                    args.push(v);
                }
            }
        }
    }
    args
}

/// Variables d'environnement du client d'apres le profil (vides : non posees).
pub fn environnement_du_client(profil: &Profil) -> BTreeMap<String, String> {
    REGLAGES
        .iter()
        .filter(|r| r.cible == Cible::Env && (pour_la_version(r, profil.version()) || r.cle == "QUEST3D_PROTOCOLE"))
        .filter_map(|r| {
            let v = profil.valeur(r);
            (!v.is_empty() && v != r.defaut).then(|| (r.cle.to_string(), v))
        })
        .collect()
}

/// TSK-1158 : l'environnement du client, plus le dossier Forever detecte quand le profil n'en
/// donne pas (WotLK seulement, TSK-1288 : Forever complete les MPQ).
pub fn environnement_avec_detection(profil: &Profil, detection: &Detection) -> BTreeMap<String, String> {
    let mut env = environnement_du_client(profil);
    if let (Version::Wotlk, Some(f)) = (profil.version(), &detection.forever) {
        env.entry("QUEST3D_FOREVER".into()).or_insert_with(|| f.to_string_lossy().into_owned());
    }
    // TSK-1288 : le client Cata recoit le dossier detecte (celui qui a `.build.info`), pas une saisie approximative
    // du profil : `.../Whitemane` au lieu de `.../Whitemane/Games` laissait le client sur un ecran gris.
    if let (Version::Cata, Some(c)) = (profil.version(), &detection.client_casc) {
        env.insert("QUEST3D_CASC_CLIENT".into(), c.to_string_lossy().into_owned());
    }
    env
}

/// TSK-1157 : la partie de survie : une partie solo qui ouvre le choix de l'archetype.
pub fn arguments_de_la_survie(profil: &Profil) -> Vec<String> {
    let mut v = arguments_du_solo(profil);
    v.push("--survie".into());
    v
}

/// Arguments du serveur local d'apres le profil.
pub fn arguments_du_serveur(profil: &Profil) -> Vec<String> {
    let mut args = Vec::new();
    for cle in ["zone", "bots", "port-auth", "port-monde", "royaume", "compte", "compte2"] {
        if let Some(r) = reglage(Cible::Serveur, cle) {
            let v = profil.valeur(r);
            if !v.is_empty() {
                // TSK-990 : le second compte est un `--compte` de plus.
                args.push(format!("--{}", if cle == "compte2" { "compte" } else { cle }));
                args.push(v);
            }
        }
    }
    // TSK-1063 : le serveur local lit les sorts du joueur dans le meme client que le jeu.
    let client = profil.valeur(reglage(Cible::Env, "QUEST3D_MPQ_CLIENT").expect("QUEST3D_MPQ_CLIENT"));
    if !client.trim().is_empty() {
        args.push("--client".into());
        args.push(client.trim().to_string());
    }
    args
}

/// TSK-1050 : les options d'une partie solo. Le client heberge le monde (`quest3d --solo`) :
/// zone et joueurs factices viennent des reglages « Partie solo » du profil.
pub fn arguments_du_solo(profil: &Profil) -> Vec<String> {
    let zone = profil.valeur(reglage(Cible::Serveur, "zone").expect("zone"));
    let bots = profil.valeur(reglage(Cible::Serveur, "bots").expect("bots"));
    vec!["--solo".into(), "--solo-zone".into(), zone, "--solo-bots".into(), bots]
}

/// La racine en chemin absolu (le client la recoit dans `BEVY_ASSET_ROOT`).
pub fn racine_absolue(racine: &Path) -> PathBuf {
    let absolue = std::fs::canonicalize(racine).unwrap_or_else(|_| std::env::current_dir().map(|d| d.join(racine)).unwrap_or_else(|_| racine.to_path_buf()));
    // `canonicalize` rend sous Windows un chemin `\\?\C:\...` que certains outils lisent mal.
    let texte = absolue.to_string_lossy();
    match texte.strip_prefix(r"\\?\") {
        Some(reste) if !reste.starts_with("UNC") => PathBuf::from(reste),
        _ => absolue,
    }
}

/// Un processus lance et son journal (lignes de sortie et d'erreur).
pub struct Processus {
    pub programme: Programme,
    enfant: Child,
    pub journal: Arc<Mutex<Vec<String>>>,
    pub depuis: Instant,
}

impl Processus {
    pub fn lancer(programme: Programme, executable: &Path, args: &[String], env: &BTreeMap<String, String>, racine: &Path) -> std::io::Result<Self> {
        let mut cmd = Command::new(executable);
        cmd.args(args).envs(env).current_dir(racine).stdout(Stdio::piped()).stderr(Stdio::piped());
        // Bevy cherche `assets/` sous `BEVY_ASSET_ROOT`, sinon sous `CARGO_MANIFEST_DIR`, sinon a cote
        // de l'executable. Lance par `cargo run -p quest3d-launcher`, le launcher a herite de
        // `CARGO_MANIFEST_DIR` = le dossier de son crate : le client cherchait ses shaders et ses
        // textures d'interface dans `quest3d-launcher/assets` (sol invisible, ancien menu).
        cmd.env_remove("CARGO_MANIFEST_DIR");
        if !env.contains_key("BEVY_ASSET_ROOT") {
            cmd.env("BEVY_ASSET_ROOT", racine_absolue(racine));
        }
        let mut enfant = cmd.spawn()?;
        // Ce qui est passe au processus, pour comparer avec un lancement a la main (secrets masques).
        let variables: Vec<String> = env
            .iter()
            .map(|(k, v)| if k.contains("MDP") || k.contains("PASS") || k.contains("TOKEN") { format!("{k}=***") } else { format!("{k}={v}") })
            .collect();
        let mut entete = vec![format!("> {} {}", executable.display(), arguments_masques(args).join(" ")), format!("  dossier : {}", racine_absolue(racine).display())];
        if !variables.is_empty() {
            entete.push(format!("  env : {}", variables.join(" ")));
        }
        let journal = Arc::new(Mutex::new(entete));
        for flux in [enfant.stdout.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>), enfant.stderr.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>)].into_iter().flatten() {
            let journal = journal.clone();
            std::thread::spawn(move || {
                for ligne in BufReader::new(flux).lines().map_while(Result::ok) {
                    if let Ok(mut j) = journal.lock() {
                        j.push(ligne);
                        if j.len() > 2000 {
                            j.drain(..500);
                        }
                    }
                }
            });
        }
        Ok(Self { programme, enfant, journal, depuis: Instant::now() })
    }

    /// `Some(code)` quand le processus est fini.
    pub fn termine(&mut self) -> Option<i32> {
        self.enfant.try_wait().ok().flatten().map(|s| s.code().unwrap_or(-1))
    }

    pub fn arreter(&mut self) {
        let _ = self.enfant.kill();
        let _ = self.enfant.wait();
    }
}

impl Drop for Processus {
    fn drop(&mut self) {
        if self.termine().is_none() {
            self.arreter();
        }
    }
}

/// Attend qu'un port TCP accepte une connexion (le serveur local annonce ainsi qu'il est pret).
pub fn attendre_le_port(adresse: &str, port: u16, delai: Duration) -> bool {
    let fin = Instant::now() + delai;
    while Instant::now() < fin {
        if std::net::TcpStream::connect_timeout(&format!("{adresse}:{port}").parse().unwrap_or_else(|_| ([127, 0, 0, 1], port).into()), Duration::from_millis(300)).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

/// Arrete et retire les processus d'un programme.
pub fn arreter(processus: &mut Vec<Processus>, programme: Programme) {
    for p in processus.iter_mut().filter(|p| p.programme == programme) {
        p.arreter();
    }
    processus.retain(|p| p.programme != programme);
}

/// Ce que le launcher sait detecter sur la machine.
#[derive(Debug, Clone, Default)]
pub struct Detection {
    pub client_mpq: Option<PathBuf>,
    /// TSK-1288 : client CASC 4.4.x (dossier avec `.build.info`).
    pub client_casc: Option<PathBuf>,
    /// TSK-1158 : dossier `_forever_` d'une installation de WoW Classic (personnages HD).
    pub forever: Option<PathBuf>,
    pub ffmpeg: bool,
    pub piper: bool,
    pub executable_client: PathBuf,
    pub executable_serveur: PathBuf,
}

fn dans_le_path(nom: &str) -> bool {
    Command::new(nom).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok()
}

/// TSK-1158 : un dossier `_forever_` valide : `.flavor.info` et, a cote, `.build.info` et `Data`.
pub fn est_un_dossier_forever(p: &Path) -> bool {
    p.join(".flavor.info").is_file() && p.parent().is_some_and(|i| i.join(".build.info").is_file() && i.join("Data").is_dir())
}

/// TSK-1158 : le dossier `_forever_` : celui du profil, sinon de l'environnement, sinon une
/// installation de WoW a cote du client WotLK (meme dossier de clients) ou aux emplacements
/// habituels du systeme.
pub fn chercher_forever(du_profil: &str, client_mpq: Option<&Path>) -> Option<PathBuf> {
    let mut candidats: Vec<PathBuf> = [du_profil.to_string(), std::env::var("QUEST3D_FOREVER").unwrap_or_default()]
        .into_iter()
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .collect();
    // `.../clients/Wotlk - 3/World of Warcraft HD/Data` : chaque installation voisine de `clients`.
    for dossier in client_mpq.into_iter().flat_map(|d| d.ancestors().skip(1).take(3)) {
        if let Ok(entrees) = std::fs::read_dir(dossier) {
            candidats.extend(entrees.flatten().map(|e| e.path().join("_forever_")));
        }
    }
    candidats.extend(
        ["/Applications/World of Warcraft/_forever_", r"C:\Program Files (x86)\World of Warcraft\_forever_", r"C:\Program Files\World of Warcraft\_forever_"].map(PathBuf::from),
    );
    if let Some(home) = dirs::home_dir() {
        candidats.push(home.join("Games/World of Warcraft/_forever_"));
    }
    candidats.into_iter().find(|p| est_un_dossier_forever(p))
}

pub fn detecter(profil: &Profil, racine: &Path) -> Detection {
    let mpq = profil.valeur(reglage(Cible::Env, "QUEST3D_MPQ_CLIENT").expect("QUEST3D_MPQ_CLIENT"));
    let client_mpq = [mpq.clone(), std::env::var("QUEST3D_MPQ_CLIENT").unwrap_or_default()]
        .into_iter()
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .find(|p| p.join("common.MPQ").is_file() || p.join("common.mpq").is_file() || p.is_dir());
    let casc = profil.valeur(reglage(Cible::Env, "QUEST3D_CASC_CLIENT").expect("QUEST3D_CASC_CLIENT"));
    let client_casc = [casc, std::env::var("QUEST3D_CASC_CLIENT").unwrap_or_default()].into_iter().filter(|p| !p.is_empty()).find_map(|p| dossier_casc(Path::new(&p)));
    let forever = chercher_forever(&profil.valeur(reglage(Cible::Env, "QUEST3D_FOREVER").expect("QUEST3D_FOREVER")), client_mpq.as_deref());
    Detection {
        client_mpq,
        client_casc,
        forever,
        ffmpeg: dans_le_path("ffmpeg"),
        piper: dans_le_path("piper"),
        executable_client: trouver(Programme::Client, racine),
        executable_serveur: trouver(Programme::Serveur, racine),
    }
}

/// TSK-1288 : le dossier d'un client CASC (celui qui porte `.build.info`) : le dossier donne, ou l'un de ses
/// sous-dossiers directs (le lanceur Whitemane range le client dans `Games/`).
pub fn dossier_casc(p: &Path) -> Option<PathBuf> {
    if p.join(".build.info").is_file() {
        return Some(p.to_path_buf());
    }
    std::fs::read_dir(p).ok()?.flatten().map(|e| e.path()).find(|d| d.join(".build.info").is_file())
}

/// TSK-1288 : pourquoi le lancement d'une version est impossible (client absent), sinon `None`.
pub fn raison_d_indisponibilite(v: Version, d: &Detection) -> Option<&'static str> {
    match v {
        Version::Wotlk if d.client_mpq.is_none() => Some("Dossier Data du client WotLK introuvable (onglet Donnees du client)"),
        Version::Cata if d.client_casc.is_none() => Some("Client Cataclysm Classic (dossier CASC avec .build.info) introuvable (onglet Donnees du client)"),
        _ => None,
    }
}

/// TSK-991 etape 10 : pourquoi « Jouer a deux » n'est pas possible (WotLK seulement) : client WotLK
/// absent, compte ou mot de passe du joueur 2 manquant, ou meme compte que le joueur 1 (AzerothCore
/// et le serveur local refusent un compte deux fois).
pub fn raison_d_indisponibilite_a_deux(profil: &Profil, d: &Detection) -> Option<String> {
    if let Some(r) = raison_d_indisponibilite(Version::Wotlk, d) {
        return Some(r.to_string());
    }
    let valeur = |cible, cle| profil.valeur(reglage(cible, cle).expect(cle)).trim().to_string();
    let compte_2 = valeur(Cible::Env, "QUEST3D_SESSION2_COMPTE");
    let compte_1 = profil.valeur_de(Version::Wotlk, reglage(Cible::Connexion, "username").expect("username"));
    if compte_2.is_empty() {
        Some("Compte du joueur 2 a saisir (onglet Compte, Deux joueurs)".into())
    } else if profil.valeur(reglage(Cible::Env, "QUEST3D_SESSION2_MDP").expect("QUEST3D_SESSION2_MDP")).is_empty() {
        Some("Mot de passe du joueur 2 a saisir (jamais enregistre : a ressaisir a chaque ouverture du launcher)".into())
    } else if compte_1.trim().eq_ignore_ascii_case(&compte_2) {
        Some("Le joueur 2 doit avoir un autre compte que le joueur 1".into())
    } else {
        None
    }
}

/// TSK-991 etape 4 bis : la ligne de commande telle qu'elle s'ecrit au journal, la valeur de
/// `--compte` (`nom:motdepasse` du serveur local) masquee.
pub fn arguments_masques(args: &[String]) -> Vec<String> {
    let mut sortie = Vec::with_capacity(args.len());
    let mut masquer = false;
    for a in args {
        if masquer {
            sortie.push(a.split_once(':').map_or_else(|| "***".to_string(), |(nom, _)| format!("{nom}:***")));
        } else {
            sortie.push(a.clone());
        }
        masquer = a == "--compte";
    }
    sortie
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-991 etapes 4 bis et 10 : « Jouer a deux » demande le client WotLK et deux comptes
    /// differents ; le journal ne montre aucun mot de passe.
    #[test]
    fn tsk991_jouer_a_deux_demande_deux_comptes_et_le_journal_masque_les_mots_de_passe() {
        let d = Detection { client_mpq: Some(PathBuf::from("/wotlk/Data")), ..Default::default() };
        let r = |c, k| reglage(c, k).unwrap();
        let mut p = Profil::nouveau("deux");
        assert!(raison_d_indisponibilite_a_deux(&p, &Detection::default()).unwrap().contains("WotLK"));
        assert!(raison_d_indisponibilite_a_deux(&p, &d).unwrap().contains("Compte du joueur 2"));
        p.poser(r(Cible::Env, "QUEST3D_SESSION2_COMPTE"), "Un".into());
        assert!(raison_d_indisponibilite_a_deux(&p, &d).unwrap().contains("Mot de passe"));
        p.poser(r(Cible::Env, "QUEST3D_SESSION2_MDP"), "x".into());
        p.poser_de(Version::Wotlk, r(Cible::Connexion, "username"), "un".into());
        assert!(raison_d_indisponibilite_a_deux(&p, &d).unwrap().contains("autre compte"));
        p.poser(r(Cible::Env, "QUEST3D_SESSION2_COMPTE"), "deux".into());
        assert_eq!(raison_d_indisponibilite_a_deux(&p, &d), None);
        let args: Vec<String> = ["--zone", "elwynn", "--compte", "un:secret", "--compte", "deux:autre", "--compte", "seul"].iter().map(|s| s.to_string()).collect();
        let masques = arguments_masques(&args).join(" ");
        assert_eq!(masques, "--zone elwynn --compte un:*** --compte deux:*** --compte ***");
        let mut srv = Profil::nouveau("s");
        srv.poser(r(Cible::Serveur, "compte2"), "deux:autre".into());
        assert!(!arguments_masques(&arguments_du_serveur(&srv)).join(" ").contains("autre"));
    }

    /// TSK-1157 C06 : la carte « Mode survie » lance la partie solo du profil avec `--survie`.
    #[test]
    fn la_survie_lance_le_solo_avec_le_mode_survie() {
        let p = Profil::nouveau("t");
        let solo = arguments_du_solo(&p);
        let survie = arguments_de_la_survie(&p);
        assert_eq!(&survie[..solo.len()], solo.as_slice());
        assert_eq!(survie.last().map(String::as_str), Some("--survie"));
        assert_eq!(survie.iter().filter(|a| *a == "--survie").count(), 1);
        assert!(survie.windows(2).any(|a| a[0] == "--solo-zone" && !a[1].is_empty()), "{survie:?}");
    }

    /// TSK-1288 C03 : chaque lancement n'emporte que sa version ; une version sans client ne se lance pas.
    #[test]
    fn tsk1288_un_lancement_n_emporte_rien_de_l_autre_version() {
        let mut p = Profil::nouveau("t");
        for (cle, v) in [("QUEST3D_MPQ_CLIENT", "/wotlk/Data"), ("QUEST3D_FOREVER", "/f"), ("QUEST3D_CASC_CLIENT", "/cata"), ("QUEST3D_CASC_MODE", "seul"), ("QUEST3D_REST_PORT", "8082"), ("QUEST3D_PROFIL_SYSTEMES", "1")] {
            p.poser(reglage(Cible::Env, cle).unwrap(), v.into());
        }
        p.poser(reglage(Cible::Arg, "data-source").unwrap(), "bake".into());
        let d = Detection { forever: Some(PathBuf::from("/forever")), ..Default::default() };
        p.choisir_version(Version::Wotlk);
        let w = p.projete();
        let env = environnement_avec_detection(&w, &d);
        assert!(env.keys().all(|k| !k.starts_with("QUEST3D_CASC") && k != "QUEST3D_REST_PORT"), "{env:?}");
        assert_eq!((env["QUEST3D_PROTOCOLE"].as_str(), env["QUEST3D_MPQ_CLIENT"].as_str(), env["QUEST3D_FOREVER"].as_str()), ("3.3.5", "/wotlk/Data", "/f"));
        assert!(arguments_du_client(&w).windows(2).any(|a| a == ["--data-source", "bake"]));
        p.choisir_version(Version::Cata);
        let c = p.projete();
        let env = environnement_avec_detection(&c, &d);
        for cle in ["QUEST3D_MPQ_CLIENT", "QUEST3D_FOREVER", "QUEST3D_TACT_KEYS"] {
            assert!(!env.contains_key(cle), "{cle} dans un lancement Cata");
        }
        assert_eq!((env["QUEST3D_PROTOCOLE"].as_str(), env["QUEST3D_CASC_CLIENT"].as_str(), env["QUEST3D_REST_PORT"].as_str(), env["QUEST3D_PROFIL_SYSTEMES"].as_str()), ("4.4.2", "/cata", "8082", "1"));
        let args = arguments_du_client(&c);
        assert!(!args.iter().any(|a| a == "--data-source" || a == "--profile"), "{args:?}");
        // Version non configuree : lancement refuse, avec la raison.
        let vide = Detection::default();
        assert!(raison_d_indisponibilite(Version::Wotlk, &vide).is_some() && raison_d_indisponibilite(Version::Cata, &vide).is_some());
        let pret = Detection { client_mpq: Some("/w".into()), client_casc: Some("/c".into()), ..Default::default() };
        assert!(Version::TOUTES.iter().all(|v| raison_d_indisponibilite(*v, &pret).is_none()));
        // Le dossier detecte l'emporte sur la saisie du profil.
        assert_eq!(environnement_avec_detection(&c, &pret)["QUEST3D_CASC_CLIENT"], "/c");
        // Un dossier parent (`Whitemane/` pour `Whitemane/Games/`) est accepte.
        let racine = std::env::temp_dir().join(format!("q3d-casc-{}", std::process::id()));
        std::fs::create_dir_all(racine.join("Games")).unwrap();
        std::fs::write(racine.join("Games/.build.info"), "x").unwrap();
        assert_eq!(dossier_casc(&racine), Some(racine.join("Games")));
        assert_eq!(dossier_casc(&racine.join("Games")), Some(racine.join("Games")));
        assert_eq!(dossier_casc(Path::new("/inexistant")), None);
        let _ = std::fs::remove_dir_all(&racine);
    }

    #[test]
    fn les_arguments_et_l_environnement_suivent_le_profil() {
        let mut p = Profil::nouveau("t");
        // TSK-1031 : le decor d avant-jeu fait partie des options par defaut.
        assert_eq!(arguments_du_client(&p), vec!["--decor-avant-jeu", "origine", "--profile", "wotlk-stock"]);
        p.poser(reglage(Cible::Arg, "hidden-window").unwrap(), "1".into());
        p.poser(reglage(Cible::Arg, "replay").unwrap(), "/tmp/x.q3p".into());
        p.poser(reglage(Cible::Arg, "data-source").unwrap(), "bake".into());
        let args = arguments_du_client(&p);
        assert!(args.contains(&"--hidden-window".to_string()));
        assert!(args.windows(2).any(|w| w == ["--replay", "/tmp/x.q3p"]));
        assert!(args.windows(2).any(|w| w == ["--data-source", "bake"]));
        assert!(environnement_du_client(&p).is_empty(), "rien de pose : rien d'exporte");
        p.poser(reglage(Cible::Env, "QUEST3D_MPQ_CLIENT").unwrap(), "/data".into());
        p.poser(reglage(Cible::Env, "QUEST3D_PROFIL_SYSTEMES").unwrap(), "1".into());
        let env = environnement_du_client(&p);
        assert_eq!(env.get("QUEST3D_MPQ_CLIENT").map(String::as_str), Some("/data"));
        assert_eq!(env.get("QUEST3D_PROFIL_SYSTEMES").map(String::as_str), Some("1"));
        p.poser(reglage(Cible::Serveur, "bots").unwrap(), "8".into());
        let serveur = arguments_du_serveur(&p);
        assert!(serveur.windows(2).any(|w| w == ["--zone", "elwynn"]) && serveur.windows(2).any(|w| w == ["--bots", "8"]));
    }

    #[test]
    fn tsk1050_le_solo_lance_le_client_avec_zone_et_bots() {
        let mut p = Profil::nouveau("t");
        assert_eq!(arguments_du_solo(&p), ["--solo", "--solo-zone", "elwynn", "--solo-bots", "4"]);
        p.poser(reglage(Cible::Serveur, "zone").unwrap(), "durotar".into());
        p.poser(reglage(Cible::Serveur, "bots").unwrap(), "0".into());
        assert_eq!(arguments_du_solo(&p), ["--solo", "--solo-zone", "durotar", "--solo-bots", "0"]);
    }

    #[test]
    fn un_processus_est_journalise_et_arrete() {
        let programme = if cfg!(windows) { return } else { "sh" };
        let mut p = Processus::lancer(Programme::Serveur, Path::new(programme), &["-c".into(), "echo bonjour; sleep 5".into()], &BTreeMap::new(), Path::new(".")).unwrap();
        std::thread::sleep(Duration::from_millis(400));
        assert!(p.journal.lock().unwrap().iter().any(|l| l == "bonjour"));
        assert!(p.termine().is_none());
        p.arreter();
        assert!(p.termine().is_some());
        assert!(!attendre_le_port("127.0.0.1", 1, Duration::from_millis(300)));
    }
}

#[cfg(test)]
mod racine_du_client {
    use super::*;

    #[test]
    fn la_racine_passee_au_client_est_absolue() {
        let r = racine_absolue(Path::new("."));
        assert!(r.is_absolute(), "{}", r.display());
        assert!(!r.to_string_lossy().starts_with(r"\\?\"));
    }

    /// TSK-1404 : la case « Mode QA » et le manifeste partent au client, en WotLK comme en Cata ; decochee, rien.
    #[test]
    fn le_mode_qa_part_au_client_dans_les_deux_versions() {
        for version in ["3.3.5", "4.4.2"] {
            let mut p = Profil::default();
            p.poser(reglage(Cible::Env, "QUEST3D_PROTOCOLE").unwrap(), version.into());
            assert!(!environnement_du_client(&p).contains_key("QUEST3D_QA"), "decoche par defaut ({version})");
            p.poser(reglage(Cible::Env, "QUEST3D_QA").unwrap(), "1".into());
            p.poser(reglage(Cible::Env, "QUEST3D_QA_MANIFEST").unwrap(), "/qa/manifeste-cata.json".into());
            let env = environnement_du_client(&p);
            assert_eq!(env.get("QUEST3D_QA").map(String::as_str), Some("1"), "{version}");
            assert_eq!(env.get("QUEST3D_QA_MANIFEST").map(String::as_str), Some("/qa/manifeste-cata.json"), "{version}");
        }
    }
}