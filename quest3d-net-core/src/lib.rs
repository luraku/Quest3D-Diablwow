//! TSK-1003 -- socle commun des protocoles de Quest3D : `packet` (le paquet aligne a l'octet du 3.3.5,
//! extrait de `quest3d-net` qui le reexporte), `bits` (lecteur et ecrivain de bits du protocole
//! moderne, semantique `ByteBuffer` de TrinityCore), `guid128` (GUID de 128 bits et son empaquetage),
//! `genre_de_guid` (les `HighGuid`, generes). Aucun opcode ici : chaque protocole a son crate.

pub mod bits;
pub mod genre_de_guid;
pub mod guid128;
pub mod packet;
