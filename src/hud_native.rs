//! Module `hud_native` (TSK-443) : migration de l'affichage tête haute (HUD)
//! vers les structures et templates officiels FrameXML (`PlayerFrame.xml`,
//! `TargetFrame.xml`, `MainMenuBar.xml`, `Minimap.xml`).

use bevy::prelude::*;
use quest3d_gui::{
    parse_framexml, GuiState,
};
use crate::net_movement::LocalPlayerGuid;
use crate::net_entities::{PlayerStats, TrackedEntities, NameCache};
use crate::combat_target::CurrentTarget;
use crate::spell_ui::Spellbook;
use crate::gui_bridge::LuaRuntime;

/// Ressource contrôlant l'activation du HUD natif FrameXML
#[derive(Resource)]
pub struct NativeHudActive(pub bool);

impl Default for NativeHudActive {
    fn default() -> Self {
        Self(true)
    }
}

/// Coordonnées UV officielles Blizzard dans `Interface\TargetingFrame\UI-Classes-Circles` (256x256)
///
/// TSK-583 : la table vit desormais dans `quest3d-lua`, ou `SetPortraitTexture`
/// en a besoin. Un seul jeu de coordonnees pour le HUD natif et pour la VM.
pub use quest3d_lua::api::unit::class_portrait_tex_coords;

/// TSK-477 : charge les vrais `Interface\FrameXML\PlayerFrame.xml`/`TargetFrame.xml`
/// Blizzard (stratégie TSK-475/476), à la place de l'approximation à la main qui
/// superposait portrait et barres (TSK-474 pt.1). Se réplie sur
/// `FALLBACK_PLAYER_TARGET_FRAMEXML` si les fichiers extraits sont indisponibles
/// (ex. environnement sans `ascension-extract`), pour ne pas afficher un HUD vide.
pub fn player_target_framexml() -> String {
    let player = crate::gui_bridge::read_real_client_xml("FrameXML/PlayerFrame.xml");
    let target = crate::gui_bridge::read_real_client_xml("FrameXML/TargetFrame.xml");
    match (player, target) {
        (Some(p), Some(t)) => format!("{}\n{}", strip_ui_wrapper(&p), only_target_frame(strip_ui_wrapper(&t))),
        _ => {
            warn!("[hud_native] PlayerFrame.xml/TargetFrame.xml réels indisponibles -- repli sur l'approximation à la main (TSK-477)");
            FALLBACK_PLAYER_TARGET_FRAMEXML.to_string()
        }
    }
}

/// Retire l'enveloppe `<Ui ...>...</Ui>` d'un document FrameXML complet pour en
/// extraire le fragment de widgets, injectable dans le document composite du HUD
/// (même convention que les autres `..._framexml()` de ce module).
fn strip_ui_wrapper(xml: &str) -> &str {
    let trimmed = xml.trim_start_matches('\u{feff}').trim_start();
    let after_open = trimmed.find('>').map(|i| &trimmed[i + 1..]).unwrap_or(trimmed);
    match after_open.rfind("</Ui>") {
        Some(end) => &after_open[..end],
        None => after_open,
    }
}

/// TSK-477 : `TargetFrame.xml` réel définit aussi, après `TargetFrame`, les
/// boutons concrets `FocusFrame`/`Boss1-4TargetFrame` (visibles par défaut tant
/// que leur script Lua `OnLoad` -- non exécuté ici -- ne les cache pas). Ce
/// ticket ne portant que sur `PlayerFrame`/`TargetFrame`, on tronque le fragment
/// juste avant `FocusFrame` pour ne garder que `TargetFrame` (et les templates
/// `virtual` qui le précèdent, jamais instanciés directement).
fn only_target_frame(target_xml: &str) -> &str {
    match target_xml.find("<Button name=\"FocusFrame\"") {
        Some(idx) => &target_xml[..idx],
        None => target_xml,
    }
}

/// Repli utilisé si les fichiers FrameXML réels ne sont pas trouvés sur la machine
/// courante -- ancienne approximation à la main de PlayerFrame/TargetFrame
/// (superposition portrait/barres, cf. TSK-474 pt.1, corrigée par le chargement réel).
const FALLBACK_PLAYER_TARGET_FRAMEXML: &str = r#"
    <Button name="PlayerFrame" frameStrata="LOW" toplevel="true" movable="true">
        <Size>
            <AbsDimension x="232" y="100"/>
        </Size>
        <Anchors>
            <Anchor point="TOPLEFT">
                <Offset>
                    <AbsDimension x="16" y="-16"/>
                </Offset>
            </Anchor>
        </Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <Texture name="PlayerPortrait" file="Interface\TargetingFrame\UI-Classes-Circles">
                    <Size>
                        <AbsDimension x="60" y="60"/>
                    </Size>
                    <Anchors>
                        <Anchor point="TOPLEFT">
                            <Offset>
                                <AbsDimension x="40" y="-18"/>
                            </Offset>
                        </Anchor>
                    </Anchors>
                    <TexCoords left="0.0" right="0.25" top="0.0" bottom="0.25"/>
                </Texture>
            </Layer>
            <Layer level="BORDER">
                <Texture name="PlayerFrameTexture" file="Interface\TargetingFrame\UI-TargetingFrame">
                    <Size>
                        <AbsDimension x="232" y="100"/>
                    </Size>
                    <Anchors>
                        <Anchor point="TOPLEFT">
                            <Offset>
                                <AbsDimension x="0" y="0"/>
                            </Offset>
                        </Anchor>
                    </Anchors>
                    <TexCoords left="1.0" right="0.09375" top="0.0" bottom="0.78125"/>
                </Texture>
            </Layer>
            <Layer level="ARTWORK">
                <FontString name="PlayerName" text="Player">
                    <Size>
                        <AbsDimension x="110" y="12"/>
                    </Size>
                    <Anchors>
                        <Anchor point="TOPLEFT">
                            <Offset>
                                <AbsDimension x="105" y="-26"/>
                            </Offset>
                        </Anchor>
                    </Anchors>
                </FontString>
                <FontString name="PlayerLevelText" text="80">
                    <Size>
                        <AbsDimension x="24" y="14"/>
                    </Size>
                    <Anchors>
                        <Anchor point="BOTTOMLEFT">
                            <Offset>
                                <AbsDimension x="36" y="14"/>
                            </Offset>
                        </Anchor>
                    </Anchors>
                </FontString>
                <FontString name="PlayerFrameHealthBarText" text="100 / 100">
                    <Size>
                        <AbsDimension x="110" y="12"/>
                    </Size>
                    <Anchors>
                        <Anchor point="TOPLEFT">
                            <Offset>
                                <AbsDimension x="105" y="-40"/>
                            </Offset>
                        </Anchor>
                    </Anchors>
                </FontString>
                <FontString name="PlayerFrameManaBarText" text="100 / 100">
                    <Size>
                        <AbsDimension x="110" y="12"/>
                    </Size>
                    <Anchors>
                        <Anchor point="TOPLEFT">
                            <Offset>
                                <AbsDimension x="105" y="-52"/>
                            </Offset>
                        </Anchor>
                    </Anchors>
                </FontString>
            </Layer>
        </Layers>
        <Scripts>
            <OnClick>
                PlaySound("igMainMenuOptionCheckboxOn");
            </OnClick>
        </Scripts>
    </Button>

    <Button name="TargetFrame" frameStrata="LOW" toplevel="true" hidden="true">
        <Size>
            <AbsDimension x="232" y="100"/>
        </Size>
        <Anchors>
            <Anchor point="TOPLEFT">
                <Offset>
                    <AbsDimension x="260" y="-16"/>
                </Offset>
            </Anchor>
        </Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <Texture name="TargetPortrait" file="Interface\TargetingFrame\UI-Classes-Circles">
                    <Size>
                        <AbsDimension x="60" y="60"/>
                    </Size>
                    <Anchors>
                        <Anchor point="TOPRIGHT">
                            <Offset>
                                <AbsDimension x="-40" y="-18"/>
                            </Offset>
                        </Anchor>
                    </Anchors>
                    <TexCoords left="0.0" right="0.25" top="0.0" bottom="0.25"/>
                </Texture>
            </Layer>
            <Layer level="BORDER">
                <Texture name="TargetFrameTexture" file="Interface\TargetingFrame\UI-TargetingFrame">
                    <Size>
                        <AbsDimension x="232" y="100"/>
                    </Size>
                    <Anchors>
                        <Anchor point="TOPLEFT">
                            <Offset>
                                <AbsDimension x="0" y="0"/>
                            </Offset>
                        </Anchor>
                    </Anchors>
                    <TexCoords left="0.09375" right="1.0" top="0.0" bottom="0.78125"/>
                </Texture>
            </Layer>
            <Layer level="ARTWORK">
                <FontString name="TargetName" text="Target">
                    <Size>
                        <AbsDimension x="110" y="12"/>
                    </Size>
                    <Anchors>
                        <Anchor point="TOPLEFT">
                            <Offset>
                                <AbsDimension x="20" y="-26"/>
                            </Offset>
                        </Anchor>
                    </Anchors>
                </FontString>
                <FontString name="TargetLevelText" text="??">
                    <Size>
                        <AbsDimension x="24" y="14"/>
                    </Size>
                    <Anchors>
                        <Anchor point="BOTTOMRIGHT">
                            <Offset>
                                <AbsDimension x="-36" y="14"/>
                            </Offset>
                        </Anchor>
                    </Anchors>
                </FontString>
                <FontString name="TargetFrameHealthBarText" text="100 / 100">
                    <Size>
                        <AbsDimension x="110" y="12"/>
                    </Size>
                    <Anchors>
                        <Anchor point="TOPLEFT">
                            <Offset>
                                <AbsDimension x="20" y="-40"/>
                            </Offset>
                        </Anchor>
                    </Anchors>
                </FontString>
            </Layer>
        </Layers>
        <Scripts>
            <OnClick>
                PlaySound("igMainMenuOptionCheckboxOn");
            </OnClick>
        </Scripts>
    </Button>
"#;

