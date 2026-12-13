//! Crate `quest3d-formats` -- decodeurs des formats de fichiers de World of Warcraft.
//! TSK-1425 : separe de `quest3d-mpq` (qui ne garde que l'archive MPQ). Aucun decodeur ne connait le
//! conteneur : il recoit des octets, lus dans les MPQ (`quest3d-mpq`) ou le CASC (`quest3d-casc`).

pub mod dds;
pub mod db2;
pub mod dbd;
pub mod adt;
pub mod adt_water;
pub mod blp;
pub mod dbc;
pub mod light;
pub mod m2;
pub mod m2_camera;
pub mod wmo;
pub mod wmo_liquid;
