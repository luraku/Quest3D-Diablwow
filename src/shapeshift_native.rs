//! Module `shapeshift_native` (TSK-461 phase 2) : remplacement natif FrameXML
//! de la barre de postures/métamorphoses (`spell_mechanics::stance_bar_ui_system`).
//! `ShapeshiftBarFrame` est injecté dans le document unique `hud_native::HUD_FRAMEXML` ;
//! ce module synchronise les postures disponibles, l'état actif et route les clics.

use bevy::prelude::*;
use quest3d_gui::{GuiInputEvent, GuiState};

use crate::gui_widget_sync::{reload, set_color, set_texture, set_visible};
use crate::icon_cache::IconCache;
use crate::net_movement::WorldConnection;
use crate::spell_mechanics::PlayerShapeshiftState;
use crate::spell_ui::spell_info;

const MAX_STANCES: usize = 6;

fn shapeshift_button_xml(i: usize) -> String {
    let slot = i + 1;
    let x = (i as i32) * 36;
    format!(
        r#"
            <Button name="ShapeshiftButton{slot}">
                <Size><AbsDimension x="34" y="34"/></Size>
                <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="{x}" y="0"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="ShapeshiftButton{slot}Border" file="Interface\Buttons\UI-Quickslot2">
                            <Size><AbsDimension x="34" y="34"/></Size>
                            <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                        </Texture>
                        <Texture name="ShapeshiftButton{slot}Icon">
                            <Size><AbsDimension x="28" y="28"/></Size>
                            <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                        </Texture>
                    </Layer>
                </Layers>
            </Button>"#
    )
}

/// FrameXML pour la barre de postures et de métamorphoses (ShapeshiftBarFrame)
pub fn shapeshift_framexml() -> String {
    let mut buttons = String::new();
    for i in 0..MAX_STANCES {
        buttons.push_str(&shapeshift_button_xml(i));
    }

    format!(
        r#"
    <!-- 18. BARRE DE POSTURES / FORMES (ShapeshiftBarFrame, TSK-461 phase 2) -->
    <Frame name="ShapeshiftBarFrame" frameStrata="LOW" hidden="true">
        <Size><AbsDimension x="220" y="36"/></Size>
        <Anchors><Anchor point="BOTTOM"><Offset><AbsDimension x="0" y="108"/></Offset></Anchor></Anchors>
        <Frames>
{buttons}
        </Frames>
    </Frame>"#
    )
}

/// Système Bevy synchronisant les formes et gérant les clics (TSK-813).
///
/// La liste des boutons est dérivée des sorts connus (voir `formes_connues`), la forme active est
/// celle que le serveur annonce dans `UNIT_FIELD_BYTES_2` : un clic n'est qu'une demande, un
/// refus ou un retrait côté serveur remet donc le bouton dans le bon état sans rien d'autre.
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn sync_shapeshift_native_system(
    mut gui_state: ResMut<GuiState>,
    mut shapeshift: ResMut<PlayerShapeshiftState>,
    spellbook: Res<crate::spell_ui::Spellbook>,
    player_stats: Res<crate::net_entities::PlayerStats>,
    auras: Res<crate::auras::PlayerAuras>,
    world_conn: Res<WorldConnection>,
    icon_cache: Res<IconCache>,
    mut gui_events: MessageReader<GuiInputEvent>,
    mut connus: Local<Vec<u32>>,
) {
    if gui_state.arena.nodes.is_empty() {
        gui_events.clear();
        return;
    }

    // Recalcul seulement quand les sorts connus changent (une forme apprise apparaît sans
    // reconnexion).
    if *connus != spellbook.known_spells {
        *connus = spellbook.known_spells.clone();
        shapeshift.available_stances = crate::spell_mechanics::formes_connues(
            &spellbook.known_spells,
            &|sort| icon_cache.get_spell_shapeshift_form(sort),
            &|sort| icon_cache.get_spell_name(sort).map(str::to_string),
            &|sort| icon_cache.get_spell_icon_name(sort).map(|n| format!("Interface\\Icons\\{n}")),
        );
    }

    // L'état suit le serveur. Une forme inconnue du personnage compte comme « aucune » côté
    // bouton, mais le numéro est gardé tel quel pour le reste du client.
    let forme_serveur = player_stats.forme.unwrap_or(0);
    if shapeshift.active_form_id != forme_serveur {
        shapeshift.active_form_id = forme_serveur;
        shapeshift.form_name = shapeshift
            .available_stances
            .iter()
            .find(|s| s.0 == forme_serveur)
            .map(|s| s.1.clone())
            .unwrap_or_else(|| "Humanoïde".to_string());
    }

    let mut modified = false;

    if shapeshift.available_stances.is_empty() {
        gui_events.clear();
        if set_visible(&mut gui_state, "ShapeshiftBarFrame", false) {
            reload(&mut gui_state);
        }
        return;
    }

    modified |= set_visible(&mut gui_state, "ShapeshiftBarFrame", true);

    let stances = shapeshift.available_stances.clone();

    for i in 0..MAX_STANCES {
        let slot = i + 1;
        let btn_name = format!("ShapeshiftButton{slot}");
        let border_name = format!("ShapeshiftButton{slot}Border");
        let icon_name = format!("ShapeshiftButton{slot}Icon");

        if let Some((form_id, _name, icon_file, spell_id)) = stances.get(i) {
            modified |= set_visible(&mut gui_state, &btn_name, true);

            let is_active = if *form_id == 0 {
                let portees: Vec<u32> = auras.auras.iter().map(|a| a.spell_id).collect();
                crate::spell_mechanics::posture_active(*spell_id, &portees)
            } else {
                shapeshift.active_form_id == *form_id
            };
            let border_color = if is_active {
                (1.0, 0.84, 0.0, 1.0) // Or éclatant / forme active
            } else {
                (0.18, 0.22, 0.28, 1.0) // Sombre inactif
            };
            modified |= set_color(&mut gui_state, &border_name, border_color);

            let icon_file = if icon_file.is_empty() {
                let (_, ico, _, _) = spell_info(*spell_id);
                format!("Interface\\Icons\\{ico}")
            } else {
                icon_file.clone()
            };
            modified |= set_texture(&mut gui_state, &icon_name, &icon_file);
        } else {
            modified |= set_visible(&mut gui_state, &btn_name, false);
        }
    }

    // Clic sur un bouton : une demande au serveur, rien de plus.
    for ev in gui_events.read() {
        if ev.script != "OnClick" {
            continue;
        }
        for (idx, (_, _, _, spell_id)) in stances.iter().enumerate() {
            let btn_prefix = format!("ShapeshiftButton{}", idx + 1);
            if ev.widget_name == btn_prefix || ev.widget_name.starts_with(&btn_prefix) {
                crate::spell_mechanics::demander_la_forme(&world_conn, *spell_id);
                break;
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

    #[test]
    fn test_shapeshift_framexml_parses() {
        let xml = format!(
            r#"<Ui xmlns="http://www.blizzard.com/wow/ui/">{}</Ui>"#,
            shapeshift_framexml()
        );
        let arena = parse_framexml(&xml);
        assert!(arena.by_name.contains_key("ShapeshiftBarFrame"));
        assert!(arena.by_name.contains_key("ShapeshiftButton1"));
        assert!(arena.by_name.contains_key("ShapeshiftButton1Icon"));
        assert!(arena.by_name.contains_key("ShapeshiftButton6"));
    }
}