/// Contenu XML composite instanciant le HUD complet WoW 3.3.5a
pub const HUD_FRAMEXML: &str = r#"
<Ui xmlns="http://www.blizzard.com/wow/ui/">
    <!-- 1. CADRE DU JOUEUR (PlayerFrame) et 2. CADRE DE LA CIBLE (TargetFrame) :
         injectés par `player_target_framexml()` (TSK-477), pas dans ce littéral --
         voir `setup_native_hud_system`. -->

    <!-- 3. BARRE D'ACTION PRINCIPALE (MainMenuBar) -->
    <Frame name="MainMenuBar" frameStrata="LOW">
        <Size>
            <AbsDimension x="1024" y="53"/>
        </Size>
        <Anchors>
            <Anchor point="BOTTOM">
                <Offset>
                    <AbsDimension x="0" y="0"/>
                </Offset>
            </Anchor>
        </Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <Texture name="MainMenuBarTexture0" file="Interface\MainMenuBar\UI-MainMenuBar-Dwarf">
                    <Size>
                        <AbsDimension x="256" y="43"/>
                    </Size>
                    <Anchors>
                        <Anchor point="BOTTOMLEFT">
                            <Offset>
                                <AbsDimension x="0" y="0"/>
                            </Offset>
                        </Anchor>
                    </Anchors>
                    <TexCoords left="0" right="1.0" top="0.83203125" bottom="1.0"/>
                </Texture>
                <Texture name="MainMenuBarTexture1" file="Interface\MainMenuBar\UI-MainMenuBar-Dwarf">
                    <Size>
                        <AbsDimension x="256" y="43"/>
                    </Size>
                    <Anchors>
                        <Anchor point="BOTTOMLEFT">
                            <Offset>
                                <AbsDimension x="256" y="0"/>
                            </Offset>
                        </Anchor>
                    </Anchors>
                    <TexCoords left="0" right="1.0" top="0.58203125" bottom="0.75"/>
                </Texture>
                <Texture name="MainMenuBarTexture2" file="Interface\MainMenuBar\UI-MainMenuBar-Dwarf">
                    <Size>
                        <AbsDimension x="256" y="43"/>
                    </Size>
                    <Anchors>
                        <Anchor point="BOTTOMLEFT">
                            <Offset>
                                <AbsDimension x="512" y="0"/>
                            </Offset>
                        </Anchor>
                    </Anchors>
                    <TexCoords left="0" right="1.0" top="0.33203125" bottom="0.5"/>
                </Texture>
                <Texture name="MainMenuBarTexture3" file="Interface\MainMenuBar\UI-MainMenuBar-Dwarf">
                    <Size>
                        <AbsDimension x="256" y="43"/>
                    </Size>
                    <Anchors>
                        <Anchor point="BOTTOMLEFT">
                            <Offset>
                                <AbsDimension x="768" y="0"/>
                            </Offset>
                        </Anchor>
                    </Anchors>
                    <TexCoords left="0" right="1.0" top="0.08203125" bottom="0.25"/>
                </Texture>
            </Layer>
            <Layer level="OVERLAY">
                <Texture name="MainMenuBarLeftEndCap" file="Interface\MainMenuBar\UI-MainMenuBar-EndCap-Dwarf">
                    <Size>
                        <AbsDimension x="128" y="128"/>
                    </Size>
                    <Anchors>
                        <Anchor point="BOTTOMLEFT">
                            <Offset>
                                <AbsDimension x="-32" y="0"/>
                            </Offset>
                        </Anchor>
                    </Anchors>
                </Texture>
                <Texture name="MainMenuBarRightEndCap" file="Interface\MainMenuBar\UI-MainMenuBar-EndCap-Dwarf">
                    <Size>
                        <AbsDimension x="128" y="128"/>
                    </Size>
                    <Anchors>
                        <Anchor point="BOTTOMRIGHT">
                            <Offset>
                                <AbsDimension x="32" y="0"/>
                            </Offset>
                        </Anchor>
                    </Anchors>
                    <TexCoords left="1.0" right="0.0" top="0.0" bottom="1.0"/>
                </Texture>
            </Layer>
        </Layers>
        <Frames>
            <!-- Boutons d'action 1 à 12 logés directement dans les cases gravées de MainMenuBar (Blizzard 3.3.5a) -->
            <Button name="ActionButton1" frameStrata="MEDIUM">
                <Size><AbsDimension x="36" y="36"/></Size>
                <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="260" y="5"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="ActionButton1Icon" hidden="true">
                            <Size><AbsDimension x="36" y="36"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="ActionButton1HotKey" text="1">
                            <Anchors><Anchor point="TOPRIGHT"><Offset><AbsDimension x="-2" y="-2"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
                <Scripts><OnClick>UseAction(1);</OnClick></Scripts>
            </Button>
            <Button name="ActionButton2" frameStrata="MEDIUM">
                <Size><AbsDimension x="36" y="36"/></Size>
                <Anchors><Anchor point="LEFT" relativeTo="ActionButton1"><Offset><AbsDimension x="42" y="0"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="ActionButton2Icon" hidden="true">
                            <Size><AbsDimension x="36" y="36"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="ActionButton2HotKey" text="2">
                            <Anchors><Anchor point="TOPRIGHT"><Offset><AbsDimension x="-2" y="-2"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
                <Scripts><OnClick>UseAction(2);</OnClick></Scripts>
            </Button>
            <Button name="ActionButton3" frameStrata="MEDIUM">
                <Size><AbsDimension x="36" y="36"/></Size>
                <Anchors><Anchor point="LEFT" relativeTo="ActionButton2"><Offset><AbsDimension x="42" y="0"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="ActionButton3Icon" hidden="true">
                            <Size><AbsDimension x="36" y="36"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="ActionButton3HotKey" text="3">
                            <Anchors><Anchor point="TOPRIGHT"><Offset><AbsDimension x="-2" y="-2"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
                <Scripts><OnClick>UseAction(3);</OnClick></Scripts>
            </Button>
            <Button name="ActionButton4" frameStrata="MEDIUM">
                <Size><AbsDimension x="36" y="36"/></Size>
                <Anchors><Anchor point="LEFT" relativeTo="ActionButton3"><Offset><AbsDimension x="42" y="0"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="ActionButton4Icon" hidden="true">
                            <Size><AbsDimension x="36" y="36"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="ActionButton4HotKey" text="4">
                            <Anchors><Anchor point="TOPRIGHT"><Offset><AbsDimension x="-2" y="-2"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
                <Scripts><OnClick>UseAction(4);</OnClick></Scripts>
            </Button>
            <Button name="ActionButton5" frameStrata="MEDIUM">
                <Size><AbsDimension x="36" y="36"/></Size>
                <Anchors><Anchor point="LEFT" relativeTo="ActionButton4"><Offset><AbsDimension x="42" y="0"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="ActionButton5Icon" hidden="true">
                            <Size><AbsDimension x="36" y="36"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="ActionButton5HotKey" text="5">
                            <Anchors><Anchor point="TOPRIGHT"><Offset><AbsDimension x="-2" y="-2"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
                <Scripts><OnClick>UseAction(5);</OnClick></Scripts>
            </Button>
            <Button name="ActionButton6" frameStrata="MEDIUM">
                <Size><AbsDimension x="36" y="36"/></Size>
                <Anchors><Anchor point="LEFT" relativeTo="ActionButton5"><Offset><AbsDimension x="42" y="0"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="ActionButton6Icon" hidden="true">
                            <Size><AbsDimension x="36" y="36"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="ActionButton6HotKey" text="6">
                            <Anchors><Anchor point="TOPRIGHT"><Offset><AbsDimension x="-2" y="-2"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
                <Scripts><OnClick>UseAction(6);</OnClick></Scripts>
            </Button>
            <Button name="ActionButton7" frameStrata="MEDIUM">
                <Size><AbsDimension x="36" y="36"/></Size>
                <Anchors><Anchor point="LEFT" relativeTo="ActionButton6"><Offset><AbsDimension x="42" y="0"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="ActionButton7Icon" hidden="true">
                            <Size><AbsDimension x="36" y="36"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="ActionButton7HotKey" text="7">
                            <Anchors><Anchor point="TOPRIGHT"><Offset><AbsDimension x="-2" y="-2"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
                <Scripts><OnClick>UseAction(7);</OnClick></Scripts>
            </Button>
            <Button name="ActionButton8" frameStrata="MEDIUM">
                <Size><AbsDimension x="36" y="36"/></Size>
                <Anchors><Anchor point="LEFT" relativeTo="ActionButton7"><Offset><AbsDimension x="42" y="0"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="ActionButton8Icon" hidden="true">
                            <Size><AbsDimension x="36" y="36"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="ActionButton8HotKey" text="8">
                            <Anchors><Anchor point="TOPRIGHT"><Offset><AbsDimension x="-2" y="-2"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
                <Scripts><OnClick>UseAction(8);</OnClick></Scripts>
            </Button>
            <Button name="ActionButton9" frameStrata="MEDIUM">
                <Size><AbsDimension x="36" y="36"/></Size>
                <Anchors><Anchor point="LEFT" relativeTo="ActionButton8"><Offset><AbsDimension x="42" y="0"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="ActionButton9Icon" hidden="true">
                            <Size><AbsDimension x="36" y="36"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="ActionButton9HotKey" text="9">
                            <Anchors><Anchor point="TOPRIGHT"><Offset><AbsDimension x="-2" y="-2"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
                <Scripts><OnClick>UseAction(9);</OnClick></Scripts>
            </Button>
            <Button name="ActionButton10" frameStrata="MEDIUM">
                <Size><AbsDimension x="36" y="36"/></Size>
                <Anchors><Anchor point="LEFT" relativeTo="ActionButton9"><Offset><AbsDimension x="42" y="0"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="ActionButton10Icon" hidden="true">
                            <Size><AbsDimension x="36" y="36"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="ActionButton10HotKey" text="0">
                            <Anchors><Anchor point="TOPRIGHT"><Offset><AbsDimension x="-2" y="-2"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
                <Scripts><OnClick>UseAction(10);</OnClick></Scripts>
            </Button>
            <Button name="ActionButton11" frameStrata="MEDIUM">
                <Size><AbsDimension x="36" y="36"/></Size>
                <Anchors><Anchor point="LEFT" relativeTo="ActionButton10"><Offset><AbsDimension x="42" y="0"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="ActionButton11Icon" hidden="true">
                            <Size><AbsDimension x="36" y="36"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="ActionButton11HotKey" text="-">
                            <Anchors><Anchor point="TOPRIGHT"><Offset><AbsDimension x="-2" y="-2"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
                <Scripts><OnClick>UseAction(11);</OnClick></Scripts>
            </Button>
            <Button name="ActionButton12" frameStrata="MEDIUM">
                <Size><AbsDimension x="36" y="36"/></Size>
                <Anchors><Anchor point="LEFT" relativeTo="ActionButton11"><Offset><AbsDimension x="42" y="0"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="ActionButton12Icon" hidden="true">
                            <Size><AbsDimension x="36" y="36"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="ActionButton12HotKey" text="=">
                            <Anchors><Anchor point="TOPRIGHT"><Offset><AbsDimension x="-2" y="-2"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
                <Scripts><OnClick>UseAction(12);</OnClick></Scripts>
            </Button>

            <!-- Micro Buttons Blizzard (Accès direct aux panneaux principaux) -->
            <Button name="CharacterMicroButton" frameStrata="MEDIUM">
                <Size><AbsDimension x="28" y="36"/></Size>
                <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="760" y="6"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-MicroButtonCharacter-Up">
                            <Size><AbsDimension x="28" y="48"/></Size>
                            <Anchors><Anchor point="BOTTOMLEFT"/></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <Texture file="Interface\Icons\INV_Chest_Plate01">
                            <Size><AbsDimension x="18" y="24"/></Size>
                            <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="2"/></Offset></Anchor></Anchors>
                        </Texture>
                    </Layer>
                </Layers>
                <Scripts><OnClick>ToggleCharacter("PaperDollFrame");</OnClick></Scripts>
            </Button>
            <Button name="SpellbookMicroButton" frameStrata="MEDIUM">
                <Size><AbsDimension x="28" y="36"/></Size>
                <Anchors><Anchor point="LEFT" relativeTo="CharacterMicroButton"><Offset><AbsDimension x="26" y="0"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-MicroButton-Spellbook-Up">
                            <Size><AbsDimension x="28" y="48"/></Size>
                            <Anchors><Anchor point="BOTTOMLEFT"/></Anchors>
                        </Texture>
                    </Layer>
                </Layers>
                <Scripts><OnClick>ToggleSpellBook();</OnClick></Scripts>
            </Button>
            <Button name="TalentMicroButton" frameStrata="MEDIUM">
                <Size><AbsDimension x="28" y="36"/></Size>
                <Anchors><Anchor point="LEFT" relativeTo="SpellbookMicroButton"><Offset><AbsDimension x="26" y="0"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-MicroButton-Talents-Up">
                            <Size><AbsDimension x="28" y="48"/></Size>
                            <Anchors><Anchor point="BOTTOMLEFT"/></Anchors>
                        </Texture>
                    </Layer>
                </Layers>
                <Scripts><OnClick>ToggleTalents();</OnClick></Scripts>
            </Button>
            <Button name="QuestLogMicroButton" frameStrata="MEDIUM">
                <Size><AbsDimension x="28" y="36"/></Size>
                <Anchors><Anchor point="LEFT" relativeTo="TalentMicroButton"><Offset><AbsDimension x="26" y="0"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-MicroButton-Quest-Up">
                            <Size><AbsDimension x="28" y="48"/></Size>
                            <Anchors><Anchor point="BOTTOMLEFT"/></Anchors>
                        </Texture>
                    </Layer>
                </Layers>
                <Scripts><OnClick>ToggleQuestLog();</OnClick></Scripts>
            </Button>
            <Button name="MainMenuMicroButton" frameStrata="MEDIUM">
                <Size><AbsDimension x="28" y="36"/></Size>
                <Anchors><Anchor point="LEFT" relativeTo="QuestLogMicroButton"><Offset><AbsDimension x="26" y="0"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-MicroButton-MainMenu-Up">
                            <Size><AbsDimension x="28" y="48"/></Size>
                            <Anchors><Anchor point="BOTTOMLEFT"/></Anchors>
                        </Texture>
                    </Layer>
                </Layers>
                <Scripts><OnClick>ToggleGameMenu();</OnClick></Scripts>
            </Button>
            <Button name="HelpMicroButton" frameStrata="MEDIUM">
                <Size><AbsDimension x="28" y="36"/></Size>
                <Anchors><Anchor point="LEFT" relativeTo="MainMenuMicroButton"><Offset><AbsDimension x="26" y="0"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-MicroButton-Help-Up">
                            <Size><AbsDimension x="28" y="48"/></Size>
                            <Anchors><Anchor point="BOTTOMLEFT"/></Anchors>
                        </Texture>
                    </Layer>
                </Layers>
                <Scripts><OnClick>ToggleHelp();</OnClick></Scripts>
            </Button>
            <!-- Bouton du sac à dos principal -->
            <Button name="MainMenuBarBackpackButton" frameStrata="MEDIUM">
                <Size><AbsDimension x="36" y="36"/></Size>
                <Anchors><Anchor point="BOTTOMRIGHT"><Offset><AbsDimension x="-20" y="5"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\Button-Backpack-Up">
                            <Size><AbsDimension x="36" y="36"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                    </Layer>
                </Layers>
                <Scripts><OnClick>OpenAllBags();</OnClick></Scripts>
            </Button>
        </Frames>
    </Frame>

    <!-- 4. MINIMAP CLUSTER (Minimap.xml) -->
    <Frame name="MinimapCluster" frameStrata="BACKGROUND">
        <Size>
            <AbsDimension x="192" y="192"/>
        </Size>
        <Anchors>
            <Anchor point="TOPRIGHT">
                <Offset>
                    <AbsDimension x="0" y="0"/>
                </Offset>
            </Anchor>
        </Anchors>
        <Layers>
            <Layer level="OVERLAY">
                <Texture name="MinimapBorder" file="Interface\Minimap\UI-Minimap-Border">
                    <Size>
                        <AbsDimension x="192" y="192"/>
                    </Size>
                    <Anchors>
                        <Anchor point="TOPRIGHT">
                            <Offset>
                                <AbsDimension x="0" y="0"/>
                            </Offset>
                        </Anchor>
                    </Anchors>
                </Texture>
            </Layer>
            <Layer level="ARTWORK">
                <FontString name="MinimapZoneText" text="Kalimdor">
                    <Size>
                        <AbsDimension x="140" y="14"/>
                    </Size>
                    <Anchors>
                        <Anchor point="TOPRIGHT">
                            <Offset>
                                <AbsDimension x="-24" y="-8"/>
                            </Offset>
                        </Anchor>
                    </Anchors>
                </FontString>
            </Layer>
        </Layers>
        <Frames>
            <!-- Fond et repère de la Minimap classique (radar propre sans caméra 3D parasite) -->
            <Frame name="MinimapView">
                <Size><AbsDimension x="140" y="140"/></Size>
                <Anchors><Anchor point="TOPRIGHT"><Offset><AbsDimension x="-26" y="-26"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="MinimapBackdrop" file="Interface\Tooltips\UI-Tooltip-Background">
                            <Size><AbsDimension x="140" y="140"/></Size>
                            <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                            <Color r="0.08" g="0.12" b="0.16" a="0.95"/>
                        </Texture>
                    </Layer>
                </Layers>
            </Frame>
            <Texture name="MinimapPlayerDot" hidden="true">
                <Size><AbsDimension x="6" y="6"/></Size>
                <Anchors><Anchor point="CENTER" relativeTo="MinimapView"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                <Color r="1.0" g="1.0" b="1.0" a="1.0"/>
            </Texture>
            <Texture name="MinimapBlip0" hidden="true">
                <Size><AbsDimension x="7" y="7"/></Size>
                <Anchors><Anchor point="CENTER" relativeTo="MinimapView"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                <Color r="1.0" g="1.0" b="1.0" a="1.0"/>
            </Texture>
            <Texture name="MinimapBlip1" hidden="true">
                <Size><AbsDimension x="7" y="7"/></Size>
                <Anchors><Anchor point="CENTER" relativeTo="MinimapView"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                <Color r="1.0" g="1.0" b="1.0" a="1.0"/>
            </Texture>
            <Texture name="MinimapBlip2" hidden="true">
                <Size><AbsDimension x="7" y="7"/></Size>
                <Anchors><Anchor point="CENTER" relativeTo="MinimapView"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                <Color r="1.0" g="1.0" b="1.0" a="1.0"/>
            </Texture>
            <Texture name="MinimapBlip3" hidden="true">
                <Size><AbsDimension x="7" y="7"/></Size>
                <Anchors><Anchor point="CENTER" relativeTo="MinimapView"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                <Color r="1.0" g="1.0" b="1.0" a="1.0"/>
            </Texture>
            <Texture name="MinimapBlip4" hidden="true">
                <Size><AbsDimension x="7" y="7"/></Size>
                <Anchors><Anchor point="CENTER" relativeTo="MinimapView"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                <Color r="1.0" g="1.0" b="1.0" a="1.0"/>
            </Texture>
            <Texture name="MinimapBlip5" hidden="true">
                <Size><AbsDimension x="7" y="7"/></Size>
                <Anchors><Anchor point="CENTER" relativeTo="MinimapView"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                <Color r="1.0" g="1.0" b="1.0" a="1.0"/>
            </Texture>
            <Texture name="MinimapBlip6" hidden="true">
                <Size><AbsDimension x="7" y="7"/></Size>
                <Anchors><Anchor point="CENTER" relativeTo="MinimapView"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                <Color r="1.0" g="1.0" b="1.0" a="1.0"/>
            </Texture>
            <Texture name="MinimapBlip7" hidden="true">
                <Size><AbsDimension x="7" y="7"/></Size>
                <Anchors><Anchor point="CENTER" relativeTo="MinimapView"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                <Color r="1.0" g="1.0" b="1.0" a="1.0"/>
            </Texture>
            <Texture name="MinimapBlip8" hidden="true">
                <Size><AbsDimension x="7" y="7"/></Size>
                <Anchors><Anchor point="CENTER" relativeTo="MinimapView"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                <Color r="1.0" g="1.0" b="1.0" a="1.0"/>
            </Texture>
            <Texture name="MinimapBlip9" hidden="true">
                <Size><AbsDimension x="7" y="7"/></Size>
                <Anchors><Anchor point="CENTER" relativeTo="MinimapView"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                <Color r="1.0" g="1.0" b="1.0" a="1.0"/>
            </Texture>
            <Texture name="MinimapBlip10" hidden="true">
                <Size><AbsDimension x="7" y="7"/></Size>
                <Anchors><Anchor point="CENTER" relativeTo="MinimapView"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                <Color r="1.0" g="1.0" b="1.0" a="1.0"/>
            </Texture>
            <Texture name="MinimapBlip11" hidden="true">
                <Size><AbsDimension x="7" y="7"/></Size>
                <Anchors><Anchor point="CENTER" relativeTo="MinimapView"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                <Color r="1.0" g="1.0" b="1.0" a="1.0"/>
            </Texture>
            <Texture name="MinimapBlip12" hidden="true">
                <Size><AbsDimension x="7" y="7"/></Size>
                <Anchors><Anchor point="CENTER" relativeTo="MinimapView"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                <Color r="1.0" g="1.0" b="1.0" a="1.0"/>
            </Texture>
            <Texture name="MinimapBlip13" hidden="true">
                <Size><AbsDimension x="7" y="7"/></Size>
                <Anchors><Anchor point="CENTER" relativeTo="MinimapView"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                <Color r="1.0" g="1.0" b="1.0" a="1.0"/>
            </Texture>
            <Texture name="MinimapBlip14" hidden="true">
                <Size><AbsDimension x="7" y="7"/></Size>
                <Anchors><Anchor point="CENTER" relativeTo="MinimapView"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                <Color r="1.0" g="1.0" b="1.0" a="1.0"/>
            </Texture>
            <Texture name="MinimapBlip15" hidden="true">
                <Size><AbsDimension x="7" y="7"/></Size>
                <Anchors><Anchor point="CENTER" relativeTo="MinimapView"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                <Color r="1.0" g="1.0" b="1.0" a="1.0"/>
            </Texture>
            <Texture name="MinimapBlip16" hidden="true">
                <Size><AbsDimension x="7" y="7"/></Size>
                <Anchors><Anchor point="CENTER" relativeTo="MinimapView"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                <Color r="1.0" g="1.0" b="1.0" a="1.0"/>
            </Texture>
            <Texture name="MinimapBlip17" hidden="true">
                <Size><AbsDimension x="7" y="7"/></Size>
                <Anchors><Anchor point="CENTER" relativeTo="MinimapView"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                <Color r="1.0" g="1.0" b="1.0" a="1.0"/>
            </Texture>
            <Texture name="MinimapBlip18" hidden="true">
                <Size><AbsDimension x="7" y="7"/></Size>
                <Anchors><Anchor point="CENTER" relativeTo="MinimapView"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                <Color r="1.0" g="1.0" b="1.0" a="1.0"/>
            </Texture>
            <Texture name="MinimapBlip19" hidden="true">
                <Size><AbsDimension x="7" y="7"/></Size>
                <Anchors><Anchor point="CENTER" relativeTo="MinimapView"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                <Color r="1.0" g="1.0" b="1.0" a="1.0"/>
            </Texture>
            <Texture name="MinimapBlip20" hidden="true">
                <Size><AbsDimension x="7" y="7"/></Size>
                <Anchors><Anchor point="CENTER" relativeTo="MinimapView"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                <Color r="1.0" g="1.0" b="1.0" a="1.0"/>
            </Texture>
            <Texture name="MinimapBlip21" hidden="true">
                <Size><AbsDimension x="7" y="7"/></Size>
                <Anchors><Anchor point="CENTER" relativeTo="MinimapView"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                <Color r="1.0" g="1.0" b="1.0" a="1.0"/>
            </Texture>
            <Texture name="MinimapBlip22" hidden="true">
                <Size><AbsDimension x="7" y="7"/></Size>
                <Anchors><Anchor point="CENTER" relativeTo="MinimapView"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                <Color r="1.0" g="1.0" b="1.0" a="1.0"/>
            </Texture>
            <Texture name="MinimapBlip23" hidden="true">
                <Size><AbsDimension x="7" y="7"/></Size>
                <Anchors><Anchor point="CENTER" relativeTo="MinimapView"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                <Color r="1.0" g="1.0" b="1.0" a="1.0"/>
            </Texture>
            <FontString name="MinimapClockText" text="12:00">
                <Size><AbsDimension x="60" y="14"/></Size>
                <Anchors><Anchor point="BOTTOM" relativeTo="MinimapBorder"><Offset><AbsDimension x="0" y="10"/></Offset></Anchor></Anchors>
            </FontString>
            <Button name="MinimapZoomIn" frameStrata="LOW">
                <Size><AbsDimension x="32" y="32"/></Size>
                <Anchors><Anchor point="CENTER" relativeTo="MinimapBorder"><Offset><AbsDimension x="72" y="-24"/></Offset></Anchor></Anchors>
                <Layers><Layer level="BACKGROUND"><Texture name="MinimapZoomInIcon" file="Interface\Minimap\UI-Minimap-ZoomInButton-Up"/></Layer></Layers>
                <Scripts><OnClick>PlaySound("igMiniMapZoomIn");</OnClick></Scripts>
            </Button>
            <Button name="MinimapZoomOut" frameStrata="LOW">
                <Size><AbsDimension x="32" y="32"/></Size>
                <Anchors><Anchor point="CENTER" relativeTo="MinimapBorder"><Offset><AbsDimension x="52" y="-52"/></Offset></Anchor></Anchors>
                <Layers><Layer level="BACKGROUND"><Texture name="MinimapZoomOutIcon" file="Interface\Minimap\UI-Minimap-ZoomOutButton-Up"/></Layer></Layers>
                <Scripts><OnClick>PlaySound("igMiniMapZoomOut");</OnClick></Scripts>
            </Button>
        </Frames>
    </Frame>

    <!-- 4.0b. SUIVI DES QUETES HUD (QuestWatchFrame, TSK-492) -->
    <Frame name="QuestWatchFrame" frameStrata="LOW" hidden="true">
        <Size><AbsDimension x="250" y="300"/></Size>
        <Anchors>
            <Anchor point="TOPRIGHT">
                <Offset><AbsDimension x="-12" y="-185"/></Offset>
            </Anchor>
        </Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <Texture name="QuestWatchBg" file="Interface\Tooltips\UI-Tooltip-Background" sliceBorder="10">
                    <Size><AbsDimension x="250" y="300"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                    <Color r="0.02" g="0.03" b="0.05" a="0.60"/>
                </Texture>
            </Layer>
            <Layer level="ARTWORK">
                <FontString name="QuestWatchTitle" text="📜 OBJECTIFS" justifyH="LEFT">
                    <Size><AbsDimension x="234" y="16"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="8" y="-6"/></Offset></Anchor></Anchors>
                    <Color r="1.0" g="0.82" b="0.0" a="1.0"/>
                </FontString>

                <!-- Quête 0 -->
                <FontString name="QuestWatchQuest0Title" text="" justifyH="LEFT" hidden="true">
                    <Size><AbsDimension x="234" y="16"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="8" y="-26"/></Offset></Anchor></Anchors>
                    <Color r="1.0" g="0.82" b="0.0" a="1.0"/>
                </FontString>
                <FontString name="QuestWatchQuest0Obj0" text="" justifyH="LEFT" hidden="true">
                    <Size><AbsDimension x="230" y="14"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="12" y="-44"/></Offset></Anchor></Anchors>
                    <Color r="0.85" g="0.92" b="1.0" a="1.0"/>
                </FontString>
                <FontString name="QuestWatchQuest0Obj1" text="" justifyH="LEFT" hidden="true">
                    <Size><AbsDimension x="230" y="14"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="12" y="-60"/></Offset></Anchor></Anchors>
                    <Color r="0.85" g="0.92" b="1.0" a="1.0"/>
                </FontString>

                <!-- Quête 1 -->
                <FontString name="QuestWatchQuest1Title" text="" justifyH="LEFT" hidden="true">
                    <Size><AbsDimension x="234" y="16"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="8" y="-80"/></Offset></Anchor></Anchors>
                    <Color r="1.0" g="0.82" b="0.0" a="1.0"/>
                </FontString>
                <FontString name="QuestWatchQuest1Obj0" text="" justifyH="LEFT" hidden="true">
                    <Size><AbsDimension x="230" y="14"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="12" y="-98"/></Offset></Anchor></Anchors>
                    <Color r="0.85" g="0.92" b="1.0" a="1.0"/>
                </FontString>
                <FontString name="QuestWatchQuest1Obj1" text="" justifyH="LEFT" hidden="true">
                    <Size><AbsDimension x="230" y="14"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="12" y="-114"/></Offset></Anchor></Anchors>
                    <Color r="0.85" g="0.92" b="1.0" a="1.0"/>
                </FontString>

                <!-- Quête 2 -->
                <FontString name="QuestWatchQuest2Title" text="" justifyH="LEFT" hidden="true">
                    <Size><AbsDimension x="234" y="16"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="8" y="-134"/></Offset></Anchor></Anchors>
                    <Color r="1.0" g="0.82" b="0.0" a="1.0"/>
                </FontString>
                <FontString name="QuestWatchQuest2Obj0" text="" justifyH="LEFT" hidden="true">
                    <Size><AbsDimension x="230" y="14"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="12" y="-152"/></Offset></Anchor></Anchors>
                    <Color r="0.85" g="0.92" b="1.0" a="1.0"/>
                </FontString>
                <FontString name="QuestWatchQuest2Obj1" text="" justifyH="LEFT" hidden="true">
                    <Size><AbsDimension x="230" y="14"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="12" y="-168"/></Offset></Anchor></Anchors>
                    <Color r="0.85" g="0.92" b="1.0" a="1.0"/>
                </FontString>

                <!-- Quête 3 -->
                <FontString name="QuestWatchQuest3Title" text="" justifyH="LEFT" hidden="true">
                    <Size><AbsDimension x="234" y="16"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="8" y="-188"/></Offset></Anchor></Anchors>
                    <Color r="1.0" g="0.82" b="0.0" a="1.0"/>
                </FontString>
                <FontString name="QuestWatchQuest3Obj0" text="" justifyH="LEFT" hidden="true">
                    <Size><AbsDimension x="230" y="14"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="12" y="-206"/></Offset></Anchor></Anchors>
                    <Color r="0.85" g="0.92" b="1.0" a="1.0"/>
                </FontString>
                <FontString name="QuestWatchQuest3Obj1" text="" justifyH="LEFT" hidden="true">
                    <Size><AbsDimension x="230" y="14"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="12" y="-222"/></Offset></Anchor></Anchors>
                    <Color r="0.85" g="0.92" b="1.0" a="1.0"/>
                </FontString>
            </Layer>
        </Layers>
    </Frame>

    <!-- 4.1. CAMÉRA DRONE TACTIQUE 3D (TacticalDroneFrame, TSK-482) : collée au bord droit de l'écran, milieu vertical -->
    <Frame name="TacticalDroneFrame" frameStrata="LOW" hidden="true" movable="true">
        <Size><AbsDimension x="320" y="240"/></Size>
        <Anchors>
            <Anchor point="RIGHT">
                <Offset><AbsDimension x="0" y="0"/></Offset>
            </Anchor>
        </Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <Texture name="TacticalDroneBackground" file="Interface\DialogFrame\UI-DialogBox-Background">
                    <Size><AbsDimension x="320" y="240"/></Size>
                    <Anchors><Anchor point="CENTER"/></Anchors>
                </Texture>
            </Layer>
            <Layer level="ARTWORK">
                <FontString name="TacticalDroneTitle" text="CAMÉRA DRONE TACTIQUE 3D">
                    <Size><AbsDimension x="280" y="16"/></Size>
                    <Anchors><Anchor point="TOP"><Offset><AbsDimension x="-10" y="-8"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="TacticalDroneStats" text="Alt: 120m | Pos: 0.0, 0.0">
                    <Size><AbsDimension x="250" y="14"/></Size>
                    <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="10" y="8"/></Offset></Anchor></Anchors>
                </FontString>
            </Layer>
        </Layers>
        <Frames>
            <Model name="TacticalDroneView">
                <Size><AbsDimension x="300" y="180"/></Size>
                <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="-4"/></Offset></Anchor></Anchors>
            </Model>
            <Button name="TacticalDroneCloseButton">
                <Size><AbsDimension x="22" y="22"/></Size>
                <Anchors><Anchor point="TOPRIGHT"><Offset><AbsDimension x="-6" y="-6"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="ARTWORK">
                        <FontString name="TacticalDroneCloseText" text="X"/>
                    </Layer>
                </Layers>
            </Button>
            <Button name="TacticalDroneAltUpButton">
                <Size><AbsDimension x="24" y="20"/></Size>
                <Anchors><Anchor point="BOTTOMRIGHT"><Offset><AbsDimension x="-32" y="6"/></Offset></Anchor></Anchors>
                <Layers><Layer level="ARTWORK"><FontString name="TacticalDroneAltUpText" text="+"/></Layer></Layers>
            </Button>
            <Button name="TacticalDroneAltDownButton">
                <Size><AbsDimension x="24" y="20"/></Size>
                <Anchors><Anchor point="BOTTOMRIGHT"><Offset><AbsDimension x="-6" y="6"/></Offset></Anchor></Anchors>
                <Layers><Layer level="ARTWORK"><FontString name="TacticalDroneAltDownText" text="-"/></Layer></Layers>
            </Button>
        </Frames>
    </Frame>

    <!-- 5. GRIMOIRE (SpellBookFrame, TSK-444) -- même document GuiState que le
         HUD (pas de fenêtre séparée, cf. avancement TSK-444) ; visibilité et
         contenu pilotés par `spellbook_native::spellbook_native_ui_system`. -->
    <Frame name="SpellBookFrame" frameStrata="DIALOG" hidden="true" movable="true">
        <Size>
            <AbsDimension x="384" y="512"/>
        </Size>
        <Anchors>
            <Anchor point="TOPLEFT">
                <Offset>
                    <AbsDimension x="20" y="-80"/>
                </Offset>
            </Anchor>
        </Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <Texture file="Interface\Spellbook\UI-SpellbookPanel-TopLeft">
                    <Size><AbsDimension x="256" y="256"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                </Texture>
                <Texture file="Interface\Spellbook\UI-SpellbookPanel-TopRight">
                    <Size><AbsDimension x="128" y="256"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="256" y="0"/></Offset></Anchor></Anchors>
                </Texture>
                <Texture file="Interface\Spellbook\UI-SpellbookPanel-BotLeft">
                    <Size><AbsDimension x="256" y="256"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="-256"/></Offset></Anchor></Anchors>
                </Texture>
                <Texture file="Interface\Spellbook\UI-SpellbookPanel-BotRight">
                    <Size><AbsDimension x="128" y="256"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="256" y="-256"/></Offset></Anchor></Anchors>
                </Texture>
            </Layer>
            <Layer level="ARTWORK">
                <FontString name="SpellBookTitle" text="Grimoire des sorts">
                    <Size>
                        <AbsDimension x="250" y="16"/>
                    </Size>
                    <Anchors>
                        <Anchor point="TOP">
                            <Offset>
                                <AbsDimension x="-6" y="-16"/>
                            </Offset>
                        </Anchor>
                    </Anchors>
                </FontString>
                <FontString name="SpellBookTabGeneralLabel" text="Général">
                    <Anchors><Anchor point="CENTER" relativeTo="SpellBookTabGeneral"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="SpellBookTab1Label" text="Spé. 1">
                    <Anchors><Anchor point="CENTER" relativeTo="SpellBookTab1"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="SpellBookTab2Label" text="Spé. 2">
                    <Anchors><Anchor point="CENTER" relativeTo="SpellBookTab2"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="SpellBookTab3Label" text="Spé. 3">
                    <Anchors><Anchor point="CENTER" relativeTo="SpellBookTab3"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="SpellBookPageText" text="Page 1/1">
                    <Anchors><Anchor point="BOTTOM"><Offset><AbsDimension x="0" y="45"/></Offset></Anchor></Anchors>
                </FontString>
            </Layer>
        </Layers>
        <Frames>
            <Button name="SpellBookCloseButton">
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
            <Button name="SpellBookTabGeneral">
                <Size><AbsDimension x="80" y="22"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="16" y="-45"/></Offset></Anchor></Anchors>
            </Button>
            <Button name="SpellBookTab1">
                <Size><AbsDimension x="80" y="22"/></Size>
                <Anchors><Anchor point="LEFT" relativeTo="SpellBookTabGeneral"><Offset><AbsDimension x="84" y="0"/></Offset></Anchor></Anchors>
            </Button>
            <Button name="SpellBookTab2">
                <Size><AbsDimension x="80" y="22"/></Size>
                <Anchors><Anchor point="LEFT" relativeTo="SpellBookTab1"><Offset><AbsDimension x="84" y="0"/></Offset></Anchor></Anchors>
            </Button>
            <Button name="SpellBookTab3">
                <Size><AbsDimension x="80" y="22"/></Size>
                <Anchors><Anchor point="LEFT" relativeTo="SpellBookTab2"><Offset><AbsDimension x="84" y="0"/></Offset></Anchor></Anchors>
            </Button>
            <Button name="SpellBookPrevButton">
                <Size><AbsDimension x="32" y="32"/></Size>
                <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="30" y="38"/></Offset></Anchor></Anchors>
                <Layers><Layer level="ARTWORK"><FontString name="SpellBookPrevButtonText" text="&lt;"/></Layer></Layers>
            </Button>
            <Button name="SpellBookNextButton">
                <Size><AbsDimension x="32" y="32"/></Size>
                <Anchors><Anchor point="BOTTOMRIGHT"><Offset><AbsDimension x="-50" y="38"/></Offset></Anchor></Anchors>
                <Layers><Layer level="ARTWORK"><FontString name="SpellBookNextButtonText" text="&gt;"/></Layer></Layers>
            </Button>
            <Button name="SpellBookSlot0">
                <Size><AbsDimension x="186" y="34"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="16" y="-84"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="SpellBookSlot0Icon" file="Interface\Icons\INV_Misc_QuestionMark">
                            <Size><AbsDimension x="28" y="28"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="3" y="-3"/></Offset></Anchor></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="SpellBookSlot0Name" text="">
                            <Size><AbsDimension x="146" y="28"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="36" y="-9"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
            </Button>
            <Button name="SpellBookSlot1">
                <Size><AbsDimension x="186" y="34"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="218" y="-84"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="SpellBookSlot1Icon" file="Interface\Icons\INV_Misc_QuestionMark">
                            <Size><AbsDimension x="28" y="28"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="3" y="-3"/></Offset></Anchor></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="SpellBookSlot1Name" text="">
                            <Size><AbsDimension x="146" y="28"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="36" y="-9"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
            </Button>
            <Button name="SpellBookSlot2">
                <Size><AbsDimension x="186" y="34"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="16" y="-122"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="SpellBookSlot2Icon" file="Interface\Icons\INV_Misc_QuestionMark">
                            <Size><AbsDimension x="28" y="28"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="3" y="-3"/></Offset></Anchor></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="SpellBookSlot2Name" text="">
                            <Size><AbsDimension x="146" y="28"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="36" y="-9"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
            </Button>
            <Button name="SpellBookSlot3">
                <Size><AbsDimension x="186" y="34"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="218" y="-122"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="SpellBookSlot3Icon" file="Interface\Icons\INV_Misc_QuestionMark">
                            <Size><AbsDimension x="28" y="28"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="3" y="-3"/></Offset></Anchor></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="SpellBookSlot3Name" text="">
                            <Size><AbsDimension x="146" y="28"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="36" y="-9"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
            </Button>
            <Button name="SpellBookSlot4">
                <Size><AbsDimension x="186" y="34"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="16" y="-160"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="SpellBookSlot4Icon" file="Interface\Icons\INV_Misc_QuestionMark">
                            <Size><AbsDimension x="28" y="28"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="3" y="-3"/></Offset></Anchor></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="SpellBookSlot4Name" text="">
                            <Size><AbsDimension x="146" y="28"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="36" y="-9"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
            </Button>
            <Button name="SpellBookSlot5">
                <Size><AbsDimension x="186" y="34"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="218" y="-160"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="SpellBookSlot5Icon" file="Interface\Icons\INV_Misc_QuestionMark">
                            <Size><AbsDimension x="28" y="28"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="3" y="-3"/></Offset></Anchor></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="SpellBookSlot5Name" text="">
                            <Size><AbsDimension x="146" y="28"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="36" y="-9"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
            </Button>
            <Button name="SpellBookSlot6">
                <Size><AbsDimension x="186" y="34"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="16" y="-198"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="SpellBookSlot6Icon" file="Interface\Icons\INV_Misc_QuestionMark">
                            <Size><AbsDimension x="28" y="28"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="3" y="-3"/></Offset></Anchor></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="SpellBookSlot6Name" text="">
                            <Size><AbsDimension x="146" y="28"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="36" y="-9"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
            </Button>
            <Button name="SpellBookSlot7">
                <Size><AbsDimension x="186" y="34"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="218" y="-198"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="SpellBookSlot7Icon" file="Interface\Icons\INV_Misc_QuestionMark">
                            <Size><AbsDimension x="28" y="28"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="3" y="-3"/></Offset></Anchor></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="SpellBookSlot7Name" text="">
                            <Size><AbsDimension x="146" y="28"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="36" y="-9"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
            </Button>
            <Button name="SpellBookSlot8">
                <Size><AbsDimension x="186" y="34"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="16" y="-236"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="SpellBookSlot8Icon" file="Interface\Icons\INV_Misc_QuestionMark">
                            <Size><AbsDimension x="28" y="28"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="3" y="-3"/></Offset></Anchor></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="SpellBookSlot8Name" text="">
                            <Size><AbsDimension x="146" y="28"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="36" y="-9"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
            </Button>
            <Button name="SpellBookSlot9">
                <Size><AbsDimension x="186" y="34"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="218" y="-236"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="SpellBookSlot9Icon" file="Interface\Icons\INV_Misc_QuestionMark">
                            <Size><AbsDimension x="28" y="28"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="3" y="-3"/></Offset></Anchor></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="SpellBookSlot9Name" text="">
                            <Size><AbsDimension x="146" y="28"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="36" y="-9"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
            </Button>
            <Button name="SpellBookSlot10">
                <Size><AbsDimension x="186" y="34"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="16" y="-274"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="SpellBookSlot10Icon" file="Interface\Icons\INV_Misc_QuestionMark">
                            <Size><AbsDimension x="28" y="28"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="3" y="-3"/></Offset></Anchor></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="SpellBookSlot10Name" text="">
                            <Size><AbsDimension x="146" y="28"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="36" y="-9"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
            </Button>
            <Button name="SpellBookSlot11">
                <Size><AbsDimension x="186" y="34"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="218" y="-274"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="SpellBookSlot11Icon" file="Interface\Icons\INV_Misc_QuestionMark">
                            <Size><AbsDimension x="28" y="28"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="3" y="-3"/></Offset></Anchor></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="SpellBookSlot11Name" text="">
                            <Size><AbsDimension x="146" y="28"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="36" y="-9"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
            </Button>
        </Frames>
    </Frame>
