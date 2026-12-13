//! Module `merchant_native` (TSK-459 phase 2) : remplacement natif FrameXML
//! de la fenêtre Marchand egui (`vendor_ui::vendor_ui_system`). `MerchantFrame`
//! est injecté dans le document unique `hud_native::HUD_FRAMEXML` (même
//! convention que `inventory_native`/`loot_native`) ; ce module se contente
//! d'en synchroniser le contenu et de router les clics.
//!
//! Écarts assumés par rapport à `vendor_ui.rs` :
//! - Onglet "Acheter" : pool fixe de 10 emplacements (au lieu d'une liste
//!   déroulante) -- idiome des autres listes à créneaux fixes de ce portage,
//!   faute de `ScrollFrame` dans `quest3d-gui`. Un marchand avec plus de 10
//!   articles verra les articles excédentaires simplement non affichés.
//! - Onglet "Vendre" : pool fixe de 16 emplacements correspondant au sac à
//!   dos (`ContainerFrame`), même limite déjà en vigueur côté inventaire.
//! - Pas d'infobulle nom/rareté au survol (pas de `GameTooltip`).
//! - Le halo doré 3D volumétrique (`render_npc_specialty_halo_system`) reste
//!   en egui : c'est un habillage de rendu monde (world-space overlay
//!   projeté par-dessus les PNJ), pas une fenêtre FrameXML, donc hors
//!   scope de ce ticket (même raisonnement que les nameplates 3D
//!   laissées en `bevy_egui` par TSK-454).

use bevy::prelude::*;
use quest3d_gui::{GuiInputEvent, GuiState};
use quest3d_net::world::WorldCommand;

use crate::gui_widget_sync::{reload, set_color, set_text, set_texture, set_visible};
use crate::icon_cache::IconCache;
use crate::net_entities::{NameCache, PlayerStats};
use crate::net_movement::WorldConnection;
use crate::vendor_ui::{format_money, VendorTab, VendorWindowState};

const BUY_SLOTS: usize = 10;
const SELL_SLOTS: usize = 16;

/// Couleurs de qualité WoW normalisées 0.0-1.0 (dupliquées, cf.
/// `loot_native::quality_color`, pour ne pas dépendre d'`egui::Color32`).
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

fn slot_xml(prefix: &str, i: usize) -> String {
    let y = -(i as i32) * 33;
    format!(
        r#"
                <Button name="{prefix}Slot{i}">
                    <Size><AbsDimension x="330" y="32"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="{y}"/></Offset></Anchor></Anchors>
                    <Layers>
                        <Layer level="BACKGROUND">
                            <Texture name="{prefix}Slot{i}Border" file="Interface\Buttons\UI-Quickslot2">
                                <Size><AbsDimension x="30" y="30"/></Size>
                                <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                            </Texture>
                            <Texture name="{prefix}Slot{i}Icon">
                                <Size><AbsDimension x="26" y="26"/></Size>
                                <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="2" y="0"/></Offset></Anchor></Anchors>
                            </Texture>
                        </Layer>
                        <Layer level="ARTWORK">
                            <FontString name="{prefix}Slot{i}Text" text="">
                                <Size><AbsDimension x="195" y="20"/></Size>
                                <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="36" y="0"/></Offset></Anchor></Anchors>
                            </FontString>
                            <FontString name="{prefix}Slot{i}Price" text="">
                                <Size><AbsDimension x="95" y="20"/></Size>
                                <Anchors><Anchor point="RIGHT"><Offset><AbsDimension x="-4" y="0"/></Offset></Anchor></Anchors>
                            </FontString>
                        </Layer>
                    </Layers>
                </Button>
"#
    )
}

