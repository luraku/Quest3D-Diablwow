//! Module racine de l'API Blizzard 3.3.5a pour Lua 5.1

pub mod unit;
pub mod auction_categories;
pub mod spell;
pub mod action;
pub mod chat;
pub mod system;
pub mod item;
pub mod frame;
pub mod glue;
/// TSK-1283 : avant-jeu de l'interface 4.4 (mode Cata seulement).
pub mod glue_cata;
pub mod video;
pub mod unit_popup;
pub mod calendrier;
pub mod hauts_faits;
pub mod character;
pub mod talents;
pub mod lfg;
pub mod taxi;
pub mod auction;
pub mod pvp;
pub mod canaux;
pub mod classes;
/// TSK-679 : minuteries miroir (souffle, fatigue, feu).
pub mod minuteries;
pub mod trade;
pub mod inspect;
pub mod combat_log;
pub mod spellbook;
pub mod social;
/// TSK-545 : coffre de guilde (`Blizzard_GuildBankUI`).
pub mod coffre_guilde;
pub mod help;
pub mod minimap;
pub mod auras;
pub mod dialogue;
pub mod journal;
pub mod banque;
pub mod ecurie;
pub mod marchand;
pub mod metier;
pub mod courrier;
pub mod bindings;
pub mod butin;
pub mod livre;
pub mod world_map;
pub mod scenario;
pub mod compat_retail;
pub mod services;
/// TSK-1420 : cabine d'essayage (`DressUpFrame`).
pub mod cabine;
/// TSK-1421 : entraineur (`Blizzard_TrainerUI`).
pub mod entraineur;
pub mod quest3d;
pub mod inspecteur;
pub mod addons;
pub mod compat_addons;

use std::sync::Arc;
use parking_lot::RwLock;
use mlua::prelude::*;
use crate::state::LuaGameState;
use crate::events::EventDispatcher;

/// Enregistre l'ensemble des APIs WoW standard dans la VM Lua
pub fn register_all(
    lua: &Lua,
    state: Arc<RwLock<LuaGameState>>,
    dispatcher: Arc<RwLock<EventDispatcher>>,
) -> LuaResult<()> {
    unit::register(lua, state.clone())?;
    spell::register(lua, state.clone())?;
    action::register(lua, state.clone())?;
    chat::register(lua, state.clone())?;
    system::register(lua, state.clone())?;
    item::register(lua, state.clone())?;
    glue::register(lua, state.clone())?;
    video::register(lua, state.clone())?;
    unit_popup::register(lua, state.clone())?;
    character::register(lua, state.clone(), dispatcher.clone())?;
    talents::register(lua, state.clone())?;
    lfg::register(lua, state.clone())?;
    taxi::register(lua, state.clone())?;
    auction::register(lua, state.clone())?;
    pvp::register(lua, state.clone())?;
    canaux::register(lua, state.clone())?;
    classes::register(lua, state.clone())?;
    minuteries::register(lua, state.clone())?;
    trade::register(lua, state.clone())?;
    inspect::register(lua, state.clone())?;
    combat_log::register(lua)?;
    spellbook::register(lua, state.clone())?;
    // Apres `chat` : remplace son `GetNumFriends` a zero.
    social::register(lua, state.clone())?;
    coffre_guilde::register(lua, state.clone())?;
    help::register(lua, state.clone())?;
    minimap::register(lua, state.clone())?;
    calendrier::register(lua, state.clone())?;
    hauts_faits::register(lua, state.clone())?;
    auras::register(lua, state.clone())?;
    dialogue::register(lua, state.clone())?;
    // Apres le dialogue : `IsCurrentQuestFailed` y lit la quete du journal.
    journal::register(lua, state.clone())?;
    banque::register(lua, state.clone())?;
    ecurie::register(lua, state.clone())?;
    marchand::register(lua, state.clone())?;
    metier::register(lua, state.clone())?;
    courrier::register(lua, state.clone())?;
    // Apres `system` : remplace son `GetBindingKey` bouchon.
    bindings::register(lua, state.clone())?;
    butin::register(lua, state.clone())?;
    livre::register(lua, state.clone())?;
    world_map::register(lua, state.clone())?;
    services::register(lua, state.clone())?;
    cabine::register(lua, state.clone())?;
    entraineur::register(lua, state.clone())?;
    quest3d::register(lua, state.clone())?;
    scenario::register(lua)?;
    frame::register(lua, state, dispatcher.clone())?;
    inspecteur::register(lua, dispatcher)?;
    Ok(())
}
