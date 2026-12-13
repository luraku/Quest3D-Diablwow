//! Module `quest_log_native` (TSK-454 étape 3.6 / TSK-492) : remplacement natif
//! FrameXML du journal de quêtes (`QuestLogFrame`) et suivi d'objectifs HUD (`QuestWatchFrame`).

use bevy::prelude::*;
use quest3d_gui::{GuiInputEvent, GuiState};

use crate::gui_widget_sync::{reload, set_color, set_text, set_texture, set_visible};
use crate::icon_cache::IconCache;
use crate::journal_lua::FichesDeQuete;
use crate::net_entities::{NameCache, QuestLog, QuestTitles};
use crate::net_movement::WorldConnection;
use crate::quest_tracker::{CompletedQuests, QuestLogTab, QuestTrackerOpen, SelectedQuestId};
use crate::social::NomsDuClient;
use quest3d_net::world::WorldCommand;

const QUEST_SLOTS: usize = 10;
const REWARD_LINES: usize = 6;
const QUEST_WATCH_SLOTS: usize = 4;

fn quest_slot_xml(i: usize, y: i32) -> String {
    format!(
        r#"
                <Button name="QuestLogQuestButton{i}" hidden="true">
                    <Size><AbsDimension x="246" y="26"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="{y}"/></Offset></Anchor></Anchors>
                    <Layers>
                        <Layer level="BACKGROUND">
                            <Texture file="Interface\QuestFrame\UI-QuestLogTitleHighlight" alphaMode="ADD">
                                <Size><AbsDimension x="246" y="26"/></Size>
                                <Anchors><Anchor point="CENTER"/></Anchors>
                            </Texture>
                        </Layer>
                        <Layer level="ARTWORK">
                            <FontString name="QuestLogQuestButton{i}Text" text="" justifyH="LEFT">
                                <Size><AbsDimension x="236" y="18"/></Size>
                                <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="6" y="0"/></Offset></Anchor></Anchors>
                            </FontString>
                        </Layer>
                    </Layers>
                </Button>
"#
    )
}

fn reward_line_xml(i: usize, y: i32) -> String {
    format!(
        r#"
                <Frame name="QuestLogDetailReward{i}" hidden="true">
                    <Size><AbsDimension x="274" y="22"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="{y}"/></Offset></Anchor></Anchors>
                    <Layers>
                        <Layer level="BACKGROUND">
                            <Texture name="QuestLogDetailReward{i}Border" file="Interface\Buttons\UI-Quickslot2">
                                <Size><AbsDimension x="20" y="20"/></Size>
                                <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                            </Texture>
                            <Texture name="QuestLogDetailReward{i}Icon">
                                <Size><AbsDimension x="16" y="16"/></Size>
                                <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="2" y="0"/></Offset></Anchor></Anchors>
                            </Texture>
                        </Layer>
                        <Layer level="ARTWORK">
                            <FontString name="QuestLogDetailReward{i}Text" text="" justifyH="LEFT">
                                <Size><AbsDimension x="246" y="16"/></Size>
                                <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="24" y="0"/></Offset></Anchor></Anchors>
                            </FontString>
                        </Layer>
                    </Layers>
                </Frame>
"#
    )
}

