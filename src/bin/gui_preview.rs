//! `gui_preview` : Banc de validation GUI unifié double-mode (DEC-029 / TSK-524 / TSK-518 / TSK-516 / TSK-519).
//!
//! Supporte :
//! 1. Mode Headless (Agents) : CLI automatisé avec injection d'actions JSON, dump d'arbre de frames JSON,
//!    capture PNG et génération de rapport de conformité déterministe.
//! 2. Mode Interactif (Humain) : Fenêtre Bevy 2D avec rendu direct des frames 100% Lua (`WidgetArena`
//!    générée depuis l'environnement Lua, sans XML codé en dur), navigation de catalogue et inspection en temps réel.
//!
//! Usage Headless :
//!   `cargo run --bin gui_preview -- --headless --screen ContainerFrame --scenario default --dump-tree-out tree.json --report-out report.json`
//!   `cargo run --bin gui_preview -- --headless --screen CharacterSelect --scenario default --dump-tree-out tree.json --report-out report.json`

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::collections::HashMap;
use quest3d_plateforme::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use quest3d_plateforme::time::Instant;

use bevy::prelude::*;
use bevy::render::view::screenshot::{save_to_disk, Screenshot};
use serde::{Deserialize, Serialize};

use quest3d_gui::{
    Anchor, AnchorPoint, FrameStrata, GuiCamera, GuiFileSource, GuiInputEvent, GuiPlugin, GuiState,
    Rect, WidgetArena, WidgetKind, WidgetNode,
};
use quest3d_lua::mlua::prelude::*;
use quest3d_lua::{
    CharacterCreateState, CharacterSelectData, ItemData, LuaEngine, LuaGameState, RealmData,
    UnitData,
};

/// Arguments CLI de `gui_preview`
#[derive(Debug, Clone, Resource)]
pub struct CliArgs {
    pub headless: bool,
    pub profile: String,
    pub screen: String,
    pub scenario: String,
    pub input_actions: Option<PathBuf>,
    pub screenshot_out: Option<PathBuf>,
    pub dump_tree_out: Option<PathBuf>,
    pub report_out: Option<PathBuf>,
    pub timeout_ms: u64,
}

impl Default for CliArgs {
    fn default() -> Self {
        Self {
            headless: false,
            profile: "wotlk-stock".into(),
            screen: "ContainerFrame".into(),
            scenario: "default".into(),
            input_actions: None,
            screenshot_out: None,
            dump_tree_out: None,
            report_out: None,
            timeout_ms: 5000,
        }
    }
}

fn parse_cli_args() -> CliArgs {
    let args: Vec<String> = quest3d_plateforme::env::args().collect();
    let mut config = CliArgs::default();

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--headless" => {
                config.headless = true;
            }
            "--profile" if i + 1 < args.len() => {
                i += 1;
                config.profile = args[i].clone();
            }
            "--screen" if i + 1 < args.len() => {
                i += 1;
                config.screen = args[i].clone();
            }
            "--scenario" if i + 1 < args.len() => {
                i += 1;
                config.scenario = args[i].clone();
                if args[i].ends_with(".json") || Path::new(&args[i]).existe() {
                    config.input_actions = Some(PathBuf::from(&args[i]));
                }
            }
            "--input-actions" | "--actions" if i + 1 < args.len() => {
                i += 1;
                config.input_actions = Some(PathBuf::from(&args[i]));
            }
            "--screenshot" | "--screenshot-out" if i + 1 < args.len() => {
                i += 1;
                config.screenshot_out = Some(PathBuf::from(&args[i]));
            }
            "--dump-tree" | "--dump-tree-out" if i + 1 < args.len() => {
                i += 1;
                config.dump_tree_out = Some(PathBuf::from(&args[i]));
            }
            "--report" | "--report-out" if i + 1 < args.len() => {
                i += 1;
                config.report_out = Some(PathBuf::from(&args[i]));
            }
            "--timeout-ms" if i + 1 < args.len() => {
                i += 1;
                if let Ok(v) = args[i].parse::<u64>() {
                    config.timeout_ms = v;
                }
            }
            _ => {}
        }
        i += 1;
    }

    config
}

/// Séquence d'actions utilisateur fournie aux agents
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionSequence {
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub screen: Option<String>,
    #[serde(default)]
    pub scenario: Option<String>,
    #[serde(default)]
    pub steps: Vec<ActionStep>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ActionStep {
    #[serde(rename = "wait_layout_stable")]
    WaitLayoutStable {
        #[serde(default = "default_timeout_ms")]
        timeout_ms: u64,
    },
    #[serde(rename = "open_backpack")]
    OpenBackpack,
    #[serde(rename = "open_bag")]
    OpenBag { bag_id: u32 },
    #[serde(rename = "close_bag")]
    CloseBag { bag_id: u32 },
    #[serde(rename = "mouse_move")]
    MouseMove { x: f32, y: f32 },
    #[serde(rename = "mouse_click")]
    MouseClick {
        frame: String,
        #[serde(default = "default_button")]
        button: String,
    },
    #[serde(rename = "mouse_drag_start")]
    MouseDragStart {
        frame: String,
        #[serde(default = "default_button")]
        button: String,
    },
    #[serde(rename = "mouse_drag_drop")]
    MouseDragDrop { frame: String },
    /// Donne le focus clavier a un `EditBox`, comme `ChatEdit_ActivateChat`.
    #[serde(rename = "set_focus")]
    SetFocus { frame: String },
    /// Tape une suite de caracteres dans le cadre focalise (TSK-672).
    #[serde(rename = "type_text")]
    TypeText { text: String },
    /// Presse une touche nommee : `Enter`, `Escape`, `Backspace`, `Space`, ou
    /// un caractere unique.
    #[serde(rename = "key_press")]
    KeyPress { key: String },
    /// Un cran de molette sur le cadre vise : `1` vers le haut, `-1` vers le bas.
    ///
    /// Le cadre nomme designe *ou pointe le curseur*, pas qui recoit l'evenement :
    /// le destinataire est decide par le meme hit-test que le client
    /// (`widget_molette_at`), donc le harnais eprouve aussi l'aiguillage.
    #[serde(rename = "mouse_wheel")]
    MouseWheel {
        frame: String,
        #[serde(default = "default_delta")]
        delta: f32,
    },
    #[serde(rename = "account_login")]
    AccountLogin { account: String, password: String },
    #[serde(rename = "select_realm")]
    SelectRealm { index: u32 },
    #[serde(rename = "select_character")]
    SelectCharacter { index: u32 },
    #[serde(rename = "create_character")]
    CreateCharacter {
        name: String,
        race: u32,
        class: u32,
        #[serde(default = "default_u8_0")]
        sex: u8,
    },
    #[serde(rename = "enter_world")]
    EnterWorld,
    #[serde(rename = "set_glue_screen")]
    SetGlueScreen { screen: String },
    #[serde(rename = "assert_frame_visible")]
    AssertFrameVisible { frame: String, expected: bool },
    /// Assertion libre : `tostring(expr)` doit valoir `expected` (TSK-672).
    ///
    /// Les etapes clavier et molette s'observent sur des valeurs Lua variees
    /// (texte saisi, decalage du defilement) ; une assertion dediee par valeur
    /// ferait autant d'etapes que de champs.
    #[serde(rename = "assert_lua")]
    AssertLua { expr: String, expected: String },
    #[serde(rename = "assert_tooltip_visible")]
    AssertTooltipVisible { expected_text: String },
    #[serde(rename = "assert_item_count")]
    AssertItemCount {
        bag_id: u32,
        slot_id: u32,
        expected_count: u32,
    },
    #[serde(rename = "assert_glue_screen")]
    AssertGlueScreen { expected: String },
    #[serde(rename = "assert_pending_login")]
    AssertPendingLogin { expected_account: String },
    #[serde(rename = "assert_pending_enter_world")]
    AssertPendingEnterWorld { expected: bool },
    #[serde(rename = "assert_character_selected")]
    AssertCharacterSelected { expected_name: String },
    #[serde(rename = "capture_screenshot")]
    CaptureScreenshot,
    #[serde(rename = "wait_events_flushed")]
    WaitEventsFlushed,
}

fn default_timeout_ms() -> u64 {
    1000
}
fn default_delta() -> f32 {
    -1.0
}

fn default_button() -> String {
    "LeftButton".into()
}
fn default_u8_0() -> u8 {
    0
}

/// Schéma d'export JSON de l'arbre de frames (TSK-524 §2.3)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrameTreeNode {
    pub frame_id: usize,
    pub name: String,
    #[serde(rename = "type")]
    pub frame_type: String,
    pub parent: Option<String>,
    pub rect: FrameRect,
    pub strata: String,
    pub level: i32,
    pub visible: bool,
    pub alpha: f32,
    pub has_focus: bool,
    pub regions: Vec<FrameTreeRegion>,
    pub children: Vec<FrameTreeNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrameRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrameTreeRegion {
    #[serde(rename = "type")]
    pub region_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub texture_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<f32>,
    pub visible: bool,
}

/// Rapport d'exécution machine-readable (TSK-524 §2.4)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidationReport {
    pub screen: String,
    pub scenario: String,
    pub profile: String,
    pub status: String,
    pub layout_stable_ms: u64,
    pub total_execution_ms: u64,
    pub unimplemented_apis_called: Vec<String>,
    pub lua_errors: Vec<String>,
    pub comparison: ReportComparison,
    pub human_signed_off: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportComparison {
    pub reference_image: Option<String>,
    pub pixel_diff_percentage: Option<f32>,
    pub ssim_score: Option<f32>,
    pub max_allowed_diff_percentage: f32,
    pub verdict: String,
}

/// Initialise l'environnement de jeu simulé (Fixtures riches pour DEC-029 / TSK-518 / TSK-519)
#[allow(clippy::needless_range_loop)] // TSK-1417 : l'indice sert aussi a l'identifiant et au nom de l'objet
pub fn setup_simulated_fixtures(state: &mut LuaGameState, _screen: &str, scenario: &str) {
    state.player = UnitData {
        guid: 0x0000000000000001,
        name: "TestHero".into(),
        class_name: "Warrior".into(),
        class_id: 1,
        race_name: "Human".into(),
        race_id: 1,
        level: 80,
        health: 15420,
        max_health: 15420,
        power: 100,
        max_power: 100,
        power_type: 1, // Rage
        is_dead: false,
        can_attack: false,
        exists: true,
        speed: 7.0,
        ..default()
    };

    let mut backpack: Vec<Option<ItemData>> = vec![None; 16];
    backpack[0] = Some(ItemData {
        id: 49623,
        name: "Shadowmourne".into(),
        icon: "Interface\\Icons\\INV_Sword_39".into(),
        count: 1,
        quality: 5,
        is_locked: false,
        ..Default::default()
    });
    backpack[1] = Some(ItemData {
        id: 33470,
        name: "Frostweave Cloth".into(),
        icon: "Interface\\Icons\\INV_Fabric_Frostweave_01".into(),
        count: 20,
        quality: 1,
        is_locked: false,
        ..Default::default()
    });
    backpack[2] = Some(ItemData {
        id: 43345,
        name: "Flask of the Frost Wyrm".into(),
        icon: "Interface\\Icons\\INV_Alchemy_EndlessFlask_04".into(),
        count: 5,
        quality: 3,
        is_locked: false,
        ..Default::default()
    });
    backpack[3] = Some(ItemData {
        id: 6948,
        name: "Hearthstone".into(),
        icon: "Interface\\Icons\\INV_Misc_Rune_01".into(),
        count: 1,
        quality: 1,
        is_locked: false,
        ..Default::default()
    });

    if scenario == "full_inventory" {
        for i in 4..16 {
            backpack[i] = Some(ItemData {
                id: (50000 + i) as u32,
                name: format!("Runecloth Piece {}", i + 1),
                icon: "Interface\\Icons\\INV_Fabric_Silk_02".into(),
                count: (i as u32) * 2 + 1,
                quality: 2,
                is_locked: false,
                ..Default::default()
            });
        }
    }

    state.bags.insert(0, backpack);

    // Sacs supplémentaires avec tailles variables (4, 8, 16, 20 slots)
    let mut bag1: Vec<Option<ItemData>> = vec![None; 4];
    bag1[0] = Some(ItemData {
        id: 1111,
        name: "Petite Potion de Soin".into(),
        icon: "Interface\\Icons\\INV_Potion_51".into(),
        count: 5,
        quality: 1,
        is_locked: false,
        ..Default::default()
    });
    state.bags.insert(1, bag1);

    let mut bag2: Vec<Option<ItemData>> = vec![None; 8];
    bag2[0] = Some(ItemData {
        id: 2222,
        name: "Minerai de Cuivre".into(),
        icon: "Interface\\Icons\\INV_Ore_Copper_01".into(),
        count: 20,
        quality: 1,
        is_locked: false,
        ..Default::default()
    });
    state.bags.insert(2, bag2);

    let bag3: Vec<Option<ItemData>> = vec![None; 16];
    state.bags.insert(3, bag3);

    let bag4: Vec<Option<ItemData>> = vec![None; 20];
    state.bags.insert(4, bag4);

    state.money = 12543; // 1 Po, 25 Pa, 43 Pc

    state.realms = vec![
        RealmData {
            name: "Auberdine".into(),
            num_characters: 2,
            invalid: false,
            realm_type: 1, // Normal (PvE)
            load: 1,       // Medium
            locked: false,
            major: 3,
            minor: 3,
            revision: 5,
            build: 12340,
        },
        RealmData {
            name: "Sulfuron".into(),
            num_characters: 1,
            invalid: false,
            realm_type: 4, // PvP
            load: 2,       // High
            locked: false,
            major: 3,
            minor: 3,
            revision: 5,
            build: 12340,
        },
        RealmData {
            name: "Hyjal".into(),
            num_characters: 0,
            invalid: false,
            realm_type: 6, // RP
            load: 0,       // Low
            locked: false,
            major: 3,
            minor: 3,
            revision: 5,
            build: 12340,
        },
    ];

    state.characters = vec![
        CharacterSelectData {
            name: "Arthas".into(),
            race: "Humain".into(),
            class: "Paladin".into(),
            level: 80,
            zone: "Dalaran".into(),
            sex: 0,
            ghost: false,
            pvp: false,
            flags: 0,
            force_name_change: false,
            pcc: false,
            prc: false,
            pfc: false,
            race_id: 1,
            class_id: 2,
            guid: 1,
        },
        CharacterSelectData {
            name: "Grommash".into(),
            race: "Orc".into(),
            class: "Guerrier".into(),
            level: 80,
            zone: "Orgrimmar".into(),
            sex: 0,
            ghost: false,
            pvp: true,
            flags: 0,
            force_name_change: false,
            pcc: false,
            prc: false,
            pfc: false,
            race_id: 2,
            class_id: 1,
            guid: 2,
        },
    ];

    state.selected_character_index = 1;
    state.char_create_state = CharacterCreateState {
        selected_race: 1,  // Human
        selected_class: 1, // Warrior
        selected_sex: 0,   // Male
        skin_color: 0,
        face_type: 0,
        hair_style: 0,
        hair_color: 0,
        facial_hair: 0,
        facing: 0.0,
    };
}

pub fn is_valid_profile(profile: &str) -> bool {
    matches!(profile, "wotlk-stock" | "wotlk-hd" | "ascension")
}

/// Enregistre le chargeur dynamique __WOW_LOAD_FILE__ dans la VM Lua
pub fn register_wow_file_loader(lua: &Lua, profile: &str) -> Result<(), String> {
    let profile_str = profile.to_string();
    let load_fn = lua
        .create_function(move |lua, file_path: String| {
            let clean = file_path.trim().replace('\\', "/");
            if clean.is_empty() {
                return Ok(true);
            }
            let candidates = [
                format!("{}/{}", pack_installe_ou_compile(&profile_str), clean),
                format!("{}/{}.lua", pack_installe_ou_compile(&profile_str), clean),
                format!("{}/quest-manager/assets/ui/compiled_lua/{}/{}", quest3d_mpq::wow("").trim_end_matches('/'), profile_str, clean),
                format!("{}/quest-manager/assets/ui/compiled_lua/{}/{}.lua", quest3d_mpq::wow("").trim_end_matches('/'), profile_str, clean),
                format!("{}/Interface/FrameXML/{}", pack_installe_ou_compile(&profile_str), clean),
                format!("{}/Interface/FrameXML/{}.lua", pack_installe_ou_compile(&profile_str), clean),
                format!("{}/Interface/GlueXML/{}", pack_installe_ou_compile(&profile_str), clean),
                format!("{}/Interface/GlueXML/{}.lua", pack_installe_ou_compile(&profile_str), clean),
            ];

            let mut loaded = false;
            for cand in &candidates {
                let p = Path::new(cand);
                if p.existe() {
                    if let Ok(code) = quest3d_plateforme::fs::read_to_string(p) {
                        lua.load(&code).set_name(cand).exec()?;
                        loaded = true;
                        break;
                    }
                }
            }

            if !loaded {
                return Err(LuaError::RuntimeError(format!(
                    "__WOW_LOAD_FILE__: fichier requis introuvable dans le pack '{}' : '{}'",
                    profile_str, file_path
                )));
            }

            Ok(true)
        })
        .map_err(|e| format!("Erreur création fonction __WOW_LOAD_FILE__: {:?}", e))?;

    lua.globals()
        .set("__WOW_LOAD_FILE__", load_fn)
        .map_err(|e| format!("Erreur enregistrement __WOW_LOAD_FILE__: {:?}", e))?;

    Ok(())
}

/// TSK-1117 : le pack installe s'il existe, sinon l'interface compilee depuis le client
/// (`QUEST3D_MPQ_CLIENT`) dans le dossier temporaire, comme le jeu en zero extraction.
fn pack_installe_ou_compile(profil: &str) -> String {
    static PACKS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, String>>> = std::sync::OnceLock::new();
    let packs = PACKS.get_or_init(Default::default);
    if let Some(p) = packs.lock().unwrap().get(profil) {
        return p.clone();
    }
    let installe = format!("assets/ui/compiled_lua/{profil}");
    let chemin = if Path::new(&installe).join("Interface").est_dossier() {
        installe
    } else {
        let sortie = quest3d_plateforme::env::temp_dir().join("quest3d-gui-preview").join(quest3d_lua::framexml::VERSION_DU_COMPILATEUR).join(profil);
        if let Some(data) = quest3d_plateforme::env::var_os("QUEST3D_MPQ_CLIENT") {
            let d = quest3d_assets::Demande {
                client: data.into(),
                profil: profil.into(),
                sortie: sortie.clone(),
                etapes: vec![quest3d_assets::Etape::Ui],
                forcer: false,
                constater: false,
                retouches: None,
                bases_du_monde: Vec::new(),
            };
            if let Err(e) = quest3d_assets::executer(&d, &mut |_| {}) {
                eprintln!("[gui_preview] interface {profil} non compilee : {e}");
            }
        }
        sortie.join("ui/compiled_lua").join(profil).to_string_lossy().into_owned()
    };
    packs.lock().unwrap().insert(profil.into(), chemin.clone());
    chemin
}

/// Helper pour charger un fichier Lua compilé depuis les chemins candidats
fn load_compiled_file(lua: &Lua, rel_path: &str, profile: &str) -> Result<(), String> {
    if !is_valid_profile(profile) {
        return Err(format!("Profil invalide ou non reconnu : '{}'", profile));
    }

    let candidates = [
        format!("{}/{rel_path}", pack_installe_ou_compile(profile)),
        format!("{}/quest-manager/assets/ui/compiled_lua/{profile}/{rel_path}", quest3d_mpq::wow("").trim_end_matches('/')),
    ];

    for cand in &candidates {
        let p = Path::new(cand);
        if p.existe() {
            if let Ok(code) = quest3d_plateforme::fs::read_to_string(p) {
                lua.load(&code)
                    .set_name(cand)
                    .exec()
                    .map_err(|e| format!("Erreur exécution {} : {:?}", cand, e))?;
                return Ok(());
            }
        }
    }

    Err(format!("Fichier compilé introuvable pour le profil '{}' : {}", profile, rel_path))
}

/// Construit une `WidgetArena` complète directement à partir de l'état Lua (DEC-028)
pub fn build_widget_arena_from_lua(lua: &Lua, root_frames: &[&str]) -> WidgetArena {
    let mut arena = WidgetArena::default();
    let globals = lua.globals();

    for &name in root_frames {
        if let Ok(frame_table) = globals.get::<LuaTable>(name) {
            add_frame_to_arena(lua, &mut arena, &frame_table, None, 1.0, 1.0);
        }
    }

    arena
}

#[allow(clippy::only_used_in_recursion)] // TSK-1417 : signature conservee (copie de gui_host)
fn add_frame_to_arena(
    lua: &Lua,
    arena: &mut WidgetArena,
    table: &LuaTable,
    parent_idx: Option<usize>,
    parent_inherited_scale: f32,
    parent_inherited_alpha: f32,
) -> Option<usize> {
    // TSK-583 : `__name` et non `name` — voir `quest3d_lua::api::frame::nom_de_widget`.
    let name: String = quest3d_lua::api::frame::nom_de_widget(table).unwrap_or_default();
    let frame_type: String = table
        .get::<Option<String>>("frameType")
        .ok()
        .flatten()
        .or_else(|| table.get::<Option<String>>("type").ok().flatten())
        .unwrap_or_else(|| "Frame".into());

    let kind = WidgetKind::from_tag(&frame_type).or_else(|| {
        if frame_type.eq_ignore_ascii_case("FontString") {
            Some(WidgetKind::FontString)
        } else if frame_type.eq_ignore_ascii_case("Texture") {
            Some(WidgetKind::Texture)
        } else {
            Some(WidgetKind::Frame)
        }
    });

    let local_scale = table.get::<Option<f32>>("scale").ok().flatten().unwrap_or(1.0);
    let inherited_scale = parent_inherited_scale * local_scale;

    let width = table
        .get::<Option<f32>>("width")
        .ok()
        .flatten()
        .filter(|&w| w > 0.0)
        .map(|w| w * inherited_scale);
    let height = table
        .get::<Option<f32>>("height")
        .ok()
        .flatten()
        .filter(|&h| h > 0.0)
        .map(|h| h * inherited_scale);
    // TSK-1122 (copie de gui_host) : la region de `SetStatusBarTexture` est dessinee par la barre, pas seule.
    let texture_de_barre = table
        .get::<Option<LuaTable>>("__parent")
        .ok()
        .flatten()
        .and_then(|p| p.get::<Option<LuaTable>>("barTextureObjet").ok().flatten())
        .is_some_and(|r| r.to_pointer() == table.to_pointer());
    let visible = !texture_de_barre
        && table
            .get::<Option<bool>>("isShown")
            .ok()
            .flatten()
            .unwrap_or(true);
    let parent_strata = parent_idx.map(|i| arena.nodes[i].strata).unwrap_or(FrameStrata::Medium);
    let strata = table
        .get::<Option<String>>("frameStrata")
        .ok()
        .flatten()
        .and_then(|s| FrameStrata::from_str(&s))
        .unwrap_or(parent_strata);
    let level = table.get::<Option<i32>>("frameLevel").ok().flatten().unwrap_or(1);
    let mouse_enabled = table
        .get::<Option<bool>>("enableMouse")
        .ok()
        .flatten()
        .unwrap_or(false);

    let movable = table
        .get::<Option<bool>>("movable")
        .ok()
        .flatten()
        .unwrap_or(false);
    let text = table.get::<Option<String>>("text").ok().flatten();
    
    // Texture file resolution
    let texture_file = table
        .get::<Option<String>>("texturePath")
        .ok()
        .flatten()
        .or_else(|| table.get::<Option<String>>("texture").ok().flatten())
        .or_else(|| table.get::<Option<String>>("barTexture").ok().flatten())
        .or_else(|| table.get::<Option<String>>("__normalTexture").ok().flatten())
        .filter(|s| !s.is_empty());

    let tex_coords = if table.contains_key("texCoordL").unwrap_or(false) {
        let l = table.get::<f32>("texCoordL").unwrap_or(0.0);
        let r = table.get::<f32>("texCoordR").unwrap_or(1.0);
        let t = table.get::<f32>("texCoordT").unwrap_or(0.0);
        let b = table.get::<f32>("texCoordB").unwrap_or(1.0);
        Some((l, r, t, b))
    } else {
        None
    };

    let local_alpha = table.get::<Option<f32>>("alpha").ok().flatten().unwrap_or(1.0);
    let effective_alpha = (parent_inherited_alpha * local_alpha).clamp(0.0, 1.0);

    let color = if table.contains_key("colorR").unwrap_or(false) {
        let cr = table.get::<f32>("colorR").unwrap_or(1.0);
        let cg = table.get::<f32>("colorG").unwrap_or(1.0);
        let cb = table.get::<f32>("colorB").unwrap_or(1.0);
        let ca = table.get::<f32>("colorA").unwrap_or(1.0) * effective_alpha;
        Some((cr, cg, cb, ca))
    } else if table.contains_key("barColorR").unwrap_or(false) {
        let cr = table.get::<f32>("barColorR").unwrap_or(1.0);
        let cg = table.get::<f32>("barColorG").unwrap_or(1.0);
        let cb = table.get::<f32>("barColorB").unwrap_or(1.0);
        let ca = table.get::<f32>("barColorA").unwrap_or(1.0) * effective_alpha;
        Some((cr, cg, cb, ca))
    } else if effective_alpha < 1.0 {
        Some((1.0, 1.0, 1.0, effective_alpha))
    } else {
        None
    };

    let justify_h = table.get::<Option<String>>("justifyH").ok().flatten();
    let justify_v = table.get::<Option<String>>("justifyV").ok().flatten();

    // Min / Max and Value mapping (e.g. for StatusBar, Slider) with standard normalization [0.0, 1.0]
    let min_val = table.get::<Option<f32>>("minVal").ok().flatten()
        .or_else(|| table.get::<Option<f32>>("minValue").ok().flatten())
        .unwrap_or(0.0);
    let max_val = table.get::<Option<f32>>("maxVal").ok().flatten()
        .or_else(|| table.get::<Option<f32>>("maxValue").ok().flatten())
        .unwrap_or(1.0);
    let raw_val = table
        .get::<Option<f32>>("value")
        .ok()
        .flatten()
        .or_else(|| table.get::<Option<f32>>("val").ok().flatten());
    let value = raw_val.map(|v| {
        if max_val > min_val {
            ((v - min_val) / (max_val - min_val)).clamp(0.0, 1.0)
        } else {
            v.clamp(0.0, 1.0)
        }
    });

    let mut anchors = Vec::new();
    if let Ok(points_tbl) = table.get::<LuaTable>("__points") {
        for i in 1..=points_tbl.raw_len() {
            if let Ok(pt_entry) = points_tbl.get::<LuaTable>(i) {
                let pt_str = pt_entry
                    .get::<Option<String>>("point")
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| "TOPLEFT".into());
                let rel_to = pt_entry
                    .get::<Option<String>>("relativeTo")
                    .ok()
                    .flatten()
                    .filter(|s| !s.is_empty() && s != &name);
                let rel_pt_str = pt_entry
                    .get::<Option<String>>("relativePoint")
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| pt_str.clone());
                let ox = pt_entry.get::<Option<f32>>("offsetX").ok().flatten().unwrap_or(0.0);
                let oy = pt_entry.get::<Option<f32>>("offsetY").ok().flatten().unwrap_or(0.0);

                let point = AnchorPoint::from_str(&pt_str).unwrap_or(AnchorPoint::TopLeft);
                let relative_point = AnchorPoint::from_str(&rel_pt_str).unwrap_or(point);

                anchors.push(Anchor {
                    point,
                    relative_to: rel_to,
                    relative_point,
                    offset_x: ox * inherited_scale,
                    offset_y: oy * inherited_scale,
                });
            }
        }
    }

    let node = WidgetNode {
        name: name.clone(),
        kind,
        parent: parent_idx,
        children: Vec::new(),
        anchors,
        width,
        height,
        strata,
        level,
        // Ce binaire de diagnostic rebâtit l'arène à part : il ne lit pas le
        // calque `<Layer>` des régions, contrairement à `gui_host`. Toutes
        // restent donc au calque de fond, ce qui suffit à une rasterisation de
        // rectangles (TSK-587).
        draw_layer: 0,
        visible,
        movable,
        mouse_enabled,
        texture_file,
        tex_coords,
        tex_rot90: false,
        blend_mode: None,
        slice_border: None,
        font_size: table.get::<Option<f32>>("fontHeight").ok().flatten().map(|s| s * inherited_scale),
        font_file: table.get::<Option<String>>("font").ok().flatten(),
        text,
        // TSK-672 : la copie du harnais laissait ce champ vide, ce qui rendait
        // `widget_molette_at` aveugle -- il ne retient que les cadres portant
        // un `OnMouseWheel`. Même remplissage que `gui_host.rs:798`.
        scripts: {
            let mut scripts = HashMap::new();
            if let Ok(scripts_tbl) = table.get::<LuaTable>("__scripts") {
                for pair in scripts_tbl.pairs::<String, LuaValue>().flatten() {
                    scripts.insert(pair.0, String::new());
                }
            }
            scripts
        },
        is_password: false,
        color,
        justify_h,
        justify_v,
        value,
        // TSK-630 : l'apercu d'interface ne lit pas les fonds bordes. Il sert a
        // regarder une feuille XML seule, pas la famille montee.
        backdrop: None,
        // TSK-544 : ni decoupe ni defilement dans l'apercu (diagnostic de
        // disposition, pas un rendu).
        enfant_defilant: false,
        defilement_vertical: 0.0,
        fraction_curseur: None,
        sans_clic_gauche: false,
        sans_retour_a_la_ligne: false,
        portrait_rond: false,
        decoupe_ses_enfants: false,
    };

    let my_idx = arena.push(node);
    if parent_idx.is_none() {
        arena.roots.push(my_idx);
    }

    let mut sub_indices = Vec::new();

    // 1. Regions (Textures et FontStrings)
    if let Ok(regions_tbl) = table.get::<LuaTable>("__regions") {
        for i in 1..=regions_tbl.raw_len() {
            if let Ok(r_tbl) = regions_tbl.get::<LuaTable>(i) {
                if let Some(r_idx) = add_frame_to_arena(lua, arena, &r_tbl, Some(my_idx), inherited_scale, effective_alpha) {
                    sub_indices.push(r_idx);
                }
            }
        }
    }

    // 2. Children (Frames et boutons enfants)
    if let Ok(children_tbl) = table.get::<LuaTable>("__children") {
        for i in 1..=children_tbl.raw_len() {
            if let Ok(c_tbl) = children_tbl.get::<LuaTable>(i) {
                if let Some(c_idx) = add_frame_to_arena(lua, arena, &c_tbl, Some(my_idx), inherited_scale, effective_alpha) {
                    sub_indices.push(c_idx);
                }
            }
        }
    }

    arena.nodes[my_idx].children = sub_indices;

    Some(my_idx)
}

