//! TSK-1450 lot 7 : le parcours « Installation » du launcher (WotLK 3.3.5a seul).
//!
//! Chaque etape implemente `Etape` : son nom, les outils qu'elle demande (detectes), ses reglages
//! (ranges dans le profil sous leur cle) et ses actions, chacune une suite de commandes lancees sur un
//! fil (`Execution`), sortie et code remontes a l'interface. La liste des etapes est `etapes()` : y
//! ajouter une structure suffit pour une nouvelle etape (autre plateforme, autre version du jeu).
//! Rien ne touche le telephone ni le reseau sans un clic sur l'action correspondante.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use crate::profils::Profil;
use crate::reglages::Genre;

/// Ou sont les dumps du monde dans le depot public d'AzerothCore (branche master).
pub const DEPOT_ACORE: &str = "https://raw.githubusercontent.com/azerothcore/azerothcore-wotlk/master/data/sql/base/db_world";
/// L'APK produite par `scripts/android/build.sh`.
pub const APK: &str = "android/app/build/outputs/apk/release/app-release.apk";
/// Les bases produites, dans `tests_data/acore` (poussees telles quelles par `pousser.sh`).
pub const BASES: [&str; 3] = ["elwynn.sqlite", "durotar.sqlite", "monde_complet.sqlite"];

// ---------------------------------------------------------------------------------------------
// Outillage

/// Comment un outil se detecte.
pub enum Sonde {
    /// La premiere ligne de commande qui reussit (alternatives : `python3`, puis `python`).
    Commande(&'static [&'static [&'static str]]),
    /// Un dossier : la variable d'environnement, sinon le repli sous le dossier personnel (vide : aucun).
    Dossier { variable: &'static str, repli: &'static str },
}

pub struct Outil {
    pub nom: &'static str,
    pub sonde: Sonde,
    /// Ou le trouver quand il manque.
    pub lien: &'static str,
}

pub const RUST: &str = "Rust (cargo)";
pub const CARGO_NDK: &str = "cargo-ndk";
pub const SDK_ANDROID: &str = "Android SDK";
pub const NDK: &str = "Android NDK";
pub const ADB: &str = "adb";
pub const PYTHON: &str = "Python 3";
pub const CURL: &str = "curl";
pub const VULKAN: &str = "Vulkan SDK";
pub const DLSS: &str = "DLSS SDK";

pub const OUTILS: &[Outil] = &[
    Outil { nom: RUST, sonde: Sonde::Commande(&[&["cargo", "--version"]]), lien: "https://rustup.rs" },
    Outil { nom: CARGO_NDK, sonde: Sonde::Commande(&[&["cargo", "ndk", "--version"]]), lien: "https://github.com/bbqsrc/cargo-ndk (cargo install cargo-ndk ; rustup target add aarch64-linux-android)" },
    // Les replis sont ceux de scripts/android/build.sh (SDK d'Android Studio sous macOS).
    Outil { nom: SDK_ANDROID, sonde: Sonde::Dossier { variable: "ANDROID_HOME", repli: "Library/Android/sdk" }, lien: "https://developer.android.com/studio" },
    Outil { nom: NDK, sonde: Sonde::Dossier { variable: "ANDROID_NDK_HOME", repli: "Library/Android/sdk/ndk" }, lien: "https://developer.android.com/ndk/downloads" },
    Outil { nom: ADB, sonde: Sonde::Commande(&[&["adb", "version"]]), lien: "https://developer.android.com/tools/releases/platform-tools" },
    Outil { nom: PYTHON, sonde: Sonde::Commande(&[&["python3", "--version"], &["python", "--version"]]), lien: "https://www.python.org/downloads/" },
    Outil { nom: CURL, sonde: Sonde::Commande(&[&["curl", "--version"]]), lien: "https://curl.se/download.html" },
    Outil { nom: VULKAN, sonde: Sonde::Dossier { variable: "VULKAN_SDK", repli: "" }, lien: "https://vulkan.lunarg.com/sdk/home" },
    Outil { nom: DLSS, sonde: Sonde::Dossier { variable: "DLSS_SDK", repli: "" }, lien: "https://github.com/NVIDIA/DLSS (SDK telecharge chez NVIDIA)" },
];

/// Ce que la machine repond ; simule dans les tests.
pub trait Environnement {
    fn variable(&self, nom: &str) -> Option<String>;
    fn dossier(&self, p: &Path) -> bool;
    fn maison(&self) -> Option<PathBuf>;
    /// La premiere ligne de sortie d'une commande qui reussit.
    fn repond(&self, argv: &[&str]) -> Option<String>;
}

pub struct Systeme;

impl Environnement for Systeme {
    fn variable(&self, nom: &str) -> Option<String> {
        std::env::var(nom).ok().filter(|v| !v.trim().is_empty())
    }
    fn dossier(&self, p: &Path) -> bool {
        p.is_dir()
    }
    fn maison(&self) -> Option<PathBuf> {
        dirs::home_dir()
    }
    fn repond(&self, argv: &[&str]) -> Option<String> {
        let sortie = Command::new(argv[0]).args(&argv[1..]).stdin(Stdio::null()).output().ok().filter(|s| s.status.success())?;
        let texte = if sortie.stdout.is_empty() { sortie.stderr } else { sortie.stdout };
        Some(String::from_utf8_lossy(&texte).lines().next().unwrap_or("").trim().to_string())
    }
}

/// Outil -> ce qui l'a trouve (programme et version, ou dossier) ; absent : `None`.
pub type Outils = BTreeMap<&'static str, Option<Trouve>>;

#[derive(Debug, Clone, PartialEq)]
pub struct Trouve {
    /// Le programme a lancer (`python3` ou `python`) ou le dossier.
    pub chemin: String,
    pub detail: String,
}

pub fn detecter_outils(env: &dyn Environnement) -> Outils {
    OUTILS
        .iter()
        .map(|o| {
            let trouve = match &o.sonde {
                Sonde::Commande(alternatives) => alternatives.iter().find_map(|argv| env.repond(argv).map(|d| Trouve { chemin: argv[0].to_string(), detail: d })),
                Sonde::Dossier { variable, repli } => env
                    .variable(variable)
                    .map(PathBuf::from)
                    .filter(|p| env.dossier(p))
                    .or_else(|| env.maison().map(|m| m.join(repli)).filter(|p| !repli.is_empty() && env.dossier(p)))
                    .map(|p| Trouve { chemin: p.to_string_lossy().into_owned(), detail: String::new() }),
            };
            (o.nom, trouve)
        })
        .collect()
}

pub fn outil(nom: &str) -> &'static Outil {
    OUTILS.iter().find(|o| o.nom == nom).expect("outil declare")
}

// ---------------------------------------------------------------------------------------------
// Etapes

/// Un reglage d'etape, range dans le profil sous `cle` (les cles `installation:*` sont propres a ce
/// parcours ; une cle de `REGLAGES`, comme `env:QUEST3D_MPQ_CLIENT`, est partagee avec les onglets).
pub struct ReglageEtape {
    pub cle: &'static str,
    pub libelle: &'static str,
    pub genre: Genre,
    pub defaut: &'static str,
}

/// Une commande, telle qu'elle sera lancee.
#[derive(Debug, Clone, PartialEq)]
pub struct Commande {
    pub programme: String,
    pub args: Vec<String>,
    pub dossier: PathBuf,
}

impl Commande {
    fn new(programme: &str, args: &[&str], dossier: &Path) -> Self {
        Self { programme: programme.to_string(), args: args.iter().map(|a| a.to_string()).collect(), dossier: dossier.to_path_buf() }
    }