/// Génère le bloc FrameXML `QuestLogFrame` (panneau 2 colonnes : liste des quêtes
/// à gauche, détails complets et récompenses à droite).
pub fn quest_log_framexml() -> String {
    let mut xml = String::new();
    xml.push_str(
        r#"
    <!-- 9. JOURNAL DE QUETES (QuestLogFrame, TSK-454 / TSK-467 / TSK-492) -->
    <Frame name="QuestLogFrame" frameStrata="DIALOG" hidden="true" movable="true">
        <Size><AbsDimension x="600" y="480"/></Size>
        <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="40" y="-80"/></Offset></Anchor></Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <!-- Fond général de la fenêtre -->
                <Texture name="QuestLogFrameBg" file="Interface\DialogFrame\UI-DialogBox-Background" sliceBorder="16">
                    <Size><AbsDimension x="600" y="480"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                    <Color r="0.06" g="0.06" b="0.08" a="0.96"/>
                </Texture>
                <!-- En-tête décoratif -->
                <Texture name="QuestLogFrameHeaderBg" file="Interface\DialogFrame\UI-DialogBox-Header">
                    <Size><AbsDimension x="256" y="64"/></Size>
                    <Anchors><Anchor point="TOP"><Offset><AbsDimension x="0" y="12"/></Offset></Anchor></Anchors>
                </Texture>
            </Layer>
            <Layer level="ARTWORK">
                <FontString name="QuestLogFrameTitle" text="Journal de quêtes" justifyH="CENTER">
                    <Size><AbsDimension x="230" y="16"/></Size>
                    <Anchors><Anchor point="TOP"><Offset><AbsDimension x="0" y="-12"/></Offset></Anchor></Anchors>
                    <Color r="1.0" g="0.82" b="0.0" a="1.0"/>
                </FontString>
            </Layer>
        </Layers>
        <Frames>
            <Button name="QuestLogFrameCloseButton">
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

            <!-- Onglets : En cours / Terminées (TSK-744) -->
            <Button name="QuestLogTabActiveButton">
                <Size><AbsDimension x="126" y="24"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="18" y="-40"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="126" y="24"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                            <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="QuestLogTabActiveButtonText" text="En cours"/></Layer>
                </Layers>
            </Button>
            <Button name="QuestLogTabCompletedButton">
                <Size><AbsDimension x="126" y="24"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="150" y="-40"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="126" y="24"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                            <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="QuestLogTabCompletedButtonText" text="Terminées"/></Layer>
                </Layers>
            </Button>

            <!-- Colonne gauche : Liste des quêtes (actives ou terminées selon onglet) -->
            <Frame name="QuestLogListContainer">
                <Size><AbsDimension x="260" y="396"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="18" y="-68"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Tooltips\UI-Tooltip-Background" sliceBorder="10">
                            <Size><AbsDimension x="260" y="396"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                            <Color r="0.02" g="0.03" b="0.05" a="0.85"/>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="QuestLogCountText" text="Quêtes actives : 0 / 25" justifyH="LEFT">
                            <Size><AbsDimension x="246" y="16"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="8" y="-8"/></Offset></Anchor></Anchors>
                            <Color r="1.0" g="0.82" b="0.0" a="1.0"/>
                        </FontString>
                        <FontString name="QuestLogEmptyText" text="" hidden="true" justifyH="CENTER">
                            <Size><AbsDimension x="240" y="16"/></Size>
                            <Anchors><Anchor point="TOP"><Offset><AbsDimension x="0" y="-60"/></Offset></Anchor></Anchors>
                            <Color r="0.8" g="0.8" b="0.8" a="1.0"/>
                        </FontString>
                        <FontString name="QuestLogPageText" text="" justifyH="CENTER">
                            <Size><AbsDimension x="110" y="16"/></Size>
                            <Anchors><Anchor point="BOTTOM"><Offset><AbsDimension x="0" y="10"/></Offset></Anchor></Anchors>
                            <Color r="0.9" g="0.9" b="0.9" a="1.0"/>
                        </FontString>
                    </Layer>
                </Layers>
                <Frames>
                    <Button name="QuestLogPrevButton">
                        <Size><AbsDimension x="65" y="24"/></Size>
                        <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="6" y="6"/></Offset></Anchor></Anchors>
                        <Layers>
                            <Layer level="BACKGROUND">
                                <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                                    <Size><AbsDimension x="65" y="24"/></Size>
                                    <Anchors><Anchor point="CENTER"/></Anchors>
                                    <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                                </Texture>
                            </Layer>
                            <Layer level="ARTWORK"><FontString name="QuestLogPrevButtonText" text="< Préc."/></Layer>
                        </Layers>
                    </Button>
                    <Button name="QuestLogNextButton">
                        <Size><AbsDimension x="65" y="24"/></Size>
                        <Anchors><Anchor point="BOTTOMRIGHT"><Offset><AbsDimension x="-6" y="6"/></Offset></Anchor></Anchors>
                        <Layers>
                            <Layer level="BACKGROUND">
                                <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                                    <Size><AbsDimension x="65" y="24"/></Size>
                                    <Anchors><Anchor point="CENTER"/></Anchors>
                                    <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                                </Texture>
                            </Layer>
                            <Layer level="ARTWORK"><FontString name="QuestLogNextButtonText" text="Suiv. >"/></Layer>
                        </Layers>
                    </Button>
"#,
    );

    for i in 0..QUEST_SLOTS {
        xml.push_str(&quest_slot_xml(i, -30 - (i as i32) * 28));
    }

    xml.push_str(
        r#"                </Frames>
            </Frame>

            <!-- Colonne droite : Détails de la quête sélectionnée -->
            <Frame name="QuestLogDetailContainer">
                <Size><AbsDimension x="296" y="396"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="286" y="-68"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Tooltips\UI-Tooltip-Background" sliceBorder="10">
                            <Size><AbsDimension x="296" y="396"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                            <Color r="0.02" g="0.03" b="0.05" a="0.85"/>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <!-- Titre de la quête -->
                        <FontString name="QuestLogDetailTitle" text="" justifyH="LEFT">
                            <Size><AbsDimension x="280" y="20"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="8" y="-8"/></Offset></Anchor></Anchors>
                            <Color r="1.0" g="0.82" b="0.0" a="1.0"/>
                        </FontString>
                        <!-- Statut de la quête -->
                        <FontString name="QuestLogDetailStatus" text="" justifyH="LEFT">
                            <Size><AbsDimension x="280" y="16"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="8" y="-28"/></Offset></Anchor></Anchors>
                        </FontString>
                        <!-- En-tête objectifs -->
                        <FontString name="QuestLogDetailObjHeader" text="📌 Objectifs :" justifyH="LEFT">
                            <Size><AbsDimension x="280" y="16"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="8" y="-48"/></Offset></Anchor></Anchors>
                            <Color r="1.0" g="0.82" b="0.0" a="1.0"/>
                        </FontString>
                        <!-- Liste d'objectifs -->
                        <FontString name="QuestLogDetailObjectives" text="" justifyH="LEFT" justifyV="TOP">
                            <Size><AbsDimension x="280" y="52"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="8" y="-66"/></Offset></Anchor></Anchors>
                            <Color r="0.75" g="0.9" b="1.0" a="1.0"/>
                        </FontString>
                        <!-- Description de la quête -->
                        <FontString name="QuestLogDetailDescription" text="" justifyH="LEFT" justifyV="TOP">
                            <Size><AbsDimension x="280" y="96"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="8" y="-122"/></Offset></Anchor></Anchors>
                            <Color r="0.92" g="0.90" b="0.82" a="1.0"/>
                        </FontString>
                        <!-- Récompenses -->
                        <FontString name="QuestLogDetailRewardsHeader" text="🎁 Récompenses :" justifyH="LEFT" hidden="true">
                            <Size><AbsDimension x="280" y="16"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="8" y="-222"/></Offset></Anchor></Anchors>
                            <Color r="1.0" g="0.82" b="0.0" a="1.0"/>
                        </FontString>
                    </Layer>
                </Layers>
                <Frames>
"#,
    );

    for i in 0..REWARD_LINES {
        xml.push_str(&reward_line_xml(i, -242 - (i as i32) * 22));
    }

    xml.push_str(
        r#"                    <Button name="QuestLogAbandonButton">
                        <Size><AbsDimension x="110" y="24"/></Size>
                        <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="8" y="6"/></Offset></Anchor></Anchors>
                        <Layers>
                            <Layer level="BACKGROUND">
                                <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                                    <Size><AbsDimension x="110" y="24"/></Size>
                                    <Anchors><Anchor point="CENTER"/></Anchors>
                                    <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                                </Texture>
                            </Layer>
                            <Layer level="ARTWORK"><FontString name="QuestLogAbandonButtonText" text="Abandonner"/></Layer>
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

fn quest_reward_line(item_id: u32, count: u32, prefix: &str, name_cache: &NameCache, icon_cache: &IconCache) -> (String, Option<String>) {
    let name = name_cache.items.get(&item_id).map(|info| info.name.clone()).unwrap_or_else(|| format!("Objet #{item_id}"));
    let icon_path = name_cache
        .items
        .get(&item_id)
        .and_then(|info| icon_cache.get_item_icon_name(info.display_id))
        .map(|icon| format!("Interface\\Icons\\{icon}"));
    (format!("{prefix}{name} x{count}"), icon_path)
}

fn parse_slot_index(widget_name: &str, prefix: &str, suffix: &str) -> Option<usize> {
    widget_name.strip_prefix(prefix)?.strip_suffix(suffix)?.parse().ok()
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn quest_log_native_ui_system(
    mut gui_state: ResMut<GuiState>,
    mut open: ResMut<QuestTrackerOpen>,
    mut selected: ResMut<SelectedQuestId>,
    mut log_tab: ResMut<QuestLogTab>,
    completed: Res<CompletedQuests>,
    quest_log: Res<QuestLog>,
    titles: Res<QuestTitles>,
    fiches: Option<Res<FichesDeQuete>>,
    noms_client: Option<Res<NomsDuClient>>,
    name_cache: Res<NameCache>,
    icon_cache: Res<IconCache>,
    world_conn: Res<WorldConnection>,
    mut page: Local<usize>,
    mut gui_events: MessageReader<GuiInputEvent>,
    // TSK-928 : ne tourne qu'en famille `Quest` native (`famille_native`, main.rs).
) {
    let has_quest_log = gui_state.arena.by_name.contains_key("QuestLogFrame");
    let has_quest_watch = gui_state.arena.by_name.contains_key("QuestWatchFrame");

    if !has_quest_log && !has_quest_watch {
        gui_events.clear();
        return;
    }

    let active: Vec<_> = quest_log.entries.iter().flatten().copied().collect();

    // TSK-744 : Liste ordonnée des quêtes terminées (triée par zone puis niveau puis id).
    let mut completed_list: Vec<u32> = completed.quest_ids.iter().copied().collect();
    completed_list.sort_by(|&a, &b| {
        let fa = fiches.as_ref().and_then(|f| f.fiches.get(&a));
        let fb = fiches.as_ref().and_then(|f| f.fiches.get(&b));
        let zone_a = fa.map_or(0, |f| f.zone_or_sort);
        let zone_b = fb.map_or(0, |f| f.zone_or_sort);
        let lvl_a = fa.map_or(0, |f| f.level);
        let lvl_b = fb.map_or(0, |f| f.level);
        zone_a.cmp(&zone_b).then_with(|| lvl_a.cmp(&lvl_b)).then_with(|| a.cmp(&b))
    });

    for ev in gui_events.read() {
        if ev.script != "OnClick" {
            continue;
        }
        match ev.widget_name.as_str() {
            "QuestLogFrameCloseButton" => open.0 = false,
            "QuestLogMicroButton" => open.0 = !open.0,
            "QuestLogTabActiveButton" => {
                *log_tab = QuestLogTab::Active;
                selected.0 = None;
                *page = 0;
            }
            "QuestLogTabCompletedButton" => {
                *log_tab = QuestLogTab::Completed;
                selected.0 = None;
                *page = 0;
            }
            "QuestLogPrevButton" => *page = page.saturating_sub(1),
            "QuestLogNextButton" => *page += 1,
            "QuestLogAbandonButton" => {
                if *log_tab == QuestLogTab::Active {
                    if let Some(abandon_id) = selected.0 {
                        info!("Journal de quêtes : Demande d'abandon de la quête #{abandon_id}");
                        if let Some((slot, _)) = quest_log.entries.iter().enumerate().find(|(_, e)| e.as_ref().map(|q| q.quest_id) == Some(abandon_id)) {
                            world_conn.send(WorldCommand::QuestLogRemoveQuest { slot: slot as u8 });
                        }
                        selected.0 = None;
                    }
                }
            }
            name if name.starts_with("QuestLogQuestButton") => {
                if let Some(idx) = parse_slot_index(name, "QuestLogQuestButton", "") {
                    let page_start = *page * QUEST_SLOTS;
                    match *log_tab {
                        QuestLogTab::Active => {
                            if let Some(quest) = active.get(page_start + idx) {
                                selected.0 = if selected.0 == Some(quest.quest_id) { None } else { Some(quest.quest_id) };
                            }
                        }
                        QuestLogTab::Completed => {
                            if let Some(&qid) = completed_list.get(page_start + idx) {
                                selected.0 = if selected.0 == Some(qid) { None } else { Some(qid) };
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let mut modified = false;

    // --- 1. Synchronisation du suivi des quêtes HUD (QuestWatchFrame) ---
    if has_quest_watch {
        let watch_visible = !active.is_empty();
        modified |= set_visible(&mut gui_state, "QuestWatchFrame", watch_visible);
        if watch_visible {
            for slot_idx in 0..QUEST_WATCH_SLOTS {
                let quest = active.get(slot_idx);
                let title_widget = format!("QuestWatchQuest{slot_idx}Title");
                modified |= set_visible(&mut gui_state, &title_widget, quest.is_some());

                if let Some(quest) = quest {
                    let q_title = titles
                        .0
                        .get(&quest.quest_id)
                        .map(|t| t.title.clone())
                        .filter(|t| !t.is_empty())
                        .unwrap_or_else(|| format!("Quête #{}", quest.quest_id));

                    let title_text = if quest.complete {
                        format!("✓ {q_title} (Terminée)")
                    } else {
                        format!("📜 {q_title}")
                    };
                    modified |= set_text(&mut gui_state, &title_widget, &title_text);
                    if quest.complete {
                        modified |= set_color(&mut gui_state, &title_widget, (0.4, 0.95, 0.4, 1.0));
                    } else {
                        modified |= set_color(&mut gui_state, &title_widget, (1.0, 0.82, 0.0, 1.0));
                    }

                    let quest_text = titles.0.get(&quest.quest_id);
                    for obj_idx in 0..2 {
                        let obj_widget = format!("QuestWatchQuest{slot_idx}Obj{obj_idx}");
                        let obj_label = quest_text.and_then(|t| t.objective_texts.get(obj_idx));
                        modified |= set_visible(&mut gui_state, &obj_widget, obj_label.is_some());
                        if let Some(label) = obj_label {
                            let count = quest.counts.get(obj_idx).copied().unwrap_or(0);
                            modified |= set_text(&mut gui_state, &obj_widget, &format!("  • {label} : {count}"));
                        }
                    }
                } else {
                    for obj_idx in 0..2 {
                        let obj_widget = format!("QuestWatchQuest{slot_idx}Obj{obj_idx}");
                        modified |= set_visible(&mut gui_state, &obj_widget, false);
                    }
                }
            }
        }
    }

    // --- 2. Synchronisation du Journal de quêtes (QuestLogFrame) ---
    if has_quest_log {
        let visible = open.0;
        modified |= set_visible(&mut gui_state, "QuestLogFrame", visible);

        if visible {
            // Style visuel des onglets
            let is_active_tab = *log_tab == QuestLogTab::Active;
            if is_active_tab {
                modified |= set_color(&mut gui_state, "QuestLogTabActiveButtonText", (1.0, 0.82, 0.0, 1.0));
                modified |= set_color(&mut gui_state, "QuestLogTabCompletedButtonText", (0.7, 0.7, 0.7, 1.0));
            } else {
                modified |= set_color(&mut gui_state, "QuestLogTabActiveButtonText", (0.7, 0.7, 0.7, 1.0));
                modified |= set_color(&mut gui_state, "QuestLogTabCompletedButtonText", (1.0, 0.82, 0.0, 1.0));
            }

            match *log_tab {
                QuestLogTab::Active => {
                    modified |= set_text(&mut gui_state, "QuestLogCountText", &format!("Quêtes actives : {} / 25", active.len()));
                    modified |= set_visible(&mut gui_state, "QuestLogEmptyText", active.is_empty());
                    modified |= set_text(&mut gui_state, "QuestLogEmptyText", if active.is_empty() { "Aucune quête en cours." } else { "" });

                    let total_pages = active.len().div_ceil(QUEST_SLOTS).max(1);
                    if *page >= total_pages {
                        *page = total_pages - 1;
                    }
                    modified |= set_text(&mut gui_state, "QuestLogPageText", &format!("Page {}/{}", *page + 1, total_pages));

                    let page_start = *page * QUEST_SLOTS;
                    for i in 0..QUEST_SLOTS {
                        let quest = active.get(page_start + i);
                        let button_name = format!("QuestLogQuestButton{i}");
                        modified |= set_visible(&mut gui_state, &button_name, quest.is_some());
                        let Some(quest) = quest else { continue };

                        let title = titles
                            .0
                            .get(&quest.quest_id)
                            .map(|t| t.title.clone())
                            .filter(|t| !t.is_empty())
                            .unwrap_or_else(|| format!("Quête #{}", quest.quest_id));
                        let is_selected = selected.0 == Some(quest.quest_id);
                        let prefix = if quest.complete { "✓ " } else if is_selected { "> " } else { "• " };
                        let suffix = if quest.complete { " (Terminée)" } else { "" };
                        let label = format!("{prefix}{title}{suffix}");
                        modified |= set_text(&mut gui_state, &format!("{button_name}Text"), &label);

                        if quest.complete {
                            modified |= set_color(&mut gui_state, &format!("{button_name}Text"), (0.4, 0.95, 0.4, 1.0));
                        } else if is_selected {
                            modified |= set_color(&mut gui_state, &format!("{button_name}Text"), (1.0, 0.9, 0.4, 1.0));
                        } else {
                            modified |= set_color(&mut gui_state, &format!("{button_name}Text"), (0.9, 0.9, 0.9, 1.0));
                        }
                    }

                    // Auto-sélection de la 1ère quête si aucune sélection
                    if selected.0.is_none() && !active.is_empty() {
                        selected.0 = Some(active[0].quest_id);
                    }

                    if let Some(sel_id) = selected.0 {
                        if let Some(quest) = active.iter().find(|q| q.quest_id == sel_id) {
                            let text = titles.0.get(&sel_id);
                            let title = text
                                .map(|t| t.title.clone())
                                .filter(|t| !t.is_empty())
                                .unwrap_or_else(|| format!("Quête #{sel_id}"));
                            modified |= set_text(&mut gui_state, "QuestLogDetailTitle", &format!("📜 {title}"));

                            if quest.complete {
                                modified |= set_text(&mut gui_state, "QuestLogDetailStatus", "✨ Quête terminée ! Retourne voir le donneur.");
                                modified |= set_color(&mut gui_state, "QuestLogDetailStatus", (0.4, 0.95, 0.4, 1.0));
                            } else {
                                modified |= set_text(&mut gui_state, "QuestLogDetailStatus", "⏳ Quête en cours...");
                                modified |= set_color(&mut gui_state, "QuestLogDetailStatus", (1.0, 0.8, 0.3, 1.0));
                            }

                            let mut obj_text = String::new();
                            let mut description = String::new();
                            if let Some(quest_text) = text {
                                if !quest_text.objectives.is_empty() {
                                    obj_text.push_str(&quest_text.objectives);
                                    obj_text.push('\n');
                                }
                                for (idx, obj_label) in quest_text.objective_texts.iter().enumerate() {
                                    let count = quest.counts.get(idx).copied().unwrap_or(0);
                                    obj_text.push_str(&format!("• {obj_label} (Progrès : {count})\n"));
                                }
                                if !quest_text.details.is_empty() {
                                    description.push_str(&quest_text.details);
                                }
                            }
                            if obj_text.is_empty() {
                                obj_text = if quest.complete { "Objectifs accomplis !".to_string() } else { "Objectifs en cours.".to_string() };
                            }
                            modified |= set_text(&mut gui_state, "QuestLogDetailObjectives", &obj_text);
                            modified |= set_text(&mut gui_state, "QuestLogDetailDescription", &description);

                            let mut reward_lines: Vec<(String, Option<String>)> = Vec::new();
                            if let Some(quest_text) = text {
                                if quest_text.reward_xp > 0 {
                                    reward_lines.push((format!("✨ +{} XP", quest_text.reward_xp), None));
                                }
                                if quest_text.reward_money > 0 {
                                    let po = quest_text.reward_money / 10000;
                                    let pa = (quest_text.reward_money % 10000) / 100;
                                    let pc = quest_text.reward_money % 100;
                                    reward_lines.push((format!("🪙 {po} po {pa} pa {pc} pc"), None));
                                }
                                let reward_items = quest_text.reward_items.iter().chain(&quest_text.reward_choice_items);
                                for &(item_id, _) in reward_items.clone() {
                                    if !name_cache.items.contains_key(&item_id) {
                                        world_conn.send(WorldCommand::QueryItem { entry: item_id, guid: 0 });
                                    }
                                }
                                for &(item_id, count) in &quest_text.reward_items {
                                    reward_lines.push(quest_reward_line(item_id, count, "", &name_cache, &icon_cache));
                                }
                                for &(item_id, count) in &quest_text.reward_choice_items {
                                    reward_lines.push(quest_reward_line(item_id, count, "Au choix : ", &name_cache, &icon_cache));
                                }
                            }
                            modified |= set_visible(&mut gui_state, "QuestLogDetailRewardsHeader", !reward_lines.is_empty());
                            for i in 0..REWARD_LINES {
                                let line = reward_lines.get(i);
                                modified |= set_visible(&mut gui_state, &format!("QuestLogDetailReward{i}"), line.is_some());
                                modified |= set_text(&mut gui_state, &format!("QuestLogDetailReward{i}Text"), line.map(|(t, _)| t.as_str()).unwrap_or(""));
                                let icon_path = line.and_then(|(_, icon)| icon.as_deref()).unwrap_or("");
                                modified |= set_texture(&mut gui_state, &format!("QuestLogDetailReward{i}Icon"), icon_path);
                                modified |= set_visible(&mut gui_state, &format!("QuestLogDetailReward{i}Border"), !icon_path.is_empty());
                            }
                            modified |= set_visible(&mut gui_state, "QuestLogAbandonButton", true);
                        }
                    } else {
                        modified |= set_text(&mut gui_state, "QuestLogDetailTitle", "");
                        modified |= set_text(&mut gui_state, "QuestLogDetailStatus", "");
                        modified |= set_text(&mut gui_state, "QuestLogDetailObjectives", "");
                        modified |= set_text(&mut gui_state, "QuestLogDetailDescription", "Sélectionnez une quête à gauche pour afficher ses détails.");
                        modified |= set_visible(&mut gui_state, "QuestLogDetailRewardsHeader", false);
                        for i in 0..REWARD_LINES {
                            modified |= set_visible(&mut gui_state, &format!("QuestLogDetailReward{i}"), false);
                        }
                        modified |= set_visible(&mut gui_state, "QuestLogAbandonButton", false);
                    }
                }
                QuestLogTab::Completed => {
                    modified |= set_text(&mut gui_state, "QuestLogCountText", &format!("Quêtes terminées : {}", completed_list.len()));
                    modified |= set_visible(&mut gui_state, "QuestLogEmptyText", completed_list.is_empty());
                    modified |= set_text(&mut gui_state, "QuestLogEmptyText", if completed_list.is_empty() { "Aucune quête terminée enregistrée." } else { "" });

                    let total_pages = completed_list.len().div_ceil(QUEST_SLOTS).max(1);
                    if *page >= total_pages {
                        *page = total_pages - 1;
                    }
                    modified |= set_text(&mut gui_state, "QuestLogPageText", &format!("Page {}/{}", *page + 1, total_pages));

                    let page_start = *page * QUEST_SLOTS;
                    for i in 0..QUEST_SLOTS {
                        let qid = completed_list.get(page_start + i).copied();
                        let button_name = format!("QuestLogQuestButton{i}");
                        modified |= set_visible(&mut gui_state, &button_name, qid.is_some());
                        let Some(qid) = qid else { continue };

                        let fiche = fiches.as_ref().and_then(|f| f.fiches.get(&qid));
                        let title = fiche
                            .map(|f| f.title.clone())
                            .filter(|t| !t.is_empty())
                            .or_else(|| titles.0.get(&qid).map(|t| t.title.clone()))
                            .unwrap_or_else(|| format!("Quête #{qid}"));
                        let lvl_str = fiche
                            .filter(|f| f.level > 0)
                            .map(|f| format!("[{}] ", f.level))
                            .unwrap_or_default();
                        let is_selected = selected.0 == Some(qid);
                        let prefix = if is_selected { "> " } else { "✓ " };
                        let label = format!("{prefix}{lvl_str}{title}");
                        modified |= set_text(&mut gui_state, &format!("{button_name}Text"), &label);

                        if is_selected {
                            modified |= set_color(&mut gui_state, &format!("{button_name}Text"), (1.0, 0.9, 0.4, 1.0));
                        } else {
                            modified |= set_color(&mut gui_state, &format!("{button_name}Text"), (0.4, 0.95, 0.4, 1.0));
                        }
                    }

                    // Auto-sélection de la 1ère quête terminée si aucune sélection
                    if selected.0.is_none() && !completed_list.is_empty() {
                        selected.0 = Some(completed_list[0]);
                    }

                    if let Some(sel_id) = selected.0 {
                        let fiche = fiches.as_ref().and_then(|f| f.fiches.get(&sel_id));
                        let title = fiche
                            .map(|f| f.title.clone())
                            .filter(|t| !t.is_empty())
                            .or_else(|| titles.0.get(&sel_id).map(|t| t.title.clone()))
                            .unwrap_or_else(|| format!("Quête #{sel_id}"));
                        let lvl_str = fiche
                            .filter(|f| f.level > 0)
                            .map(|f| format!("[{}] ", f.level))
                            .unwrap_or_default();
                        modified |= set_text(&mut gui_state, "QuestLogDetailTitle", &format!("✓ {lvl_str}{title}"));

                        let zone_str = fiche
                            .map(|f| {
                                match f.zone_or_sort {
                                    g if g > 0 => noms_client.as_ref().and_then(|n| n.zone(g as u32)).map(str::to_string),
                                    g if g < 0 => noms_client.as_ref().and_then(|n| n.categorie_de_quete((-g) as u32)).map(str::to_string),
                                    _ => None,
                                }
                                .unwrap_or_else(|| "Autre".to_string())
                            })
                            .unwrap_or_else(|| "Zone inconnue".to_string());

                        modified |= set_text(&mut gui_state, "QuestLogDetailStatus", &format!("Zone : {zone_str} • ✓ Quête accomplie"));
                        modified |= set_color(&mut gui_state, "QuestLogDetailStatus", (0.4, 0.95, 0.4, 1.0));

                        let obj_text = fiche
                            .map(|f| {
                                if !f.completed_text.is_empty() {
                                    f.completed_text.clone()
                                } else if !f.objectives.is_empty() {
                                    f.objectives.clone()
                                } else {
                                    "Quête accomplie et récompensée.".to_string()
                                }
                            })
                            .unwrap_or_else(|| "Quête accomplie avec succès.".to_string());
                        modified |= set_text(&mut gui_state, "QuestLogDetailObjectives", &obj_text);

                        let description = fiche
                            .map(|f| {
                                if !f.details.is_empty() {
                                    f.details.clone()
                                } else {
                                    f.area_description.clone()
                                }
                            })
                            .unwrap_or_default();
                        modified |= set_text(&mut gui_state, "QuestLogDetailDescription", &description);

                        // Récompenses obtenues (argent + butin)
                        let mut reward_lines: Vec<(String, Option<String>)> = Vec::new();
                        if let Some(f) = fiche {
                            if f.reward_money > 0 {
                                let po = f.reward_money / 10000;
                                let pa = (f.reward_money % 10000) / 100;
                                let pc = f.reward_money % 100;
                                reward_lines.push((format!("🪙 Argent reçu : {po} po {pa} pa {pc} pc"), None));
                            }
                            let reward_items = f.reward_items.iter().chain(&f.reward_choice_items);
                            for &(item_id, _) in reward_items.clone() {
                                if !name_cache.items.contains_key(&item_id) {
                                    world_conn.send(WorldCommand::QueryItem { entry: item_id, guid: 0 });
                                }
                            }
                            for &(item_id, count) in &f.reward_items {
                                reward_lines.push(quest_reward_line(item_id, count, "Butin : ", &name_cache, &icon_cache));
                            }
                            for &(item_id, count) in &f.reward_choice_items {
                                reward_lines.push(quest_reward_line(item_id, count, "Choix : ", &name_cache, &icon_cache));
                            }
                        }
                        modified |= set_visible(&mut gui_state, "QuestLogDetailRewardsHeader", !reward_lines.is_empty());
                        for i in 0..REWARD_LINES {
                            let line = reward_lines.get(i);
                            modified |= set_visible(&mut gui_state, &format!("QuestLogDetailReward{i}"), line.is_some());
                            modified |= set_text(&mut gui_state, &format!("QuestLogDetailReward{i}Text"), line.map(|(t, _)| t.as_str()).unwrap_or(""));
                            let icon_path = line.and_then(|(_, icon)| icon.as_deref()).unwrap_or("");
                            modified |= set_texture(&mut gui_state, &format!("QuestLogDetailReward{i}Icon"), icon_path);
                            modified |= set_visible(&mut gui_state, &format!("QuestLogDetailReward{i}Border"), !icon_path.is_empty());
                        }

                        // Pas d'abandon sur les quêtes terminées
                        modified |= set_visible(&mut gui_state, "QuestLogAbandonButton", false);
                    } else {
                        modified |= set_text(&mut gui_state, "QuestLogDetailTitle", "");
                        modified |= set_text(&mut gui_state, "QuestLogDetailStatus", "");
                        modified |= set_text(&mut gui_state, "QuestLogDetailObjectives", "");
                        modified |= set_text(&mut gui_state, "QuestLogDetailDescription", "Sélectionnez une quête terminée pour afficher ses détails.");
                        modified |= set_visible(&mut gui_state, "QuestLogDetailRewardsHeader", false);
                        for i in 0..REWARD_LINES {
                            modified |= set_visible(&mut gui_state, &format!("QuestLogDetailReward{i}"), false);
                        }
                        modified |= set_visible(&mut gui_state, "QuestLogAbandonButton", false);
                    }
                }
            }
        }
    }

    if modified {
        reload(&mut gui_state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_gui::parse_framexml;

    /// TSK-744 : Vérifie que le FrameXML du journal de quêtes se parse correctement
    /// et contient les onglets En cours / Terminées et tous les conteneurs nécessaires.
    #[test]
    fn test_quest_log_framexml_parses_with_tabs() {
        let xml = format!(r#"<Ui xmlns="http://www.blizzard.com/wow/ui/">{}</Ui>"#, quest_log_framexml());
        let arena = parse_framexml(&xml);

        for name in [
            "QuestLogFrame",
            "QuestLogFrameTitle",
            "QuestLogFrameCloseButton",
            "QuestLogTabActiveButton",
            "QuestLogTabCompletedButton",
            "QuestLogListContainer",
            "QuestLogCountText",
            "QuestLogEmptyText",
            "QuestLogPrevButton",
            "QuestLogNextButton",
            "QuestLogPageText",
            "QuestLogDetailContainer",
            "QuestLogDetailTitle",
            "QuestLogDetailStatus",
            "QuestLogDetailObjHeader",
            "QuestLogDetailObjectives",
            "QuestLogDetailDescription",
            "QuestLogDetailRewardsHeader",
            "QuestLogAbandonButton",
        ] {
            assert!(
                arena.by_name.contains_key(name),
                "Le widget {name} doit être présent dans l'arène FrameXML de QuestLogFrame"
            );
        }

        // Vérification des slots de quêtes
        for i in 0..QUEST_SLOTS {
            let slot_btn = format!("QuestLogQuestButton{i}");
            let slot_text = format!("QuestLogQuestButton{i}Text");
            assert!(arena.by_name.contains_key(&slot_btn), "{slot_btn} doit exister");
            assert!(arena.by_name.contains_key(&slot_text), "{slot_text} doit exister");
        }

        // Vérification des lignes de récompenses
        for i in 0..REWARD_LINES {
            let rew_frame = format!("QuestLogDetailReward{i}");
            let rew_text = format!("QuestLogDetailReward{i}Text");
            let rew_icon = format!("QuestLogDetailReward{i}Icon");
            assert!(arena.by_name.contains_key(&rew_frame), "{rew_frame} doit exister");
            assert!(arena.by_name.contains_key(&rew_text), "{rew_text} doit exister");
            assert!(arena.by_name.contains_key(&rew_icon), "{rew_icon} doit exister");
        }
    }
}

