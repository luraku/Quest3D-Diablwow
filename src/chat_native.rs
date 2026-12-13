//! Module `chat_native` (TSK-454 étape 3.7, complété TSK-459 phase 3) :
//! remplacement natif FrameXML du panneau de chat egui
//! (`chat_ui::chat_ui_system`). `ChatFrame` est injecté dans le document
//! unique `hud_native::HUD_FRAMEXML` (même contrainte "document global
//! unique" que les autres portages natifs, cf. TSK-443/444/454). Les
//! ressources de données (`ChatLog`, `ChatInputState`, `ChatVisible`,
//! `ChatBubbles`) et `send_chat_command`/`color_for_chat_type` restent dans
//! `chat_ui.rs`, inchangées.
//!
//! TSK-459 phase 3 : ajout de l'onglet `ChatTab::Combat`, qui bascule
//! l'affichage des `CHAT_LINES` lignes sur les entrées de
//! `net_entities::CombatLog` (remplace `combat_log::combat_log_ui_system`,
//! sa fenêtre egui séparée) plutôt que sur `ChatLog::messages` -- même
//! panneau, même emplacements de texte, juste une autre source de données.
//!
//! Écarts assumés par rapport à `chat_ui.rs` (première passe native) :
//! - Historique affiché sur un nombre fixe de lignes (`CHAT_LINES`), sans
//!   `ScrollFrame` -- seuls les `CHAT_LINES` derniers messages de l'onglet
//!   actif sont visibles, pas de retour en arrière possible (même limite que
//!   les autres portages natifs, régression assumée : l'ancien panneau egui
//!   permettait de remonter tout l'historique).
//! - Pas de redimensionnement/déplacement de la fenêtre par l'utilisateur
//!   (`ChatFrame` a une position et une taille fixes), contrairement à la
//!   fenêtre egui (TSK-297).
//! - `ChatVisible` n'avait aucun moyen de repasser à `false` avant TSK-459
//!   phase 3 (mis à `true` à l'ouverture de la saisie, jamais remis à
//!   `false` ailleurs) ; `combat_log::combat_log_toggle_system` (touche J)
//!   peut désormais le repasser à `false` en réappuyant alors que l'onglet
//!   Combat est déjà affiché, pour conserver la sémantique de bascule
//!   ouvrir/fermer de l'ancienne fenêtre egui dédiée -- toujours pas de
//!   bouton de fermeture dans `ChatFrame` lui-même.
//! - Les bulles de dialogue 3D (`chat_ui::render_chat_bubbles_system`) ne
//!   sont pas portées : elles nécessitent une projection monde->écran par
//!   entité suivie à chaque frame, hors du modèle de `quest3d-gui` (un seul
//!   document FrameXML statique). Elles restent en rendu `bevy_egui`
//!   (exception documentée, au même titre que les écrans `AppState::
//!   MainMenu`).

use bevy::prelude::*;
use quest3d_gui::{GuiFocusState, GuiInputEvent, GuiState};

use crate::chat_ui::{
    color_for_chat_type, send_chat_command, ChatBubbles, ChatInputState, ChatLog, ChatTab,
    ChatVisible, CHAT_MSG_COMBAT_LOG,
};
use crate::gui_widget_sync::{reload, set_color, set_text, set_visible};
use crate::keybindings::{action_just_pressed, Action, KeyBindings};
use crate::net_entities::{CombatLog, CombatLogKind};
use crate::net_movement::{LocalPlayerAppearance, LocalPlayerGuid, WorldConnection};
use quest3d_net::world::chat::*;

const CHAT_LINES: usize = 12;

fn chat_line_xml(i: usize, y: i32) -> String {
    format!(
        r#"
                <FontString name="ChatLine{i}" text="">
                    <Size><AbsDimension x="440" y="16"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="{y}"/></Offset></Anchor></Anchors>
                </FontString>
"#
    )
}

fn tab_button_xml(name: &str, label: &str, x: i32, width: i32) -> String {
    format!(
        r#"
                <Button name="{name}">
                    <Size><AbsDimension x="{width}" y="20"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="{x}" y="0"/></Offset></Anchor></Anchors>
                    <Layers>
                        <Layer level="BACKGROUND">
                            <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                                <Size><AbsDimension x="{width}" y="20"/></Size>
                                <Anchors><Anchor point="CENTER"/></Anchors>
                            <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                        </Texture>
                        </Layer>
                        <Layer level="ARTWORK"><FontString name="{name}Text" text="{label}"/></Layer>
                    </Layers>
                </Button>
"#
    )
}