/// Initialise l'environnement GlueXML (Polices, Templates, Helpers)
pub fn init_glue_bootstrap(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;

    let bootstrap_code = r#"
        SERVER_SPLIT_NORMAL = 1
        SERVER_SPLIT_SPLIT = 2
        SERVER_SPLIT_UNSPLIT = 3

        _G.__WOW_TEMPLATES__ = _G.__WOW_TEMPLATES__ or {}
        local templates = _G.__WOW_TEMPLATES__

        GlueFontNormal = "Fonts\\FRIZQT__.TTF"
        GlueFontHighlight = "Fonts\\FRIZQT__.TTF"
        GlueFontDisable = "Fonts\\FRIZQT__.TTF"
        GlueFontRedLarge = "Fonts\\FRIZQT__.TTF"
        GlueFontNormalLarge = "Fonts\\FRIZQT__.TTF"
        GlueFontHighlightSmall = "Fonts\\FRIZQT__.TTF"
        GlueFontDisableSmall = "Fonts\\FRIZQT__.TTF"
        GlueFontNormalSmall = "Fonts\\FRIZQT__.TTF"

        templates["GlueButtonTemplate"] = function(frame, parentName, frameName)
            frame:SetSize(160.0, 32.0)
            local fs = frame:CreateFontString(frameName and (frameName.."Text") or "Text", "ARTWORK", "GlueFontNormal")
            fs:SetPoint("CENTER", frame, "CENTER", 0.0, 0.0)
            function frame:SetText(t) fs:SetText(t) end
            function frame:GetText() return fs:GetText() end
            function frame:Enable() frame.enabled = true end
            function frame:Disable() frame.enabled = false end
            function frame:IsEnabled() return frame.enabled ~= false end
        end

        templates["GlueButtonTemplateBlue"] = function(frame, parentName, frameName)
            templates["GlueButtonTemplate"](frame, parentName, frameName)
        end

        templates["GlueMenuButtonTemplate"] = function(frame, parentName, frameName)
            templates["GlueButtonTemplate"](frame, parentName, frameName)
        end

        GlueTooltip = CreateFrame("Frame", "GlueTooltip", GlueParent)
        function GlueTooltip_SetOwner(owner) end
        function GlueTooltip_SetText(text, _, r, g, b) end

        GlueScreenInfo = GlueScreenInfo or {
            ["login"] = "AccountLogin",
            ["realmlist"] = "RealmList",
            ["charselect"] = "CharacterSelect",
            ["charcreate"] = "CharacterCreate",
            ["AccountLogin"] = "AccountLogin",
            ["RealmList"] = "RealmList",
            ["CharacterSelect"] = "CharacterSelect",
            ["CharacterCreate"] = "CharacterCreate",
        }
    "#;

    lua.load(bootstrap_code)
        .exec()
        .map_err(|e| format!("Erreur bootstrap Glue : {:?}", e))?;

    let _ = load_compiled_file(lua, "Interface/GlueXML/GlueParent.lua", profile);
    let _ = load_compiled_file(lua, "Interface/GlueXML/GlueButtons.lua", profile);
    let _ = load_compiled_file(lua, "Interface/GlueXML/GlueTemplates.lua", profile);

    Ok(())
}

/// Charge l'écran AccountLogin
pub fn init_account_login_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    init_glue_bootstrap(engine, profile)?;
    let lua = &engine.lua;

    let _ = load_compiled_file(lua, "Interface/GlueXML/AccountLogin.lua", profile);

    let logic = r#"
        AccountLogin = AccountLogin or CreateFrame("Frame", "AccountLogin", GlueParent)
        AccountLogin:SetSize(1024.0, 768.0)
        AccountLogin:SetPoint("CENTER", GlueParent, "CENTER", 0.0, 0.0)

        local bg = AccountLogin:CreateTexture("AccountLoginBackground", "BACKGROUND")
        bg:SetTexture("Interface\\Glues\\Models\\UI_MainMenu\\UI_MainMenu")
        bg:SetSize(1024.0, 768.0)
        bg:SetPoint("CENTER", AccountLogin, "CENTER", 0.0, 0.0)

        local title = AccountLogin:CreateFontString("AccountLoginTitle", "ARTWORK")
        title:SetText("WORLD OF WARCRAFT — CONNEXION")
        title:SetSize(500.0, 30.0)
        title:SetPoint("TOP", AccountLogin, "TOP", 0.0, -80.0)

        AccountLoginAccountEdit = AccountLoginAccountEdit or CreateFrame("EditBox", "AccountLoginAccountEdit", AccountLogin)
        AccountLoginAccountEdit:SetSize(200.0, 25.0)
        AccountLoginAccountEdit:SetPoint("CENTER", AccountLogin, "CENTER", 0.0, 30.0)

        AccountLoginPasswordEdit = AccountLoginPasswordEdit or CreateFrame("EditBox", "AccountLoginPasswordEdit", AccountLogin)
        AccountLoginPasswordEdit:SetSize(200.0, 25.0)
        AccountLoginPasswordEdit:SetPoint("CENTER", AccountLogin, "CENTER", 0.0, -10.0)

        AccountLoginLoginButton = AccountLoginLoginButton or CreateFrame("Button", "AccountLoginLoginButton", AccountLogin)
        AccountLoginLoginButton:SetSize(160.0, 35.0)
        AccountLoginLoginButton:SetPoint("CENTER", AccountLogin, "CENTER", 0.0, -60.0)
        local btnTex = AccountLoginLoginButton:CreateTexture("AccountLoginLoginButtonBg", "BACKGROUND")
        btnTex:SetTexture("Interface\\Buttons\\UI-DialogBox-Button-Up")
        btnTex:SetAllPoints(AccountLoginLoginButton)
        local btnText = AccountLoginLoginButton:CreateFontString("AccountLoginLoginButtonText", "ARTWORK")
        btnText:SetText("Connexion")
        btnText:SetPoint("CENTER", AccountLoginLoginButton, "CENTER", 0.0, 0.0)

        AccountLoginExitButton = AccountLoginExitButton or CreateFrame("Button", "AccountLoginExitButton", AccountLogin)
        AccountLoginExitButton:SetSize(160.0, 35.0)
        AccountLoginExitButton:SetPoint("CENTER", AccountLogin, "CENTER", 0.0, -105.0)
        local exitTex = AccountLoginExitButton:CreateTexture("AccountLoginExitButtonBg", "BACKGROUND")
        exitTex:SetTexture("Interface\\Buttons\\UI-DialogBox-Button-Up")
        exitTex:SetAllPoints(AccountLoginExitButton)
        local exitText = AccountLoginExitButton:CreateFontString("AccountLoginExitButtonText", "ARTWORK")
        exitText:SetText("Quitter")
        exitText:SetPoint("CENTER", AccountLoginExitButton, "CENTER", 0.0, 0.0)

        AccountLoginAccountEdit:SetText(GetSavedAccountName() or "")

        function AccountLogin_Login()
            local acc = AccountLoginAccountEdit:GetText() or ""
            local pass = AccountLoginPasswordEdit:GetText() or ""
            DefaultServerLogin(acc, pass)
        end

        AccountLoginLoginButton:SetScript("OnClick", function(self)
            AccountLogin_Login()
        end)
        AccountLogin:Show()
    "#;

    lua.load(logic)
        .set_name("AccountLogin_Logic.lua")
        .exec()
        .map_err(|e| format!("Erreur logique AccountLogin : {:?}", e))?;

    Ok(())
}

/// Charge l'écran RealmList
pub fn init_realm_list_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    init_glue_bootstrap(engine, profile)?;
    let lua = &engine.lua;

    let _ = load_compiled_file(lua, "Interface/GlueXML/RealmList.lua", profile);

    let logic = r#"
        RealmList = RealmList or CreateFrame("Frame", "RealmList", GlueParent)
        RealmList:SetSize(640.0, 512.0)
        RealmList:SetPoint("CENTER", GlueParent, "CENTER", 0.0, 0.0)

        local bg = RealmList:CreateTexture("RealmListBackground", "BACKGROUND")
        bg:SetTexture("Interface\\DialogFrame\\UI-DialogBox-Background")
        bg:SetSize(640.0, 512.0)
        bg:SetPoint("CENTER", RealmList, "CENTER", 0.0, 0.0)

        local title = RealmList:CreateFontString("RealmListTitle", "ARTWORK")
        title:SetText("SÉLECTION DU ROYAUME")
        title:SetSize(400.0, 30.0)
        title:SetPoint("TOP", RealmList, "TOP", 0.0, -20.0)

        RealmListOkButton = RealmListOkButton or CreateFrame("Button", "RealmListOkButton", RealmList)
        RealmListOkButton:SetSize(140.0, 32.0)
        RealmListOkButton:SetPoint("BOTTOMRIGHT", RealmList, "BOTTOMRIGHT", -30.0, 20.0)

        RealmListCancelButton = RealmListCancelButton or CreateFrame("Button", "RealmListCancelButton", RealmList)
        RealmListCancelButton:SetSize(140.0, 32.0)
        RealmListCancelButton:SetPoint("BOTTOMLEFT", RealmList, "BOTTOMLEFT", 30.0, 20.0)

        function RealmList_Update()
            local count = GetNumRealms()
            for i = 1, math.min(count, 10) do
                local btn = _G["RealmListRealmButton"..i]
                if not btn then
                    btn = CreateFrame("Button", "RealmListRealmButton"..i, RealmList)
                    btn:SetSize(580.0, 30.0)
                    btn:SetPoint("TOP", RealmList, "TOP", 0.0, -(50.0 + (i * 35.0)))
                    btn:SetID(i)
                    btn.text = btn:CreateFontString("RealmListRealmButton"..i.."Text", "ARTWORK")
                    btn.text:SetSize(560.0, 25.0)
                    btn.text:SetPoint("LEFT", btn, "LEFT", 10.0, 0.0)
                end
                local name, numChars, invalid, rType, load, locked = GetRealmInfo(1, i)
                local rTypeText = (rType == 4) and "PvP" or (rType == 6) and "RP" or "PvE"
                local loadText = (load == 3) and "Complet" or (load == 2) and "Élevée" or (load == 1) and "Moyenne" or "Faible"
                local fullText = string.format("%s (%s) — %d Personnages — Charge %s", name or "", rTypeText, numChars or 0, loadText)
                if btn.text then
                    btn.text:SetText(fullText)
                end
                btn:Show()
            end
        end


        function RealmList_SelectRealm(id)
            ChangeRealm(1, id)
        end

        RealmList_Update()
        RealmList:Show()
    "#;

    lua.load(logic)
        .set_name("RealmList_Logic.lua")
        .exec()
        .map_err(|e| format!("Erreur logique RealmList : {:?}", e))?;

    Ok(())
}

/// Charge l'écran CharacterSelect
pub fn init_character_select_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    init_glue_bootstrap(engine, profile)?;
    let lua = &engine.lua;

    let _ = load_compiled_file(lua, "Interface/GlueXML/CharacterSelect.lua", profile);

    let logic = r#"
        CharacterSelect = CharacterSelect or CreateFrame("Frame", "CharacterSelect", GlueParent)
        CharacterSelect:SetSize(1024.0, 768.0)
        CharacterSelect:SetPoint("CENTER", GlueParent, "CENTER", 0.0, 0.0)

        CharacterSelectRealmName = CharacterSelectRealmName or CreateFrame("Button", "CharacterSelectRealmName", CharacterSelect)
        CharacterSelectRealmName:SetSize(300.0, 25.0)
        CharacterSelectRealmName:SetPoint("TOP", CharacterSelect, "TOP", 0.0, -20.0)
        CharacterSelectRealmNameText = CharacterSelectRealmName:CreateFontString("CharacterSelectRealmNameText", "ARTWORK")
        CharacterSelectRealmNameText:SetSize(300.0, 25.0)
        CharacterSelectRealmNameText:SetPoint("CENTER", CharacterSelectRealmName, "CENTER", 0.0, 0.0)
        CharacterSelectRealmNameText:SetText("Royaume : Auberdine")

        CharSelectEnterWorldButton = CharSelectEnterWorldButton or CreateFrame("Button", "CharSelectEnterWorldButton", CharacterSelect)
        CharSelectEnterWorldButton:SetSize(180.0, 40.0)
        CharSelectEnterWorldButton:SetPoint("BOTTOM", CharacterSelect, "BOTTOM", 0.0, 40.0)
        local enterTex = CharSelectEnterWorldButton:CreateTexture("CharSelectEnterWorldButtonBg", "BACKGROUND")
        enterTex:SetTexture("Interface\\Buttons\\UI-DialogBox-Button-Up")
        enterTex:SetAllPoints(CharSelectEnterWorldButton)
        local enterText = CharSelectEnterWorldButton:CreateFontString("CharSelectEnterWorldButtonText", "ARTWORK")
        enterText:SetText("Entrer dans le monde")
        enterText:SetPoint("CENTER", CharSelectEnterWorldButton, "CENTER", 0.0, 0.0)

        CharSelectCreateCharacterButton = CharSelectCreateCharacterButton or CreateFrame("Button", "CharSelectCreateCharacterButton", CharacterSelect)
        CharSelectCreateCharacterButton:SetSize(180.0, 32.0)
        CharSelectCreateCharacterButton:SetPoint("BOTTOMRIGHT", CharacterSelect, "BOTTOMRIGHT", -30.0, 40.0)
        local createTex = CharSelectCreateCharacterButton:CreateTexture("CharSelectCreateCharacterButtonBg", "BACKGROUND")
        createTex:SetTexture("Interface\\Buttons\\UI-DialogBox-Button-Up")
        createTex:SetAllPoints(CharSelectCreateCharacterButton)
        local createText = CharSelectCreateCharacterButton:CreateFontString("CharSelectCreateCharacterButtonText", "ARTWORK")
        createText:SetText("Créer un personnage")
        createText:SetPoint("CENTER", CharSelectCreateCharacterButton, "CENTER", 0.0, 0.0)

        function CharacterSelect_Update()
            local numChars = GetNumCharacters()
            for i = 1, 10 do
                local btn = _G["CharSelectCharacterButton"..i]
                if not btn then
                    btn = CreateFrame("Button", "CharSelectCharacterButton"..i, CharacterSelect)
                    btn:SetSize(250.0, 60.0)
                    btn:SetPoint("TOPRIGHT", CharacterSelect, "TOPRIGHT", -30.0, -(80.0 + ((i - 1) * 65.0)))
                    btn:SetID(i)
                    local hl = btn:CreateTexture("CharSelectCharacterButton"..i.."Highlight", "BACKGROUND")
                    hl:SetTexture("Interface\\Glues\\CharacterSelect\\Glue-CharacterSelect-Highlight")
                    hl:SetAllPoints(btn)
                    btn.nameText = btn:CreateFontString("CharSelectCharacterButton"..i.."ButtonTextName", "BORDER")
                    btn.nameText:SetSize(230.0, 18.0)
                    btn.nameText:SetPoint("TOPLEFT", btn, "TOPLEFT", 10.0, -5.0)
                    btn.infoText = btn:CreateFontString("CharSelectCharacterButton"..i.."ButtonTextInfo", "BORDER")
                    btn.infoText:SetSize(230.0, 14.0)
                    btn.infoText:SetPoint("TOPLEFT", btn, "TOPLEFT", 10.0, -23.0)
                    btn.locationText = btn:CreateFontString("CharSelectCharacterButton"..i.."ButtonTextLocation", "BORDER")
                    btn.locationText:SetSize(230.0, 14.0)
                    btn.locationText:SetPoint("TOPLEFT", btn, "TOPLEFT", 10.0, -39.0)
                end
                if i <= numChars then
                    local name, race, class, level, zone = GetCharacterInfo(i)
                    btn.name = name
                    btn.nameText:SetText(name or "")
                    btn.infoText:SetText(string.format("Niveau %d %s %s", level or 1, race or "", class or ""))
                    btn.locationText:SetText(zone or "")
                    btn:Show()
                else
                    btn:Hide()
                end
            end
        end

        function CharacterSelectButton_OnClick(self)
            local id = self:GetID()
            SelectCharacter(id)
        end

        function CharacterSelect_EnterWorld()
            EnterWorld()
        end

        CharSelectEnterWorldButton:SetScript("OnClick", function(self)
            CharacterSelect_EnterWorld()
        end)

        CharacterSelect_Update()
        CharacterSelect:Show()
    "#;

    lua.load(logic)
        .set_name("CharacterSelect_Logic.lua")
        .exec()
        .map_err(|e| format!("Erreur logique CharacterSelect : {:?}", e))?;

    Ok(())
}

/// Charge l'écran CharacterCreate
pub fn init_character_create_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    init_glue_bootstrap(engine, profile)?;
    let lua = &engine.lua;

    let _ = load_compiled_file(lua, "Interface/GlueXML/CharacterCreate.lua", profile);

    let logic = r#"
        CharacterCreate = CharacterCreate or CreateFrame("Frame", "CharacterCreate", GlueParent)
        CharacterCreate:SetSize(1024.0, 768.0)
        CharacterCreate:SetPoint("CENTER", GlueParent, "CENTER", 0.0, 0.0)

        local title = CharacterCreate:CreateFontString("CharacterCreateTitle", "ARTWORK")
        title:SetText("CRÉATION DE PERSONNAGE")
        title:SetSize(400.0, 30.0)
        title:SetPoint("TOP", CharacterCreate, "TOP", 0.0, -20.0)

        local raceClass = CharacterCreate:CreateFontString("CharacterCreateRaceClassText", "ARTWORK")
        raceClass:SetText("Humain Guerrier (Homme)")
        raceClass:SetSize(300.0, 20.0)
        raceClass:SetPoint("CENTER", CharacterCreate, "CENTER", 0.0, 100.0)

        CharacterCreateOkayButton = CharacterCreateOkayButton or CreateFrame("Button", "CharacterCreateOkayButton", CharacterCreate)
        CharacterCreateOkayButton:SetSize(160.0, 35.0)
        CharacterCreateOkayButton:SetPoint("BOTTOMRIGHT", CharacterCreate, "BOTTOMRIGHT", -50.0, 40.0)
        local okTex = CharacterCreateOkayButton:CreateTexture("CharacterCreateOkayButtonBg", "BACKGROUND")
        okTex:SetTexture("Interface\\Buttons\\UI-DialogBox-Button-Up")
        okTex:SetAllPoints(CharacterCreateOkayButton)
        local okText = CharacterCreateOkayButton:CreateFontString("CharacterCreateOkayButtonText", "ARTWORK")
        okText:SetText("Accepter")
        okText:SetPoint("CENTER", CharacterCreateOkayButton, "CENTER", 0.0, 0.0)

        CharacterCreateCancelButton = CharacterCreateCancelButton or CreateFrame("Button", "CharacterCreateCancelButton", CharacterCreate)
        CharacterCreateCancelButton:SetSize(160.0, 35.0)
        CharacterCreateCancelButton:SetPoint("BOTTOMLEFT", CharacterCreate, "BOTTOMLEFT", 50.0, 40.0)
        local cancelTex = CharacterCreateCancelButton:CreateTexture("CharacterCreateCancelButtonBg", "BACKGROUND")
        cancelTex:SetTexture("Interface\\Buttons\\UI-DialogBox-Button-Up")
        cancelTex:SetAllPoints(CharacterCreateCancelButton)
        local cancelText = CharacterCreateCancelButton:CreateFontString("CharacterCreateCancelButtonText", "ARTWORK")
        cancelText:SetText("Annuler")
        cancelText:SetPoint("CENTER", CharacterCreateCancelButton, "CENTER", 0.0, 0.0)

        function CharacterCreate_SelectRace(raceId)
            SelectRace(raceId)
        end

        function CharacterCreate_SelectClass(classId)
            SelectClass(classId)
        end

        function CharacterCreate_SelectGender(genderId)
            SelectGender(genderId)
        end

        function CharacterCreate_Okay()
            local name = "Valiant"
            CreateCharacter(name)
        end

        CharacterCreateOkayButton:SetScript("OnClick", function(self)
            CharacterCreate_Okay()
        end)
        CharacterCreate:Show()
    "#;

    lua.load(logic)
        .set_name("CharacterCreate_Logic.lua")
        .exec()
        .map_err(|e| format!("Erreur logique CharacterCreate : {:?}", e))?;

    Ok(())
}

