//! TSK-442 -- Migration GlueXML : écrans de Login et de Sélection de Royaume,
//! rendus en natif via `quest3d-gui` (au lieu d'`egui`), avec les champs de
//! saisie `EditBox` câblés sur l'authentificateur SRP6 (`quest3d_net::auth`).
//!
//! Reste en `egui` (cf. `connection.rs::connection_ui_system`, documenté dans
//! le fil de discussion TSK-442) :
//! - La sélection de personnage (`CharacterSelect.xml`/`CharacterCreate.xml`) :
//!   modèle 3D + carrousel + création/suppression, portage hors scope de ce
//!   ticket vu sa complexité et pour ne pas dupliquer/concurrencer TSK-441/443.
//! - Le décor plein écran (`GlueBackground`, texture Ascension) : supprimé
//!   avec l'écran egui qu'il habillait ; pas encore réintroduit en natif
//!   (fond uni pour l'instant).

use std::sync::mpsc::channel;

use bevy::prelude::*;

use quest3d_gui::{parse_framexml, GuiFocusState, GuiInputEvent, GuiState};

use crate::connection::{
    save, spawn_connect, spawn_test, ConnectionChannels, ConnectionParams, ConnectionState, ConnectionStatus,
    CLASSES, RACES,
};
use crate::gui_widget_sync::{reload, set_text, set_visible};
use crate::net_movement::{connect_world, WorldConnection, WorldStatus, WorldStatusRes};
use crate::AppState;

const HOST_EDITBOX: &str = "AccountLoginHostEditBox";
const PORT_EDITBOX: &str = "AccountLoginPortEditBox";
const ACCOUNT_EDITBOX: &str = "AccountLoginAccountEditBox";
const PASSWORD_EDITBOX: &str = "AccountLoginPasswordEditBox";
const STATUS_TEXT: &str = "AccountLoginStatusText";
const CHAR_CREATE_NAME_EDITBOX: &str = "CharCreateNameEditBox";
const CHAR_CREATE_STATUS_TEXT: &str = "CharCreateStatusText";

fn next_race(current: u8) -> u8 {
    let idx = RACES.iter().position(|&(r, _)| r == current).unwrap_or(0);
    RACES[(idx + 1) % RACES.len()].0
}

fn prev_race(current: u8) -> u8 {
    let idx = RACES.iter().position(|&(r, _)| r == current).unwrap_or(0);
    let new_idx = if idx == 0 { RACES.len() - 1 } else { idx - 1 };
    RACES[new_idx].0
}

fn next_class(current: u8) -> u8 {
    let idx = CLASSES.iter().position(|&(c, _)| c == current).unwrap_or(0);
    CLASSES[(idx + 1) % CLASSES.len()].0
}

fn prev_class(current: u8) -> u8 {
    let idx = CLASSES.iter().position(|&(c, _)| c == current).unwrap_or(0);
    let new_idx = if idx == 0 { CLASSES.len() - 1 } else { idx - 1 };
    CLASSES[new_idx].0
}

fn race_name(race: u8) -> &'static str {
    RACES.iter().find(|&&(r, _)| r == race).map(|&(_, n)| n).unwrap_or("Inconnu")
}

fn class_name(class: u8) -> &'static str {
    CLASSES.iter().find(|&&(c, _)| c == class).map(|&(_, n)| n).unwrap_or("Inconnu")
}

fn get_text(gui_state: &GuiState, name: &str) -> String {
    gui_state
        .arena
        .by_name
        .get(name)
        .and_then(|&idx| gui_state.arena.nodes[idx].text.clone())
        .unwrap_or_default()
}

