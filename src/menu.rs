use bevy::prelude::*;

use crate::spawn_points::CONTINENTS;

/// Selected continent/tile, set by the launch menu and read by `setup`/
/// `tiles.rs` once the game starts — replaces what used to be hardcoded
/// `CONTINENT`/`TILE_X`/`TILE_Y` constants in `main.rs`.
#[derive(Resource)]
pub struct SpawnConfig {
    pub continent: &'static str,
    pub tile_x: i32,
    pub tile_y: i32,
    pub offset_x: f32,
    pub offset_z: f32,
}

impl Default for SpawnConfig {
    fn default() -> Self {
        // Default launch spot: Teldrassil (night elf starting zone), see
        // `spawn_points::CONTINENTS`'s Kalimdor entry.
        let c = &CONTINENTS[1];
        let p = &c.points[0];
        Self {
            continent: c.dir,
            tile_x: p.tile_x,
            tile_y: p.tile_y,
            offset_x: p.offset_x,
            offset_z: p.offset_z,
        }
    }
}

/// Whether the in-game teleport overlay (native `GameMenuFrame`, TSK-454
/// étape 3.8) is open — toggled by `toggle_menu_system` (Escape),
/// independent of `AppState` so the game keeps running underneath while
/// it's shown.
#[derive(Resource, Default)]
pub struct MenuOpen(pub bool);

/// Sent by `game_menu_native::game_menu_native_ui_system` when the
/// "Téléporter" button is clicked while already `InGame` — picking a new
/// continent/point should teleport in place rather than re-running
/// `OnEnter(AppState::InGame)` setup, so this is consumed by a dedicated
/// system in `main.rs` instead of a state transition.
#[derive(Message)]
pub struct TeleportEvent;

