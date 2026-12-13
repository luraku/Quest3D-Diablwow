//! Module `pet_native` (TSK-461 phase 2) : remplacement natif FrameXML
//! de la barre d'action du familier et du cadre d'unité (`pet_ui::pet_action_bar_ui_system` & `pet_ui::pet_unit_frame_ui_system`).
//! `PetFrame` et `PetActionBarFrame` sont injectés dans le document unique `hud_native::HUD_FRAMEXML`.

use bevy::prelude::*;
use quest3d_gui::{GuiInputEvent, GuiState};

use crate::combat_target::CurrentTarget;
use crate::gui_widget_sync::{reload, set_color, set_text, set_texture, set_visible, set_width};
use crate::icon_cache::IconCache;
use crate::net_entities::{CombatLog, NameCache};
use crate::net_movement::{WorldConnection, WorldStatusRes};
use crate::pet_ui::{execute_pet_action_slot, LocalPetState, PetCommand, PetReaction, PetSlotAction};
use crate::spell_ui::spell_info;

const PET_BAR_WIDTH: f32 = 98.0;

fn pet_action_button_xml(i: usize) -> String {
    let slot = i + 1;
    let x = (i as i32) * 34 + 6;
    format!(
        r#"
            <Button name="PetActionButton{slot}">
                <Size><AbsDimension x="32" y="32"/></Size>
                <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="{x}" y="0"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="PetActionButton{slot}Border" file="Interface\Buttons\UI-Quickslot2">
                            <Size><AbsDimension x="32" y="32"/></Size>
                            <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                        </Texture>
                        <Texture name="PetActionButton{slot}Icon">
                            <Size><AbsDimension x="26" y="26"/></Size>
                            <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                        </Texture>
                        <Texture name="PetActionButton{slot}AutoCast">
                            <Size><AbsDimension x="28" y="28"/></Size>
                            <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                            <Color r="0.2" g="0.7" b="1.0" a="0.0"/>
                        </Texture>
                    </Layer>
                </Layers>
            </Button>"#
    )
}

/// FrameXML pour le cadre d'unité et la barre d'action du familier
pub fn pet_framexml() -> String {
    let mut buttons = String::new();
    for i in 0..10 {
        buttons.push_str(&pet_action_button_xml(i));
    }

    format!(
        r#"
    <!-- 19. CADRE DU FAMILIER (PetFrame, TSK-461 / TSK-467) -->
    <Frame name="PetFrame" frameStrata="LOW" hidden="true">
        <Size><AbsDimension x="160" y="52"/></Size>
        <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="16" y="-118"/></Offset></Anchor></Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <Texture name="PetFrameBg">
                    <Size><AbsDimension x="160" y="52"/></Size>
                    <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                    <Color r="0.0" g="0.0" b="0.0" a="0.6"/>
                </Texture>
                <Texture name="PetPortrait" file="Interface\Icons\Ability_Hunter_Pet_Wolf">
                    <Size><AbsDimension x="32" y="32"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="6" y="-10"/></Offset></Anchor></Anchors>
                </Texture>
                <!-- Barre de Vie -->
                <Texture name="PetFrameHealthBarBg">
                    <Size><AbsDimension x="{PET_BAR_WIDTH}" y="10"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="48" y="-22"/></Offset></Anchor></Anchors>
                    <Color r="0.15" g="0.08" b="0.08" a="1.0"/>
                </Texture>
                <Texture name="PetFrameHealthBarProgress" file="Interface\TargetingFrame\UI-StatusBar">
                    <Size><AbsDimension x="{PET_BAR_WIDTH}" y="10"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="48" y="-22"/></Offset></Anchor></Anchors>
                    <Color r="0.15" g="0.75" b="0.20" a="1.0"/>
                </Texture>
                <!-- Barre de Puissance / Focalisation -->
                <Texture name="PetFrameManaBarBg">
                    <Size><AbsDimension x="{PET_BAR_WIDTH}" y="8"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="48" y="-36"/></Offset></Anchor></Anchors>
                    <Color r="0.15" g="0.10" b="0.05" a="1.0"/>
                </Texture>
                <Texture name="PetFrameManaBarProgress" file="Interface\TargetingFrame\UI-StatusBar">
                    <Size><AbsDimension x="{PET_BAR_WIDTH}" y="8"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="48" y="-36"/></Offset></Anchor></Anchors>
                    <Color r="0.88" g="0.52" b="0.12" a="1.0"/>
                </Texture>
            </Layer>
            <Layer level="ARTWORK">
                <FontString name="PetName" text="Familier">
                    <Size><AbsDimension x="80" y="12"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="48" y="-6"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="PetLevelText" text="Nv.1">
                    <Size><AbsDimension x="24" y="12"/></Size>
                    <Anchors><Anchor point="TOPRIGHT"><Offset><AbsDimension x="-6" y="-6"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="PetFrameHealthBarText" text="100 / 100">
                    <Size><AbsDimension x="{PET_BAR_WIDTH}" y="10"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="48" y="-22"/></Offset></Anchor></Anchors>
                </FontString>
            </Layer>
        </Layers>
    </Frame>

    <!-- 20. BARRE D'ACTION DU FAMILIER (PetActionBarFrame, TSK-461 phase 2) -->
    <Frame name="PetActionBarFrame" frameStrata="LOW" hidden="true">
        <Size><AbsDimension x="352" y="38"/></Size>
        <Anchors><Anchor point="BOTTOM"><Offset><AbsDimension x="0" y="72"/></Offset></Anchor></Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <Texture name="PetActionBarBg">
                    <Size><AbsDimension x="352" y="38"/></Size>
                    <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                    <Color r="0.04" g="0.05" b="0.08" a="0.85"/>
                </Texture>
            </Layer>
        </Layers>
        <Frames>
{buttons}
        </Frames>
    </Frame>"#
    )
}

