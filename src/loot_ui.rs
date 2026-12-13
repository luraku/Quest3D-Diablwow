//! TSK-187 -- État et gestion du Butin (Loot)
//!
//! Ne garde que l'état partagé (`LootWindowState`) et l'application des
//! évènements réseau (`apply_loot_events_system`, CMSG_LOOT_MONEY /
//! CMSG_AUTOSTORE_LOOT_ITEM / CMSG_LOOT_RELEASE) ; le rendu est le panneau
//! FrameXML natif `loot_native::loot_native_ui_system` (TSK-459 phase 2).

use std::collections::VecDeque;
use bevy::prelude::*;
use quest3d_net::world::loot::LootResponse;

#[derive(Resource, Default)]
pub struct LootWindowState {
    pub current: Option<LootResponse>,
}

#[derive(Debug)]
pub enum LootUiEvent {
    Open(LootResponse),
    Removed(u8),
}

#[derive(Resource, Default)]
pub struct PendingLootEvents(pub VecDeque<LootUiEvent>);

/// Applique un evenement au butin ouvert. Rend la source a liberer quand le dernier objet est
/// parti : le client 3.3.5a ferme alors la fenetre et envoie `CMSG_LOOT_RELEASE`. Sans cela le
/// serveur garde le butin ouvert et ne consomme pas l'objet (un noeud de recolte ne disparait pas).
pub fn appliquer(state: &mut LootWindowState, event: LootUiEvent) -> Option<u64> {
    match event {
        LootUiEvent::Open(loot) => {
            state.current = Some(loot);
            None
        }
        LootUiEvent::Removed(slot) => {
            let current = state.current.as_mut()?;
            current.items.retain(|item| item.slot != slot);
            if current.items.is_empty() && current.money == 0 {
                return state.current.take().map(|l| l.loot_guid);
            }
            None
        }
    }
}

pub fn apply_loot_events_system(
    mut pending: ResMut<PendingLootEvents>,
    mut state: ResMut<LootWindowState>,
    world_conn: Res<crate::net_movement::WorldConnection>,
    lua: Option<Res<crate::gui_bridge::LuaRuntime>>,
    touches: Option<Res<ButtonInput<KeyCode>>>,
) {
    for event in pending.0.drain(..) {
        // TSK-700 : `autoLootDefault`, inverse par Maj comme dans le client.
        if let LootUiEvent::Open(butin) = &event {
            let defaut = lua.as_ref().and_then(|l| l.0.read().ok().map(|e| crate::cvars_moteur::cvar_vraie(&e.lua, "autoLootDefault"))).unwrap_or(false);
            let maj = touches.as_ref().is_some_and(|t| t.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]));
            let commandes = crate::cvars_moteur::ramassage_automatique(butin, defaut != maj);
            if !commandes.is_empty() {
                info!("[butin] ramassage automatique : {} commandes", commandes.len());
            }
            for c in commandes {
                world_conn.send(c);
            }
        }
        if let Some(source) = appliquer(&mut state, event) {
            info!("[butin] vide : liberation de 0x{source:X}");
            world_conn.send(quest3d_net::world::WorldCommand::LootRelease(source));
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_net::world::loot::LootItem;

    fn objet(slot: u8) -> LootItem {
        LootItem { slot, item_id: 2770, count: 1, display_id: 0, random_suffix: 0, random_property_id: 0, loot_slot_type: 0, is_quest_item: false }
    }

    /// TSK-1053 : le dernier objet ramasse libere le butin (le filon peut alors disparaitre).
    #[test]
    fn le_dernier_objet_ramasse_libere_le_butin() {
        let mut etat = LootWindowState::default();
        let ouvert = LootResponse { loot_guid: 0xF110_0006_C300_6ED3, loot_type: 2, money: 0, items: vec![objet(0), objet(1)] };
        assert_eq!(appliquer(&mut etat, LootUiEvent::Open(ouvert)), None);
        assert_eq!(appliquer(&mut etat, LootUiEvent::Removed(0)), None, "il reste un objet");
        assert_eq!(appliquer(&mut etat, LootUiEvent::Removed(1)), Some(0xF110_0006_C300_6ED3));
        assert!(etat.current.is_none());
        assert_eq!(appliquer(&mut etat, LootUiEvent::Removed(1)), None, "rien a liberer deux fois");
    }

    #[test]
    fn un_butin_avec_de_l_argent_reste_ouvert() {
        let mut etat = LootWindowState::default();
        appliquer(&mut etat, LootUiEvent::Open(LootResponse { loot_guid: 7, loot_type: 1, money: 30, items: vec![objet(0)] }));
        assert_eq!(appliquer(&mut etat, LootUiEvent::Removed(0)), None);
        assert!(etat.current.is_some());
    }
}
