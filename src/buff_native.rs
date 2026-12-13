//! Module `buff_native` (TSK-459 phase 1) : remplacement natif FrameXML de
//! `auras::auras_hud_ui_system` (bandeau egui de buffs/débuffs actifs du
//! joueur).
//!
//! Écarts assumés :
//! - Pool fixe de créneaux (`BUFF_SLOTS`/`DEBUFF_SLOTS`, grille figée) plutôt
//!   qu'un `horizontal_wrapped` élastique -- même idiome que les autres
//!   listes paginées/à créneaux fixes (`quest3d-gui` n'a pas de layout
//!   flexible).
//! - Pas d'info-bulle au survol (nom/description du sort) : `quest3d-gui` ne
//!   modélise pas encore de `GameTooltip`/évènement `OnEnter`/`OnLeave` ;
//!   seule la durée restante reste affichée sous l'icône (même perte
//!   d'interaction assumée que pour les autres panneaux sans widget dédié).
//! - La bordure colorée par école/type est une `Texture` sans fichier
//!   (rendu en aplat coloré, cf. `quest3d-gui::render` pour ce fallback)
//!   plutôt qu'un cadre texturé Blizzard.

use bevy::prelude::*;
use quest3d_gui::GuiState;

use crate::auras::{format_aura_time_compact, spell_aura_meta, AurasVisible, PlayerAuras};
use crate::gui_widget_sync::{reload, set_color, set_text, set_texture, set_visible};

const BUFF_SLOTS: usize = 16;
const DEBUFF_SLOTS: usize = 16;
const COLS: usize = 8;
const ICON_SIZE: f32 = 28.0;
const BORDER_SIZE: f32 = 32.0;
const CELL_SPACING: f32 = 34.0;
const ROW_SPACING: f32 = 44.0;
const DEBUFF_SECTION_GAP: f32 = 14.0;

fn slot_xml(prefix: &str, i: usize) -> String {
    let row = i / COLS;
    let col = i % COLS;
    let x = col as f32 * CELL_SPACING;
    let y = if prefix == "Debuff" {
        -(row as f32 * ROW_SPACING) - (BUFF_SLOTS.div_ceil(COLS) as f32 * ROW_SPACING) - DEBUFF_SECTION_GAP
    } else {
        -(row as f32 * ROW_SPACING)
    };

    let border_file = if prefix == "Debuff" {
        "Interface\\Buttons\\UI-Debuff-Overlays"
    } else {
        "Interface\\Buttons\\UI-TempEnchant-Border"
    };

    format!(
        r#"
        <Texture name="{prefix}Slot{i}Border" file="{border_file}" hidden="true">
            <Size><AbsDimension x="{BORDER_SIZE}" y="{BORDER_SIZE}"/></Size>
            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="{x}" y="{y}"/></Offset></Anchor></Anchors>
        </Texture>
        <Texture name="{prefix}Slot{i}Icon" hidden="true">
            <Size><AbsDimension x="{ICON_SIZE}" y="{ICON_SIZE}"/></Size>
            <Anchors><Anchor point="CENTER" relativeTo="{prefix}Slot{i}Border"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
        </Texture>
        <FontString name="{prefix}Slot{i}Duration" text="">
            <Size><AbsDimension x="{BORDER_SIZE}" y="12"/></Size>
            <Anchors><Anchor point="TOP" relativeTo="{prefix}Slot{i}Border"><Offset><AbsDimension x="0" y="-{BORDER_SIZE}"/></Offset></Anchor></Anchors>
        </FontString>
"#
    )
}

pub fn buff_framexml() -> String {
    let mut buffs = String::new();
    for i in 0..BUFF_SLOTS {
        buffs.push_str(&slot_xml("Buff", i));
    }
    let mut debuffs = String::new();
    for i in 0..DEBUFF_SLOTS {
        debuffs.push_str(&slot_xml("Debuff", i));
    }

    format!(
        r#"
    <!-- 15. AURAS (BuffFrame, TSK-459 phase 1) -- même document GuiState que
         le HUD ; contenu piloté par `buff_native::buff_native_ui_system`. -->
    <Frame name="BuffFrame" frameStrata="MEDIUM">
        <Size><AbsDimension x="272" y="200"/></Size>
        <Anchors><Anchor point="TOPRIGHT" relativeTo="MinimapCluster"><Offset><AbsDimension x="0" y="-210"/></Offset></Anchor></Anchors>
        <Frames>
            {buffs}
            {debuffs}
        </Frames>
    </Frame>
"#
    )
}

pub fn buff_native_ui_system(
    mut gui_state: ResMut<GuiState>,
    visible: Res<AurasVisible>,
    player_auras: Res<PlayerAuras>,
    icones: Option<Res<crate::icon_cache::IconCache>>,
    // TSK-928 : ne tourne qu'en famille `Buffs` native (`famille_native`, main.rs).
) {
    if !gui_state.arena.by_name.contains_key("BuffFrame") {
        return;
    }

    let mut modified = set_visible(&mut gui_state, "BuffFrame", visible.0);

    let (buffs, debuffs): (Vec<_>, Vec<_>) = player_auras.auras.iter().partition(|a| !a.is_debuff);

    modified |= sync_slots(&mut gui_state, "Buff", BUFF_SLOTS, &buffs, (0.31, 0.71, 0.31, 1.0), icones.as_deref());
    modified |= sync_slots(&mut gui_state, "Debuff", DEBUFF_SLOTS, &debuffs, (0.86, 0.16, 0.16, 1.0), icones.as_deref());

    if modified {
        reload(&mut gui_state);
    }
}

fn sync_slots(
    gui_state: &mut GuiState,
    prefix: &str,
    slot_count: usize,
    auras: &[&quest3d_net::world::auras::AuraInfo],
    border_color: (f32, f32, f32, f32),
    icones: Option<&crate::icon_cache::IconCache>,
) -> bool {
    let mut modified = false;
    for i in 0..slot_count {
        let border = format!("{prefix}Slot{i}Border");
        let icon = format!("{prefix}Slot{i}Icon");
        let duration = format!("{prefix}Slot{i}Duration");

        match auras.get(i) {
            Some(aura) => {
                // TSK-921 : l'icone vient de `SpellIcon.dbc` ; la table manuelle n'est qu'un repli.
                let icon_name = icones
                    .and_then(|c| c.get_spell_icon_name(aura.spell_id))
                    .unwrap_or_else(|| spell_aura_meta(aura.spell_id).1);
                modified |= set_visible(gui_state, &border, true);
                modified |= set_visible(gui_state, &icon, true);
                modified |= set_color(gui_state, &border, border_color);
                modified |= set_texture(gui_state, &icon, &format!("Interface\\Icons\\{icon_name}"));
                let text = if aura.duration_ms > 0 { format_aura_time_compact(aura.remaining_ms) } else { String::new() };
                modified |= set_text(gui_state, &duration, &text);
            }
            None => {
                modified |= set_visible(gui_state, &border, false);
                modified |= set_visible(gui_state, &icon, false);
                modified |= set_text(gui_state, &duration, "");
            }
        }
    }
    modified
}