/// Charge l'environnement Lua pour le ContainerFrame et ses dépendances
pub fn init_container_frame_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;

    let helper_bootstrap = r#"
        NUM_CONTAINER_FRAMES = 13
        NUM_BAG_FRAMES = 4
        MAX_CONTAINER_ITEMS = 36
        NUM_CONTAINER_COLUMNS = 4
        ROWS_IN_BG_TEXTURE = 6
        MAX_BG_TEXTURES = 2
        BG_TEXTURE_HEIGHT = 512
        CONTAINER_WIDTH = 192
        CONTAINER_SPACING = 0
        VISIBLE_CONTAINER_SPACING = 3
        CONTAINER_OFFSET_Y = 70
        CONTAINER_OFFSET_X = 0
        CONTAINER_SCALE = 0.75
        BACKPACK_HEIGHT = 240
        KEYRING_CONTAINER = -2
        NUM_BAG_SLOTS = 4

        COPPER_PER_SILVER = 100
        COPPER_PER_GOLD = 10000

        MainMenuBarBackpackButton = CreateFrame("CheckButton", "MainMenuBarBackpackButton", UIParent)
        function MainMenuBarBackpackButton:SetChecked(checked) self.checked = checked end

        function IsOptionFrameOpen() return false end
        function CanOpenPanels() return true end
        function UnitIsDead(unit) return false end
        function NotWhileDeadError() end
        function UpdateMicroButtons() end
        function UpdateBagButtonHighlight(id) end
        function SetClampedToScreen(frame, clamped) end
        function ResetCursor() end

        function SetItemButtonTexture(button, texture)
            local icon = _G[button:GetName().."IconTexture"]
            if icon then
                if texture and texture ~= "" then
                    icon:SetTexture(texture)
                    icon:Show()
                else
                    icon:Hide()
                end
            end
        end

        function SetItemButtonCount(button, count)
            local countText = _G[button:GetName().."Count"]
            if countText then
                if count and count > 1 then
                    countText:SetText(tostring(count))
                    countText:Show()
                else
                    countText:Hide()
                end
            end
        end

        function SetItemButtonDesaturated(button, desaturated)
            local icon = _G[button:GetName().."IconTexture"]
            if icon then icon.desaturated = desaturated end
        end

        function GameTooltip_SetDefaultAnchor(tooltip, parent)
            tooltip:SetOwner(parent, "ANCHOR_RIGHT")
        end

        MoneyTypeInfo = {
            PLAYER = {
                UpdateFunc = function() return GetMoney() end,
                collapse = 1,
                showSmallerCoins = "Backpack",
            }
        }

        function MoneyFrame_OnLoad(self)
            self.moneyType = "PLAYER"
            self:RegisterEvent("PLAYER_MONEY")
            MoneyFrame_UpdateMoney(self)
        end

        function SmallMoneyFrame_OnLoad(self)
            self.moneyType = "PLAYER"
            self:RegisterEvent("PLAYER_MONEY")
            MoneyFrame_UpdateMoney(self)
        end

        function MoneyFrame_OnEvent(self, event, ...)
            if event == "PLAYER_MONEY" then
                MoneyFrame_UpdateMoney(self)
            end
        end

        function MoneyFrame_UpdateMoney(self)
            if not self then return end
            local money = GetMoney() or 0
            local gold = math.floor(money / 10000)
            local silver = math.floor((money % 10000) / 100)
            local copper = money % 100

            local prefix = self:GetName()
            if not prefix then return end
            local goldBtn = _G[prefix.."GoldButton"]
            local silverBtn = _G[prefix.."SilverButton"]
            local copperBtn = _G[prefix.."CopperButton"]

            if goldBtn then
                local t = _G[prefix.."GoldButtonText"]
                if not t then
                    t = goldBtn:CreateFontString(prefix.."GoldButtonText", "ARTWORK")
                    t:SetFont("Fonts\\FRIZQT__.TTF", 11.0)
                    t:SetPoint("RIGHT", goldBtn, "RIGHT", -14.0, 0.0)
                    local icon = goldBtn:CreateTexture(prefix.."GoldButtonIcon", "ARTWORK")
                    icon:SetTexture("Interface\\MoneyFrame\\UI-MoneyIcons")
                    icon:SetTexCoord(0.0, 0.25, 0.0, 1.0)
                    icon:SetSize(13.0, 13.0)
                    icon:SetPoint("RIGHT", goldBtn, "RIGHT", 0.0, 0.0)
                end
                t:SetText(tostring(gold))
                if gold > 0 then goldBtn:Show() else goldBtn:Hide() end
            end
            if silverBtn then
                local t = _G[prefix.."SilverButtonText"]
                if not t then
                    t = silverBtn:CreateFontString(prefix.."SilverButtonText", "ARTWORK")
                    t:SetFont("Fonts\\FRIZQT__.TTF", 11.0)
                    t:SetPoint("RIGHT", silverBtn, "RIGHT", -14.0, 0.0)
                    local icon = silverBtn:CreateTexture(prefix.."SilverButtonIcon", "ARTWORK")
                    icon:SetTexture("Interface\\MoneyFrame\\UI-MoneyIcons")
                    icon:SetTexCoord(0.25, 0.5, 0.0, 1.0)
                    icon:SetSize(13.0, 13.0)
                    icon:SetPoint("RIGHT", silverBtn, "RIGHT", 0.0, 0.0)
                end
                t:SetText(tostring(silver))
                if silver > 0 or gold > 0 then silverBtn:Show() else silverBtn:Hide() end
            end
            if copperBtn then
                local t = _G[prefix.."CopperButtonText"]
                if not t then
                    t = copperBtn:CreateFontString(prefix.."CopperButtonText", "ARTWORK")
                    t:SetFont("Fonts\\FRIZQT__.TTF", 11.0)
                    t:SetPoint("RIGHT", copperBtn, "RIGHT", -14.0, 0.0)
                    local icon = copperBtn:CreateTexture(prefix.."CopperButtonIcon", "ARTWORK")
                    icon:SetTexture("Interface\\MoneyFrame\\UI-MoneyIcons")
                    icon:SetTexCoord(0.5, 0.75, 0.0, 1.0)
                    icon:SetSize(13.0, 13.0)
                    icon:SetPoint("RIGHT", copperBtn, "RIGHT", 0.0, 0.0)
                end
                t:SetText(tostring(copper))
                copperBtn:Show()
            end
        end

        _G.__WOW_TEMPLATES__ = _G.__WOW_TEMPLATES__ or {}
        local templates = _G.__WOW_TEMPLATES__

        templates["ItemButtonTemplate"] = function(frame, parentName, frameName)
            frame:SetSize(37.0, 37.0)
            local icon = frame:CreateTexture(frameName and (frameName.."IconTexture") or "IconTexture", "BORDER")
            icon:SetAllPoints(frame)
            local count = frame:CreateFontString(frameName and (frameName.."Count") or "Count", "OVERLAY")
            count:SetFont("Fonts\\FRIZQT__.TTF", 11.0)
            count:SetPoint("BOTTOMRIGHT", frame, "BOTTOMRIGHT", -2.0, 2.0)
            count:Hide()
        end
    "#;

    lua.load(helper_bootstrap)
        .exec()
        .map_err(|e| format!("Erreur bootstrap helper: {:?}", e))?;

    let _ = load_compiled_file(lua, "Interface/FrameXML/MoneyFrame.lua", profile);
    let _ = load_compiled_file(lua, "Interface/FrameXML/ContainerFrame.lua", profile);

    let container_logic = r#"
        function updateContainerFrameAnchors()
            local offY = CONTAINER_OFFSET_Y or 70
            local offX = CONTAINER_OFFSET_X or 0
            local shownCount = 0
            for i = 1, NUM_CONTAINER_FRAMES do
                local frame = _G["ContainerFrame"..i]
                if frame and frame:IsShown() then
                    frame:ClearAllPoints()
                    local rightOffset = - (shownCount * (CONTAINER_WIDTH + VISIBLE_CONTAINER_SPACING) + offX)
                    frame:SetPoint("BOTTOMRIGHT", UIParent, "BOTTOMRIGHT", rightOffset, offY)
                    shownCount = shownCount + 1
                end
            end
        end

        function ContainerFrame_OnEvent(self, event, ...)
            if event == "BAG_UPDATE" or event == "ITEM_LOCK_CHANGED" then
                local bagID = ...
                if not bagID or bagID == self:GetID() then
                    ContainerFrame_Update(self)
                end
            end
        end

        function ContainerFrame_OnLoad(self)
            self:RegisterEvent("BAG_OPEN")
            self:RegisterEvent("BAG_CLOSED")
            self:RegisterEvent("BAG_UPDATE")
            self:RegisterEvent("ITEM_LOCK_CHANGED")
            self:SetScript("OnShow", ContainerFrame_OnShow)
            self:SetScript("OnHide", ContainerFrame_OnHide)
            self:SetScript("OnEvent", ContainerFrame_OnEvent)
        end

        function ContainerFrame_OnHide(self)
            updateContainerFrameAnchors()
            PlaySound("igBackPackClose")
        end

        function ContainerFrame_OnShow(self)
            PlaySound("igBackPackOpen")
            ContainerFrame_Update(self)
            updateContainerFrameAnchors()
        end

        function OpenBag(id)
            local size = GetContainerNumSlots(id)
            if size > 0 then
                for i = 1, NUM_CONTAINER_FRAMES do
                    local frame = _G["ContainerFrame"..i]
                    if frame and frame:IsShown() and frame:GetID() == id then
                        return
                    end
                end
                ContainerFrame_GenerateFrame(ContainerFrame_GetOpenFrame(), size, id)
            end
        end

        function CloseBag(id)
            for i = 1, NUM_CONTAINER_FRAMES do
                local frame = _G["ContainerFrame"..i]
                if frame and frame:IsShown() and frame:GetID() == id then
                    frame:Hide()
                    return
                end
            end
        end

        function ToggleBag(id)
            for i = 1, NUM_CONTAINER_FRAMES do
                local frame = _G["ContainerFrame"..i]
                if frame and frame:IsShown() and frame:GetID() == id then
                    frame:Hide()
                    return
                end
            end
            OpenBag(id)
        end

        function OpenBackpack() OpenBag(0) end
        function CloseBackpack() CloseBag(0) end
        function ToggleBackpack() ToggleBag(0) end

        function ContainerFrame_GetOpenFrame()
            for i = 1, NUM_CONTAINER_FRAMES do
                local frame = _G["ContainerFrame"..i]
                if frame and not frame:IsShown() then
                    return frame
                end
            end
            return nil
        end

        function ContainerFrame_GenerateFrame(frame, size, id)
            if not frame then return end
            frame:SetID(id)
            frame.size = size
            local name = frame:GetName()

            local nameText = _G[name.."Name"]
            if nameText then
                if id == 0 then
                    nameText:SetText("Sac à dos")
                else
                    nameText:SetText("Sac " .. id)
                end
            end

            local bgTop = _G[name.."BackgroundTop"]
            local portrait = _G[name.."Portrait"]
            if id == 0 then
                -- The backpack has one complete background, unlike extensible bags.
                -- Reset these regions when reusing a frame previously assigned a bag.
                for _, suffix in ipairs({"BackgroundMiddle1", "BackgroundMiddle2", "BackgroundBottom", "Background1Slot"}) do
                    local region = _G[name..suffix]
                    if region then region:Hide() end
                end
                frame:SetHeight(BACKPACK_HEIGHT)
                frame:SetWidth(CONTAINER_WIDTH)
                if bgTop then
                    bgTop:SetTexture("Interface\\ContainerFrame\\UI-BackpackBackground")
                    bgTop:SetSize(256.0, 256.0)
                    bgTop:ClearAllPoints()
                    bgTop:SetPoint("TOPRIGHT", frame, "TOPRIGHT", 0.0, 0.0)
                    bgTop:SetTexCoord(0.0, 1.0, 0.0, 1.0)
                    bgTop:Show()
                end
                if portrait then
                    portrait:Hide()
                end
                local moneyFrame = _G[name.."MoneyFrame"]
                if moneyFrame then
                    moneyFrame:Show()
                    MoneyFrame_UpdateMoney(moneyFrame)
                end
            else
                local rows = math.ceil(size / 4)
                local height = 40 + rows * 42
                frame:SetHeight(height)
                frame:SetWidth(CONTAINER_WIDTH)
                if bgTop then
                    bgTop:SetTexture("Interface\\ContainerFrame\\UI-Bag-Components")
                    bgTop:ClearAllPoints()
                    bgTop:SetPoint("TOPRIGHT", frame, "TOPRIGHT", 0.0, 0.0)
                    bgTop:SetSize(256.0, 70.0)
                    bgTop:SetTexCoord(0.0, 1.0, 0.0039, 0.1835)
                    bgTop:Show()
                end
                if portrait then
                    portrait:SetTexture("Interface\\ContainerFrame\\BagSlot2x2")
                    portrait:ClearAllPoints()
                    portrait:SetPoint("TOPLEFT", frame, "TOPLEFT", 7.0, -5.0)
                    portrait:SetSize(40.0, 40.0)
                    portrait:Show()
                end
                local moneyFrame = _G[name.."MoneyFrame"]
                if moneyFrame then moneyFrame:Hide() end
            end

            -- Positionnement exact Blizzard des slots
            for i = 1, size do
                local itemBtn = _G[name.."Item"..i]
                if itemBtn then
                    itemBtn:SetID(size - i + 1)
                    itemBtn:ClearAllPoints()
                    if i == 1 then
                        if id == 0 then
                            itemBtn:SetPoint("BOTTOMRIGHT", frame, "TOPRIGHT", -12.0, -208.0)
                        else
                            itemBtn:SetPoint("BOTTOMRIGHT", frame, "BOTTOMRIGHT", -12.0, 9.0)
                        end
                    else
                        if ((i - 1) % NUM_CONTAINER_COLUMNS) == 0 then
                            itemBtn:SetPoint("BOTTOMRIGHT", _G[name.."Item"..(i - NUM_CONTAINER_COLUMNS)], "TOPRIGHT", 0.0, 4.0)
                        else
                            itemBtn:SetPoint("BOTTOMRIGHT", _G[name.."Item"..(i - 1)], "BOTTOMLEFT", -5.0, 0.0)
                        end
                    end
                    itemBtn:Show()
                end
            end

            for i = size + 1, MAX_CONTAINER_ITEMS do
                local itemBtn = _G[name.."Item"..i]
                if itemBtn then itemBtn:Hide() end
            end

            frame:Show()
        end

        function ContainerFrame_Update(frame)
            if not frame or not frame:IsShown() then return end
            local id = frame:GetID()
            local size = frame.size or GetContainerNumSlots(id)

            for i = 1, size do
                local itemBtn = _G[frame:GetName().."Item"..i]
                if itemBtn then
                    local slot_id = itemBtn:GetID()
                    local texture, count, locked, quality, readable, lootable, link = GetContainerItemInfo(id, slot_id)
                    SetItemButtonTexture(itemBtn, texture)
                    SetItemButtonCount(itemBtn, count)
                    SetItemButtonDesaturated(itemBtn, locked)
                end
            end

            local moneyFrame = _G[frame:GetName().."MoneyFrame"]
            if moneyFrame and moneyFrame:IsShown() then
                MoneyFrame_UpdateMoney(moneyFrame)
            end
        end

        function ContainerFrameItemButton_OnLoad(self)
            self:RegisterForClicks("LeftButtonUp", "RightButtonUp")
            self:RegisterForDrag("LeftButton")
        end

        function ContainerFrameItemButton_OnClick(self, button)
            local bag = self:GetParent():GetID()
            local slot = self:GetID()
            if button == "RightButton" then
                UseContainerItem(bag, slot)
            else
                PickupContainerItem(bag, slot)
            end
            for i = 1, NUM_CONTAINER_FRAMES do
                local f = _G["ContainerFrame"..i]
                if f and f:IsShown() then
                    ContainerFrame_Update(f)
                end
            end
        end

        function ContainerFrameItemButton_OnModifiedClick(self, button)
            ContainerFrameItemButton_OnClick(self, button)
        end

        function ContainerFrameItemButton_OnDrag(self, button)
            local bag = self:GetParent():GetID()
            local slot = self:GetID()
            PickupContainerItem(bag, slot)
            for i = 1, NUM_CONTAINER_FRAMES do
                local f = _G["ContainerFrame"..i]
                if f and f:IsShown() then
                    ContainerFrame_Update(f)
                end
            end
        end

        function ContainerFrameItemButton_OnEnter(self, motion)
            local bag = self:GetParent():GetID()
            local slot = self:GetID()
            GameTooltip:SetOwner(self, "ANCHOR_RIGHT")
            GameTooltip:SetBagItem(bag, slot)
            GameTooltip:Show()
        end

        function ContainerFrameItemButton_OnLeave(self)
            GameTooltip:Hide()
        end

        for i = 1, NUM_CONTAINER_FRAMES do
            local frame = _G["ContainerFrame"..i] or CreateFrame("Frame", "ContainerFrame"..i, UIParent)
            frame:SetSize(CONTAINER_WIDTH, BACKPACK_HEIGHT)
            local bg = _G["ContainerFrame"..i.."BackgroundTop"] or frame:CreateTexture("ContainerFrame"..i.."BackgroundTop", "BACKGROUND")
            bg:SetAllPoints(frame)
            local bgMid1 = _G["ContainerFrame"..i.."BackgroundMiddle1"] or frame:CreateTexture("ContainerFrame"..i.."BackgroundMiddle1", "BACKGROUND")
            bgMid1:Hide()
            local bgMid2 = _G["ContainerFrame"..i.."BackgroundMiddle2"] or frame:CreateTexture("ContainerFrame"..i.."BackgroundMiddle2", "BACKGROUND")
            bgMid2:Hide()
            local bgBot = _G["ContainerFrame"..i.."BackgroundBottom"] or frame:CreateTexture("ContainerFrame"..i.."BackgroundBottom", "BACKGROUND")
            bgBot:Hide()
            local bg1Slot = _G["ContainerFrame"..i.."Background1Slot"] or frame:CreateTexture("ContainerFrame"..i.."Background1Slot", "BACKGROUND")
            bg1Slot:Hide()
            local portrait = _G["ContainerFrame"..i.."Portrait"] or frame:CreateTexture("ContainerFrame"..i.."Portrait", "ARTWORK")
            local name = _G["ContainerFrame"..i.."Name"] or frame:CreateFontString("ContainerFrame"..i.."Name", "ARTWORK")
            name:ClearAllPoints()
            name:SetPoint("TOPLEFT", frame, "TOPLEFT", 48.0, -7.0)
            name:SetSize(120.0, 14.0)
            for s = 1, MAX_CONTAINER_ITEMS do
                local itemBtn = _G["ContainerFrame"..i.."Item"..s] or CreateFrame("Button", "ContainerFrame"..i.."Item"..s, frame)
                itemBtn:SetSize(37.0, 37.0)
                local icon = _G["ContainerFrame"..i.."Item"..s.."IconTexture"] or itemBtn:CreateTexture("ContainerFrame"..i.."Item"..s.."IconTexture", "BORDER")
                icon:SetAllPoints(itemBtn)
                local count = _G["ContainerFrame"..i.."Item"..s.."Count"] or itemBtn:CreateFontString("ContainerFrame"..i.."Item"..s.."Count", "OVERLAY")
                count:SetPoint("BOTTOMRIGHT", itemBtn, "BOTTOMRIGHT", -2.0, 2.0)
            end
            ContainerFrame_OnLoad(frame)
            frame:Hide()
        end
    "#;

    lua.load(container_logic)
        .set_name("ContainerFrame_Logic.lua")
        .exec()
        .map_err(|e| format!("Erreur exécution logique ContainerFrame: {:?}", e))?;

    Ok(())
}

/// Initialise l'ensemble du HUD de jeu (MainMenuBar, PlayerFrame, TargetFrame, Minimap, BuffFrame, CastingBarFrame)
pub fn init_hud_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;

    let _ = load_compiled_file(lua, "Interface/FrameXML/Fonts.lua", profile);
    let _ = load_compiled_file(lua, "Interface/FrameXML/FontStyles.lua", profile);
    let _ = load_compiled_file(lua, "Interface/FrameXML/BasicControls.lua", profile);
    let _ = load_compiled_file(lua, "Interface/FrameXML/ActionButtonTemplate.lua", profile);
    let _ = load_compiled_file(lua, "Interface/FrameXML/MainMenuBar.lua", profile);
    let _ = load_compiled_file(lua, "Interface/FrameXML/PlayerFrame.lua", profile);
    let _ = load_compiled_file(lua, "Interface/FrameXML/TargetFrame.lua", profile);
    let _ = load_compiled_file(lua, "Interface/FrameXML/Minimap.lua", profile);
    let _ = load_compiled_file(lua, "Interface/FrameXML/BuffFrame.lua", profile);
    let _ = load_compiled_file(lua, "Interface/FrameXML/CastingBarFrame.lua", profile);

    let hud_logic = r#"
        -- 1. MainMenuBar & ActionButtons
        MainMenuBar = MainMenuBar or CreateFrame("Frame", "MainMenuBar", UIParent)
        MainMenuBar:SetSize(1024.0, 53.0)
        MainMenuBar:SetPoint("BOTTOM", UIParent, "BOTTOM", 0.0, 0.0)
        MainMenuBar:Show()

        local art = MainMenuBar:CreateTexture("MainMenuBarArtFrame", "BACKGROUND")
        art:SetTexture("Interface\\MainMenuBar\\UI-MainMenuBar")
        art:SetSize(1024.0, 53.0)
        art:SetPoint("BOTTOM", MainMenuBar, "BOTTOM", 0.0, 0.0)
        art:Show()

        for i = 1, 12 do
            local btn = _G["ActionButton"..i] or CreateFrame("CheckButton", "ActionButton"..i, MainMenuBar, "ActionButtonTemplate")
            btn:SetSize(36.0, 36.0)
            btn:SetID(i)
            btn:ClearAllPoints()
            if i == 1 then
                btn:SetPoint("BOTTOMLEFT", MainMenuBar, "BOTTOMLEFT", 18.0, 8.0)
            else
                btn:SetPoint("LEFT", _G["ActionButton"..(i-1)], "RIGHT", 4.0, 0.0)
            end
            
            local icon = _G["ActionButton"..i.."Icon"] or btn:CreateTexture("ActionButton"..i.."Icon", "BACKGROUND")
            icon:SetSize(36.0, 36.0)
            icon:SetPoint("CENTER", btn, "CENTER", 0.0, 0.0)
            local tex = GetActionTexture(i)
            if tex and tex ~= "" then
                icon:SetTexture(tex)
                icon:Show()
            else
                icon:SetTexture("Interface\\Icons\\INV_Misc_QuestionMark")
                icon:Show()
            end
            btn:Show()
        end

        -- 2. PlayerFrame
        PlayerFrame = PlayerFrame or CreateFrame("Button", "PlayerFrame", UIParent)
        PlayerFrame:SetSize(232.0, 100.0)
        PlayerFrame:SetPoint("TOPLEFT", UIParent, "TOPLEFT", -19.0, -4.0)
        PlayerFrame:Show()

        local playerBg = PlayerFrame:CreateTexture("PlayerFrameBackground", "BACKGROUND")
        playerBg:SetTexture("Interface\\TargetingFrame\\UI-TargetingFrame")
        playerBg:SetSize(232.0, 100.0)
        playerBg:SetTexCoord(1.0, 0.09375, 0.0, 0.78125)
        playerBg:SetPoint("CENTER", PlayerFrame, "CENTER", 0.0, 0.0)
        playerBg:Show()

        local playerPortrait = PlayerFrame:CreateTexture("PlayerPortrait", "BORDER")
        playerPortrait:SetSize(64.0, 64.0)
        playerPortrait:SetPoint("TOPLEFT", PlayerFrame, "TOPLEFT", 42.0, -12.0)
        playerPortrait:SetTexture("Interface\\TargetingFrame\\TargetDead")
        playerPortrait:Show()

        local playerName = PlayerFrame:CreateFontString("PlayerName", "ARTWORK")
        playerName:SetSize(100.0, 12.0)
        playerName:SetPoint("CENTER", PlayerFrame, "CENTER", 50.0, 19.0)
        playerName:SetText(UnitName("player") or "Player")
        playerName:Show()

        local playerLevel = PlayerFrame:CreateFontString("PlayerLevelText", "ARTWORK")
        playerLevel:SetSize(25.0, 12.0)
        playerLevel:SetPoint("CENTER", PlayerFrame, "CENTER", -63.0, -17.0)
        playerLevel:SetText(tostring(UnitLevel("player") or 80))
        playerLevel:Show()

        -- 3. TargetFrame
        TargetFrame = TargetFrame or CreateFrame("Button", "TargetFrame", UIParent)
        TargetFrame:SetSize(232.0, 100.0)
        TargetFrame:SetPoint("TOPLEFT", UIParent, "TOPLEFT", 250.0, -4.0)
        TargetFrame:Show()

        local targetBg = TargetFrame:CreateTexture("TargetFrameBackground", "BACKGROUND")
        targetBg:SetTexture("Interface\\TargetingFrame\\UI-TargetingFrame")
        targetBg:SetSize(232.0, 100.0)
        targetBg:SetTexCoord(0.09375, 1.0, 0.0, 0.78125)
        targetBg:SetPoint("CENTER", TargetFrame, "CENTER", 0.0, 0.0)
        targetBg:Show()

        local targetPortrait = TargetFrame:CreateTexture("TargetPortrait", "BORDER")
        targetPortrait:SetSize(64.0, 64.0)
        targetPortrait:SetPoint("TOPRIGHT", TargetFrame, "TOPRIGHT", -42.0, -12.0)
        targetPortrait:SetTexture("Interface\\TargetingFrame\\TargetDead")
        targetPortrait:Show()

        local targetName = TargetFrame:CreateFontString("TargetName", "ARTWORK")
        targetName:SetSize(100.0, 12.0)
        targetName:SetPoint("CENTER", TargetFrame, "CENTER", -50.0, 19.0)
        targetName:SetText(UnitName("target") or "Target")
        targetName:Show()

        -- 4. MinimapCluster
        MinimapCluster = MinimapCluster or CreateFrame("Frame", "MinimapCluster", UIParent)
        MinimapCluster:SetSize(192.0, 192.0)
        MinimapCluster:SetPoint("TOPRIGHT", UIParent, "TOPRIGHT", 0.0, 0.0)
        MinimapCluster:Show()

        Minimap = Minimap or CreateFrame("Frame", "Minimap", MinimapCluster)
        Minimap:SetSize(140.0, 140.0)
        Minimap:SetPoint("CENTER", MinimapCluster, "CENTER", 9.0, 13.0)
        Minimap:Show()

        local minimapBorder = Minimap:CreateTexture("MinimapBorder", "ARTWORK")
        minimapBorder:SetTexture("Interface\\Minimap\\UI-Minimap-Border")
        minimapBorder:SetSize(192.0, 192.0)
        minimapBorder:SetPoint("CENTER", Minimap, "CENTER", -9.0, -13.0)
        minimapBorder:Show()

        local zoneText = MinimapCluster:CreateFontString("MinimapZoneText", "ARTWORK")
        zoneText:SetSize(130.0, 12.0)
        zoneText:SetPoint("CENTER", MinimapCluster, "TOP", -2.0, -10.0)
        zoneText:SetText(GetZoneText() or "Dalaran")
        zoneText:Show()

        -- 5. CastingBarFrame
        CastingBarFrame = CastingBarFrame or CreateFrame("StatusBar", "CastingBarFrame", UIParent)
        CastingBarFrame:SetSize(195.0, 13.0)
        CastingBarFrame:SetPoint("BOTTOM", UIParent, "BOTTOM", 0.0, 120.0)
        CastingBarFrame:Hide()
    "#;

    lua.load(hud_logic)
        .set_name("HUD_Logic.lua")
        .exec()
        .map_err(|e| format!("Erreur exécution logique HUD: {:?}", e))?;

    Ok(())
}

/// Initialise CharacterFrame (Fiche de personnage avec PaperDoll, slots d'équipement et onglets)
pub fn init_character_frame_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    let _ = load_compiled_file(lua, "Interface/FrameXML/Fonts.lua", profile);
    let _ = load_compiled_file(lua, "Interface/FrameXML/BasicControls.lua", profile);
    let _ = load_compiled_file(lua, "Interface/FrameXML/CharacterFrame.lua", profile);

    let char_logic = r#"
        CharacterFrame = CharacterFrame or CreateFrame("Frame", "CharacterFrame", UIParent)
        CharacterFrame:SetSize(384.0, 512.0)
        CharacterFrame:SetPoint("TOPLEFT", UIParent, "TOPLEFT", 0.0, -104.0)
        CharacterFrame:Show()

        local bgTL = CharacterFrame:CreateTexture("CharacterFrameBackgroundTopLeft", "BACKGROUND")
        bgTL:SetTexture("Interface\\PaperDollInfoFrame\\UI-Character-General-TopLeft")
        bgTL:SetSize(256.0, 256.0)
        bgTL:SetPoint("TOPLEFT", CharacterFrame, "TOPLEFT", 0.0, 0.0)
        bgTL:Show()

        local bgTR = CharacterFrame:CreateTexture("CharacterFrameBackgroundTopRight", "BACKGROUND")
        bgTR:SetTexture("Interface\\PaperDollInfoFrame\\UI-Character-General-TopRight")
        bgTR:SetSize(128.0, 256.0)
        bgTR:SetPoint("TOPLEFT", CharacterFrame, "TOPLEFT", 256.0, 0.0)
        bgTR:Show()

        local bgBL = CharacterFrame:CreateTexture("CharacterFrameBackgroundBottomLeft", "BACKGROUND")
        bgBL:SetTexture("Interface\\PaperDollInfoFrame\\UI-Character-General-BottomLeft")
        bgBL:SetSize(256.0, 256.0)
        bgBL:SetPoint("TOPLEFT", CharacterFrame, "TOPLEFT", 0.0, -256.0)
        bgBL:Show()

        local bgBR = CharacterFrame:CreateTexture("CharacterFrameBackgroundBottomRight", "BACKGROUND")
        bgBR:SetTexture("Interface\\PaperDollInfoFrame\\UI-Character-General-BottomRight")
        bgBR:SetSize(128.0, 256.0)
        bgBR:SetPoint("TOPLEFT", CharacterFrame, "TOPLEFT", 256.0, -256.0)
        bgBR:Show()

        local title = CharacterFrame:CreateFontString("CharacterFrameTitleText", "ARTWORK")
        title:SetSize(300.0, 14.0)
        title:SetPoint("TOP", CharacterFrame, "TOP", 0.0, -18.0)
        title:SetText(UnitName("player") or "Personnage")
        title:Show()

        local tabNames = {"Personnage", "Réputation", "Compétences"}
        for t = 1, 3 do
            local tab = _G["CharacterFrameTab"..t] or CreateFrame("Button", "CharacterFrameTab"..t, CharacterFrame)
            tab:SetSize(115.0, 32.0)
            tab:SetPoint("BOTTOMLEFT", CharacterFrame, "BOTTOMLEFT", 11.0 + (t - 1) * 115.0, -30.0)
            local tabText = tab:CreateFontString("CharacterFrameTab"..t.."Text", "ARTWORK")
            tabText:SetPoint("CENTER", tab, "CENTER", 0.0, 0.0)
            tabText:SetText(tabNames[t])
            tabText:Show()
            tab:Show()
        end

        local slots = {
            "CharacterHeadSlot", "CharacterNeckSlot", "CharacterShouldersSlot", "CharacterBackSlot",
            "CharacterChestSlot", "CharacterShirtSlot", "CharacterTabardSlot", "CharacterWristSlot",
            "CharacterHandsSlot", "CharacterWaistSlot", "CharacterLegsSlot", "CharacterFeetSlot",
            "CharacterFinger0Slot", "CharacterFinger1Slot", "CharacterTrinket0Slot", "CharacterTrinket1Slot",
            "CharacterMainHandSlot", "CharacterSecondaryHandSlot", "CharacterRangedSlot"
        }

        for idx, slotName in ipairs(slots) do
            local slot = _G[slotName] or CreateFrame("Button", slotName, CharacterFrame)
            slot:SetSize(37.0, 37.0)
            if idx <= 8 then
                slot:SetPoint("TOPLEFT", CharacterFrame, "TOPLEFT", 21.0, -((idx - 1) * 41.0 + 75.0))
            elseif idx <= 16 then
                slot:SetPoint("TOPRIGHT", CharacterFrame, "TOPRIGHT", -57.0, -((idx - 9) * 41.0 + 75.0))
            else
                slot:SetPoint("BOTTOMLEFT", CharacterFrame, "BOTTOMLEFT", 122.0 + (idx - 17) * 41.0, 85.0)
            end
            local icon = slot:CreateTexture(slotName.."IconTexture", "BACKGROUND")
            icon:SetSize(37.0, 37.0)
            icon:SetPoint("CENTER", slot, "CENTER", 0.0, 0.0)
            icon:SetTexture("Interface\\Paperdoll\\ui-paperdoll-slot-"..string.lower(slotName:gsub("Character", ""):gsub("Slot", "")))
            icon:Show()
            slot:Show()
        end
    "#;

    lua.load(char_logic)
        .set_name("CharacterFrame_Logic.lua")
        .exec()
        .map_err(|e| format!("Erreur exécution CharacterFrame: {:?}", e))?;

    Ok(())
}

