//! Module `character_native` (TSK-454 étape 2.4) : remplacement natif
//! FrameXML de la fiche de personnage egui (`player_sheet::player_sheet_ui_system`).
//! `CharacterFrame` est injecté dans le document unique `hud_native::HUD_FRAMEXML`
//! (même contrainte "document global unique" que `spellbook_native`/
//! `inventory_native`, cf. TSK-443/444/454). Ce module se contente d'en
//! synchroniser le contenu et de router les clics. Pas de glisser-déposer
//! natif : `item_drag` (TSK-454) est retiré par TSK-591, il ne fonctionnait plus
//! (`OnDragStop` arrive avant `OnReceiveDrag`) ; l'interface Lua passe par le curseur.
//!
//! Écarts assumés par rapport à `player_sheet.rs` (première passe native,
//! onglet "Personnage" uniquement) :
//! - Un seul onglet (équipement + caractéristiques), pas encore de
//!   Compétences / Réputations / Devise -- régression assumée, données non
//!   couplées au cœur du ticket (portage de l'équipement/stats).
//! - Pas d'infobulle sur survol d'un emplacement d'équipement (même limite
//!   que `inventory_native`).
//! - Pas de double-clic pour déséquiper -- utiliser le glisser-déposer vers
//!   un emplacement de sac libre.
//! - Statistiques dérivées (critique, dégâts) simplifiées par rapport aux
//!   formules complètes de `player_sheet.rs`.
//!
//! L'aperçu 3D de l'avatar réutilise le widget `WidgetKind::Model` posé en
//! étape 1 (`model_widget.rs`) : tout widget `Model` visible dans le document
//! est automatiquement pris en charge, aucun câblage supplémentaire requis.

use bevy::prelude::*;
use quest3d_gui::{GuiInputEvent, GuiState};

use crate::gui_widget_sync::{reload, set_text, set_texture, set_visible, set_tex_coords};
use crate::icon_cache::IconCache;
use crate::net_entities::{NameCache, PlayerStats};
use crate::net_movement::LocalPlayerAppearance;
use crate::player_sheet::{class_name, race_name, PlayerSheetOpen};

/// Emplacements d'équipement affichés en colonne gauche (index WoW standard).
const LEFT_SLOTS: [(u8, &str); 8] = [
    (0, "Interface\\PaperDoll\\UI-PaperDoll-Slot-Head"),
    (1, "Interface\\PaperDoll\\UI-PaperDoll-Slot-Neck"),
    (2, "Interface\\PaperDoll\\UI-PaperDoll-Slot-Shoulder"),
    (14, "Interface\\PaperDoll\\UI-PaperDoll-Slot-Chest"),
    (4, "Interface\\PaperDoll\\UI-PaperDoll-Slot-Chest"),
    (3, "Interface\\PaperDoll\\UI-PaperDoll-Slot-Shirt"),
    (18, "Interface\\PaperDoll\\UI-PaperDoll-Slot-Tabard"),
    (8, "Interface\\PaperDoll\\UI-PaperDoll-Slot-Wrists"),
];

/// Emplacements d'équipement affichés en colonne droite.
const RIGHT_SLOTS: [(u8, &str); 8] = [
    (9, "Interface\\PaperDoll\\UI-PaperDoll-Slot-Hands"),
    (5, "Interface\\PaperDoll\\UI-PaperDoll-Slot-Waist"),
    (6, "Interface\\PaperDoll\\UI-PaperDoll-Slot-Legs"),
    (7, "Interface\\PaperDoll\\UI-PaperDoll-Slot-Feet"),
    (10, "Interface\\PaperDoll\\UI-PaperDoll-Slot-Finger"),
    (11, "Interface\\PaperDoll\\UI-PaperDoll-Slot-Finger"),
    (12, "Interface\\PaperDoll\\UI-PaperDoll-Slot-Trinket"),
    (13, "Interface\\PaperDoll\\UI-PaperDoll-Slot-Trinket"),
];

/// Emplacements d'armes affichés en rangée basse.
const WEAPON_SLOTS: [(u8, &str); 3] = [
    (15, "Interface\\PaperDoll\\UI-PaperDoll-Slot-MainHand"),
    (16, "Interface\\PaperDoll\\UI-PaperDoll-Slot-SecondaryHand"),
    (17, "Interface\\PaperDoll\\UI-PaperDoll-Slot-Ranged"),
];