/// Écran de login natif -- calqué sur `AccountLogin.xml` (compte/mot de passe/
/// bouton "Se connecter"), simplifié au sous-ensemble de widgets supporté par
/// `quest3d-gui` (TSK-440).
fn login_framexml(pipeline_mode: &str, protocole: &str) -> String {
    let pipeline_label = format!("Pipeline : {}", pipeline_mode.to_uppercase());
    // TSK-1003 : le protocole se choisit ici, avant le premier paquet.
    let protocole_label = format!("Protocole {protocole}");
    format!(
        r#"
<Ui xmlns="http://www.blizzard.com/wow/ui/">
    <Frame name="AccountLoginFrame" frameStrata="MEDIUM">
        <Size><AbsDimension x="440" y="320"/></Size>
        <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <Texture name="AccountLoginBackground" file="Interface\DialogFrame\UI-DialogBox-Background">
                    <Size><AbsDimension x="440" y="320"/></Size>
                    <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                </Texture>
            </Layer>
            <Layer level="ARTWORK">
                <FontString name="AccountLoginTitle" text="QUEST 3D - AUTHENTIFICATION">
                    <Size><AbsDimension x="440" y="24"/></Size>
                    <Anchors><Anchor point="TOP"><Offset><AbsDimension x="0" y="-12"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="AccountLoginServerLabel" text="Serveur / Port :">
                    <Size><AbsDimension x="120" y="20"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="20" y="-50"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="AccountLoginAccountLabel" text="Nom de compte :">
                    <Size><AbsDimension x="120" y="20"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="20" y="-90"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="AccountLoginPasswordLabel" text="Mot de passe :">
                    <Size><AbsDimension x="120" y="20"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="20" y="-130"/></Offset></Anchor></Anchors>
                </FontString>
            </Layer>
        </Layers>
        <Frames>
            <EditBox name="AccountLoginHostEditBox">
                <Size><AbsDimension x="180" y="26"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="150" y="-48"/></Offset></Anchor></Anchors>
            </EditBox>
            <EditBox name="AccountLoginPortEditBox">
                <Size><AbsDimension x="80" y="26"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="340" y="-48"/></Offset></Anchor></Anchors>
            </EditBox>
            <EditBox name="AccountLoginAccountEditBox">
                <Size><AbsDimension x="270" y="26"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="150" y="-88"/></Offset></Anchor></Anchors>
            </EditBox>
            <EditBox name="AccountLoginPasswordEditBox" password="true">
                <Size><AbsDimension x="270" y="26"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="150" y="-128"/></Offset></Anchor></Anchors>
            </EditBox>
            <Button name="AccountLoginPipelineButton">
                <Size><AbsDimension x="160" y="28"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="150" y="-168"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="AccountLoginPipelineButtonBg" file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="160" y="28"/></Size>
                            <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="AccountLoginPipelineButtonText" text="{pipeline_label}"/></Layer>
                </Layers>
            </Button>
            <Button name="AccountLoginProtocoleButton">
                <Size><AbsDimension x="102" y="28"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="318" y="-168"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="AccountLoginProtocoleButtonBg" file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="102" y="28"/></Size>
                            <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="AccountLoginProtocoleButtonText" text="{protocole_label}"/></Layer>
                </Layers>
            </Button>
            <Button name="AccountLoginTestButton">
                <Size><AbsDimension x="110" y="34"/></Size>
                <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="24" y="20"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="AccountLoginTestButtonBg" file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="110" y="34"/></Size>
                            <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="AccountLoginTestButtonText" text="Tester"/></Layer>
                </Layers>
            </Button>
            <Button name="AccountLoginLoginButton">
                <Size><AbsDimension x="180" y="38"/></Size>
                <Anchors><Anchor point="BOTTOMRIGHT"><Offset><AbsDimension x="-24" y="18"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="AccountLoginLoginButtonBg" file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="180" y="38"/></Size>
                            <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="AccountLoginLoginButtonText" text="Connexion"/></Layer>
                </Layers>
            </Button>
        </Frames>
        <Layers>
            <Layer level="OVERLAY">
                <FontString name="AccountLoginStatusText" text="">
                    <Size><AbsDimension x="400" y="20"/></Size>
                    <Anchors><Anchor point="BOTTOM"><Offset><AbsDimension x="0" y="68"/></Offset></Anchor></Anchors>
                </FontString>
            </Layer>
        </Layers>
    </Frame>
</Ui>
"#
    )
}

