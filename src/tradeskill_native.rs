//! Module `tradeskill_native` (TSK-461 phase 1) : remplacement natif FrameXML
//! de la fenêtre Métiers/Artisanat egui (`professions_ui::professions_ui_system`).
//! `TradeSkillFrame` est injecté dans `hud_native::HUD_FRAMEXML` ; ce module
//! synchronise les recettes connues, les composants et route les demandes de craft.

use bevy::prelude::*;
use quest3d_gui::{GuiInputEvent, GuiState};
use quest3d_net::world::WorldCommand;

use crate::gui_widget_sync::{reload, set_color, set_text, set_texture, set_visible};
use crate::icon_cache::IconCache;
use crate::keybindings::{action_just_pressed, Action, KeyBindings};
use crate::net_movement::WorldConnection;
use crate::professions_ui::{ProfessionType, ProfessionsWindowState};

const RECIPE_SLOTS: usize = 7;
const REAGENT_SLOTS: usize = 4;

fn recipe_slot_xml(i: usize) -> String {
    let y = -4 - (i as i32) * 28;
    format!(
        r#"
                <Button name="TradeSkillRecipeSlot{i}">
                    <Size><AbsDimension x="160" y="26"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="{y}"/></Offset></Anchor></Anchors>
                    <Layers>
                        <Layer level="BACKGROUND">
                            <Texture name="TradeSkillRecipeSlot{i}Border" file="Interface\Buttons\UI-Quickslot2">
                                <Size><AbsDimension x="26" y="26"/></Size>
                                <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                            </Texture>
                            <Texture name="TradeSkillRecipeSlot{i}Icon">
                                <Size><AbsDimension x="22" y="22"/></Size>
                                <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="2" y="0"/></Offset></Anchor></Anchors>
                            </Texture>
                        </Layer>
                        <Layer level="ARTWORK">
                            <FontString name="TradeSkillRecipeSlot{i}Name" text="">
                                <Size><AbsDimension x="130" y="20"/></Size>
                                <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="28" y="0"/></Offset></Anchor></Anchors>
                            </FontString>
                        </Layer>
                    </Layers>
                </Button>"#
    )
}

fn reagent_slot_xml(i: usize) -> String {
    let y = -4 - (i as i32) * 26;
    format!(
        r#"
                <Frame name="TradeSkillReagentSlot{i}">
                    <Size><AbsDimension x="160" y="24"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="{y}"/></Offset></Anchor></Anchors>
                    <Layers>
                        <Layer level="BACKGROUND">
                            <Texture name="TradeSkillReagentSlot{i}Border" file="Interface\Buttons\UI-Quickslot2">
                                <Size><AbsDimension x="24" y="24"/></Size>
                                <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                            </Texture>
                            <Texture name="TradeSkillReagentSlot{i}Icon">
                                <Size><AbsDimension x="20" y="20"/></Size>
                                <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="2" y="0"/></Offset></Anchor></Anchors>
                            </Texture>
                        </Layer>
                        <Layer level="ARTWORK">
                            <FontString name="TradeSkillReagentSlot{i}Text" text="">
                                <Size><AbsDimension x="132" y="18"/></Size>
                                <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="26" y="0"/></Offset></Anchor></Anchors>
                            </FontString>
                        </Layer>
                    </Layers>
                </Frame>"#
    )
}

