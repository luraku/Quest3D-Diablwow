//! TSK-1009 -- `quest3d-assets` : produit les assets derives du client depuis ses MPQ.
//!
//! ```text
//! quest3d-assets --client <Data> --profil wotlk-stock|wotlk-hd [--sortie assets]
//!                [--etapes ui,polices,modeles,vfx,amorces|toutes] [--forcer] [--constater]
//!                [--retouches <dossier>] [--comparer <assets de reference>]
//!                [--capturer-retouches <assets de reference> [--avec-compiles]] [--world-db <base.sqlite>]...
//! quest3d-assets --diagnostic [--profil P] [--sortie assets] [--client <Data>]
//! ```
//!
//! `--constater` n'ecrit rien d'autre que `generated.json` : il enregistre ce qui est deja sur le
//! disque (assets copies depuis une autre machine). `--retouches` (ou `QUEST3D_RETOUCHES`) rejoue les
//! correctifs `<dossier>/<profil>/<chemin>.patch` apres la compilation de l'interface.
//! `--comparer` ecrit `assets/ui/comparaison-<profil>.txt` ; `--capturer-retouches` ecrit dans le
//! dossier `--retouches` les correctifs qui menent du pack produit au pack de reference : les
//! retouches manuelles (`.lua`/`.toc`) et les fichiers absents d'ici ; `--avec-compiles` y ajoute les
//! `.xml.lua` differents (gros si la reference vient du compilateur Python).

use std::path::PathBuf;
use std::process::ExitCode;

use quest3d_assets::etapes::lire_les_etapes;
use quest3d_assets::execution::{comparer_l_interface, retouches_par_defaut};
use quest3d_assets::interface::{capturer_les_retouches, dossier_du_pack};
use quest3d_assets::{detecter_le_client, diagnostiquer, executer, Demande, Etape, PROFILS};

struct Options {
    client: Option<PathBuf>,
    profil: String,
    sortie: PathBuf,
    etapes: Vec<Etape>,
    forcer: bool,
    constater: bool,
    diagnostic: bool,
    retouches: Option<PathBuf>,
    comparer: Option<PathBuf>,
    capturer: Option<PathBuf>,
    avec_compiles: bool,
    bases_du_monde: Vec<PathBuf>,
}

const USAGE: &str = "usage : quest3d-assets --client <Data> --profil wotlk-stock|wotlk-hd [--sortie assets] [--etapes ui,polices,modeles,vfx,amorces|toutes] [--forcer] [--constater]\n                      [--retouches <dossier>] [--comparer <assets de reference>] [--capturer-retouches <assets de reference> [--avec-compiles]] [--world-db <base.sqlite>]...\n        quest3d-assets --diagnostic [--profil P] [--sortie assets] [--client <Data>]";

fn lire_les_options() -> Result<Options, String> {
    let args: Vec<String> = quest3d_plateforme::env::args().skip(1).collect();
    let mut o = Options {
        client: quest3d_plateforme::env::var_os("QUEST3D_MPQ_CLIENT").map(PathBuf::from),
        profil: "wotlk-stock".into(),
        sortie: PathBuf::from("assets"),
        etapes: Etape::TOUTES.to_vec(),
        forcer: false,
        constater: false,
        diagnostic: false,
        retouches: retouches_par_defaut(),
        comparer: None,
        capturer: None,
        avec_compiles: false,
        bases_du_monde: Vec::new(),
    };
    let mut i = 0;
    let valeur = |i: &mut usize, nom: &str| -> Result<String, String> {
        *i += 1;
        args.get(*i).cloned().ok_or_else(|| format!("{nom} attend une valeur"))
    };
    while i < args.len() {
        match args[i].as_str() {
            "--client" => o.client = Some(PathBuf::from(valeur(&mut i, "--client")?)),
            "--profil" | "--profile" => o.profil = valeur(&mut i, "--profil")?,
            "--sortie" => o.sortie = PathBuf::from(valeur(&mut i, "--sortie")?),
            "--etapes" => o.etapes = lire_les_etapes(&valeur(&mut i, "--etapes")?)?,
            "--forcer" => o.forcer = true,
            "--constater" => o.constater = true,
            "--diagnostic" => o.diagnostic = true,
            "--retouches" => o.retouches = Some(PathBuf::from(valeur(&mut i, "--retouches")?)),
            "--comparer" => o.comparer = Some(PathBuf::from(valeur(&mut i, "--comparer")?)),
            "--avec-compiles" => o.avec_compiles = true,
            "--world-db" => o.bases_du_monde.push(PathBuf::from(valeur(&mut i, "--world-db")?)),
            "--capturer-retouches" => o.capturer = Some(PathBuf::from(valeur(&mut i, "--capturer-retouches")?)),
            "-h" | "--help" | "--aide" => return Err(USAGE.into()),
            autre => return Err(format!("option inconnue : {autre}\n{USAGE}")),
        }
        i += 1;
    }
    if !PROFILS.contains(&o.profil.as_str()) {
        return Err(format!("profil inconnu : {} ({})", o.profil, PROFILS.join(", ")));
    }
    if o.capturer.is_some() && o.retouches.is_none() {
        return Err("--capturer-retouches demande --retouches <dossier> (ou QUEST3D_RETOUCHES) : ou ecrire les correctifs".into());
    }
    Ok(o)
}

fn main() -> ExitCode {
    let o = match lire_les_options() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    if o.diagnostic {
        let empreinte = o.client.as_ref().and_then(|c| detecter_le_client(c).ok()).map(|c| c.empreinte);
        let d = diagnostiquer(&o.sortie, &o.profil, empreinte.as_deref());
        println!("{}", d.message(&o.profil));
        return if d.est_complet() { ExitCode::SUCCESS } else { ExitCode::from(1) };
    }
    let Some(client) = o.client.clone() else {
        eprintln!("--client <dossier Data> manquant (ou QUEST3D_MPQ_CLIENT)\n{USAGE}");
        return ExitCode::from(2);
    };
    // Capturer les retouches suppose un pack produit sans elles : on ne les rejoue pas cette fois.
    let retouches = if o.capturer.is_some() { None } else { o.retouches.clone() };
    let demande = Demande { client, profil: o.profil.clone(), sortie: o.sortie.clone(), etapes: o.etapes.clone(), forcer: o.forcer || o.capturer.is_some(), constater: o.constater, retouches, bases_du_monde: o.bases_du_monde.clone() };
    let bilan = match executer(&demande, &mut |ligne| println!("{ligne}")) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    if let Some(reference) = &o.comparer {
        match comparer_l_interface(&o.sortie, reference, &o.profil) {
            Ok(r) => println!("comparaison : {r}"),
            Err(e) => eprintln!("comparaison : {e}"),
        }
    }
    if let (Some(reference), Some(dossier)) = (&o.capturer, &o.retouches) {
        let cible = dossier.join(&o.profil);
        match capturer_les_retouches(&dossier_du_pack(&o.sortie, &o.profil), &dossier_du_pack(reference, &o.profil), &cible, o.avec_compiles) {
            Ok(n) => println!("retouches : {n} correctif(s) ecrit(s) sous {} ; relancer sans --capturer-retouches pour les rejouer", cible.display()),
            Err(e) => {
                eprintln!("retouches : {e}");
                return ExitCode::from(1);
            }
        }
    }
    if bilan.reussi() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