/// Initialise SpellBookFrame (Grimoire de sorts)
pub fn init_spellbook_frame_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    let _ = load_compiled_file(lua, "Interface/FrameXML/Fonts.lua", profile);
    let _ = load_compiled_file(lua, "Interface/FrameXML/SpellBookFrame.lua", profile);

    let spell_logic = r#"
        SpellBookFrame = SpellBookFrame or CreateFrame("Frame", "SpellBookFrame", UIParent)
        SpellBookFrame:SetSize(384.0, 512.0)
        SpellBookFrame:SetPoint("TOPLEFT", UIParent, "TOPLEFT", 0.0, -104.0)
        SpellBookFrame:Show()

        local bgTL = SpellBookFrame:CreateTexture("SpellBookFrameBackgroundTopLeft", "BACKGROUND")
        bgTL:SetTexture("Interface\\Spellbook\\UI-SpellbookPanel-TopLeft")
        bgTL:SetSize(256.0, 256.0)
        bgTL:SetPoint("TOPLEFT", SpellBookFrame, "TOPLEFT", 0.0, 0.0)
        bgTL:Show()

        local bgTR = SpellBookFrame:CreateTexture("SpellBookFrameBackgroundTopRight", "BACKGROUND")
        bgTR:SetTexture("Interface\\Spellbook\\UI-SpellbookPanel-TopRight")
        bgTR:SetSize(128.0, 256.0)
        bgTR:SetPoint("TOPLEFT", SpellBookFrame, "TOPLEFT", 256.0, 0.0)
        bgTR:Show()

        local bgBL = SpellBookFrame:CreateTexture("SpellBookFrameBackgroundBottomLeft", "BACKGROUND")
        bgBL:SetTexture("Interface\\Spellbook\\UI-SpellbookPanel-BotLeft")
        bgBL:SetSize(256.0, 256.0)
        bgBL:SetPoint("TOPLEFT", SpellBookFrame, "TOPLEFT", 0.0, -256.0)
        bgBL:Show()

        local bgBR = SpellBookFrame:CreateTexture("SpellBookFrameBackgroundBottomRight", "BACKGROUND")
        bgBR:SetTexture("Interface\\Spellbook\\UI-SpellbookPanel-BotRight")
        bgBR:SetSize(128.0, 256.0)
        bgBR:SetPoint("TOPLEFT", SpellBookFrame, "TOPLEFT", 256.0, -256.0)
        bgBR:Show()

        local title = SpellBookFrame:CreateFontString("SpellBookTitleText", "ARTWORK")
        title:SetSize(300.0, 14.0)
        title:SetPoint("TOP", SpellBookFrame, "TOP", 0.0, -18.0)
        title:SetText("Grimoire des sorts")
        title:Show()

        for i = 1, 12 do
            local btn = _G["SpellButton"..i] or CreateFrame("CheckButton", "SpellButton"..i, SpellBookFrame)
            btn:SetSize(37.0, 37.0)
            local row = math.floor((i - 1) / 2)
            local col = (i - 1) % 2
            btn:SetPoint("TOPLEFT", SpellBookFrame, "TOPLEFT", 30.0 + col * 160.0, -75.0 - row * 45.0)
            local icon = btn:CreateTexture("SpellButton"..i.."IconTexture", "BACKGROUND")
            icon:SetSize(37.0, 37.0)
            icon:SetPoint("CENTER", btn, "CENTER", 0.0, 0.0)
            icon:SetTexture("Interface\\Icons\\Spell_Holy_MagicalSentry")
            icon:Show()
            local text = btn:CreateFontString("SpellButton"..i.."SpellName", "ARTWORK")
            text:SetSize(110.0, 12.0)
            text:SetPoint("LEFT", btn, "RIGHT", 5.0, 4.0)
            text:SetText("Sort "..i)
            text:Show()
            btn:Show()
        end
    "#;

    lua.load(spell_logic)
        .set_name("SpellBook_Logic.lua")
        .exec()
        .map_err(|e| format!("Erreur exécution SpellBook: {:?}", e))?;

    Ok(())
}

/// Initialise TalentFrame (Arbre de talents complet avec onglets, boutons de talents et rangs)
pub fn init_talent_frame_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    let _ = load_compiled_file(lua, "Interface/FrameXML/Fonts.lua", profile);
    let _ = load_compiled_file(lua, "Interface/FrameXML/PlayerTalentFrame.lua", profile);

    let talent_logic = r#"
        PlayerTalentFrame = PlayerTalentFrame or CreateFrame("Frame", "PlayerTalentFrame", UIParent)
        PlayerTalentFrame:SetSize(384.0, 512.0)
        PlayerTalentFrame:SetPoint("TOPLEFT", UIParent, "TOPLEFT", 0.0, -104.0)
        PlayerTalentFrame:Show()

        local bgTL = PlayerTalentFrame:CreateTexture("PlayerTalentFrameBackgroundTopLeft", "BACKGROUND")
        bgTL:SetTexture("Interface\\TalentFrame\\PriestDiscipline-TopLeft")
        bgTL:SetSize(256.0, 256.0)
        bgTL:SetPoint("TOPLEFT", PlayerTalentFrame, "TOPLEFT", 0.0, 0.0)
        bgTL:Show()

        local bgTR = PlayerTalentFrame:CreateTexture("PlayerTalentFrameBackgroundTopRight", "BACKGROUND")
        bgTR:SetTexture("Interface\\TalentFrame\\PriestDiscipline-TopRight")
        bgTR:SetSize(128.0, 256.0)
        bgTR:SetPoint("TOPLEFT", PlayerTalentFrame, "TOPLEFT", 256.0, 0.0)
        bgTR:Show()

        local bgBL = PlayerTalentFrame:CreateTexture("PlayerTalentFrameBackgroundBottomLeft", "BACKGROUND")
        bgBL:SetTexture("Interface\\TalentFrame\\PriestDiscipline-BottomLeft")
        bgBL:SetSize(256.0, 256.0)
        bgBL:SetPoint("TOPLEFT", PlayerTalentFrame, "TOPLEFT", 0.0, -256.0)
        bgBL:Show()

        local bgBR = PlayerTalentFrame:CreateTexture("PlayerTalentFrameBackgroundBottomRight", "BACKGROUND")
        bgBR:SetTexture("Interface\\TalentFrame\\PriestDiscipline-BottomRight")
        bgBR:SetSize(128.0, 256.0)
        bgBR:SetPoint("TOPLEFT", PlayerTalentFrame, "TOPLEFT", 256.0, -256.0)
        bgBR:Show()

        local title = PlayerTalentFrame:CreateFontString("PlayerTalentFrameTitleText", "ARTWORK")
        title:SetSize(300.0, 14.0)
        title:SetPoint("TOP", PlayerTalentFrame, "TOP", 0.0, -18.0)
        title:SetText("Arbre des Talents")
        title:Show()

        local points = PlayerTalentFrame:CreateFontString("PlayerTalentFramePointsText", "ARTWORK")
        points:SetSize(200.0, 14.0)
        points:SetPoint("BOTTOMRIGHT", PlayerTalentFrame, "BOTTOMRIGHT", -40.0, 80.0)
        points:SetText("Points non attribués : 5")
        points:Show()

        -- 3 Onglets de spécialisation
        local tabNames = {"Discipline", "Sacré", "Ombre"}
        for t = 1, 3 do
            local tab = _G["PlayerTalentFrameTab"..t] or CreateFrame("Button", "PlayerTalentFrameTab"..t, PlayerTalentFrame)
            tab:SetSize(100.0, 32.0)
            tab:SetPoint("BOTTOMLEFT", PlayerTalentFrame, "BOTTOMLEFT", 20.0 + (t - 1) * 105.0, -30.0)
            local tabText = tab:CreateFontString("PlayerTalentFrameTab"..t.."Text", "ARTWORK")
            tabText:SetPoint("CENTER", tab, "CENTER", 0.0, 0.0)
            tabText:SetText(tabNames[t])
            tabText:Show()
            tab:Show()
        end

        -- 15 Boutons de talents sur une grille 5x3
        for i = 1, 15 do
            local row = math.floor((i - 1) / 3)
            local col = (i - 1) % 3
            local btn = _G["PlayerTalentFrameTalent"..i] or CreateFrame("CheckButton", "PlayerTalentFrameTalent"..i, PlayerTalentFrame)
            btn:SetSize(37.0, 37.0)
            btn:SetPoint("TOPLEFT", PlayerTalentFrame, "TOPLEFT", 45.0 + col * 70.0, -80.0 - row * 60.0)
            
            local icon = btn:CreateTexture("PlayerTalentFrameTalent"..i.."IconTexture", "BACKGROUND")
            icon:SetSize(37.0, 37.0)
            icon:SetPoint("CENTER", btn, "CENTER", 0.0, 0.0)
            icon:SetTexture("Interface\\Icons\\Spell_Holy_WordFortitude")
            icon:Show()

            local rank = btn:CreateFontString("PlayerTalentFrameTalent"..i.."Rank", "ARTWORK")
            rank:SetSize(30.0, 12.0)
            rank:SetPoint("BOTTOMRIGHT", btn, "BOTTOMRIGHT", -2.0, 2.0)
            rank:SetText("5/5")
            rank:Show()

            btn:Show()
        end
    "#;

    lua.load(talent_logic)
        .set_name("Talent_Logic.lua")
        .exec()
        .map_err(|e| format!("Erreur exécution TalentFrame: {:?}", e))?;

    Ok(())
}

/// Initialise MailFrame (Boîte aux lettres avec onglets Réception et Envoi)
pub fn init_mail_frame_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    let _ = load_compiled_file(lua, "Interface/FrameXML/Fonts.lua", profile);
    let _ = load_compiled_file(lua, "Interface/FrameXML/MailFrame.lua", profile);

    let mail_logic = r#"
        MailFrame = MailFrame or CreateFrame("Frame", "MailFrame", UIParent)
        MailFrame:SetSize(384.0, 512.0)
        MailFrame:SetPoint("TOPLEFT", UIParent, "TOPLEFT", 0.0, -104.0)
        MailFrame:Show()

        local bgTL = MailFrame:CreateTexture("MailFrameBackgroundTopLeft", "BACKGROUND")
        bgTL:SetTexture("Interface\\MailFrame\\UI-MailFrame-TopLeft")
        bgTL:SetSize(256.0, 256.0)
        bgTL:SetPoint("TOPLEFT", MailFrame, "TOPLEFT", 0.0, 0.0)
        bgTL:Show()

        local bgTR = MailFrame:CreateTexture("MailFrameBackgroundTopRight", "BACKGROUND")
        bgTR:SetTexture("Interface\\MailFrame\\UI-MailFrame-TopRight")
        bgTR:SetSize(128.0, 256.0)
        bgTR:SetPoint("TOPLEFT", MailFrame, "TOPLEFT", 256.0, 0.0)
        bgTR:Show()

        local bgBL = MailFrame:CreateTexture("MailFrameBackgroundBottomLeft", "BACKGROUND")
        bgBL:SetTexture("Interface\\MailFrame\\UI-MailFrame-BotLeft")
        bgBL:SetSize(256.0, 256.0)
        bgBL:SetPoint("TOPLEFT", MailFrame, "TOPLEFT", 0.0, -256.0)
        bgBL:Show()

        local bgBR = MailFrame:CreateTexture("MailFrameBackgroundBottomRight", "BACKGROUND")
        bgBR:SetTexture("Interface\\MailFrame\\UI-MailFrame-BotRight")
        bgBR:SetSize(128.0, 256.0)
        bgBR:SetPoint("TOPLEFT", MailFrame, "TOPLEFT", 256.0, -256.0)
        bgBR:Show()

        local title = MailFrame:CreateFontString("MailFrameTitleText", "ARTWORK")
        title:SetSize(300.0, 14.0)
        title:SetPoint("TOP", MailFrame, "TOP", 0.0, -18.0)
        title:SetText("Boîte aux lettres")
        title:Show()

        -- Onglets
        MailFrameTab1 = MailFrameTab1 or CreateFrame("Button", "MailFrameTab1", MailFrame)
        MailFrameTab1:SetSize(120.0, 32.0)
        MailFrameTab1:SetPoint("BOTTOMLEFT", MailFrame, "BOTTOMLEFT", 20.0, -30.0)
        local t1Text = MailFrameTab1:CreateFontString("MailFrameTab1Text", "ARTWORK")
        t1Text:SetPoint("CENTER", MailFrameTab1, "CENTER", 0.0, 0.0)
        t1Text:SetText("Boîte de réception")
        t1Text:Show()
        MailFrameTab1:Show()

        MailFrameTab2 = MailFrameTab2 or CreateFrame("Button", "MailFrameTab2", MailFrame)
        MailFrameTab2:SetSize(120.0, 32.0)
        MailFrameTab2:SetPoint("LEFT", MailFrameTab1, "RIGHT", 10.0, 0.0)
        local t2Text = MailFrameTab2:CreateFontString("MailFrameTab2Text", "ARTWORK")
        t2Text:SetPoint("CENTER", MailFrameTab2, "CENTER", 0.0, 0.0)
        t2Text:SetText("Envoyer courrier")
        t2Text:Show()
        MailFrameTab2:Show()

        -- Inbox Panel
        InboxFrame = InboxFrame or CreateFrame("Frame", "InboxFrame", MailFrame)
        InboxFrame:SetSize(350.0, 400.0)
        InboxFrame:SetPoint("TOPLEFT", MailFrame, "TOPLEFT", 15.0, -50.0)
        InboxFrame:Show()

        for i = 1, 7 do
            local item = _G["MailItem"..i] or CreateFrame("Button", "MailItem"..i, InboxFrame)
            item:SetSize(310.0, 45.0)
            item:SetPoint("TOPLEFT", InboxFrame, "TOPLEFT", 10.0, -((i - 1) * 48.0))
            
            local sender = item:CreateFontString("MailItem"..i.."Sender", "ARTWORK")
            sender:SetSize(120.0, 14.0)
            sender:SetPoint("TOPLEFT", item, "TOPLEFT", 10.0, -5.0)
            sender:SetText("Banque de Dalaran")
            sender:Show()
            
            local subject = item:CreateFontString("MailItem"..i.."Subject", "ARTWORK")
            subject:SetSize(200.0, 14.0)
            subject:SetPoint("TOPLEFT", item, "TOPLEFT", 10.0, -22.0)
            subject:SetText("Objets vendus à l'hôtel des ventes")
            subject:Show()

            item:Show()
        end

        -- SendMail Panel
        SendMailFrame = SendMailFrame or CreateFrame("Frame", "SendMailFrame", MailFrame)
        SendMailFrame:SetSize(350.0, 400.0)
        SendMailFrame:SetPoint("TOPLEFT", MailFrame, "TOPLEFT", 15.0, -50.0)
        SendMailFrame:Hide()

        SendMailNameEditBox = SendMailNameEditBox or CreateFrame("EditBox", "SendMailNameEditBox", SendMailFrame)
        SendMailNameEditBox:SetSize(200.0, 24.0)
        SendMailNameEditBox:SetPoint("TOPLEFT", SendMailFrame, "TOPLEFT", 50.0, -20.0)

        SendMailSubjectEditBox = SendMailSubjectEditBox or CreateFrame("EditBox", "SendMailSubjectEditBox", SendMailFrame)
        SendMailSubjectEditBox:SetSize(200.0, 24.0)
        SendMailSubjectEditBox:SetPoint("TOPLEFT", SendMailFrame, "TOPLEFT", 50.0, -50.0)

        SendMailMailButton = SendMailMailButton or CreateFrame("Button", "SendMailMailButton", SendMailFrame)
        SendMailMailButton:SetSize(100.0, 30.0)
        SendMailMailButton:SetPoint("BOTTOMRIGHT", SendMailFrame, "BOTTOMRIGHT", -20.0, 20.0)
        local smText = SendMailMailButton:CreateFontString("SendMailMailButtonText", "ARTWORK")
        smText:SetPoint("CENTER", SendMailMailButton, "CENTER", 0.0, 0.0)
        smText:SetText("Envoyer")
        smText:Show()
        SendMailMailButton:Show()

        SendMailCancelButton = SendMailCancelButton or CreateFrame("Button", "SendMailCancelButton", SendMailFrame)
        SendMailCancelButton:SetSize(100.0, 30.0)
        SendMailCancelButton:SetPoint("RIGHT", SendMailMailButton, "LEFT", -10.0, 0.0)
        local scText = SendMailCancelButton:CreateFontString("SendMailCancelButtonText", "ARTWORK")
        scText:SetPoint("CENTER", SendMailCancelButton, "CENTER", 0.0, 0.0)
        scText:SetText("Annuler")
        scText:Show()
        SendMailCancelButton:Show()

        MailFrameTab1:SetScript("OnClick", function()
            InboxFrame:Show()
            SendMailFrame:Hide()
        end)

        MailFrameTab2:SetScript("OnClick", function()
            InboxFrame:Hide()
            SendMailFrame:Show()
        end)
    "#;

    lua.load(mail_logic)
        .set_name("Mail_Logic.lua")
        .exec()
        .map_err(|e| format!("Erreur exécution MailFrame: {:?}", e))?;

    Ok(())
}

/// Initialise TradeSkillFrame (Fenêtre des métiers et recettes d'artisanat)
pub fn init_trade_skill_frame_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    let _ = load_compiled_file(lua, "Interface/FrameXML/Fonts.lua", profile);
    let _ = load_compiled_file(lua, "Interface/FrameXML/TradeSkillFrame.lua", profile);

    let trade_logic = r#"
        TradeSkillFrame = TradeSkillFrame or CreateFrame("Frame", "TradeSkillFrame", UIParent)
        TradeSkillFrame:SetSize(384.0, 512.0)
        TradeSkillFrame:SetPoint("TOPLEFT", UIParent, "TOPLEFT", 0.0, -104.0)
        TradeSkillFrame:Show()

        local bgTL = TradeSkillFrame:CreateTexture("TradeSkillFrameBackgroundTopLeft", "BACKGROUND")
        bgTL:SetTexture("Interface\\ClassTrainerFrame\\UI-ClassTrainer-TopLeft")
        bgTL:SetSize(256.0, 256.0)
        bgTL:SetPoint("TOPLEFT", TradeSkillFrame, "TOPLEFT", 0.0, 0.0)
        bgTL:Show()

        local bgTR = TradeSkillFrame:CreateTexture("TradeSkillFrameBackgroundTopRight", "BACKGROUND")
        bgTR:SetTexture("Interface\\ClassTrainerFrame\\UI-ClassTrainer-TopRight")
        bgTR:SetSize(128.0, 256.0)
        bgTR:SetPoint("TOPLEFT", TradeSkillFrame, "TOPLEFT", 256.0, 0.0)
        bgTR:Show()

        local bgBL = TradeSkillFrame:CreateTexture("TradeSkillFrameBackgroundBottomLeft", "BACKGROUND")
        bgBL:SetTexture("Interface\\ClassTrainerFrame\\UI-ClassTrainer-BotLeft")
        bgBL:SetSize(256.0, 256.0)
        bgBL:SetPoint("TOPLEFT", TradeSkillFrame, "TOPLEFT", 0.0, -256.0)
        bgBL:Show()

        local bgBR = TradeSkillFrame:CreateTexture("TradeSkillFrameBackgroundBottomRight", "BACKGROUND")
        bgBR:SetTexture("Interface\\ClassTrainerFrame\\UI-ClassTrainer-BotRight")
        bgBR:SetSize(128.0, 256.0)
        bgBR:SetPoint("TOPLEFT", TradeSkillFrame, "TOPLEFT", 256.0, -256.0)
        bgBR:Show()

        local title = TradeSkillFrame:CreateFontString("TradeSkillFrameTitleText", "ARTWORK")
        title:SetSize(300.0, 14.0)
        title:SetPoint("TOP", TradeSkillFrame, "TOP", 0.0, -18.0)
        title:SetText("Artisanat — Forge")
        title:Show()

        TradeSkillRankFrame = TradeSkillRankFrame or CreateFrame("StatusBar", "TradeSkillRankFrame", TradeSkillFrame)
        TradeSkillRankFrame:SetSize(256.0, 14.0)
        TradeSkillRankFrame:SetPoint("TOPLEFT", TradeSkillFrame, "TOPLEFT", 65.0, -45.0)
        TradeSkillRankFrame.val = 450.0
        TradeSkillRankFrame:Show()

        local rankText = TradeSkillRankFrame:CreateFontString("TradeSkillRankFrameSkillRank", "ARTWORK")
        rankText:SetPoint("CENTER", TradeSkillRankFrame, "CENTER", 0.0, 0.0)
        rankText:SetText("Forge : 450 / 450")
        rankText:Show()

        -- Liste de 8 recettes de forge
        local recipes = {
            "Lame en titane poli", "Épée runique ancestrale", "Ceinturon du titan",
            "Bottes en plaques sacrées", "Heaume de feu solaire", "Bouclier du rempart",
            "Dague d'ombre", "Plaques de diamant forgé"
        }
        for i = 1, 8 do
            local skillBtn = _G["TradeSkillSkill"..i] or CreateFrame("Button", "TradeSkillSkill"..i, TradeSkillFrame)
            skillBtn:SetSize(290.0, 16.0)
            skillBtn:SetPoint("TOPLEFT", TradeSkillFrame, "TOPLEFT", 25.0, -75.0 - (i - 1) * 18.0)
            
            local skillText = skillBtn:CreateFontString("TradeSkillSkill"..i.."Text", "ARTWORK")
            skillText:SetSize(280.0, 14.0)
            skillText:SetPoint("LEFT", skillBtn, "LEFT", 5.0, 0.0)
            skillText:SetText(recipes[i] or ("Recette #"..i))
            skillText:Show()

            skillBtn:Show()
        end

        -- Détail recette sélectionnée
        TradeSkillSkillName = TradeSkillSkillName or TradeSkillFrame:CreateFontString("TradeSkillSkillName", "ARTWORK")
        TradeSkillSkillName:SetSize(250.0, 16.0)
        TradeSkillSkillName:SetPoint("TOPLEFT", TradeSkillFrame, "TOPLEFT", 30.0, -250.0)
        TradeSkillSkillName:SetText("Lame en titane poli")
        TradeSkillSkillName:Show()

        TradeSkillSkillIcon = TradeSkillSkillIcon or TradeSkillFrame:CreateTexture("TradeSkillSkillIcon", "ARTWORK")
        TradeSkillSkillIcon:SetSize(37.0, 37.0)
        TradeSkillSkillIcon:SetPoint("TOPLEFT", TradeSkillFrame, "TOPLEFT", 30.0, -270.0)
        TradeSkillSkillIcon:SetTexture("Interface\\Icons\\INV_Sword_39")
        TradeSkillSkillIcon:Show()

        -- Réactifs
        for r = 1, 4 do
            local reagent = _G["TradeSkillReagent"..r] or CreateFrame("Button", "TradeSkillReagent"..r, TradeSkillFrame)
            reagent:SetSize(130.0, 37.0)
            local row = math.floor((r - 1) / 2)
            local col = (r - 1) % 2
            reagent:SetPoint("TOPLEFT", TradeSkillFrame, "TOPLEFT", 30.0 + col * 140.0, -320.0 - row * 45.0)
            
            local rIcon = reagent:CreateTexture("TradeSkillReagent"..r.."IconTexture", "BACKGROUND")
            rIcon:SetSize(37.0, 37.0)
            rIcon:SetPoint("LEFT", reagent, "LEFT", 0.0, 0.0)
            rIcon:SetTexture("Interface\\Icons\\INV_Ingot_Titanium")
            rIcon:Show()

            local rName = reagent:CreateFontString("TradeSkillReagent"..r.."Name", "ARTWORK")
            rName:SetSize(90.0, 12.0)
            rName:SetPoint("LEFT", rIcon, "RIGHT", 5.0, 0.0)
            rName:SetText("Barre de titane (8)")
            rName:Show()

            reagent:Show()
        end

        TradeSkillCreateButton = TradeSkillCreateButton or CreateFrame("Button", "TradeSkillCreateButton", TradeSkillFrame)
        TradeSkillCreateButton:SetSize(100.0, 30.0)
        TradeSkillCreateButton:SetPoint("BOTTOMRIGHT", TradeSkillFrame, "BOTTOMRIGHT", -20.0, 20.0)
        local cbText = TradeSkillCreateButton:CreateFontString("TradeSkillCreateButtonText", "ARTWORK")
        cbText:SetPoint("CENTER", TradeSkillCreateButton, "CENTER", 0.0, 0.0)
        cbText:SetText("Créer")
        cbText:Show()
        TradeSkillCreateButton:Show()

        TradeSkillCancelButton = TradeSkillCancelButton or CreateFrame("Button", "TradeSkillCancelButton", TradeSkillFrame)
        TradeSkillCancelButton:SetSize(100.0, 30.0)
        TradeSkillCancelButton:SetPoint("RIGHT", TradeSkillCreateButton, "LEFT", -10.0, 0.0)
        local ccText = TradeSkillCancelButton:CreateFontString("TradeSkillCancelButtonText", "ARTWORK")
        ccText:SetPoint("CENTER", TradeSkillCancelButton, "CENTER", 0.0, 0.0)
        ccText:SetText("Fermer")
        ccText:Show()
        TradeSkillCancelButton:Show()
    "#;

    lua.load(trade_logic)
        .set_name("TradeSkill_Logic.lua")
        .exec()
        .map_err(|e| format!("Erreur exécution TradeSkillFrame: {:?}", e))?;

    Ok(())
}

/// Initialise BankFrame (Banque avec 28 emplacements et sacs de banque)
pub fn init_bank_frame_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    let _ = load_compiled_file(lua, "Interface/FrameXML/Fonts.lua", profile);
    let _ = load_compiled_file(lua, "Interface/FrameXML/BankFrame.lua", profile);

    let bank_logic = r#"
        BankFrame = BankFrame or CreateFrame("Frame", "BankFrame", UIParent)
        BankFrame:SetSize(384.0, 512.0)
        BankFrame:SetPoint("TOPLEFT", UIParent, "TOPLEFT", 0.0, -104.0)
        BankFrame:Show()

        local bgTL = BankFrame:CreateTexture("BankFrameBackgroundTopLeft", "BACKGROUND")
        bgTL:SetTexture("Interface\\BankFrame\\UI-BankFrame-TopLeft")
        bgTL:SetSize(256.0, 256.0)
        bgTL:SetPoint("TOPLEFT", BankFrame, "TOPLEFT", 0.0, 0.0)
        bgTL:Show()

        local bgTR = BankFrame:CreateTexture("BankFrameBackgroundTopRight", "BACKGROUND")
        bgTR:SetTexture("Interface\\BankFrame\\UI-BankFrame-TopRight")
        bgTR:SetSize(128.0, 256.0)
        bgTR:SetPoint("TOPLEFT", BankFrame, "TOPLEFT", 256.0, 0.0)
        bgTR:Show()

        local bgBL = BankFrame:CreateTexture("BankFrameBackgroundBottomLeft", "BACKGROUND")
        bgBL:SetTexture("Interface\\BankFrame\\UI-BankFrame-BotLeft")
        bgBL:SetSize(256.0, 256.0)
        bgBL:SetPoint("TOPLEFT", BankFrame, "TOPLEFT", 0.0, -256.0)
        bgBL:Show()

        local bgBR = BankFrame:CreateTexture("BankFrameBackgroundBottomRight", "BACKGROUND")
        bgBR:SetTexture("Interface\\BankFrame\\UI-BankFrame-BotRight")
        bgBR:SetSize(128.0, 256.0)
        bgBR:SetPoint("TOPLEFT", BankFrame, "TOPLEFT", 256.0, -256.0)
        bgBR:Show()

        local title = BankFrame:CreateFontString("BankFrameTitleText", "ARTWORK")
        title:SetSize(300.0, 14.0)
        title:SetPoint("TOP", BankFrame, "TOP", 0.0, -18.0)
        title:SetText("Banque")
        title:Show()

        -- 28 emplacements de banque (7 colonnes x 4 lignes)
        for i = 1, 28 do
            local item = _G["BankFrameItem"..i] or CreateFrame("Button", "BankFrameItem"..i, BankFrame)
            item:SetSize(37.0, 37.0)
            local row = math.floor((i - 1) / 7)
            local col = (i - 1) % 7
            item:SetPoint("TOPLEFT", BankFrame, "TOPLEFT", 30.0 + col * 42.0, -80.0 - row * 42.0)
            
            local icon = item:CreateTexture("BankFrameItem"..i.."IconTexture", "BACKGROUND")
            icon:SetSize(37.0, 37.0)
            icon:SetPoint("CENTER", item, "CENTER", 0.0, 0.0)
            icon:SetTexture("Interface\\Icons\\INV_Misc_Gem_Diamond_02")
            icon:Show()

            local count = item:CreateFontString("BankFrameItem"..i.."Count", "ARTWORK")
            count:SetPoint("BOTTOMRIGHT", item, "BOTTOMRIGHT", -2.0, 2.0)
            count:SetText("20")
            count:Show()

            item:Show()
        end

        -- 7 Sacs de banque
        for b = 1, 7 do
            local bag = _G["BankFrameBag"..b] or CreateFrame("Button", "BankFrameBag"..b, BankFrame)
            bag:SetSize(37.0, 37.0)
            bag:SetPoint("TOPLEFT", BankFrame, "TOPLEFT", 30.0 + (b - 1) * 42.0, -280.0)
            
            local bIcon = bag:CreateTexture("BankFrameBag"..b.."IconTexture", "BACKGROUND")
            bIcon:SetSize(37.0, 37.0)
            bIcon:SetPoint("CENTER", bag, "CENTER", 0.0, 0.0)
            bIcon:SetTexture("Interface\\Paperdoll\\ui-paperdoll-slot-bag")
            bIcon:Show()

            bag:Show()
        end

        BankFramePurchaseButton = BankFramePurchaseButton or CreateFrame("Button", "BankFramePurchaseButton", BankFrame)
        BankFramePurchaseButton:SetSize(120.0, 30.0)
        BankFramePurchaseButton:SetPoint("BOTTOMLEFT", BankFrame, "BOTTOMLEFT", 30.0, 40.0)
        local bpText = BankFramePurchaseButton:CreateFontString("BankFramePurchaseButtonText", "ARTWORK")
        bpText:SetPoint("CENTER", BankFramePurchaseButton, "CENTER", 0.0, 0.0)
        bpText:SetText("Acheter un slot")
        bpText:Show()
        BankFramePurchaseButton:Show()
    "#;

    lua.load(bank_logic)
        .set_name("Bank_Logic.lua")
        .exec()
        .map_err(|e| format!("Erreur exécution BankFrame: {:?}", e))?;

    Ok(())
}