</Ui>
"#;

/// Initialise le HUD FrameXML complet dans `GuiState` au lancement ou à l'entrée dans le jeu
pub fn setup_native_hud_system(
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    native_hud: Res<NativeHudActive>,
    registry: Option<Res<crate::gui_host::UiFamilyRegistry>>,
) {
    if !native_hud.0 {
        return;
    }
    let Ok(window) = windows.single() else { return };
    let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());

    let is_lua_bags = registry.as_ref().map(|r| r.is_lua(crate::gui_host::UiFamily::Bags)).unwrap_or(false);
    let is_lua_player = registry.as_ref().map(|r| r.is_lua(crate::gui_host::UiFamily::PlayerFrame)).unwrap_or(false);
    let is_lua_action_bars = registry.as_ref().map(|r| r.is_lua(crate::gui_host::UiFamily::ActionBars)).unwrap_or(false);
    let is_lua_target = registry.as_ref().map(|r| r.is_lua(crate::gui_host::UiFamily::TargetFrame)).unwrap_or(false);
    let is_lua_castbar = registry.as_ref().map(|r| r.is_lua(crate::gui_host::UiFamily::CastingBar)).unwrap_or(false);
    // TSK-542 etape 3 : sans ce drapeau, la fiche native etait composee meme
    // en mode Lua, et c'est elle qui s'ouvrait au micro-bouton (run connecte
    // du 2026-09-21).
    let is_lua_character = registry.as_ref().map(|r| r.is_lua(crate::gui_host::UiFamily::Character)).unwrap_or(false);
    // TSK-645 : meme raison pour l'ecran des talents -- laisser le natif dans
    // le HUD, c'est lui que le micro-bouton ouvrirait.
    let is_lua_talents = registry.as_ref().map(|r| r.is_lua(crate::gui_host::UiFamily::Talents)).unwrap_or(false);
    let is_lua_chat = registry.as_ref().map(|r| r.is_lua(crate::gui_host::UiFamily::Chat)).unwrap_or(false);

    let player_target_xml = if !is_lua_player && !is_lua_target {
        player_target_framexml()
    } else {
        String::new()
    };

    let container_xml = if !is_lua_bags {
        crate::inventory_native::container_framexml()
    } else {
        String::new()
    };

    let casting_bar_xml = if !is_lua_castbar {
        crate::casting_bar_native::casting_bar_framexml()
    } else {
        String::new()
    };

    let talent_xml = if !is_lua_talents {
        crate::talent_native::talent_framexml()
    } else {
        String::new()
    };

    // TSK-650 : les deux chats ne cohabitent pas. Le panneau natif s'appelle
    // `ChatFrame`, les fenetres officielles `ChatFrame1..7` : rien ne les ferait
    // entrer en collision de nom, ils se superposeraient simplement a l'ecran.
    // `chat_native_ui_system` sort de lui-meme quand `ChatFrame` est absent.
    let chat_xml = if !is_lua_chat {
        crate::chat_native::chat_framexml()
    } else {
        String::new()
    };
    // TSK-616 : le menu natif et celui du FrameXML s'appellent tous deux
    // `GameMenuFrame` ; un seul peut vivre dans l'arene.
    // TSK-544 : meme nom `GossipFrame` pour les deux dialogues.
    let gossip_xml = if registry.as_ref().is_some_and(|r| r.is_lua(crate::gui_host::UiFamily::Dialogue)) {
        String::new()
    } else {
        crate::gossip_native::gossip_framexml()
    };
    // TSK-541 : meme nom `BuffFrame` pour les deux bandeaux d'auras.
    let buff_xml = if registry.as_ref().is_some_and(|r| r.is_lua(crate::gui_host::UiFamily::Buffs)) {
        String::new()
    } else {
        crate::buff_native::buff_framexml()
    };
    // TSK-682 : meme nom `KeyBindingFrame` que le menu des touches du client,
    // monte avec la famille du menu de jeu : le natif cache prenait sa place
    // dans l'arene.
    let (game_menu_xml, keybinding_xml) = if registry.as_ref().is_some_and(|r| r.is_lua(crate::gui_host::UiFamily::GameMenu)) {
        (String::new(), String::new())
    } else {
        (crate::game_menu_native::game_menu_framexml(), crate::keybinding_native::keybinding_framexml())
    };
    // TSK-681 : meme nom `LootFrame` que la fenetre de butin du client.
    let loot_xml = if registry.as_ref().is_some_and(|r| r.is_lua(crate::gui_host::UiFamily::Loot)) {
        String::new()
    } else {
        crate::loot_native::loot_framexml()
    };
    let character_xml = if !is_lua_character {
        crate::character_native::character_framexml()
    } else {
        String::new()
    };

    // TSK-454 & TSK-538 : composition du HUD natif et exclusion propre des familles migrées vers Lua
    let generated = format!(
        "{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n</Ui>",
        player_target_xml,
        container_xml,
        character_xml,
        crate::mail_native::mail_framexml(),
        crate::quest_log_native::quest_log_framexml(),
        gossip_xml,
        chat_xml,
        game_menu_xml,
        keybinding_xml,
        buff_xml,
        loot_xml,
        crate::merchant_native::merchant_framexml(),
        crate::settings_native::settings_framexml(),
        talent_xml,
        crate::tradeskill_native::tradeskill_framexml(),
        // TSK-1421 : meme nom `ClassTrainerFrame` que `Blizzard_TrainerUI` : le natif n'est monte qu'en `--ui-legacy`.
        if registry.as_ref().is_some_and(|r| r.is_lua(crate::gui_host::UiFamily::Trainer)) { String::new() } else { crate::trainer_native::trainer_framexml() },
        casting_bar_xml,
        // TSK-679 : meme nom `MirrorTimer1` que le FrameXML, monte avec la barre d'incantation.
        if is_lua_castbar { String::new() } else { crate::mirror_timer_native::mirror_timer_framexml() },
        // TSK-1067 : meme nom `ShapeshiftBarFrame` que le FrameXML des barres (`BonusActionBarFrame.xml`) ;
        // le cadre natif cache masquait celui du client dans l'arene (comme `PetFrame`, TSK-807).
        if is_lua_action_bars { String::new() } else { crate::shapeshift_native::shapeshift_framexml() },
        // Meme nom `PetFrame`/`PetActionBarFrame` que le FrameXML : un seul des deux vit dans l'arene (TSK-807).
        if is_lua_player { String::new() } else { crate::pet_native::pet_framexml() },
        crate::bank_native::bank_framexml(),
        // TSK-545 : meme nom `GuildBankFrame` que `Blizzard_GuildBankUI`, monte avec la banque.
        if registry.as_ref().is_some_and(|r| r.is_lua(crate::gui_host::UiFamily::Bank)) { String::new() } else { crate::bank_native::guild_bank_framexml() }
    );
    let mut xml = HUD_FRAMEXML.replacen("</Ui>", &generated, 1);
    // TSK-541 : la minicarte native et celle du FrameXML s'appellent toutes
    // deux `MinimapCluster` ; un seul bloc peut vivre dans l'arene.
    if registry.as_ref().is_some_and(|r| r.is_lua(crate::gui_host::UiFamily::Minimap)) {
        if let (Some(debut), Some(fin)) = (xml.find("<!-- 4. MINIMAP CLUSTER"), xml.find("<!-- 4.0b.")) {
            xml.replace_range(debut..fin, "");
        }
    }
    let arena = parse_framexml(&xml);
    gui_state.load(arena, screen);
    info!("[hud_native] HUD FrameXML initialisé avec succès ({} widgets)", gui_state.arena.nodes.len());
    // Les familles Lua et les addons tiers sont montes ensuite par
    // `montage_lua::monter_les_familles_lua_system` (TSK-928 etape 0).

}

