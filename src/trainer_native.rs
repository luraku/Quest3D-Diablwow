//! Module `trainer_native` (TSK-461 / TSK-703) : remplacement natif FrameXML
//! de la fenêtre d'entraîneur PNJ (`ClassTrainerFrame`).
//! Ce module synchronise les sorts proposés par le PNJ, affiche les icônes BLP réelles
//! depuis DBC, gère la surbrillance de sélection et route les achats de compétences.

use bevy::prelude::*;
use quest3d_gui::{GuiInputEvent, GuiState};
use quest3d_net::world::WorldCommand;

use crate::gui_widget_sync::{reload, set_color, set_text, set_texture, set_visible};
use crate::icon_cache::IconCache;
use crate::net_movement::WorldConnection;
use crate::spell_ui::{spell_info, TrainerWindowState};

/// Lignes visibles ; la liste complete defile a la molette (TSK-797).
const TRAINER_SLOTS: usize = 7;

/// TSK-1176 : un sort appris (`SMSG_LEARNED_SPELL`) sort de la liste ouverte, comme les sorts deja
/// connus a la reception (etat 2, cache par le filtre par defaut du client).
pub fn retirer_le_sort_appris(etat: &mut TrainerWindowState, sort: u32) {
    if let Some(liste) = etat.data.as_mut() {
        liste.spells.retain(|s| s.spell_id != sort);
    }
}

fn format_money(copper: u32) -> String {
    let po = copper / 10000;
    let pa = (copper % 10000) / 100;
    let pc = copper % 100;
    if po > 0 {
        format!("{po} po {pa} pa")
    } else if pa > 0 {
        format!("{pa} pa {pc} pc")
    } else {
        format!("{pc} pc")
    }
}

fn trainer_slot_xml(i: usize) -> String {
    let y = -4 - (i as i32) * 44;
    format!(
        r#"
                <Button name="TrainerSpellSlot{i}">
                    <Size><AbsDimension x="330" y="40"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="{y}"/></Offset></Anchor></Anchors>
                    <Layers>
                        <Layer level="BACKGROUND">
                            <Texture name="TrainerSpellSlot{i}Highlight" file="Interface\QuestFrame\UI-QuestLogTitleHighlight" alphaMode="ADD" hidden="true">
                                <Size><AbsDimension x="284" y="38"/></Size>
                                <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="42" y="0"/></Offset></Anchor></Anchors>
                            </Texture>
                        </Layer>
                        <Layer level="BORDER">
                            <Texture name="TrainerSpellSlot{i}Border" file="Interface\Buttons\UI-Quickslot2">
                                <Size><AbsDimension x="38" y="38"/></Size>
                                <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="2" y="0"/></Offset></Anchor></Anchors>
                            </Texture>
                        </Layer>
                        <Layer level="ARTWORK">
                            <Texture name="TrainerSpellSlot{i}Icon">
                                <Size><AbsDimension x="32" y="32"/></Size>
                                <Anchors><Anchor point="LEFT"><Offset><AbsDimension x="5" y="0"/></Offset></Anchor></Anchors>
                            </Texture>
                            <FontString name="TrainerSpellSlot{i}Name" text="">
                                <Size><AbsDimension x="180" y="20"/></Size>
                                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="44" y="-2"/></Offset></Anchor></Anchors>
                            </FontString>
                            <FontString name="TrainerSpellSlot{i}Req" text="">
                                <Size><AbsDimension x="140" y="16"/></Size>
                                <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="44" y="2"/></Offset></Anchor></Anchors>
                            </FontString>
                            <FontString name="TrainerSpellSlot{i}Cost" text="">
                                <Size><AbsDimension x="96" y="20"/></Size>
                                <Anchors><Anchor point="RIGHT"><Offset><AbsDimension x="-6" y="0"/></Offset></Anchor></Anchors>
                            </FontString>
                        </Layer>
                    </Layers>
                </Button>"#
    )
}