/// Écran de choix de royaume natif -- un bouton par royaume reçu du serveur
/// d'authentification, calqué sur `RealmList.xml`.
fn realm_list_framexml(realms: &[quest3d_net::auth::handler::Realm]) -> String {
    let mut buttons = String::new();
    for (i, realm) in realms.iter().enumerate() {
        let y = -50.0 - (i as f32) * 40.0;
        buttons.push_str(&format!(
            r#"<Button name="RealmButton{i}">
                <Size><AbsDimension x="360" y="34"/></Size>
                <Anchors><Anchor point="TOP"><Offset><AbsDimension x="0" y="{y}"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="RealmButton{i}Bg" file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="360" y="34"/></Size>
                            <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="RealmButton{i}Text" text="{name}"/></Layer>
                </Layers>
            </Button>"#,
            name = realm.name.replace(['<', '>', '&'], "")
        ));
    }
    format!(
        r#"
<Ui xmlns="http://www.blizzard.com/wow/ui/">
    <Frame name="RealmListFrame" frameStrata="MEDIUM">
        <Size><AbsDimension x="400" y="360"/></Size>
        <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <Texture name="RealmListBackground" file="Interface\DialogFrame\UI-DialogBox-Background">
                    <Size><AbsDimension x="400" y="360"/></Size>
                    <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                </Texture>
            </Layer>
            <Layer level="ARTWORK">
                <FontString name="RealmListTitle" text="SELECTION DU ROYAUME">
                    <Size><AbsDimension x="400" y="24"/></Size>
                    <Anchors><Anchor point="TOP"><Offset><AbsDimension x="0" y="-8"/></Offset></Anchor></Anchors>
                </FontString>
            </Layer>
        </Layers>
        <Frames>
            {buttons}
            <Button name="RealmListLogoutButton">
                <Size><AbsDimension x="140" y="30"/></Size>
                <Anchors><Anchor point="BOTTOM"><Offset><AbsDimension x="0" y="16"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="RealmListLogoutButtonBg" file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="140" y="30"/></Size>
                            <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="RealmListLogoutButtonText" text="Deconnexion"/></Layer>
                </Layers>
            </Button>
        </Frames>
    </Frame>
</Ui>
"#
    )
}