/// Génère le bloc FrameXML `ChatFrame`, à injecter dans `hud_native::HUD_FRAMEXML`.
pub fn chat_framexml() -> String {
    let mut xml = String::new();
    xml.push_str(
        r#"
    <!-- 11. CHAT (ChatFrame, TSK-454 / TSK-467) --
         Textures officielles Blizzard ChatFrameBackground et onglets. -->
    <Frame name="ChatFrame" frameStrata="LOW" hidden="false">
        <Size><AbsDimension x="460" y="280"/></Size>
        <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="10" y="10"/></Offset></Anchor></Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <Texture name="ChatFrameBackground" file="Interface\ChatFrame\ChatFrameBackground">
                    <Size><AbsDimension x="460" y="280"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                    <Color r="0.0" g="0.0" b="0.0" a="0.55"/>
                </Texture>
            </Layer>
        </Layers>
        <Frames>
"#,
    );
    xml.push_str(&tab_button_xml("ChatTabAllButton", "Tout", 4, 88));
    xml.push_str(&tab_button_xml("ChatTabSayButton", "Dire", 96, 88));
    xml.push_str(&tab_button_xml("ChatTabPartyGuildButton", "Groupe/Guilde", 188, 88));
    xml.push_str(&tab_button_xml("ChatTabSystemButton", "Systeme", 280, 88));
    xml.push_str(&tab_button_xml("ChatTabCombatButton", "Combat", 372, 84));

    xml.push_str(
        r#"
            <Frame name="ChatHistoryContainer">
                <Size><AbsDimension x="450" y="220"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="6" y="-26"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="ARTWORK">
"#,
    );
    for i in 0..CHAT_LINES {
        xml.push_str(&chat_line_xml(i, -(i as i32) * 18));
    }
    xml.push_str(
        r#"
                    </Layer>
                </Layers>
            </Frame>

            <Frame name="ChatInputContainer" hidden="true">
                <Size><AbsDimension x="450" y="24"/></Size>
                <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="4" y="4"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="ChatInputLeft" file="Interface\ChatFrame\UI-ChatInputBorder-Left2">
                            <Size><AbsDimension x="24" y="24"/></Size>
                            <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                        </Texture>
                        <Texture name="ChatInputRight" file="Interface\ChatFrame\UI-ChatInputBorder-Right2">
                            <Size><AbsDimension x="24" y="24"/></Size>
                            <Anchors><Anchor point="RIGHT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                        </Texture>
                        <Texture name="ChatInputMid" file="Interface\ChatFrame\UI-ChatInputBorder-Mid2">
                            <Size><AbsDimension x="402" y="24"/></Size>
                            <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="ChatInputLabel" text="Dire :">
                            <Size><AbsDimension x="40" y="18"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="6" y="-3"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
                <Frames>
                    <EditBox name="ChatInputBox">
                        <Size><AbsDimension x="390" y="18"/></Size>
                        <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="50" y="-3"/></Offset></Anchor></Anchors>
                    </EditBox>
                </Frames>
            </Frame>
        </Frames>
    </Frame>
"#,
    );

    xml
}

fn get_text(gui_state: &GuiState, name: &str) -> String {
    gui_state
        .arena
        .by_name
        .get(name)
        .and_then(|&idx| gui_state.arena.nodes[idx].text.clone())
        .unwrap_or_default()
}

fn chat_input_box_idx(gui_state: &GuiState) -> Option<usize> {
    gui_state.arena.by_name.get("ChatInputBox").copied()
}

