// Client réseau AzerothCore/Turtle -- voir docs/QUEST3D_NETWORK_PLAN.md
// (quest-manager) pour le découpage en tickets QN-0..QN-9.

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub mod auth;
/// TSK-1003 : `packet` est dans `quest3d-net-core`, partage avec le protocole moderne.
pub use quest3d_net_core::packet;
pub mod world;
/// TSK-1202 : adresse du relais WebSocket du navigateur.
pub mod relais_web;
/// TSK-1451 : references differentielles (production sur optim, verification sur diablwow).
#[cfg(test)]
mod references_tsk1451;

#[cfg(target_arch = "wasm32")]
pub mod wasm_api;
#[cfg(target_arch = "wasm32")]
pub mod wasm_transport;