fn equip_slot_xml(index: u8, x: i32, y: i32) -> String {
    format!(
        r#"
            <Button name="EquipSlot{index}" frameLevel="4">
                <Size><AbsDimension x="37" y="37"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="{x}" y="{y}"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Quickslot2" frameLevel="4">
                            <Size><AbsDimension x="37" y="37"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                        <Texture name="EquipSlot{index}Icon" frameLevel="5">
                            <Size><AbsDimension x="33" y="33"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                    </Layer>
                </Layers>
            </Button>
"#
    )
}

/// Génère le bloc FrameXML `CharacterFrame` (19 emplacements d'équipement,
/// aperçu 3D de l'avatar au centre, panneau de caractéristiques à droite),
/// conforme à la fiche de référence client (`screenshots/fgenetre carac.png`).
pub fn character_framexml() -> String {
    let mut xml = String::new();
    xml.push_str(
        r#"
    <!-- 7. FICHE DE PERSONNAGE (CharacterFrame, TSK-454 / TSK-466 / TSK-473 / TSK-483) --
         Structure 2 panneaux (550x438) : 3D avatar entouré d'équipement à gauche, caractéristiques à droite. -->
    <Frame name="CharacterFrame" frameStrata="DIALOG" hidden="true" movable="true">
        <Size>
            <AbsDimension x="550" y="438"/>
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
                <!-- Fond général de la fenêtre -->
                <Texture name="CharacterFrameBg" file="Interface\DialogFrame\UI-DialogBox-Background" sliceBorder="16">
                    <Size><AbsDimension x="550" y="438"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                    <Color r="0.06" g="0.06" b="0.08" a="0.95"/>
                </Texture>
                <!-- Portrait rond de classe en haut à gauche -->
                <Texture name="CharacterFramePortrait" file="Interface\TargetingFrame\UI-Classes-Circles">
                    <Size><AbsDimension x="48" y="48"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="8" y="-6"/></Offset></Anchor></Anchors>
                    <TexCoords left="0.0" right="0.25" top="0.0" bottom="0.25"/>
                </Texture>
                <!-- Fond du panneau de caractéristiques à droite -->
                <Texture name="CharacterStatsBg" file="Interface\Tooltips\UI-Tooltip-Background" sliceBorder="12">
                    <Size><AbsDimension x="194" y="378"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="344" y="-46"/></Offset></Anchor></Anchors>
                    <Color r="0.03" g="0.04" b="0.06" a="0.95"/>
                </Texture>
                <!-- Fond sombre sous le modèle 3D -->
                <Texture name="CharacterModelBg" file="Interface\Tooltips\UI-Tooltip-Background">
                    <Size><AbsDimension x="238" y="332"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="58" y="-50"/></Offset></Anchor></Anchors>
                    <Color r="0.01" g="0.01" b="0.02" a="0.90"/>
                </Texture>
            </Layer>
            <Layer level="ARTWORK">
                <!-- Titre & Sous-titres -->
                <FontString name="CharacterFrameTitle" text="Personnage">
                    <Size><AbsDimension x="260" y="16"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="64" y="-10"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="CharacterFrameSubtitle" text="">
                    <Size><AbsDimension x="260" y="14"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="64" y="-28"/></Offset></Anchor></Anchors>
                    <Color r="1.0" g="0.82" b="0.0" a="1.0"/>
                </FontString>

                <!-- Section 1 : Caractéristiques -->
                <FontString name="CharacterStatsHeader1" text="-- CARACTÉRISTIQUES --">
                    <Size><AbsDimension x="186" y="14"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="348" y="-54"/></Offset></Anchor></Anchors>
                    <Color r="1.0" g="0.82" b="0.0" a="1.0"/>
                </FontString>
                <FontString name="CharacterStatsStr" text="Force: 10">
                    <Size><AbsDimension x="180" y="14"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="352" y="-72"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="CharacterStatsAgi" text="Agilité: 10">
                    <Size><AbsDimension x="180" y="14"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="352" y="-90"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="CharacterStatsSta" text="Endurance: 10">
                    <Size><AbsDimension x="180" y="14"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="352" y="-108"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="CharacterStatsInt" text="Intelligence: 10">
                    <Size><AbsDimension x="180" y="14"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="352" y="-126"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="CharacterStatsSpi" text="Esprit: 10">
                    <Size><AbsDimension x="180" y="14"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="352" y="-144"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="CharacterStatsArmor" text="Armure: 0">
                    <Size><AbsDimension x="180" y="14"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="352" y="-162"/></Offset></Anchor></Anchors>
                </FontString>

                <!-- Section 2 : Combat & Survie -->
                <FontString name="CharacterStatsHeader2" text="-- COMBAT & SURVIE --">
                    <Size><AbsDimension x="186" y="14"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="348" y="-190"/></Offset></Anchor></Anchors>
                    <Color r="1.0" g="0.82" b="0.0" a="1.0"/>
                </FontString>
                <FontString name="CharacterStatsHP" text="PV: 100/100">
                    <Size><AbsDimension x="180" y="14"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="352" y="-208"/></Offset></Anchor></Anchors>
                    <Color r="0.3" g="0.95" b="0.4" a="1.0"/>
                </FontString>
                <FontString name="CharacterStatsPower" text="Ressource: 100/100">
                    <Size><AbsDimension x="180" y="14"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="352" y="-226"/></Offset></Anchor></Anchors>
                    <Color r="0.3" g="0.7" b="1.0" a="1.0"/>
                </FontString>
                <FontString name="CharacterStatsAP" text="Puissance: 0">
                    <Size><AbsDimension x="180" y="14"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="352" y="-244"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="CharacterStatsDamage" text="Dégâts: 10 - 15">
                    <Size><AbsDimension x="180" y="14"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="352" y="-262"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="CharacterStatsCrit" text="Critique: 5.00%">
                    <Size><AbsDimension x="180" y="14"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="352" y="-280"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="CharacterStatsSpeed" text="Vitesse: 2.00">
                    <Size><AbsDimension x="180" y="14"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="352" y="-298"/></Offset></Anchor></Anchors>
                </FontString>
            </Layer>
        </Layers>
        <Frames>
            <Button name="CharacterFrameCloseButton">
                <Size><AbsDimension x="28" y="28"/></Size>
                <Anchors><Anchor point="TOPRIGHT"><Offset><AbsDimension x="-8" y="-8"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="ARTWORK">
                        <Texture file="Interface\Buttons\UI-Panel-MinimizeButton-Up">
                            <Size><AbsDimension x="28" y="28"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                    </Layer>
                </Layers>
            </Button>

            <!-- Aperçu 3D Avatar (au centre entre colonnes gauche et droite) -->
            <Model name="CharacterModelPreview" frameLevel="3">
                <Size><AbsDimension x="238" y="332"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="58" y="-50"/></Offset></Anchor></Anchors>
            </Model>
"#,
    );

    // 8 slots colonne gauche
    for (i, &(index, _)) in LEFT_SLOTS.iter().enumerate() {
        let y = -50 - (i as i32) * 42;
        xml.push_str(&equip_slot_xml(index, 16, y));
    }
    // 8 slots colonne droite
    for (i, &(index, _)) in RIGHT_SLOTS.iter().enumerate() {
        let y = -50 - (i as i32) * 42;
        xml.push_str(&equip_slot_xml(index, 300, y));
    }
    // 3 slots d'armes sous le modèle 3D
    let weapon_x_offsets = [115, 160, 205];
    for (i, &(index, _)) in WEAPON_SLOTS.iter().enumerate() {
        xml.push_str(&equip_slot_xml(index, weapon_x_offsets[i], -390));
    }

    xml.push_str(
        r#"
        </Frames>
    </Frame>
"#,
    );

    xml
}

