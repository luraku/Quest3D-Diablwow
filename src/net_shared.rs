//! Types partages par `net_movement` (qui les alimente) et `net_entities`
//! (qui les lit).
//!
//! TSK-599 : ces deux modules s'importaient mutuellement -- seul cycle du
//! graphe de dependances. Le cycle portait sur des **types**, pas sur des
//! appels de fonction : les rares mentions croisees de systemes n'etaient que
//! des commentaires. Les sortir ici suffit a le rompre, sans deplacer une
//! seule ligne de logique.

use bevy::prelude::*;
use std::sync::Mutex;

use quest3d_net::world::{self, WorldCommand, WorldHandle};

/// Poignée vers le monde connecté, si une connexion a été établie depuis
/// l'écran de connexion (`connection.rs`). `Mutex` uniquement pour
/// satisfaire `Resource` (`Receiver` n'est pas `Sync`), lu/écrit
/// exclusivement depuis le thread principal Bevy.
#[derive(Resource, Default)]
pub struct WorldConnection {
    pub handle: Mutex<Option<WorldHandle>>,
}

impl WorldConnection {
    pub fn send(&self, command: WorldCommand) {
        if let Ok(guard) = self.handle.lock() {
            if let Some(ref handle) = *guard {
                let _ = handle.commands_tx.send(command);
            }
        }
    }
}

/// TSK-085 (diagnostic) : dernière position monde (serveur, pas scène Bevy)
/// du joueur local envoyée par `send_movement_system` -- permet à
/// `net_entities::apply_object_updates_system` de logger la distance
/// joueur/entité à chaque spawn, pour vérifier si les entités "invisibles"
/// spawnent vraiment à proximité ou beaucoup plus loin qu'attendu.
#[derive(Resource, Default)]
pub struct PlayerWorldPos(pub Option<Vec3>);
#[derive(Default, PartialEq)]
pub enum WorldStatus {
    #[default]
    Idle,
    Connecting,
    /// Liste de personnages reçue (`WorldEvent::Characters`) -- en attente
    /// du clic sur l'écran de connexion (`connection.rs`) qui enverra
    /// `WorldCommand::SelectCharacter` pour terminer le login.
    SelectingCharacter(Vec<world::CharacterSummary>),
    InWorld {
        player_guid: u64,
        map_id: u32,
    },
    ConnectFailed(String),
    Disconnected(String),
}

#[derive(Resource, Default)]
pub struct WorldStatusRes(pub WorldStatus);
/// GUID serveur du personnage joueur connecté
#[derive(Resource, Default, Clone, Copy, Debug)]
pub struct LocalPlayerGuid(pub u64);

#[cfg(test)]
mod tests {
    /// TSK-599 -- `net_entities` ne doit plus dependre de `net_movement` en
    /// code. Le sens inverse reste, et c'est voulu : `net_movement` alimente
    /// les files que `net_entities` consomme.
    ///
    /// La mesure porte sur le texte des sources parce que la propriete
    /// verifiee *est* une propriete du texte : un graphe d'importation. Les
    /// mentions en commentaire sont exclues, elles ne creent aucune
    /// dependance.
    #[test]
    fn net_entities_n_importe_plus_net_movement() {
        let source = include_str!("net_entities.rs");
        let fautifs: Vec<&str> = source
            .lines()
            .map(str::trim)
            .filter(|l| !l.starts_with("//"))
            .filter(|l| l.contains("net_movement::"))
            .collect();
        assert!(fautifs.is_empty(), "importations croisees restantes : {fautifs:?}");
    }
}
