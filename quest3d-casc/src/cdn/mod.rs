//! Module CDN / TACT / NGDP pour le streaming d'assets WoW distants.

pub mod client;
pub mod index;
pub mod storage;

pub use client::{CdnDownloader, CdnError, CdnHostInfo, TactClient, VersionInfo};
pub use index::{CdnArchiveIndex, CdnIndexError, CdnIndexLocation};
pub use storage::CascRemoteStorage;
