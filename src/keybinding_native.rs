//! Module `keybinding_native` (TSK-454 étape 3.8) : remplacement natif
//! FrameXML de `keybindings::keybindings_ui_system` (écran de
//! réassignation des touches, `KeybindingsMenuOpen`/F10).
//!
//! Écarts assumés :
//! - Les 34 `Action::ALL` sont paginées (`ROWS_PER_PAGE` créneaux fixes +
//!   Précédent/Suivant) plutôt qu'affichées dans une liste défilante --
//!   `quest3d-gui` ne rend pas encore `ScrollFrame` (même idiome que
//!   `QuestLogFrame`/`MailFrame`).

use bevy::prelude::*;
use quest3d_gui::{GuiInputEvent, GuiState};

use crate::gui_widget_sync::{reload, set_text, set_visible};
use crate::keybindings::{save, Action, KeyBindings, KeybindingsMenuOpen};

const ROWS_PER_PAGE: usize = 10;

fn page_count() -> usize {
    Action::ALL.len().div_ceil(ROWS_PER_PAGE)
}

fn row_xml(i: usize, y: f32) -> String {
    format!(
        r#"
        <FontString name="KeyBindRow{i}Label" text="">
            <Size><AbsDimension x="200" y="18"/></Size>
            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="20" y="{y}"/></Offset></Anchor></Anchors>
        </FontString>
        <Button name="KeyBindRow{i}KeyButton">
            <Size><AbsDimension x="140" y="22"/></Size>
            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="230" y="{y}"/></Offset></Anchor></Anchors>
            <Layers>
                <Layer level="BACKGROUND">
                    <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                        <Size><AbsDimension x="140" y="22"/></Size>
                        <Anchors><Anchor point="CENTER"/></Anchors>
                    <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                </Texture>
                </Layer>
                <Layer level="ARTWORK"><FontString name="KeyBindRow{i}KeyButtonText" text=""/></Layer>
            </Layers>
        </Button>
"#
    )
}

pub fn keybinding_framexml() -> String {
    let mut rows = String::new();
    for i in 0..ROWS_PER_PAGE {
        rows.push_str(&row_xml(i, -50.0 - i as f32 * 24.0));
    }

    format!(
        r#"
    <!-- 13. TOUCHES (KeyBindingFrame, TSK-454 / TSK-467) --
         Textures officielles Blizzard UI-DialogBox-Background et UI-DialogBox-Border. -->
    <Frame name="KeyBindingFrame" frameStrata="DIALOG" hidden="true" movable="true">
        <Size><AbsDimension x="400" y="380"/></Size>
        <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <Texture name="KeyBindingFrameBackground" file="Interface\DialogFrame\UI-DialogBox-Background">
                    <Size><AbsDimension x="400" y="380"/></Size>
                    <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                </Texture>
            </Layer>
            <Layer level="ARTWORK">
                <FontString name="KeyBindingFrameTitle" text="Touches">
                    <Size><AbsDimension x="380" y="18"/></Size>
                    <Anchors><Anchor point="TOP"><Offset><AbsDimension x="0" y="-12"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="KeyBindingWarningText" text="">
                    <Size><AbsDimension x="380" y="16"/></Size>
                    <Anchors><Anchor point="TOP"><Offset><AbsDimension x="0" y="-30"/></Offset></Anchor></Anchors>
                    <Color r="0.86" g="0.31" b="0.31" a="1.0"/>
                </FontString>
                {rows}
                <FontString name="KeyBindingPageText" text="">
                    <Size><AbsDimension x="120" y="16"/></Size>
                    <Anchors><Anchor point="BOTTOM"><Offset><AbsDimension x="0" y="44"/></Offset></Anchor></Anchors>
                </FontString>
            </Layer>
        </Layers>
        <Frames>
            <Button name="KeyBindingPrevPageButton">
                <Size><AbsDimension x="28" y="22"/></Size>
                <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="20" y="42"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="28" y="22"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="KeyBindingPrevPageButtonText" text="<"/></Layer>
                </Layers>
            </Button>
            <Button name="KeyBindingNextPageButton">
                <Size><AbsDimension x="28" y="22"/></Size>
                <Anchors><Anchor point="BOTTOMRIGHT"><Offset><AbsDimension x="-20" y="42"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="28" y="22"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="KeyBindingNextPageButtonText" text=">"/></Layer>
                </Layers>
            </Button>
            <Button name="KeyBindingResetButton">
                <Size><AbsDimension x="175" y="24"/></Size>
                <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="20" y="14"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="175" y="24"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="KeyBindingResetButtonText" text="Réinitialiser par défaut"/></Layer>
                </Layers>
            </Button>
            <Button name="KeyBindingCloseButton">
                <Size><AbsDimension x="175" y="24"/></Size>
                <Anchors><Anchor point="BOTTOMRIGHT"><Offset><AbsDimension x="-20" y="14"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="175" y="24"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="KeyBindingCloseButtonText" text="Fermer"/></Layer>
                </Layers>
            </Button>
        </Frames>
    </Frame>
"#
    )
}

