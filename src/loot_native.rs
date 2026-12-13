//! Module `loot_native` (TSK-459 phase 2) : remplacement natif FrameXML de la
//! fenêtre de butin egui (`loot_ui::loot_ui_system`). `LootFrame` est injecté
//! dans le document unique `hud_native::HUD_FRAMEXML` (même convention que
//! `inventory_native`/`mail_native`) ; ce module se contente d'en
//! synchroniser le contenu et de router les clics.
//!
//! Écarts assumés par rapport à `loot_ui.rs` :
//! - Pool fixe de 4 emplacements (au lieu d'une liste élastique) -- idiome
//!   déjà utilisé pour les buffs/débuffs (`buff_native`) et les blips de
//!   minimap (`minimap_native`), faute de `ScrollFrame` dans `quest3d-gui`.
//!   Un cadavre avec plus de 4 objets simultanés (rare en pratique) verra les
//!   objets excédentaires masqués tant que les 4 premiers n'ont pas été
//!   ramassés.
//! - Pas d'infobulle nom/rareté au survol (pas de `GameTooltip` dans
//!   `quest3d-gui`) -- la bordure colorée par rareté reste le seul indice
//!   visuel, comme pour `ContainerFrame`.

use bevy::prelude::*;
use quest3d_gui::{GuiInputEvent, GuiState};
use quest3d_net::world::WorldCommand;

use crate::gui_widget_sync::{reload, set_color, set_text, set_texture, set_visible};
use crate::icon_cache::IconCache;
use crate::loot_ui::LootWindowState;
use crate::net_entities::NameCache;
use crate::net_movement::WorldConnection;

const LOOT_SLOTS: usize = 4;

/// Couleurs de qualité WoW normalisées 0.0-1.0 (mêmes valeurs que
/// `player_sheet::item_quality_color`, dupliquées ici pour ne pas dépendre
/// d'`egui::Color32` dans ce module natif).
fn quality_color(quality: u8) -> (f32, f32, f32, f32) {
    match quality {
        0 => (157.0 / 255.0, 157.0 / 255.0, 157.0 / 255.0, 1.0),
        1 => (1.0, 1.0, 1.0, 1.0),
        2 => (30.0 / 255.0, 1.0, 0.0, 1.0),
        3 => (0.0, 112.0 / 255.0, 221.0 / 255.0, 1.0),
        4 => (163.0 / 255.0, 53.0 / 255.0, 238.0 / 255.0, 1.0),
        5 => (1.0, 128.0 / 255.0, 0.0, 1.0),
        6 | 7 => (230.0 / 255.0, 204.0 / 255.0, 128.0 / 255.0, 1.0),
        _ => (200.0 / 255.0, 200.0 / 255.0, 210.0 / 255.0, 1.0),
    }
}

pub fn loot_framexml() -> String {
    let mut xml = String::new();
    xml.push_str(
        r#"
    <!-- 10. BUTIN (LootFrame, TSK-459 / TSK-467) --
         Textures officielles Blizzard 3.3.5a (256x256). -->
    <Frame name="LootFrame" frameStrata="DIALOG" hidden="true" movable="true">
        <Size>
            <AbsDimension x="256" y="256"/>
        </Size>
        <Anchors>
            <Anchor point="CENTER">
                <Offset>
                    <AbsDimension x="-160" y="0"/>
                </Offset>
            </Anchor>
        </Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <Texture name="LootFrameBackground" file="Interface\LootFrame\UI-LootPanel">
                    <Size><AbsDimension x="256" y="256"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                </Texture>
            </Layer>
            <Layer level="ARTWORK">
                <FontString name="LootFrameTitle" text="Butin">
                    <Size><AbsDimension x="180" y="16"/></Size>
                    <Anchors><Anchor point="TOP"><Offset><AbsDimension x="-6" y="-18"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="LootFrameMoneyText" text="">
                    <Size><AbsDimension x="200" y="14"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="24" y="-46"/></Offset></Anchor></Anchors>
                </FontString>
            </Layer>
        </Layers>
        <Frames>
            <Button name="LootFrameCloseButton">
                <Size><AbsDimension x="32" y="32"/></Size>
                <Anchors><Anchor point="TOPRIGHT"><Offset><AbsDimension x="-30" y="-8"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="ARTWORK">
                        <Texture file="Interface\Buttons\UI-Panel-MinimizeButton-Up">
                            <Size><AbsDimension x="32" y="32"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                    </Layer>
                </Layers>
            </Button>
            <Button name="LootFrameLootAllButton">
                <Size><AbsDimension x="180" y="22"/></Size>
                <Anchors><Anchor point="BOTTOM"><Offset><AbsDimension x="0" y="14"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="180" y="22"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="LootFrameLootAllButtonText" text="Tout Ramasser"/></Layer>
                </Layers>
            </Button>
"#,
    );

    for i in 0..LOOT_SLOTS {
        let y = -64 - (i as i32) * 38;
        xml.push_str(&format!(
            r#"
            <Button name="LootSlot{i}">
                <Size><AbsDimension x="210" y="36"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="24" y="{y}"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="LootSlot{i}Border" file="Interface\Buttons\UI-Quickslot2">
                            <Size><AbsDimension x="34" y="34"/></Size>
                            <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                        </Texture>
                        <Texture name="LootSlot{i}Icon">
                            <Size><AbsDimension x="28" y="28"/></Size>
                            <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="3" y="0"/></Offset></Anchor></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="LootSlot{i}Text" text="" fontHeight="12" justifyH="LEFT">
                            <Size><AbsDimension x="165" y="28"/></Size>
                            <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="38" y="0"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
            </Button>
"#
        ));
    }

    xml.push_str(
        r#"
        </Frames>
    </Frame>
"#,
    );

    xml
}

