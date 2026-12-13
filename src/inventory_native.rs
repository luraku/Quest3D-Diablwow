//! Module `inventory_native` (TSK-454 étape 2.3) : remplacement natif FrameXML
//! du sac à dos egui (`inventory::inventory_ui_system`). `ContainerFrame` est
//! injecté dans le document unique `hud_native::HUD_FRAMEXML` (même contrainte
//! "document global unique" que `spellbook_native`, cf. TSK-443/TSK-444) ; ce
//! module se contente d'en synchroniser le contenu et de router les clics.
//! Pas de glisser-déposer natif : le système partagé `item_drag` (TSK-454
//! étape 2.4) est retiré par TSK-591, il ne fonctionnait plus (`OnDragStop`
//! arrive avant `OnReceiveDrag`) ; l'interface Lua passe par le curseur.
//!
//! Écarts assumés par rapport à `inventory.rs` (première passe native) :
//! - Pas d'infobulle (tooltip) sur survol -- `quest3d_gui` n'a pas encore de
//!   widget dédié (régression assumée, à traiter dans une étape ultérieure).
//! - Pas de menu contextuel (clic droit) ni de double-clic auto-équipement --
//!   le moteur d'input générique de `quest3d_gui` ne détecte que le clic
//!   simple et le glisser-déposer pour l'instant.
//! - Pas de dialogue de division de pile (Shift+clic) pour cette première
//!   passe.
//! - Les 4 sacs équipés n'affichent que leur icône (pas encore le contenu de
//!   leurs propres emplacements), identique au comportement `inventory.rs`.

use bevy::prelude::*;
use quest3d_gui::{GuiInputEvent, GuiState};

use crate::gui_widget_sync::{reload, set_text, set_texture, set_visible};
use crate::icon_cache::IconCache;
use crate::inventory::InventoryOpen;
use crate::net_entities::{NameCache, PlayerStats};

/// Nombre d'emplacements du sac à dos (backpack).
const BACKPACK_SLOTS: usize = 16;