/// TSK-674 : une action peut n'avoir **aucune** touche. Le dire en toutes
/// lettres, plutot que d'afficher une touche d'usine qui ne repondrait pas.
fn key_label(key: Option<KeyCode>) -> String {
    let Some(key) = key else {
        return "Non assignée".to_string();
    };
    match key {
        KeyCode::Equal => "= / +".to_string(),
        KeyCode::Minus => ") (AZERTY) / -".to_string(),
        KeyCode::BracketRight => "$ / *".to_string(),
        KeyCode::BracketLeft => "^ / ¨".to_string(),
        KeyCode::Escape => "Échap".to_string(),
        KeyCode::Space => "Espace".to_string(),
        KeyCode::Enter | KeyCode::NumpadEnter => "Entrée".to_string(),
        KeyCode::Tab => "Tab".to_string(),
        KeyCode::Backspace => "Retour".to_string(),
        KeyCode::PrintScreen => "Impr. Écran".to_string(),
        KeyCode::KeyA => "A".to_string(),
        KeyCode::KeyB => "B".to_string(),
        KeyCode::KeyC => "C".to_string(),
        KeyCode::KeyD => "D".to_string(),
        KeyCode::KeyE => "E".to_string(),
        KeyCode::KeyF => "F".to_string(),
        KeyCode::KeyG => "G".to_string(),
        KeyCode::KeyH => "H".to_string(),
        KeyCode::KeyI => "I".to_string(),
        KeyCode::KeyJ => "J".to_string(),
        KeyCode::KeyK => "K".to_string(),
        KeyCode::KeyL => "L".to_string(),
        KeyCode::KeyM => "M".to_string(),
        KeyCode::KeyN => "N".to_string(),
        KeyCode::KeyO => "O".to_string(),
        KeyCode::KeyP => "P".to_string(),
        KeyCode::KeyQ => "Q".to_string(),
        KeyCode::KeyR => "R".to_string(),
        KeyCode::KeyS => "S".to_string(),
        KeyCode::KeyT => "T".to_string(),
        KeyCode::KeyU => "U".to_string(),
        KeyCode::KeyV => "V".to_string(),
        KeyCode::KeyW => "W".to_string(),
        KeyCode::KeyX => "X".to_string(),
        KeyCode::KeyY => "Y".to_string(),
        KeyCode::KeyZ => "Z".to_string(),
        KeyCode::Digit1 => "1".to_string(),
        KeyCode::Digit2 => "2".to_string(),
        KeyCode::Digit3 => "3".to_string(),
        KeyCode::Digit4 => "4".to_string(),
        KeyCode::Digit5 => "5".to_string(),
        KeyCode::Digit6 => "6".to_string(),
        KeyCode::Digit7 => "7".to_string(),
        KeyCode::Digit8 => "8".to_string(),
        KeyCode::Digit9 => "9".to_string(),
        KeyCode::Digit0 => "0".to_string(),
        _ => format!("{key:?}"),
    }
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn keybinding_native_ui_system(
    mut gui_state: ResMut<GuiState>,
    mut open: ResMut<KeybindingsMenuOpen>,
    mut bindings: ResMut<KeyBindings>,
    keys: Res<ButtonInput<KeyCode>>,
    mut pending: Local<Option<Action>>,
    mut collision_warning: Local<Option<(Action, Action)>>,
    mut page: Local<usize>,
    mut gui_events: MessageReader<GuiInputEvent>,
) {
    if !gui_state.arena.by_name.contains_key("KeyBindingFrame") {
        gui_events.clear();
        return;
    }

    let clicks: Vec<String> = gui_events.read().filter(|e| e.script == "OnClick").map(|e| e.widget_name.clone()).collect();

    for click in &clicks {
        // Le bouton Aide ouvrait ce menu : c'est desormais `HelpFrame` (TSK-660),
        // et le menu des touches a sa propre action.
        if click == "KeyBindingCloseButton" {
            open.0 = false;
            *pending = None;
        } else if click == "KeyBindingResetButton" {
            bindings.reset_to_defaults();
            save(&bindings);
            *pending = None;
            *collision_warning = None;
        } else if click == "KeyBindingPrevPageButton" {
            *page = (*page + page_count() - 1) % page_count();
        } else if click == "KeyBindingNextPageButton" {
            *page = (*page + 1) % page_count();
        } else if let Some(row_str) = click.strip_prefix("KeyBindRow").and_then(|s| s.strip_suffix("KeyButton")) {
            if let Ok(row) = row_str.parse::<usize>() {
                let idx = *page * ROWS_PER_PAGE + row;
                if let Some(&action) = Action::ALL.get(idx) {
                    *pending = Some(action);
                    *collision_warning = None;
                }
            }
        }
    }

    if !open.0 {
        if set_visible(&mut gui_state, "KeyBindingFrame", false) {
            reload(&mut gui_state);
        }
        return;
    }

    if let Some(action) = *pending {
        if keys.just_pressed(KeyCode::Escape) {
            *pending = None;
        } else if let Some(&pressed) = keys.get_just_pressed().next() {
            match bindings.action_using(pressed, action) {
                Some(other) => *collision_warning = Some((action, other)),
                None => {
                    bindings.set(action, pressed);
                    save(&bindings);
                    *pending = None;
                    *collision_warning = None;
                }
            }
        }
    }

    let mut modified = set_visible(&mut gui_state, "KeyBindingFrame", true);

    let warning_text = match *collision_warning {
        Some((_, other)) => format!("Touche déjà utilisée par « {} » -- choisissez-en une autre.", other.label()),
        None => String::new(),
    };
    modified |= set_text(&mut gui_state, "KeyBindingWarningText", &warning_text);
    modified |= set_text(&mut gui_state, "KeyBindingPageText", &format!("Page {}/{}", *page + 1, page_count()));

    for row in 0..ROWS_PER_PAGE {
        let idx = *page * ROWS_PER_PAGE + row;
        let (label, key_text) = match Action::ALL.get(idx) {
            Some(&action) => {
                let is_listening = *pending == Some(action);
                let key_text = if is_listening {
                    "Appuyez sur une touche (Échap pour annuler)…".to_string()
                } else {
                    key_label(bindings.key_for(action))
                };
                (action.label().to_string(), key_text)
            }
            None => (String::new(), String::new()),
        };
        modified |= set_text(&mut gui_state, &format!("KeyBindRow{row}Label"), &label);
        modified |= set_text(&mut gui_state, &format!("KeyBindRow{row}KeyButtonText"), &key_text);
    }

    if modified {
        reload(&mut gui_state);
    }
}
