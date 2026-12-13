//! Module `mail_native` (TSK-454 étape 2.5) : remplacement natif FrameXML de
//! la boîte aux lettres egui (`mail_ui::mail_ui_system`). `MailFrame` est
//! injecté dans le document unique `hud_native::HUD_FRAMEXML` (même
//! contrainte "document global unique" que les autres portages natifs, cf.
//! TSK-443/444/454). Ce module ne fait que synchroniser le contenu et router
//! les clics ; `MailWindowState` (ouverture/données `MailList`, déclenchée
//! par l'interaction avec le GameObject boîte aux lettres) reste dans
//! `mail_ui.rs`, inchangé.
//!
//! Écarts assumés par rapport à `mail_ui.rs` (première passe native) :
//! - Boîte de réception paginée par blocs de `MAIL_SLOTS` courriers (pas de
//!   `ScrollFrame` défilant -- `quest3d_gui` n'a pas encore de rendu pour ce
//!   `WidgetKind`, même limite que `SpellBookFrame`/`ContainerFrame`).
//! - Un seul objet joint pris en charge par courrier reçu (le premier de
//!   `attachments`) -- régression assumée, un courrier avec plusieurs objets
//!   joints nécessite plusieurs clics/rechargements successifs.
//! - Pas de pièce jointe à l'envoi (`SendMail` sans `item_guids`) -- l'ancien
//!   sélecteur egui manuel n'a pas d'équivalent avec les widgets actuels
//!   (pas de galerie d'icônes cliquables générique) ; le glisser-déposer vers
//!   un slot d'attachement dédié est laissé pour une étape ultérieure.
//! - Montant joint saisi en trois champs texte (or/argent/cuivre) parsés en
//!   `u32`, faute d'équivalent natif à `egui::DragValue`.

use bevy::prelude::*;
use quest3d_gui::{GuiInputEvent, GuiState};

use crate::gui_widget_sync::{reload, set_text, set_texture, set_visible};
use crate::icon_cache::IconCache;
use crate::mail_ui::{MailTab, MailWindowState};
use crate::net_entities::NameCache;
use crate::net_movement::WorldConnection;
use quest3d_net::world::WorldCommand;

const MAIL_SLOTS: usize = 6;

fn mail_slot_xml(i: usize, y: i32) -> String {
    format!(
        r#"
                <Frame name="MailSlot{i}" hidden="true">
                    <Size><AbsDimension x="335" y="50"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="{y}"/></Offset></Anchor></Anchors>
                    <Layers>
                        <Layer level="BACKGROUND">
                            <Texture file="Interface\Tooltips\UI-Tooltip-Background" sliceBorder="8">
                                <Size><AbsDimension x="335" y="50"/></Size>
                                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                                <Color r="0.03" g="0.04" b="0.06" a="0.75"/>
                            </Texture>
                        </Layer>
                        <Layer level="ARTWORK">
                            <FontString name="MailSlot{i}Subject" text="">
                                <Size><AbsDimension x="200" y="16"/></Size>
                                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="6" y="-6"/></Offset></Anchor></Anchors>
                            </FontString>
                            <FontString name="MailSlot{i}Sender" text="">
                                <Size><AbsDimension x="200" y="14"/></Size>
                                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="6" y="-26"/></Offset></Anchor></Anchors>
                            </FontString>
                        </Layer>
                    </Layers>
                    <Frames>
                        <Button name="MailSlot{i}MoneyButton" hidden="true">
                            <Size><AbsDimension x="85" y="20"/></Size>
                            <Anchors><Anchor point="TOPRIGHT"><Offset><AbsDimension x="-44" y="-14"/></Offset></Anchor></Anchors>
                            <Layers>
                                <Layer level="BACKGROUND">
                                    <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="6">
                                        <Size><AbsDimension x="85" y="20"/></Size>
                                        <Anchors><Anchor point="CENTER"/></Anchors>
                                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                                    </Texture>
                                </Layer>
                                <Layer level="ARTWORK"><FontString name="MailSlot{i}MoneyText" text=""/></Layer>
                            </Layers>
                        </Button>
                        <Button name="MailSlot{i}ItemButton" hidden="true">
                            <Size><AbsDimension x="34" y="34"/></Size>
                            <Anchors><Anchor point="TOPRIGHT"><Offset><AbsDimension x="-6" y="-8"/></Offset></Anchor></Anchors>
                            <Layers><Layer level="BACKGROUND"><Texture name="MailSlot{i}ItemIcon"/></Layer></Layers>
                        </Button>
                    </Frames>
                </Frame>
"#
    )
}