/// Synchronise les données de jeu (stats, cible, sorts) vers les nœuds d'affichage du HUD FrameXML
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn sync_native_hud_system(
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    _player_guid: Res<LocalPlayerGuid>,
    player_appearance: Res<crate::net_movement::LocalPlayerAppearance>,
    player_stats: Res<PlayerStats>,
    current_target: Res<CurrentTarget>,
    remote_query: Query<(&crate::net_entities::RemoteEntity, Option<&crate::net_entities::NameplateStats>)>,
    _tracked_entities: Res<TrackedEntities>,
    name_cache: Res<NameCache>,
    mut spellbook: ResMut<Spellbook>,
    icon_cache: Res<crate::icon_cache::IconCache>,
    native_hud: Res<NativeHudActive>,
    _lua_runtime: Res<LuaRuntime>,
    // Taille de fenetre du dernier calcul de mise en page (TSK-593).
    mut derniere_taille: Local<(f32, f32)>,
) {
    if !native_hud.0 || gui_state.arena.nodes.is_empty() {
        return;
    }

    let Ok(window) = windows.single() else { return };
    let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());

    // TSK-593 : la mise en page n'est resolue que lorsqu'un widget change de
    // contenu. Un changement de taille de fenetre (menu des options video, ou
    // redimensionnement a la souris) n'en modifie aucun : l'interface restait
    // ancree a l'ancienne taille, moities hors cadre apres un passage en
    // 640x480.
    //
    // La taille de reference est suivie ici et non lue dans `gui_state.screen` :
    // d'autres systemes ecrivent cette ressource, et comparer a elle relancait
    // la mise en page a chaque frame — l'arene etait reconstruite en continu et
    // ni les textes ni les textures n'avaient le temps d'exister (mesure : run4,
    // toute l'interface texte disparue).
    let taille_changee = *derniere_taille != (screen.w, screen.h);
    *derniere_taille = (screen.w, screen.h);
    let mut modified = taille_changee;
    // TSK-1061 : seul un texte (dimension intrinseque des libelles) ou la taille de la fenetre
    // change la mise en page ; une valeur de barre, une icone ou une visibilite non.
    let mut texte_change = false;

    // Initialisation automatique des sorts initiaux de classe si nécessaire
    if player_appearance.class != 0
        && (spellbook.class_initialized != Some(player_appearance.class)
            || spellbook
                .bars
                .first()
                .is_none_or(|b| b.slots[1..4.min(b.slots.len())].iter().all(|s| s.is_none())))
    {
        crate::spell_ui::init_default_class_spells(&mut spellbook, player_appearance.class);
    }

    // 1. Mise à jour des valeurs du joueur
    let hp = player_stats.health.unwrap_or(100);
    let max_hp = player_stats.max_health.unwrap_or(100).max(1);
    let power = player_stats.power.unwrap_or(100);
    let max_power = player_stats.max_power.unwrap_or(100).max(1);
    let lvl = player_stats.level.unwrap_or(1);

    if let Some(&idx) = gui_state.arena.by_name.get("PlayerName") {
        if gui_state.arena.nodes[idx].text.as_deref() != Some(&player_appearance.name) {
            gui_state.arena.nodes[idx].text = Some(player_appearance.name.clone());
            modified = true;
            texte_change = true;
        }
    }

    if let Some(&idx) = gui_state.arena.by_name.get("PlayerPortrait") {
        let tex = "Interface\\TargetingFrame\\UI-Classes-Circles".to_string();
        let coords = class_portrait_tex_coords(player_appearance.class);
        if gui_state.arena.nodes[idx].texture_file.as_ref() != Some(&tex) {
            gui_state.arena.nodes[idx].texture_file = Some(tex);
            modified = true;
        }
        if gui_state.arena.nodes[idx].tex_coords != Some(coords) {
            gui_state.arena.nodes[idx].tex_coords = Some(coords);
            modified = true;
        }
    }

    if let Some(&idx) = gui_state.arena.by_name.get("PlayerFrameHealthBarText") {
        let text = format!("{hp} / {max_hp}");
        if gui_state.arena.nodes[idx].text.as_deref() != Some(&text) {
            gui_state.arena.nodes[idx].text = Some(text);
            modified = true;
            texte_change = true;
        }
    }

    if let Some(&idx) = gui_state.arena.by_name.get("PlayerFrameManaBarText") {
        let text = format!("{power} / {max_power}");
        if gui_state.arena.nodes[idx].text.as_deref() != Some(&text) {
            gui_state.arena.nodes[idx].text = Some(text);
            modified = true;
            texte_change = true;
        }
    }

    // TSK-477 : PlayerFrameHealthBar/PlayerFrameManaBar sont désormais de vrais
    // WidgetKind::StatusBar (vrai PlayerFrame.xml) -- absents de l'ancienne
    // approximation à la main, donc no-op silencieux si le repli est actif.
    if crate::gui_widget_sync::set_value(&mut gui_state, "PlayerFrameHealthBar", hp as f32 / max_hp as f32) {
        modified = true;
    }
    if crate::gui_widget_sync::set_value(&mut gui_state, "PlayerFrameManaBar", power as f32 / max_power as f32) {
        modified = true;
    }

    if let Some(&idx) = gui_state.arena.by_name.get("PlayerLevelText") {
        let text = format!("{lvl}");
        if gui_state.arena.nodes[idx].text.as_deref() != Some(&text) {
            gui_state.arena.nodes[idx].text = Some(text);
            modified = true;
            texte_change = true;
        }
    }

    // 2. Mise à jour de la cible
    let target_visible = current_target.0.is_some();
    if let Some(&idx) = gui_state.arena.by_name.get("TargetFrame") {
        if gui_state.arena.nodes[idx].visible != target_visible {
            gui_state.arena.nodes[idx].visible = target_visible;
            modified = true;
        }
    }

    if let Some(target_guid) = current_target.0 {
        let target_info = remote_query.iter().find(|(r, _)| r.guid == target_guid);
        let mut target_name = name_cache.players.get(&target_guid).cloned();
        let mut target_lvl = "??".to_string();
        let mut target_hp_text = "100 / 100".to_string();
        let mut is_dead = false;

        if let Some((remote, maybe_stats)) = target_info {
            if target_name.is_none() {
                if let Some(crate::net_entities::NameKey::Creature(entry)) = remote.name_key {
                    target_name = name_cache.creatures.get(&entry).cloned();
                }
            }
            if let Some(stats) = maybe_stats {
                if let Some(l) = stats.level {
                    target_lvl = format!("{l}");
                }
                let target_hp = stats.health.unwrap_or(100);
                let target_max_hp = stats.max_health.unwrap_or(100).max(1);
                target_hp_text = format!("{target_hp} / {target_max_hp}");
                is_dead = stats.is_dead || stats.health == Some(0);
            }
        }

        let final_name = target_name.unwrap_or_else(|| "Cible".to_string());
        // TSK-477 : noms réels de `TargetFrame.xml` (`TargetFrameTemplate`), différents
        // de l'ancienne approximation à la main (`TargetName`/`TargetLevelText`/
        // `TargetFrameHealthBarText`/`TargetPortrait`).
        if let Some(&idx) = gui_state.arena.by_name.get("TargetFrameTextureFrameName") {
            if gui_state.arena.nodes[idx].text.as_deref() != Some(&final_name) {
                gui_state.arena.nodes[idx].text = Some(final_name);
                modified = true;
                texte_change = true;
            }
        }
        if let Some(&idx) = gui_state.arena.by_name.get("TargetFrameTextureFrameLevelText") {
            if gui_state.arena.nodes[idx].text.as_deref() != Some(&target_lvl) {
                gui_state.arena.nodes[idx].text = Some(target_lvl);
                modified = true;
                texte_change = true;
            }
        }
        if let Some(&idx) = gui_state.arena.by_name.get("TargetFrameTextureFrameHealthBarText") {
            if gui_state.arena.nodes[idx].text.as_deref() != Some(&target_hp_text) {
                gui_state.arena.nodes[idx].text = Some(target_hp_text);
                modified = true;
                texte_change = true;
            }
            if gui_state.arena.nodes[idx].visible == is_dead {
                gui_state.arena.nodes[idx].visible = !is_dead;
                modified = true;
            }
        }
        // `$parentDeadText` ("DEAD") et `$parentHealthBarText` (valeur numérique) partagent
        // le même point d'ancrage dans le vrai `TargetFrame.xml` -- Blizzard les affiche de
        // façon mutuellement exclusive via un script Lua non porté ici, sinon les deux
        // textes se superposent en permanence (cf. TSK-482).
        if let Some(&idx) = gui_state.arena.by_name.get("TargetFrameTextureFrameDeadText") {
            if gui_state.arena.nodes[idx].visible != is_dead {
                gui_state.arena.nodes[idx].visible = is_dead;
                modified = true;
            }
        }
        if let Some(&idx) = gui_state.arena.by_name.get("TargetFramePortrait") {
            let (tex, coords) = if is_dead {
                ("Interface\\TargetingFrame\\TargetDead".to_string(), (0.0, 1.0, 0.0, 1.0))
            } else {
                ("Interface\\Icons\\INV_Misc_QuestionMark".to_string(), (0.0, 1.0, 0.0, 1.0))
            };
            if gui_state.arena.nodes[idx].texture_file.as_ref() != Some(&tex) {
                gui_state.arena.nodes[idx].texture_file = Some(tex);
                modified = true;
            }
            if gui_state.arena.nodes[idx].tex_coords != Some(coords) {
                gui_state.arena.nodes[idx].tex_coords = Some(coords);
                modified = true;
            }
        }
        if let Some(stats) = remote_query.iter().find(|(r, _)| r.guid == target_guid).and_then(|(_, s)| s) {
            let target_hp = stats.health.unwrap_or(100);
            let target_max_hp = stats.max_health.unwrap_or(100).max(1);
            if crate::gui_widget_sync::set_value(&mut gui_state, "TargetFrameHealthBar", target_hp as f32 / target_max_hp as f32) {
                modified = true;
            }
        }
    }

    // 3. Mise à jour des icônes de la barre d'action (depuis la barre active du joueur)
    if let Some(main_bar) = spellbook.bars.first() {
        for (i, slot) in main_bar.slots.iter().take(12).enumerate() {
            let icon_name = format!("ActionButton{}Icon", i + 1);
            if let Some(&idx) = gui_state.arena.by_name.get(&icon_name) {
                let maybe_tex = match slot {
                    Some(crate::spell_ui::ActionSlot::Spell(spell_id)) => icon_cache
                        .get_spell_icon_name(*spell_id)
                        .map(|icon| format!("Interface\\Icons\\{}", icon)),
                    Some(crate::spell_ui::ActionSlot::Item { entry, .. }) => icon_cache
                        .get_item_icon_name(*entry)
                        .map(|icon| format!("Interface\\Icons\\{}", icon)),
                    None => None,
                };
                if let Some(tex_path) = maybe_tex {
                    if gui_state.arena.nodes[idx].texture_file.as_deref() != Some(&tex_path) {
                        gui_state.arena.nodes[idx].texture_file = Some(tex_path);
                        modified = true;
                    }
                    if !gui_state.arena.nodes[idx].visible {
                        gui_state.arena.nodes[idx].visible = true;
                        modified = true;
                    }
                } else {
                    if gui_state.arena.nodes[idx].texture_file.is_some() {
                        gui_state.arena.nodes[idx].texture_file = None;
                        modified = true;
                    }
                    if gui_state.arena.nodes[idx].visible {
                        gui_state.arena.nodes[idx].visible = false;
                        modified = true;
                    }
                }
            }
        }
    }

    // TSK-1061 : cloner l'arene (~60 000 noeuds) et refaire toute la mise en page a chaque
    // barre de vie qui bouge coutait 17 ms par image sur le PC. Sans changement de mise en
    // page, on redessine seulement ; sinon la mise en page est refaite sans copie de l'arene.
    if taille_changee || texte_change {
        let rects = quest3d_gui::layout::solve_layout(&gui_state.arena, screen);
        let decoupes = quest3d_gui::layout::rectangles_de_decoupe(&gui_state.arena, &rects);
        gui_state.rects = rects;
        gui_state.decoupes = decoupes;
        gui_state.screen = screen;
        gui_state.dirty = true;
    } else if modified {
        gui_state.dirty = true;
    }
}



