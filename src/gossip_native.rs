//! Module `gossip_native` (TSK-454 étape 3.6 / TSK-492) : remplacement natif FrameXML
//! du dialogue PNJ egui (`gossip_ui::gossip_ui_system`). `GossipFrame` est
//! injecté dans le document unique `hud_native::HUD_FRAMEXML`.

use bevy::prelude::*;
use quest3d_gui::{GuiInputEvent, GuiState};

use crate::gossip_ui::GossipWindow;
use crate::gui_widget_sync::{reload, set_color, set_text, set_texture, set_visible};
use crate::net_entities::{NameCache, QuestLog};
use crate::net_movement::WorldConnection;
use quest3d_net::world::gossip::{GossipOption, QuestRewardItem};
use quest3d_net::world::WorldCommand;

const GOSSIP_OPTION_SLOTS: usize = 8;
const GOSSIP_QUEST_SLOTS: usize = 8;
const REWARD_SLOTS: usize = 6;
const CHOICE_SLOTS: usize = 6;

fn option_slot_xml(i: usize, y: i32) -> String {
    format!(
        r#"
                <Button name="GossipOptionButton{i}" hidden="true">
                    <Size><AbsDimension x="380" y="26"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="{y}"/></Offset></Anchor></Anchors>
                    <Layers>
                        <Layer level="BACKGROUND">
                            <Texture file="Interface\QuestFrame\UI-QuestLogTitleHighlight" alphaMode="ADD">
                                <Size><AbsDimension x="380" y="26"/></Size>
                                <Anchors><Anchor point="CENTER"/></Anchors>
                            </Texture>
                        </Layer>
                        <Layer level="ARTWORK">
                            <FontString name="GossipOptionButton{i}Text" text="" justifyH="LEFT">
                                <Size><AbsDimension x="368" y="18"/></Size>
                                <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="8" y="0"/></Offset></Anchor></Anchors>
                            </FontString>
                        </Layer>
                    </Layers>
                </Button>
"#
    )
}

fn quest_slot_xml(i: usize, y: i32) -> String {
    format!(
        r#"
                <Button name="GossipQuestButton{i}" hidden="true">
                    <Size><AbsDimension x="380" y="26"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="{y}"/></Offset></Anchor></Anchors>
                    <Layers>
                        <Layer level="BACKGROUND">
                            <Texture file="Interface\QuestFrame\UI-QuestLogTitleHighlight" alphaMode="ADD">
                                <Size><AbsDimension x="380" y="26"/></Size>
                                <Anchors><Anchor point="CENTER"/></Anchors>
                            </Texture>
                        </Layer>
                        <Layer level="ARTWORK">
                            <FontString name="GossipQuestButton{i}Text" text="" justifyH="LEFT">
                                <Size><AbsDimension x="368" y="18"/></Size>
                                <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="8" y="0"/></Offset></Anchor></Anchors>
                            </FontString>
                        </Layer>
                    </Layers>
                </Button>
"#
    )
}

fn reward_line_xml(prefix: &str, i: usize, y: i32) -> String {
    format!(
        r#"
                    <Frame name="{prefix}{i}" hidden="true">
                        <Size><AbsDimension x="380" y="24"/></Size>
                        <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="{y}"/></Offset></Anchor></Anchors>
                        <Layers>
                            <Layer level="BACKGROUND">
                                <Texture name="{prefix}{i}Border" file="Interface\Buttons\UI-Quickslot2">
                                    <Size><AbsDimension x="22" y="22"/></Size>
                                    <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                                </Texture>
                                <Texture name="{prefix}{i}Icon">
                                    <Size><AbsDimension x="18" y="18"/></Size>
                                    <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="2" y="0"/></Offset></Anchor></Anchors>
                                </Texture>
                            </Layer>
                            <Layer level="ARTWORK">
                                <FontString name="{prefix}{i}Text" text="" justifyH="LEFT">
                                    <Size><AbsDimension x="350" y="18"/></Size>
                                    <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="28" y="0"/></Offset></Anchor></Anchors>
                                </FontString>
                            </Layer>
                        </Layers>
                    </Frame>
"#
    )
}