pub fn loot_native_ui_system(
    mut gui_state: ResMut<GuiState>,
    mut state: ResMut<LootWindowState>,
    world_conn: Res<WorldConnection>,
    name_cache: Res<NameCache>,
    icon_cache: ResMut<IconCache>,
    mut gui_events: MessageReader<GuiInputEvent>,
) {
    if !gui_state.arena.by_name.contains_key("LootFrame") {
        gui_events.clear();
        return;
    }

    let Some(mut loot) = state.current.clone() else {
        let modified = set_visible(&mut gui_state, "LootFrame", false);
        gui_events.clear();
        if modified {
            reload(&mut gui_state);
        }
        return;
    };

    let Ok(guard) = world_conn.handle.lock() else {
        gui_events.clear();
        return;
    };
    let Some(handle) = guard.as_ref() else {
        gui_events.clear();
        return;
    };

    let mut close_requested = false;
    let mut money_taken = false;

    for ev in gui_events.read() {
        if ev.script != "OnClick" {
            continue;
        }
        match ev.widget_name.as_str() {
            "LootFrameCloseButton" => close_requested = true,
            "LootFrameLootAllButton" => {
                if loot.money > 0 {
                    let _ = handle.commands_tx.send(WorldCommand::LootMoney);
                    money_taken = true;
                }
                for item in &loot.items {
                    let _ = handle.commands_tx.send(WorldCommand::AutoStoreLootItem(item.slot));
                }
            }
            "LootFrameMoneyText" => {
                if loot.money > 0 {
                    let _ = handle.commands_tx.send(WorldCommand::LootMoney);
                    money_taken = true;
                }
            }
            name if name.starts_with("LootSlot") => {
                if let Some(idx) = name.strip_prefix("LootSlot").and_then(|s| s.parse::<usize>().ok()) {
                    if let Some(item) = loot.items.get(idx) {
                        let _ = handle.commands_tx.send(WorldCommand::AutoStoreLootItem(item.slot));
                    }
                }
            }
            _ => {}
        }
    }

    if money_taken {
        loot.money = 0;
        state.current = Some(loot.clone());
    }

    let mut modified = set_visible(&mut gui_state, "LootFrame", true);

    let money_text = if loot.money > 0 {
        let po = loot.money / 10000;
        let pa = (loot.money % 10000) / 100;
        let pc = loot.money % 100;
        format!("{po}po {pa}pa {pc}pc")
    } else {
        String::new()
    };
    modified |= set_text(&mut gui_state, "LootFrameMoneyText", &money_text);

    for i in 0..LOOT_SLOTS {
        let icon_name = format!("LootSlot{i}Icon");
        let text_name = format!("LootSlot{i}Text");
        let border_name = format!("LootSlot{i}Border");

        let Some(item) = loot.items.get(i) else {
            modified |= set_texture(&mut gui_state, &icon_name, "");
            modified |= set_text(&mut gui_state, &text_name, "");
            continue;
        };

        let item_info = name_cache.items.get(&item.item_id);
        if item_info.is_none() {
            let _ = handle.commands_tx.send(WorldCommand::QueryItem {
                entry: item.item_id,
                guid: loot.loot_guid,
            });
        }

        let (label, color, display_id) = match item_info {
            Some(info) => {
                let color = if item.is_quest_item {
                    (1.0, 0.84, 0.0, 1.0)
                } else {
                    quality_color(info.quality)
                };
                (format!("{} (x{})", info.name, item.count), color, Some(info.display_id))
            }
            None => ("Chargement...".to_string(), (0.7, 0.7, 0.7, 1.0), None),
        };

        modified |= set_text(&mut gui_state, &text_name, &label);
        modified |= set_color(&mut gui_state, &border_name, color);

        if let Some(display_id) = display_id {
            if let Some(icon) = icon_cache.get_item_icon_name(display_id) {
                let path = format!("Interface\\Icons\\{icon}");
                modified |= set_texture(&mut gui_state, &icon_name, &path);
            }
        } else {
            modified |= set_texture(&mut gui_state, &icon_name, "");
        }
    }

    if close_requested {
        let _ = handle.commands_tx.send(WorldCommand::LootRelease(loot.loot_guid));
        state.current = None;
        modified |= set_visible(&mut gui_state, "LootFrame", false);
    }

    if modified {
        reload(&mut gui_state);
    }
}