/// Écran de choix de personnage natif -- liste des personnages à droite, boutons
/// d'action en bas, calqué sur `CharacterSelect.xml`.
fn character_select_framexml(
    characters: &[quest3d_net::world::CharacterSummary],
    selected_guid: Option<u64>,
    realm_name: Option<&str>,
) -> String {
    let realm_title = realm_name.unwrap_or("Royaume");
    let mut char_buttons = String::new();
    for (i, c) in characters.iter().enumerate() {
        let y = -40.0 - (i as f32) * 44.0;
        let is_selected = Some(c.guid) == selected_guid;
        let prefix = if is_selected { "▶ " } else { "" };
        let (class_name, _) = crate::connection::class_name_and_color(c.class);
        let race = crate::connection::race_name(c.race);
        let label = format!("{prefix}{} - Niv. {} {} ({})", c.name, c.level, class_name, race);
        char_buttons.push_str(&format!(
            r#"<Button name="CharSelectChar{i}">
                <Size><AbsDimension x="280" y="38"/></Size>
                <Anchors><Anchor point="TOPRIGHT"><Offset><AbsDimension x="-20" y="{y}"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="CharSelectChar{i}Bg" file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="280" y="38"/></Size>
                            <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="CharSelectChar{i}Text" text="{label}"/></Layer>
                </Layers>
            </Button>"#,
            label = label.replace(['<', '>', '&'], "")
        ));
    }

    format!(
        r#"
<Ui xmlns="http://www.blizzard.com/wow/ui/">
    <Frame name="CharacterSelectFrame" frameStrata="LOW">
        <Size><AbsDimension x="1024" y="768"/></Size>
        <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
        <Layers>
            <Layer level="ARTWORK">
                <FontString name="CharSelectRealmTitle" text="{realm_title}">
                    <Size><AbsDimension x="300" y="28"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="24" y="-20"/></Offset></Anchor></Anchors>
                </FontString>
            </Layer>
        </Layers>
        <Frames>
            {char_buttons}
            <Button name="CharSelectEnterWorldButton">
                <Size><AbsDimension x="240" y="42"/></Size>
                <Anchors><Anchor point="BOTTOM"><Offset><AbsDimension x="0" y="30"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="CharSelectEnterWorldBg" file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="240" y="42"/></Size>
                            <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="CharSelectEnterWorldButtonText" text="Entrer dans le monde"/></Layer>
                </Layers>
            </Button>
            <Button name="CharSelectBackButton">
                <Size><AbsDimension x="160" y="34"/></Size>
                <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="24" y="30"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="CharSelectBackBg" file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="160" y="34"/></Size>
                            <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="CharSelectBackButtonText" text="Changer de royaume"/></Layer>
                </Layers>
            </Button>
            <Button name="CharSelectCreateButton">
                <Size><AbsDimension x="200" y="34"/></Size>
                <Anchors><Anchor point="BOTTOMRIGHT"><Offset><AbsDimension x="-180" y="30"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="CharSelectCreateBg" file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="200" y="34"/></Size>
                            <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="CharSelectCreateButtonText" text="Creer personnage"/></Layer>
                </Layers>
            </Button>
            <Button name="CharSelectDeleteButton">
                <Size><AbsDimension x="140" y="34"/></Size>
                <Anchors><Anchor point="BOTTOMRIGHT"><Offset><AbsDimension x="-24" y="30"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="CharSelectDeleteBg" file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="140" y="34"/></Size>
                            <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="CharSelectDeleteButtonText" text="Supprimer"/></Layer>
                </Layers>
            </Button>
        </Frames>
    </Frame>
    <!-- Formulaire de creation de personnage (TSK-489, portage natif -- cf. commentaire CHAR_CREATE_NAME_EDITBOX) -->
    <Frame name="CharCreateFrame" frameStrata="DIALOG" hidden="true">
        <Size><AbsDimension x="420" y="320"/></Size>
        <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <Texture name="CharCreateBackground" file="Interface\DialogFrame\UI-DialogBox-Background">
                    <Size><AbsDimension x="420" y="320"/></Size>
                    <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                </Texture>
            </Layer>
            <Layer level="ARTWORK">
                <FontString name="CharCreateTitle" text="Creer un personnage">
                    <Size><AbsDimension x="400" y="20"/></Size>
                    <Anchors><Anchor point="TOP"><Offset><AbsDimension x="0" y="-16"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="CharCreateNameLabel" text="Nom :">
                    <Size><AbsDimension x="80" y="20"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="30" y="-56"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="CharCreateRaceLabel" text="Race : Humain">
                    <Size><AbsDimension x="220" y="20"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="30" y="-96"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="CharCreateClassLabel" text="Classe : Guerrier">
                    <Size><AbsDimension x="220" y="20"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="30" y="-136"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="CharCreateGenderLabel" text="Genre : Male">
                    <Size><AbsDimension x="220" y="20"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="30" y="-176"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="CharCreateStatusText" text="">
                    <Size><AbsDimension x="380" y="20"/></Size>
                    <Anchors><Anchor point="BOTTOM"><Offset><AbsDimension x="0" y="46"/></Offset></Anchor></Anchors>
                </FontString>
            </Layer>
        </Layers>
        <Frames>
            <EditBox name="CharCreateNameEditBox">
                <Size><AbsDimension x="220" y="24"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="120" y="-54"/></Offset></Anchor></Anchors>
                <FontString text=""/>
            </EditBox>
            <Button name="CharCreateRacePrevButton">
                <Size><AbsDimension x="28" y="24"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="260" y="-96"/></Offset></Anchor></Anchors>
                <Layers><Layer level="ARTWORK"><FontString name="CharCreateRacePrevButtonText" text="&lt;"/></Layer></Layers>
            </Button>
            <Button name="CharCreateRaceNextButton">
                <Size><AbsDimension x="28" y="24"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="292" y="-96"/></Offset></Anchor></Anchors>
                <Layers><Layer level="ARTWORK"><FontString name="CharCreateRaceNextButtonText" text="&gt;"/></Layer></Layers>
            </Button>
            <Button name="CharCreateClassPrevButton">
                <Size><AbsDimension x="28" y="24"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="260" y="-136"/></Offset></Anchor></Anchors>
                <Layers><Layer level="ARTWORK"><FontString name="CharCreateClassPrevButtonText" text="&lt;"/></Layer></Layers>
            </Button>
            <Button name="CharCreateClassNextButton">
                <Size><AbsDimension x="28" y="24"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="292" y="-136"/></Offset></Anchor></Anchors>
                <Layers><Layer level="ARTWORK"><FontString name="CharCreateClassNextButtonText" text="&gt;"/></Layer></Layers>
            </Button>
            <Button name="CharCreateGenderButton">
                <Size><AbsDimension x="120" y="24"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="260" y="-176"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="120" y="24"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                            <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="CharCreateGenderButtonText" text="Changer"/></Layer>
                </Layers>
            </Button>
            <Button name="CharCreateConfirmButton">
                <Size><AbsDimension x="160" y="30"/></Size>
                <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="30" y="12"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="160" y="30"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                            <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="CharCreateConfirmButtonText" text="Creer"/></Layer>
                </Layers>
            </Button>
            <Button name="CharCreateCancelButton">
                <Size><AbsDimension x="120" y="30"/></Size>
                <Anchors><Anchor point="BOTTOMRIGHT"><Offset><AbsDimension x="-30" y="12"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="120" y="30"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                            <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="CharCreateCancelButtonText" text="Annuler"/></Layer>
                </Layers>
            </Button>
        </Frames>
    </Frame>
</Ui>
"#
    )
}

/// Onglet actuellement affiché par l'écran natif -- pilote seul le contenu de
/// `GuiState` pendant la phase 1/2/3 (login/royaume/personnage), pour ne recharger
/// l'arène que lors d'une transition de phase ou de sélection.
#[derive(Resource, Default, PartialEq, Clone, Copy)]
pub(crate) enum NativeConnectionScreen {
    #[default]
    None,
    Login,
    RealmList,
    CharacterSelect,
}

