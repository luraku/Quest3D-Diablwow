//! Module `spellbook_native` (TSK-444) : remplacement natif FrameXML du
//! grimoire egui (`spell_ui::spellbook_ui_system`). Le `SpellBookFrame` est
//! déclaré dans `hud_native::HUD_FRAMEXML` (même `GuiState` que le HUD, cf.
//! contrainte "document global unique" découverte en TSK-443) ; ce module se
//! contente d'en synchroniser la visibilité/le contenu et de router les clics.
//!
//! Écarts assumés par rapport à `spell_ui.rs` (à documenter sur le fil de
//! discussion TSK-444) :
//! - Pas de glisser-déposer vers la barre d'action : `quest3d_gui` ne
//!   supporte pas le drag&drop (cf. constat TSK-446). Un slot de sort
//!   fonctionne comme un simple bouton "Ajouter à la barre" (premier
//!   emplacement libre), même substitut que TSK-446.
//! - Pas de filtre de recherche ni de tooltips coût/portée/temps
//!   d'incantation/cooldown (régression fonctionnelle assumée pour cette
//!   première passe native).
//! - Pagination fixée à 12 sorts par page (`SPELL_SLOTS`), identique à
//!   `spell_ui::PAGE_SIZE`.

use bevy::prelude::*;
use quest3d_gui::{GuiState, GuiInputEvent};

use crate::icon_cache::IconCache;
use crate::net_movement::LocalPlayerAppearance;
use crate::spell_ui::{class_specializations, spell_spec_index, ActionSlot, Spellbook};

const SPELL_SLOTS: usize = 12;

pub fn spellbook_native_ui_system(
    mut gui_state: ResMut<GuiState>,
    mut spellbook: ResMut<Spellbook>,
    appearance: Option<Res<LocalPlayerAppearance>>,
    icon_cache: ResMut<IconCache>,
    mut gui_events: MessageReader<GuiInputEvent>,
) {
    if !gui_state.arena.by_name.contains_key("SpellBookFrame") {
        gui_events.clear();
        return;
    }

    let class = appearance.map(|a| a.class).unwrap_or(1);

    // Dispatch des clics (onglets/pagination/fermeture/ajout à la barre).
    for ev in gui_events.read() {
        if ev.script != "OnClick" {
            continue;
        }
        match ev.widget_name.as_str() {
            "SpellBookCloseButton" => spellbook.open = false,
            "SpellbookMicroButton" => spellbook.open = !spellbook.open,
            "SpellBookTabGeneral" => {
                spellbook.active_tab = 0;
                spellbook.current_page = 0;
            }
            "SpellBookTab1" => {
                spellbook.active_tab = 1;
                spellbook.current_page = 0;
            }
            "SpellBookTab2" => {
                spellbook.active_tab = 2;
                spellbook.current_page = 0;
            }
            "SpellBookTab3" => {
                spellbook.active_tab = 3;
                spellbook.current_page = 0;
            }
            "SpellBookPrevButton" => {
                spellbook.current_page = spellbook.current_page.saturating_sub(1);
            }
            "SpellBookNextButton" => {
                spellbook.current_page += 1;
            }
            name if name.starts_with("SpellBookSlot") => {
                if let Some(idx_str) = name.strip_prefix("SpellBookSlot") {
                    if let Ok(slot_idx) = idx_str.parse::<usize>() {
                        let filtered = filtered_spells(&spellbook, class);
                        let global_idx = spellbook.current_page * SPELL_SLOTS + slot_idx;
                        if let Some(&spell_id) = filtered.get(global_idx) {
                            spellbook.add_to_first_free_slot(ActionSlot::Spell(spell_id));
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let visible = spellbook.open;
    let mut modified = set_visible(&mut gui_state, "SpellBookFrame", visible);
    if !visible {
        if modified {
            reload(&mut gui_state);
        }
        return;
    }

    let filtered = filtered_spells(&spellbook, class);
    let total_pages = filtered.len().div_ceil(SPELL_SLOTS).max(1);
    if spellbook.current_page >= total_pages {
        spellbook.current_page = total_pages - 1;
    }

    let specs = class_specializations(class);
    modified |= set_text(&mut gui_state, "SpellBookTab1Label", specs[0]);
    modified |= set_text(&mut gui_state, "SpellBookTab2Label", specs[1]);
    modified |= set_text(&mut gui_state, "SpellBookTab3Label", specs[2]);
    modified |= set_text(
        &mut gui_state,
        "SpellBookPageText",
        &format!("Page {}/{}", spellbook.current_page + 1, total_pages),
    );

    let page_start = spellbook.current_page * SPELL_SLOTS;
    for i in 0..SPELL_SLOTS {
        let slot_name = format!("SpellBookSlot{i}");
        let icon_name = format!("SpellBookSlot{i}Icon");
        let text_name = format!("SpellBookSlot{i}Name");
        match filtered.get(page_start + i) {
            Some(&spell_id) => {
                modified |= set_visible(&mut gui_state, &slot_name, true);
                let name = icon_cache.get_spell_name(spell_id).unwrap_or("?").to_string();
                modified |= set_text(&mut gui_state, &text_name, &name);
                if let Some(icon) = icon_cache.get_spell_icon_name(spell_id) {
                    let path = format!("Interface\\Icons\\{icon}");
                    modified |= set_texture(&mut gui_state, &icon_name, &path);
                }
            }
            None => {
                modified |= set_visible(&mut gui_state, &slot_name, false);
            }
        }
    }

    if modified {
        reload(&mut gui_state);
    }
}

fn filtered_spells(spellbook: &Spellbook, class: u8) -> Vec<u32> {
    spellbook
        .known_spells
        .iter()
        .copied()
        .filter(|&id| spell_spec_index(id, class) == spellbook.active_tab)
        .collect()
}

fn set_visible(gui_state: &mut GuiState, name: &str, value: bool) -> bool {
    let Some(&idx) = gui_state.arena.by_name.get(name) else { return false };
    if gui_state.arena.nodes[idx].visible != value {
        gui_state.arena.nodes[idx].visible = value;
        true
    } else {
        false
    }
}

fn set_text(gui_state: &mut GuiState, name: &str, value: &str) -> bool {
    let Some(&idx) = gui_state.arena.by_name.get(name) else { return false };
    if gui_state.arena.nodes[idx].text.as_deref() != Some(value) {
        gui_state.arena.nodes[idx].text = Some(value.to_string());
        true
    } else {
        false
    }
}

fn set_texture(gui_state: &mut GuiState, name: &str, value: &str) -> bool {
    let Some(&idx) = gui_state.arena.by_name.get(name) else { return false };
    if gui_state.arena.nodes[idx].texture_file.as_deref() != Some(value) {
        gui_state.arena.nodes[idx].texture_file = Some(value.to_string());
        true
    } else {
        false
    }
}

fn reload(gui_state: &mut GuiState) {
    let arena = gui_state.arena.clone();
    let screen = gui_state.screen;
    gui_state.load(arena, screen);
}