fn choice_button_xml(i: usize, y: i32) -> String {
    format!(
        r#"
                    <Button name="GossipOfferChoiceButton{i}" hidden="true">
                        <Size><AbsDimension x="380" y="26"/></Size>
                        <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="{y}"/></Offset></Anchor></Anchors>
                        <Layers>
                            <Layer level="BACKGROUND">
                                <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                                    <Size><AbsDimension x="380" y="26"/></Size>
                                    <Anchors><Anchor point="CENTER"/></Anchors>
                                    <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                                </Texture>
                                <Texture name="GossipOfferChoiceButton{i}Border" file="Interface\Buttons\UI-Quickslot2">
                                    <Size><AbsDimension x="22" y="22"/></Size>
                                    <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="4" y="0"/></Offset></Anchor></Anchors>
                                </Texture>
                                <Texture name="GossipOfferChoiceButton{i}Icon">
                                    <Size><AbsDimension x="18" y="18"/></Size>
                                    <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="6" y="0"/></Offset></Anchor></Anchors>
                                </Texture>
                            </Layer>
                            <Layer level="ARTWORK">
                                <FontString name="GossipOfferChoiceButton{i}Text" text="" justifyH="LEFT">
                                    <Size><AbsDimension x="340" y="18"/></Size>
                                    <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="32" y="0"/></Offset></Anchor></Anchors>
                                </FontString>
                            </Layer>
                        </Layers>
                    </Button>
"#
    )
}