    pub fn ligne(&self) -> String {
        std::iter::once(&self.programme).chain(&self.args).map(|a| if a.contains(' ') { format!("\"{a}\"") } else { a.clone() }).collect::<Vec<_>>().join(" ")
    }
}

/// Une action d'etape : un bouton, une suite de commandes.
pub struct Action {
    pub id: &'static str,
    pub libelle: &'static str,
    pub commandes: Vec<Commande>,
    /// Touche le telephone (adb) ou le reseau : signale a cote du bouton.
    pub telephone: bool,
    pub reseau: bool,
    /// `Err(raison)` : bouton desactive.
    pub pret: Result<(), String>,
}

/// Ce que les etapes lisent.
pub struct Contexte<'a> {
    pub racine: &'a Path,
    pub config: &'a Path,
    pub profil: &'a Profil,
    pub outils: &'a Outils,
    /// Client WotLK detecte par le launcher (`lancement::detecter`) quand le profil n'en donne pas.
    pub client_detecte: Option<&'a Path>,
    pub forever_detecte: Option<&'a Path>,
    /// Place libre du telephone (octets), une fois mesuree.
    pub place_libre: Option<u64>,
}

impl Contexte<'_> {
    pub fn valeur(&self, r: &ReglageEtape) -> String {
        self.profil.valeurs.get(r.cle).cloned().unwrap_or_else(|| r.defaut.to_string())
    }

    fn par_cle(&self, etape: &dyn Etape, cle: &str) -> String {
        etape.reglages().iter().find(|r| r.cle == cle).map(|r| self.valeur(r)).unwrap_or_default()
    }

    fn programme(&self, outil: &str, defaut: &str) -> String {
        self.outils.get(outil).cloned().flatten().map(|t| t.chemin).unwrap_or_else(|| defaut.to_string())
    }

    /// Les outils absents parmi `noms`, en raison de bouton desactive.
    pub fn manquants(&self, noms: &[&str]) -> Result<(), String> {
        let absents: Vec<&str> = noms.iter().copied().filter(|n| !matches!(self.outils.get(n), Some(Some(_)))).collect();
        if absents.is_empty() { Ok(()) } else { Err(format!("manque : {}", absents.join(", "))) }
    }

    /// Le dossier `Data` du client : celui du profil, sinon celui que le launcher a detecte.
    pub fn data(&self) -> Option<PathBuf> {
        Some(self.par_cle(&Client, CLE_DATA)).filter(|d| !d.trim().is_empty()).map(PathBuf::from).or_else(|| self.client_detecte.map(Path::to_path_buf))
    }

    pub fn forever(&self) -> Option<PathBuf> {
        Some(self.par_cle(&Client, CLE_FOREVER)).filter(|d| !d.trim().is_empty()).map(PathBuf::from).or_else(|| self.forever_detecte.map(Path::to_path_buf))
    }

    /// Ou les dumps sont telecharges : hors du depot et hors de `tests_data/acore` (que `pousser.sh` pousse).
    pub fn dossier_telechargement(&self) -> PathBuf {
        self.config.join("azerothcore").join("db_world")
    }

    /// Le dossier des `.sql` : celui du reglage (un clone d'AzerothCore ou son `db_world`), sinon le telechargement.
    pub fn source_sql(&self) -> PathBuf {
        let choisi = self.par_cle(&Bases, CLE_SQL);
        if choisi.trim().is_empty() {
            return self.dossier_telechargement();
        }
        let p = PathBuf::from(choisi.trim());
        let dans_le_clone = p.join("data/sql/base/db_world");
        if dans_le_clone.is_dir() { dans_le_clone } else { p }
    }
}