fn equip_icon_path(player_stats: &PlayerStats, name_cache: &NameCache, icon_cache: &mut IconCache, slot: usize) -> Option<String> {
    let item_guid = player_stats.equipped_items.get(slot).copied().flatten();
    let direct_entry = player_stats.visible_item_entries.get(slot).copied().flatten();
    let entry = direct_entry.or_else(|| {
        item_guid.and_then(|g| {
            name_cache
                .item_guid_to_entry
                .get(&g)
                .or_else(|| name_cache.item_guid_to_entry.get(&(g & 0xFFFF_FFFF)))
                .copied()
        })
    })?;
    let info = name_cache.items.get(&entry)?;
    let icon = icon_cache.get_item_icon_name(info.display_id)?;
    Some(format!("Interface\\Icons\\{icon}"))
}

pub fn character_native_ui_system(
    mut gui_state: ResMut<GuiState>,
    mut open: ResMut<PlayerSheetOpen>,
    appearance: Res<LocalPlayerAppearance>,
    player_stats: Res<PlayerStats>,
    name_cache: Res<NameCache>,
    mut icon_cache: ResMut<IconCache>,
    mut gui_events: MessageReader<GuiInputEvent>,
) {
    if !gui_state.arena.by_name.contains_key("CharacterFrame") {
        gui_events.clear();
        return;
    }

    for ev in gui_events.read() {
        if ev.script == "OnClick" {
            if ev.widget_name == "CharacterFrameCloseButton" {
                open.0 = false;
            } else if ev.widget_name == "CharacterMicroButton" {
                open.0 = !open.0;
            }
        }
    }

    let visible = open.0;
    let mut modified = set_visible(&mut gui_state, "CharacterFrame", visible);
    if !visible {
        if modified {
            reload(&mut gui_state);
        }
        return;
    }

    let title = appearance.name.clone();
    modified |= set_text(&mut gui_state, "CharacterFrameTitle", &title);

    let subtitle = format!(
        "Niveau {} {} {}",
        player_stats.level.unwrap_or(1),
        race_name(appearance.race),
        class_name(appearance.class)
    );
    modified |= set_text(&mut gui_state, "CharacterFrameSubtitle", &subtitle);

    let player_coords = crate::hud_native::class_portrait_tex_coords(appearance.class);
    modified |= set_texture(&mut gui_state, "CharacterFramePortrait", "Interface\\TargetingFrame\\UI-Classes-Circles");
    modified |= set_tex_coords(&mut gui_state, "CharacterFramePortrait", player_coords);

    for &(index, fallback) in LEFT_SLOTS.iter().chain(RIGHT_SLOTS.iter()).chain(WEAPON_SLOTS.iter()) {
        let icon_name = format!("EquipSlot{index}Icon");
        let path = equip_icon_path(&player_stats, &name_cache, &mut icon_cache, index as usize).unwrap_or_else(|| fallback.to_string());
        modified |= set_texture(&mut gui_state, &icon_name, &path);
    }

    let str_val = player_stats.stats[0].unwrap_or(10);
    let agi_val = player_stats.stats[1].unwrap_or(10);
    let sta_val = player_stats.stats[2].unwrap_or(10);
    let int_val = player_stats.stats[3].unwrap_or(10);
    let spi_val = player_stats.stats[4].unwrap_or(10);
    let armor = player_stats.resistances[0].unwrap_or(0);
    let ap = player_stats.attack_power.unwrap_or(0);
    let crit_pct = 5.0 + (agi_val as f32 / 20.0);
    let min_dmg = ap / 14 + 5;
    let max_dmg = min_dmg + 8;

    modified |= set_text(
        &mut gui_state,
        "CharacterStatsHP",
        &format!("PV: {} / {}", player_stats.health.unwrap_or(0), player_stats.max_health.unwrap_or(0)),
    );
    modified |= set_text(
        &mut gui_state,
        "CharacterStatsPower",
        &format!("Ressource: {} / {}", player_stats.power.unwrap_or(0), player_stats.max_power.unwrap_or(0)),
    );
    modified |= set_text(&mut gui_state, "CharacterStatsStr", &format!("Force: {str_val}"));
    modified |= set_text(&mut gui_state, "CharacterStatsAgi", &format!("Agilité: {agi_val}"));
    modified |= set_text(&mut gui_state, "CharacterStatsSta", &format!("Endurance: {sta_val}"));
    modified |= set_text(&mut gui_state, "CharacterStatsInt", &format!("Intelligence: {int_val}"));
    modified |= set_text(&mut gui_state, "CharacterStatsSpi", &format!("Esprit: {spi_val}"));
    modified |= set_text(&mut gui_state, "CharacterStatsArmor", &format!("Armure: {armor}"));
    modified |= set_text(&mut gui_state, "CharacterStatsAP", &format!("Puissance: {ap}"));
    modified |= set_text(&mut gui_state, "CharacterStatsDamage", &format!("Dégâts: {min_dmg} - {max_dmg}"));
    modified |= set_text(&mut gui_state, "CharacterStatsCrit", &format!("Critique: {crit_pct:.2}%"));
    modified |= set_text(&mut gui_state, "CharacterStatsSpeed", "Vitesse: 2.00 s");

    if modified {
        reload(&mut gui_state);
    }
}