#[cfg(test)]
mod mainmenubar_tests {
    /// TSK-563 : les micro-boutons Blizzard et le bouton de sac du `MainMenuBar`
    /// disparaissaient à l'écran. Ce test verrouille le fait qu'ils sont bien
    /// instanciés, visibles et résolus DANS l'écran une fois le document HUD
    /// composé en entier (et pas seulement `HUD_FRAMEXML` isolé) : une régression
    /// de mise en page ou d'ancrage les repousserait hors cadre sans rien casser
    /// d'autre.
    /// Document HUD composé en entier, tel que `build_native_hud_document` l'assemble
    /// en jeu : c'est la seule forme où les strates des différents cadres coexistent.
    /// TSK-676 : chaque bloc genere doit se refermer. `settings_framexml`
    /// laissait un cadre ouvert : le bloc suivant, `TradeSkillFrame`, naissait
    /// enfant de `SettingsFrame`, cache avec lui, et la touche des metiers
    /// ouvrait une fenetre que rien ne dessinait. Un cadre sentinelle pose
    /// apres chaque bloc doit rester a la racine.
    #[test]
    fn chaque_bloc_genere_se_referme() {
        let blocs: Vec<(&str, String)> = vec![
            ("player_target", super::player_target_framexml()),
            ("container", crate::inventory_native::container_framexml()),
            ("character", crate::character_native::character_framexml()),
            ("mail", crate::mail_native::mail_framexml()),
            ("quest_log", crate::quest_log_native::quest_log_framexml()),
            ("gossip", crate::gossip_native::gossip_framexml()),
            ("chat", crate::chat_native::chat_framexml()),
            ("game_menu", crate::game_menu_native::game_menu_framexml()),
            ("keybinding", crate::keybinding_native::keybinding_framexml()),
            ("buff", crate::buff_native::buff_framexml()),
            ("loot", crate::loot_native::loot_framexml()),
            ("merchant", crate::merchant_native::merchant_framexml()),
            ("settings", crate::settings_native::settings_framexml()),
            ("talent", crate::talent_native::talent_framexml()),
            ("tradeskill", crate::tradeskill_native::tradeskill_framexml()),
            ("trainer", crate::trainer_native::trainer_framexml()),
            ("casting_bar", crate::casting_bar_native::casting_bar_framexml()),
            ("mirror_timer", crate::mirror_timer_native::mirror_timer_framexml()),
            ("shapeshift", crate::shapeshift_native::shapeshift_framexml()),
            ("pet", crate::pet_native::pet_framexml()),
            ("bank", crate::bank_native::bank_framexml()),
            ("guild_bank", crate::bank_native::guild_bank_framexml()),
        ];
        let mut ouverts = Vec::new();
        for (nom, xml) in blocs {
            let doc = format!("<Ui>{xml}<Frame name=\"Sentinelle\"/></Ui>");
            let arena = quest3d_gui::parser::parse_framexml(&doc);
            let idx = *arena.by_name.get("Sentinelle").expect("sentinelle");
            if let Some(p) = arena.nodes[idx].parent {
                ouverts.push(format!("{nom} (sentinelle sous {})", arena.nodes[p].name));
            }
        }
        assert!(ouverts.is_empty(), "blocs qui ne se referment pas : {ouverts:?}");
    }

