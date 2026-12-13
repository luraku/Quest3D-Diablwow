//! TSK-429 / TSK-430 -- Gestion du positionnement et verrouillage des fenêtres d'interface.
//! Migré hors egui dans le cadre de TSK-461.

use bevy::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowPlacement {
    pub pos: Vec2,
    pub locked: bool,
}

impl Default for WindowPlacement {
    fn default() -> Self {
        Self {
            pos: Vec2::new(100.0, 100.0),
            locked: true,
        }
    }
}

/// Ressource globale conservant la position et l'état de verrouillage de toutes les fenêtres d'interface
#[derive(Resource, Debug, Clone)]
#[allow(dead_code)]
pub struct WindowPositionsState {
    pub character: WindowPlacement,
    pub spellbook: WindowPlacement,
    pub inventory: WindowPlacement,
    pub quest_log: WindowPlacement,
    pub player_frame: WindowPlacement,
    pub target_frame: WindowPlacement,
}

impl Default for WindowPositionsState {
    fn default() -> Self {
        Self {
            character: WindowPlacement {
                pos: Vec2::new(30.0, 70.0),
                locked: true,
            },
            spellbook: WindowPlacement {
                pos: Vec2::new(420.0, 70.0),
                locked: true,
            },
            quest_log: WindowPlacement {
                pos: Vec2::new(820.0, 70.0),
                locked: true,
            },
            inventory: WindowPlacement {
                pos: Vec2::new(1020.0, 400.0),
                locked: true,
            },
            player_frame: WindowPlacement {
                pos: Vec2::new(20.0, 20.0),
                locked: true,
            },
            target_frame: WindowPlacement {
                pos: Vec2::new(265.0, 20.0),
                locked: true,
            },
        }
    }
}
