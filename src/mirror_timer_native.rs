//! Module `mirror_timer_native` (TSK-461 phase 2) : remplacement natif FrameXML
//! de la jauge de respiration/fatigue egui (`water::mirror_timer_ui_system`).
//! `MirrorTimer1` est injecté dans le document unique `hud_native::HUD_FRAMEXML` ;
//! ce module synchronise la durée de souffle restante, le titre et la couleur de la jauge.

use bevy::prelude::*;
use quest3d_gui::GuiState;

use crate::gui_widget_sync::{reload, set_color, set_text, set_visible, set_width};
use crate::water::PlayerBreathState;

const MIRROR_TIMER_TOTAL_WIDTH: f32 = 204.0;

/// FrameXML pour la barre de respiration aquatique et de fatigue (MirrorTimer1)
pub fn mirror_timer_framexml() -> String {
    format!(
        r#"
    <!-- 17. MIRROR TIMER (MirrorTimer1 / Respiration sous l'eau, TSK-461 / TSK-467) --
         Textures officielles Blizzard 3.3.5a (UI-CastingBar-Border, UI-StatusBar). -->
    <Frame name="MirrorTimer1" frameStrata="HIGH" hidden="true">
        <Size><AbsDimension x="256" y="64"/></Size>
        <Anchors><Anchor point="TOP"><Offset><AbsDimension x="0" y="-75"/></Offset></Anchor></Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <Texture name="MirrorTimer1FillBg">
                    <Size><AbsDimension x="{MIRROR_TIMER_TOTAL_WIDTH}" y="14"/></Size>
                    <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="2"/></Offset></Anchor></Anchors>
                    <Color r="0.0" g="0.0" b="0.0" a="0.6"/>
                </Texture>
                <Texture name="MirrorTimer1Progress" file="Interface\TargetingFrame\UI-StatusBar">
                    <Size><AbsDimension x="{MIRROR_TIMER_TOTAL_WIDTH}" y="14"/></Size>
                    <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="26" y="2"/></Offset></Anchor></Anchors>
                    <Color r="0.12" g="0.55" b="0.90" a="1.0"/>
                </Texture>
            </Layer>
            <Layer level="BORDER">
                <Texture name="MirrorTimer1Border" file="Interface\CastingBar\UI-CastingBar-Border">
                    <Size><AbsDimension x="256" y="64"/></Size>
                    <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                </Texture>
            </Layer>
            <Layer level="ARTWORK">
                <FontString name="MirrorTimer1Text" text="Souffle">
                    <Size><AbsDimension x="140" y="14"/></Size>
                    <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="2"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="MirrorTimer1TimeText" text="">
                    <Size><AbsDimension x="70" y="14"/></Size>
                    <Anchors><Anchor point="RIGHT"><Offset><AbsDimension x="-30" y="2"/></Offset></Anchor></Anchors>
                </FontString>
            </Layer>
        </Layers>
    </Frame>"#
    )
}

/// Système Bevy synchronisant la barre de respiration avec `PlayerBreathState`
pub fn sync_mirror_timer_native_system(
    mut gui_state: ResMut<GuiState>,
    breath: Res<PlayerBreathState>,
) {
    if gui_state.arena.nodes.is_empty() {
        return;
    }

    let mut modified = false;

    // Le serveur décide : pas de minuterie du souffle (forme aquatique, respiration aquatique),
    // pas de jauge. Elle reste affichée tant qu'elle se recharge à l'air.
    let should_show = breath.timer_actif && breath.current_breath_secs < breath.max_breath_secs - 0.5;

    if !should_show {
        if set_visible(&mut gui_state, "MirrorTimer1", false) {
            reload(&mut gui_state);
        }
        return;
    }

    modified |= set_visible(&mut gui_state, "MirrorTimer1", true);

    let frac = (breath.current_breath_secs / breath.max_breath_secs.max(0.1)).clamp(0.0, 1.0);
    let total_secs = breath.current_breath_secs.ceil() as u32;
    let min = total_secs / 60;
    let sec = total_secs % 60;
    let time_str = if min > 0 {
        format!("{min} min {sec:02} s")
    } else {
        format!("{sec} s")
    };

    let title_text = if breath.current_breath_secs <= 0.0 {
        "⚠️ NOYADE !"
    } else {
        "Souffle"
    };

    modified |= set_text(&mut gui_state, "MirrorTimer1Text", title_text);
    modified |= set_text(&mut gui_state, "MirrorTimer1TimeText", &time_str);

    let bar_width = (MIRROR_TIMER_TOTAL_WIDTH * frac).max(1.0);
    modified |= set_width(&mut gui_state, "MirrorTimer1Progress", bar_width);

    let color = if frac > 0.25 {
        (0.12, 0.55, 0.90, 1.0) // Bleu eau
    } else {
        (0.86, 0.20, 0.20, 1.0) // Alerte rouge
    };
    modified |= set_color(&mut gui_state, "MirrorTimer1Progress", color);

    if modified {
        reload(&mut gui_state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_gui::parse_framexml;

    #[test]
    fn test_mirror_timer_framexml_parses() {
        let xml = format!(
            r#"<Ui xmlns="http://www.blizzard.com/wow/ui/">{}</Ui>"#,
            mirror_timer_framexml()
        );
        let arena = parse_framexml(&xml);
        assert!(arena.by_name.contains_key("MirrorTimer1"));
        assert!(arena.by_name.contains_key("MirrorTimer1Progress"));
        assert!(arena.by_name.contains_key("MirrorTimer1Text"));
        assert!(arena.by_name.contains_key("MirrorTimer1TimeText"));
    }
}