    fn composed_hud_xml() -> String {
        let generated = format!(
            "{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n</Ui>",
            super::player_target_framexml(),
            crate::inventory_native::container_framexml(),
            crate::character_native::character_framexml(),
            crate::mail_native::mail_framexml(),
            crate::quest_log_native::quest_log_framexml(),
            crate::gossip_native::gossip_framexml(),
            crate::chat_native::chat_framexml(),
            crate::game_menu_native::game_menu_framexml(),
            crate::keybinding_native::keybinding_framexml(),
            crate::buff_native::buff_framexml(),
            crate::loot_native::loot_framexml(),
            crate::merchant_native::merchant_framexml(),
            crate::settings_native::settings_framexml(),
            crate::talent_native::talent_framexml(),
            crate::tradeskill_native::tradeskill_framexml(),
            crate::trainer_native::trainer_framexml(),
            crate::casting_bar_native::casting_bar_framexml(),
            crate::mirror_timer_native::mirror_timer_framexml(),
            crate::shapeshift_native::shapeshift_framexml(),
            crate::pet_native::pet_framexml(),
            crate::bank_native::bank_framexml(),
            crate::bank_native::guild_bank_framexml()
        );
        super::HUD_FRAMEXML.replacen("</Ui>", &generated, 1)
    }