/// Système natif FrameXML des phases 1 (login), 2 (choix de royaume) et 3 (sélection de personnage)
/// de l'écran de connexion -- remplace `render_login_screen`/`render_realm_select_screen`
/// (egui) de `connection.rs` (TSK-442).
#[allow(clippy::too_many_arguments)]
pub fn connection_native_ui_system(
    windows: Query<&Window>,
    mut params: ResMut<ConnectionParams>,
    mut state: ResMut<ConnectionState>,
    channels: Res<ConnectionChannels>,
    app_state: Res<State<AppState>>,
    world_conn: Res<WorldConnection>,
    mut world_status: ResMut<WorldStatusRes>,
    mut char_create_form: Option<ResMut<crate::connection::CharCreateFormRes>>,
    mut gui_state: ResMut<GuiState>,
    mut focus: ResMut<GuiFocusState>,
    mut screen: Local<NativeConnectionScreen>,
    mut last_selected_guid: Local<Option<u64>>,
    mut last_chars_sig: Local<Option<Vec<(u64, String)>>>,
    mut gui_events: MessageReader<GuiInputEvent>,
) {
    if *app_state.get() != AppState::MainMenu {
        return;
    }

    // Réception des résultats asynchrones d'auth / test (déplacé depuis
    // `connection_ui_system`, cf. suppression des phases 1/2 egui).
    if let Ok(mut rx) = channels.test_rx.lock() {
        if let Some(result) = rx.as_ref().and_then(|r| r.try_recv().ok()) {
            info!(target: "net", "connection_native: résultat du test de connexion reçu : {:?}", result);
            state.status = match result {
                Ok(elapsed) => ConnectionStatus::TestOk(elapsed),
                Err(e) => ConnectionStatus::TestFailed(e),
            };
            *rx = None;
        }
    }
    if let Ok(mut rx) = channels.connect_rx.lock() {
        if let Some(result) = rx.as_ref().and_then(|r| r.try_recv().ok()) {
            match &result {
                Ok(session) => {
                    info!(target: "net", "connection_native: authentification réussie ! {} royaume(s) disponible(s)", session.realms.len());
                }
                Err(e) => {
                    error!(target: "net", "connection_native: échec d'authentification : {}", e);
                }
            }
            state.status = match result {
                Ok(session) => ConnectionStatus::Connected { realms: session.realms, session_key: session.session_key },
                Err(e) => ConnectionStatus::ConnectFailed(e.to_string()),
            };
            *rx = None;
        }
    }

    let Ok(window) = windows.single() else { return };
    let screen_rect = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());

    let chars_opt = if let WorldStatus::SelectingCharacter(chars) = &world_status.0 {
        Some(chars.clone())
    } else {
        None
    };

    let realms_opt = if let ConnectionStatus::Connected { realms, session_key } = &state.status {
        Some((realms.clone(), session_key.clone()))
    } else {
        None
    };

    if let Some(chars) = &chars_opt {
        if state.selected_character_guid.is_none() {
            state.selected_character_guid = chars.first().map(|c| c.guid);
        }
    }

    // (Re)charge l'arène FrameXML uniquement au changement de phase, de sélection ou de liste de persos
    let wanted_screen = if chars_opt.is_some() {
        NativeConnectionScreen::CharacterSelect
    } else if realms_opt.is_some() {
        NativeConnectionScreen::RealmList
    } else {
        NativeConnectionScreen::Login
    };

    let current_chars_sig = chars_opt.as_ref().map(|chars| chars.iter().map(|c| (c.guid, c.name.clone())).collect::<Vec<_>>());
    let chars_list_changed = *screen == NativeConnectionScreen::CharacterSelect && *last_chars_sig != current_chars_sig;
    let selection_changed = *screen == NativeConnectionScreen::CharacterSelect && *last_selected_guid != state.selected_character_guid;

    if *screen != wanted_screen || selection_changed || chars_list_changed {
        *screen = wanted_screen;
        *last_selected_guid = state.selected_character_guid;
        *last_chars_sig = current_chars_sig;
        let xml = match (*screen, &realms_opt, &chars_opt) {
            (NativeConnectionScreen::CharacterSelect, _, Some(chars)) => {
                character_select_framexml(chars, state.selected_character_guid, state.connected_realm_name.as_deref())
            }
            (NativeConnectionScreen::RealmList, Some((realms, _)), _) => realm_list_framexml(realms),
            _ => login_framexml(&params.pipeline_mode, &params.protocole),
        };
        let arena = parse_framexml(&xml);
        gui_state.load(arena, screen_rect);
        focus.focused = None;

        if *screen == NativeConnectionScreen::Login {
            if let Some(&idx) = gui_state.arena.by_name.get(HOST_EDITBOX) {
                gui_state.arena.nodes[idx].text = Some(params.host.clone());
            }
            if let Some(&idx) = gui_state.arena.by_name.get(PORT_EDITBOX) {
                gui_state.arena.nodes[idx].text = Some(params.port.clone());
            }
            if let Some(&idx) = gui_state.arena.by_name.get(ACCOUNT_EDITBOX) {
                gui_state.arena.nodes[idx].text = Some(params.username.clone());
            }
            gui_state.dirty = true;
        }
    }

    // Synchronise le contenu des `EditBox` (saisie clavier via
    // `quest3d_gui::focus::keyboard_text_input_system`) vers `ConnectionParams`.
    if *screen == NativeConnectionScreen::Login {
        if let Some(&idx) = gui_state.arena.by_name.get(HOST_EDITBOX) {
            if let Some(txt) = &gui_state.arena.nodes[idx].text {
                params.host = txt.clone();
            }
        }
        if let Some(&idx) = gui_state.arena.by_name.get(PORT_EDITBOX) {
            if let Some(txt) = &gui_state.arena.nodes[idx].text {
                params.port = txt.clone();
            }
        }
        if let Some(&idx) = gui_state.arena.by_name.get(ACCOUNT_EDITBOX) {
            if let Some(txt) = &gui_state.arena.nodes[idx].text {
                params.username = txt.clone();
            }
        }
        if let Some(&idx) = gui_state.arena.by_name.get(PASSWORD_EDITBOX) {
            if let Some(txt) = &gui_state.arena.nodes[idx].text {
                params.password = txt.clone();
            }
        }

        let status_text = match &state.status {
            ConnectionStatus::Idle => String::new(),
            ConnectionStatus::Testing => "Test de connexion en cours...".to_string(),
            ConnectionStatus::TestOk(elapsed) => format!("Serveur joignable ({} ms)", elapsed.as_millis()),
            ConnectionStatus::TestFailed(e) => format!("Echec du test : {e}"),
            ConnectionStatus::Connecting => "Authentification SRP6a en cours...".to_string(),
            ConnectionStatus::ConnectFailed(e) => format!("Erreur d'authentification : {e}"),
            ConnectionStatus::Connected { .. } => String::new(),
        };
        if let Some(&idx) = gui_state.arena.by_name.get(STATUS_TEXT) {
            if gui_state.arena.nodes[idx].text.as_deref() != Some(status_text.as_str()) {
                gui_state.arena.nodes[idx].text = Some(status_text);
                gui_state.dirty = true;
            }
        }
    }

    // Synchronise le formulaire de création de personnage (TSK-489)
    if *screen == NativeConnectionScreen::CharacterSelect {
        if let Some(ref form) = char_create_form {
            let form_open = form.0.open;
            let mut modified = set_visible(&mut gui_state, "CharCreateFrame", form_open);
            if form_open {
                modified |= set_text(&mut gui_state, "CharCreateRaceLabel", &format!("Race : {}", race_name(form.0.race)));
                modified |= set_text(&mut gui_state, "CharCreateClassLabel", &format!("Classe : {}", class_name(form.0.class)));
                modified |= set_text(&mut gui_state, "CharCreateGenderLabel", &format!("Genre : {}", if form.0.gender == 0 { "Mâle" } else { "Femelle" }));
            }
            if modified {
                reload(&mut gui_state);
            }
        }
    }

    // Dispatch des clics
    for ev in gui_events.read() {
        if ev.script != "OnClick" {
            continue;
        }
        match ev.widget_name.as_str() {
            "AccountLoginPipelineButton" => {
                params.pipeline_mode = match params.pipeline_mode.as_str() {
                    "mpq" => "bake".to_string(),
                    "bake" => "auto".to_string(),
                    "auto" => "dual".to_string(),
                    "dual" => "cdn".to_string(),
                    _ => "mpq".to_string(),
                };
                save(&params);
                *screen = NativeConnectionScreen::None;
            }
            // TSK-1003 : le protocole tourne entre 3.3.5 et 4.4.2 ; le port suit (3724 ou 1119).
            #[cfg(feature = "cata")]
            "AccountLoginProtocoleButton" => {
                let suivant = if params.protocole == super::connection::PROTOCOLE_4_4_2 { super::connection::PROTOCOLE_3_3_5 } else { super::connection::PROTOCOLE_4_4_2 };
                let port_par_defaut = if params.protocole == super::connection::PROTOCOLE_4_4_2 { "1119" } else { "3724" };
                if params.port.trim() == port_par_defaut {
                    params.port = if suivant == super::connection::PROTOCOLE_4_4_2 { "1119".to_string() } else { "3724".to_string() };
                }
                params.protocole = suivant.to_string();
                save(&params);
                *screen = NativeConnectionScreen::None;
            }
            "AccountLoginTestButton" => {
                let trimmed_port = params.port.trim();
                if let Ok(port) = trimmed_port.parse::<u16>() {
                    save(&params);
                    state.status = ConnectionStatus::Testing;
                    if let Some(&idx) = gui_state.arena.by_name.get(STATUS_TEXT) {
                        gui_state.arena.nodes[idx].text = Some("Test de connexion en cours...".to_string());
                        gui_state.dirty = true;
                    }
                    let (tx, rx) = channel();
                    *channels.test_rx.lock().unwrap() = Some(rx);
                    info!(target: "net", "connection_native: test de connexion vers {}:{}", params.host.trim(), port);
                    spawn_test(params.host.trim().to_string(), port, tx);
                } else {
                    warn!(target: "gui", "connection_native: port invalide '{}'", params.port);
                }
            }
            "AccountLoginLoginButton" => {
                let trimmed_port = params.port.trim();
                // TSK-1003 : le protocole moderne n'a pas encore sa connexion (etape 2 du ticket).
                #[cfg(feature = "cata")]
                if params.protocole == super::connection::PROTOCOLE_4_4_2 {
                    save(&params);
                    if let Some(&idx) = gui_state.arena.by_name.get(STATUS_TEXT) {
                        gui_state.arena.nodes[idx].text = Some(format!("Protocole {} : connexion Battle.net non encore cablee (TSK-1003, etape 2).", quest3d_net_moderne::VERSION));
                        gui_state.dirty = true;
                    }
                    continue;
                }
                if let Ok(port) = trimmed_port.parse::<u16>() {
                    save(&params);
                    state.status = ConnectionStatus::Connecting;
                    if let Some(&idx) = gui_state.arena.by_name.get(STATUS_TEXT) {
                        gui_state.arena.nodes[idx].text = Some("Authentification SRP6a en cours...".to_string());
                        gui_state.dirty = true;
                    }
                    let (tx, rx) = channel();
                    *channels.connect_rx.lock().unwrap() = Some(rx);
                    info!(
                        target: "net",
                        "connection_native: lancement authentification vers {}:{} pour le compte '{}'",
                        params.host.trim(),
                        port,
                        params.username.trim()
                    );
                    spawn_connect(
                        params.host.trim().to_string(),
                        port,
                        params.username.trim().to_string(),
                        params.password.clone(),
                        tx,
                    );
                } else {
                    warn!(target: "gui", "connection_native: port invalide '{}'", params.port);
                }
            }
            "RealmListLogoutButton" => {
                state.status = ConnectionStatus::Idle;
            }
            name if name.starts_with("RealmButton") => {
                if let Some((realms, session_key)) = &realms_opt {
                    if let Some(idx_str) = name.strip_prefix("RealmButton") {
                        if let Ok(i) = idx_str.parse::<usize>() {
                            if let Some(realm) = realms.get(i) {
                                if let Some((host, port)) =
                                    realm.address.rsplit_once(':').and_then(|(h, p)| p.parse::<u16>().ok().map(|p| (h.to_string(), p)))
                                {
                                    connect_world(&world_conn, host, port, params.username.clone(), session_key.clone(), realm.id as u32);
                                    world_status.0 = WorldStatus::Connecting;
                                    state.connected_realm_name = Some(realm.name.clone());
                                }
                            }
                        }
                    }
                }
            }
            name if name.starts_with("CharSelectChar") => {
                if let Some(chars) = &chars_opt {
                    if let Some(idx_str) = name.strip_prefix("CharSelectChar") {
                        if let Ok(i) = idx_str.parse::<usize>() {
                            if let Some(c) = chars.get(i) {
                                state.selected_character_guid = Some(c.guid);
                            }
                        }
                    }
                }
            }
            "CharSelectEnterWorldButton" => {
                if let Some(guid) = state.selected_character_guid {
                    if let Ok(guard) = world_conn.handle.lock() {
                        if let Some(handle) = guard.as_ref() {
                            let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::SelectCharacter(guid));
                        }
                    }
                }
            }
            "CharSelectBackButton" => {
                world_status.0 = WorldStatus::Idle;
            }
            "CharSelectCreateButton" => {
                if let Some(ref mut form) = char_create_form {
                    form.0.open = true;
                    form.0.name.clear();
                    set_text(&mut gui_state, CHAR_CREATE_NAME_EDITBOX, "");
                    set_text(&mut gui_state, CHAR_CREATE_STATUS_TEXT, "");
                    set_visible(&mut gui_state, "CharCreateFrame", true);
                    reload(&mut gui_state);
                }
            }
            "CharSelectDeleteButton" => {
                if let Some(guid) = state.selected_character_guid {
                    if let Ok(guard) = world_conn.handle.lock() {
                        if let Some(handle) = guard.as_ref() {
                            let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::DeleteCharacter(guid));
                        }
                    }
                }
            }
            "CharCreateCancelButton" => {
                if let Some(ref mut form) = char_create_form {
                    form.0.open = false;
                    set_visible(&mut gui_state, "CharCreateFrame", false);
                    reload(&mut gui_state);
                }
            }
            "CharCreateRacePrevButton" => {
                if let Some(ref mut form) = char_create_form {
                    form.0.race = prev_race(form.0.race);
                }
            }
            "CharCreateRaceNextButton" => {
                if let Some(ref mut form) = char_create_form {
                    form.0.race = next_race(form.0.race);
                }
            }
            "CharCreateClassPrevButton" => {
                if let Some(ref mut form) = char_create_form {
                    form.0.class = prev_class(form.0.class);
                }
            }
            "CharCreateClassNextButton" => {
                if let Some(ref mut form) = char_create_form {
                    form.0.class = next_class(form.0.class);
                }
            }
            "CharCreateGenderButton" => {
                if let Some(ref mut form) = char_create_form {
                    form.0.gender = if form.0.gender == 0 { 1 } else { 0 };
                }
            }
            "CharCreateConfirmButton" => {
                let name = get_text(&gui_state, CHAR_CREATE_NAME_EDITBOX).trim().to_string();
                if name.len() >= 2 {
                    if let Some(ref mut form) = char_create_form {
                        if let Ok(guard) = world_conn.handle.lock() {
                            if let Some(handle) = guard.as_ref() {
                                let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::CreateCharacter(
                                    quest3d_net::world::CharCreateRequest {
                                        name: name.clone(),
                                        race: form.0.race,
                                        class: form.0.class,
                                        gender: form.0.gender,
                                        skin: 0,
                                        face: 0,
                                        hair_style: 0,
                                        hair_color: 0,
                                        facial_hair: 0,
                                    }
                                ));
                                info!("Création de personnage demandée : nom='{}', race={}, classe={}, genre={}", name, form.0.race, form.0.class, form.0.gender);
                            }
                        }
                        form.0.open = false;
                        set_visible(&mut gui_state, "CharCreateFrame", false);
                        reload(&mut gui_state);
                    }
                } else {
                    set_text(&mut gui_state, CHAR_CREATE_STATUS_TEXT, "Nom trop court (min 2 caractères)");
                    reload(&mut gui_state);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tsk642_libelles_des_boutons {
    use quest3d_gui::widget::Rect;

    /// TSK-642 : sur l'écran de login réel, chaque libellé de bouton (FontString
    /// sans ancre ni taille) doit couvrir tout son bouton — c'est ce rectangle qui
    /// centre le texte au rendu. La dimension intrinsèque introduite en TSK-640 le
    /// rétrécissait au coin haut-gauche.
    #[test]
    fn chaque_libelle_couvre_exactement_son_bouton() {
        let arena = quest3d_gui::parser::parse_framexml(&super::login_framexml("mpq", "3.3.5"));
        let ecran = Rect { x: 0.0, y: 0.0, w: 1280.0, h: 720.0 };
        let rects = quest3d_gui::layout::solve_layout(&arena, ecran);

        for (bouton, libelle) in [
            ("AccountLoginTestButton", "AccountLoginTestButtonText"),
            ("AccountLoginLoginButton", "AccountLoginLoginButtonText"),
            ("AccountLoginPipelineButton", "AccountLoginPipelineButtonText"),
            ("AccountLoginProtocoleButton", "AccountLoginProtocoleButtonText"),
        ] {
            let idx_bouton = arena.find(bouton).unwrap_or_else(|| panic!("{bouton} absent"));
            let idx_libelle = arena.find(libelle).unwrap_or_else(|| panic!("{libelle} absent"));
            assert_eq!(rects[&idx_libelle], rects[&idx_bouton], "{libelle} ne couvre pas {bouton}");
        }
    }
}