/// Génère le bloc FrameXML `MailFrame` (onglets Boîte de réception / Envoyer,
/// `MAIL_SLOTS` courriers paginés, formulaire d'envoi), à injecter dans
/// `hud_native::HUD_FRAMEXML`.
pub fn mail_framexml() -> String {
    let mut xml = String::new();
    xml.push_str(
        r#"
    <!-- 8. BOITE AUX LETTRES (MailFrame, TSK-454 / TSK-467) --
         Fond 9-slice UI-DialogBox-Background et icône officielle INV_Letter_15. -->
    <Frame name="MailFrame" frameStrata="DIALOG" hidden="true" movable="true">
        <Size>
            <AbsDimension x="384" y="512"/>
        </Size>
        <Anchors>
            <Anchor point="TOPLEFT">
                <Offset>
                    <AbsDimension x="100" y="-160"/>
                </Offset>
            </Anchor>
        </Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <Texture name="MailFrameBg" file="Interface\DialogFrame\UI-DialogBox-Background" sliceBorder="16">
                    <Size><AbsDimension x="384" y="512"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                    <Color r="0.06" g="0.06" b="0.08" a="0.95"/>
                </Texture>
                <Texture name="MailFramePortrait" file="Interface\Icons\INV_Letter_15">
                    <Size><AbsDimension x="40" y="40"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="8" y="-6"/></Offset></Anchor></Anchors>
                </Texture>
            </Layer>
            <Layer level="ARTWORK">
                <FontString name="MailFrameTitle" text="Boîte aux lettres">
                    <Size>
                        <AbsDimension x="250" y="16"/>
                    </Size>
                    <Anchors>
                        <Anchor point="TOP">
                            <Offset>
                                <AbsDimension x="0" y="-18"/>
                            </Offset>
                        </Anchor>
                    </Anchors>
                </FontString>
            </Layer>
        </Layers>
        <Frames>
            <Button name="MailFrameCloseButton">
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
            <Button name="MailTabInboxButton">
                <Size><AbsDimension x="130" y="24"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="24" y="-50"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="130" y="24"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="MailTabInboxButtonText" text="Réception"/></Layer>
                </Layers>
            </Button>
            <Button name="MailTabSendButton">
                <Size><AbsDimension x="130" y="24"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="160" y="-50"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="130" y="24"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="MailTabSendButtonText" text="Envoyer"/></Layer>
                </Layers>
            </Button>

            <Frame name="MailInboxContainer" hidden="true">
                <Size><AbsDimension x="335" y="380"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="24" y="-80"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="ARTWORK">
                        <FontString name="MailInboxEmptyText" text="" hidden="true">
                            <Size><AbsDimension x="330" y="16"/></Size>
                            <Anchors><Anchor point="TOP"><Offset><AbsDimension x="0" y="-100"/></Offset></Anchor></Anchors>
                        </FontString>
                        <FontString name="MailInboxPageText" text="">
                            <Size><AbsDimension x="120" y="16"/></Size>
                            <Anchors><Anchor point="BOTTOM"><Offset><AbsDimension x="0" y="4"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
                <Frames>
                    <Button name="MailInboxPrevButton">
                        <Size><AbsDimension x="70" y="22"/></Size>
                        <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                        <Layers>
                            <Layer level="BACKGROUND">
                                <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                                    <Size><AbsDimension x="70" y="22"/></Size>
                                    <Anchors><Anchor point="CENTER"/></Anchors>
                                <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                            </Texture>
                            </Layer>
                            <Layer level="ARTWORK"><FontString name="MailInboxPrevButtonText" text="< Préc."/></Layer>
                        </Layers>
                    </Button>
                    <Button name="MailInboxNextButton">
                        <Size><AbsDimension x="70" y="22"/></Size>
                        <Anchors><Anchor point="BOTTOMRIGHT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                        <Layers>
                            <Layer level="BACKGROUND">
                                <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                                    <Size><AbsDimension x="70" y="22"/></Size>
                                    <Anchors><Anchor point="CENTER"/></Anchors>
                                <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                            </Texture>
                            </Layer>
                            <Layer level="ARTWORK"><FontString name="MailInboxNextButtonText" text="Suiv. >"/></Layer>
                        </Layers>
                    </Button>
"#,
    );

    for i in 0..MAIL_SLOTS {
        xml.push_str(&mail_slot_xml(i, -(i as i32) * 54));
    }

    xml.push_str(
        r#"
                </Frames>
            </Frame>

            <Frame name="MailSendContainer" hidden="true">
                <Size><AbsDimension x="335" y="380"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="24" y="-80"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="ARTWORK">
                        <FontString name="MailSendRecipientLabel" text="Destinataire :">
                            <Size><AbsDimension x="100" y="16"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="-2"/></Offset></Anchor></Anchors>
                        </FontString>
                        <FontString name="MailSendSubjectLabel" text="Sujet :">
                            <Size><AbsDimension x="100" y="16"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="-32"/></Offset></Anchor></Anchors>
                        </FontString>
                        <FontString name="MailSendBodyLabel" text="Message :">
                            <Size><AbsDimension x="100" y="16"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="-62"/></Offset></Anchor></Anchors>
                        </FontString>
                        <FontString name="MailSendMoneyLabel" text="Argent joint (or / argent / cuivre) :">
                            <Size><AbsDimension x="260" y="16"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="-206"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
                <Frames>
                    <EditBox name="MailSendRecipientBox">
                        <Size><AbsDimension x="220" y="22"/></Size>
                        <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="105" y="0"/></Offset></Anchor></Anchors>
                        <FontString text=""/>
                    </EditBox>
                    <EditBox name="MailSendSubjectBox">
                        <Size><AbsDimension x="220" y="22"/></Size>
                        <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="105" y="-30"/></Offset></Anchor></Anchors>
                        <FontString text=""/>
                    </EditBox>
                    <EditBox name="MailSendBodyBox">
                        <Size><AbsDimension x="325" y="110"/></Size>
                        <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="-84"/></Offset></Anchor></Anchors>
                        <FontString text=""/>
                    </EditBox>
                    <EditBox name="MailSendGoldBox">
                        <Size><AbsDimension x="70" y="22"/></Size>
                        <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="-228"/></Offset></Anchor></Anchors>
                        <FontString text=""/>
                    </EditBox>
                    <EditBox name="MailSendSilverBox">
                        <Size><AbsDimension x="70" y="22"/></Size>
                        <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="80" y="-228"/></Offset></Anchor></Anchors>
                        <FontString text=""/>
                    </EditBox>
                    <EditBox name="MailSendCopperBox">
                        <Size><AbsDimension x="70" y="22"/></Size>
                        <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="160" y="-228"/></Offset></Anchor></Anchors>
                        <FontString text=""/>
                    </EditBox>
                    <Button name="MailSendButton">
                        <Size><AbsDimension x="140" y="24"/></Size>
                        <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="0" y="4"/></Offset></Anchor></Anchors>
                        <Layers>
                            <Layer level="BACKGROUND">
                                <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                                    <Size><AbsDimension x="140" y="24"/></Size>
                                    <Anchors><Anchor point="CENTER"/></Anchors>
                                <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                            </Texture>
                            </Layer>
                            <Layer level="ARTWORK"><FontString name="MailSendButtonText" text="Envoyer"/></Layer>
                        </Layers>
                    </Button>
                </Frames>
            </Frame>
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

pub fn mail_native_ui_system(
    mut gui_state: ResMut<GuiState>,
    mut mail_state: ResMut<MailWindowState>,
    name_cache: Res<NameCache>,
    icon_cache: ResMut<IconCache>,
    world_conn: Res<WorldConnection>,
    mut page: Local<usize>,
    mut gui_events: MessageReader<GuiInputEvent>,
    // TSK-928 : ne tourne qu'en famille `Mail` native (`famille_native`, main.rs).
) {
    if !gui_state.arena.by_name.contains_key("MailFrame") {
        gui_events.clear();
        return;
    }

    let mailbox_guid = mail_state.mailbox_guid;
    let mut take_money: Option<u32> = None;
    let mut take_item: Option<(u32, u32)> = None;
    let mut send_action = false;

    for ev in gui_events.read() {
        if ev.script != "OnClick" {
            continue;
        }
        match ev.widget_name.as_str() {
            "MailFrameCloseButton" => {
                mail_state.open = false;
                mail_state.data = None;
            }
            "MailTabInboxButton" => {
                mail_state.current_tab = MailTab::Inbox;
            }
            "MailTabSendButton" => {
                mail_state.current_tab = MailTab::Send;
            }
            "MailInboxPrevButton" => {
                *page = page.saturating_sub(1);
            }
            "MailInboxNextButton" => {
                *page += 1;
            }
            "MailSendButton" => {
                send_action = true;
            }
            name if name.starts_with("MailSlot") && name.ends_with("MoneyButton") => {
                if let Some(idx) = parse_slot_index(name, "MoneyButton") {
                    if let Some(data) = &mail_state.data {
                        if let Some(msg) = data.messages.get(*page * MAIL_SLOTS + idx) {
                            take_money = Some(msg.message_id);
                        }
                    }
                }
            }
            name if name.starts_with("MailSlot") && name.ends_with("ItemButton") => {
                if let Some(idx) = parse_slot_index(name, "ItemButton") {
                    if let Some(data) = &mail_state.data {
                        if let Some(msg) = data.messages.get(*page * MAIL_SLOTS + idx) {
                            if let Some(att) = msg.attachments.first() {
                                take_item = Some((msg.message_id, att.item_guid_low));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let visible = mail_state.open;
    let mut modified = set_visible(&mut gui_state, "MailFrame", visible);
    if !visible {
        if modified {
            reload(&mut gui_state);
        }
        return;
    }

    let inbox_active = mail_state.current_tab == MailTab::Inbox;
    modified |= set_visible(&mut gui_state, "MailInboxContainer", inbox_active);
    modified |= set_visible(&mut gui_state, "MailSendContainer", !inbox_active);

    if inbox_active {
        let total = mail_state.data.as_ref().map(|d| d.messages.len()).unwrap_or(0);
        let total_pages = total.div_ceil(MAIL_SLOTS).max(1);
        if *page >= total_pages {
            *page = total_pages - 1;
        }
        modified |= set_text(&mut gui_state, "MailInboxEmptyText", if total == 0 { "Votre boîte de réception est vide." } else { "" });
        modified |= set_visible(&mut gui_state, "MailInboxEmptyText", total == 0);
        modified |= set_text(&mut gui_state, "MailInboxPageText", &format!("Page {}/{}", *page + 1, total_pages));

        let page_start = *page * MAIL_SLOTS;
        for i in 0..MAIL_SLOTS {
            let slot_name = format!("MailSlot{i}");
            let msg = mail_state.data.as_ref().and_then(|d| d.messages.get(page_start + i));
            modified |= set_visible(&mut gui_state, &slot_name, msg.is_some());
            let Some(msg) = msg else { continue };

            let subject = if msg.subject.is_empty() { "(sans sujet)" } else { &msg.subject };
            modified |= set_text(&mut gui_state, &format!("{slot_name}Subject"), subject);
            modified |= set_text(&mut gui_state, &format!("{slot_name}Sender"), &format!("De : 0x{:X}", msg.sender_guid));

            modified |= set_visible(&mut gui_state, &format!("{slot_name}MoneyButton"), msg.money > 0);
            modified |= set_text(&mut gui_state, &format!("{slot_name}MoneyText"), &format_money(msg.money));

            let attachment = msg.attachments.first();
            modified |= set_visible(&mut gui_state, &format!("{slot_name}ItemButton"), attachment.is_some());
            if let Some(att) = attachment {
                let icon_path = name_cache
                    .items
                    .get(&att.item_id)
                    .and_then(|info| icon_cache.get_item_icon_name(info.display_id).map(str::to_string))
                    .map(|icon| format!("Interface\\Icons\\{icon}"))
                    .unwrap_or_default();
                modified |= set_texture(&mut gui_state, &format!("{slot_name}ItemIcon"), &icon_path);
            }
        }
    }

    if modified {
        reload(&mut gui_state);
    }

    if send_action {
        let recipient = get_text(&gui_state, "MailSendRecipientBox");
        let subject = get_text(&gui_state, "MailSendSubjectBox");
        let body = get_text(&gui_state, "MailSendBodyBox");
        let gold: u32 = get_text(&gui_state, "MailSendGoldBox").parse().unwrap_or(0);
        let silver: u32 = get_text(&gui_state, "MailSendSilverBox").parse().unwrap_or(0);
        let copper: u32 = get_text(&gui_state, "MailSendCopperBox").parse().unwrap_or(0);
        let money = gold * 10000 + silver.min(99) * 100 + copper.min(99);

        if !recipient.is_empty() {
            if let Ok(guard) = world_conn.handle.lock() {
                if let Some(handle) = guard.as_ref() {
                    let _ = handle.commands_tx.send(WorldCommand::SendMail {
                        mailbox_guid,
                        recipient,
                        subject,
                        body,
                        money,
                        cod: 0,
                        item_guids: Vec::new(),
                    });
                }
            }
            for name in ["MailSendRecipientBox", "MailSendSubjectBox", "MailSendBodyBox", "MailSendGoldBox", "MailSendSilverBox", "MailSendCopperBox"] {
                set_text(&mut gui_state, name, "");
            }
            reload(&mut gui_state);
        }
    }

    if let Ok(guard) = world_conn.handle.lock() {
        if let Some(handle) = guard.as_ref() {
            if let Some(mail_id) = take_money {
                let _ = handle.commands_tx.send(WorldCommand::MailTakeMoney { mailbox_guid, mail_id });
            }
            if let Some((mail_id, item_guid_low)) = take_item {
                let _ = handle.commands_tx.send(WorldCommand::MailTakeItem { mailbox_guid, mail_id, item_guid_low });
            }
        }
    }
}

fn parse_slot_index(widget_name: &str, suffix: &str) -> Option<usize> {
    widget_name.strip_prefix("MailSlot")?.strip_suffix(suffix)?.parse().ok()
}

fn get_text(gui_state: &GuiState, name: &str) -> String {
    gui_state
        .arena
        .by_name
        .get(name)
        .and_then(|&idx| gui_state.arena.nodes[idx].text.clone())
        .unwrap_or_default()
}