#[cfg(test)]
mod tsk542_proprietaire_exclusif {
    use super::*;
    use crate::gui_host::{BagsUiMode, UiFamily, UiFamilyRegistry};
    use crate::player_sheet::player_sheet_toggle_system;
    use quest3d_gui::WidgetNode;

    /// Reproduit le voisinage signale : les deux systemes dans la meme
    /// application, le registre tranchant lequel tourne. L'ordre est passe en
    /// parametre parce qu'un tuple ne fixe pas lequel parle en dernier -- c'est
    /// precisement ce qui rendait le defaut intermittent.
    fn application(mode: BagsUiMode, natif_en_premier: bool) -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<GuiState>();
        app.init_resource::<PlayerSheetOpen>();
        app.init_resource::<LocalPlayerAppearance>();
        app.init_resource::<PlayerStats>();
        app.init_resource::<NameCache>();
        app.init_resource::<IconCache>();
        app.init_resource::<crate::keybindings::KeyBindings>();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.add_message::<GuiInputEvent>();

        let mut registre = UiFamilyRegistry::default();
        registre.set_mode(UiFamily::Character, mode);
        app.insert_resource(registre);

        // La meme condition qu'en production, pas une copie locale : c'est elle
        // que le test doit eprouver.
        let en_lua = |registre: Option<Res<UiFamilyRegistry>>| -> bool {
            registre.map(|r| r.is_lua(UiFamily::Character)).unwrap_or(false)
        };
        let natif = character_native_ui_system.run_if(move |r: Option<Res<UiFamilyRegistry>>| !en_lua(r));
        let raccourci = player_sheet_toggle_system.run_if(move |r: Option<Res<UiFamilyRegistry>>| !en_lua(r));
        if natif_en_premier {
            app.add_systems(Update, (natif, raccourci).chain());
        } else {
            app.add_systems(Update, (raccourci, natif).chain());
        }