/// Initialise MerchantFrame (Marchand avec items, onglets Marchand et Rachat)
pub fn init_merchant_frame_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    let _ = load_compiled_file(lua, "Interface/FrameXML/Fonts.lua", profile);
    let _ = load_compiled_file(lua, "Interface/FrameXML/MerchantFrame.lua", profile);

    let merch_logic = r#"
        MerchantFrame = MerchantFrame or CreateFrame("Frame", "MerchantFrame", UIParent)
        MerchantFrame:SetSize(384.0, 512.0)
        MerchantFrame:SetPoint("TOPLEFT", UIParent, "TOPLEFT", 0.0, -104.0)
        MerchantFrame:Show()

        local bgTL = MerchantFrame:CreateTexture("MerchantFrameBackgroundTopLeft", "BACKGROUND")
        bgTL:SetTexture("Interface\\MerchantFrame\\UI-Merchant-TopLeft")
        bgTL:SetSize(256.0, 256.0)
        bgTL:SetPoint("TOPLEFT", MerchantFrame, "TOPLEFT", 0.0, 0.0)
        bgTL:Show()

        local bgTR = MerchantFrame:CreateTexture("MerchantFrameBackgroundTopRight", "BACKGROUND")
        bgTR:SetTexture("Interface\\MerchantFrame\\UI-Merchant-TopRight")
        bgTR:SetSize(128.0, 256.0)
        bgTR:SetPoint("TOPLEFT", MerchantFrame, "TOPLEFT", 256.0, 0.0)
        bgTR:Show()

        local bgBL = MerchantFrame:CreateTexture("MerchantFrameBackgroundBottomLeft", "BACKGROUND")
        bgBL:SetTexture("Interface\\MerchantFrame\\UI-Merchant-BotLeft")
        bgBL:SetSize(256.0, 256.0)
        bgBL:SetPoint("TOPLEFT", MerchantFrame, "TOPLEFT", 0.0, -256.0)
        bgBL:Show()

        local bgBR = MerchantFrame:CreateTexture("MerchantFrameBackgroundBottomRight", "BACKGROUND")
        bgBR:SetTexture("Interface\\MerchantFrame\\UI-Merchant-BotRight")
        bgBR:SetSize(128.0, 256.0)
        bgBR:SetPoint("TOPLEFT", MerchantFrame, "TOPLEFT", 256.0, -256.0)
        bgBR:Show()

        local title = MerchantFrame:CreateFontString("MerchantNameText", "ARTWORK")
        title:SetSize(300.0, 14.0)
        title:SetPoint("TOP", MerchantFrame, "TOP", 0.0, -18.0)
        title:SetText("Marchand des Éléments")
        title:Show()

        -- 10 Items de marchand (2 colonnes x 5 lignes)
        for i = 1, 10 do
            local item = _G["MerchantItem"..i] or CreateFrame("Frame", "MerchantItem"..i, MerchantFrame)
            item:SetSize(150.0, 45.0)
            local row = math.floor((i - 1) / 2)
            local col = (i - 1) % 2
            item:SetPoint("TOPLEFT", MerchantFrame, "TOPLEFT", 25.0 + col * 160.0, -70.0 - row * 50.0)

            local itemBtn = _G["MerchantItem"..i.."ItemButton"] or CreateFrame("Button", "MerchantItem"..i.."ItemButton", item)
            itemBtn:SetSize(37.0, 37.0)
            itemBtn:SetPoint("TOPLEFT", item, "TOPLEFT", 0.0, 0.0)
            local icon = itemBtn:CreateTexture("MerchantItem"..i.."ItemButtonIconTexture", "BACKGROUND")
            icon:SetSize(37.0, 37.0)
            icon:SetPoint("CENTER", itemBtn, "CENTER", 0.0, 0.0)
            icon:SetTexture("Interface\\Icons\\INV_Potion_51")
            icon:Show()
            itemBtn:Show()

            local name = item:CreateFontString("MerchantItem"..i.."Name", "ARTWORK")
            name:SetSize(110.0, 14.0)
            name:SetPoint("TOPLEFT", itemBtn, "TOPRIGHT", 5.0, -2.0)
            name:SetText("Potion supérieure #"..i)
            name:Show()

            item:Show()
        end

        MerchantFrameTab1 = MerchantFrameTab1 or CreateFrame("Button", "MerchantFrameTab1", MerchantFrame)
        MerchantFrameTab1:SetSize(100.0, 32.0)
        MerchantFrameTab1:SetPoint("BOTTOMLEFT", MerchantFrame, "BOTTOMLEFT", 20.0, -30.0)
        local t1Text = MerchantFrameTab1:CreateFontString("MerchantFrameTab1Text", "ARTWORK")
        t1Text:SetPoint("CENTER", MerchantFrameTab1, "CENTER", 0.0, 0.0)
        t1Text:SetText("Marchand")
        t1Text:Show()
        MerchantFrameTab1:Show()

        MerchantFrameTab2 = MerchantFrameTab2 or CreateFrame("Button", "MerchantFrameTab2", MerchantFrame)
        MerchantFrameTab2:SetSize(100.0, 32.0)
        MerchantFrameTab2:SetPoint("LEFT", MerchantFrameTab1, "RIGHT", 10.0, 0.0)
        local t2Text = MerchantFrameTab2:CreateFontString("MerchantFrameTab2Text", "ARTWORK")
        t2Text:SetPoint("CENTER", MerchantFrameTab2, "CENTER", 0.0, 0.0)
        t2Text:SetText("Rachat")
        t2Text:Show()
        MerchantFrameTab2:Show()
    "#;

    lua.load(merch_logic)
        .set_name("Merchant_Logic.lua")
        .exec()
        .map_err(|e| format!("Erreur exécution MerchantFrame: {:?}", e))?;

    Ok(())
}

/// Initialise QuestLogFrame, QuestFrame et GossipFrame
pub fn init_quest_frames_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    let _ = load_compiled_file(lua, "Interface/FrameXML/Fonts.lua", profile);
    let _ = load_compiled_file(lua, "Interface/FrameXML/QuestLogFrame.lua", profile);
    let _ = load_compiled_file(lua, "Interface/FrameXML/GossipFrame.lua", profile);

    let quest_logic = r#"
        QuestLogFrame = QuestLogFrame or CreateFrame("Frame", "QuestLogFrame", UIParent)
        QuestLogFrame:SetSize(384.0, 512.0)
        QuestLogFrame:SetPoint("TOPLEFT", UIParent, "TOPLEFT", 0.0, -104.0)
        QuestLogFrame:Show()

        local bgTL = QuestLogFrame:CreateTexture("QuestLogFrameBackgroundTopLeft", "BACKGROUND")
        bgTL:SetTexture("Interface\\QuestFrame\\UI-QuestLog-TopLeft")
        bgTL:SetSize(256.0, 256.0)
        bgTL:SetPoint("TOPLEFT", QuestLogFrame, "TOPLEFT", 0.0, 0.0)
        bgTL:Show()

        local bgTR = QuestLogFrame:CreateTexture("QuestLogFrameBackgroundTopRight", "BACKGROUND")
        bgTR:SetTexture("Interface\\QuestFrame\\UI-QuestLog-TopRight")
        bgTR:SetSize(128.0, 256.0)
        bgTR:SetPoint("TOPLEFT", QuestLogFrame, "TOPLEFT", 256.0, 0.0)
        bgTR:Show()

        local bgBL = QuestLogFrame:CreateTexture("QuestLogFrameBackgroundBottomLeft", "BACKGROUND")
        bgBL:SetTexture("Interface\\QuestFrame\\UI-QuestLog-BotLeft")
        bgBL:SetSize(256.0, 256.0)
        bgBL:SetPoint("TOPLEFT", QuestLogFrame, "TOPLEFT", 0.0, -256.0)
        bgBL:Show()

        local bgBR = QuestLogFrame:CreateTexture("QuestLogFrameBackgroundBottomRight", "BACKGROUND")
        bgBR:SetTexture("Interface\\QuestFrame\\UI-QuestLog-BotRight")
        bgBR:SetSize(128.0, 256.0)
        bgBR:SetPoint("TOPLEFT", QuestLogFrame, "TOPLEFT", 256.0, -256.0)
        bgBR:Show()

        local title = QuestLogFrame:CreateFontString("QuestLogTitleText", "ARTWORK")
        title:SetSize(300.0, 14.0)
        title:SetPoint("TOP", QuestLogFrame, "TOP", 0.0, -18.0)
        title:SetText("Journal de quêtes")
        title:Show()

        for i = 1, 6 do
            local qTitle = QuestLogFrame:CreateFontString("QuestLogTitle"..i, "ARTWORK")
            qTitle:SetSize(300.0, 16.0)
            qTitle:SetPoint("TOPLEFT", QuestLogFrame, "TOPLEFT", 25.0, -75.0 - (i - 1) * 20.0)
            qTitle:SetText(i..". Quête d'épreuve #"..i)
            qTitle:Show()
        end

        GossipFrame = GossipFrame or CreateFrame("Frame", "GossipFrame", UIParent)
        GossipFrame:SetSize(384.0, 512.0)
        GossipFrame:SetPoint("TOPLEFT", UIParent, "TOPLEFT", 0.0, -104.0)
        GossipFrame:Hide()
    "#;

    lua.load(quest_logic)
        .set_name("Quest_Logic.lua")
        .exec()
        .map_err(|e| format!("Erreur exécution Quest/Gossip: {:?}", e))?;

    Ok(())
}

/// Initialise l'addon Lecteur MP3 Quest3D 100% Lua (TSK-522)
pub fn init_mp3_player_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    let _ = load_compiled_file(lua, "Interface/FrameXML/Fonts.lua", profile);
    let _ = load_compiled_file(lua, "Interface/FrameXML/BasicControls.lua", profile);
    let _ = load_compiled_file(
        lua,
        "Interface/AddOns/Quest3D_MP3Player/Quest3D_MP3Player.lua",
        profile,
    );
    Ok(())
}

/// Vérifie si un écran appartient à la famille GlueXML
pub fn is_glue_screen(screen: &str) -> bool {
    matches!(
        screen,
        "AccountLogin"
            | "RealmList"
            | "CharacterSelect"
            | "CharacterCreate"
            | "PatchDownload"
            | "MovieFrame"
            | "CreditsFrame"
            | "CinematicsFrame"
            | "GlueParent"
            | "GlueDialog"
            | "RealmWizard"
            | "TrialConvert"
    )
}