/// Génère le bloc FrameXML `ContainerFrame` (sac à dos 16 emplacements + 4
/// sacs équipés + monnaie), à injecter dans `hud_native::HUD_FRAMEXML`.
pub fn container_framexml() -> String {
    let mut xml = String::new();
    xml.push_str(
        r#"
    <!-- 6. SAC A DOS (ContainerFrame, TSK-466) -- textures authentiques Blizzard -->
    <Frame name="ContainerFrame" frameStrata="DIALOG" hidden="true" movable="true">
        <Size>
            <AbsDimension x="256" y="256"/>
        </Size>
        <Anchors>
            <Anchor point="BOTTOMRIGHT">
                <Offset>
                    <AbsDimension x="-20" y="100"/>
                </Offset>
            </Anchor>
        </Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <Texture name="ContainerFrameBackground" file="Interface\ContainerFrame\UI-BackpackBackground">
                    <Size>
                        <AbsDimension x="256" y="256"/>
                    </Size>
                    <Anchors>
                        <Anchor point="TOPLEFT">
                            <Offset>
                                <AbsDimension x="0" y="0"/>
                            </Offset>
                        </Anchor>
                    </Anchors>
                </Texture>
            </Layer>
            <Layer level="ARTWORK">
                <FontString name="ContainerFrameTitle" text="Sac à dos">
                    <Size>
                        <AbsDimension x="140" y="14"/>
                    </Size>
                    <Anchors>
                        <Anchor point="TOPLEFT">
                            <Offset>
                                <AbsDimension x="48" y="-10"/>
                            </Offset>
                        </Anchor>
                    </Anchors>
                </FontString>
                <FontString name="ContainerFrameMoneyText" text="0po 0pa 0pc">
                    <Size>
                        <AbsDimension x="180" y="14"/>
                    </Size>
                    <Anchors>
                        <Anchor point="BOTTOMLEFT">
                            <Offset>
                                <AbsDimension x="42" y="10"/>
                            </Offset>
                        </Anchor>
                    </Anchors>
                </FontString>
            </Layer>
        </Layers>
        <Frames>
            <Button name="ContainerFrameCloseButton">
                <Size><AbsDimension x="32" y="32"/></Size>
                <Anchors><Anchor point="TOPRIGHT"><Offset><AbsDimension x="-4" y="-3"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="ARTWORK">
                        <Texture file="Interface\Buttons\UI-Panel-MinimizeButton-Up">
                            <Size><AbsDimension x="32" y="32"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                    </Layer>
                </Layers>
            </Button>
"#,
    );

    // Grille 4x4 des 16 emplacements du sac à dos (alignée sur UI-Backpack-Background).
    for row in 0..4 {
        for col in 0..4 {
            let slot_idx = row * 4 + col;
            let x = 46 + col * 43;
            let y = -64 - row * 42;
            xml.push_str(&format!(
                r#"
            <Button name="ContainerSlot{slot_idx}">
                <Size><AbsDimension x="37" y="37"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="{x}" y="{y}"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Quickslot2">
                            <Size><AbsDimension x="37" y="37"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                        <Texture name="ContainerSlot{slot_idx}Icon">
                            <Size><AbsDimension x="33" y="33"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="ContainerSlot{slot_idx}Count" text="">
                            <Size><AbsDimension x="33" y="12"/></Size>
                            <Anchors><Anchor point="BOTTOMRIGHT"><Offset><AbsDimension x="0" y="2"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
            </Button>
"#
            ));
        }
    }

    // Rangée des 4 sacs équipés (y = -228).
    for bag_idx in 0..4 {
        let x = 46 + bag_idx * 43;
        xml.push_str(&format!(
            r#"
            <Button name="ContainerBagSlot{bag_idx}">
                <Size><AbsDimension x="37" y="37"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="{x}" y="-228"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\PaperDoll\UI-PaperDoll-Slot-Bag">
                            <Size><AbsDimension x="37" y="37"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                        <Texture name="ContainerBagSlot{bag_idx}Icon">
                            <Size><AbsDimension x="33" y="33"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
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

pub fn container_native_ui_system(
    mut gui_state: ResMut<GuiState>,
    mut open: ResMut<InventoryOpen>,
    player_stats: Res<PlayerStats>,
    name_cache: Res<NameCache>,
    icon_cache: ResMut<IconCache>,
    mut gui_events: MessageReader<GuiInputEvent>,
) {
    if !gui_state.arena.by_name.contains_key("ContainerFrame") {
        gui_events.clear();
        return;
    }

    for ev in gui_events.read() {
        if ev.script == "OnClick" {
            if ev.widget_name == "ContainerFrameCloseButton" {
                open.0 = false;
            } else if ev.widget_name == "MainMenuBarBackpackButton" {
                open.0 = !open.0;
            }
        }
    }

    let visible = open.0;
    let mut modified = set_visible(&mut gui_state, "ContainerFrame", visible);
    if !visible {
        if modified {
            reload(&mut gui_state);
        }
        return;
    }

    for slot_idx in 0..BACKPACK_SLOTS {
        let item_guid = player_stats.backpack_items.get(slot_idx).copied().flatten();
        let has_item = item_guid.is_some() && item_guid != Some(0);
        let icon_name = format!("ContainerSlot{slot_idx}Icon");
        let count_name = format!("ContainerSlot{slot_idx}Count");

        if !has_item {
            modified |= set_texture(&mut gui_state, &icon_name, "");
            modified |= set_text(&mut gui_state, &count_name, "");
            continue;
        }

        let guid = item_guid.unwrap();
        let entry = name_cache
            .item_guid_to_entry
            .get(&guid)
            .or_else(|| name_cache.item_guid_to_entry.get(&(guid & 0xFFFF_FFFF)))
            .copied();
        let item_info = entry.and_then(|e| name_cache.items.get(&e));
        let stack_count = name_cache
            .item_guid_to_count
            .get(&guid)
            .or_else(|| name_cache.item_guid_to_count.get(&(guid & 0xFFFF_FFFF)))
            .copied()
            .unwrap_or(1);

        if let Some(info) = item_info {
            if let Some(icon) = icon_cache.get_item_icon_name(info.display_id) {
                let path = format!("Interface\\Icons\\{icon}");
                modified |= set_texture(&mut gui_state, &icon_name, &path);
            }
        }
        let count_text = if stack_count > 1 { format!("{stack_count}") } else { String::new() };
        modified |= set_text(&mut gui_state, &count_name, &count_text);
    }

    for bag_idx in 0..4 {
        let has_bag = player_stats.bag_items.get(bag_idx).copied().flatten().is_some_and(|g| g != 0);
        let icon_name = format!("ContainerBagSlot{bag_idx}Icon");
        let path = if has_bag { "Interface\\Icons\\INV_Misc_Bag_08" } else { "" };
        modified |= set_texture(&mut gui_state, &icon_name, path);
    }

    let copper_total = player_stats.coinage.unwrap_or(0);
    let gold = copper_total / 10000;
    let silver = (copper_total % 10000) / 100;
    let copper = copper_total % 100;
    modified |= set_text(&mut gui_state, "ContainerFrameMoneyText", &format!("{gold}po {silver}pa {copper}pc"));

    if modified {
        reload(&mut gui_state);
    }
}
