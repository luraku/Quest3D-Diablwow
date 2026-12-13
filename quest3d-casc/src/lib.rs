//! Lecture de stockage CASC local (installation WoW déjà présente sur
//! disque). Portage minimal inspiré de `cascette-rs` (Apache-2.0/MIT, lu en
//! référence, pas ajouté en dépendance — cf. DEC-016).
//!
//! Pipeline : `.build.info` -> encoding (CKey->EKey) -> root (chemin/FileDataID
//! -> CKey) -> `.idx` locaux (EKey -> archive+offset) -> `data.NNN` (BLTE) ->
//! contenu décompressé.

pub mod blte;
pub mod build_info;
#[cfg(not(target_arch = "wasm32"))]
pub mod cdn;
pub mod encoding;
pub mod idx;
pub mod jenkins;
pub mod listfile;
pub mod root;
pub mod storage;

#[cfg(not(target_arch = "wasm32"))]
pub use cdn::CascRemoteStorage;
pub use storage::{CascError, CascOpenOptions, CascStorage};
