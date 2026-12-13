//! Module `bank_native` (TSK-489) : rendu FrameXML natif de la banque
//! personnelle (`BankFrame`) et du coffre de guilde (`GuildBankFrame`),
//! injectés dans le document unique `hud_native::HUD_FRAMEXML` (même
//! contrainte "document global unique" que les autres portages natifs, cf.
//! TSK-443/444/454).
//!
//! Écarts assumés (première passe native, même limitations que
//! `inventory_native.rs`) :
//! - Pas de glisser-déposer entre banque et sac à dos (dépôt/retrait) --
//!   seule la consultation (icônes + décompte) est câblée pour cette
//!   première passe.
//! - Coffre de guilde : un seul onglet actif à la fois, achat d'onglet et
//!   dépôt/retrait d'objets (`CMSG_GUILD_BANK_SWAP_ITEMS`) non câblés (hors
//!   périmètre TSK-489 -- cf. ticket), seuls la navigation entre onglets et
//!   le dépôt/retrait d'argent le sont.

use bevy::prelude::*;
use quest3d_gui::{GuiInputEvent, GuiState};

use crate::bank_ui::{BankWindowState, GuildBankWindowState};
use crate::gui_widget_sync::{reload, set_text, set_texture, set_visible};
use crate::icon_cache::IconCache;
use crate::net_entities::{NameCache, PlayerStats};
use crate::net_movement::WorldConnection;
use quest3d_net::world::WorldCommand;

const BANK_SLOTS: usize = 28;
const BANK_BAG_SLOTS: usize = 7;
const GUILD_BANK_SLOTS: usize = 14;
const GUILD_BANK_TABS: usize = 6;