pub trait Etape {
    fn nom(&self) -> &'static str;
    fn optionnelle(&self) -> bool {
        false
    }
    /// Les outils dont elle a besoin (noms de `OUTILS`), affiches avec leur etat.
    fn prerequis(&self) -> &'static [&'static str] {
        &[]
    }
    fn reglages(&self) -> &'static [ReglageEtape] {
        &[]
    }
    /// Lignes d'information (tailles, adresses, rappels).
    fn informations(&self, _ctx: &Contexte) -> Vec<String> {
        Vec::new()
    }
    fn actions(&self, _ctx: &Contexte) -> Vec<Action> {
        Vec::new()
    }
}

/// Les etapes, dans l'ordre du parcours : le seul endroit ou les declarer.
pub fn etapes() -> Vec<Box<dyn Etape>> {
    vec![Box::new(Outillage), Box::new(Client), Box::new(Bases), Box::new(Apk), Box::new(RtxDlss)]
}

/// 1. Ce qui manque sur la machine.
pub struct Outillage;

impl Etape for Outillage {
    fn nom(&self) -> &'static str {
        "Outillage"
    }
    fn prerequis(&self) -> &'static [&'static str] {
        &[RUST, CARGO_NDK, SDK_ANDROID, NDK, ADB, PYTHON, CURL, VULKAN, DLSS]
    }
    fn informations(&self, _ctx: &Contexte) -> Vec<String> {
        vec!["Vulkan SDK et DLSS SDK ne servent qu'a la variante RTX/DLSS (etape 5).".into()]
    }
}

/// 2. Le client WotLK 3.3.5a et sa variante d'assets.
pub struct Client;
const CLE_DATA: &str = "env:QUEST3D_MPQ_CLIENT";
const CLE_FOREVER: &str = "env:QUEST3D_FOREVER";
const CLE_VARIANTE: &str = "installation:variante";
const CLE_SQL: &str = "installation:source_sql";
const CLE_POUSSER_DATA: &str = "installation:pousser_data";

impl Etape for Client {
    fn nom(&self) -> &'static str {
        "Client WotLK 3.3.5a"
    }
    fn reglages(&self) -> &'static [ReglageEtape] {
        &[
            ReglageEtape { cle: CLE_DATA, libelle: "Dossier Data du client", genre: Genre::Dossier, defaut: "" },
            ReglageEtape { cle: CLE_VARIANTE, libelle: "Variante d'assets", genre: Genre::Choix(&["normale", "hd"]), defaut: "normale" },
            ReglageEtape { cle: CLE_FOREVER, libelle: "Dossier _forever_ (HD, si present)", genre: Genre::Dossier, defaut: "" },
        ]
    }
    fn informations(&self, ctx: &Contexte) -> Vec<String> {
        let mut lignes = Vec::new();
        match ctx.data() {
            Some(d) => {
                lignes.push(format!("Data : {}", d.display()));
                lignes.push(format!("A transferer sur le telephone (archives MPQ et enUS) : {}", lisible(taille_du_client(&d))));
            }
            None => lignes.push("Aucun dossier Data : le choisir ci-dessus.".into()),
        }
        if ctx.par_cle(self, CLE_VARIANTE) == "hd" {
            match ctx.forever() {
                Some(f) => lignes.push(format!("Forever : {} ({}) : lu par le client du PC ; pousser.sh ne le transfere pas.", f.display(), lisible(taille(&f)))),
                None => lignes.push("Forever introuvable : les patchs HD du dossier Data restent seuls.".into()),
            }
        }
        lignes
    }
}

/// 3. Les bases SQLite du solo et de la survie.
pub struct Bases;