pub fn trainer_framexml() -> String {
    let mut slots_xml = String::new();
    for i in 0..TRAINER_SLOTS {
        slots_xml.push_str(&trainer_slot_xml(i));
    }

    format!(
        r#"
    <!-- 15. ENTRAINEUR DE CLASSE & METIERS (ClassTrainerFrame, TSK-461 / TSK-467 / TSK-703) --
         Textures officielles Blizzard 3.3.5a 4 quadrants (384x512). -->
    <Frame name="ClassTrainerFrame" frameStrata="DIALOG" hidden="true" movable="true">
        <Size><AbsDimension x="384" y="512"/></Size>
        <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="80" y="-120"/></Offset></Anchor></Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <Texture name="ClassTrainerFrameTopLeft" file="Interface\ClassTrainerFrame\UI-ClassTrainer-TopLeft">
                    <Size><AbsDimension x="256" y="256"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                </Texture>
                <Texture name="ClassTrainerFrameTopRight" file="Interface\ClassTrainerFrame\UI-ClassTrainer-TopRight">
                    <Size><AbsDimension x="128" y="256"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="256" y="0"/></Offset></Anchor></Anchors>
                </Texture>
                <Texture name="ClassTrainerFrameBotLeft" file="Interface\ClassTrainerFrame\UI-ClassTrainer-BotLeft">
                    <Size><AbsDimension x="256" y="256"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="-256"/></Offset></Anchor></Anchors>
                </Texture>
                <Texture name="ClassTrainerFrameBotRight" file="Interface\ClassTrainerFrame\UI-ClassTrainer-BotRight">
                    <Size><AbsDimension x="128" y="256"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="256" y="-256"/></Offset></Anchor></Anchors>
                </Texture>
            </Layer>
            <Layer level="ARTWORK">
                <FontString name="ClassTrainerFrameTitle" text="Entraîneur">
                    <Size><AbsDimension x="250" y="16"/></Size>
                    <Anchors><Anchor point="TOP"><Offset><AbsDimension x="-6" y="-18"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="ClassTrainerFrameGreeting" text="Salutations. Que souhaitez-vous apprendre ?">
                    <Size><AbsDimension x="330" y="16"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="24" y="-52"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="ClassTrainerFrameScrollInfo" text="">
                    <Size><AbsDimension x="120" y="16"/></Size>
                    <Anchors><Anchor point="BOTTOMRIGHT"><Offset><AbsDimension x="-40" y="110"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="ClassTrainerFrameMoneyText" text="">
                    <Size><AbsDimension x="180" y="16"/></Size>
                    <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="36" y="86"/></Offset></Anchor></Anchors>
                </FontString>
            </Layer>
        </Layers>
        <Frames>
            <Button name="ClassTrainerFrameCloseButton">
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
            <Frame name="ClassTrainerSpellListPanel">
                <Size><AbsDimension x="335" y="340"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="24" y="-80"/></Offset></Anchor></Anchors>
                <Frames>
{slots_xml}
                </Frames>
            </Frame>
            <Button name="ClassTrainerFrameTrainButton">
                <Size><AbsDimension x="110" y="22"/></Size>
                <Anchors><Anchor point="BOTTOMRIGHT"><Offset><AbsDimension x="-38" y="84"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture name="ClassTrainerFrameTrainButtonTexture" file="Interface\Buttons\UI-Panel-Button-Disabled" sliceBorder="8">
                            <Size><AbsDimension x="110" y="22"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                            <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                        </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="ClassTrainerFrameTrainButtonText" text="Apprendre"/></Layer>
                </Layers>
            </Button>
        </Frames>
    </Frame>
"#
    )
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn trainer_native_ui_system(
    mut gui_state: ResMut<GuiState>,
    mut state: ResMut<TrainerWindowState>,
    player_stats: Option<Res<crate::net_entities::PlayerStats>>,
    world_conn: Res<WorldConnection>,
    icon_cache: ResMut<IconCache>,
    mut gui_events: MessageReader<GuiInputEvent>,
    mut selected_spell_slot: Local<Option<usize>>,
    mut molette: MessageReader<bevy::input::mouse::MouseWheel>,
    windows: Query<&Window>,
    mut decalage: Local<usize>,
    moitie: crate::souris_du_joueur_1::MoitieDuJoueur1,
) {
    if !gui_state.arena.by_name.contains_key("ClassTrainerFrame") {
        molette.clear();
        gui_events.clear();
        return;
    }

    if !state.open {
        gui_events.clear();
        molette.clear();
        *selected_spell_slot = None;
        *decalage = 0;
        let modified = set_visible(&mut gui_state, "ClassTrainerFrame", false);
        if modified {
            reload(&mut gui_state);
        }
        return;
    }

    let Some(ref data) = state.data else {
        gui_events.clear();
        molette.clear();
        return;
    };

    // TSK-797 : la molette fait defiler la liste quand le curseur est sur la
    // fenetre. Sans cela, au-dela de six sorts la suite de la liste n'etait
    // jamais affichee, ni atteignable.
    let crans: f32 = molette.read().map(|ev| ev.y).sum();
    if crans != 0.0 {
        let sur_la_fenetre = windows
            .single()
            .ok()
            // TSK-991 : en ecran partage, rapporte a la moitie du joueur 1 (rien depuis la moitie droite).
            .and_then(|w| crate::souris_du_joueur_1::point_d_interface(w, &moitie))
            .zip(gui_state.arena.by_name.get("ClassTrainerFrame").copied())
            .and_then(|(p, idx)| gui_state.rects.get(&idx).map(|r| p.x >= r.x && p.x <= r.x + r.w && p.y >= r.y && p.y <= r.y + r.h))
            .unwrap_or(false);
        if sur_la_fenetre {
            let max = data.spells.len().saturating_sub(TRAINER_SLOTS);
            *decalage = if crans > 0.0 { decalage.saturating_sub(1) } else { (*decalage + 1).min(max) };
        }
    }
    *decalage = (*decalage).min(data.spells.len().saturating_sub(TRAINER_SLOTS));

    let mut close_requested = false;
    let mut clicked_slot: Option<usize> = None;
    let mut train_requested = false;

    for ev in gui_events.read() {
        if ev.script != "OnClick" {
            continue;
        }
        match ev.widget_name.as_str() {
            "ClassTrainerFrameCloseButton" => close_requested = true,
            "ClassTrainerFrameTrainButton" => train_requested = true,
            w if w.starts_with("TrainerSpellSlot") => {
                let suffix = w.trim_start_matches("TrainerSpellSlot");
                let digit_str: String = suffix.chars().take_while(|c| c.is_ascii_digit()).collect();
                if let Ok(idx) = digit_str.parse::<usize>() {
                    clicked_slot = Some(idx + *decalage);
                }
            }
            _ => {}
        }
    }

    if close_requested {
        state.open = false;
        *selected_spell_slot = None;
        set_visible(&mut gui_state, "ClassTrainerFrame", false);
        reload(&mut gui_state);
        return;
    }

    if let Some(idx) = clicked_slot {
        if idx < data.spells.len() {
            *selected_spell_slot = Some(idx);
        }
    }

    let player_money = player_stats.as_ref().and_then(|s| s.coinage).unwrap_or(0);
    let player_level = player_stats.as_ref().and_then(|s| s.level).unwrap_or(1);

    let selected_spell = selected_spell_slot.and_then(|idx| data.spells.get(idx));
    // Etat du serveur : 0 disponible, 1 indisponible (sort prealable ou competence manquant).
    let can_train = selected_spell.is_some_and(|s| s.usable_state == 0 && player_level >= s.req_level && player_money >= s.cost_copper);

    if train_requested {
        if let Some(spell) = selected_spell {
            if can_train {
                if let Ok(guard) = world_conn.handle.lock() {
                    if let Some(handle) = guard.as_ref() {
                        let _ = handle.commands_tx.send(WorldCommand::TrainerBuySpell {
                            trainer_guid: data.trainer_guid,
                            spell_id: spell.spell_id,
                        });
                        info!("TSK-703: Envoi TrainerBuySpell (trainer #{}, spell #{})", data.trainer_guid, spell.spell_id);
                    }
                }
            } else {
                warn!("TSK-703: Impossible d'apprendre le sort #{} (lvl requis {}, joueur {}, coût {} pc, argent {})",
                    spell.spell_id, spell.req_level, player_level, spell.cost_copper, player_money);
            }
        }
    }

    let mut modified = false;
    modified |= set_visible(&mut gui_state, "ClassTrainerFrame", true);

    // Salutations
    let greeting = if data.greeting.is_empty() {
        "Salutations. Que souhaitez-vous apprendre ?".to_string()
    } else {
        data.greeting.clone()
    };
    modified |= set_text(&mut gui_state, "ClassTrainerFrameGreeting", &greeting);

    // Argent du joueur
    let money_str = format_money(player_money);
    modified |= set_text(&mut gui_state, "ClassTrainerFrameMoneyText", &money_str);

    // État du bouton Apprendre
    let btn_tex = if can_train {
        "Interface\\Buttons\\UI-Panel-Button-Up"
    } else {
        "Interface\\Buttons\\UI-Panel-Button-Disabled"
    };
    modified |= set_texture(&mut gui_state, "ClassTrainerFrameTrainButtonTexture", btn_tex);
    let btn_color = if can_train {
        (1.0, 0.82, 0.0, 1.0)
    } else {
        (0.5, 0.5, 0.5, 1.0)
    };
    modified |= set_color(&mut gui_state, "ClassTrainerFrameTrainButtonText", btn_color);

    let total = data.spells.len();
    let info = if total > TRAINER_SLOTS {
        format!("{}-{} / {}", *decalage + 1, (*decalage + TRAINER_SLOTS).min(total), total)
    } else {
        String::new()
    };
    modified |= set_text(&mut gui_state, "ClassTrainerFrameScrollInfo", &info);

    // Liste des sorts
    for i in 0..TRAINER_SLOTS {
        let slot_btn = format!("TrainerSpellSlot{i}");
        let slot_highlight = format!("TrainerSpellSlot{i}Highlight");
        let slot_border = format!("TrainerSpellSlot{i}Border");
        let slot_icon = format!("TrainerSpellSlot{i}Icon");
        let slot_name = format!("TrainerSpellSlot{i}Name");
        let slot_req = format!("TrainerSpellSlot{i}Req");
        let slot_cost = format!("TrainerSpellSlot{i}Cost");

        if let Some(spell) = data.spells.get(i + *decalage) {
            modified |= set_visible(&mut gui_state, &slot_btn, true);

            let (fallback_name, _, _, _) = spell_info(spell.spell_id);
            let name = icon_cache
                .get_spell_name(spell.spell_id)
                .unwrap_or(fallback_name)
                .to_string();
            modified |= set_text(&mut gui_state, &slot_name, &name);

            let req_color = if spell.usable_state == 0 && player_level >= spell.req_level {
                (0.2, 0.8, 0.2, 1.0)
            } else {
                (0.9, 0.2, 0.2, 1.0)
            };
            let req_str = format!("Niveau requis : {}", spell.req_level);
            modified |= set_text(&mut gui_state, &slot_req, &req_str);
            modified |= set_color(&mut gui_state, &slot_req, req_color);

            let cost_color = if player_money >= spell.cost_copper {
                (1.0, 1.0, 1.0, 1.0)
            } else {
                (0.9, 0.2, 0.2, 1.0)
            };
            let cost_str = format_money(spell.cost_copper);
            modified |= set_text(&mut gui_state, &slot_cost, &cost_str);
            modified |= set_color(&mut gui_state, &slot_cost, cost_color);

            let is_selected = *selected_spell_slot == Some(i + *decalage);
            modified |= set_visible(&mut gui_state, &slot_highlight, is_selected);

            let border_color = if is_selected {
                (1.0, 0.82, 0.0, 1.0)
            } else {
                (0.3, 0.3, 0.3, 1.0)
            };
            modified |= set_color(&mut gui_state, &slot_border, border_color);

            // Icône réelle depuis DBC
            let icon_path = if let Some(icon_name) = icon_cache.get_spell_icon_name(spell.spell_id) {
                format!("Interface\\Icons\\{icon_name}")
            } else {
                let (_, fallback_icon, _, _) = spell_info(spell.spell_id);
                format!("Interface\\Icons\\{fallback_icon}")
            };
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
    fn test_trainer_framexml_parses() {
        let xml = trainer_framexml();
        let wrapped = format!("<Ui>{xml}</Ui>");
        let arena = quest3d_gui::parse_framexml(&wrapped);
        assert!(arena.by_name.contains_key("ClassTrainerFrame"));
        assert!(arena.by_name.contains_key("ClassTrainerFrameCloseButton"));
        assert!(arena.by_name.contains_key("ClassTrainerFrameMoneyText"));
        assert!(arena.by_name.contains_key("ClassTrainerFrameTrainButton"));
        assert!(arena.by_name.contains_key("TrainerSpellSlot0"));
        assert!(arena.by_name.contains_key("TrainerSpellSlot0Highlight"));
        assert!(arena.by_name.contains_key("TrainerSpellSlot0Icon"));

        let hl_idx = arena.by_name["TrainerSpellSlot0Highlight"];
        let icon_idx = arena.by_name["TrainerSpellSlot0Icon"];
        let border_idx = arena.by_name["TrainerSpellSlot0Border"];

        // TSK-704 : Vérification de la séparation géométrique et des calques
        assert_eq!(arena.nodes[hl_idx].draw_layer, 0, "Highlight en calque BACKGROUND");
        assert_eq!(arena.nodes[border_idx].draw_layer, 1, "Border en calque BORDER");
        assert_eq!(arena.nodes[icon_idx].draw_layer, 2, "Icon en calque ARTWORK");

        // L'ancre du highlight commence à x=42 (à droite de l'icône x=5..37)
        assert!(!arena.nodes[hl_idx].anchors.is_empty());
        assert_eq!(arena.nodes[hl_idx].anchors[0].offset_x, 42.0);
        assert_eq!(arena.nodes[hl_idx].width, Some(284.0));
    }
}

#[cfg(test)]
mod tests_tsk1176 {
    use super::*;

    #[test]
    fn le_sort_appris_quitte_la_liste_du_formateur() {
        let mut etat = TrainerWindowState::default();
        let mut liste = quest3d_net::world::TrainerList::default();
        for id in [72u32, 100] {
            liste.spells.push(quest3d_net::world::TrainerSpell { spell_id: id, ..Default::default() });
        }
        etat.data = Some(liste);
        retirer_le_sort_appris(&mut etat, 72);
        assert_eq!(etat.data.unwrap().spells.iter().map(|s| s.spell_id).collect::<Vec<_>>(), vec![100]);
    }
}
