//! TSK-1202 : fichiers, environnement et horloge du client, pour le bureau et le navigateur.
//!
//! Sur le bureau, `fs`, `env` et `time` sont `std::fs`, `std::env` et `std::time` (re-exports) : le client
//! classique appelle exactement les memes fonctions. Dans le navigateur (`wasm32`), qui n'a ni systeme de
//! fichiers, ni variables d'environnement, ni horloge `std`, quelques fonctions sont remplacees (un item
//! explicite masque celui du re-export) :
//! - `fs` : un systeme de fichiers en memoire, plus les fichiers du dossier `Data` choisi par le joueur,
//!   declares par la page (`quest3d_fichier_du_navigateur`) et lus par tranches (`quest3dLireTranche`) ;
//! - `env` : variables posees par la page (`quest3d_env`) ou par le client ;
//! - `time` : l'horloge du navigateur (`web-time`, qui est `std::time` sur le bureau).

pub mod time {
    pub use web_time::*;
}

pub mod env {
    pub use std::env::*;

    #[cfg(target_arch = "wasm32")]
    pub use crate::web::env::{current_dir, remove_var, set_var, temp_dir, var, var_os, vars};
}

pub mod fs {
    pub use std::fs::*;

    #[cfg(target_arch = "wasm32")]
    pub use crate::web::fs::{
        copy, create_dir, create_dir_all, exists, metadata, read, read_dir, read_to_string, remove_dir, remove_dir_all, remove_file, rename,
        write, DirEntry, FileType, Metadata, ReadDir,
    };
}

/// Existence d'un chemin par `fs` (le `Path::exists` de `std` rend toujours faux dans le navigateur).
pub trait CheminExt {
    fn existe(&self) -> bool;
    fn est_dossier(&self) -> bool;
    fn est_fichier(&self) -> bool;
}

impl CheminExt for std::path::Path {
    #[cfg(not(target_arch = "wasm32"))]
    fn existe(&self) -> bool {
        self.exists()
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn est_dossier(&self) -> bool {
        self.is_dir()
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn est_fichier(&self) -> bool {
        self.is_file()
    }
    #[cfg(target_arch = "wasm32")]
    fn existe(&self) -> bool {
        fs::metadata(self).is_ok()
    }
    #[cfg(target_arch = "wasm32")]
    fn est_dossier(&self) -> bool {
        fs::metadata(self).is_ok_and(|m| m.is_dir())
    }
    #[cfg(target_arch = "wasm32")]
    fn est_fichier(&self) -> bool {
        fs::metadata(self).is_ok_and(|m| m.is_file())
    }
}

#[cfg(target_arch = "wasm32")]
pub use web::fs::{fichier_du_navigateur, lire_tranche, source_du_navigateur};

#[cfg(any(target_arch = "wasm32", test))]
mod chemins;

#[cfg(target_arch = "wasm32")]
mod web;