impl Etape for Bases {
    fn nom(&self) -> &'static str {
        "Bases SQLite (AzerothCore)"
    }
    fn prerequis(&self) -> &'static [&'static str] {
        &[PYTHON, CURL]
    }
    fn reglages(&self) -> &'static [ReglageEtape] {
        &[ReglageEtape { cle: CLE_SQL, libelle: "Clone d'AzerothCore ou dossier db_world (vide : telechargement)", genre: Genre::Dossier, defaut: "" }]
    }
    fn informations(&self, ctx: &Contexte) -> Vec<String> {
        vec![
            format!("Dumps lus dans : {} ({} fichier(s) .sql)", ctx.source_sql().display(), nombre_de_sql(&ctx.source_sql())),
            format!("Telechargement (sur clic seulement) : {DEPOT_ACORE}/<table>.sql, les tables lues par scripts/importer_acore.py, vers {}", ctx.dossier_telechargement().display()),
            format!("Bases produites dans tests_data/acore : {}", BASES.join(", ")),
        ]
    }
    fn actions(&self, ctx: &Contexte) -> Vec<Action> {
        let tables = tables_de_l_importeur(ctx.racine);
        let dest = ctx.dossier_telechargement();
        let mut curl = vec!["-fL".to_string(), "--create-dirs".to_string()];
        for t in &tables {
            curl.extend([String::from("-o"), dest.join(format!("{t}.sql")).to_string_lossy().into_owned(), format!("{DEPOT_ACORE}/{t}.sql")]);
        }
        let telecharger = Action {
            id: "telecharger",
            libelle: "Telecharger les dumps",
            commandes: vec![Commande { programme: ctx.programme(CURL, "curl"), args: curl, dossier: ctx.racine.to_path_buf() }],
            telephone: false,
            reseau: true,
            pret: ctx.manquants(&[CURL]).and(if tables.is_empty() { Err("scripts/importer_acore.py introuvable".into()) } else { Ok(()) }),
        };
        let python = ctx.programme(PYTHON, "python3");
        let source = ctx.source_sql().to_string_lossy().into_owned();
        let sortie = |b: &str| format!("tests_data/acore/{b}");
        let script = "scripts/importer_acore.py";
        let mut commandes = vec![
            Commande::new(&python, &[script, "--source", &source, "--zone-nom", "elwynn", "--sortie", &sortie(BASES[0])], ctx.racine),
            Commande::new(&python, &[script, "--source", &source, "--zone-nom", "durotar", "--sortie", &sortie(BASES[1])], ctx.racine),
            Commande::new(&python, &[script, "--source", &source, "--sortie", &sortie(BASES[2])], ctx.racine),
        ];
        commandes.extend(BASES.iter().map(|b| Commande::new(&python, &[script, "--indexer", &sortie(b)], ctx.racine)));
        let construire = Action {
            id: "importer",
            libelle: "Construire et indexer les bases",
            commandes,
            telephone: false,
            reseau: false,
            pret: ctx.manquants(&[PYTHON]).and(if nombre_de_sql(&ctx.source_sql()) == 0 { Err("aucun dump .sql".into()) } else { Ok(()) }),
        };
        vec![telecharger, construire]
    }
}

/// 4. L'APK : compilation, installation, donnees.
pub struct Apk;

impl Etape for Apk {
    fn nom(&self) -> &'static str {
        "APK Android"
    }
    fn prerequis(&self) -> &'static [&'static str] {
        &[RUST, CARGO_NDK, SDK_ANDROID, NDK, ADB]
    }
    fn reglages(&self) -> &'static [ReglageEtape] {
        &[ReglageEtape { cle: CLE_POUSSER_DATA, libelle: "Pousser aussi le dossier Data du client (une fois)", genre: Genre::Booleen, defaut: "1" }]
    }
    fn informations(&self, ctx: &Contexte) -> Vec<String> {
        let besoin = taille_a_pousser(ctx.racine, self.data_a_pousser(ctx).as_deref());
        vec![
            format!("APK : {} ({})", APK, if ctx.racine.join(APK).is_file() { "construite" } else { "pas encore construite" }),
            format!("Place necessaire sur le telephone : {}", lisible(besoin)),
            match ctx.place_libre {
                Some(l) => format!("Place libre sur le telephone : {}{}", lisible(l), if l < besoin { " : insuffisante" } else { "" }),
                None => "Place libre sur le telephone : a mesurer (bouton ci-dessous)".into(),
            },
            "pousser.sh reinstalle l'APK, autorise l'acces aux fichiers, puis pousse assets/, tests_data/acore et Data/.".into(),
        ]
    }
    fn actions(&self, ctx: &Contexte) -> Vec<Action> {
        let adb = ctx.programme(ADB, "adb");
        let mut pousser = vec!["scripts/android/pousser.sh".to_string()];
        if let Some(d) = self.data_a_pousser(ctx) {
            pousser.extend(["--data".to_string(), d.to_string_lossy().into_owned()]);
        }
        let besoin = taille_a_pousser(ctx.racine, self.data_a_pousser(ctx).as_deref());
        let place = match ctx.place_libre {
            None => Err("mesurer d'abord la place libre".to_string()),
            Some(l) if l < besoin => Err(format!("place insuffisante ({} libres, {} necessaires)", lisible(l), lisible(besoin))),
            Some(_) => Ok(()),
        };
        let apk = if ctx.racine.join(APK).is_file() { Ok(()) } else { Err("APK pas encore construite".to_string()) };
        vec![
            Action {
                id: "compiler",
                libelle: "Compiler l'APK",
                commandes: vec![Commande::new("bash", &["scripts/android/build.sh"], ctx.racine)],
                telephone: false,
                reseau: false,
                pret: ctx.manquants(&[RUST, CARGO_NDK, SDK_ANDROID, NDK]),
            },
            Action { id: "installer", libelle: "Installer l'APK", commandes: vec![Commande::new(&adb, &["install", "-r", APK], ctx.racine)], telephone: true, reseau: false, pret: ctx.manquants(&[ADB]).and(apk.clone()) },
            Action { id: "df", libelle: "Mesurer la place libre", commandes: vec![Commande::new(&adb, &["shell", "df", "-k", "/sdcard"], ctx.racine)], telephone: true, reseau: false, pret: ctx.manquants(&[ADB]) },
            Action {
                id: "pousser",
                libelle: "Pousser les donnees",
                commandes: vec![Commande { programme: "bash".into(), args: pousser, dossier: ctx.racine.to_path_buf() }],
                telephone: true,
                reseau: false,
                pret: ctx.manquants(&[ADB]).and(apk).and(place),
            },
        ]
    }
}