/// Détermine si un message de `ChatLog` appartient à l'onglet demandé.
///
/// TSK-566 : l'onglet « Tout » accepte tout, journal de combat compris. Les
/// onglets thématiques ne retiennent que leurs propres types réseau, ce qui
/// exclut naturellement `CHAT_MSG_COMBAT_LOG`. L'onglet « Combat » lit
/// directement `CombatLog` et ne passe jamais par ce filtre.
fn tab_accepts(tab: ChatTab, chat_type: u8) -> bool {
    match tab {
        ChatTab::All => true,
        ChatTab::Say => matches!(chat_type, CHAT_MSG_SAY | CHAT_MSG_YELL | CHAT_MSG_EMOTE | CHAT_MSG_MONSTER_SAY),
        ChatTab::PartyGuild => matches!(chat_type, CHAT_MSG_PARTY | CHAT_MSG_GUILD | CHAT_MSG_WHISPER | CHAT_MSG_WHISPER_INFORM),
        ChatTab::System => chat_type == CHAT_MSG_SYSTEM,
        ChatTab::Combat => false,
    }
}

/// TSK-566 : couleur canonique d'une catégorie du journal de combat, partagée
/// par l'onglet « Combat » et par les lignes reversées dans « Tout ».
fn combat_kind_color(kind: CombatLogKind) -> Color {
    match kind {
        CombatLogKind::DamageTaken => Color::srgb(1.0, 85.0 / 255.0, 85.0 / 255.0),
        CombatLogKind::DamageDealt => Color::srgb(100.0 / 255.0, 240.0 / 255.0, 120.0 / 255.0),
        CombatLogKind::SpellCast => Color::srgb(120.0 / 255.0, 200.0 / 255.0, 1.0),
        CombatLogKind::Info => Color::srgb(210.0 / 255.0, 210.0 / 255.0, 220.0 / 255.0),
    }
}

