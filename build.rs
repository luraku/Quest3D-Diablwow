//! TSK-798 -- numéro de build : version du Cargo + hash court du commit, suffixé
//! de `*` si l'arbre de travail a des modifications non commitées, plus la date
//! de compilation. Calculé ici, jamais saisi à la main : le texte affiché en bas
//! à droite du jeu et reporté dans le nom des captures vient de `QUEST3D_BUILD`.

use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let sortie = Command::new("git").args(args).output().ok()?;
    sortie.status.success().then(|| String::from_utf8_lossy(&sortie.stdout).trim().to_string())
}

fn main() {
    let hash = git(&["rev-parse", "--short=7", "HEAD"]).unwrap_or_else(|| "sans-git".to_string());
    // Les fichiers suivis seuls comptent : les captures et journaux non suivis
    // ne rendent pas le binaire différent du commit.
    let sale = git(&["status", "--porcelain", "--untracked-files=no", "--", "src", "quest3d-net", "quest3d-lua", "quest3d-gui", "quest3d-mpq", "Cargo.toml", "build.rs"])
        .is_some_and(|s| !s.is_empty());
    let date = Command::new("date")
        .arg("+%Y-%m-%d %H:%M")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    let version = env!("CARGO_PKG_VERSION");
    println!("cargo:rustc-env=QUEST3D_BUILD={version}+{hash}{} ({date})", if sale { "*" } else { "" });
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=quest3d-net/src");
    println!("cargo:rerun-if-changed=quest3d-lua/src");
    println!("cargo:rerun-if-changed=quest3d-gui/src");
    println!("cargo:rerun-if-changed=.git/HEAD");
    println!("cargo:rerun-if-changed=.git/index");
}