impl Apk {
    fn data_a_pousser(&self, ctx: &Contexte) -> Option<PathBuf> {
        (ctx.par_cle(self, CLE_POUSSER_DATA) == "1").then(|| ctx.data()).flatten()
    }
}

/// 5. Variante RTX/DLSS (PC NVIDIA, optionnelle).
pub struct RtxDlss;

impl Etape for RtxDlss {
    fn nom(&self) -> &'static str {
        "RTX / DLSS (PC NVIDIA)"
    }
    fn optionnelle(&self) -> bool {
        true
    }
    fn prerequis(&self) -> &'static [&'static str] {
        &[RUST, VULKAN, DLSS]
    }
    fn informations(&self, _ctx: &Contexte) -> Vec<String> {
        vec!["nvngx_dlss.dll vient du SDK DLSS de NVIDIA, a telecharger soi-meme : Quest3D ne la redistribue jamais.".into()]
    }
    fn actions(&self, ctx: &Contexte) -> Vec<Action> {
        vec![Action {
            id: "dlss",
            libelle: "Construire quest3d avec DLSS",
            commandes: vec![Commande::new(&ctx.programme(RUST, "cargo"), &["build", "--release", "--bin", "quest3d", "--features", "dlss"], ctx.racine)],
            telephone: false,
            reseau: false,
            pret: ctx.manquants(&[RUST, VULKAN, DLSS]),
        }]
    }
}

// ---------------------------------------------------------------------------------------------
// Tailles et lectures

pub fn taille(p: &Path) -> u64 {
    match std::fs::metadata(p) {
        Ok(m) if m.is_dir() => std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| taille(&e.path())).sum(),
        Ok(m) => m.len(),
        Err(_) => 0,
    }
}

/// Ce que `pousser.sh --data` transfere du client : les `*.MPQ` du dossier et `enUS/`.
pub fn taille_du_client(data: &Path) -> u64 {
    std::fs::read_dir(data)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| (p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("mpq"))) || p.file_name().is_some_and(|n| n == "enUS"))
        .map(|p| taille(&p))
        .sum()
}

/// Ce que pousse `pousser.sh` : `assets/`, `tests_data/acore` et, avec `--data`, le client.
pub fn taille_a_pousser(racine: &Path, data: Option<&Path>) -> u64 {
    taille(&racine.join("assets")) + taille(&racine.join("tests_data/acore")) + data.map(taille_du_client).unwrap_or(0)
}

/// La place disponible (octets) d'une sortie de `df -k` : colonne « Available » de la derniere ligne.
pub fn place_libre_df(lignes: &[String]) -> Option<u64> {
    lignes.iter().rev().find_map(|l| l.split_whitespace().nth(3)?.parse::<u64>().ok()).map(|k| k * 1024)
}

pub fn lisible(octets: u64) -> String {
    let go = octets as f64 / (1u64 << 30) as f64;
    if go >= 1.0 { format!("{go:.1} Go") } else { format!("{:.0} Mo", octets as f64 / (1u64 << 20) as f64) }
}

fn nombre_de_sql(dossier: &Path) -> usize {
    std::fs::read_dir(dossier).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "sql")).count()
}

/// Les tables lues par `scripts/importer_acore.py` (sa liste `TABLES`), relues du script pour ne pas la recopier.
pub fn tables_de_l_importeur(racine: &Path) -> Vec<String> {
    let texte = std::fs::read_to_string(racine.join("scripts/importer_acore.py")).unwrap_or_default();
    let Some(debut) = texte.find("TABLES = [") else { return Vec::new() };
    let bloc = &texte[debut..];
    let bloc = &bloc[..bloc.find(']').unwrap_or(bloc.len())];
    bloc.lines().map(|l| l.split('#').next().unwrap_or("")).flat_map(|l| l.split('"').skip(1).step_by(2).map(str::to_string).collect::<Vec<_>>()).collect()
}

// ---------------------------------------------------------------------------------------------
// Execution

/// Une action en cours ou finie : son journal et son code de sortie.
pub struct Execution {
    pub action: &'static str,
    pub journal: Arc<Mutex<Vec<String>>>,
    fil: Option<JoinHandle<i32>>,
    /// Code de la derniere commande lancee (0 : tout a reussi), une fois fini.
    pub code: Option<i32>,
}