/// Génère le bloc FrameXML `GossipFrame` (4 sous-conteneurs Menu/Details/
/// OfferReward/RequestItems basculés par visibilité), à injecter dans
/// `hud_native::HUD_FRAMEXML`.
pub fn gossip_framexml() -> String {
    let mut xml = String::new();
    xml.push_str(
        r#"
    <!-- 10. DIALOGUE PNJ (GossipFrame, TSK-454 / TSK-467 / TSK-492) -->
    <Frame name="GossipFrame" frameStrata="DIALOG" hidden="true" movable="true">
        <Size><AbsDimension x="440" y="530"/></Size>
        <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="60" y="-100"/></Offset></Anchor></Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <!-- Fond général de la fenêtre -->
                <Texture name="GossipFrameBg" file="Interface\DialogFrame\UI-DialogBox-Background" sliceBorder="16">
                    <Size><AbsDimension x="440" y="530"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                    <Color r="0.06" g="0.06" b="0.08" a="0.96"/>
                </Texture>
                <!-- En-tête décoratif -->
                <Texture name="GossipFrameHeaderBg" file="Interface\DialogFrame\UI-DialogBox-Header">
                    <Size><AbsDimension x="256" y="64"/></Size>
                    <Anchors><Anchor point="TOP"><Offset><AbsDimension x="0" y="12"/></Offset></Anchor></Anchors>
                </Texture>
            </Layer>
            <Layer level="ARTWORK">
                <FontString name="GossipFrameTitle" text="Dialogue" justifyH="CENTER">
                    <Size><AbsDimension x="230" y="16"/></Size>
                    <Anchors><Anchor point="TOP"><Offset><AbsDimension x="0" y="-12"/></Offset></Anchor></Anchors>
                    <Color r="1.0" g="0.82" b="0.0" a="1.0"/>
                </FontString>
            </Layer>
        </Layers>
        <Frames>
            <Button name="GossipMenuCloseButton">
                <Size><AbsDimension x="32" y="32"/></Size>
                <Anchors><Anchor point="TOPRIGHT"><Offset><AbsDimension x="-10" y="-6"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="ARTWORK">
                        <Texture file="Interface\Buttons\UI-Panel-MinimizeButton-Up">
                            <Size><AbsDimension x="32" y="32"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                    </Layer>
                </Layers>
            </Button>

            <!-- 1. Menu de dialogue standard -->
            <Frame name="GossipMenuContainer" hidden="true">
                <Size><AbsDimension x="396" y="210"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="22" y="-48"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Tooltips\UI-Tooltip-Background" sliceBorder="10">
                            <Size><AbsDimension x="396" y="210"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                            <Color r="0.02" g="0.03" b="0.05" a="0.85"/>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="GossipMenuGreetingText" text="Salutations, voyageur." justifyH="LEFT" justifyV="TOP">
                            <Size><AbsDimension x="380" y="36"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="8" y="-8"/></Offset></Anchor></Anchors>
                            <Color r="0.95" g="0.92" b="0.82" a="1.0"/>
                        </FontString>
                    </Layer>
                </Layers>
                <Frames>
"#,
    );
    for i in 0..GOSSIP_OPTION_SLOTS {
        xml.push_str(&option_slot_xml(i, -46 - (i as i32) * 26));
    }
    xml.push_str(
        r#"                </Frames>
            </Frame>

            <!-- 1b. Liste des quêtes du PNJ -->
            <Frame name="GossipMenuQuestsContainer" hidden="true">
                <Size><AbsDimension x="396" y="210"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="22" y="-266"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Tooltips\UI-Tooltip-Background" sliceBorder="10">
                            <Size><AbsDimension x="396" y="210"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                            <Color r="0.02" g="0.03" b="0.05" a="0.85"/>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="GossipMenuQuestsHeader" text="📜 Quêtes disponibles :" justifyH="LEFT">
                            <Size><AbsDimension x="380" y="16"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="8" y="-8"/></Offset></Anchor></Anchors>
                            <Color r="1.0" g="0.82" b="0.0" a="1.0"/>
                        </FontString>
                    </Layer>
                </Layers>
                <Frames>
"#,
    );
    for i in 0..GOSSIP_QUEST_SLOTS {
        xml.push_str(&quest_slot_xml(i, -28 - (i as i32) * 26));
    }
    xml.push_str(
        r#"                </Frames>
            </Frame>

            <!-- 2. Détails d'une quête offerte -->
            <Frame name="GossipDetailsContainer" hidden="true">
                <Size><AbsDimension x="396" y="460"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="22" y="-48"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <!-- Boîte descriptive -->
                        <Texture file="Interface\Tooltips\UI-Tooltip-Background" sliceBorder="10">
                            <Size><AbsDimension x="396" y="210"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="-24"/></Offset></Anchor></Anchors>
                            <Color r="0.02" g="0.03" b="0.05" a="0.85"/>
                        </Texture>
                        <!-- Boîte récompenses -->
                        <Texture file="Interface\Tooltips\UI-Tooltip-Background" sliceBorder="10">
                            <Size><AbsDimension x="396" y="180"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="-242"/></Offset></Anchor></Anchors>
                            <Color r="0.02" g="0.03" b="0.05" a="0.85"/>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="GossipDetailsTitle" text="" justifyH="LEFT">
                            <Size><AbsDimension x="390" y="20"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="4" y="0"/></Offset></Anchor></Anchors>
                            <Color r="1.0" g="0.82" b="0.0" a="1.0"/>
                        </FontString>
                        <FontString name="GossipDetailsText" text="" justifyH="LEFT" justifyV="TOP">
                            <Size><AbsDimension x="380" y="196"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="8" y="-30"/></Offset></Anchor></Anchors>
                            <Color r="0.95" g="0.92" b="0.82" a="1.0"/>
                        </FontString>
                        <FontString name="GossipDetailsRewardsHeader" text="🎁 Récompenses prévues :" justifyH="LEFT">
                            <Size><AbsDimension x="380" y="16"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="8" y="-248"/></Offset></Anchor></Anchors>
                            <Color r="1.0" g="0.82" b="0.0" a="1.0"/>
                        </FontString>
                    </Layer>
                </Layers>
                <Frames>
"#,
    );
    for i in 0..REWARD_SLOTS {
        xml.push_str(&reward_line_xml("GossipDetailsReward", i, -268 - i as i32 * 24));
    }
    xml.push_str(
        r#"                    <Button name="GossipDetailsAcceptButton">
                        <Size><AbsDimension x="170" y="28"/></Size>
                        <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="6" y="6"/></Offset></Anchor></Anchors>
                        <Layers>
                            <Layer level="BACKGROUND">
                                <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                                    <Size><AbsDimension x="170" y="28"/></Size>
                                    <Anchors><Anchor point="CENTER"/></Anchors>
                                    <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                                </Texture>
                            </Layer>
                            <Layer level="ARTWORK">
                                <FontString name="GossipDetailsAcceptButtonText" text="Accepter la quête">
                                    <Color r="0.4" g="0.95" b="0.4" a="1.0"/>
                                </FontString>
                            </Layer>
                        </Layers>
                    </Button>
                    <Button name="GossipDetailsCloseButton">
                        <Size><AbsDimension x="100" y="28"/></Size>
                        <Anchors><Anchor point="BOTTOMRIGHT"><Offset><AbsDimension x="-6" y="6"/></Offset></Anchor></Anchors>
                        <Layers>
                            <Layer level="BACKGROUND">
                                <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                                    <Size><AbsDimension x="100" y="28"/></Size>
                                    <Anchors><Anchor point="CENTER"/></Anchors>
                                    <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                                </Texture>
                            </Layer>
                            <Layer level="ARTWORK">
                                <FontString name="GossipDetailsCloseButtonText" text="Fermer"/>
                            </Layer>
                        </Layers>
                    </Button>
                </Frames>
            </Frame>

            <!-- 3. Rendu de quête / Récompenses -->
            <Frame name="GossipOfferRewardContainer" hidden="true">
                <Size><AbsDimension x="396" y="460"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="22" y="-48"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Tooltips\UI-Tooltip-Background" sliceBorder="10">
                            <Size><AbsDimension x="396" y="110"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="-24"/></Offset></Anchor></Anchors>
                            <Color r="0.02" g="0.03" b="0.05" a="0.85"/>
                        </Texture>
                        <Texture file="Interface\Tooltips\UI-Tooltip-Background" sliceBorder="10">
                            <Size><AbsDimension x="396" y="280"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="-142"/></Offset></Anchor></Anchors>
                            <Color r="0.02" g="0.03" b="0.05" a="0.85"/>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="GossipOfferTitle" text="" justifyH="LEFT">
                            <Size><AbsDimension x="390" y="20"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="4" y="0"/></Offset></Anchor></Anchors>
                            <Color r="1.0" g="0.82" b="0.0" a="1.0"/>
                        </FontString>
                        <FontString name="GossipOfferText" text="" justifyH="LEFT" justifyV="TOP">
                            <Size><AbsDimension x="380" y="98"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="8" y="-30"/></Offset></Anchor></Anchors>
                            <Color r="0.95" g="0.92" b="0.82" a="1.0"/>
                        </FontString>
                        <FontString name="GossipOfferRewardsHeader" text="🎁 Récompenses :" justifyH="LEFT">
                            <Size><AbsDimension x="380" y="16"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="8" y="-148"/></Offset></Anchor></Anchors>
                            <Color r="1.0" g="0.82" b="0.0" a="1.0"/>
                        </FontString>
                    </Layer>
                </Layers>
                <Frames>
"#,
    );
    for i in 0..REWARD_SLOTS {
        xml.push_str(&reward_line_xml("GossipOfferReward", i, -168 - i as i32 * 24));
    }
    for i in 0..CHOICE_SLOTS {
        xml.push_str(&choice_button_xml(i, -260 - i as i32 * 28));
    }
    xml.push_str(
        r#"                    <Button name="GossipOfferCompleteButton">
                        <Size><AbsDimension x="180" y="28"/></Size>
                        <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="6" y="6"/></Offset></Anchor></Anchors>
                        <Layers>
                            <Layer level="BACKGROUND">
                                <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                                    <Size><AbsDimension x="180" y="28"/></Size>
                                    <Anchors><Anchor point="CENTER"/></Anchors>
                                    <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                                </Texture>
                            </Layer>
                            <Layer level="ARTWORK">
                                <FontString name="GossipOfferCompleteButtonText" text="Compléter la quête">
                                    <Color r="0.4" g="0.95" b="0.4" a="1.0"/>
                                </FontString>
                            </Layer>
                        </Layers>
                    </Button>
                    <Button name="GossipOfferCloseButton">
                        <Size><AbsDimension x="100" y="28"/></Size>
                        <Anchors><Anchor point="BOTTOMRIGHT"><Offset><AbsDimension x="-6" y="6"/></Offset></Anchor></Anchors>
                        <Layers>
                            <Layer level="BACKGROUND">
                                <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                                    <Size><AbsDimension x="100" y="28"/></Size>
                                    <Anchors><Anchor point="CENTER"/></Anchors>
                                    <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                                </Texture>
                            </Layer>
                            <Layer level="ARTWORK">
                                <FontString name="GossipOfferCloseButtonText" text="Fermer"/>
                            </Layer>
                        </Layers>
                    </Button>
                </Frames>
            </Frame>

            <!-- 4. Quête en cours / dialogue de vérification -->
            <Frame name="GossipRequestItemsContainer" hidden="true">
                <Size><AbsDimension x="396" y="460"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="22" y="-48"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Tooltips\UI-Tooltip-Background" sliceBorder="10">
                            <Size><AbsDimension x="396" y="380"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="-24"/></Offset></Anchor></Anchors>
                            <Color r="0.02" g="0.03" b="0.05" a="0.85"/>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="GossipRequestTitle" text="" justifyH="LEFT">
                            <Size><AbsDimension x="390" y="20"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="4" y="0"/></Offset></Anchor></Anchors>
                            <Color r="1.0" g="0.82" b="0.0" a="1.0"/>
                        </FontString>
                        <FontString name="GossipRequestText" text="" justifyH="LEFT" justifyV="TOP">
                            <Size><AbsDimension x="380" y="320"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="8" y="-30"/></Offset></Anchor></Anchors>
                            <Color r="0.95" g="0.92" b="0.82" a="1.0"/>
                        </FontString>
                        <FontString name="GossipRequestNotCompletableText" text="⏳ Objectifs non terminés." hidden="true" justifyH="LEFT">
                            <Size><AbsDimension x="380" y="18"/></Size>
                            <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="10" y="44"/></Offset></Anchor></Anchors>
                            <Color r="1.0" g="0.8" b="0.2" a="1.0"/>
                        </FontString>
                    </Layer>
                </Layers>
                <Frames>
                    <Button name="GossipRequestContinueButton" hidden="true">
                        <Size><AbsDimension x="140" y="28"/></Size>
                        <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="6" y="6"/></Offset></Anchor></Anchors>
                        <Layers>
                            <Layer level="BACKGROUND">
                                <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                                    <Size><AbsDimension x="140" y="28"/></Size>
                                    <Anchors><Anchor point="CENTER"/></Anchors>
                                    <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                                </Texture>
                            </Layer>
                            <Layer level="ARTWORK">
                                <FontString name="GossipRequestContinueButtonText" text="Continuer">
                                    <Color r="0.4" g="0.95" b="0.4" a="1.0"/>
                                </FontString>
                            </Layer>
                        </Layers>
                    </Button>
                    <Button name="GossipRequestCloseButton">
                        <Size><AbsDimension x="100" y="28"/></Size>
                        <Anchors><Anchor point="BOTTOMRIGHT"><Offset><AbsDimension x="-6" y="6"/></Offset></Anchor></Anchors>
                        <Layers>
                            <Layer level="BACKGROUND">
                                <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                                    <Size><AbsDimension x="100" y="28"/></Size>
                                    <Anchors><Anchor point="CENTER"/></Anchors>
                                    <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                                </Texture>
                            </Layer>
                            <Layer level="ARTWORK"><FontString name="GossipRequestCloseButtonText" text="Fermer"/></Layer>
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

#[allow(dead_code)]
pub(crate) enum GossipCommand {
    SelectOption { menu_id: u32, option_id: u32 },
    QueryQuest { quest_id: u32 },
    CompleteActiveQuest { quest_id: u32 },
    AcceptQuest { quest_id: u32 },
    RequestReward { quest_id: u32 },
    ChooseReward { quest_id: u32, reward_index: u32 },
    ListInventory,
    TrainerList,
    BinderActivate,
}

pub(crate) fn classify_option(option: &GossipOption, menu_id: u32) -> GossipCommand {
    let lower_text = option.text.to_lowercase();
    let is_vendor = option.icon == 1 || ["marchand", "vendre", "acheter", "marchandise"].iter().any(|k| lower_text.contains(k));
    let is_trainer = option.icon == 3 || ["entraîner", "entrainer", "apprendre", "maître", "maitre"].iter().any(|k| lower_text.contains(k));
    let is_innkeeper = option.icon == 4 || ["foyer", "home", "auberge", "lier"].iter().any(|k| lower_text.contains(k));

    if is_vendor {
        GossipCommand::ListInventory
    } else if is_trainer {
        GossipCommand::TrainerList
    } else if is_innkeeper {
        // TSK-781 : comme le client d'origine, on choisit l'option ; le serveur repond par
        // `SMSG_BINDER_CONFIRM`, la boite `CONFIRM_BINDER` s'ouvre et son acceptation envoie
        // `CMSG_BINDER_ACTIVATE`.
        GossipCommand::SelectOption { menu_id, option_id: option.id }
    } else {
        GossipCommand::SelectOption { menu_id, option_id: option.id }
    }
}

fn option_prefix(option: &GossipOption) -> &'static str {
    let lower_text = option.text.to_lowercase();
    if option.icon == 1 || ["marchand", "vendre", "acheter", "marchandise"].iter().any(|k| lower_text.contains(k)) {
        "🪙 "
    } else if option.icon == 3 || ["entraîner", "entrainer", "apprendre", "maître", "maitre"].iter().any(|k| lower_text.contains(k)) {
        "✨ "
    } else if option.icon == 2 || lower_text.contains("vol") || lower_text.contains("voyag") {
        "🦅 "
    } else if option.icon == 4 || ["foyer", "home", "auberge", "lier"].iter().any(|k| lower_text.contains(k)) {
        "🏠 "
    } else {
        "💬 "
    }
}

fn parse_slot_index(widget_name: &str, prefix: &str) -> Option<usize> {
    widget_name.strip_prefix(prefix)?.parse().ok()
}

struct RewardLine {
    text: String,
    icon_path: Option<String>,
}

fn item_reward_line(item: &QuestRewardItem, prefix: &str, name_cache: &NameCache, icon_cache: &crate::icon_cache::IconCache) -> RewardLine {
    let text = format!("{prefix}{} x{}", item_display_name(item.item_id, name_cache), item.count);
    let icon_path = name_cache
        .items
        .get(&item.item_id)
        .and_then(|info| icon_cache.get_item_icon_name(info.display_id))
        .map(|icon| format!("Interface\\Icons\\{icon}"));
    RewardLine { text, icon_path }
}

fn reward_summary_lines(
    reward_xp: u32,
    reward_money: u32,
    reward_items: &[QuestRewardItem],
    reward_choice_items: &[QuestRewardItem],
    name_cache: &NameCache,
    icon_cache: &crate::icon_cache::IconCache,
) -> Vec<RewardLine> {
    let mut lines = Vec::new();
    if reward_xp > 0 {
        lines.push(RewardLine { text: format!("✨ +{reward_xp} XP"), icon_path: None });
    }
    if reward_money > 0 {
        let po = reward_money / 10000;
        let pa = (reward_money % 10000) / 100;
        let pc = reward_money % 100;
        lines.push(RewardLine { text: format!("🪙 {po} po {pa} pa {pc} pc"), icon_path: None });
    }
    for item in reward_items {
        lines.push(item_reward_line(item, "", name_cache, icon_cache));
    }
    for item in reward_choice_items {
        lines.push(item_reward_line(item, "Au choix : ", name_cache, icon_cache));
    }
    lines
}

pub(crate) fn query_missing_reward_items(items: &[QuestRewardItem], name_cache: &NameCache, npc_guid: u64, world_conn: &WorldConnection) {
    let Ok(guard) = world_conn.handle.lock() else { return };
    let Some(handle) = guard.as_ref() else { return };
    for item in items {
        if !name_cache.items.contains_key(&item.item_id) {
            let _ = handle.commands_tx.send(WorldCommand::QueryItem { entry: item.item_id, guid: npc_guid });
        }
    }
}

fn item_display_name(item_id: u32, name_cache: &NameCache) -> String {
    name_cache.items.get(&item_id).map(|info| info.name.clone()).unwrap_or_else(|| format!("Objet #{item_id}"))
}

fn sync_lines(gui_state: &mut GuiState, prefix: &str, slots: usize, lines: &[RewardLine]) -> bool {
    let mut modified = false;
    for i in 0..slots {
        let name = format!("{prefix}{i}");
        let line = lines.get(i);
        modified |= set_visible(gui_state, &name, line.is_some());
        modified |= set_text(gui_state, &format!("{name}Text"), line.map(|l| l.text.as_str()).unwrap_or(""));
        let icon_path = line.and_then(|l| l.icon_path.as_deref()).unwrap_or("");
        modified |= set_texture(gui_state, &format!("{name}Icon"), icon_path);
        modified |= set_visible(gui_state, &format!("{name}Border"), !icon_path.is_empty());
    }
    modified
}

pub fn gossip_native_ui_system(
    mut gui_state: ResMut<GuiState>,
    mut window: ResMut<GossipWindow>,
    quest_log: Res<QuestLog>,
    name_cache: Res<NameCache>,
    icon_cache: Res<crate::icon_cache::IconCache>,
    world_conn: Res<WorldConnection>,
    mut gui_events: MessageReader<GuiInputEvent>,
    // TSK-928 : ne tourne qu'en famille `Dialogue` native (`famille_native`, main.rs).
) {
    if !gui_state.arena.by_name.contains_key("GossipFrame") {
        gui_events.clear();
        return;
    }

    let clicks: Vec<String> = gui_events.read().filter(|e| e.script == "OnClick").map(|e| e.widget_name.clone()).collect();

    let mut action: Option<GossipCommand> = None;
    let mut npc_guid = 0u64;
    let mut close = false;

    match &*window {
        GossipWindow::Closed => {}
        GossipWindow::Menu(msg) => {
            npc_guid = msg.npc_guid;
            for click in &clicks {
                if click == "GossipMenuCloseButton" {
                    close = true;
                } else if let Some(idx) = parse_slot_index(click, "GossipOptionButton") {
                    if let Some(option) = msg.options.get(idx) {
                        action = Some(classify_option(option, msg.menu_id));
                        close = true;
                    }
                } else if let Some(idx) = parse_slot_index(click, "GossipQuestButton") {
                    if let Some(quest) = msg.quests.get(idx) {
                        let is_in_log = quest_log.entries.iter().any(|e| e.as_ref().map(|x| x.quest_id) == Some(quest.quest_id));
                        let is_completable = is_in_log || matches!(quest.quest_icon, 5 | 6 | 10);
                        action = Some(if is_completable {
                            GossipCommand::CompleteActiveQuest { quest_id: quest.quest_id }
                        } else {
                            GossipCommand::QueryQuest { quest_id: quest.quest_id }
                        });
                        close = true;
                    }
                }
            }
        }
        GossipWindow::Details(details) => {
            npc_guid = details.npc_guid;
            for click in &clicks {
                match click.as_str() {
                    "GossipMenuCloseButton" | "GossipDetailsCloseButton" => close = true,
                    "GossipDetailsAcceptButton" => {
                        action = Some(GossipCommand::AcceptQuest { quest_id: details.quest_id });
                        close = true;
                    }
                    _ => {}
                }
            }
        }
        GossipWindow::OfferReward(offer) => {
            npc_guid = offer.npc_guid;
            for click in &clicks {
                if click == "GossipMenuCloseButton" || click == "GossipOfferCloseButton" {
                    close = true;
                } else if click == "GossipOfferCompleteButton" && offer.reward_choice_items.is_empty() {
                    action = Some(GossipCommand::ChooseReward { quest_id: offer.quest_id, reward_index: 0 });
                    close = true;
                } else if let Some(idx) = parse_slot_index(click, "GossipOfferChoiceButton") {
                    if offer.reward_choice_items.get(idx).is_some() {
                        action = Some(GossipCommand::ChooseReward { quest_id: offer.quest_id, reward_index: idx as u32 });
                        close = true;
                    }
                }
            }
        }
        GossipWindow::RequestItems(req) => {
            npc_guid = req.npc_guid;
            for click in &clicks {
                match click.as_str() {
                    "GossipMenuCloseButton" | "GossipRequestCloseButton" => close = true,
                    "GossipRequestContinueButton" if req.completable => {
                        action = Some(GossipCommand::RequestReward { quest_id: req.quest_id });
                        close = true;
                    }
                    _ => {}
                }
            }
        }
    }

    let (menu_visible, details_visible, offer_visible, request_visible) = if close {
        (false, false, false, false)
    } else {
        match &*window {
            GossipWindow::Closed => (false, false, false, false),
            GossipWindow::Menu(_) => (true, false, false, false),
            GossipWindow::Details(_) => (false, true, false, false),
            GossipWindow::OfferReward(_) => (false, false, true, false),
            GossipWindow::RequestItems(_) => (false, false, false, true),
        }
    };

    let any_visible = menu_visible || details_visible || offer_visible || request_visible;
    let mut modified = set_visible(&mut gui_state, "GossipFrame", any_visible);
    modified |= set_visible(&mut gui_state, "GossipMenuContainer", menu_visible);
    modified |= set_visible(&mut gui_state, "GossipMenuQuestsContainer", menu_visible);
    modified |= set_visible(&mut gui_state, "GossipDetailsContainer", details_visible);
    modified |= set_visible(&mut gui_state, "GossipOfferRewardContainer", offer_visible);
    modified |= set_visible(&mut gui_state, "GossipRequestItemsContainer", request_visible);

    if !close {
        match &*window {
            GossipWindow::Menu(msg) => {
                let npc_entry = (msg.npc_guid & 0x0000_0000_FFFF_FFFF) as u32;
                let title = name_cache.creatures.get(&npc_entry).cloned().unwrap_or_else(|| "Dialogue".to_string());
                modified |= set_text(&mut gui_state, "GossipFrameTitle", &title);
                for i in 0..GOSSIP_OPTION_SLOTS {
                    let name = format!("GossipOptionButton{i}");
                    let option = msg.options.get(i);
                    modified |= set_visible(&mut gui_state, &name, option.is_some());
                    if let Some(option) = option {
                        modified |= set_text(&mut gui_state, &format!("{name}Text"), &format!("{}{}", option_prefix(option), option.text));
                    }
                }
                for i in 0..GOSSIP_QUEST_SLOTS {
                    let name = format!("GossipQuestButton{i}");
                    let quest = msg.quests.get(i);
                    modified |= set_visible(&mut gui_state, &name, quest.is_some());
                    if let Some(quest) = quest {
                        let is_in_log = quest_log.entries.iter().any(|e| e.as_ref().map(|x| x.quest_id) == Some(quest.quest_id));
                        let is_completable = is_in_log || matches!(quest.quest_icon, 5 | 6 | 10);
                        let label = if is_completable {
                            format!("✓ [Quête à rendre] {}", quest.title)
                        } else {
                            format!("📜 [Quête] {}", quest.title)
                        };
                        modified |= set_text(&mut gui_state, &format!("{name}Text"), &label);
                        if is_completable {
                            modified |= set_color(&mut gui_state, &format!("{name}Text"), (0.4, 0.95, 0.4, 1.0));
                        } else {
                            modified |= set_color(&mut gui_state, &format!("{name}Text"), (1.0, 0.85, 0.2, 1.0));
                        }
                    }
                }
            }
            GossipWindow::Details(details) => {
                modified |= set_text(&mut gui_state, "GossipFrameTitle", "Nouvelle quête");
                modified |= set_text(&mut gui_state, "GossipDetailsTitle", &format!("📜 {}", details.title));
                let mut text = details.details.clone();
                if !details.objectives.is_empty() {
                    text.push_str("\n\n📌 Objectifs :\n");
                    text.push_str(&details.objectives);
                }
                modified |= set_text(&mut gui_state, "GossipDetailsText", &text);
                query_missing_reward_items(&details.reward_items, &name_cache, npc_guid, &world_conn);
                query_missing_reward_items(&details.reward_choice_items, &name_cache, npc_guid, &world_conn);
                let lines = reward_summary_lines(details.reward_xp, details.reward_money, &details.reward_items, &details.reward_choice_items, &name_cache, &icon_cache);
                modified |= sync_lines(&mut gui_state, "GossipDetailsReward", REWARD_SLOTS, &lines);
            }
            GossipWindow::OfferReward(offer) => {
                modified |= set_text(&mut gui_state, "GossipFrameTitle", "Rendre la quête");
                modified |= set_text(&mut gui_state, "GossipOfferTitle", &format!("📜 {}", offer.title));
                modified |= set_text(&mut gui_state, "GossipOfferText", &offer.reward_text);
                query_missing_reward_items(&offer.reward_items, &name_cache, npc_guid, &world_conn);
                query_missing_reward_items(&offer.reward_choice_items, &name_cache, npc_guid, &world_conn);
                let lines = reward_summary_lines(offer.reward_xp, offer.reward_money, &offer.reward_items, &[], &name_cache, &icon_cache);
                modified |= sync_lines(&mut gui_state, "GossipOfferReward", REWARD_SLOTS, &lines);

                for i in 0..CHOICE_SLOTS {
                    let name = format!("GossipOfferChoiceButton{i}");
                    let item = offer.reward_choice_items.get(i);
                    modified |= set_visible(&mut gui_state, &name, item.is_some());
                    if let Some(item) = item {
                        modified |= set_text(
                            &mut gui_state,
                            &format!("{name}Text"),
                            &format!("Choisir : {} x{}", item_display_name(item.item_id, &name_cache), item.count),
                        );
                        let icon_path = name_cache
                            .items
                            .get(&item.item_id)
                            .and_then(|info| icon_cache.get_item_icon_name(info.display_id))
                            .map(|icon| format!("Interface\\Icons\\{icon}"))
                            .unwrap_or_default();
                        modified |= set_texture(&mut gui_state, &format!("{name}Icon"), &icon_path);
                    }
                }
                modified |= set_visible(&mut gui_state, "GossipOfferCompleteButton", offer.reward_choice_items.is_empty());
            }
            GossipWindow::RequestItems(req) => {
                modified |= set_text(&mut gui_state, "GossipFrameTitle", "Quête en cours");
                modified |= set_text(&mut gui_state, "GossipRequestTitle", &req.title);
                modified |= set_text(&mut gui_state, "GossipRequestText", &req.completion_text);
                modified |= set_visible(&mut gui_state, "GossipRequestContinueButton", req.completable);
                modified |= set_visible(&mut gui_state, "GossipRequestNotCompletableText", !req.completable);
            }
            GossipWindow::Closed => {}
        }
    }

    if modified {
        reload(&mut gui_state);
    }

    if close {
        *window = GossipWindow::Closed;
    }

    let Some(action) = action else { return };
    world_conn.send(commande_reseau(action, npc_guid));
}

/// Le paquet d'un geste de dialogue (partage avec le FrameXML, TSK-544).
pub(crate) fn commande_reseau(action: GossipCommand, npc_guid: u64) -> WorldCommand {
    match action {
        GossipCommand::SelectOption { menu_id, option_id } => WorldCommand::GossipSelectOption { npc_guid, menu_id, option_id },
        GossipCommand::QueryQuest { quest_id } => WorldCommand::QuestgiverQueryQuest { npc_guid, quest_id },
        GossipCommand::CompleteActiveQuest { quest_id } => WorldCommand::QuestgiverCompleteQuest { npc_guid, quest_id },
        GossipCommand::AcceptQuest { quest_id } => WorldCommand::QuestgiverAcceptQuest { npc_guid, quest_id },
        GossipCommand::RequestReward { quest_id } => WorldCommand::QuestgiverRequestReward { npc_guid, quest_id },
        GossipCommand::ChooseReward { quest_id, reward_index } => WorldCommand::QuestgiverChooseReward { npc_guid, quest_id, reward_index },
        GossipCommand::ListInventory => WorldCommand::ListInventory(npc_guid),
        GossipCommand::TrainerList => WorldCommand::TrainerList(npc_guid),
        GossipCommand::BinderActivate => WorldCommand::BinderActivate(npc_guid),
    }
}
