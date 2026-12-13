//! Module `talent_native` (TSK-461 phase 1) : remplacement natif FrameXML
//! de l'arbre de talents egui (`talents_ui::talents_ui_system`). `TalentFrame`
//! est injecté dans le document unique `hud_native::HUD_FRAMEXML` ; ce module
//! synchronise les 3 arbres de spécialisation, les points et route les clics.

use bevy::prelude::*;
use quest3d_gui::{GuiInputEvent, GuiState};
use quest3d_net::world::WorldCommand;

use crate::gui_widget_sync::{reload, set_color, set_text, set_texture, set_visible};
use crate::icon_cache::IconCache;
use crate::keybindings::{action_just_pressed, Action, KeyBindings};
use crate::net_entities::PlayerStats;
use crate::net_movement::{LocalPlayerAppearance, WorldConnection};
use crate::talents_ui::{get_class_specs, TalentsWindowState};

const TALENT_SLOTS: usize = 12;

/// Couleurs de bordure pour les rangs de talents
fn talent_rank_color(current: u32, max: u32, available: bool) -> (f32, f32, f32, f32) {
    if current == max {
        (1.0, 0.82, 0.0, 1.0) // Or / Max rang
    } else if current > 0 {
        (0.0, 1.0, 0.2, 1.0) // Vert / En cours
    } else if available {
        (0.8, 0.8, 0.9, 1.0) // Gris clair / Disponible
    } else {
        (0.3, 0.3, 0.35, 1.0) // Gris sombre / Verrouillé
    }
}

fn talent_slot_xml(i: usize) -> String {
    let col = (i % 3) as i32;
    let row = (i / 3) as i32;
    let x = 4 + col * 110;
    let y = -4 - row * 74;
    format!(
        r#"
                <Button name="TalentSlot{i}">
                    <Size><AbsDimension x="106" y="68"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="{x}" y="{y}"/></Offset></Anchor></Anchors>
                    <Layers>
                        <Layer level="BACKGROUND">
                            <Texture name="TalentSlot{i}Border" file="Interface\Buttons\UI-Quickslot2">
                                <Size><AbsDimension x="36" y="36"/></Size>
                                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="4" y="-4"/></Offset></Anchor></Anchors>
                            </Texture>
                            <Texture name="TalentSlot{i}Icon">
                                <Size><AbsDimension x="30" y="30"/></Size>
                                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="7" y="-7"/></Offset></Anchor></Anchors>
                            </Texture>
                        </Layer>
                        <Layer level="ARTWORK">
                            <FontString name="TalentSlot{i}Name" text="">
                                <Size><AbsDimension x="64" y="32"/></Size>
                                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="42" y="-4"/></Offset></Anchor></Anchors>
                            </FontString>
                            <FontString name="TalentSlot{i}Rank" text="">
                                <Size><AbsDimension x="96" y="20"/></Size>
                                <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="6" y="6"/></Offset></Anchor></Anchors>
                            </FontString>
                        </Layer>
                    </Layers>
                </Button>"#
    )
}