pub fn merchant_framexml() -> String {
    let mut buy_slots = String::new();
    for i in 0..BUY_SLOTS {
        buy_slots.push_str(&slot_xml("MerchantBuy", i));
    }
    let mut sell_slots = String::new();
    for i in 0..SELL_SLOTS {
        sell_slots.push_str(&slot_xml("MerchantSell", i));
    }

    format!(
        r#"
    <!-- 11. MARCHAND (MerchantFrame, TSK-459 / TSK-467) --
         Textures officielles Blizzard 3.3.5a 4 quadrants (384x512). -->
    <Frame name="MerchantFrame" frameStrata="DIALOG" hidden="true" movable="true">
        <Size>
            <AbsDimension x="384" y="512"/>
        </Size>
        <Anchors>
            <Anchor point="TOPLEFT">
                <Offset>
                    <AbsDimension x="80" y="-140"/>
                </Offset>
            </Anchor>
        </Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <Texture name="MerchantFrameTopLeft" file="Interface\MerchantFrame\UI-Merchant-TopLeft">
                    <Size><AbsDimension x="256" y="256"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                </Texture>
                <Texture name="MerchantFrameTopRight" file="Interface\MerchantFrame\UI-Merchant-TopRight">
                    <Size><AbsDimension x="128" y="256"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="256" y="0"/></Offset></Anchor></Anchors>
                </Texture>
                <Texture name="MerchantFrameBotLeft" file="Interface\MerchantFrame\UI-Merchant-BotLeft">
                    <Size><AbsDimension x="256" y="256"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="-256"/></Offset></Anchor></Anchors>
                </Texture>
                <Texture name="MerchantFrameBotRight" file="Interface\MerchantFrame\UI-Merchant-BotRight">
                    <Size><AbsDimension x="128" y="256"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="256" y="-256"/></Offset></Anchor></Anchors>
                </Texture>
            </Layer>
            <Layer level="ARTWORK">
                <FontString name="MerchantFrameTitle" text="Marchand">
                    <Size><AbsDimension x="250" y="16"/></Size>
                    <Anchors><Anchor point="TOP"><Offset><AbsDimension x="-6" y="-18"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="MerchantFrameMoneyText" text="">
                    <Size><AbsDimension x="280" y="16"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="24" y="-52"/></Offset></Anchor></Anchors>
                </FontString>
            </Layer>
        </Layers>
        <Frames>
            <Button name="MerchantFrameCloseButton">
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
            <Button name="MerchantFrameBuyTabButton">
                <Size><AbsDimension x="120" y="24"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="24" y="-76"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="120" y="24"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="MerchantFrameBuyTabButtonText" text="Acheter"/></Layer>
                </Layers>
            </Button>
            <Button name="MerchantFrameSellTabButton">
                <Size><AbsDimension x="120" y="24"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="150" y="-76"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="120" y="24"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="MerchantFrameSellTabButtonText" text="Vendre"/></Layer>
                </Layers>
            </Button>
            <Frame name="MerchantBuyPanel" hidden="true">
                <Size><AbsDimension x="335" y="380"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="24" y="-110"/></Offset></Anchor></Anchors>
                <Frames>
{buy_slots}
                </Frames>
            </Frame>
            <Frame name="MerchantSellPanel" hidden="true">
                <Size><AbsDimension x="335" y="380"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="24" y="-110"/></Offset></Anchor></Anchors>
                <Frames>
{sell_slots}
                </Frames>
            </Frame>
        </Frames>
    </Frame>
"#
    )
}

