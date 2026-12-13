//! TSK-930 -- `framexml_compiler` : compile un fichier FrameXML/GlueXML, ou tout un dossier
//! `Interface/`, en Lua pour le moteur de Quest3D.
//!
//! ```text
//! framexml_compiler Fichier.xml [Sortie.xml.lua]
//! framexml_compiler --dossier <Interface extrait> <assets/ui/compiled_lua/<profil>/Interface> [--copier-lua]
//! ```
//! Le second mode produit un pack `compiled_lua` complet (les `.lua` et `.toc` copies a cote
//! des `.xml.lua`) depuis une extraction du client, sans script Python.

use std::path::Path;

fn main() {
    let args: Vec<String> = quest3d_plateforme::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "--aide" || a == "--help") {
        eprintln!("usage : framexml_compiler Fichier.xml [Sortie.xml.lua]\n        framexml_compiler --dossier <entree> <sortie> [--copier-lua]");
        std::process::exit(2);
    }
    if args[0] == "--dossier" {
        let (Some(entree), Some(sortie)) = (args.get(1), args.get(2)) else {
            eprintln!("--dossier attend <entree> <sortie>");
            std::process::exit(2);
        };
        let copier = args.iter().any(|a| a == "--copier-lua");
        let (compiles, erreurs) = quest3d_lua::framexml::compiler_le_dossier(Path::new(entree), Path::new(sortie), copier);
        println!("{compiles} fichier(s) compile(s) dans {sortie}");
        for e in &erreurs {
            eprintln!("erreur : {e}");
        }
        if !erreurs.is_empty() {
            std::process::exit(1);
        }
        return;
    }
    let sortie = args.get(1).map(Path::new);
    match quest3d_lua::framexml::compiler_le_fichier(Path::new(&args[0]), sortie) {
        Ok(c) => println!("{}", c.display()),
        Err(e) => {
            eprintln!("erreur : {e}");
            std::process::exit(1);
        }
    }
}
