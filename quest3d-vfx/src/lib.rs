//! Crate Bevy Plugin centralisant les effets visuels de sorts et de combat WoW 3.3.5a
//! Conforme à DEC-022 / TSK-415.

pub mod datasets;
pub mod color_ext;
pub mod particles;
pub mod hanabi_effects;
/// TSK-1322 : meteo sur le GPU.
pub mod meteo;
pub mod hanabi_from_m2;
pub mod projectiles;
pub mod ground_aoe;
pub mod fct;
pub mod auras;
pub mod lightning;
pub mod art_recipes;
pub mod spell_visual;
pub mod plugin;

pub use color_ext::*;
pub use particles::*;
pub use hanabi_effects::*;
pub use hanabi_from_m2::*;
pub use projectiles::*;
pub use ground_aoe::*;
pub use fct::*;
pub use auras::*;
pub use lightning::*;
pub use art_recipes::*;
pub use spell_visual::*;
pub use plugin::*;