/// Système Bevy synchronisant le cadre de familier et la barre d'action
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn sync_pet_native_system(
    mut gui_state: ResMut<GuiState>,
    mut pet: ResMut<LocalPetState>,
    target: Res<CurrentTarget>,
    status: Res<WorldStatusRes>,
    world_conn: Res<WorldConnection>,
    mut combat_log: ResMut<CombatLog>,
    name_cache: Res<NameCache>,
    icon_cache: Res<IconCache>,
    mut gui_events: MessageReader<GuiInputEvent>,
    // TSK-928 : ne tourne qu'en famille `PlayerFrame` native (`famille_native`, main.rs) ; en Lua,
    // `PetFrame` est celui du FrameXML (TSK-807).
) {
    if gui_state.arena.nodes.is_empty() {
        gui_events.clear();
        return;
    }

    let mut modified = false;

    if !pet.active {
        gui_events.clear();
        let mut closed = false;
        closed |= set_visible(&mut gui_state, "PetFrame", false);
        closed |= set_visible(&mut gui_state, "PetActionBarFrame", false);
        if closed {
            reload(&mut gui_state);
        }
        return;
    }

    modified |= set_visible(&mut gui_state, "PetFrame", true);
    modified |= set_visible(&mut gui_state, "PetActionBarFrame", true);

    // 1. Cadre d'Unité (PetFrame)
    modified |= set_text(&mut gui_state, "PetName", &pet.name);
    let lvl_str = format!("Nv.{}", pet.level);
    modified |= set_text(&mut gui_state, "PetLevelText", &lvl_str);

    let hp_ratio = (pet.health as f32 / pet.max_health.max(1) as f32).clamp(0.0, 1.0);
    let hp_width = (PET_BAR_WIDTH * hp_ratio).max(1.0);
    modified |= set_width(&mut gui_state, "PetFrameHealthBarProgress", hp_width);
    let hp_str = format!("{} / {}", pet.health, pet.max_health);
    modified |= set_text(&mut gui_state, "PetFrameHealthBarText", &hp_str);

    let focus_ratio = (pet.focus as f32 / pet.max_focus.max(1) as f32).clamp(0.0, 1.0);
    let focus_width = (PET_BAR_WIDTH * focus_ratio).max(1.0);
    modified |= set_width(&mut gui_state, "PetFrameManaBarProgress", focus_width);

    // 2. Barre d'action (PetActionBarFrame)
    for slot_idx in 0..10 {
        let slot = slot_idx + 1;
        let btn_name = format!("PetActionButton{slot}");
        let border_name = format!("PetActionButton{slot}Border");
        let icon_name = format!("PetActionButton{slot}Icon");
        let autocast_name = format!("PetActionButton{slot}AutoCast");

        let action = pet.action_bar[slot_idx];
        let is_autocast = pet.autocast_spells[slot_idx];

        if action == PetSlotAction::Empty {
            modified |= set_visible(&mut gui_state, &btn_name, false);
            continue;
        }

        modified |= set_visible(&mut gui_state, &btn_name, true);

        let (icon_file, is_active_react) = match action {
            PetSlotAction::Command(PetCommand::Attack) => ("Interface\\Icons\\Ability_GhoulFrenzy".to_string(), false),
            PetSlotAction::Command(PetCommand::Follow) => ("Interface\\Icons\\Ability_Tracking".to_string(), false),
            PetSlotAction::Command(PetCommand::Stay) => ("Interface\\Icons\\Spell_ChargePositive".to_string(), false),
            PetSlotAction::Command(PetCommand::Dismiss) => ("Interface\\Icons\\Spell_Nature_Purge".to_string(), false),
            PetSlotAction::Command(PetCommand::Abandon) => ("Interface\\Icons\\Spell_Shadow_SacrificialShield".to_string(), false),
            PetSlotAction::Reaction(PetReaction::Aggressive) => ("Interface\\Icons\\Ability_Racial_BloodFury".to_string(), pet.reaction == PetReaction::Aggressive),
            PetSlotAction::Reaction(PetReaction::Defensive) => ("Interface\\Icons\\Ability_Defend".to_string(), pet.reaction == PetReaction::Defensive),
            PetSlotAction::Reaction(PetReaction::Passive) => ("Interface\\Icons\\Ability_Seal".to_string(), pet.reaction == PetReaction::Passive),
            PetSlotAction::Spell(spell_id) => {
                let path = icon_cache
                    .get_spell_icon_name(spell_id)
                    .map(|s| format!("Interface\\Icons\\{s}"))
                    .unwrap_or_else(|| {
                        let (_, ico, _, _) = spell_info(spell_id);
                        format!("Interface\\Icons\\{ico}")
                    });
                (path, false)
            }
            PetSlotAction::Empty => ("".to_string(), false),
        };

        modified |= set_texture(&mut gui_state, &icon_name, &icon_file);

        let border_color = if is_active_react {
            (1.0, 0.84, 0.0, 1.0) // Or éclatant
        } else if is_autocast {
            (0.2, 0.7, 1.0, 1.0) // Bleu autocast
        } else {
            (0.25, 0.30, 0.38, 1.0) // Sombre standard
        };
        modified |= set_color(&mut gui_state, &border_name, border_color);

        let autocast_color = if is_autocast {
            (0.2, 0.7, 1.0, 0.35)
        } else {
            (0.0, 0.0, 0.0, 0.0)
        };
        modified |= set_color(&mut gui_state, &autocast_name, autocast_color);
    }

    // 3. Gestion des clics d'interface
    for ev in gui_events.read() {
        if ev.script != "OnClick" {
            continue;
        }
        for slot_idx in 0..10 {
            let slot = slot_idx + 1;
            let btn_prefix = format!("PetActionButton{slot}");
            if ev.widget_name == btn_prefix || ev.widget_name.starts_with(&btn_prefix) {
                execute_pet_action_slot(
                    slot_idx,
                    &mut pet,
                    &target,
                    &status,
                    &world_conn,
                    &mut combat_log,
                    &name_cache,
                );
                modified = true;
                break;
            }
        }
    }

    if modified {
        reload(&mut gui_state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_gui::parse_framexml;

    #[test]
    fn test_pet_framexml_parses() {
        let xml = format!(
            r#"<Ui xmlns="http://www.blizzard.com/wow/ui/">{}</Ui>"#,
            pet_framexml()
        );
        let arena = parse_framexml(&xml);
        assert!(arena.by_name.contains_key("PetFrame"));
        assert!(arena.by_name.contains_key("PetName"));
        assert!(arena.by_name.contains_key("PetFrameHealthBarProgress"));
        assert!(arena.by_name.contains_key("PetActionBarFrame"));
        assert!(arena.by_name.contains_key("PetActionButton1"));
        assert!(arena.by_name.contains_key("PetActionButton10"));
    }
}
