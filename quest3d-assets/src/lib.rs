//! TSK-1009 -- generateur des assets que Quest3D derive du client WoW 3.3.5a : interface compilee en
//! Lua, polices, modeles de l'avatar et des armes, effets de sorts, amorces. Rien de tout cela n'est
//! dans git (materiau Blizzard) : chaque machine le produit depuis ses propres MPQ, par
//! `quest3d-assets --client <Data> --profil wotlk-stock|wotlk-hd`.
//!
//! Etape 1 du ticket : la commande, la detection du client, le journal des etapes, le fichier
//! `assets/generated.json` et son diagnostic (lu par le client au demarrage) ; `--constater`
//! enregistre des assets deja presents (copies depuis une autre machine) sans rien produire.
//! Etape 2 : l'interface (`interface`), avec les retouches rejouees et la comparaison a un pack de
//! reference. Etape 3 : les polices (`polices`). Etape 4 : DEC-011 levee, les modeles
//! jouables sont verifies en M2 natif (`modeles`) au lieu d'etre convertis en GLB. `execution` est partage par la commande et l'onglet GenAssets du launcher (TSK-1010).

pub mod amorces;
pub mod client;
pub mod etapes;
pub mod execution;
pub mod generation;
pub mod interface;
pub mod modeles;
pub mod polices;
pub mod textures;
pub mod vfx;

pub use client::{detecter_le_client, ClientDetecte};
pub use etapes::{Etape, PROFILS};
pub use execution::{executer, Bilan, Demande};
pub use generation::{diagnostiquer, Diagnostic, Generation, FICHIER_DE_GENERATION};

/// Version du generateur, ecrite dans `generated.json` : une sortie produite par une version plus
/// ancienne d'une etape est perimee quand cette etape change de format.
pub const VERSION_DU_GENERATEUR: &str = env!("CARGO_PKG_VERSION");