pub fn talent_framexml() -> String {
    let mut slots = String::new();
    for i in 0..TALENT_SLOTS {
        slots.push_str(&talent_slot_xml(i));
    }

    format!(
        r#"
    <!-- 13. ARBRE DE TALENTS (TalentFrame, TSK-461 / TSK-467) --
         Textures officielles Blizzard 3.3.5a 4 quadrants (384x512). -->
    <Frame name="TalentFrame" frameStrata="DIALOG" hidden="true" movable="true">
        <Size><AbsDimension x="384" y="512"/></Size>
        <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="120" y="-180"/></Offset></Anchor></Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <Texture name="TalentFrameTopLeft" file="Interface\TalentFrame\UI-TalentFrame-TopLeft">
                    <Size><AbsDimension x="256" y="256"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                </Texture>
                <Texture name="TalentFrameTopRight" file="Interface\TalentFrame\UI-TalentFrame-TopRight">
                    <Size><AbsDimension x="128" y="256"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="256" y="0"/></Offset></Anchor></Anchors>
                </Texture>
                <Texture name="TalentFrameBotLeft" file="Interface\TalentFrame\UI-TalentFrame-BotLeft">
                    <Size><AbsDimension x="256" y="256"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="-256"/></Offset></Anchor></Anchors>
                </Texture>
                <Texture name="TalentFrameBotRight" file="Interface\TalentFrame\UI-TalentFrame-BotRight">
                    <Size><AbsDimension x="128" y="256"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="256" y="-256"/></Offset></Anchor></Anchors>
                </Texture>
            </Layer>
            <Layer level="ARTWORK">
                <FontString name="TalentFrameTitle" text="Talents">
                    <Size><AbsDimension x="250" y="16"/></Size>
                    <Anchors><Anchor point="TOP"><Offset><AbsDimension x="-6" y="-18"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="TalentFramePointsText" text="Points restants : 0">
                    <Size><AbsDimension x="200" y="16"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="24" y="-52"/></Offset></Anchor></Anchors>
                </FontString>
            </Layer>
        </Layers>
        <Frames>
            <Button name="TalentFrameCloseButton">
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
            <Button name="TalentFrameTab1">
                <Size><AbsDimension x="100" y="24"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="24" y="-76"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="100" y="24"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="TalentFrameTab1Text" text="Spé 1"/></Layer>
                </Layers>
            </Button>
            <Button name="TalentFrameTab2">
                <Size><AbsDimension x="100" y="24"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="130" y="-76"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="100" y="24"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="TalentFrameTab2Text" text="Spé 2"/></Layer>
                </Layers>
            </Button>
            <Button name="TalentFrameTab3">
                <Size><AbsDimension x="100" y="24"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="236" y="-76"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="100" y="24"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="TalentFrameTab3Text" text="Spé 3"/></Layer>
                </Layers>
            </Button>
            <Frame name="TalentSlotsPanel">
                <Size><AbsDimension x="335" y="340"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="24" y="-110"/></Offset></Anchor></Anchors>
                <Frames>
{slots}
                </Frames>
            </Frame>
            <Button name="TalentFrameResetButton">
                <Size><AbsDimension x="130" y="24"/></Size>
                <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="24" y="14"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="130" y="24"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="TalentFrameResetButtonText" text="Annuler modifs"/></Layer>
                </Layers>
            </Button>
            <Button name="TalentFrameLearnButton">
                <Size><AbsDimension x="140" y="24"/></Size>
                <Anchors><Anchor point="BOTTOMRIGHT"><Offset><AbsDimension x="-24" y="14"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="140" y="24"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="TalentFrameLearnButtonText" text="Apprendre"/></Layer>
                </Layers>
            </Button>
        </Frames>
    </Frame>
"#
    )
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn talent_native_ui_system(
    mut gui_state: ResMut<GuiState>,
    mut state: ResMut<TalentsWindowState>,
    appearance: Res<LocalPlayerAppearance>,
    player_stats: Res<PlayerStats>,
    keybindings: Res<KeyBindings>,
    keyboard: Res<ButtonInput<KeyCode>>,
    world_conn: Res<WorldConnection>,
    icon_cache: ResMut<IconCache>,
    mut gui_events: MessageReader<GuiInputEvent>,
) {
    if !gui_state.arena.by_name.contains_key("TalentFrame") {
        gui_events.clear();
        return;
    }

    if action_just_pressed(&keybindings, &keyboard, Action::ToggleTalentsMenu) {
        state.open = !state.open;
    }

    let mut close_requested = false;
    let mut reset_requested = false;
    let mut learn_requested = false;
    let mut clicked_talent_slot: Option<usize> = None;

    for ev in gui_events.read() {
        if ev.script != "OnClick" {
            continue;
        }
        match ev.widget_name.as_str() {
            "TalentMicroButton" => state.open = !state.open,
            "TalentFrameCloseButton" => close_requested = true,
            "TalentFrameTab1" => state.active_spec_index = 0,
            "TalentFrameTab2" => state.active_spec_index = 1,
            "TalentFrameTab3" => state.active_spec_index = 2,
            "TalentFrameResetButton" => reset_requested = true,
            "TalentFrameLearnButton" => learn_requested = true,
            w if w.starts_with("TalentSlot") => {
                if let Ok(idx) = w.trim_start_matches("TalentSlot").parse::<usize>() {
                    clicked_talent_slot = Some(idx);
                }
            }
            _ => {}
        }
    }

    if close_requested {
        state.open = false;
    }

    if !state.open {
        let modified = set_visible(&mut gui_state, "TalentFrame", false);
        if modified {
            reload(&mut gui_state);
        }
        return;
    }

    let specs = get_class_specs(appearance.class);
    let active_spec_idx = state.active_spec_index.min(specs.len().saturating_sub(1));
    let active_spec = &specs[active_spec_idx];

    if reset_requested {
        state.pending_ranks.clear();
    }

    // Calcul des points
    let player_level = player_stats.level.unwrap_or(1);
    let total_points_granted = (player_level as i32 - 9).max(0) as u32;
    let mut spent_points = 0;
    for &rank in state.pending_ranks.values() {
        spent_points += rank;
    }
    for (&tid, &rank) in &state.learned_ranks {
        if !state.pending_ranks.contains_key(&tid) {
            spent_points += rank;
        }
    }
    let unspent = total_points_granted.saturating_sub(spent_points);

    // Points par branche
    let mut points_in_branch = 0u32;
    for t in active_spec.talents {
        let learned = state.learned_ranks.get(&t.id).copied().unwrap_or(0);
        let pending = state.pending_ranks.get(&t.id).copied().unwrap_or(0);
        points_in_branch += learned.max(pending);
    }

    if let Some(slot_idx) = clicked_talent_slot {
        if let Some(talent) = active_spec.talents.get(slot_idx) {
            let learned = state.learned_ranks.get(&talent.id).copied().unwrap_or(0);
            let current = state.pending_ranks.get(&talent.id).copied().unwrap_or(learned);
            let tier_unlocked = points_in_branch >= talent.tier * 5;
            let prereq_met = talent.prereq_id.is_none_or(|pid| {
                state.learned_ranks.get(&pid).copied().unwrap_or(0) > 0
                    || state.pending_ranks.get(&pid).copied().unwrap_or(0) > 0
            });

            if unspent > 0 && current < talent.max_rank && tier_unlocked && prereq_met {
                state.pending_ranks.insert(talent.id, current + 1);
            }
        }
    }

    if learn_requested && !state.pending_ranks.is_empty() {
        if let Ok(guard) = world_conn.handle.lock() {
            if let Some(handle) = guard.as_ref() {
                for (&talent_id, &requested_rank) in &state.pending_ranks {
                    let _ = handle.commands_tx.send(WorldCommand::LearnTalent {
                        talent_id,
                        requested_rank,
                    });
                    info!("TSK-461: Envoi CMSG_LEARN_TALENT (talent #{talent_id}, rang {requested_rank})");
                }
            }
        }
        let drained: Vec<(u32, u32)> = state.pending_ranks.drain().collect();
        for (tid, rank) in drained {
            state.learned_ranks.insert(tid, rank);
        }
    }

    let mut modified = false;
    modified |= set_visible(&mut gui_state, "TalentFrame", true);

    // Titre et points restants
    let title_str = format!("Talents — {}", active_spec.name);
    modified |= set_text(
        &mut gui_state,
        "TalentFrameTitle",
        &title_str,
    );
    let points_str = format!("Points restants : {unspent}");
    modified |= set_text(
        &mut gui_state,
        "TalentFramePointsText",
        &points_str,
    );

    // Noms des onglets
    for (i, spec) in specs.iter().take(3).enumerate() {
        let tab_btn_text = format!("TalentFrameTab{}Text", i + 1);
        modified |= set_text(&mut gui_state, &tab_btn_text, spec.name);
    }

    // Affichage des slots de talents
    for i in 0..TALENT_SLOTS {
        let slot_btn = format!("TalentSlot{i}");
        let slot_border = format!("TalentSlot{i}Border");
        let slot_icon = format!("TalentSlot{i}Icon");
        let slot_name = format!("TalentSlot{i}Name");
        let slot_rank = format!("TalentSlot{i}Rank");

        if let Some(t) = active_spec.talents.get(i) {
            let learned = state.learned_ranks.get(&t.id).copied().unwrap_or(0);
            let current = state.pending_ranks.get(&t.id).copied().unwrap_or(learned);
            let tier_unlocked = points_in_branch >= t.tier * 5;
            let prereq_met = t.prereq_id.is_none_or(|pid| {
                state.learned_ranks.get(&pid).copied().unwrap_or(0) > 0
                    || state.pending_ranks.get(&pid).copied().unwrap_or(0) > 0
            });
            let available = tier_unlocked && prereq_met;

            modified |= set_visible(&mut gui_state, &slot_btn, true);
            modified |= set_text(&mut gui_state, &slot_name, t.name);
            let rank_str = format!("Rang {}/{}", current, t.max_rank);
            modified |= set_text(
                &mut gui_state,
                &slot_rank,
                &rank_str,
            );

            let color = talent_rank_color(current, t.max_rank, available);
            modified |= set_color(&mut gui_state, &slot_border, color);

            let first_spell_id = t.spell_ids.first().copied().unwrap_or(0);
            let icon_name = icon_cache
                .get_spell_icon_name(first_spell_id)
                .unwrap_or("Spell_Holy_MagicalSentry");
            let icon_path = format!("Interface\\Icons\\{icon_name}");
            modified |= set_texture(&mut gui_state, &slot_icon, &icon_path);
        } else {
            modified |= set_visible(&mut gui_state, &slot_btn, false);
        }
    }

    if modified {
        reload(&mut gui_state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_talent_framexml_parses() {
        let xml = talent_framexml();
        let wrapped = format!("<Ui>{xml}</Ui>");
        let arena = quest3d_gui::parse_framexml(&wrapped);
        assert!(arena.by_name.contains_key("TalentFrame"));
        assert!(arena.by_name.contains_key("TalentFrameCloseButton"));
        assert!(arena.by_name.contains_key("TalentSlot0"));
    }
}
