//! Crate `quest3d-gui` (Tier 2) : moteur de layout FrameXML (parseur XML, templates
//! virtuels, solveur d'ancres topologique, arbre de widgets) et pipeline de rendu 2D
//! Bevy. Conforme au découpage acté en TSK-436/DEC-024 -- ne dépend jamais de
//! `quest3d-lua` (TSK-439) : le pont entre les deux est assuré par le binaire
//! consommateur (`Quest3D/src`) via `input::GuiInputEvent`.

pub mod widget;
pub mod layout;
pub mod additif;
pub mod parser;
pub mod render;
pub mod input;
pub mod focus;
pub mod drag;
pub mod plugin;
pub mod ui_scale;

pub use widget::*;
pub use layout::*;
pub use parser::*;
pub use render::*;
pub use input::*;
pub use focus::*;
pub use drag::*;
pub use plugin::*;
pub use ui_scale::*;