pub fn tradeskill_framexml() -> String {
    let mut recipes_xml = String::new();
    for i in 0..RECIPE_SLOTS {
        recipes_xml.push_str(&recipe_slot_xml(i));
    }
    let mut reagents_xml = String::new();
    for i in 0..REAGENT_SLOTS {
        reagents_xml.push_str(&reagent_slot_xml(i));
    }

    format!(
        r#"
    <!-- 14. ARTISANAT & METIERS (TradeSkillFrame, TSK-461 / TSK-467) --
         Textures officielles Blizzard 3.3.5a 4 quadrants (384x512). -->
    <Frame name="TradeSkillFrame" frameStrata="DIALOG" hidden="true" movable="true">
        <Size><AbsDimension x="384" y="512"/></Size>
        <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="140" y="-200"/></Offset></Anchor></Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <Texture name="TradeSkillFrameTopLeft" file="Interface\TradeSkillFrame\UI-TradeSkill-TopLeft">
                    <Size><AbsDimension x="256" y="256"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                </Texture>
                <Texture name="TradeSkillFrameTopRight" file="Interface\TradeSkillFrame\UI-TradeSkill-TopRight">
                    <Size><AbsDimension x="128" y="256"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="256" y="0"/></Offset></Anchor></Anchors>
                </Texture>
                <Texture name="TradeSkillFrameBotLeft" file="Interface\TradeSkillFrame\UI-TradeSkill-BotLeft">
                    <Size><AbsDimension x="256" y="256"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="-256"/></Offset></Anchor></Anchors>
                </Texture>
                <Texture name="TradeSkillFrameBotRight" file="Interface\TradeSkillFrame\UI-TradeSkill-BotRight">
                    <Size><AbsDimension x="128" y="256"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="256" y="-256"/></Offset></Anchor></Anchors>
                </Texture>
            </Layer>
            <Layer level="ARTWORK">
                <FontString name="TradeSkillFrameTitle" text="Métiers">
                    <Size><AbsDimension x="250" y="16"/></Size>
                    <Anchors><Anchor point="TOP"><Offset><AbsDimension x="-6" y="-18"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="TradeSkillFrameSkillLevel" text="Compétence : 1 / 300">
                    <Size><AbsDimension x="200" y="16"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="24" y="-52"/></Offset></Anchor></Anchors>
                </FontString>
            </Layer>
        </Layers>
        <Frames>
            <Button name="TradeSkillFrameCloseButton">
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
            <Button name="TradeSkillNextProfessionButton">
                <Size><AbsDimension x="180" y="24"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="24" y="-76"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="180" y="24"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="TradeSkillNextProfessionButtonText" text="Changer de métier ▶"/></Layer>
                </Layers>
            </Button>
            <Frame name="TradeSkillRecipePanel">
                <Size><AbsDimension x="165" y="340"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="24" y="-110"/></Offset></Anchor></Anchors>
                <Frames>
{recipes_xml}
                </Frames>
            </Frame>
            <Frame name="TradeSkillDetailPanel">
                <Size><AbsDimension x="165" y="340"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="195" y="-110"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="TradeSkillDetailProductBorder" file="Interface\Buttons\UI-Quickslot2">
                            <Size><AbsDimension x="32" y="32"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                        </Texture>
                        <Texture name="TradeSkillDetailProductIcon">
                            <Size><AbsDimension x="26" y="26"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="3" y="-3"/></Offset></Anchor></Anchors>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK">
                        <FontString name="TradeSkillDetailProductName" text="Sélectionnez une recette">
                            <Size><AbsDimension x="125" y="28"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="36" y="0"/></Offset></Anchor></Anchors>
                        </FontString>
                        <FontString name="TradeSkillDetailReagentsHeader" text="Ingrédients requis :">
                            <Size><AbsDimension x="160" y="16"/></Size>
                            <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="-40"/></Offset></Anchor></Anchors>
                        </FontString>
                    </Layer>
                </Layers>
                <Frames>
                    <Frame name="TradeSkillReagentsList">
                        <Size><AbsDimension x="165" y="180"/></Size>
                        <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="-62"/></Offset></Anchor></Anchors>
                        <Frames>
{reagents_xml}
                        </Frames>
                    </Frame>
                    <Button name="TradeSkillCreateButton">
                        <Size><AbsDimension x="150" y="26"/></Size>
                        <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="0" y="4"/></Offset></Anchor></Anchors>
                        <Layers>
                            <Layer level="BACKGROUND">
                                <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                                    <Size><AbsDimension x="150" y="26"/></Size>
                                    <Anchors><Anchor point="CENTER"/></Anchors>
                                <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                            </Texture>
                            </Layer>
                            <Layer level="ARTWORK"><FontString name="TradeSkillCreateButtonText" text="Fabriquer"/></Layer>
                        </Layers>
                    </Button>
                </Frames>
            </Frame>
        </Frames>
    </Frame>
"#
    )
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn tradeskill_native_ui_system(
    mut gui_state: ResMut<GuiState>,
    mut state: ResMut<ProfessionsWindowState>,
    skills: Option<Res<crate::skills::PlayerSkills>>,
    keybindings: Res<KeyBindings>,
    keyboard: Res<ButtonInput<KeyCode>>,
    world_conn: Res<WorldConnection>,
    icon_cache: ResMut<IconCache>,
    mut gui_events: MessageReader<GuiInputEvent>,
    // TSK-928 : ne tourne qu'en famille `TradeSkill` native (`famille_native`, main.rs).
) {
    if !gui_state.arena.by_name.contains_key("TradeSkillFrame") {
        gui_events.clear();
        return;
    }

    if action_just_pressed(&keybindings, &keyboard, Action::ToggleProfessionsMenu) {
        state.open = !state.open;
    }

    if !state.open {
        gui_events.clear();
        let modified = set_visible(&mut gui_state, "TradeSkillFrame", false);
        if modified {
            reload(&mut gui_state);
        }
        return;
    }

    let professions = [
        ProfessionType::Blacksmithing,
        ProfessionType::Leatherworking,
        ProfessionType::Alchemy,
        ProfessionType::Mining,
        ProfessionType::Tailoring,
        ProfessionType::Engineering,
        ProfessionType::Enchanting,
        ProfessionType::Cooking,
        ProfessionType::FirstAid,
    ];

    let mut close_requested = false;
    let mut next_prof_requested = false;
    let mut clicked_recipe_slot: Option<usize> = None;
    let mut create_requested = false;

    for ev in gui_events.read() {
        if ev.script != "OnClick" {
            continue;
        }
        match ev.widget_name.as_str() {
            "TradeSkillFrameCloseButton" => close_requested = true,
            "TradeSkillNextProfessionButton" => next_prof_requested = true,
            "TradeSkillCreateButton" => create_requested = true,
            w if w.starts_with("TradeSkillRecipeSlot") => {
                if let Ok(idx) = w.trim_start_matches("TradeSkillRecipeSlot").parse::<usize>() {
                    clicked_recipe_slot = Some(idx);
                }
            }
            _ => {}
        }
    }

    if close_requested {
        state.open = false;
        set_visible(&mut gui_state, "TradeSkillFrame", false);
        reload(&mut gui_state);
        return;
    }

    if next_prof_requested {
        let curr_idx = professions.iter().position(|&p| p == state.active_profession).unwrap_or(0);
        let next_idx = (curr_idx + 1) % professions.len();
        state.active_profession = professions[next_idx];
        state.selected_recipe_id = professions[next_idx].recipes().first().map(|r| r.spell_id);
    }

    let active_prof = state.active_profession;
    let recipes = active_prof.recipes();

    if let Some(slot_idx) = clicked_recipe_slot {
        if let Some(recipe) = recipes.get(slot_idx) {
            state.selected_recipe_id = Some(recipe.spell_id);
        }
    }

    let selected_recipe = recipes
        .iter()
        .find(|r| Some(r.spell_id) == state.selected_recipe_id)
        .or_else(|| recipes.first());

    if create_requested {
        if let Some(recipe) = selected_recipe {
            if let Ok(guard) = world_conn.handle.lock() {
                if let Some(handle) = guard.as_ref() {
                    let _ = handle.commands_tx.send(WorldCommand::CastSpell {
                        spell_id: recipe.spell_id,
                        target_guid: 0,
                    });
                    info!("TSK-461: Envoi CMSG_CAST_SPELL pour recette '{}' (spell #{})", recipe.name, recipe.spell_id);
                }
            }
        }
    }

    let mut modified = false;
    modified |= set_visible(&mut gui_state, "TradeSkillFrame", true);

    // Titre et niveau de compétence
    let prof_name = active_prof.name();
    let skill_val = skills
        .as_ref()
        .and_then(|s| s.skills.get(&active_prof.skill_id()).map(|s| s.current_value))
        .unwrap_or(225);
    let skill_max = skills
        .as_ref()
        .and_then(|s| s.skills.get(&active_prof.skill_id()).map(|s| s.max_value))
        .unwrap_or(300);

    let title_str = format!("Artisanat — {prof_name}");
    modified |= set_text(
        &mut gui_state,
        "TradeSkillFrameTitle",
        &title_str,
    );
    let skill_str = format!("Niveau : {skill_val} / {skill_max}");
    modified |= set_text(
        &mut gui_state,
        "TradeSkillFrameSkillLevel",
        &skill_str,
    );

    // Liste des recettes
    for i in 0..RECIPE_SLOTS {
        let slot_btn = format!("TradeSkillRecipeSlot{i}");
        let slot_border = format!("TradeSkillRecipeSlot{i}Border");
        let slot_icon = format!("TradeSkillRecipeSlot{i}Icon");
        let slot_name = format!("TradeSkillRecipeSlot{i}Name");

        if let Some(recipe) = recipes.get(i) {
            modified |= set_visible(&mut gui_state, &slot_btn, true);
            modified |= set_text(&mut gui_state, &slot_name, recipe.name);

            let is_selected = Some(recipe.spell_id) == state.selected_recipe_id;
            let border_color = if is_selected {
                (0.8, 0.65, 0.1, 1.0)
            } else {
                (0.08, 0.10, 0.13, 1.0)
            };
            modified |= set_color(&mut gui_state, &slot_border, border_color);

            let icon_name = icon_cache
                .get_spell_icon_name(recipe.spell_id)
                .unwrap_or("Trade_BlackSmithing");
            let icon_path = format!("Interface\\Icons\\{icon_name}");
            modified |= set_texture(&mut gui_state, &slot_icon, &icon_path);
        } else {
            modified |= set_visible(&mut gui_state, &slot_btn, false);
        }
    }

    // Détail de la recette sélectionnée
    if let Some(recipe) = selected_recipe {
        modified |= set_text(&mut gui_state, "TradeSkillDetailProductName", recipe.name);
        let icon_name = icon_cache
            .get_spell_icon_name(recipe.spell_id)
            .unwrap_or("Trade_BlackSmithing");
        let icon_path = format!("Interface\\Icons\\{icon_name}");
        modified |= set_texture(&mut gui_state, "TradeSkillDetailProductIcon", &icon_path);

        for j in 0..REAGENT_SLOTS {
            let reagent_slot = format!("TradeSkillReagentSlot{j}");
            let reagent_icon = format!("TradeSkillReagentSlot{j}Icon");
            let reagent_text = format!("TradeSkillReagentSlot{j}Text");

            if let Some(&(item_entry, count, fallback_name)) = recipe.reagents.get(j) {
                modified |= set_visible(&mut gui_state, &reagent_slot, true);
                let reagent_text_str = format!("{fallback_name} x{count}");
                modified |= set_text(&mut gui_state, &reagent_text, &reagent_text_str);
                let reagent_icon_name = icon_cache
                    .get_item_icon_name(item_entry)
                    .unwrap_or("INV_Misc_Herb_01");
                let reagent_icon_path = format!("Interface\\Icons\\{reagent_icon_name}");
                modified |= set_texture(&mut gui_state, &reagent_icon, &reagent_icon_path);
            } else {
                modified |= set_visible(&mut gui_state, &reagent_slot, false);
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

    #[test]
    fn test_tradeskill_framexml_parses() {
        let xml = tradeskill_framexml();
        let wrapped = format!("<Ui>{xml}</Ui>");
        let arena = quest3d_gui::parse_framexml(&wrapped);
        assert!(arena.by_name.contains_key("TradeSkillFrame"));
        assert!(arena.by_name.contains_key("TradeSkillFrameCloseButton"));
        assert!(arena.by_name.contains_key("TradeSkillRecipeSlot0"));
    }

    /// TSK-676 : une frappe de la touche des metiers ouvre la fenetre.
    ///
    /// `professions_ui::professions_toggle_system`, reste de la fenetre egui,
    /// inversait `open` sur la meme touche dans la meme image : les deux
    /// inversions s'annulaient et la fenetre ne s'ouvrait jamais. Ce test monte
    /// ce que `main.rs` monte ; il echouait avec les deux systemes.
    #[test]
    fn la_touche_des_metiers_ouvre_la_fenetre() {
        let mut app = App::new();
        let xml = format!("<Ui>{}</Ui>", tradeskill_framexml());
        let mut gui_state = GuiState::default();
        gui_state.load(
            quest3d_gui::parse_framexml(&xml),
            quest3d_gui::Rect { x: 0.0, y: 0.0, w: 1920.0, h: 1080.0 },
        );
        let bindings = KeyBindings::default();
        let touche = bindings.key_for(Action::ToggleProfessionsMenu).expect("touche liee");
        app.insert_resource(gui_state)
            .insert_resource(bindings)
            .insert_resource(ButtonInput::<KeyCode>::default())
            .insert_resource(WorldConnection { handle: std::sync::Mutex::new(None) })
            .init_resource::<IconCache>()
            .init_resource::<ProfessionsWindowState>()
            .add_message::<GuiInputEvent>()
            .add_systems(
                Update,
                tradeskill_native_ui_system,
            );

        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(touche);
        app.update();

        assert!(
            app.world().resource::<ProfessionsWindowState>().open,
            "une frappe de {touche:?} doit ouvrir la fenetre des metiers"
        );
        let gui = app.world().resource::<GuiState>();
        let idx = *gui.arena.by_name.get("TradeSkillFrame").unwrap();
        assert!(gui.arena.is_visible(idx), "la fenetre doit etre visible dans l'arene");
    }
}