pub fn merchant_native_ui_system(
    mut gui_state: ResMut<GuiState>,
    mut vendor_state: ResMut<VendorWindowState>,
    player_stats: Res<PlayerStats>,
    name_cache: Res<NameCache>,
    world_conn: Res<WorldConnection>,
    icon_cache: ResMut<IconCache>,
    mut gui_events: MessageReader<GuiInputEvent>,
    // TSK-928 : ne tourne qu'en famille `Merchant` native (`famille_native`, main.rs).
) {
    if !gui_state.arena.by_name.contains_key("MerchantFrame") {
        gui_events.clear();
        return;
    }

    if !vendor_state.open {
        gui_events.clear();
        let modified = set_visible(&mut gui_state, "MerchantFrame", false);
        if modified {
            reload(&mut gui_state);
        }
        return;
    }

    let vendor_guid = vendor_state.data.as_ref().map(|d| d.vendor_guid).unwrap_or(0);
    let mut close_requested = false;
    let mut buy_action: Option<(u32, u32, u32)> = None;
    let mut sell_action: Option<u64> = None;

    for ev in gui_events.read() {
        if ev.script != "OnClick" {
            continue;
        }
        match ev.widget_name.as_str() {
            "MerchantFrameCloseButton" => close_requested = true,
            "MerchantFrameBuyTabButton" => vendor_state.current_tab = VendorTab::Buy,
            "MerchantFrameSellTabButton" => vendor_state.current_tab = VendorTab::Sell,
            name if name.starts_with("MerchantBuySlot") => {
                if let Some(idx) = name.strip_prefix("MerchantBuySlot").and_then(|s| s.parse::<usize>().ok()) {
                    if let Some(item) = vendor_state.data.as_ref().and_then(|d| d.items.get(idx)) {
                        let player_money = player_stats.coinage.unwrap_or(0);
                        if player_money >= item.price_copper {
                            buy_action = Some((item.item_entry, item.slot, item.buy_count));
                        }
                    }
                }
            }
            name if name.starts_with("MerchantSellSlot") => {
                if let Some(idx) = name.strip_prefix("MerchantSellSlot").and_then(|s| s.parse::<usize>().ok()) {
                    if let Some(item_guid) = sellable_items(&player_stats, &name_cache).get(idx).copied() {
                        sell_action = Some(item_guid);
                    }
                }
            }
            _ => {}
        }
    }

    if close_requested {
        vendor_state.open = false;
        vendor_state.data = None;
        let modified = set_visible(&mut gui_state, "MerchantFrame", false);
        if modified {
            reload(&mut gui_state);
        }
        return;
    }

    if let (Some((item_entry, slot, count)), Ok(guard)) = (buy_action, world_conn.handle.lock()) {
        if let Some(handle) = guard.as_ref() {
            let _ = handle.commands_tx.send(WorldCommand::BuyVendorItem {
                vendor_guid,
                item_entry,
                slot,
                count,
            });
        }
    }
    if let (Some(item_guid), Ok(guard)) = (sell_action, world_conn.handle.lock()) {
        if let Some(handle) = guard.as_ref() {
            let _ = handle.commands_tx.send(WorldCommand::SellItem {
                vendor_guid,
                item_guid,
                count: 1,
            });
        }
    }

    let mut modified = set_visible(&mut gui_state, "MerchantFrame", true);

    let player_money = player_stats.coinage.unwrap_or(0);
    modified |= set_text(&mut gui_state, "MerchantFrameMoneyText", &format!("Votre Bourse : {}", format_money(player_money)));

    let is_buy = vendor_state.current_tab == VendorTab::Buy;
    modified |= set_visible(&mut gui_state, "MerchantBuyPanel", is_buy);
    modified |= set_visible(&mut gui_state, "MerchantSellPanel", !is_buy);

    let empty_items = Vec::new();
    let buy_items = vendor_state.data.as_ref().map(|d| &d.items).unwrap_or(&empty_items);
    for i in 0..BUY_SLOTS {
        let icon_name = format!("MerchantBuySlot{i}Icon");
        let text_name = format!("MerchantBuySlot{i}Text");
        let price_name = format!("MerchantBuySlot{i}Price");
        let border_name = format!("MerchantBuySlot{i}Border");

        let Some(item) = buy_items.get(i) else {
            modified |= set_texture(&mut gui_state, &icon_name, "");
            modified |= set_text(&mut gui_state, &text_name, "");
            modified |= set_text(&mut gui_state, &price_name, "");
            continue;
        };

        let item_info = name_cache.items.get(&item.item_entry);
        if item_info.is_none() {
            if let Ok(guard) = world_conn.handle.lock() {
                if let Some(handle) = guard.as_ref() {
                    let _ = handle.commands_tx.send(WorldCommand::QueryItem {
                        entry: item.item_entry,
                        guid: vendor_guid,
                    });
                }
            }
        }

        let can_afford = player_money >= item.price_copper;
        let (label, color, display_id) = match item_info {
            Some(info) => {
                let label = if item.buy_count > 1 {
                    format!("{} (x{})", info.name, item.buy_count)
                } else {
                    info.name.clone()
                };
                (label, quality_color(info.quality), Some(info.display_id))
            }
            None => ("Article en attente...".to_string(), (0.7, 0.7, 0.7, 1.0), None),
        };
        let color = if can_afford { color } else { (0.5, 0.5, 0.5, 1.0) };

        modified |= set_text(&mut gui_state, &text_name, &label);
        modified |= set_color(&mut gui_state, &border_name, color);
        modified |= set_text(&mut gui_state, &price_name, &format_money(item.price_copper));

        if let Some(display_id) = display_id {
            if let Some(icon) = icon_cache.get_item_icon_name(display_id) {
                let path = format!("Interface\\Icons\\{icon}");
                modified |= set_texture(&mut gui_state, &icon_name, &path);
            }
        } else {
            modified |= set_texture(&mut gui_state, &icon_name, "");
        }
    }

    let sell_guids = sellable_items(&player_stats, &name_cache);
    for i in 0..SELL_SLOTS {
        let icon_name = format!("MerchantSellSlot{i}Icon");
        let text_name = format!("MerchantSellSlot{i}Text");
        let price_name = format!("MerchantSellSlot{i}Price");
        let border_name = format!("MerchantSellSlot{i}Border");

        let Some(&item_guid) = sell_guids.get(i) else {
            modified |= set_texture(&mut gui_state, &icon_name, "");
            modified |= set_text(&mut gui_state, &text_name, "");
            modified |= set_text(&mut gui_state, &price_name, "");
            continue;
        };

        let entry = name_cache.item_guid_to_entry.get(&item_guid).copied();
        let count = name_cache.item_guid_to_count.get(&item_guid).copied().unwrap_or(1);
        let item_info = entry.and_then(|e| name_cache.items.get(&e));

        let (label, color, display_id) = match item_info {
            Some(info) => {
                let label = if count > 1 { format!("{} (x{count})", info.name) } else { info.name.clone() };
                (label, quality_color(info.quality), Some(info.display_id))
            }
            None => ("Objet en inventaire".to_string(), (0.7, 0.7, 0.7, 1.0), None),
        };

        modified |= set_text(&mut gui_state, &text_name, &label);
        modified |= set_color(&mut gui_state, &border_name, color);
        modified |= set_text(&mut gui_state, &price_name, "Vendre");

        if let Some(display_id) = display_id {
            if let Some(icon) = icon_cache.get_item_icon_name(display_id) {
                let path = format!("Interface\\Icons\\{icon}");
                modified |= set_texture(&mut gui_state, &icon_name, &path);
            }
        } else {
            modified |= set_texture(&mut gui_state, &icon_name, "");
        }
    }

    if modified {
        reload(&mut gui_state);
    }
}

/// Objets vendables du sac à dos (exclut la Pierre de foyer, cf. `vendor_ui.rs`).
fn sellable_items(player_stats: &PlayerStats, name_cache: &NameCache) -> Vec<u64> {
    player_stats
        .backpack_items
        .iter()
        .filter_map(|slot| *slot)
        .filter(|&guid| guid != 0)
        .filter(|guid| {
            let entry = name_cache.item_guid_to_entry.get(guid).copied();
            if entry == Some(6948) {
                return false;
            }
            if let Some(info) = entry.and_then(|e| name_cache.items.get(&e)) {
                if info.name.eq_ignore_ascii_case("Hearthstone") || info.name.eq_ignore_ascii_case("Pierre de foyer") {
                    return false;
                }
            }
            true
        })
        .collect()
}