    /// TSK-594 : apres un changement de resolution en jeu, l'interface sortait
    /// du cadre — la barre d'action debordait des deux cotes et le sac a dos
    /// passait a droite de la fenetre (`quest-manager/audits/TSK-593/run8/`).
    ///
    /// La cause n'etait ni les ancres ni le declenchement de la mise en page
    /// (tous deux mesures et innocentes) : le document HUD est ecrit dans
    /// l'espace virtuel de hauteur fixe du client, et cet espace etait confondu
    /// avec les pixels de la fenetre. En 640x480 la barre, large de 1024
    /// unites, ne pouvait pas tenir.
    ///
    /// Ce test verrouille l'invariant qui en decoule : quelle que soit la
    /// taille de la fenetre, les cadres du bord restent dans l'ecran virtuel.
    /// Il echoue sur la version defectueuse — en 640x480, `ecran_virtuel`
    /// rendait alors 640x480 et le sac a dos tombait a x=776.
    #[test]
    fn l_interface_tient_dans_l_ecran_a_toute_taille_de_fenetre() {
        let xml = composed_hud_xml();
        let arena = quest3d_gui::parser::parse_framexml(&xml);

        // Deux formats et quatre tailles, dont une plus petite et une plus
        // grande que l'espace virtuel : c'est l'ecart a cet espace qui faisait
        // sortir les cadres, pas la taille en elle-meme.
        for (w, h) in [(640.0, 480.0), (1280.0, 720.0), (1920.0, 1080.0), (3840.0, 2160.0)] {
            let screen = quest3d_gui::ui_scale::ecran_virtuel(w, h);
            let solved = quest3d_gui::layout::solve_layout(&arena, screen);

            for name in ["MainMenuBar", "ActionButton1", "ActionButton12", "MinimapCluster", "MainMenuBarBackpackButton"] {
                let idx = *arena
                    .by_name
                    .get(name)
                    .unwrap_or_else(|| panic!("{name} absent du document HUD composé"));
                let rect = solved
                    .get(&idx)
                    .unwrap_or_else(|| panic!("{name} sans géométrie résolue en {w}x{h}"));
                assert!(
                    rect.x >= 0.0 && rect.x + rect.w <= screen.w,
                    "en fenêtre {w}x{h} (écran virtuel {}x{}), {name} sort horizontalement : {rect:?}",
                    screen.w, screen.h
                );
                assert!(
                    rect.y >= 0.0 && rect.y + rect.h <= screen.h,
                    "en fenêtre {w}x{h}, {name} sort verticalement : {rect:?}"
                );
            }
        }
    }

