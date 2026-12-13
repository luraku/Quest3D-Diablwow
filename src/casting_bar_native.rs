//! Module `casting_bar_native` (TSK-461 phase 2) : remplacement natif FrameXML
//! de la barre d'incantation egui (`spell_mechanics::cast_bar_ui_system`).
//! `CastingBarFrame` est injecté dans le document unique `hud_native::HUD_FRAMEXML` ;
//! ce module synchronise l'état d'incantation (nom du sort, icône, temps écoulé, progression).

use bevy::prelude::*;
use quest3d_gui::GuiState;

use crate::gui_widget_sync::{reload, set_text, set_texture, set_visible, set_width};
use crate::icon_cache::IconCache;
use crate::spell_mechanics::PlayerCastingState;
use crate::spell_ui::spell_info;

const BAR_TOTAL_WIDTH: f32 = 204.0;

/// FrameXML pour la barre d'incantation du joueur
pub fn casting_bar_framexml() -> String {
    format!(
        r#"
    <!-- 16. BARRE D'INCANTATION (CastingBarFrame, TSK-461 / TSK-467) --
         Textures officielles Blizzard 3.3.5a (UI-CastingBar-Border, UI-StatusBar). -->
    <Frame name="CastingBarFrame" frameStrata="HIGH" hidden="true">
        <Size><AbsDimension x="256" y="64"/></Size>
        <Anchors><Anchor point="BOTTOM"><Offset><AbsDimension x="0" y="80"/></Offset></Anchor></Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <Texture name="CastingBarFillBg">
                    <Size><AbsDimension x="{BAR_TOTAL_WIDTH}" y="14"/></Size>
                    <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="2"/></Offset></Anchor></Anchors>
                    <Color r="0.0" g="0.0" b="0.0" a="0.6"/>
                </Texture>
                <Texture name="CastingBarProgress" file="Interface\TargetingFrame\UI-StatusBar">
                    <Size><AbsDimension x="{BAR_TOTAL_WIDTH}" y="14"/></Size>
                    <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="26" y="2"/></Offset></Anchor></Anchors>
                    <Color r="1.0" g="0.7" b="0.0" a="1.0"/>
                </Texture>
                <Texture name="CastingBarIconBorder" file="Interface\Buttons\UI-Quickslot2">
                    <Size><AbsDimension x="26" y="26"/></Size>
                    <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="-4" y="2"/></Offset></Anchor></Anchors>
                </Texture>
                <Texture name="CastingBarIcon">
                    <Size><AbsDimension x="22" y="22"/></Size>
                    <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="-2" y="2"/></Offset></Anchor></Anchors>
                </Texture>
            </Layer>
            <Layer level="BORDER">
                <Texture name="CastingBarBorder" file="Interface\CastingBar\UI-CastingBar-Border">
                    <Size><AbsDimension x="256" y="64"/></Size>
                    <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                </Texture>
            </Layer>
            <Layer level="ARTWORK">
                <FontString name="CastingBarText" text="">
                    <Size><AbsDimension x="140" y="14"/></Size>
                    <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="2"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="CastingBarTimeText" text="">
                    <Size><AbsDimension x="70" y="14"/></Size>
                    <Anchors><Anchor point="RIGHT"><Offset><AbsDimension x="-30" y="2"/></Offset></Anchor></Anchors>
                </FontString>
            </Layer>
        </Layers>
    </Frame>"#
    )
}

/// Système Bevy synchronisant la barre d'incantation avec l'état `PlayerCastingState`
pub fn sync_casting_bar_native_system(
    mut gui_state: ResMut<GuiState>,
    casting: Res<PlayerCastingState>,
    icon_cache: Res<IconCache>,
) {
    if gui_state.arena.nodes.is_empty() {
        return;
    }

    let mut modified = false;

    if !casting.is_casting {
        if set_visible(&mut gui_state, "CastingBarFrame", false) {
            reload(&mut gui_state);
        }
        return;
    }

    modified |= set_visible(&mut gui_state, "CastingBarFrame", true);
    modified |= set_text(&mut gui_state, "CastingBarText", &casting.spell_name);

    let time_str = format!("{:.1}s / {:.1}s", casting.elapsed, casting.cast_time);
    modified |= set_text(&mut gui_state, "CastingBarTimeText", &time_str);

    let progress = (casting.elapsed / casting.cast_time.max(0.01)).clamp(0.0, 1.0);
    let bar_width = (BAR_TOTAL_WIDTH * progress).max(1.0);
    modified |= set_width(&mut gui_state, "CastingBarProgress", bar_width);

    // Icône du sort
    let icon_file = icon_cache
        .get_spell_icon_name(casting.spell_id)
        .map(|s| format!("Interface\\Icons\\{s}"))
        .unwrap_or_else(|| {
            let (_, ico, _, _) = spell_info(casting.spell_id);
            format!("Interface\\Icons\\{ico}")
        });
    modified |= set_texture(&mut gui_state, "CastingBarIcon", &icon_file);

    if modified {
        reload(&mut gui_state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_gui::parse_framexml;

    #[test]
    fn test_casting_bar_framexml_parses() {
        let xml = format!(
            r#"<Ui xmlns="http://www.blizzard.com/wow/ui/">{}</Ui>"#,
            casting_bar_framexml()
        );
        let arena = parse_framexml(&xml);
        assert!(arena.by_name.contains_key("CastingBarFrame"));
        assert!(arena.by_name.contains_key("CastingBarProgress"));
        assert!(arena.by_name.contains_key("CastingBarText"));
        assert!(arena.by_name.contains_key("CastingBarTimeText"));
        assert!(arena.by_name.contains_key("CastingBarIcon"));
    }
}