impl Execution {
    /// Lance les commandes l'une apres l'autre sur un fil ; s'arrete a la premiere qui echoue.
    pub fn lancer(action: &'static str, commandes: Vec<Commande>) -> Self {
        let journal: Arc<Mutex<Vec<String>>> = Arc::default();
        let j = journal.clone();
        let fil = std::thread::spawn(move || {
            let ecrire = |l: String| {
                if let Ok(mut j) = j.lock() {
                    j.push(l);
                    if j.len() > 4000 {
                        j.drain(..1000);
                    }
                }
            };
            for c in commandes {
                ecrire(format!("> {}", c.ligne()));
                let code = executer(&c, &ecrire);
                ecrire(format!("code de sortie : {code}"));
                if code != 0 {
                    return code;
                }
            }
            0
        });
        Self { action, journal, fil: Some(fil), code: None }
    }

    pub fn en_cours(&self) -> bool {
        self.fil.as_ref().is_some_and(|f| !f.is_finished())
    }

    /// Vrai quand l'action vient de finir (son code est alors pose).
    pub fn relever(&mut self) -> bool {
        if !self.fil.as_ref().is_some_and(|f| f.is_finished()) {
            return false;
        }
        self.code = Some(self.fil.take().expect("fil").join().unwrap_or(-1));
        true
    }

    pub fn lignes(&self) -> Vec<String> {
        self.journal.lock().map(|j| j.clone()).unwrap_or_default()
    }
}