    #[test]
    fn micro_buttons_and_backpack_are_laid_out_on_screen() {
        let xml = composed_hud_xml();
        let arena = quest3d_gui::parser::parse_framexml(&xml);
        let screen = quest3d_gui::widget::Rect { x: 0.0, y: 0.0, w: 1920.0, h: 1080.0 };
        let solved = quest3d_gui::layout::solve_layout(&arena, screen);

        for name in [
            "CharacterMicroButton",
            "SpellbookMicroButton",
            "TalentMicroButton",
            "QuestLogMicroButton",
            "MainMenuMicroButton",
            "HelpMicroButton",
            "MainMenuBarBackpackButton",
        ] {
            let idx = *arena
                .by_name
                .get(name)
                .unwrap_or_else(|| panic!("{name} absent du document HUD composé"));
            assert!(arena.is_visible(idx), "{name} doit être visible");
            let rect = solved
                .get(&idx)
                .unwrap_or_else(|| panic!("{name} n'a pas de géométrie résolue"));
            assert!(rect.w > 0.0 && rect.h > 0.0, "{name} a une taille nulle : {rect:?}");
            assert!(
                rect.x >= 0.0 && rect.x + rect.w <= screen.w && rect.y >= 0.0 && rect.y + rect.h <= screen.h,
                "{name} est hors de l'écran : {rect:?}"
            );
            // Un bouton sans texture rendue reste invisible en jeu même bien placé.
            assert!(
                arena.nodes[idx].children.iter().any(|&c| arena.nodes[c].texture_file.is_some()),
                "{name} doit porter au moins une texture"
            );
        }
    }

    /// TSK-565 : les sorts de la barre d'action ne se déclenchaient qu'au clavier.
    /// Le chemin souris part du test de survol : si celui-ci ne désigne pas
    /// `ActionButtonN` lui-même, l'événement émis ne porte pas le script
    /// `<OnClick>UseAction(N)</OnClick>` et le clic reste sans effet.
    #[test]
    fn clicking_an_action_button_hits_the_button_itself() {
        let xml = composed_hud_xml();
        let arena = quest3d_gui::parser::parse_framexml(&xml);
        let screen = quest3d_gui::widget::Rect { x: 0.0, y: 0.0, w: 1920.0, h: 1080.0 };
        let mut state = quest3d_gui::render::GuiState::default();
        state.load(arena, screen);

        for n in 1..=12 {
            let name = format!("ActionButton{n}");
            let idx = *state.arena.by_name.get(&name).unwrap_or_else(|| panic!("{name} absent"));
            let rect = state.rects[&idx];
            let center = bevy::math::Vec2::new(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);

            let hit = quest3d_gui::input::topmost_widget_at(&state, center)
                .unwrap_or_else(|| panic!("aucun widget sous le centre de {name}"));
            let hit_name = &state.arena.nodes[hit].name;
            assert_eq!(
                hit_name, &name,
                "le clic au centre de {name} atteint '{hit_name}' : le script OnClick du bouton ne sera pas exécuté"
            );
        }
    }
}