/// FrameXML `BankFrame` (banque personnelle) -- grille de 28 emplacements +
/// 7 emplacements de sacs de banque.
pub fn bank_framexml() -> String {
    let mut xml = String::new();
    xml.push_str(
        r#"
    <!-- BANQUE PERSONNELLE (BankFrame, TSK-489) -->
    <Frame name="BankFrame" frameStrata="DIALOG" hidden="true" movable="true">
        <Size><AbsDimension x="336" y="384"/></Size>
        <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="120" y="-140"/></Offset></Anchor></Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <Texture name="BankFrameBackground" file="Interface\ContainerFrame\UI-BackpackBackground">
                    <Size><AbsDimension x="336" y="384"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                </Texture>
            </Layer>
            <Layer level="ARTWORK">
                <FontString name="BankFrameTitle" text="Banque">
                    <Size><AbsDimension x="140" y="14"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="48" y="-10"/></Offset></Anchor></Anchors>
                </FontString>
            </Layer>
        </Layers>
        <Frames>
            <Button name="BankFrameCloseButton">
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

    // Grille 7x4 des 28 emplacements de banque.
    for row in 0..4 {
        for col in 0..7 {
            let slot_idx = row * 7 + col;
            let x = 20 + col * 43;
            let y = -64 - row * 42;
            xml.push_str(&format!(
                r#"
            <Button name="BankSlot{slot_idx}">
                <Size><AbsDimension x="37" y="37"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="{x}" y="{y}"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Quickslot2">
                            <Size><AbsDimension x="37" y="37"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                        <Texture name="BankSlot{slot_idx}Icon">
                            <Size><AbsDimension x="33" y="33"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="BankSlot{slot_idx}Count" text="">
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

    // Rangée des 7 emplacements de sacs de banque (y = -256).
    for bag_idx in 0..BANK_BAG_SLOTS {
        let x = 20 + bag_idx * 43;
        xml.push_str(&format!(
            r#"
            <Button name="BankBagSlot{bag_idx}">
                <Size><AbsDimension x="37" y="37"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="{x}" y="-256"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\PaperDoll\UI-PaperDoll-Slot-Bag">
                            <Size><AbsDimension x="37" y="37"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                        <Texture name="BankBagSlot{bag_idx}Icon">
                            <Size><AbsDimension x="33" y="33"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                    </Layer>
                </Layers>
            </Button>
"#
        ));
    }

    // Bouton d'achat du prochain emplacement de sac de banque.
    xml.push_str(
        r#"
            <Button name="BankBuySlotButton">
                <Size><AbsDimension x="150" y="24"/></Size>
                <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="20" y="10"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="150" y="24"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                            <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="BankBuySlotButtonText" text="Acheter un emplacement"/></Layer>
                </Layers>
            </Button>
        </Frames>
    </Frame>
"#,
    );

    xml
}

/// FrameXML `GuildBankFrame` (coffre de guilde) -- argent, navigation entre
/// onglets, grille de 14 emplacements (2x7, taille d'onglet WotLK).
pub fn guild_bank_framexml() -> String {
    let mut xml = String::new();
    xml.push_str(
        r#"
    <!-- COFFRE DE GUILDE (GuildBankFrame, TSK-489) -->
    <Frame name="GuildBankFrame" frameStrata="DIALOG" hidden="true" movable="true">
        <Size><AbsDimension x="336" y="384"/></Size>
        <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="200" y="-140"/></Offset></Anchor></Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <Texture name="GuildBankFrameBackground" file="Interface\ContainerFrame\UI-BackpackBackground">
                    <Size><AbsDimension x="336" y="384"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                </Texture>
            </Layer>
            <Layer level="ARTWORK">
                <FontString name="GuildBankFrameTitle" text="Coffre de guilde">
                    <Size><AbsDimension x="200" y="14"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="48" y="-10"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="GuildBankFrameMoneyText" text="0po 0pa 0pc">
                    <Size><AbsDimension x="180" y="14"/></Size>
                    <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="20" y="46"/></Offset></Anchor></Anchors>
                </FontString>
            </Layer>
        </Layers>
        <Frames>
            <Button name="GuildBankFrameCloseButton">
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

    // Onglets (boutons numérotés 0..GUILD_BANK_TABS).
    for tab in 0..GUILD_BANK_TABS {
        let x = 24 + tab * 44;
        xml.push_str(&format!(
            r#"
            <Button name="GuildBankTab{tab}Button">
                <Size><AbsDimension x="40" y="24"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="{x}" y="-40"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="40" y="24"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                            <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="GuildBankTab{tab}ButtonText" text="{tab}"/></Layer>
                </Layers>
            </Button>
"#
        ));
    }

    // Grille 7x2 des 14 emplacements de l'onglet actif.
    for row in 0..2 {
        for col in 0..7 {
            let slot_idx = row * 7 + col;
            let x = 20 + col * 43;
            let y = -76 - row * 42;
            xml.push_str(&format!(
                r#"
            <Button name="GuildBankSlot{slot_idx}">
                <Size><AbsDimension x="37" y="37"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="{x}" y="{y}"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Quickslot2">
                            <Size><AbsDimension x="37" y="37"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                        <Texture name="GuildBankSlot{slot_idx}Icon">
                            <Size><AbsDimension x="33" y="33"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="GuildBankSlot{slot_idx}Count" text="">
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

    // Dépôt/retrait d'argent (montant fixe -- pas de champ texte pour cette
    // première passe, cf. commentaire de module).
    xml.push_str(
        r#"
            <Button name="GuildBankDepositMoneyButton">
                <Size><AbsDimension x="150" y="24"/></Size>
                <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="20" y="16"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="150" y="24"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                            <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="GuildBankDepositMoneyButtonText" text="Déposer 1po"/></Layer>
                </Layers>
            </Button>
            <Button name="GuildBankWithdrawMoneyButton">
                <Size><AbsDimension x="150" y="24"/></Size>
                <Anchors><Anchor point="BOTTOMRIGHT"><Offset><AbsDimension x="-20" y="16"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="150" y="24"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                            <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="GuildBankWithdrawMoneyButtonText" text="Retirer 1po"/></Layer>
                </Layers>
            </Button>
        </Frames>
    </Frame>
"#,
    );

    xml
}

fn format_money(copper: u32) -> String {
    let gold = copper / 10000;
    let silver = (copper % 10000) / 100;
    let cop = copper % 100;
    format!("{gold}po {silver}pa {cop}pc")
}

pub fn bank_native_ui_system(
    mut gui_state: ResMut<GuiState>,
    mut bank_state: ResMut<BankWindowState>,
    player_stats: Res<PlayerStats>,
    name_cache: Res<NameCache>,
    icon_cache: ResMut<IconCache>,
    world_conn: Res<WorldConnection>,
    mut gui_events: MessageReader<GuiInputEvent>,
    // TSK-928 : ne tourne qu'en famille `Bank` native (`famille_native`, main.rs).
) {
    if !gui_state.arena.by_name.contains_key("BankFrame") {
        gui_events.clear();
        return;
    }

    let mut buy_slot = false;
    for ev in gui_events.read() {
        if ev.script != "OnClick" {
            continue;
        }
        match ev.widget_name.as_str() {
            "BankFrameCloseButton" => bank_state.open = false,
            "BankBuySlotButton" => buy_slot = true,
            _ => {}
        }
    }

    if buy_slot {
        if let Ok(guard) = world_conn.handle.lock() {
            if let Some(handle) = guard.as_ref() {
                let _ = handle.commands_tx.send(WorldCommand::BuyBankSlot(bank_state.banker_guid));
            }
        }
    }

    let visible = bank_state.open;
    let mut modified = set_visible(&mut gui_state, "BankFrame", visible);
    if !visible {
        if modified {
            reload(&mut gui_state);
        }
        return;
    }

    for slot_idx in 0..BANK_SLOTS {
        let item_guid = player_stats.bank_items.get(slot_idx).copied().flatten();
        let has_item = item_guid.is_some() && item_guid != Some(0);
        let icon_name = format!("BankSlot{slot_idx}Icon");
        let count_name = format!("BankSlot{slot_idx}Count");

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

    for bag_idx in 0..BANK_BAG_SLOTS {
        let has_bag = player_stats.bank_bag_items.get(bag_idx).copied().flatten().is_some_and(|g| g != 0);
        let icon_name = format!("BankBagSlot{bag_idx}Icon");
        let path = if has_bag { "Interface\\Icons\\INV_Misc_Bag_08" } else { "" };
        modified |= set_texture(&mut gui_state, &icon_name, path);
    }

    if modified {
        reload(&mut gui_state);
    }
}

pub fn guild_bank_native_ui_system(
    mut gui_state: ResMut<GuiState>,
    mut guild_bank_state: ResMut<GuildBankWindowState>,
    name_cache: Res<NameCache>,
    icon_cache: ResMut<IconCache>,
    world_conn: Res<WorldConnection>,
    mut active_tab: Local<u8>,
    mut gui_events: MessageReader<GuiInputEvent>,
) {
    if !gui_state.arena.by_name.contains_key("GuildBankFrame") {
        gui_events.clear();
        return;
    }

    let vault_guid = guild_bank_state.vault_guid;
    let mut deposit_money = false;
    let mut withdraw_money = false;
    let mut query_tab: Option<u8> = None;

    for ev in gui_events.read() {
        if ev.script != "OnClick" {
            continue;
        }
        match ev.widget_name.as_str() {
            "GuildBankFrameCloseButton" => {
                guild_bank_state.fermer();
            }
            "GuildBankDepositMoneyButton" => deposit_money = true,
            "GuildBankWithdrawMoneyButton" => withdraw_money = true,
            name if name.starts_with("GuildBankTab") && name.ends_with("Button") => {
                if let Some(tab_id) = name.strip_prefix("GuildBankTab").and_then(|s| s.strip_suffix("Button")).and_then(|s| s.parse::<u8>().ok()) {
                    *active_tab = tab_id;
                    query_tab = Some(tab_id);
                }
            }
            _ => {}
        }
    }

    if let Ok(guard) = world_conn.handle.lock() {
        if let Some(handle) = guard.as_ref() {
            // TSK-489 -- montants fixes (1 pièce d'or) pour cette première
            // passe native, cf. commentaire de module.
            if deposit_money {
                let _ = handle.commands_tx.send(WorldCommand::GuildBankDepositMoney { vault_guid, amount: 10000 });
            }
            if withdraw_money {
                let _ = handle.commands_tx.send(WorldCommand::GuildBankWithdrawMoney { vault_guid, amount: 10000 });
            }
            if let Some(tab_id) = query_tab {
                let _ = handle.commands_tx.send(WorldCommand::GuildBankQueryTab { vault_guid, tab_id, full_update: true });
            }
        }
    }

    let visible = guild_bank_state.open;
    let mut modified = set_visible(&mut gui_state, "GuildBankFrame", visible);
    if !visible {
        if modified {
            reload(&mut gui_state);
        }
        return;
    }

    let copper_total = guild_bank_state.data.as_ref().map(|d| d.money as u32).unwrap_or(0);
    modified |= set_text(&mut gui_state, "GuildBankFrameMoneyText", &format_money(copper_total));

    for slot_idx in 0..GUILD_BANK_SLOTS {
        let slot = guild_bank_state.data.as_ref().and_then(|d| d.items.iter().find(|s| s.slot_id as usize == slot_idx));
        let icon_name = format!("GuildBankSlot{slot_idx}Icon");
        let count_name = format!("GuildBankSlot{slot_idx}Count");

        let Some(slot) = slot.filter(|s| s.item_entry != 0) else {
            modified |= set_texture(&mut gui_state, &icon_name, "");
            modified |= set_text(&mut gui_state, &count_name, "");
            continue;
        };

        if let Some(info) = name_cache.items.get(&slot.item_entry) {
            if let Some(icon) = icon_cache.get_item_icon_name(info.display_id) {
                let path = format!("Interface\\Icons\\{icon}");
                modified |= set_texture(&mut gui_state, &icon_name, &path);
            }
        }
        let count_text = if slot.stack_count > 1 { format!("{}", slot.stack_count) } else { String::new() };
        modified |= set_text(&mut gui_state, &count_name, &count_text);
    }

    if modified {
        reload(&mut gui_state);
    }
}