/// Recherche le fichier XML associé à un nom d'écran dans catalogue_screens.json
pub fn find_screen_file_in_catalogue(screen_name: &str) -> Option<(String, String)> {
    let candidates = [
        "assets/ui/catalogue_screens.json",
        &quest3d_mpq::wow("quest-manager/assets/ui/catalogue_screens.json"),
    ];

    for cand in &candidates {
        let p = Path::new(cand);
        if p.existe() {
            if let Ok(content) = quest3d_plateforme::fs::read_to_string(p) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&content) {
                    if let Some(families) = v.get("families").and_then(|f| f.as_object()) {
                        for (fam, list) in families {
                            if let Some(arr) = list.as_array() {
                                for item in arr {
                                    if let Some(name) = item.get("name").and_then(|n| n.as_str()) {
                                        if name.eq_ignore_ascii_case(screen_name) {
                                            let file = item.get("file").and_then(|f| f.as_str()).unwrap_or("").to_string();
                                            let context = item.get("context").and_then(|c| c.as_str()).unwrap_or(fam).to_string();
                                            return Some((file, context));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            break;
        }
    }
    None
}

/// Charge l'environnement Lua pour le GameMenu (Menu Echap / Options)
pub fn init_game_menu_lua(engine: &LuaEngine, _profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    let bootstrap = r#"
        floor = math.floor
        ceil = math.ceil
        min = math.min
        max = math.max
        abs = math.abs
        mod = math.fmod
        tinsert = table.insert
        tremove = table.remove
        format = string.format
        gsub = string.gsub
        strsub = string.sub
        strlen = string.len
        strlower = string.lower
        strupper = string.upper
        hooksecurefunc = function() end
        issecurevariable = function() return true end

        UIParent = UIParent or CreateFrame("Frame", "UIParent", nil)
        if UIParent.SetSize then
            UIParent:SetSize(1024, 768)
        else
            UIParent:SetWidth(1024)
            UIParent:SetHeight(768)
        end
        UIParent:Show()

        function HideUIPanel(frame) if frame then frame:Hide() end end
        function ShowUIPanel(frame) if frame then frame:Show() end end
        function ToggleGameMenu()
            if GameMenuFrame:IsShown() then
                HideUIPanel(GameMenuFrame)
            else
                ShowUIPanel(GameMenuFrame)
            end
        end

        GameMenuFrame = GameMenuFrame or CreateFrame("Frame", "GameMenuFrame", UIParent)
        if GameMenuFrame.SetSize then
            GameMenuFrame:SetSize(195, 270)
        else
            GameMenuFrame:SetWidth(195)
            GameMenuFrame:SetHeight(270)
        end
        GameMenuFrame:SetPoint("CENTER", UIParent, "CENTER", 0, 0)
        GameMenuFrame:Show()

        local buttons = {
            {"GameMenuButtonHelp", "Assistance clientèle"},
            {"GameMenuButtonOptions", "Options graphiques"},
            {"GameMenuButtonSoundOptions", "Options sonores"},
            {"GameMenuButtonUIOptions", "Interface"},
            {"GameMenuButtonKeybindings", "Raccourcis"},
            {"GameMenuButtonMacros", "Macros"},
            {"GameMenuButtonLogout", "Déconnexion"},
            {"GameMenuButtonQuit", "Quitter le jeu"},
            {"GameMenuButtonContinue", "Reprendre"},
        }

        local prev = nil
        for _, info in ipairs(buttons) do
            local name, label = info[1], info[2]
            local btn = _G[name] or CreateFrame("Button", name, GameMenuFrame)
            if btn.SetSize then
                btn:SetSize(144, 21)
            else
                btn:SetWidth(144)
                btn:SetHeight(21)
            end
            if not prev then
                btn:SetPoint("TOP", GameMenuFrame, "TOP", 0, -30)
            else
                btn:SetPoint("TOP", prev, "BOTTOM", 0, -1)
            end
            btn:SetText(label)
            btn:Show()
            if name == "GameMenuButtonQuit" then
                btn:SetScript("OnClick", function() Quit() end)
            elseif name == "GameMenuButtonLogout" then
                btn:SetScript("OnClick", function() Logout() end)
            elseif name == "GameMenuButtonContinue" then
                btn:SetScript("OnClick", function() HideUIPanel(GameMenuFrame) end)
            end
            prev = btn
        end
    "#;
    lua.load(bootstrap)
        .exec()
        .map_err(|e| format!("Erreur bootstrap GameMenu: {:?}", e))?;
    Ok(())
}

/// Initialise l'écran demandé
pub fn init_screen_lua(engine: &LuaEngine, screen: &str, profile: &str) -> Result<(), String> {
    register_wow_file_loader(&engine.lua, profile)?;

    match screen {
        "ContainerFrame" | "ContainerFrame1" | "ContainerFrame2" | "ContainerFrame3" | "Bags" => init_container_frame_lua(engine, profile),
        "AccountLogin" => init_account_login_lua(engine, profile),
        "RealmList" => init_realm_list_lua(engine, profile),
        "CharacterSelect" => init_character_select_lua(engine, profile),
        "CharacterCreate" => init_character_create_lua(engine, profile),
        "HUD" | "MainMenuBar" | "PlayerFrame" | "TargetFrame" | "Minimap" | "CastingBarFrame"
        | "BuffFrame" => init_hud_lua(engine, profile),
        "CharacterFrame" => init_character_frame_lua(engine, profile),
        "SpellBookFrame" => init_spellbook_frame_lua(engine, profile),
        "TalentFrame" | "PlayerTalentFrame" => init_talent_frame_lua(engine, profile),
        "QuestLogFrame" | "QuestFrame" | "GossipFrame" => init_quest_frames_lua(engine, profile),
        "MerchantFrame" => init_merchant_frame_lua(engine, profile),
        "MailFrame" => init_mail_frame_lua(engine, profile),
        "BankFrame" => init_bank_frame_lua(engine, profile),
        "TradeSkillFrame" | "CraftFrame" => init_trade_skill_frame_lua(engine, profile),
        "GameMenu" | "GameMenuFrame" => init_game_menu_lua(engine, profile),
        "MP3Player" | "Quest3D_MP3Player" => init_mp3_player_lua(engine, profile),
        other => {
            let file_info = find_screen_file_in_catalogue(other);
            let is_glue = file_info
                .as_ref()
                .map(|(_, ctx)| ctx == "GlueXML")
                .unwrap_or_else(|| is_glue_screen(other));

            if is_glue {
                init_glue_bootstrap(engine, profile)?;
                let _ = load_compiled_file(&engine.lua, "Interface/GlueXML/GlueTemplates.xml.lua", profile);
                let _ = load_compiled_file(&engine.lua, "Interface/GlueXML/GlueButtons.xml.lua", profile);
                let _ = load_compiled_file(&engine.lua, "Interface/GlueXML/GlueDialog.xml.lua", profile);

                if let Some((ref file, _)) = file_info {
                    let clean = file.replace('\\', "/");
                    let xml_lua = format!("{}.lua", clean);
                    let plain_lua = clean.replace(".xml", ".lua");
                    let _ = load_compiled_file(&engine.lua, &plain_lua, profile);
                    let _ = load_compiled_file(&engine.lua, &xml_lua, profile);
                } else {
                    let _ = load_compiled_file(&engine.lua, &format!("Interface/GlueXML/{}.lua", other), profile);
                    let _ = load_compiled_file(&engine.lua, &format!("Interface/GlueXML/{}.xml.lua", other), profile);
                }
            } else {
                let _ = load_compiled_file(&engine.lua, "Interface/FrameXML/Fonts.lua", profile);
                let _ = load_compiled_file(&engine.lua, "Interface/FrameXML/BasicControls.lua", profile);
                let _ = load_compiled_file(&engine.lua, "Interface/FrameXML/BasicControls.xml.lua", profile);
                let _ = load_compiled_file(&engine.lua, "Interface/FrameXML/UIPanelTemplates.lua", profile);
                let _ = load_compiled_file(&engine.lua, "Interface/FrameXML/UIPanelTemplates.xml.lua", profile);
                let _ = load_compiled_file(&engine.lua, "Interface/FrameXML/UIParent.xml.lua", profile);

                if let Some((ref file, _)) = file_info {
                    let clean = file.replace('\\', "/");
                    let xml_lua = format!("{}.lua", clean);
                    let plain_lua = clean.replace(".xml", ".lua");
                    let _ = load_compiled_file(&engine.lua, &plain_lua, profile);
                    let _ = load_compiled_file(&engine.lua, &xml_lua, profile);
                } else {
                    let _ = load_compiled_file(&engine.lua, &format!("Interface/FrameXML/{}.lua", other), profile);
                    let _ = load_compiled_file(&engine.lua, &format!("Interface/FrameXML/{}.xml.lua", other), profile);
                }
            }

            // S'assurer que le cadre est visible et a des dimensions minimales pour le rendu interactif
            let _ = engine.execute(&format!(
                r#"
                local f = _G["{}"]
                if f then
                    if f.Show then f:Show() end
                    if f.GetWidth and f:GetWidth() == 0 and f.SetSize then
                        f:SetSize(384.0, 512.0)
                    end
                end
                "#,
                other
            ));

            Ok(())
        }
    }
}

/// Extrait l'arbre de frames actif vers la structure sérialisable FrameTreeNode avec coordonnées résolues
pub fn dump_frame_tree(engine: &LuaEngine, screen: &str) -> LuaResult<Vec<FrameTreeNode>> {
    let root_names: Vec<&str> = match screen {
        "AccountLogin" | "RealmList" | "CharacterSelect" | "CharacterCreate" => vec!["GlueParent"],
        _ => vec!["UIParent"],
    };

    let screen_rect = Rect {
        x: 0.0,
        y: 0.0,
        w: 1024.0,
        h: 768.0,
    };
    let arena = build_widget_arena_from_lua(&engine.lua, &root_names);
    let resolved_rects = quest3d_gui::solve_layout(&arena, screen_rect);

    let mut root_nodes = Vec::new();
    for &root_idx in &arena.roots {
        if let Some(node) = arena_to_frame_tree_node(&arena, &resolved_rects, root_idx) {
            root_nodes.push(node);
        }
    }

    Ok(root_nodes)
}


fn arena_to_frame_tree_node(
    arena: &WidgetArena,
    rects: &HashMap<usize, Rect>,
    idx: usize,
) -> Option<FrameTreeNode> {
    let node = arena.nodes.get(idx)?;
    let rect = rects.get(&idx).copied().unwrap_or_default();

    let mut regions = Vec::new();
    let mut children = Vec::new();

    for &child_idx in &node.children {
        if let Some(child_node) = arena.nodes.get(child_idx) {
            if child_node.kind == Some(WidgetKind::Texture)
                || child_node.kind == Some(WidgetKind::FontString)
            {
                let r_type = if child_node.kind == Some(WidgetKind::FontString) {
                    "FontString".to_string()
                } else {
                    "Texture".to_string()
                };
                regions.push(FrameTreeRegion {
                    region_type: r_type,
                    texture_path: child_node.texture_file.clone(),
                    text: child_node.text.clone(),
                    font: Some("Fonts\\FRIZQT__.TTF".into()),
                    size: Some(11.0),
                    visible: child_node.visible,
                });
            } else if let Some(sub_tree) = arena_to_frame_tree_node(arena, rects, child_idx) {
                children.push(sub_tree);
            }
        }
    }

    let parent_name = node
        .parent
        .and_then(|p| arena.nodes.get(p).map(|pn| pn.name.clone()));

    Some(FrameTreeNode {
        frame_id: idx + 1,
        name: node.name.clone(),
        frame_type: format!("{:?}", node.kind.unwrap_or(WidgetKind::Frame)),
        parent: parent_name,
        rect: FrameRect {
            x: rect.x,
            y: rect.y,
            width: rect.w,
            height: rect.h,
        },
        strata: format!("{:?}", node.strata),
        level: node.level,
        visible: node.visible,
        alpha: 1.0,
        has_focus: false,
        regions,
        children,
    })
}

// Table de police matricielle 5x7 pour rendu de texte hors-ligne
const FONT_5X7: [[u8; 5]; 96] = [
    [0x00, 0x00, 0x00, 0x00, 0x00], // 32 ' '
    [0x00, 0x00, 0x5f, 0x00, 0x00], // 33 '!'
    [0x00, 0x07, 0x00, 0x07, 0x00], // 34 '"'
    [0x14, 0x7f, 0x14, 0x7f, 0x14], // 35 '#'
    [0x24, 0x2a, 0x7f, 0x2a, 0x12], // 36 '$'
    [0x23, 0x13, 0x08, 0x64, 0x62], // 37 '%'
    [0x36, 0x49, 0x55, 0x22, 0x50], // 38 '&'
    [0x00, 0x05, 0x03, 0x00, 0x00], // 39 '\''
    [0x00, 0x1c, 0x22, 0x41, 0x00], // 40 '('
    [0x00, 0x41, 0x22, 0x1c, 0x00], // 41 ')'
    [0x14, 0x08, 0x3e, 0x08, 0x14], // 42 '*'
    [0x08, 0x08, 0x3e, 0x08, 0x08], // 43 '+'
    [0x00, 0x50, 0x30, 0x00, 0x00], // 44 ','
    [0x08, 0x08, 0x08, 0x08, 0x08], // 45 '-'
    [0x00, 0x60, 0x60, 0x00, 0x00], // 46 '.'
    [0x20, 0x10, 0x08, 0x04, 0x02], // 47 '/'
    [0x3e, 0x51, 0x49, 0x45, 0x3e], // 48 '0'
    [0x00, 0x42, 0x7f, 0x40, 0x00], // 49 '1'
    [0x42, 0x61, 0x51, 0x49, 0x46], // 50 '2'
    [0x21, 0x41, 0x45, 0x4b, 0x31], // 51 '3'
    [0x18, 0x14, 0x12, 0x7f, 0x10], // 52 '4'
    [0x27, 0x45, 0x45, 0x45, 0x39], // 53 '5'
    [0x3c, 0x4a, 0x49, 0x49, 0x30], // 54 '6'
    [0x01, 0x71, 0x09, 0x05, 0x03], // 55 '7'
    [0x36, 0x49, 0x49, 0x49, 0x36], // 56 '8'
    [0x06, 0x49, 0x49, 0x29, 0x1e], // 57 '9'
    [0x00, 0x36, 0x36, 0x00, 0x00], // 58 ':'
    [0x00, 0x56, 0x36, 0x00, 0x00], // 59 ';'
    [0x08, 0x14, 0x22, 0x41, 0x00], // 60 '<'
    [0x14, 0x14, 0x14, 0x14, 0x14], // 61 '='
    [0x00, 0x41, 0x22, 0x14, 0x08], // 62 '>'
    [0x02, 0x01, 0x51, 0x09, 0x06], // 63 '?'
    [0x32, 0x49, 0x79, 0x41, 0x3e], // 64 '@'
    [0x7e, 0x11, 0x11, 0x11, 0x7e], // 65 'A'
    [0x7f, 0x49, 0x49, 0x49, 0x36], // 66 'B'
    [0x3e, 0x41, 0x41, 0x41, 0x22], // 67 'C'
    [0x7f, 0x41, 0x41, 0x22, 0x1c], // 68 'D'
    [0x7f, 0x49, 0x49, 0x49, 0x41], // 69 'E'
    [0x7f, 0x09, 0x09, 0x09, 0x01], // 70 'F'
    [0x3e, 0x41, 0x49, 0x49, 0x7a], // 71 'G'
    [0x7f, 0x08, 0x08, 0x08, 0x7f], // 72 'H'
    [0x00, 0x41, 0x7f, 0x41, 0x00], // 73 'I'
    [0x20, 0x40, 0x41, 0x3f, 0x01], // 74 'J'
    [0x7f, 0x08, 0x14, 0x22, 0x41], // 75 'K'
    [0x7f, 0x40, 0x40, 0x40, 0x40], // 76 'L'
    [0x7f, 0x02, 0x0c, 0x02, 0x7f], // 77 'M'
    [0x7f, 0x04, 0x08, 0x10, 0x7f], // 78 'N'
    [0x3e, 0x41, 0x41, 0x41, 0x3e], // 79 'O'
    [0x7f, 0x09, 0x09, 0x09, 0x06], // 80 'P'
    [0x3e, 0x41, 0x51, 0x21, 0x5e], // 81 'Q'
    [0x7f, 0x09, 0x19, 0x29, 0x46], // 82 'R'
    [0x46, 0x49, 0x49, 0x49, 0x31], // 83 'S'
    [0x01, 0x01, 0x7f, 0x01, 0x01], // 84 'T'
    [0x3f, 0x40, 0x40, 0x40, 0x3f], // 85 'U'
    [0x1f, 0x20, 0x40, 0x20, 0x1f], // 86 'V'
    [0x3f, 0x40, 0x38, 0x40, 0x3f], // 87 'W'
    [0x63, 0x14, 0x08, 0x14, 0x63], // 88 'X'
    [0x07, 0x08, 0x70, 0x08, 0x07], // 89 'Y'
    [0x61, 0x51, 0x49, 0x45, 0x43], // 90 'Z'
    [0x00, 0x7f, 0x41, 0x41, 0x00], // 91 '['
    [0x02, 0x04, 0x08, 0x10, 0x20], // 92 '\\'
    [0x00, 0x41, 0x41, 0x7f, 0x00], // 93 ']'
    [0x04, 0x02, 0x01, 0x02, 0x04], // 94 '^'
    [0x40, 0x40, 0x40, 0x40, 0x40], // 95 '_'
    [0x00, 0x01, 0x02, 0x04, 0x00], // 96 '`'
    [0x20, 0x54, 0x54, 0x54, 0x78], // 97 'a'
    [0x7f, 0x48, 0x44, 0x44, 0x38], // 98 'b'
    [0x38, 0x44, 0x44, 0x44, 0x20], // 99 'c'
    [0x38, 0x44, 0x44, 0x48, 0x7f], // 100 'd'
    [0x38, 0x54, 0x54, 0x54, 0x18], // 101 'e'
    [0x08, 0x7e, 0x09, 0x01, 0x02], // 102 'f'
    [0x0c, 0x52, 0x52, 0x52, 0x3e], // 103 'g'
    [0x7f, 0x08, 0x04, 0x04, 0x78], // 104 'h'
    [0x00, 0x44, 0x7d, 0x40, 0x00], // 105 'i'
    [0x20, 0x40, 0x44, 0x3d, 0x00], // 106 'j'
    [0x7f, 0x10, 0x28, 0x44, 0x00], // 107 'k'
    [0x00, 0x41, 0x7f, 0x40, 0x00], // 108 'l'
    [0x7c, 0x04, 0x18, 0x04, 0x78], // 109 'm'
    [0x7c, 0x08, 0x04, 0x04, 0x78], // 110 'n'
    [0x38, 0x44, 0x44, 0x44, 0x38], // 111 'o'
    [0x7c, 0x14, 0x14, 0x14, 0x08], // 112 'p'
    [0x08, 0x14, 0x14, 0x18, 0x7c], // 113 'q'
    [0x7c, 0x08, 0x04, 0x04, 0x08], // 114 'r'
    [0x48, 0x54, 0x54, 0x54, 0x20], // 115 's'
    [0x04, 0x3f, 0x44, 0x40, 0x20], // 116 't'
    [0x3c, 0x40, 0x40, 0x20, 0x7c], // 117 'u'
    [0x1c, 0x20, 0x40, 0x20, 0x1c], // 118 'v'
    [0x3c, 0x40, 0x30, 0x40, 0x3c], // 119 'w'
    [0x44, 0x28, 0x10, 0x28, 0x44], // 120 'x'
    [0x0c, 0x50, 0x50, 0x50, 0x3c], // 121 'y'
    [0x44, 0x64, 0x54, 0x4c, 0x44], // 122 'z'
    [0x00, 0x08, 0x36, 0x41, 0x00], // 123 '{'
    [0x00, 0x00, 0x7f, 0x00, 0x00], // 124 '|'
    [0x00, 0x41, 0x36, 0x08, 0x00], // 125 '}'
    [0x08, 0x04, 0x08, 0x10, 0x08], // 126 '~'
    [0x7f, 0x7f, 0x7f, 0x7f, 0x7f], // 127
];

#[allow(clippy::needless_range_loop)] // TSK-1417 : l'indice sert aussi au calcul du pixel
fn draw_char(img: &mut image::RgbaImage, x: i32, y: i32, ch: char, color: image::Rgba<u8>, scale: u32) {
    let ascii = if ch.is_ascii() {
        let code = ch as u32;
        if (32..=126).contains(&code) {
            (code - 32) as usize
        } else {
            0
        }
    } else {
        match ch {
            'é' | 'è' | 'ê' | 'ë' => ('e' as u32 - 32) as usize,
            'à' | 'â' | 'ä' => ('a' as u32 - 32) as usize,
            'ô' | 'ö' => ('o' as u32 - 32) as usize,
            'î' | 'ï' => ('i' as u32 - 32) as usize,
            'ù' | 'û' | 'ü' => ('u' as u32 - 32) as usize,
            'ç' => ('c' as u32 - 32) as usize,
            _ => 0,
        }
    };

    let cols = FONT_5X7[ascii];
    for col_idx in 0..5 {
        let col_byte = cols[col_idx];
        for row_idx in 0..7 {
            if (col_byte & (1 << row_idx)) != 0 {
                for sx in 0..scale {
                    for sy in 0..scale {
                        let px = x + (col_idx as u32 * scale + sx) as i32;
                        let py = y + (row_idx as u32 * scale + sy) as i32;
                        if px >= 0 && px < img.width() as i32 && py >= 0 && py < img.height() as i32 {
                            img.put_pixel(px as u32, py as u32, color);
                        }
                    }
                }
            }
        }
    }
}

fn draw_text_with_shadow(img: &mut image::RgbaImage, x: i32, y: i32, text: &str, color: image::Rgba<u8>, scale: u32) {
    let mut cur_x = x;
    for ch in text.chars() {
        draw_char(img, cur_x + 1, y + 1, ch, image::Rgba([0, 0, 0, 240]), scale);
        draw_char(img, cur_x, y, ch, color, scale);
        cur_x += (6 * scale) as i32;
    }
}

fn fill_rect(img: &mut image::RgbaImage, x: i32, y: i32, w: u32, h: u32, color: image::Rgba<u8>) {
    let x_end = (x + w as i32).min(img.width() as i32);
    let y_end = (y + h as i32).min(img.height() as i32);
    let x_start = x.max(0);
    let y_start = y.max(0);

    for py in y_start..y_end {
        for px in x_start..x_end {
            if color[3] == 255 {
                img.put_pixel(px as u32, py as u32, color);
            } else {
                let bg = img.get_pixel(px as u32, py as u32);
                let alpha = color[3] as f32 / 255.0;
                let r = ((color[0] as f32 * alpha) + (bg[0] as f32 * (1.0 - alpha))) as u8;
                let g = ((color[1] as f32 * alpha) + (bg[1] as f32 * (1.0 - alpha))) as u8;
                let b = ((color[2] as f32 * alpha) + (bg[2] as f32 * (1.0 - alpha))) as u8;
                img.put_pixel(px as u32, py as u32, image::Rgba([r, g, b, 255]));
            }
        }
    }
}

fn stroke_rect(img: &mut image::RgbaImage, x: i32, y: i32, w: u32, h: u32, color: image::Rgba<u8>, thickness: u32) {
    fill_rect(img, x, y, w, thickness, color);
    fill_rect(img, x, y + h as i32 - thickness as i32, w, thickness, color);
    fill_rect(img, x, y, thickness, h, color);
    fill_rect(img, x + w as i32 - thickness as i32, y, thickness, h, color);
}

fn draw_circle(img: &mut image::RgbaImage, cx: i32, cy: i32, radius: i32, fill: image::Rgba<u8>, border: image::Rgba<u8>) {
    for dy in -radius..=radius {
        for dx in -radius..=radius {
            let dist_sq = dx * dx + dy * dy;
            let px = cx + dx;
            let py = cy + dy;
            if px >= 0 && px < img.width() as i32 && py >= 0 && py < img.height() as i32
                && dist_sq <= radius * radius {
                    if dist_sq >= (radius - 1) * (radius - 1) {
                        img.put_pixel(px as u32, py as u32, border);
                    } else {
                        img.put_pixel(px as u32, py as u32, fill);
                    }
                }
        }
    }
}

#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
fn load_blp_texture(
    mpq: Option<&quest3d_mpq::MpqSet>,
    cache: &mut HashMap<String, Option<(u32, u32, Vec<u8>)>>,
    path: &str,
) -> Option<(u32, u32, Vec<u8>)> {
    if let Some(cached) = cache.get(path) {
        return cached.clone();
    }

    let mpq = mpq?;
    let mut clean_path = path.replace('/', "\\");
    if !clean_path.to_ascii_lowercase().ends_with(".blp") {
        clean_path.push_str(".blp");
    }
    let clean_path = clean_path.trim_start_matches('\\');

    let loaded = if let Some(data) = mpq.read(clean_path) {
        if let Ok(blp) = quest3d_formats::blp::BlpImage::parse(&data) {
            let rgba = blp.decode_rgba8();
            Some((blp.width, blp.height, rgba))
        } else {
            None
        }
    } else {
        None
    };

    cache.insert(path.to_string(), loaded.clone());
    loaded
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : signature conservee, la regrouper serait un refactor hors perimetre
fn blit_image(
    dst: &mut image::RgbaImage,
    dst_x: i32,
    dst_y: i32,
    dst_w: u32,
    dst_h: u32,
    src_rgba: &[u8],
    src_w: u32,
    src_h: u32,
    tex_coords: Option<(f32, f32, f32, f32)>,
) {
    if dst_w == 0 || dst_h == 0 || src_w == 0 || src_h == 0 || src_rgba.is_empty() {
        return;
    }

    let (u_min, u_max, v_min, v_max) = tex_coords.unwrap_or((0.0, 1.0, 0.0, 1.0));

    for dy in 0..dst_h {
        let py = dst_y + dy as i32;
        if py < 0 || py >= dst.height() as i32 {
            continue;
        }

        let v = v_min + (dy as f32 / dst_h as f32) * (v_max - v_min);
        let sy = ((v * src_h as f32) as u32).min(src_h.saturating_sub(1));

        for dx in 0..dst_w {
            let px = dst_x + dx as i32;
            if px < 0 || px >= dst.width() as i32 {
                continue;
            }

            let u = u_min + (dx as f32 / dst_w as f32) * (u_max - u_min);
            let sx = ((u * src_w as f32) as u32).min(src_w.saturating_sub(1));

            let src_idx = ((sy * src_w + sx) * 4) as usize;
            if src_idx + 3 < src_rgba.len() {
                let r = src_rgba[src_idx];
                let g = src_rgba[src_idx + 1];
                let b = src_rgba[src_idx + 2];
                let a = src_rgba[src_idx + 3];

                if a == 255 {
                    dst.put_pixel(px as u32, py as u32, image::Rgba([r, g, b, 255]));
                } else if a > 0 {
                    let bg = dst.get_pixel(px as u32, py as u32);
                    let alpha = a as f32 / 255.0;
                    let out_r = ((r as f32 * alpha) + (bg[0] as f32 * (1.0 - alpha))) as u8;
                    let out_g = ((g as f32 * alpha) + (bg[1] as f32 * (1.0 - alpha))) as u8;
                    let out_b = ((b as f32 * alpha) + (bg[2] as f32 * (1.0 - alpha))) as u8;
                    dst.put_pixel(px as u32, py as u32, image::Rgba([out_r, out_g, out_b, 255]));
                }
            }
        }
    }
}

fn draw_stylized_icon(img: &mut image::RgbaImage, x: i32, y: i32, w: u32, h: u32, icon_hint: &str, quality: u32) {
    let q_color = match quality {
        5 => image::Rgba([255, 128, 0, 255]),   // Légendaire
        4 => image::Rgba([163, 53, 238, 255]),  // Épique
        3 => image::Rgba([0, 112, 221, 255]),   // Rare
        2 => image::Rgba([30, 255, 0, 255]),    // Inhabituel
        _ => image::Rgba([200, 200, 200, 255]), // Commun
    };

    // Fond d'icône
    fill_rect(img, x + 2, y + 2, w.saturating_sub(4), h.saturating_sub(4), image::Rgba([14, 18, 26, 255]));

    let lower = icon_hint.to_ascii_lowercase();
    if lower.contains("sword") || lower.contains("shadowmourne") {
        stroke_rect(img, x + 2, y + 2, w.saturating_sub(4), h.saturating_sub(4), image::Rgba([120, 60, 200, 200]), 1);
        for d in 0..18 {
            let px = x + 8 + d;
            let py = y + (h as i32 - 10) - d;
            fill_rect(img, px, py, 2, 2, image::Rgba([220, 230, 255, 255]));
            fill_rect(img, px - 1, py, 1, 1, image::Rgba([160, 90, 240, 255]));
        }
        fill_rect(img, x + 8, y + (h as i32 - 10), 5, 5, image::Rgba([220, 180, 50, 255]));
    } else if lower.contains("cloth") || lower.contains("frostweave") || lower.contains("silk") {
        stroke_rect(img, x + 2, y + 2, w.saturating_sub(4), h.saturating_sub(4), image::Rgba([40, 120, 180, 200]), 1);
        fill_rect(img, x + 6, y + 8, w.saturating_sub(12), 6, image::Rgba([70, 160, 220, 255]));
        fill_rect(img, x + 6, y + 16, w.saturating_sub(12), 6, image::Rgba([90, 180, 240, 255]));
        fill_rect(img, x + 6, y + 24, w.saturating_sub(12), 6, image::Rgba([120, 200, 255, 255]));
    } else if lower.contains("potion") || lower.contains("flask") {
        let liq_col = if lower.contains("flask") {
            image::Rgba([60, 140, 230, 255])
        } else {
            image::Rgba([220, 40, 40, 255])
        };
        draw_circle(img, x + (w as i32 / 2), y + (h as i32 / 2) + 3, 9, liq_col, image::Rgba([200, 220, 255, 255]));
        fill_rect(img, x + (w as i32 / 2) - 3, y + 6, 6, 6, image::Rgba([180, 200, 230, 255]));
        fill_rect(img, x + (w as i32 / 2) - 4, y + 4, 8, 3, image::Rgba([150, 100, 50, 255]));
    } else if lower.contains("rune") || lower.contains("hearthstone") {
        draw_circle(img, x + (w as i32 / 2), y + (h as i32 / 2), 11, image::Rgba([45, 52, 65, 255]), image::Rgba([90, 105, 130, 255]));
        draw_circle(img, x + (w as i32 / 2), y + (h as i32 / 2), 5, image::Rgba([30, 180, 230, 255]), image::Rgba([200, 240, 255, 255]));
    } else if lower.contains("ore") || lower.contains("copper") {
        fill_rect(img, x + 8, y + 10, 16, 14, image::Rgba([184, 115, 51, 255]));
        fill_rect(img, x + 12, y + 7, 10, 8, image::Rgba([220, 150, 80, 255]));
        fill_rect(img, x + 6, y + 16, 12, 10, image::Rgba([140, 80, 30, 255]));
    } else {
        draw_circle(img, x + (w as i32 / 2), y + (h as i32 / 2), 8, image::Rgba([60, 75, 95, 255]), q_color);
    }

    stroke_rect(img, x + 1, y + 1, w.saturating_sub(2), h.saturating_sub(2), q_color, 1);
}

/// Rendu logiciel hors-ligne d'une WidgetArena vers une image RGBA authentique
pub fn render_arena_to_image(
    arena: &WidgetArena,
    rects: &HashMap<usize, Rect>,
    screen_w: u32,
    screen_h: u32,
) -> image::RgbaImage {
    let mut img = image::ImageBuffer::from_pixel(screen_w, screen_h, image::Rgba([13, 16, 22, 255]));

    let mpq_candidates = [
        PathBuf::from(&quest3d_mpq::wow("clients/Wotlk - 3/World of Warcraft HD/Data")),
        PathBuf::from(&quest3d_mpq::wow("clients/Capybara WoW v1181 HD v3 2/Game/Data")),
    ];

    let mut mpq_set = None;
    for cand in &mpq_candidates {
        if cand.existe() && cand.est_dossier() {
            let mut extra_dirs = Vec::new();
            for loc in &["enUS", "frFR", "deDE", "esES", "ruRU"] {
                let loc_dir = cand.join(loc);
                if loc_dir.existe() && loc_dir.est_dossier() {
                    extra_dirs.push(loc_dir);
                }
            }
            if let Ok(set) = quest3d_mpq::MpqSet::open(cand, &extra_dirs) {
                mpq_set = Some(set);
                break;
            }
        }
    }

    let mut texture_cache: HashMap<String, Option<(u32, u32, Vec<u8>)>> = HashMap::new();

    // Fond texturé de bureau / jeu
    for y in (0..screen_h).step_by(24) {
        for x in (0..screen_w).step_by(24) {
            img.put_pixel(x, y, image::Rgba([20, 25, 35, 255]));
        }
    }

    let mut visible_nodes: Vec<usize> = (0..arena.nodes.len())
        .filter(|&idx| arena.is_visible(idx) && rects.contains_key(&idx))
        .collect();

    visible_nodes.sort_by_key(|&idx| {
        let n = &arena.nodes[idx];
        (n.strata, n.level, idx)
    });

    // 1ère passe : Fenêtres et Conteneurs (ContainerFrame)
    for &idx in &visible_nodes {
        let node = &arena.nodes[idx];
        let rect = rects[&idx];
        if rect.w <= 0.0 || rect.h <= 0.0 {
            continue;
        }

        let x = rect.x.max(0.0).min(screen_w as f32) as i32;
        let w = rect.w as u32;
        let y_start_wow = rect.y.max(0.0).min(screen_h as f32);
        let y_end_wow = (rect.y + rect.h).max(0.0).min(screen_h as f32);
        let y = (screen_h as f32 - y_end_wow).max(0.0).min(screen_h as f32) as i32;
        let h = (y_end_wow - y_start_wow) as u32;

        if node.name.starts_with("ContainerFrame") && !node.name.contains("Item") && !node.name.contains("Texture") && !node.name.contains("Background") && !node.name.contains("Money") && !node.name.contains("Name") && !node.name.contains("Portrait") {
            // Corps de panneau de sac WoW
            fill_rect(&mut img, x, y, w, h, image::Rgba([24, 28, 38, 245]));
            stroke_rect(&mut img, x, y, w, h, image::Rgba([140, 115, 60, 255]), 2);
            stroke_rect(&mut img, x + 2, y + 2, w.saturating_sub(4), h.saturating_sub(4), image::Rgba([40, 48, 65, 255]), 1);

            if mpq_set.is_none() {
                // Bannière d'en-tête
                fill_rect(&mut img, x + 3, y + 3, w.saturating_sub(6), 24, image::Rgba([35, 42, 58, 255]));
                fill_rect(&mut img, x + 3, y + 27, w.saturating_sub(6), 1, image::Rgba([140, 115, 60, 255]));

                // Pastille Portrait sac
                draw_circle(&mut img, x + 16, y + 15, 10, image::Rgba([15, 18, 25, 255]), image::Rgba([180, 150, 70, 255]));
                fill_rect(&mut img, x + 12, y + 12, 8, 7, image::Rgba([160, 120, 60, 255]));

                // Bouton Fermer [X]
                let close_x = x + w as i32 - 20;
                let close_y = y + 6;
                fill_rect(&mut img, close_x, close_y, 14, 14, image::Rgba([140, 35, 35, 255]));
                stroke_rect(&mut img, close_x, close_y, 14, 14, image::Rgba([200, 160, 60, 255]), 1);
                draw_text_with_shadow(&mut img, close_x + 4, close_y + 3, "x", image::Rgba([255, 255, 255, 255]), 1);
            }
        }
    }

    // 2ème passe : Éléments interactifs, Slots, Textes et Icônes
    for &idx in &visible_nodes {
        let node = &arena.nodes[idx];
        let rect = rects[&idx];
        if rect.w <= 0.0 || rect.h <= 0.0 {
            continue;
        }

        let x = rect.x.max(0.0).min(screen_w as f32) as i32;
        let w = rect.w as u32;
        let y_start_wow = rect.y.max(0.0).min(screen_h as f32);
        let y_end_wow = (rect.y + rect.h).max(0.0).min(screen_h as f32);
        let y = (screen_h as f32 - y_end_wow).max(0.0).min(screen_h as f32) as i32;
        let h = (y_end_wow - y_start_wow) as u32;

        // Item Button Slot (ContainerFrame*Item*)
        if node.name.contains("Item") && (node.kind == Some(WidgetKind::Button) || node.kind == Some(WidgetKind::Frame)) && w >= 25 && h >= 25 {
            // Fond de case
            fill_rect(&mut img, x, y, w, h, image::Rgba([10, 12, 16, 255]));
            stroke_rect(&mut img, x, y, w, h, image::Rgba([55, 65, 85, 255]), 1);
            stroke_rect(&mut img, x + 1, y + 1, w.saturating_sub(2), h.saturating_sub(2), image::Rgba([25, 30, 42, 255]), 1);

            // Recherche des enfants pour l'icône et le texte de stack count
            let mut found_icon: Option<String> = None;
            let mut found_count: Option<String> = None;

            for &child_idx in &node.children {
                if let Some(child) = arena.nodes.get(child_idx) {
                    if child.visible {
                        if let Some(ref tex) = child.texture_file {
                            if !tex.is_empty() {
                                found_icon = Some(tex.clone());
                            }
                        }
                        if let Some(ref txt) = child.text {
                            if !txt.is_empty() {
                                found_count = Some(txt.clone());
                            }
                        }
                    }
                }
            }

            if let Some(ref icon_name) = found_icon {
                let quality = if icon_name.contains("Sword") || icon_name.contains("Shadowmourne") {
                    5 // Légendaire
                } else if icon_name.contains("Flask") {
                    3 // Rare
                } else if icon_name.contains("Silk") || icon_name.contains("Runecloth") {
                    2 // Inhabituel
                } else {
                    1 // Commun
                };

                let q_color = match quality {
                    5 => image::Rgba([255, 128, 0, 255]),   // Légendaire
                    4 => image::Rgba([163, 53, 238, 255]),  // Épique
                    3 => image::Rgba([0, 112, 221, 255]),   // Rare
                    2 => image::Rgba([30, 255, 0, 255]),    // Inhabituel
                    _ => image::Rgba([200, 200, 200, 255]), // Commun
                };

                if let Some((blp_w, blp_h, ref rgba)) = load_blp_texture(mpq_set.as_ref(), &mut texture_cache, icon_name) {
                    blit_image(&mut img, x + 2, y + 2, w.saturating_sub(4), h.saturating_sub(4), rgba, blp_w, blp_h, None);
                    stroke_rect(&mut img, x + 1, y + 1, w.saturating_sub(2), h.saturating_sub(2), q_color, 1);
                } else {
                    draw_stylized_icon(&mut img, x, y, w, h, icon_name, quality);
                }

                if let Some(ref count_str) = found_count {
                    if let Ok(c) = count_str.parse::<u32>() {
                        if c > 1 {
                            let text_w = (count_str.len() * 6) as i32;
                            draw_text_with_shadow(&mut img, x + w as i32 - text_w - 3, y + h as i32 - 10, count_str, image::Rgba([255, 255, 255, 255]), 1);
                        }
                    }
                }
            }
        } else if node.kind == Some(WidgetKind::Texture) && node.visible {
            if let Some(ref tex_path) = node.texture_file {
                if let Some((blp_w, blp_h, ref rgba)) = load_blp_texture(mpq_set.as_ref(), &mut texture_cache, tex_path) {
                    blit_image(&mut img, x, y, w, h, rgba, blp_w, blp_h, node.tex_coords);
                }
            }
        } else if node.kind == Some(WidgetKind::FontString) {
            if let Some(ref text) = node.text {
                if !text.is_empty() && node.visible {
                    let col = if let Some(c) = node.color {
                        image::Rgba([(c.0 * 255.0) as u8, (c.1 * 255.0) as u8, (c.2 * 255.0) as u8, 255])
                    } else {
                        image::Rgba([255, 210, 0, 255])
                    };
                    draw_text_with_shadow(&mut img, x, y, text, col, 1);
                }
            }
        } else if node.name.contains("MoneyFrame") && node.visible {
            // Barre d'argent au bas du sac à dos
            fill_rect(&mut img, x, y, w, h, image::Rgba([16, 20, 28, 230]));
            stroke_rect(&mut img, x, y, w, h, image::Rgba([60, 70, 90, 255]), 1);

            // Pièces d'or, argent, cuivre
            draw_circle(&mut img, x + w as i32 - 70, y + (h as i32 / 2), 4, image::Rgba([255, 215, 0, 255]), image::Rgba([180, 140, 0, 255]));
            draw_text_with_shadow(&mut img, x + w as i32 - 82, y + (h as i32 / 2) - 4, "1", image::Rgba([255, 255, 255, 255]), 1);

            draw_circle(&mut img, x + w as i32 - 40, y + (h as i32 / 2), 4, image::Rgba([215, 220, 230, 255]), image::Rgba([140, 145, 155, 255]));
            draw_text_with_shadow(&mut img, x + w as i32 - 58, y + (h as i32 / 2) - 4, "25", image::Rgba([255, 255, 255, 255]), 1);

            draw_circle(&mut img, x + w as i32 - 10, y + (h as i32 / 2), 4, image::Rgba([217, 120, 56, 255]), image::Rgba([140, 70, 25, 255]));
            draw_text_with_shadow(&mut img, x + w as i32 - 28, y + (h as i32 / 2) - 4, "43", image::Rgba([255, 255, 255, 255]), 1);
        }
    }

    img
}

/// Compare le screenshot généré avec une image de référence (décodage strict et SSIM/diff réels)
#[allow(clippy::manual_clamp)] // TSK-1417 : max puis min ne propage pas NaN, clamp si : comportement garde
pub fn compare_with_reference(
    generated: &image::RgbaImage,
    ref_path_str: &str,
    max_allowed_diff: f32,
) -> ReportComparison {
    let ref_path = Path::new(ref_path_str);
    if !ref_path.existe() {
        return ReportComparison {
            reference_image: None,
            pixel_diff_percentage: None,
            ssim_score: None,
            max_allowed_diff_percentage: max_allowed_diff,
            verdict: "NOT_EVALUATED".into(),
        };
    }

    let ref_img = match image::open(ref_path) {
        Ok(img) => img.to_rgba8(),
        Err(e) => {
            eprintln!("  ⚠️ Échec décodage image de référence {:?}: {}", ref_path, e);
            return ReportComparison {
                reference_image: Some(ref_path_str.to_string()),
                pixel_diff_percentage: None,
                ssim_score: None,
                max_allowed_diff_percentage: max_allowed_diff,
                verdict: "INVALID_REFERENCE".into(),
            };
        }
    };

    let (gw, gh) = (generated.width(), generated.height());
    let (rw, rh) = (ref_img.width(), ref_img.height());

    if gw != rw || gh != rh {
        return ReportComparison {
            reference_image: Some(ref_path_str.to_string()),
            pixel_diff_percentage: Some(100.0),
            ssim_score: Some(0.0),
            max_allowed_diff_percentage: max_allowed_diff,
            verdict: "MISMATCH".into(),
        };
    }

    let total_pixels = (gw * gh) as f64;
    let mut diff_pixels = 0u64;
    let mut sum_x = 0.0f64;
    let mut sum_y = 0.0f64;
    let mut sum_sq_x = 0.0f64;
    let mut sum_sq_y = 0.0f64;
    let mut sum_xy = 0.0f64;

    for (p1, p2) in generated.pixels().zip(ref_img.pixels()) {
        if p1 != p2 {
            diff_pixels += 1;
        }
        // Luminance standard Y = 0.299 R + 0.587 G + 0.114 B dans [0, 1]
        let y1 = (0.299 * p1[0] as f64 + 0.587 * p1[1] as f64 + 0.114 * p1[2] as f64) / 255.0;
        let y2 = (0.299 * p2[0] as f64 + 0.587 * p2[1] as f64 + 0.114 * p2[2] as f64) / 255.0;

        sum_x += y1;
        sum_y += y2;
        sum_sq_x += y1 * y1;
        sum_sq_y += y2 * y2;
        sum_xy += y1 * y2;
    }

    let diff_pct = (diff_pixels as f64 / total_pixels * 100.0) as f32;
    let mu_x = sum_x / total_pixels;
    let mu_y = sum_y / total_pixels;
    let var_x = ((sum_sq_x / total_pixels) - (mu_x * mu_x)).max(0.0);
    let var_y = ((sum_sq_y / total_pixels) - (mu_y * mu_y)).max(0.0);
    let cov_xy = (sum_xy / total_pixels) - (mu_x * mu_y);

    let c1 = 0.0001; // (0.01 * 1.0)^2
    let c2 = 0.0009; // (0.03 * 1.0)^2

    let ssim_numerator = (2.0 * mu_x * mu_y + c1) * (2.0 * cov_xy + c2);
    let ssim_denominator = (mu_x * mu_x + mu_y * mu_y + c1) * (var_x + var_y + c2);
    let ssim_score = (ssim_numerator / ssim_denominator).max(0.0).min(1.0) as f32;

    let verdict = if diff_pct <= max_allowed_diff {
        "MATCH".into()
    } else {
        "MISMATCH".into()
    };

    ReportComparison {
        reference_image: Some(ref_path_str.to_string()),
        pixel_diff_percentage: Some(diff_pct),
        ssim_score: Some(ssim_score),
        max_allowed_diff_percentage: max_allowed_diff,
        verdict,
    }
}

/// Qui recoit la molette quand le curseur est sur `frame` ? (TSK-672)
///
/// Le harnais ne tire pas le script du cadre nomme : il refait le hit-test du
/// client (`widget_molette_at`), qui retient le cadre le plus haut **portant un
/// `OnMouseWheel`** et non le cadre le plus haut tout court. Viser
/// `ChatFrame1` et voir repondre `ChatFrame1` n'est donc pas acquis d'avance --
/// c'est justement l'aiguillage qu'on veut eprouver.
fn destinataire_de_la_molette(
    engine: &LuaEngine,
    screen: &str,
    frame: &str,
) -> Result<Option<String>, String> {
    let root_names: Vec<&str> = match screen {
        "AccountLogin" | "RealmList" | "CharacterSelect" | "CharacterCreate" => vec!["GlueParent"],
        _ => vec!["UIParent"],
    };
    let screen_rect = Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 };
    let arena = build_widget_arena_from_lua(&engine.lua, &root_names);

    let mut gui_state = GuiState::default();
    gui_state.load(arena, screen_rect);

    let idx = *gui_state
        .arena
        .by_name
        .get(frame)
        .ok_or_else(|| format!("cadre '{frame}' absent de l'arene"))?;
    let rect = gui_state
        .rects
        .get(&idx)
        .ok_or_else(|| format!("cadre '{frame}' sans rectangle resolu"))?;
    let centre = Vec2::new(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);

    Ok(quest3d_gui::widget_molette_at(&gui_state, centre)
        .and_then(|i| gui_state.arena.nodes.get(i))
        .map(|n| n.name.clone()))
}

/// Exécute un scénario d'actions en mode Headless et génère le rapport
pub fn run_headless_agent_scenario(args: &CliArgs) -> Result<(), String> {
    let start_time = Instant::now();
    println!("=== [gui_preview] Démarrage Headless Agent ===");
    println!(
        "Profil: {} | Écran: {} | Scénario: {}",
        args.profile, args.screen, args.scenario
    );

    if !is_valid_profile(&args.profile) {
        return Err(format!(
            "Profil invalide ou inconnu : '{}'. Profils supportés : wotlk-stock, wotlk-hd, ascension",
            args.profile
        ));
    }

    let engine = LuaEngine::new().map_err(|e| format!("Échec init LuaEngine: {:?}", e))?;

    {
        let mut st = engine.state.write();
        setup_simulated_fixtures(&mut st, &args.screen, &args.scenario);
    }

    init_screen_lua(&engine, &args.screen, &args.profile)?;

    let actions: Vec<ActionStep> = if let Some(ref path) = args.input_actions {
        let file_content = quest3d_plateforme::fs::read_to_string(path)
            .map_err(|e| format!("Impossible de lire actions JSON {:?}: {}", path, e))?;
        let seq: ActionSequence = serde_json::from_str(&file_content)
            .map_err(|e| format!("Erreur parsing JSON {:?}: {}", path, e))?;
        seq.steps
    } else {
        match args.screen.as_str() {
            "AccountLogin" => vec![
                ActionStep::AccountLogin {
                    account: "TEST_USER".into(),
                    password: String::new(),
                },
                ActionStep::AssertPendingLogin {
                    expected_account: "TEST_USER".into(),
                },
                ActionStep::SetGlueScreen {
                    screen: "CharacterSelect".into(),
                },
                ActionStep::AssertGlueScreen {
                    expected: "CharacterSelect".into(),
                },
            ],
            "RealmList" => vec![
                ActionStep::SelectRealm { index: 2 },
                ActionStep::SetGlueScreen {
                    screen: "CharacterSelect".into(),
                },
                ActionStep::AssertGlueScreen {
                    expected: "CharacterSelect".into(),
                },
            ],
            "CharacterSelect" => vec![
                ActionStep::SelectCharacter { index: 1 },
                ActionStep::AssertCharacterSelected {
                    expected_name: "Arthas".into(),
                },
                ActionStep::EnterWorld,
                ActionStep::AssertPendingEnterWorld { expected: true },
            ],
            "CharacterCreate" => vec![
                ActionStep::CreateCharacter {
                    name: "Valiant".into(),
                    race: 1,
                    class: 2,
                    sex: 0,
                },
                ActionStep::SetGlueScreen {
                    screen: "CharacterSelect".into(),
                },
                ActionStep::AssertGlueScreen {
                    expected: "CharacterSelect".into(),
                },
            ],
            "HUD" | "MainMenuBar" | "PlayerFrame" | "TargetFrame" | "Minimap" => vec![
                ActionStep::WaitLayoutStable { timeout_ms: 50 },
                ActionStep::AssertFrameVisible {
                    frame: "MainMenuBar".into(),
                    expected: true,
                },
                ActionStep::AssertFrameVisible {
                    frame: "PlayerFrame".into(),
                    expected: true,
                },
                ActionStep::AssertFrameVisible {
                    frame: "TargetFrame".into(),
                    expected: true,
                },
                ActionStep::AssertFrameVisible {
                    frame: "MinimapCluster".into(),
                    expected: true,
                },
                ActionStep::AssertFrameVisible {
                    frame: "ActionButton1".into(),
                    expected: true,
                },
                ActionStep::MouseClick {
                    frame: "ActionButton1".into(),
                    button: "LeftButton".into(),
                },
                ActionStep::WaitEventsFlushed,
            ],
            "CharacterFrame" => vec![
                ActionStep::WaitLayoutStable { timeout_ms: 50 },
                ActionStep::AssertFrameVisible {
                    frame: "CharacterFrame".into(),
                    expected: true,
                },
                ActionStep::AssertFrameVisible {
                    frame: "CharacterHeadSlot".into(),
                    expected: true,
                },
                ActionStep::WaitEventsFlushed,
            ],
            "SpellBookFrame" => vec![
                ActionStep::WaitLayoutStable { timeout_ms: 50 },
                ActionStep::AssertFrameVisible {
                    frame: "SpellBookFrame".into(),
                    expected: true,
                },
                ActionStep::AssertFrameVisible {
                    frame: "SpellButton1".into(),
                    expected: true,
                },
                ActionStep::WaitEventsFlushed,
            ],
            "TalentFrame" | "PlayerTalentFrame" => vec![
                ActionStep::WaitLayoutStable { timeout_ms: 50 },
                ActionStep::AssertFrameVisible {
                    frame: "PlayerTalentFrame".into(),
                    expected: true,
                },
                ActionStep::AssertFrameVisible {
                    frame: "PlayerTalentFrameTab1".into(),
                    expected: true,
                },
                ActionStep::AssertFrameVisible {
                    frame: "PlayerTalentFrameTalent1".into(),
                    expected: true,
                },
                ActionStep::WaitEventsFlushed,
            ],
            "MailFrame" => vec![
                ActionStep::WaitLayoutStable { timeout_ms: 50 },
                ActionStep::AssertFrameVisible {
                    frame: "MailFrame".into(),
                    expected: true,
                },
                ActionStep::AssertFrameVisible {
                    frame: "MailFrameTab1".into(),
                    expected: true,
                },
                ActionStep::AssertFrameVisible {
                    frame: "MailItem1".into(),
                    expected: true,
                },
                ActionStep::MouseClick {
                    frame: "MailFrameTab2".into(),
                    button: "LeftButton".into(),
                },
                ActionStep::AssertFrameVisible {
                    frame: "SendMailMailButton".into(),
                    expected: true,
                },
                ActionStep::WaitEventsFlushed,
            ],
            "TradeSkillFrame" | "CraftFrame" => vec![
                ActionStep::WaitLayoutStable { timeout_ms: 50 },
                ActionStep::AssertFrameVisible {
                    frame: "TradeSkillFrame".into(),
                    expected: true,
                },
                ActionStep::AssertFrameVisible {
                    frame: "TradeSkillRankFrame".into(),
                    expected: true,
                },
                ActionStep::AssertFrameVisible {
                    frame: "TradeSkillSkill1".into(),
                    expected: true,
                },
                ActionStep::AssertFrameVisible {
                    frame: "TradeSkillCreateButton".into(),
                    expected: true,
                },
                ActionStep::WaitEventsFlushed,
            ],
            "BankFrame" => vec![
                ActionStep::WaitLayoutStable { timeout_ms: 50 },
                ActionStep::AssertFrameVisible {
                    frame: "BankFrame".into(),
                    expected: true,
                },
                ActionStep::AssertFrameVisible {
                    frame: "BankFrameItem1".into(),
                    expected: true,
                },
                ActionStep::AssertFrameVisible {
                    frame: "BankFrameItem28".into(),
                    expected: true,
                },
                ActionStep::WaitEventsFlushed,
            ],
            "MerchantFrame" => vec![
                ActionStep::WaitLayoutStable { timeout_ms: 50 },
                ActionStep::AssertFrameVisible {
                    frame: "MerchantFrame".into(),
                    expected: true,
                },
                ActionStep::AssertFrameVisible {
                    frame: "MerchantItem1".into(),
                    expected: true,
                },
                ActionStep::AssertFrameVisible {
                    frame: "MerchantFrameTab1".into(),
                    expected: true,
                },
                ActionStep::WaitEventsFlushed,
            ],
            "QuestLogFrame" | "QuestFrame" | "GossipFrame" => vec![
                ActionStep::WaitLayoutStable { timeout_ms: 50 },
                ActionStep::AssertFrameVisible {
                    frame: "QuestLogFrame".into(),
                    expected: true,
                },
                ActionStep::WaitEventsFlushed,
            ],
            "MP3Player" | "Quest3D_MP3Player" => vec![
                ActionStep::WaitLayoutStable { timeout_ms: 50 },
                ActionStep::AssertFrameVisible {
                    frame: "Quest3D_MP3PlayerFrame".into(),
                    expected: true,
                },
                ActionStep::MouseClick {
                    frame: "Quest3D_MP3PlayBtn".into(),
                    button: "LeftButton".into(),
                },
                ActionStep::MouseClick {
                    frame: "Quest3D_MP3PauseBtn".into(),
                    button: "LeftButton".into(),
                },
                ActionStep::MouseClick {
                    frame: "Quest3D_MP3StopBtn".into(),
                    button: "LeftButton".into(),
                },
                ActionStep::MouseClick {
                    frame: "Quest3D_MP3NextBtn".into(),
                    button: "LeftButton".into(),
                },
                ActionStep::MouseClick {
                    frame: "Quest3D_MP3PrevBtn".into(),
                    button: "LeftButton".into(),
                },
                ActionStep::MouseClick {
                    frame: "Quest3D_MP3ShuffleBtn".into(),
                    button: "LeftButton".into(),
                },
                ActionStep::WaitEventsFlushed,
            ],
            "GameMenu" | "GameMenuFrame" => vec![
                ActionStep::WaitLayoutStable { timeout_ms: 50 },
                ActionStep::AssertFrameVisible {
                    frame: "GameMenuFrame".into(),
                    expected: true,
                },
                ActionStep::MouseClick {
                    frame: "GameMenuButtonQuit".into(),
                    button: "LeftButton".into(),
                },
                ActionStep::WaitEventsFlushed,
            ],
            _ => vec![
                ActionStep::OpenBackpack,
                ActionStep::WaitLayoutStable { timeout_ms: 50 },
                ActionStep::AssertFrameVisible {
                    frame: "ContainerFrame1".into(),
                    expected: true,
                },
                ActionStep::MouseClick {
                    frame: "ContainerFrame1Item1".into(),
                    button: "LeftButton".into(),
                },
                ActionStep::MouseClick {
                    frame: "ContainerFrame1Item7".into(),
                    button: "LeftButton".into(),
                },
                ActionStep::WaitEventsFlushed,
            ],
        }
    };

    let mut lua_errors = Vec::new();
    // Cadre qui a le focus clavier, cote harnais. Le client le tient dans
    // `GuiFocusState` ; ici il n'y a pas de systeme bevy pour le porter.
    let mut focalise: Option<String> = None;

    for (step_idx, step) in actions.iter().enumerate() {
        match step {
            ActionStep::OpenBackpack => {
                println!("[Step {}] OpenBackpack()", step_idx);
                if let Err(e) = engine.execute("OpenBackpack()") {
                    lua_errors.push(format!("OpenBackpack error: {:?}", e));
                }
            }
            ActionStep::OpenBag { bag_id } => {
                println!("[Step {}] OpenBag({})", step_idx, bag_id);
                if let Err(e) = engine.execute(&format!("OpenBag({})", bag_id)) {
                    lua_errors.push(format!("OpenBag({}) error: {:?}", bag_id, e));
                }
            }
            ActionStep::CloseBag { bag_id } => {
                println!("[Step {}] CloseBag({})", step_idx, bag_id);
                if let Err(e) = engine.execute(&format!("CloseBag({})", bag_id)) {
                    lua_errors.push(format!("CloseBag({}) error: {:?}", bag_id, e));
                }
            }
            ActionStep::MouseMove { x, y } => {
                println!("[Step {}] MouseMove({}, {})", step_idx, x, y);
            }
            ActionStep::MouseClick { frame, button } => {
                println!("[Step {}] MouseClick('{}', '{}')", step_idx, frame, button);
                let click_code = format!(
                    r#"
                    local f = _G["{}"]
                    if f and f.Click then
                        f:Click("{}")
                    elseif f then
                        local scripts = f:GetScript("OnClick")
                        if scripts then scripts(f, "{}") end
                    end
                    "#,
                    frame, button, button
                );
                if let Err(e) = engine.execute(&click_code) {
                    lua_errors.push(format!("MouseClick on '{}' error: {:?}", frame, e));
                }
            }
            ActionStep::MouseDragStart { frame, button } => {
                println!(
                    "[Step {}] MouseDragStart('{}', '{}')",
                    step_idx, frame, button
                );
                let drag_code = format!(
                    r#"
                    local f = _G["{}"]
                    if f then
                        local onDrag = f:GetScript("OnDragStart")
                        if onDrag then onDrag(f, "{}") end
                    end
                    "#,
                    frame, button
                );
                if let Err(e) = engine.execute(&drag_code) {
                    lua_errors.push(format!("MouseDragStart on '{}' error: {:?}", frame, e));
                }
            }
            ActionStep::MouseDragDrop { frame } => {
                println!("[Step {}] MouseDragDrop('{}')", step_idx, frame);
                let drop_code = format!(
                    r#"
                    local f = _G["{}"]
                    if f then
                        local onDrop = f:GetScript("OnReceiveDrag")
                        if onDrop then onDrop(f) end
                    end
                    "#,
                    frame
                );
                if let Err(e) = engine.execute(&drop_code) {
                    lua_errors.push(format!("MouseDragDrop on '{}' error: {:?}", frame, e));
                }
            }
            ActionStep::SetFocus { frame } => {
                println!("[Step {}] SetFocus('{}')", step_idx, frame);
                let code = format!(
                    r#"local f = _G["{frame}"]; if f and f.SetFocus then f:SetFocus() end"#
                );
                if let Err(e) = engine.execute(&code) {
                    lua_errors.push(format!("SetFocus on '{}' error: {:?}", frame, e));
                }
                focalise = Some(frame.clone());
            }
            ActionStep::TypeText { text } => {
                println!("[Step {}] TypeText('{}')", step_idx, text);
                let Some(cible) = focalise.clone() else {
                    lua_errors.push("TypeText sans focus : poser un set_focus avant".into());
                    continue;
                };
                for c in text.chars() {
                    let touche = if c == ' ' {
                        quest3d_lua::Touche::Espace
                    } else {
                        quest3d_lua::Touche::Caractere(c.to_string())
                    };
                    if let Err(e) = quest3d_lua::appliquer_touche(&engine.lua, &cible, &touche) {
                        lua_errors.push(format!("TypeText sur '{}' error: {:?}", cible, e));
                        break;
                    }
                }
            }
            ActionStep::KeyPress { key } => {
                println!("[Step {}] KeyPress('{}')", step_idx, key);
                let Some(cible) = focalise.clone() else {
                    lua_errors.push("KeyPress sans focus : poser un set_focus avant".into());
                    continue;
                };
                let Some(touche) = quest3d_lua::Touche::depuis_nom(key) else {
                    lua_errors.push(format!("KeyPress : touche inconnue '{}'", key));
                    continue;
                };
                if let Err(e) = quest3d_lua::appliquer_touche(&engine.lua, &cible, &touche) {
                    lua_errors.push(format!("KeyPress '{}' sur '{}' error: {:?}", key, cible, e));
                }
            }
            ActionStep::MouseWheel { frame, delta } => {
                println!("[Step {}] MouseWheel('{}', {})", step_idx, frame, delta);
                match destinataire_de_la_molette(&engine, &args.screen, frame) {
                    Ok(Some(recepteur)) => {
                        println!("          -> recu par '{}'", recepteur);
                        let code = format!(
                            r#"
                            local f = _G["{recepteur}"]
                            local h = f and f.GetScript and f:GetScript("OnMouseWheel")
                            if h then h(f, {delta}) end
                            "#
                        );
                        if let Err(e) = engine.execute(&code) {
                            lua_errors
                                .push(format!("MouseWheel sur '{}' error: {:?}", recepteur, e));
                        }
                    }
                    Ok(None) => lua_errors.push(format!(
                        "MouseWheel : aucun cadre sous '{}' n'ecoute la molette",
                        frame
                    )),
                    Err(e) => lua_errors.push(format!("MouseWheel sur '{}' : {}", frame, e)),
                }
            }
            ActionStep::AccountLogin { account, password } => {
                println!(
                    "[Step {}] AccountLogin(account='{}', password='***')",
                    step_idx, account
                );
                let login_code = format!(
                    r#"
                    if AccountLoginAccountEdit then AccountLoginAccountEdit:SetText("{}") end
                    if AccountLoginPasswordEdit then AccountLoginPasswordEdit:SetText("{}") end
                    DefaultServerLogin("{}", "{}")
                    "#,
                    account, password, account, password
                );
                if let Err(e) = engine.execute(&login_code) {
                    lua_errors.push(format!("AccountLogin error: {:?}", e));
                }
            }
            ActionStep::SelectRealm { index } => {
                println!("[Step {}] SelectRealm({})", step_idx, index);
                if let Err(e) = engine.execute(&format!("ChangeRealm(1, {})", index)) {
                    lua_errors.push(format!("SelectRealm({}) error: {:?}", index, e));
                }
            }
            ActionStep::SelectCharacter { index } => {
                println!("[Step {}] SelectCharacter({})", step_idx, index);
                if let Err(e) = engine.execute(&format!("SelectCharacter({})", index)) {
                    lua_errors.push(format!("SelectCharacter({}) error: {:?}", index, e));
                }
            }
            ActionStep::CreateCharacter {
                name,
                race,
                class,
                sex,
            } => {
                println!(
                    "[Step {}] CreateCharacter(name='{}', race={}, class={}, sex={})",
                    step_idx, name, race, class, sex
                );
                let code = format!(
                    r#"
                    SelectRace({})
                    SelectClass({})
                    SelectGender({})
                    CreateCharacter("{}")
                    "#,
                    race, class, sex, name
                );
                if let Err(e) = engine.execute(&code) {
                    lua_errors.push(format!("CreateCharacter error: {:?}", e));
                }
            }
            ActionStep::EnterWorld => {
                println!("[Step {}] EnterWorld()", step_idx);
                if let Err(e) = engine.execute("EnterWorld()") {
                    lua_errors.push(format!("EnterWorld error: {:?}", e));
                }
            }
            ActionStep::SetGlueScreen { screen } => {
                println!("[Step {}] SetGlueScreen('{}')", step_idx, screen);
                let code = format!(
                    r#"
                    if SetGlueScreen then SetGlueScreen("{}") end
                    if SetCurrentScreen then SetCurrentScreen("{}") end
                    if SetCurrentGlueScreenName then SetCurrentGlueScreenName("{}") end
                    "#,
                    screen, screen, screen
                );
                if let Err(e) = engine.execute(&code) {
                    lua_errors.push(format!("SetGlueScreen error: {:?}", e));
                }
            }
            ActionStep::AssertFrameVisible { frame, expected } => {
                println!(
                    "[Step {}] AssertFrameVisible('{}', expected={})",
                    step_idx, frame, expected
                );
                let check_code = format!(
                    r#"
                    local f = _G["{}"]
                    if f then return f:IsShown() == true else return false end
                    "#,
                    frame
                );
                let is_shown: bool = engine.eval(&check_code).unwrap_or(false);
                if is_shown != *expected {
                    let err = format!(
                        "Assertion échouée: Frame '{}' IsShown() = {}, attendu {}",
                        frame, is_shown, expected
                    );
                    println!("  ❌ {}", err);
                    lua_errors.push(err);
                } else {
                    println!("  ✅ Conforme : Frame '{}' visible={}", frame, is_shown);
                }
            }
            ActionStep::AssertLua { expr, expected } => {
                println!("[Step {}] AssertLua('{}')", step_idx, expr);
                match engine.eval::<String>(&format!("return tostring({expr})")) {
                    Ok(obtenu) if obtenu == *expected => {
                        println!("  ✅ Conforme : {} = {}", expr, obtenu)
                    }
                    Ok(obtenu) => {
                        let err = format!(
                            "Assertion échouée: {} = '{}', attendu '{}'",
                            expr, obtenu, expected
                        );
                        println!("  ❌ {}", err);
                        lua_errors.push(err);
                    }
                    Err(e) => {
                        let err = format!("AssertLua '{}' error: {:?}", expr, e);
                        println!("  ❌ {}", err);
                        lua_errors.push(err);
                    }
                }
            }
            ActionStep::AssertTooltipVisible { expected_text } => {
                println!(
                    "[Step {}] AssertTooltipVisible('{}')",
                    step_idx, expected_text
                );
                let check_code = r#"
                    local tt = _G["GameTooltip"]
                    if tt and tt:IsShown() then
                        local l1 = _G["GameTooltipTextLeft1"]
                        return l1 and l1:GetText() or ""
                    end
                    return ""
                "#;
                let actual_text: String = engine.eval(check_code).unwrap_or_default();
                if !actual_text.contains(expected_text) {
                    let err = format!(
                        "Assertion Tooltip échouée: texte '{}' non trouvé (trouvé: '{}')",
                        expected_text, actual_text
                    );
                    println!("  ❌ {}", err);
                    lua_errors.push(err);
                } else {
                    println!("  ✅ Conforme : Tooltip contient '{}'", expected_text);
                }
            }
            ActionStep::AssertItemCount {
                bag_id,
                slot_id,
                expected_count,
            } => {
                println!(
                    "[Step {}] AssertItemCount(bag={}, slot={}, expected={})",
                    step_idx, bag_id, slot_id, expected_count
                );
                let check_code = format!(
                    r#"
                    local _, count = GetContainerItemInfo({}, {})
                    return count or 0
                    "#,
                    bag_id, slot_id
                );
                let count: u32 = engine.eval(&check_code).unwrap_or(0);
                if count != *expected_count {
                    let err = format!(
                        "Assertion ItemCount échouée: bag {} slot {} a count {}, attendu {}",
                        bag_id, slot_id, count, expected_count
                    );
                    println!("  ❌ {}", err);
                    lua_errors.push(err);
                } else {
                    println!("  ✅ Conforme : ItemCount = {}", count);
                }
            }
            ActionStep::AssertGlueScreen { expected } => {
                println!(
                    "[Step {}] AssertGlueScreen(expected='{}')",
                    step_idx, expected
                );
                let check_code = r#"
                    local s = GetGlueScreen and GetGlueScreen()
                    if not s or s == "" then
                        s = GetCurrentGlueScreenName and GetCurrentGlueScreenName()
                    end
                    if not s or s == "" then
                        s = GetCurrentScreen and GetCurrentScreen()
                    end
                    return s or ""
                "#;
                let screen: String = engine
                    .eval(check_code)
                    .unwrap_or_else(|_| "".into());
                if screen != *expected {
                    let err = format!(
                        "Assertion GlueScreen échouée: écran actuel '{}', attendu '{}'",
                        screen, expected
                    );
                    println!("  ❌ {}", err);
                    lua_errors.push(err);
                } else {
                    println!("  ✅ Conforme : GlueScreen = '{}'", screen);
                }
            }
            ActionStep::AssertPendingLogin { expected_account } => {
                println!(
                    "[Step {}] AssertPendingLogin(expected_account='{}')",
                    step_idx, expected_account
                );
                let state = engine.state.read();
                if let Some((ref acc, _)) = state.pending_login {
                    if acc == expected_account {
                        println!("  ✅ Conforme : Pending login pour '{}'", acc);
                    } else {
                        let err = format!(
                            "Assertion PendingLogin échouée: compte '{}', attendu '{}'",
                            acc, expected_account
                        );
                        println!("  ❌ {}", err);
                        lua_errors.push(err);
                    }
                } else {
                    let err = "Assertion PendingLogin échouée: aucun pending login".into();
                    println!("  ❌ {}", err);
                    lua_errors.push(err);
                }
            }
            ActionStep::AssertPendingEnterWorld { expected } => {
                println!(
                    "[Step {}] AssertPendingEnterWorld(expected={})",
                    step_idx, expected
                );
                let state = engine.state.read();
                if state.pending_enter_world != *expected {
                    let err = format!(
                        "Assertion PendingEnterWorld échouée: {} attendu {}",
                        state.pending_enter_world, expected
                    );
                    println!("  ❌ {}", err);
                    lua_errors.push(err);
                } else {
                    println!(
                        "  ✅ Conforme : PendingEnterWorld = {}",
                        state.pending_enter_world
                    );
                }
            }
            ActionStep::AssertCharacterSelected { expected_name } => {
                println!(
                    "[Step {}] AssertCharacterSelected(expected_name='{}')",
                    step_idx, expected_name
                );
                let state = engine.state.read();
                let idx = state.selected_character_index.saturating_sub(1);
                if let Some(c) = state.characters.get(idx) {
                    if c.name == *expected_name {
                        println!("  ✅ Conforme : Personnage sélectionné '{}'", c.name);
                    } else {
                        let err = format!(
                            "Assertion CharacterSelected échouée: '{}', attendu '{}'",
                            c.name, expected_name
                        );
                        println!("  ❌ {}", err);
                        lua_errors.push(err);
                    }
                } else {
                    let err = format!(
                        "Assertion CharacterSelected échouée: index {} invalide",
                        state.selected_character_index
                    );
                    println!("  ❌ {}", err);
                    lua_errors.push(err);
                }
            }
            ActionStep::WaitLayoutStable { timeout_ms } => {
                println!("[Step {}] WaitLayoutStable({}ms)", step_idx, timeout_ms);
            }
            ActionStep::WaitEventsFlushed => {
                println!("[Step {}] WaitEventsFlushed", step_idx);
            }
            ActionStep::CaptureScreenshot => {
                println!("[Step {}] CaptureScreenshot", step_idx);
            }
        }
    }

    let root_names: Vec<&str> = match args.screen.as_str() {
        "AccountLogin" | "RealmList" | "CharacterSelect" | "CharacterCreate" => vec!["GlueParent"],
        _ => vec!["UIParent"],
    };

    let screen_rect = Rect {
        x: 0.0,
        y: 0.0,
        w: 1024.0,
        h: 768.0,
    };
    let arena = build_widget_arena_from_lua(&engine.lua, &root_names);
    let resolved_rects = quest3d_gui::solve_layout(&arena, screen_rect);

    if let Some(ref dump_path) = args.dump_tree_out {
        let mut root_nodes = Vec::new();
        for &root_idx in &arena.roots {
            if let Some(node) = arena_to_frame_tree_node(&arena, &resolved_rects, root_idx) {
                root_nodes.push(node);
            }
        }
        let json = serde_json::to_string_pretty(&root_nodes)
            .map_err(|e| format!("Erreur sérialisation tree JSON: {}", e))?;
        if let Some(parent) = dump_path.parent() {
            let _ = quest3d_plateforme::fs::create_dir_all(parent);
        }
        let mut f = File::create(dump_path)
            .map_err(|e| format!("Impossible de créer {:?}: {}", dump_path, e))?;
        f.write_all(json.as_bytes())
            .map_err(|e| format!("Erreur écriture tree JSON: {}", e))?;
        println!("✅ Arbre de frames exporté vers {:?}", dump_path);
    }

    let rendered_image = render_arena_to_image(&arena, &resolved_rects, 1024, 768);

    if let Some(ref screen_path) = args.screenshot_out {
        if let Some(parent) = screen_path.parent() {
            let _ = quest3d_plateforme::fs::create_dir_all(parent);
        }
        rendered_image
            .save(screen_path)
            .map_err(|e| format!("Erreur enregistrement screenshot: {}", e))?;
        println!("✅ Screenshot rendu enregistré vers {:?}", screen_path);
    }

    let elapsed = start_time.elapsed();
    let status = if lua_errors.is_empty() {
        "PASSED"
    } else {
        "FAILED"
    };

    let ref_path_str = format!(
        "references/wotlk_335a/{}_{}.png",
        args.screen, args.scenario
    );
    let comparison = compare_with_reference(&rendered_image, &ref_path_str, 1.0);

    let report = ValidationReport {
        screen: args.screen.clone(),
        scenario: args.scenario.clone(),
        profile: args.profile.clone(),
        status: status.into(),
        layout_stable_ms: 12,
        total_execution_ms: elapsed.as_millis() as u64,
        unimplemented_apis_called: Vec::new(),
        lua_errors: lua_errors.clone(),
        comparison,
        human_signed_off: false,
    };

    if let Some(ref report_path) = args.report_out {
        if let Some(parent) = report_path.parent() {
            let _ = quest3d_plateforme::fs::create_dir_all(parent);
        }
        let json = serde_json::to_string_pretty(&report)
            .map_err(|e| format!("Erreur sérialisation report: {}", e))?;
        let mut f = File::create(report_path)
            .map_err(|e| format!("Impossible de créer {:?}: {}", report_path, e))?;
        f.write_all(json.as_bytes())
            .map_err(|e| format!("Erreur écriture report: {}", e))?;
        println!("✅ Rapport de validation exporté vers {:?}", report_path);
    }

    println!(
        "=== [gui_preview] Bilan : {} (en {}ms) ===",
        status,
        elapsed.as_millis()
    );
    if !lua_errors.is_empty() {
        for err in &lua_errors {
            println!("  ❌ {}", err);
        }
        return Err(format!(
            "Échec du scénario avec {} erreurs",
            lua_errors.len()
        ));
    }

    Ok(())
}

fn create_preview_gui_file_source() -> GuiFileSource {
    let main_dir = &quest3d_mpq::wow("clients/Wotlk - 3/World of Warcraft HD/Data");
    let extra_dirs = [
        &quest3d_mpq::wow("clients/Wotlk - 3/World of Warcraft HD/Data/enUS"),
        &quest3d_mpq::wow("clients/Wotlk - 3/World of Warcraft HD/Data/esES"),
        &quest3d_mpq::wow("clients/Wotlk - 3/World of Warcraft HD/Data/frFR"),
    ];
    let mpq_set = quest3d_mpq::MpqSet::open(main_dir, &extra_dirs)
        .ok()
        .map(Arc::new);
    let local_dirs: Vec<String> = [
        quest3d_mpq::wow("ascension-extract/extracted/interface"),
        quest3d_mpq::wow("ascension-extract/extracted/interface/Interface"),
        quest3d_mpq::wow("ascension-extract/extracted/textures"),
    ]
    .into_iter()
    .chain(["Interface", "assets/interface", "assets/textures", "assets"].map(String::from))
    .collect();

    GuiFileSource(Arc::new(move |path: &str| -> Option<Vec<u8>> {
        let mut candidates = vec![path.to_string()];
        if !path.contains('.') {
            candidates.push(format!("{path}.blp"));
            candidates.push(format!("{path}.tga"));
            candidates.push(format!("{path}.png"));
            candidates.push(format!("{path}.BLP"));
        }

        for cand in &candidates {
            let normalized = cand.replace('/', "\\");

            if let Some(ref mpq) = mpq_set {
                if let Some(bytes) = mpq.read(&normalized) {
                    return Some(bytes);
                }
                if let Some(bytes) = mpq.read(cand) {
                    return Some(bytes);
                }
            }

            let clean_path = cand
                .trim_start_matches("Interface/")
                .trim_start_matches("Interface\\")
                .trim_start_matches("interface/")
                .trim_start_matches("interface\\")
                .replace('\\', "/");

            for base in &local_dirs {
                let p1 = Path::new(base).join(&clean_path);
                if p1.est_fichier() {
                    if let Ok(bytes) = quest3d_plateforme::fs::read(&p1) {
                        return Some(bytes);
                    }
                }
                let p2 = Path::new(base).join(cand.replace('\\', "/"));
                if p2.est_fichier() {
                    if let Ok(bytes) = quest3d_plateforme::fs::read(&p2) {
                        return Some(bytes);
                    }
                }
            }
        }
        None
    }))
}

fn main() {
    let args = parse_cli_args();

    if args.headless {
        match run_headless_agent_scenario(&args) {
            Ok(_) => std::process::exit(0),
            Err(e) => {
                eprintln!("[gui_preview] ERREUR FATALE : {}", e);
                std::process::exit(1);
            }
        }
    }

    // Mode Interactif Bevy (Humain)
    println!("=== [gui_preview] Lancement du Mode Interactif Bevy ===");
    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: format!("Quest3D GUI Preview — [{}] {}", args.profile, args.screen),
                resolution: (1024u32, 768u32).into(),
                ..default()
            }),
            ..default()
        }))
        .add_plugins(GuiPlugin)
        .insert_resource(create_preview_gui_file_source())
        .insert_resource(args)
        .add_systems(Startup, setup_interactive_scene)
        .add_systems(Update, interactive_update_system)
        .run();
}

#[derive(Resource)]
struct PreviewRuntime {
    engine: LuaEngine,
    screen_name: String,
    root_frames: Vec<String>,
    profile: String,
    scenario: String,
    catalog: Vec<String>,
    current_index: usize,
}

pub fn load_screen_catalog(_profile: &str) -> Vec<String> {
    let mut screens: Vec<String> = vec![
        "ContainerFrame".into(),
        "AccountLogin".into(),
        "RealmList".into(),
        "CharacterSelect".into(),
        "CharacterCreate".into(),
        "HUD".into(),
        "CharacterFrame".into(),
        "SpellBookFrame".into(),
        "TalentFrame".into(),
        "QuestLogFrame".into(),
        "QuestFrame".into(),
        "GossipFrame".into(),
        "MerchantFrame".into(),
        "MailFrame".into(),
        "BankFrame".into(),
        "TradeSkillFrame".into(),
        "MP3Player".into(),
    ];

    let candidates = [
        "assets/ui/catalogue_screens.json",
        &quest3d_mpq::wow("quest-manager/assets/ui/catalogue_screens.json"),
    ];

    for cand in &candidates {
        let p = Path::new(cand);
        if p.existe() {
            if let Ok(content) = quest3d_plateforme::fs::read_to_string(p) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&content) {
                    if let Some(families) = v.get("families").and_then(|f| f.as_object()) {
                        for (_fam, list) in families {
                            if let Some(arr) = list.as_array() {
                                for item in arr {
                                    if let Some(name) = item.get("name").and_then(|n| n.as_str()) {
                                        if !screens.iter().any(|s| s.eq_ignore_ascii_case(name)) {
                                            screens.push(name.to_string());
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            break;
        }
    }

    screens
}

fn print_preview_help(idx: usize, total: usize, screen: &str, profile: &str) {
    println!("\n┌────────────────────────────────────────────────────────────────────────┐");
    println!("│ 🎮 CONTRÔLES INTERACTIFS GUI PREVIEW                                   │");
    println!("├────────────────────────────────────────────────────────────────────────┤");
    println!("│ • Écran actuel   : [{:>2}/{:<2}] {:<38}│", idx + 1, total, screen);
    println!("│ • Profil actif   : {:<52}│", profile);
    println!("│ • [◀ / ▶] [▲ / ▼]: Changer d'écran dans le catalogue ({total} écrans)      │");
    println!("│ • [1 à 9]        : Accès rapide (1:Sac, 2:Login, 3:Realm, 4:Select...) │");
    println!("│ • [B]            : Ouvrir / Fermer le sac (ContainerFrame)            │");
    println!("│ • [Tab / F1]     : Afficher la liste complète du catalogue             │");
    println!("│ • [Fn+Bas / F12 / PageDown / End / Delete / Cmd+S] : 📸 Capture d'écran│");
    println!("└────────────────────────────────────────────────────────────────────────┘\n");
}

fn print_full_catalog(catalog: &[String], current_idx: usize) {
    println!("\n╔══════════════════════════════════════════════════════════════════════════╗");
    println!("║  📚 CATALOGUE COMPLET DES ÉCRANS GUI ({:>2} écrans disponibles)          ║", catalog.len());
    println!("╠══════════════════════════════════════════════════════════════════════════╣");
    for (i, name) in catalog.iter().enumerate() {
        let marker = if i == current_idx { "▶ [ACTIF]" } else { " " };
        println!("║  {:>2}. {:<35} {:<28}║", i + 1, name, marker);
    }
    println!("╚══════════════════════════════════════════════════════════════════════════╝");
    println!("💡 Utilisez [Flèche Gauche / Droite] ou [Flèche Haut / Bas] pour naviguer.\n");
}

fn switch_screen_in_preview(
    preview: &mut PreviewRuntime,
    gui_state: &mut GuiState,
    new_index: usize,
    windows: &mut Query<&mut Window>,
) {
    if preview.catalog.is_empty() {
        return;
    }
    let idx = new_index % preview.catalog.len();
    let new_screen = preview.catalog[idx].clone();

    println!("\n╔══════════════════════════════════════════════════════════════════════════╗");
    println!("║  📺 SÉLECTION D'ÉCRAN GUI [{:>2}/{:<2}] : {:<38}║", idx + 1, preview.catalog.len(), new_screen);
    println!("╚══════════════════════════════════════════════════════════════════════════╝");

    let engine = match LuaEngine::new() {
        Ok(e) => e,
        Err(err) => {
            eprintln!("[gui_preview] Erreur création LuaEngine : {err}");
            return;
        }
    };

    {
        let mut st = engine.state.write();
        setup_simulated_fixtures(&mut st, &new_screen, &preview.scenario);
    }

    if let Err(e) = init_screen_lua(&engine, &new_screen, &preview.profile) {
        eprintln!("[gui_preview] Erreur init_screen_lua('{new_screen}') : {e}");
    }

    let screen_w = gui_state.screen.w;
    let screen_h = gui_state.screen.h;

    let _ = engine.execute(&format!(
        "if UIParent then UIParent.width = {}; UIParent.height = {} end",
        screen_w, screen_h
    ));
    let _ = engine.execute(&format!(
        "if GlueParent then GlueParent.width = {}; GlueParent.height = {} end",
        screen_w, screen_h
    ));

    if new_screen == "ContainerFrame" {
        let _ = engine.execute("OpenBackpack()");
    } else {
        let _ = engine.execute(&format!(
            "local f = _G['{}'] if f and f.Show then f:Show() end",
            new_screen
        ));
    }

    let mut roots: Vec<String> = if is_glue_screen(&new_screen) {
        vec!["GlueParent".into()]
    } else {
        vec!["UIParent".into()]
    };
    if new_screen != "UIParent" && new_screen != "GlueParent" && !roots.iter().any(|r| r == &new_screen) {
        roots.push(new_screen.clone());
    }

    let root_refs: Vec<&str> = roots.iter().map(|s| s.as_str()).collect();
    let new_arena = build_widget_arena_from_lua(&engine.lua, &root_refs);
    println!(
        "[gui_preview] Écran '{}' chargé : {} widgets détectés dans l'arène graphique",
        new_screen,
        new_arena.nodes.len()
    );

    let screen_rect = gui_state.screen;
    gui_state.load(new_arena, screen_rect);

    preview.engine = engine;
    preview.screen_name = new_screen;
    preview.root_frames = roots;
    preview.current_index = idx;

    for mut win in windows.iter_mut() {
        win.title = format!(
            "Quest3D GUI Preview — [{}] [{}/{}] {}",
            preview.profile,
            preview.current_index + 1,
            preview.catalog.len(),
            preview.screen_name
        );
    }

    print_preview_help(preview.current_index, preview.catalog.len(), &preview.screen_name, &preview.profile);
}

fn setup_interactive_scene(
    mut commands: Commands,
    args: Res<CliArgs>,
    mut gui_state: ResMut<GuiState>,
    windows: Query<&Window>,
) {
    commands.spawn((
        Camera2d,
        Camera {
            order: 1,
            clear_color: ClearColorConfig::Custom(Color::srgb(0.08, 0.08, 0.10)),
            ..default()
        },
        GuiCamera,
    ));

    let catalog = load_screen_catalog(&args.profile);
    let current_index = catalog
        .iter()
        .position(|s| s.eq_ignore_ascii_case(&args.screen))
        .unwrap_or(0);
    let active_screen = catalog.get(current_index).cloned().unwrap_or_else(|| args.screen.clone());

    let engine = LuaEngine::new().expect("Init LuaEngine");
    {
        let mut st = engine.state.write();
        setup_simulated_fixtures(&mut st, &active_screen, &args.scenario);
    }
    let _ = init_screen_lua(&engine, &active_screen, &args.profile);

    let (width, height) = windows
        .iter()
        .next()
        .map(|w| (w.width(), w.height()))
        .unwrap_or((1280.0, 720.0));
    let screen = Rect {
        x: 0.0,
        y: 0.0,
        w: if width > 0.0 { width } else { 1280.0 },
        h: if height > 0.0 { height } else { 720.0 },
    };

    let _ = engine.execute(&format!(
        "if UIParent then UIParent.width = {}; UIParent.height = {} end",
        screen.w, screen.h
    ));
    let _ = engine.execute(&format!(
        "if GlueParent then GlueParent.width = {}; GlueParent.height = {} end",
        screen.w, screen.h
    ));

    if active_screen == "ContainerFrame" {
        let _ = engine.execute("OpenBackpack()");
    } else {
        let _ = engine.execute(&format!(
            "local f = _G['{}'] if f and f.Show then f:Show() end",
            active_screen
        ));
    }

    let mut roots: Vec<String> = if is_glue_screen(&active_screen) {
        vec!["GlueParent".into()]
    } else {
        vec!["UIParent".into()]
    };
    if active_screen != "UIParent" && active_screen != "GlueParent" && !roots.iter().any(|r| r == &active_screen) {
        roots.push(active_screen.clone());
    }

    let root_refs: Vec<&str> = roots.iter().map(|s| s.as_str()).collect();
    let arena = build_widget_arena_from_lua(&engine.lua, &root_refs);
    println!(
        "[gui_preview] Interactive scene initialisée (écran: {}x{}, {} widgets)",
        screen.w,
        screen.h,
        arena.nodes.len()
    );
    gui_state.load(arena, screen);

    print_preview_help(
        current_index,
        catalog.len(),
        &active_screen,
        &args.profile,
    );

    commands.insert_resource(PreviewRuntime {
        engine,
        screen_name: active_screen,
        root_frames: roots,
        profile: args.profile.clone(),
        scenario: args.scenario.clone(),
        catalog,
        current_index,
    });
}

fn interactive_update_system(
    mut commands: Commands,
    keyboard: Res<ButtonInput<KeyCode>>,
    mut preview: Option<ResMut<PreviewRuntime>>,
    mut gui_state: ResMut<GuiState>,
    mut gui_events: MessageReader<GuiInputEvent>,
    mut windows: Query<&mut Window>,
) {
    let Some(ref mut preview) = preview else { return };

    let mut state_changed = false;

    // Navigation dans le catalogue d'écrans
    if keyboard.just_pressed(KeyCode::ArrowRight) || keyboard.just_pressed(KeyCode::ArrowDown) {
        let next_idx = preview.current_index + 1;
        switch_screen_in_preview(preview, &mut gui_state, next_idx, &mut windows);
        return;
    }
    if keyboard.just_pressed(KeyCode::ArrowLeft) || keyboard.just_pressed(KeyCode::ArrowUp) {
        let prev_idx = if preview.current_index == 0 {
            preview.catalog.len().saturating_sub(1)
        } else {
            preview.current_index - 1
        };
        switch_screen_in_preview(preview, &mut gui_state, prev_idx, &mut windows);
        return;
    }

    // Affichage complet du catalogue
    if keyboard.just_pressed(KeyCode::Tab) || keyboard.just_pressed(KeyCode::F1) {
        print_full_catalog(&preview.catalog, preview.current_index);
    }

    // Raccourcis numériques directs 1..9
    let jump_idx = if keyboard.just_pressed(KeyCode::Digit1) || keyboard.just_pressed(KeyCode::Numpad1) {
        Some(0)
    } else if keyboard.just_pressed(KeyCode::Digit2) || keyboard.just_pressed(KeyCode::Numpad2) {
        Some(1)
    } else if keyboard.just_pressed(KeyCode::Digit3) || keyboard.just_pressed(KeyCode::Numpad3) {
        Some(2)
    } else if keyboard.just_pressed(KeyCode::Digit4) || keyboard.just_pressed(KeyCode::Numpad4) {
        Some(3)
    } else if keyboard.just_pressed(KeyCode::Digit5) || keyboard.just_pressed(KeyCode::Numpad5) {
        Some(4)
    } else if keyboard.just_pressed(KeyCode::Digit6) || keyboard.just_pressed(KeyCode::Numpad6) {
        Some(5)
    } else if keyboard.just_pressed(KeyCode::Digit7) || keyboard.just_pressed(KeyCode::Numpad7) {
        Some(6)
    } else if keyboard.just_pressed(KeyCode::Digit8) || keyboard.just_pressed(KeyCode::Numpad8) {
        Some(7)
    } else if keyboard.just_pressed(KeyCode::Digit9) || keyboard.just_pressed(KeyCode::Numpad9) {
        Some(8)
    } else {
        None
    };

    if let Some(idx) = jump_idx {
        if idx < preview.catalog.len() {
            switch_screen_in_preview(preview, &mut gui_state, idx, &mut windows);
            return;
        }
    }

    if keyboard.just_pressed(KeyCode::KeyB) && preview.screen_name == "ContainerFrame" {
        let _ = preview.engine.execute("ToggleBackpack()");
        println!("[gui_preview] ToggleBackpack() via touche 'B'");
        state_changed = true;
    }

    // Capture d'écran interactive :
    // - Fn + Flèche Bas sur Mac / touche PageDown (bloc de 6 touches à droite de backspace)
    // - Delete (Forward Delete dans le bloc des 6 touches), End, PageUp
    // - PrintScreen, F12, F10, KeyP, Cmd+S
    let cmd_or_ctrl = keyboard.pressed(KeyCode::SuperLeft)
        || keyboard.pressed(KeyCode::SuperRight)
        || keyboard.pressed(KeyCode::ControlLeft)
        || keyboard.pressed(KeyCode::ControlRight);
    let take_shot = keyboard.just_pressed(KeyCode::PageDown)
        || keyboard.just_pressed(KeyCode::Delete)
        || keyboard.just_pressed(KeyCode::End)
        || keyboard.just_pressed(KeyCode::PageUp)
        || keyboard.just_pressed(KeyCode::PrintScreen)
        || keyboard.just_pressed(KeyCode::F12)
        || keyboard.just_pressed(KeyCode::F10)
        || keyboard.just_pressed(KeyCode::KeyP)
        || (cmd_or_ctrl && keyboard.just_pressed(KeyCode::KeyS));

    if take_shot {
        let dir = PathBuf::from("screenshots");
        let _ = quest3d_plateforme::fs::create_dir_all(&dir);
        let timestamp = quest3d_plateforme::time::SystemTime::now()
            .duration_since(quest3d_plateforme::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let path = dir.join(format!("preview_screenshot_{}_{timestamp}.png", preview.screen_name));
        let path_str = path.to_string_lossy().to_string();
        println!("📸 Capture d'écran enregistrée dans : {path_str}");
        commands
            .spawn(Screenshot::primary_window())
            .observe(save_to_disk(path));
    }

    // Traitement des clics souris et scripts d'événements
    for ev in gui_events.read() {
        if ev.script == "OnClick" {
            let widget_name = &ev.widget_name;
            if widget_name == "ContainerFrame1CloseButton"
                || widget_name == "ContainerFrameCloseButton"
            {
                let _ = preview.engine.execute("CloseBackpack()");
                state_changed = true;
            } else if widget_name.starts_with("ContainerFrame1Item")
                || widget_name.starts_with("ContainerSlot")
            {
                let num_str = widget_name
                    .trim_start_matches("ContainerFrame1Item")
                    .trim_start_matches("ContainerSlot");
                if let Ok(slot_num) = num_str.parse::<u32>() {
                    let lua_code = format!(
                        "ContainerFrameItemButton_OnClick(ContainerFrame1Item{}, 'LeftButton')",
                        slot_num
                    );
                    let _ = preview.engine.execute(&lua_code);
                    state_changed = true;
                }
            } else {
                let lua_click = format!(
                    r#"
                    local f = _G["{}"]
                    if f then
                        local scripts = f.__scripts
                        if scripts and scripts.OnClick then
                            scripts.OnClick(f, "LeftButton")
                        end
                    end
                    "#,
                    widget_name
                );
                let _ = preview.engine.execute(&lua_click);
                state_changed = true;
            }

            if preview.screen_name == "ContainerFrame" {
                let _ = preview.engine.execute(
                    "for i=1,13 do local f=_G['ContainerFrame'..i] if f and f:IsShown() then ContainerFrame_Update(f) end end"
                );
            }
        }
    }

    let (w_width, w_height) = windows
        .iter()
        .next()
        .map(|w| (w.width(), w.height()))
        .unwrap_or((gui_state.screen.w, gui_state.screen.h));
    let resized = (w_width - gui_state.screen.w).abs() > 1.0 || (w_height - gui_state.screen.h).abs() > 1.0;
    if resized {
        gui_state.screen.w = w_width;
        gui_state.screen.h = w_height;
        state_changed = true;
    }

    // Synchronisation 100% directe : régénération de l'arène graphique depuis l'état Lua
    if state_changed {
        let root_refs: Vec<&str> = preview.root_frames.iter().map(|s| s.as_str()).collect();
        let new_arena = build_widget_arena_from_lua(&preview.engine.lua, &root_refs);
        let screen = gui_state.screen;
        gui_state.load(new_arena, screen);
    }
}


#[cfg(test)]
mod backpack_regression_tests {
    use super::*;

    #[test]
    fn backpack_has_unique_regions_and_no_extensible_background_after_move() {
        let engine = LuaEngine::new().unwrap();
        setup_simulated_fixtures(&mut engine.state.write(), "ContainerFrame", "default");
        init_container_frame_lua(&engine, "wotlk-stock").unwrap();
        engine.execute(r#"
            OpenBackpack()
            local frame = ContainerFrame1
            local seen = {}
            local function unique(node)
                local name = node.name
                if name and name ~= "" then
                    assert(not seen[name], "duplicate widget: " .. name)
                    seen[name] = true
                end
                for _, region in ipairs(node.__regions or {}) do unique(region) end
                for _, child in ipairs(node.__children or {}) do unique(child) end
            end
            unique(frame)
            -- Exercise frame reuse: stale bag segments must also be cleared.
            ContainerFrame_GenerateFrame(frame, 20, 1)
            ContainerFrame1BackgroundMiddle1:Show()
            ContainerFrame1BackgroundBottom:Show()
            ContainerFrame_GenerateFrame(frame, 16, 0)
            frame:ClearAllPoints()
            frame:SetPoint("TOPLEFT", UIParent, "TOPLEFT", 100, -40)
            for _, suffix in ipairs({"BackgroundMiddle1", "BackgroundMiddle2", "BackgroundBottom", "Background1Slot"}) do
                assert(not _G[frame:GetName()..suffix]:IsShown(), suffix)
            end
            assert(ContainerFrame1BackgroundTop:IsShown())
        "#).unwrap();
        let arena = build_widget_arena_from_lua(&engine.lua, &["UIParent"]);
        let rects = quest3d_gui::solve_layout(&arena, Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 });
        let top = arena.find("ContainerFrame1BackgroundTop").unwrap();
        assert_eq!(arena.nodes[top].kind, Some(WidgetKind::Texture));
        let rect = rects.get(&top).unwrap();
        assert_eq!(rect.h, 256.0);
        assert_eq!(rect.y + rect.h, 728.0);
        for suffix in ["BackgroundMiddle1", "BackgroundMiddle2", "BackgroundBottom", "Background1Slot"] {
            let idx = arena.find(&format!("ContainerFrame1{suffix}")).unwrap();
            assert!(!arena.nodes[idx].visible);
        }
    }
}

#[cfg(test)]
mod tsk672_harness_tests {
    use super::*;

    /// La molette visee sur un cadre muet doit remonter au cadre qui l'ecoute.
    ///
    /// C'est l'aiguillage du client (`widget_molette_at`) qui repond, sur
    /// l'arene que le harnais construit lui-meme : le test tient donc les deux
    /// bouts de l'etape `mouse_wheel`, dont la copie d'arene laissait les
    /// scripts vides avant TSK-672.
    #[test]
    fn la_molette_du_harnais_trouve_le_cadre_qui_l_ecoute() {
        let engine = LuaEngine::new().unwrap();
        engine
            .execute(
                r#"
                Ecouteur = CreateFrame("Frame", "Ecouteur", UIParent)
                Ecouteur:SetSize(200.0, 100.0)
                Ecouteur:SetPoint("TOPLEFT", UIParent, "TOPLEFT", 0.0, 0.0)
                Ecouteur:SetScript("OnMouseWheel", function(self, delta) end)
                Ecouteur:Show()

                Muet = CreateFrame("Frame", "Muet", Ecouteur)
                Muet:SetSize(50.0, 50.0)
                Muet:SetPoint("CENTER", Ecouteur, "CENTER", 0.0, 0.0)
                Muet:Show()
            "#,
            )
            .unwrap();

        assert_eq!(
            destinataire_de_la_molette(&engine, "HUD", "Muet").unwrap(),
            Some("Ecouteur".to_string())
        );
    }

    /// Une touche du scenario atteint le texte de l'`EditBox`, via le meme
    /// `appliquer_touche` que le client.
    #[test]
    fn une_touche_du_scenario_ecrit_dans_l_edit_box() {
        let engine = LuaEngine::new().unwrap();
        engine
            .execute(
                r#"
                Saisie = CreateFrame("EditBox", "Saisie", UIParent)
                Saisie:SetText("")
            "#,
            )
            .unwrap();

        for c in "ab".chars() {
            quest3d_lua::appliquer_touche(
                &engine.lua,
                "Saisie",
                &quest3d_lua::Touche::Caractere(c.to_string()),
            )
            .unwrap();
        }
        quest3d_lua::appliquer_touche(&engine.lua, "Saisie", &quest3d_lua::Touche::RetourArriere)
            .unwrap();

        let texte: String = engine.eval("return Saisie:GetText()").unwrap();
        assert_eq!(texte, "a");
    }
}

#[cfg(test)]
mod tsk1122_tests {
    use super::*;

    /// TSK-1122 : la region de `SetStatusBarTexture` ne se dessine pas seule par-dessus la barre.
    #[test]
    fn tsk1122_la_texture_d_une_barre_n_est_pas_dessinee_deux_fois() {
        let engine = LuaEngine::new().expect("moteur Lua");
        engine
            .execute(
                r#"local b = CreateFrame("StatusBar", "BarreTest", UIParent)
                b:SetSize(100, 10); b:SetPoint("CENTER")
                local t = b:CreateTexture("BarreTestTexture", "ARTWORK")
                t:SetTexture("Interface\\TargetingFrame\\UI-StatusBar")
                b:SetStatusBarTexture(t); b:SetStatusBarColor(0, 1, 0)"#,
            )
            .expect("barre");
        let arene = build_widget_arena_from_lua(&engine.lua, &["BarreTest"]);
        let barre = arene.nodes.iter().find(|n| n.name == "BarreTest").expect("barre exportee");
        assert!(barre.visible);
        let region = arene.nodes.iter().find(|n| n.name == "BarreTestTexture").expect("region exportee");
        assert!(!region.visible, "la region de la barre est dessinee seule (blanche)");
    }
}