        // L'arene telle que l'export Lua la laisse : le cadre est affiche.
        let mut gui_state = app.world_mut().resource_mut::<GuiState>();
        let idx = gui_state.arena.push(WidgetNode {
            name: "CharacterFrame".to_string(),
            visible: true,
            ..Default::default()
        });
        gui_state.arena.by_name.insert("CharacterFrame".to_string(), idx);
        app
    }

    fn cadre_visible(app: &App) -> bool {
        let gui_state = app.world().resource::<GuiState>();
        let idx = gui_state.arena.by_name["CharacterFrame"];
        gui_state.arena.nodes[idx].visible
    }

    /// Le defaut : `PlayerSheetOpen` vaut false, le systeme natif imposait donc
    /// `visible = false` au cadre Lua a chaque frame. Dix frames, pour laisser
    /// le temps a une ecriture tardive de se manifester.
    #[test]
    fn en_mode_lua_le_natif_ne_touche_plus_au_cadre() {
        for natif_en_premier in [true, false] {
            let mut app = application(BagsUiMode::Lua, natif_en_premier);
            assert!(cadre_visible(&app));
            for _ in 0..10 {
                app.update();
            }
            assert!(
                cadre_visible(&app),
                "le systeme natif a repris la main sur le cadre Lua (natif_en_premier={natif_en_premier})"
            );
        }
    }

    /// Le controle, sans lequel le test precedent passerait aussi si le systeme
    /// natif etait simplement casse : en mode natif, il doit toujours imposer
    /// son etat.
    #[test]
    fn en_mode_natif_le_systeme_garde_la_main() {
        for natif_en_premier in [true, false] {
            let mut app = application(BagsUiMode::Native, natif_en_premier);
            app.update();
            assert!(
                !cadre_visible(&app),
                "le systeme natif n'impose plus PlayerSheetOpen (natif_en_premier={natif_en_premier})"
            );
        }
    }
}