fn executer(c: &Commande, ecrire: &dyn Fn(String)) -> i32 {
    let mut enfant = match Command::new(&c.programme).args(&c.args).current_dir(&c.dossier).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() {
        Ok(e) => e,
        Err(e) => {
            ecrire(format!("{} non lance : {e}", c.programme));
            return -1;
        }
    };
    let (envoi, reception) = std::sync::mpsc::channel::<String>();
    let fils: Vec<_> = [enfant.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>), enfant.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>)]
        .into_iter()
        .flatten()
        .map(|flux| {
            let envoi = envoi.clone();
            std::thread::spawn(move || BufReader::new(flux).lines().map_while(Result::ok).for_each(|l| drop(envoi.send(l))))
        })
        .collect();
    drop(envoi);
    reception.iter().for_each(ecrire);
    fils.into_iter().for_each(|f| drop(f.join()));
    enfant.wait().map(|s| s.code().unwrap_or(-1)).unwrap_or(-1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reglages::{cle_de_profil, reglage, Cible};

    #[derive(Default)]
    struct Simule {
        variables: BTreeMap<&'static str, &'static str>,
        dossiers: Vec<PathBuf>,
        commandes: BTreeMap<String, &'static str>,
    }

    impl Environnement for Simule {
        fn variable(&self, nom: &str) -> Option<String> {
            self.variables.get(nom).map(|v| v.to_string())
        }
        fn dossier(&self, p: &Path) -> bool {
            self.dossiers.iter().any(|d| d == p)
        }
        fn maison(&self) -> Option<PathBuf> {
            Some(PathBuf::from("/maison"))
        }
        fn repond(&self, argv: &[&str]) -> Option<String> {
            self.commandes.get(&argv.join(" ")).map(|s| s.to_string())
        }
    }

    fn temporaire(nom: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("quest3d-installation-{nom}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn ctx<'a>(racine: &'a Path, profil: &'a Profil, outils: &'a Outils) -> Contexte<'a> {
        Contexte { racine, config: Path::new("/config/quest3d"), profil, outils, client_detecte: None, forever_detecte: None, place_libre: None }
    }

    fn tous_presents() -> Outils {
        let chemin = |n| match n {
            PYTHON => "python",
            RUST => "cargo",
            ADB => "adb",
            CURL => "curl",
            _ => "/dossier",
        };
        OUTILS.iter().map(|o| (o.nom, Some(Trouve { chemin: chemin(o.nom).into(), detail: String::new() }))).collect()
    }

    /// Detection : commandes (avec repli `python`), variables, replis de build.sh sous le dossier personnel.
    #[test]
    fn la_detection_lit_un_environnement_simule() {
        let mut env = Simule::default();
        env.commandes.insert("cargo --version".into(), "cargo 1.92.0");
        env.commandes.insert("python --version".into(), "Python 3.12.1");
        env.variables.insert("VULKAN_SDK", "/vulkan");
        env.variables.insert("DLSS_SDK", "/absent");
        env.dossiers = vec![PathBuf::from("/vulkan"), PathBuf::from("/maison/Library/Android/sdk")];
        let o = detecter_outils(&env);
        assert_eq!(o.len(), OUTILS.len());
        assert_eq!(o[RUST], Some(Trouve { chemin: "cargo".into(), detail: "cargo 1.92.0".into() }));
        assert_eq!(o[PYTHON].as_ref().unwrap().chemin, "python");
        assert_eq!(o[SDK_ANDROID].as_ref().unwrap().chemin, "/maison/Library/Android/sdk");
        assert_eq!(o[VULKAN].as_ref().unwrap().chemin, "/vulkan");
        for absent in [CARGO_NDK, NDK, ADB, CURL, DLSS] {
            assert_eq!(o[absent], None, "{absent}");
        }
        let profil = Profil::nouveau("t");
        let c = ctx(Path::new("/r"), &profil, &o);
        assert_eq!(c.manquants(&[RUST, ADB, DLSS]), Err("manque : adb, DLSS SDK".into()));
        assert!(OUTILS.iter().all(|o| o.lien.starts_with("https://")));
    }

    /// La liste des etapes, leurs prerequis et leurs reglages sont coherents.
    #[test]
    fn les_etapes_sont_declarees_une_fois() {
        let e = etapes();
        let noms: Vec<&str> = e.iter().map(|e| e.nom()).collect();
        assert_eq!(noms, ["Outillage", "Client WotLK 3.3.5a", "Bases SQLite (AzerothCore)", "APK Android", "RTX / DLSS (PC NVIDIA)"]);
        assert_eq!(e.iter().filter(|e| e.optionnelle()).count(), 1);
        let mut cles: Vec<&str> = e.iter().flat_map(|e| e.reglages().iter().map(|r| r.cle)).collect();
        let n = cles.len();
        cles.sort();
        cles.dedup();
        assert_eq!(cles.len(), n, "cles en double");
        for cle in cles {
            assert!(cle.starts_with("installation:") || crate::reglages::REGLAGES.iter().any(|r| cle_de_profil(r) == cle), "{cle}");
        }
        assert_eq!(CLE_DATA, cle_de_profil(reglage(Cible::Env, "QUEST3D_MPQ_CLIENT").unwrap()));
        assert_eq!(CLE_FOREVER, cle_de_profil(reglage(Cible::Env, "QUEST3D_FOREVER").unwrap()));
        assert!(e.iter().flat_map(|e| e.prerequis()).all(|n| OUTILS.iter().any(|o| o.nom == *n)));
    }

    /// Les commandes de chaque etape, argument par argument.
    #[test]
    fn les_commandes_des_etapes() {
        let racine = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
        let outils = tous_presents();
        let mut profil = Profil::nouveau("t");
        profil.valeurs.insert(CLE_DATA.into(), "/wow/Data".into());
        let mut c = ctx(&racine, &profil, &outils);
        let ligne = |a: &Action| a.commandes.iter().map(|c| c.ligne()).collect::<Vec<_>>();

        // Bases : source par defaut = le telechargement ; les tables viennent de l'importeur.
        let tables = tables_de_l_importeur(&racine);
        assert!(tables.len() >= 20 && tables.contains(&"creature_template".to_string()) && tables.contains(&"creature_template_spell".to_string()), "{tables:?}");
        let b = Bases.actions(&c);
        let curl = &b[0].commandes[0];
        assert!(b[0].reseau && !b[0].telephone);
        assert_eq!(curl.args[..2], ["-fL", "--create-dirs"]);
        assert_eq!(curl.args.len(), 2 + 3 * tables.len());
        assert_eq!(curl.args[2..5], ["-o".to_string(), "/config/quest3d/azerothcore/db_world/creature.sql".into(), format!("{DEPOT_ACORE}/creature.sql")]);
        assert_eq!(DEPOT_ACORE, "https://raw.githubusercontent.com/azerothcore/azerothcore-wotlk/master/data/sql/base/db_world");
        let s = "/config/quest3d/azerothcore/db_world";
        assert_eq!(
            ligne(&b[1]),
            [
                format!("python scripts/importer_acore.py --source {s} --zone-nom elwynn --sortie tests_data/acore/elwynn.sqlite"),
                format!("python scripts/importer_acore.py --source {s} --zone-nom durotar --sortie tests_data/acore/durotar.sqlite"),
                format!("python scripts/importer_acore.py --source {s} --sortie tests_data/acore/monde_complet.sqlite"),
                "python scripts/importer_acore.py --indexer tests_data/acore/elwynn.sqlite".into(),
                "python scripts/importer_acore.py --indexer tests_data/acore/durotar.sqlite".into(),
                "python scripts/importer_acore.py --indexer tests_data/acore/monde_complet.sqlite".into(),
            ]
        );
        assert!(b[1].pret.is_err(), "pas de dump telecharge");

        // APK : rien ne touche le telephone avant la mesure de la place libre.
        let a = Apk.actions(&c);
        assert_eq!(a.iter().map(|a| a.id).collect::<Vec<_>>(), ["compiler", "installer", "df", "pousser"]);
        assert_eq!(ligne(&a[0]), ["bash scripts/android/build.sh"]);
        assert_eq!(ligne(&a[1]), [format!("adb install -r {APK}")]);
        assert_eq!(ligne(&a[2]), ["adb shell df -k /sdcard"]);
        assert_eq!(ligne(&a[3]), ["bash scripts/android/pousser.sh --data /wow/Data"]);
        assert!(a[1..].iter().all(|a| a.telephone) && !a[0].telephone);
        assert_eq!(a[3].pret, if racine.join(APK).is_file() { Err("mesurer d'abord la place libre".into()) } else { Err("APK pas encore construite".into()) });
        c.place_libre = Some(u64::MAX);
        let mut sans_data = profil.clone();
        sans_data.valeurs.insert(CLE_POUSSER_DATA.into(), "0".into());
        let c2 = Contexte { profil: &sans_data, ..c };
        assert_eq!(ligne(&Apk.actions(&c2)[3]), ["bash scripts/android/pousser.sh"]);

        // RTX/DLSS.
        let d = RtxDlss.actions(&c2);
        assert_eq!(ligne(&d[0]), ["cargo build --release --bin quest3d --features dlss"]);
        assert!(RtxDlss.informations(&c2)[0].contains("nvngx_dlss.dll"));
    }

    /// Un clone d'AzerothCore designe par sa racine : les dumps sont pris dans data/sql/base/db_world.
    #[test]
    fn un_clone_local_donne_ses_dumps() {
        let clone = temporaire("clone");
        let db = clone.join("data/sql/base/db_world");
        std::fs::create_dir_all(&db).unwrap();
        std::fs::write(db.join("creature.sql"), "--").unwrap();
        let outils = tous_presents();
        let mut profil = Profil::nouveau("t");
        profil.valeurs.insert(CLE_SQL.into(), clone.to_string_lossy().into_owned());
        let c = ctx(&clone, &profil, &outils);
        assert_eq!(c.source_sql(), db);
        assert_eq!(Bases.actions(&c)[1].pret, Ok(()));
        let _ = std::fs::remove_dir_all(clone);
    }

    /// Tailles : ce que pousse pousser.sh (assets, bases, MPQ et enUS du client), place libre de `df -k`.
    #[test]
    fn les_tailles_a_pousser_et_la_place_libre() {
        let r = temporaire("tailles");
        let ecrire = |p: &str, n: usize| {
            let f = r.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, vec![0u8; n]).unwrap();
        };
        ecrire("assets/ui/a.png", 100);
        ecrire("tests_data/acore/elwynn.sqlite", 20);
        ecrire("Data/common.MPQ", 1000);
        ecrire("Data/patch-4.mpq", 300);
        ecrire("Data/enUS/locale-enUS.MPQ", 50);
        ecrire("Data/enGB/locale-enGB.MPQ", 7000);
        ecrire("Data/Cache/x.wdb", 9000);
        assert_eq!(taille_du_client(&r.join("Data")), 1350);
        assert_eq!(taille_a_pousser(&r, None), 120);
        assert_eq!(taille_a_pousser(&r, Some(&r.join("Data"))), 1470);
        let df: Vec<String> = ["Filesystem     1K-blocks     Used Available Use% Mounted on", "/dev/fuse      231000000 81000000 150000000  36% /storage/emulated", ""].map(String::from).to_vec();
        assert_eq!(place_libre_df(&df), Some(150_000_000 * 1024));
        assert_eq!(place_libre_df(&["error: no devices/emulators found".into()]), None);
        assert_eq!(lisible(3 << 30), "3.0 Go");
        assert_eq!(lisible(5 << 20), "5 Mo");

        // La poussee se bloque si la place manque.
        let outils = tous_presents();
        let mut profil = Profil::nouveau("t");
        profil.valeurs.insert(CLE_DATA.into(), r.join("Data").to_string_lossy().into_owned());
        let mut c = ctx(&r, &profil, &outils);
        ecrire(APK, 1);
        c.place_libre = Some(1000);
        assert!(Apk.actions(&c)[3].pret.as_ref().unwrap_err().starts_with("place insuffisante"));
        c.place_libre = Some(2000);
        assert_eq!(Apk.actions(&c)[3].pret, Ok(()));
        let _ = std::fs::remove_dir_all(r);
    }

    /// Les reglages du parcours vivent dans le profil, sont enregistres et ne partent pas au client.
    #[test]
    fn les_reglages_se_gardent_dans_le_profil() {
        let d = temporaire("profils");
        let mut p = Profil::nouveau("installation");
        p.valeurs.insert(CLE_VARIANTE.into(), "hd".into());
        p.valeurs.insert(CLE_SQL.into(), "/acore".into());
        p.valeurs.insert(CLE_POUSSER_DATA.into(), "0".into());
        crate::profils::enregistrer(&d, &p).unwrap();
        let relu = crate::profils::lister(&d).into_iter().next().unwrap();
        assert_eq!(relu, p);
        assert!(!p.projete().valeurs.keys().any(|k| k.starts_with("installation:")));
        let outils = tous_presents();
        let c = ctx(&d, &relu, &outils);
        assert_eq!(c.valeur(&Bases.reglages()[0]), "/acore");
        assert_eq!(c.valeur(&Apk.reglages()[0]), "0");
        assert!(Client.informations(&c).iter().any(|l| l.contains("Forever")));
        let _ = std::fs::remove_dir_all(d);
    }

    /// L'execution remonte sortie et code ; un programme absent finit en echec sans bloquer.
    #[test]
    fn une_commande_absente_finit_en_echec() {
        let mut e = Execution::lancer("t", vec![Commande::new("quest3d-programme-absent", &["x"], Path::new("."))]);
        while !e.relever() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(e.code, Some(-1));
        let l = e.lignes();
        assert_eq!(l[0], "> quest3d-programme-absent x");
        assert!(l[1].contains("non lance"));
    }
}