fn line_prefix(chat_type: u8, sender_name: &str) -> String {
    if sender_name.is_empty() {
        return String::new();
    }
    match chat_type {
        CHAT_MSG_YELL => format!("[{sender_name}] crie : "),
        CHAT_MSG_WHISPER => format!("[{sender_name}] chuchote : "),
        CHAT_MSG_WHISPER_INFORM => format!("À [{sender_name}] : "),
        CHAT_MSG_PARTY => format!("[Groupe] [{sender_name}] : "),
        CHAT_MSG_GUILD => format!("[Guilde] [{sender_name}] : "),
        CHAT_MSG_EMOTE | CHAT_MSG_TEXT_EMOTE => format!("{sender_name} "),
        _ => format!("[{sender_name}] : "),
    }
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn chat_native_ui_system(
    mut gui_state: ResMut<GuiState>,
    mut focus: ResMut<GuiFocusState>,
    keyboard: Res<ButtonInput<KeyCode>>,
    keybindings: Res<KeyBindings>,
    mut chat_visible: ResMut<ChatVisible>,
    mut chat_log: ResMut<ChatLog>,
    mut chat_input: ResMut<ChatInputState>,
    mut chat_bubbles: ResMut<ChatBubbles>,
    world_conn: Res<WorldConnection>,
    local_appearance: Res<LocalPlayerAppearance>,
    local_guid: Res<LocalPlayerGuid>,
    combat_log: Res<CombatLog>,
    mut gui_events: MessageReader<GuiInputEvent>,
    mut mirrored_combat: Local<u64>,
) {
    if !gui_state.arena.by_name.contains_key("ChatFrame") {
        gui_events.clear();
        return;
    }

    // TSK-566 : reverser dans le chat les lignes de combat apparues depuis la
    // dernière frame. Sans cela, elles ne vivaient que dans `CombatLog`, que
    // seul l'onglet « Combat » affiche : sous l'onglet « Tout » par défaut,
    // les refus du serveur étaient donc muets.
    let pending = combat_log.pushed.saturating_sub(*mirrored_combat);
    if pending > 0 {
        let start = combat_log.entries.len().saturating_sub(pending as usize);
        for entry in combat_log.entries.iter().skip(start) {
            chat_log.push_combat(&entry.text, combat_kind_color(entry.kind));
        }
        *mirrored_combat = combat_log.pushed;
    }

    let clicks: Vec<String> = gui_events.read().filter(|e| e.script == "OnClick").map(|e| e.widget_name.clone()).collect();
    for click in &clicks {
        match click.as_str() {
            "ChatTabAllButton" => chat_log.active_tab = ChatTab::All,
            "ChatTabSayButton" => chat_log.active_tab = ChatTab::Say,
            "ChatTabPartyGuildButton" => chat_log.active_tab = ChatTab::PartyGuild,
            "ChatTabSystemButton" => chat_log.active_tab = ChatTab::System,
            "ChatTabCombatButton" => chat_log.active_tab = ChatTab::Combat,
            _ => {}
        }
    }

    let toggle_pressed = action_just_pressed(&keybindings, &keyboard, Action::ToggleChatLog);

    if toggle_pressed {
        if !chat_input.is_open {
            chat_input.is_open = true;
            chat_visible.0 = true;
            set_text(&mut gui_state, "ChatInputBox", "");
            if let Some(idx) = chat_input_box_idx(&gui_state) {
                focus.focused = Some(idx);
            }
        } else {
            let raw_text = get_text(&gui_state, "ChatInputBox").trim().to_string();
            chat_input.is_open = false;
            focus.focused = None;
            set_text(&mut gui_state, "ChatInputBox", "");
            if !raw_text.is_empty() {
                send_chat_command(&raw_text, &world_conn, &mut chat_log, &mut chat_bubbles, &local_appearance, local_guid.0);
            }
        }
    } else if action_just_pressed(&keybindings, &keyboard, Action::OpenChatCommand) && !chat_input.is_open {
        chat_input.is_open = true;
        chat_visible.0 = true;
        set_text(&mut gui_state, "ChatInputBox", "/");
        if let Some(idx) = chat_input_box_idx(&gui_state) {
            focus.focused = Some(idx);
        }
    } else if keyboard.just_pressed(KeyCode::Escape) && chat_input.is_open {
        chat_input.is_open = false;
        focus.focused = None;
        set_text(&mut gui_state, "ChatInputBox", "");
    }

    let mut modified = set_visible(&mut gui_state, "ChatFrame", chat_visible.0);
    modified |= set_visible(&mut gui_state, "ChatInputContainer", chat_input.is_open);

    for (button, tab) in [
        ("ChatTabAllButton", ChatTab::All),
        ("ChatTabSayButton", ChatTab::Say),
        ("ChatTabPartyGuildButton", ChatTab::PartyGuild),
        ("ChatTabSystemButton", ChatTab::System),
        ("ChatTabCombatButton", ChatTab::Combat),
    ] {
        let is_active = chat_log.active_tab == tab;
        let base_label = match tab {
            ChatTab::All => "Tout",
            ChatTab::Say => "Dire",
            ChatTab::PartyGuild => "Groupe/Guilde",
            ChatTab::System => "Systeme",
            ChatTab::Combat => "Combat",
        };
        let label = if is_active { format!("» {base_label}") } else { base_label.to_string() };
        modified |= set_text(&mut gui_state, &format!("{button}Text"), &label);
    }

    let active_tab = chat_log.active_tab;

    if active_tab == ChatTab::Combat {
        let start = combat_log.entries.len().saturating_sub(CHAT_LINES);
        let visible_entries: Vec<_> = combat_log.entries.iter().skip(start).collect();
        for i in 0..CHAT_LINES {
            let name = format!("ChatLine{i}");
            if let Some(entry) = visible_entries.get(i) {
                modified |= set_text(&mut gui_state, &name, &entry.text);
                let color = combat_kind_color(entry.kind).to_srgba();
                modified |= set_color(&mut gui_state, &name, (color.red, color.green, color.blue, 1.0));
            } else {
                modified |= set_text(&mut gui_state, &name, "");
            }
        }
    } else {
        let filtered: Vec<_> = chat_log
            .messages
            .iter()
            .filter(|msg| tab_accepts(active_tab, msg.chat_type))
            .collect();
        let start = filtered.len().saturating_sub(CHAT_LINES);
        let visible_lines = &filtered[start..];

        for i in 0..CHAT_LINES {
            let name = format!("ChatLine{i}");
            if let Some(msg) = visible_lines.get(i) {
                let prefix = line_prefix(msg.chat_type, &msg.sender_name);
                let text = format!("[{}] {}{}", msg.timestamp, prefix, msg.text);
                modified |= set_text(&mut gui_state, &name, &text);
                // TSK-566 : les lignes reversées du journal de combat portent
                // déjà leur couleur de catégorie ; les autres la déduisent du
                // type réseau.
                let color = if msg.chat_type == CHAT_MSG_COMBAT_LOG {
                    msg.color.to_srgba()
                } else {
                    color_for_chat_type(msg.chat_type).to_srgba()
                };
                modified |= set_color(&mut gui_state, &name, (color.red, color.green, color.blue, 1.0));
            } else {
                modified |= set_text(&mut gui_state, &name, "");
            }
        }
    }

    if modified {
        reload(&mut gui_state);
    }
}


#[cfg(test)]
mod combat_mirror_tests {
    use super::*;
    use crate::net_entities::CombatLog;

    /// Reproduit le reversement fait par `chat_native_ui_system`, dont le
    /// corps complet exige un `GuiState` chargé.
    fn mirror(combat_log: &CombatLog, chat_log: &mut ChatLog, cursor: &mut u64) {
        let pending = combat_log.pushed.saturating_sub(*cursor);
        if pending > 0 {
            let start = combat_log.entries.len().saturating_sub(pending as usize);
            for entry in combat_log.entries.iter().skip(start) {
                chat_log.push_combat(&entry.text, combat_kind_color(entry.kind));
            }
            *cursor = combat_log.pushed;
        }
    }

    /// TSK-566 C03 : le refus du serveur, jusqu'ici muet sous l'onglet par
    /// défaut, doit être visible sous « Tout ».
    #[test]
    fn a_server_refusal_is_visible_under_the_all_tab() {
        let mut combat_log = CombatLog::default();
        combat_log.push(
            "[Éclat lunaire] a échoué : sort inconnu (code 63)".to_string(),
            CombatLogKind::Info,
        );

        let mut chat_log = ChatLog::default();
        let mut cursor = 0;
        mirror(&combat_log, &mut chat_log, &mut cursor);

        let shown: Vec<_> = chat_log
            .messages
            .iter()
            .filter(|m| tab_accepts(ChatTab::All, m.chat_type))
            .map(|m| m.text.as_str())
            .collect();
        assert!(
            shown.iter().any(|t| t.contains("sort inconnu")),
            "le refus du serveur doit apparaître sous « Tout », vu : {shown:?}"
        );
    }

    /// Les onglets thématiques ne doivent pas se remplir de journal de combat.
    #[test]
    fn thematic_tabs_reject_combat_lines() {
        for tab in [ChatTab::Say, ChatTab::PartyGuild, ChatTab::System] {
            assert!(
                !tab_accepts(tab, CHAT_MSG_COMBAT_LOG),
                "l'onglet {tab:?} ne doit pas accepter le journal de combat"
            );
        }
        assert!(tab_accepts(ChatTab::All, CHAT_MSG_COMBAT_LOG));
    }

    /// Le curseur est monotone : aucune ligne dupliquée si rien n'a bougé.
    #[test]
    fn mirroring_is_idempotent_between_frames() {
        let mut combat_log = CombatLog::default();
        combat_log.push("coup critique".to_string(), CombatLogKind::DamageDealt);

        let mut chat_log = ChatLog::default();
        let mut cursor = 0;
        mirror(&combat_log, &mut chat_log, &mut cursor);
        let after_first = chat_log.messages.len();
        mirror(&combat_log, &mut chat_log, &mut cursor);
        mirror(&combat_log, &mut chat_log, &mut cursor);

        assert_eq!(
            chat_log.messages.len(),
            after_first,
            "une frame sans nouvelle entrée ne doit rien reverser"
        );
    }

    /// Le compteur reste juste au-delà de `COMBAT_LOG_MAX_LINES`, quand
    /// `entries` commence à oublier ses lignes les plus anciennes.
    #[test]
    fn counter_stays_correct_after_eviction() {
        let mut combat_log = CombatLog::default();
        let mut chat_log = ChatLog::default();
        let mut cursor = 0;
        for i in 0..120 {
            combat_log.push(format!("ligne {i}"), CombatLogKind::Info);
            mirror(&combat_log, &mut chat_log, &mut cursor);
        }
        assert_eq!(cursor, 120);
        let last = chat_log.messages.back().expect("chat non vide");
        assert_eq!(last.text, "ligne 119");
        assert_eq!(last.chat_type, CHAT_MSG_COMBAT_LOG);
    }
}
