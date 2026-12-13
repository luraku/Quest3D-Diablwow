//! TSK-431 / TSK-447 / TSK-534 : outil interactif autonome de catalogue et prévisualisation
//! des effets de particules du module `quest3d-vfx` -- réutilise directement
//! `ParticleVfxAssets`/`spawn_aoe_particle_emitter`/les systèmes de mise à
//! jour du crate pour le back-end CPU historique, et `HanabiVfxAssets`/
//! `spawn_hanabi_effect` pour le nouveau back-end GPU (bevy_hanabi), sans
//! toucher au comportement en jeu (lecture seule).
//!
//! Usage Interactif : `cargo run --bin vfx_preview`                     (fenêtre interactive)
//!                    `cargo run --bin vfx_preview -- --effect Blizzard` (effet initial)
//!                    `cargo run --bin vfx_preview -- --gpu`             (démarre en back-end GPU)
//!                    `cargo run --bin vfx_preview -- --list`            (catalogue en console, sans fenêtre)
//!
//! Usage Headless Batch (TSK-534) :
//!   `cargo run --bin vfx_preview -- --headless --profile wotlk-hd --batch-spells 403,8921 --phases cast,impact --out-dir captures/ --report-out captures/report.json`
//!   `cargo run --bin vfx_preview -- --headless --batch-fixtures --out-dir captures/ --report-out captures/fixtures_report.json`

use std::path::PathBuf;

use bevy::camera::{Exposure, Hdr};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::input::mouse::{MouseMotion, MouseWheel};
use bevy::light::GlobalAmbientLight;
use bevy::post_process::bloom::Bloom;
use bevy::prelude::*;
use bevy::render::view::screenshot::{save_to_disk, Screenshot};

use bevy_hanabi::{EffectAsset, EffectMaterial, ParticleEffect};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use quest3d_vfx::hanabi_effects::{spawn_hanabi_effect, HanabiVfxAssets};
use quest3d_vfx::hanabi_from_m2::{SpellVfxCatalog, VfxPhase};
use quest3d_vfx::particles::{
    spawn_aoe_particle_emitter, ParticleEffectKind, ParticleEmitter, ParticleInstance,
};

#[derive(Debug, Clone, Copy)]
struct EffectInfo {
    kind: ParticleEffectKind,
    name: &'static str,
    description: &'static str,
}

#[derive(Debug, Clone, Copy)]
struct FixtureInfo {
    name: &'static str,
    description: &'static str,
    spell_id: &'static str,
    category: &'static str,
}

const FIXTURES: &[FixtureInfo] = &[
    FixtureInfo {
        name: "Éclat lunaire (Moonfire)",
        description: "Géométrie seule : 12 sous-maillages de pilier texturé (blend additif, unlit, two-sided)",
        spell_id: "8921",
        category: "Géométrie seule",
    },
    FixtureInfo {
        name: "Kit multi-slot",
        description: "Particules seules : composition multi-couches simultanées (mains gauche et droite)",
        spell_id: "12345",
        category: "Particules seules",
    },
    FixtureInfo {
        name: "Traînée de ruban",
        description: "Rubans seuls : émetteur M2 natif (RibbonEmitter) avec suivi d'os et blend exact",
        spell_id: "54321",
        category: "Rubans seuls",
    },
    FixtureInfo {
        name: "Effet combiné",
        description: "Combinée : maillage géométrique + couche particules Hanabi + couche ruban Hanabi",
        spell_id: "99999",
        category: "Combinée (Mesh + Particules + Ruban)",
    },
];

const EFFECTS: &[EffectInfo] = &[
    EffectInfo {
        kind: ParticleEffectKind::Blizzard,
        name: "Blizzard",
        description: "Tempête de neige et cristaux de givre descendants tourbillonnants -- Mage Blizzard ; aussi zone au sol de sort id 10 et SpellSchool::Frost (ground_aoe.rs).",
    },
    EffectInfo {
        kind: ParticleEffectKind::RainOfFire,
        name: "RainOfFire",
        description: "Chute de braises ardentes et météores enflammés -- Démoniste Pluie de feu ; zone au sol de sort id 5740 (ground_aoe.rs).",
    },
    EffectInfo {
        kind: ParticleEffectKind::Consecration,
        name: "Consecration",
        description: "Gerbes et piliers de lumière sacrée dorée ascendants -- Paladin Consécration ; zone au sol de sort id 26573, SpellSchool::Holy, et totem élément Terre (spell_mechanics.rs TotemElement::Earth).",
    },
    EffectInfo {
        kind: ParticleEffectKind::Flamestrike,
        name: "Flamestrike",
        description: "Colonne et étincelles de flammes explosives -- Mage Choc de flammes ; zone au sol de sort id 2120, SpellSchool::Fire, et totem élément Feu (spell_mechanics.rs TotemElement::Fire).",
    },
    EffectInfo {
        kind: ParticleEffectKind::ShadowTrail,
        name: "ShadowTrail",
        description: "Traînée de particules d'ombre spectrales violettes -- Démoniste Trait de l'ombre ; zone au sol SpellSchool::Shadow (ground_aoe.rs).",
    },
    EffectInfo {
        kind: ParticleEffectKind::HealSparkles,
        name: "HealSparkles",
        description: "Étincelles dorées et lueurs de guérison ascendantes -- soins (Prêtre/Chaman Vague de soins) ; zone au sol SpellSchool::Heal, et totem élément Eau (spell_mechanics.rs TotemElement::Water).",
    },
    EffectInfo {
        kind: ParticleEffectKind::WaterSpiral,
        name: "WaterSpiral",
        description: "Spirale d'eau montante et bulles scintillantes -- Chaman Vague de soins (doc particles.rs). Défini mais aucun point d'appel runtime trouvé (spell_mechanics.rs mappe actuellement l'élément Eau vers HealSparkles).",
    },
    EffectInfo {
        kind: ParticleEffectKind::ArcaneSpiral,
        name: "ArcaneSpiral",
        description: "Spirale d'arcanes cyan/bleutée -- Mage Téléportation & Projectiles des arcanes ; zone au sol par défaut (école non listée, ground_aoe.rs) et totem élément Air (spell_mechanics.rs TotemElement::Air).",
    },
    EffectInfo {
        kind: ParticleEffectKind::EarthShock,
        name: "EarthShock",
        description: "Ondes de choc telluriques et poussières -- Totems Terre / impact physique (doc particles.rs). Défini mais aucun point d'appel runtime trouvé.",
    },
    EffectInfo {
        kind: ParticleEffectKind::LightningSpark,
        name: "LightningSpark",
        description: "Étincelles et micro-arcs de foudre électrique cyan/bleutée -- Éclair, Chaîne d'éclairs (doc particles.rs). Défini mais aucun point d'appel runtime trouvé.",
    },
    EffectInfo {
        kind: ParticleEffectKind::Smoke,
        name: "Smoke",
        description: "Volutes de fumée grise/cendrée montantes -- doodads statiques (forges, cheminées, feux), placements.rs.",
    },
    EffectInfo {
        kind: ParticleEffectKind::Steam,
        name: "Steam",
        description: "Vapeur et brume blanche ascendantes -- doodads statiques (geysers, cascades, fumerolles), placements.rs.",
    },
    EffectInfo {
        kind: ParticleEffectKind::Explosion,
        name: "Explosion",
        description: "Boule de feu et souffle explosif bref -- nouveau kind TSK-447, impact direct de sort Feu. Calqué visuellement sur Flamestrike en attendant le flipbook T_VFX_EXPLOSION_ANIM02.",
    },
];

#[derive(Debug, Clone, Resource, Default)]
pub struct HeadlessBatchConfig {
    pub enabled: bool,
    pub profile: String,
    pub batch_spells: Vec<String>,
    pub batch_fixtures: bool,
    pub batch_legacy: bool,
    pub phases: Vec<VfxPhase>,
    pub warmup_frames: u32,
    pub out_dir: PathBuf,
    pub report_out: Option<PathBuf>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct VfxReportEntry {
    pub item_tag: String,
    pub spell_id: Option<String>,
    pub spell_name: Option<String>,
    pub phase: Option<String>,
    pub backend: Option<String>,
    pub gpu_layers_count: usize,
    pub mesh_parts_count: usize,
    pub art_recipe: Option<String>,
    pub output_png: String,
    pub sha256: Option<String>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct VfxBatchReport {
    pub timestamp: String,
    pub profile: String,
    pub total_captures: usize,
    pub results: Vec<VfxReportEntry>,
}

#[derive(Clone, Debug)]
pub enum BatchTaskKind {
    Legacy { index: usize, backend: Backend },
    Catalog { spell_id: String, phase: VfxPhase },
    Fixture { index: usize, phase: VfxPhase },
}

#[derive(Clone, Debug)]
pub struct BatchTaskItem {
    pub kind: BatchTaskKind,
    pub tag: String,
    pub out_filename: String,
}

#[derive(Resource)]
pub struct HeadlessBatchState {
    pub tasks: Vec<BatchTaskItem>,
    pub current_task_idx: usize,
    pub frame_counter: u32,
    pub warmup_frames: u32,
    pub out_dir: PathBuf,
    pub report_out: Option<PathBuf>,
    pub profile: String,
    pub initial_spells: Vec<String>,
    pub initial_fixtures: bool,
    pub initial_legacy: bool,
    pub initial_phases: Vec<VfxPhase>,
    pub results: Vec<VfxReportEntry>,
    pub completed: bool,
    pub flush_frames: u32,
    pub startup_warmup: u32,
}

fn parse_phase_str(s: &str) -> Option<VfxPhase> {
    match s.to_lowercase().as_str() {
        "precast" => Some(VfxPhase::Precast),
        "cast" => Some(VfxPhase::Cast),
        "impact" => Some(VfxPhase::Impact),
        "sustained" => Some(VfxPhase::Sustained),
        _ => None,
    }
}

fn parse_flag_value(args: &[String], name: &str) -> Option<String> {
    for (i, arg) in args.iter().enumerate() {
        if arg == name {
            return args.get(i + 1).filter(|v| !v.starts_with("--")).cloned();
        }
        if let Some(v) = arg.strip_prefix(&format!("{name}=")) {
            return Some(v.to_string());
        }
    }
    None
}

fn parse_batch_cli_args(args: &[String]) -> HeadlessBatchConfig {
    let mut config = HeadlessBatchConfig {
        enabled: args.iter().any(|a| a == "--headless"),
        profile: parse_flag_value(args, "--profile").unwrap_or_else(|| "auto".into()),
        batch_spells: Vec::new(),
        batch_fixtures: args.iter().any(|a| a == "--batch-fixtures" || a == "--fixtures"),
        batch_legacy: args.iter().any(|a| a == "--batch-legacy" || a == "--legacy"),
        phases: Vec::new(),
        warmup_frames: parse_flag_value(args, "--warmup-frames")
            .and_then(|v| v.parse().ok())
            .unwrap_or(8),
        out_dir: parse_flag_value(args, "--out-dir")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("screenshots")),
        report_out: parse_flag_value(args, "--report-out").map(PathBuf::from),
    };

    if let Some(spells_str) = parse_flag_value(args, "--batch-spells").or_else(|| parse_flag_value(args, "--spells")) {
        config.batch_spells = spells_str
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
    }
    if let Some(phases_str) = parse_flag_value(args, "--phases").or_else(|| parse_flag_value(args, "--phase")) {
        for p in phases_str.split(',') {
            if let Some(phase) = parse_phase_str(p.trim()) {
                config.phases.push(phase);
            }
        }
    }
    if config.phases.is_empty() {
        config.phases = vec![
            VfxPhase::Precast,
            VfxPhase::Cast,
            VfxPhase::Impact,
            VfxPhase::Sustained,
        ];
    }

    config
}

fn build_batch_tasks(config: &HeadlessBatchConfig, _catalog: &SpellVfxCatalog) -> Vec<BatchTaskItem> {
    let mut tasks = Vec::new();

    if config.batch_legacy {
        for (i, info) in EFFECTS.iter().enumerate() {
            for backend in [Backend::Cpu, Backend::Gpu] {
                let tag = format!("{}_{:?}", info.name.to_lowercase(), backend).to_lowercase();
                tasks.push(BatchTaskItem {
                    kind: BatchTaskKind::Legacy { index: i, backend },
                    tag: tag.clone(),
                    out_filename: format!("vfx_legacy_{tag}.png"),
                });
            }
        }
    }

    if config.batch_fixtures {
        for (i, fix) in FIXTURES.iter().enumerate() {
            let cat_clean = fix
                .name
                .to_lowercase()
                .replace(' ', "_")
                .replace(['(', ')'], "");
            for &phase in &config.phases {
                let tag = format!("fixture_{}_{:?}", cat_clean, phase).to_lowercase();
                tasks.push(BatchTaskItem {
                    kind: BatchTaskKind::Fixture { index: i, phase },
                    tag: tag.clone(),
                    out_filename: format!("vfx_fixture_{}_{:?}.png", cat_clean, phase).to_lowercase(),
                });
            }
        }
    }

    let spells_to_run = if !config.batch_spells.is_empty() {
        config.batch_spells.clone()
    } else if config.enabled && !config.batch_fixtures && !config.batch_legacy {
        vec![
            "403".into(),
            "8921".into(),
            "133".into(),
            "116".into(),
            "331".into(),
            "689".into(),
            "10".into(),
            "5740".into(),
            "26573".into(),
            "2120".into(),
        ]
    } else {
        Vec::new()
    };

    for spell_id in &spells_to_run {
        for &phase in &config.phases {
            let tag = format!("spell_{}_{:?}", spell_id, phase).to_lowercase();
            tasks.push(BatchTaskItem {
                kind: BatchTaskKind::Catalog {
                    spell_id: spell_id.clone(),
                    phase,
                },
                tag: tag.clone(),
                out_filename: format!("vfx_{}_{}_{:?}.png", config.profile, spell_id, phase).to_lowercase(),
            });
        }
    }

    tasks
}

fn chrono_now() -> String {
    let now = quest3d_plateforme::time::SystemTime::now()
        .duration_since(quest3d_plateforme::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{now}")
}

fn main() {
    let args: Vec<String> = quest3d_plateforme::env::args().collect();

    if args.iter().any(|a| a == "--list") {
        for info in EFFECTS {
            println!("{:<15} {}", info.name, info.description);
        }
        std::process::exit(0);
    }

    let batch_config = parse_batch_cli_args(&args);

    if batch_config.enabled {
        quest3d_plateforme::env::set_var("VFX_PROFILE", &batch_config.profile);
        println!(
            "[vfx_preview] Mode Headless Batch activé (Profil: {}, Spells: {}, Fixtures: {}, Legacy: {})",
            batch_config.profile,
            batch_config.batch_spells.len(),
            batch_config.batch_fixtures,
            batch_config.batch_legacy
        );

        let out_dir = batch_config.out_dir.clone();
        let _ = quest3d_plateforme::fs::create_dir_all(&out_dir);

        let state = HeadlessBatchState {
            tasks: Vec::new(),
            current_task_idx: 0,
            frame_counter: 0,
            warmup_frames: batch_config.warmup_frames,
            out_dir: batch_config.out_dir.clone(),
            report_out: batch_config.report_out.clone(),
            profile: batch_config.profile.clone(),
            initial_spells: batch_config.batch_spells.clone(),
            initial_fixtures: batch_config.batch_fixtures,
            initial_legacy: batch_config.batch_legacy,
            initial_phases: batch_config.phases.clone(),
            results: Vec::new(),
            completed: false,
            flush_frames: 0,
            startup_warmup: 0,
        };

        App::new()
            .add_plugins(DefaultPlugins.set(WindowPlugin {
                primary_window: Some(Window {
                    title: "vfx_preview_headless".into(),
                    resolution: (1024u32, 768u32).into(),
                    ..default()
                }),
                ..default()
            }))
            .add_plugins(quest3d_vfx::CombatVfxPlugin)
            .insert_resource(SelectedEffect(0))
            .insert_resource(SelectedBackend(Backend::Gpu))
            .insert_resource(ScreenshotCounter(0))
            .insert_resource(PanelMode::Catalog)
            .insert_resource(SelectedCatalogIndex(0))
            .insert_resource(SelectedFixtureIndex(0))
            .insert_resource(SelectedPhase(VfxPhase::Impact))
            .insert_resource(state)
            .add_systems(Startup, (setup_scene, load_spell_vfx_catalog))
            .add_systems(Update, headless_batch_runner_system)
            .run();
        return;
    }

    // Mode Interactif Bevy (Humain)
    let initial_spell = parse_flag_value(&args, "--spell").or_else(|| parse_flag_value(&args, "--spell-id"));
    let initial_effect_name = parse_flag_value(&args, "--effect");
    let initial_mode = if initial_effect_name.is_some() || args.iter().any(|a| a == "--legacy") {
        PanelMode::Legacy
    } else if args.iter().any(|a| a == "--fixtures") {
        PanelMode::Fixtures
    } else {
        PanelMode::Catalog
    };

    let initial_index = initial_effect_name
        .and_then(|name| EFFECTS.iter().position(|e| e.name.eq_ignore_ascii_case(&name)))
        .unwrap_or(0);

    let initial_backend = if args.iter().any(|a| a == "--gpu") {
        Backend::Gpu
    } else {
        Backend::Cpu
    };

    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "Quest3D - VFX Preview Studio (Catalogue Sorts WoW, Fixtures & Effets GPU)".into(),
                resolution: (1200u32, 800u32).into(),
                ..default()
            }),
            ..default()
        }))
        .add_plugins(quest3d_vfx::CombatVfxPlugin)
        .insert_resource(SelectedEffect(initial_index))
        .insert_resource(SelectedBackend(initial_backend))
        .insert_resource(ScreenshotCounter(0))
        .insert_resource(initial_mode)
        .insert_resource(SelectedCatalogIndex(0))
        .insert_resource(SelectedFixtureIndex(0))
        .insert_resource(SelectedPhase(VfxPhase::Cast))
        .insert_resource(InitialTargetSpell(initial_spell))
        .insert_resource(VfxHudVisibility(true))
        .insert_resource(InteractiveInitialized(false))
        .add_systems(Startup, (setup_scene, load_spell_vfx_catalog))
        .add_systems(
            Update,
            (
                orbit_camera_system,
                vfx_keyboard_input_system,
                vfx_hud_update_system,
            ),
        )
        .run();
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
fn headless_batch_runner_system(
    mut commands: Commands,
    mut state: ResMut<HeadlessBatchState>,
    catalog: Res<SpellVfxCatalog>,
    hanabi_assets: Res<HanabiVfxAssets>,
    emitters_q: Query<Entity, With<ParticleEmitter>>,
    particles_q: Query<Entity, With<ParticleInstance>>,
    hanabi_effects_q: Query<Entity, With<ParticleEffect>>,
    preview_roots_q: Query<Entity, With<PreviewActiveRoot>>,
) {
    if state.tasks.is_empty() {
        let config = HeadlessBatchConfig {
            enabled: true,
            profile: state.profile.clone(),
            batch_spells: state.initial_spells.clone(),
            batch_fixtures: state.initial_fixtures,
            batch_legacy: state.initial_legacy,
            phases: state.initial_phases.clone(),
            warmup_frames: state.warmup_frames,
            out_dir: state.out_dir.clone(),
            report_out: state.report_out.clone(),
        };
        state.tasks = build_batch_tasks(&config, &catalog);
        println!(
            "[vfx_preview] Headless batch initialisé avec {} tâches de capture.",
            state.tasks.len()
        );
        if state.tasks.is_empty() {
            println!("[vfx_preview] Aucune tâche à exécuter, arrêt.");
            std::process::exit(0);
        }
        return;
    }

    if state.startup_warmup < 15 {
        state.startup_warmup += 1;
        return;
    }

    if state.completed {
        state.flush_frames += 1;
        if state.flush_frames >= 25 {
            let out_dir = state.out_dir.clone();
            for entry in &mut state.results {
                let p = out_dir.join(&entry.output_png);
                if let Ok(bytes) = quest3d_plateforme::fs::read(&p) {
                    entry.sha256 = Some(format!("{:x}", Sha256::digest(&bytes)));
                }
            }

            if let Some(ref report_path) = state.report_out {
                if let Some(parent) = report_path.parent() {
                    let _ = quest3d_plateforme::fs::create_dir_all(parent);
                }
                let report = VfxBatchReport {
                    timestamp: chrono_now(),
                    profile: state.profile.clone(),
                    total_captures: state.results.len(),
                    results: state.results.clone(),
                };
                if let Ok(json_str) = serde_json::to_string_pretty(&report) {
                    let _ = quest3d_plateforme::fs::write(report_path, json_str);
                    println!("[vfx_preview] Rapport écrit dans : {}", report_path.display());
                }
            }

            println!(
                "[vfx_preview] Batch headless terminé : {} captures générées.",
                state.results.len()
            );
            std::process::exit(0);
        }
        return;
    }

    let task_idx = state.current_task_idx;
    if task_idx >= state.tasks.len() {
        state.completed = true;
        state.flush_frames = 0;
        return;
    }

    let task = state.tasks[task_idx].clone();

    if state.frame_counter == 0 {
        despawn_all_effects(&mut commands, &emitters_q, &particles_q, &hanabi_effects_q, &preview_roots_q);

        let mut entry = VfxReportEntry {
            item_tag: task.tag.clone(),
            spell_id: None,
            spell_name: None,
            phase: None,
            backend: None,
            gpu_layers_count: 0,
            mesh_parts_count: 0,
            art_recipe: None,
            output_png: task.out_filename.clone(),
            sha256: None,
        };

        match &task.kind {
            BatchTaskKind::Legacy { index, backend } => {
                let info = &EFFECTS[*index];
                spawn_effect(&mut commands, &hanabi_assets, info.kind, *backend);
                entry.spell_name = Some(info.name.to_string());
                entry.backend = Some(format!("{:?}", backend));
            }
            BatchTaskKind::Catalog { spell_id, phase } => {
                let layers = catalog.layers_for_spell(spell_id, *phase);
                let mesh_parts = catalog.detailed_mesh_parts_for_spell(spell_id, *phase);
                let name = catalog
                    .table
                    .as_ref()
                    .and_then(|t| t.spells.get(spell_id))
                    .map(|s| s.name.clone())
                    .unwrap_or_else(|| "Inconnu".into());
                let spell_id_u32: u32 = spell_id.parse().unwrap_or(0);
                let recipe = quest3d_vfx::art_recipes::get_spell_art_recipe(spell_id_u32);

                spawn_catalog_vfx_preview(&mut commands, &catalog, &hanabi_assets, spell_id, *phase);
                entry.spell_id = Some(spell_id.clone());
                entry.spell_name = Some(name);
                entry.phase = Some(format!("{:?}", phase));
                entry.backend = Some("GPU".into());
                entry.gpu_layers_count = layers.len();
                entry.mesh_parts_count = mesh_parts.len();
                entry.art_recipe = Some(recipe.name.to_string());
            }
            BatchTaskKind::Fixture { index, phase } => {
                let fix = &FIXTURES[*index];
                let layers = catalog.layers_for_spell(fix.spell_id, *phase);
                let mesh_parts = catalog.detailed_mesh_parts_for_spell(fix.spell_id, *phase);
                spawn_catalog_vfx_preview(&mut commands, &catalog, &hanabi_assets, fix.spell_id, *phase);
                entry.spell_id = Some(fix.spell_id.to_string());
                entry.spell_name = Some(fix.name.to_string());
                entry.phase = Some(format!("{:?}", phase));
                entry.backend = Some("GPU".into());
                entry.gpu_layers_count = layers.len();
                entry.mesh_parts_count = mesh_parts.len();
            }
        }

        state.results.push(entry);
    }

    state.frame_counter += 1;

    if state.frame_counter == state.warmup_frames {
        let full_path = state.out_dir.join(&task.out_filename);
        if let Some(parent) = full_path.parent() {
            let _ = quest3d_plateforme::fs::create_dir_all(parent);
        }
        commands.spawn(Screenshot::primary_window()).observe(save_to_disk(full_path));
    }

    if state.frame_counter >= state.warmup_frames + 5 {
        state.current_task_idx += 1;
        state.frame_counter = 0;
    }
}

/// Mode d'affichage du panneau : Catalog (Sorts réels du catalogue WotLK HD / Ascension),
/// Fixtures (Galerie de validation Lot D : géométrie seule, particules seules, rubans seuls, combinée) ou
/// Legacy (13 ParticleEffectKind procéduraux).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelMode {
    Catalog,
    Fixtures,
    Legacy,
}

#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectedCatalogIndex(pub usize);

#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectedFixtureIndex(pub usize);

#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectedPhase(pub VfxPhase);

#[derive(Resource, Clone, Debug)]
pub struct InitialTargetSpell(pub Option<String>);

#[derive(Resource, Clone, Copy, Debug)]
pub struct VfxHudVisibility(pub bool);

#[derive(Resource, Clone, Copy, Debug)]
pub struct InteractiveInitialized(pub bool);

#[derive(Component)]
pub struct PreviewActiveRoot;

#[derive(Component)]
pub struct VfxHudRoot;

#[derive(Component)]
pub struct VfxHudHeader;

#[derive(Component)]
pub struct VfxHudMainInfo;

#[derive(Component)]
pub struct VfxHudDetails;

#[derive(Component)]
pub struct VfxHudNearby;

#[derive(Component)]
pub struct VfxHudControls;

pub fn get_sorted_catalog_spells(catalog: &SpellVfxCatalog) -> Vec<(String, String)> {
    if let Some(table) = &catalog.table {
        let mut list: Vec<(u32, String, String)> = table
            .spells
            .iter()
            .map(|(k, v)| {
                let id_num: u32 = k.parse().unwrap_or(u32::MAX);
                (id_num, k.clone(), v.name.clone())
            })
            .collect();
        list.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        list.into_iter().map(|(_, id, name)| (id, name)).collect()
    } else {
        Vec::new()
    }
}

fn load_spell_vfx_catalog(
    mut commands: Commands,
    mut effects: ResMut<Assets<EffectAsset>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let data = quest3d_vfx::datasets::load_configured_vfx_catalog_data();
    let catalog = SpellVfxCatalog::from_data(data, &mut effects, &mut images, &mut meshes, &mut materials);
    if catalog.table.is_none() {
        println!("vfx_preview: no compatible VFX dataset; generate one with wow_vfx_profiles.py");
    }
    commands.insert_resource(catalog);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Cpu,
    Gpu,
}

#[derive(Resource)]
pub struct SelectedEffect(pub usize);

#[derive(Resource)]
pub struct SelectedBackend(pub Backend);

#[derive(Resource)]
pub struct ScreenshotCounter(pub u32);

#[derive(Component)]
pub struct OrbitCam {
    pub target: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
}

use bevy::ecs::system::SystemParam;

#[derive(SystemParam)]
pub struct VfxStateParams<'w> {
    pub selected: ResMut<'w, SelectedEffect>,
    pub catalog_idx: ResMut<'w, SelectedCatalogIndex>,
    pub fixture_idx: ResMut<'w, SelectedFixtureIndex>,
    pub active_phase: ResMut<'w, SelectedPhase>,
    pub backend: ResMut<'w, SelectedBackend>,
    pub mode: ResMut<'w, PanelMode>,
    pub hud_vis: ResMut<'w, VfxHudVisibility>,
    pub initialized: ResMut<'w, InteractiveInitialized>,
    pub screenshot_counter: ResMut<'w, ScreenshotCounter>,
}

#[derive(SystemParam)]
pub struct VfxHudReadParams<'w> {
    pub mode: Res<'w, PanelMode>,
    pub selected: Res<'w, SelectedEffect>,
    pub catalog_idx: Res<'w, SelectedCatalogIndex>,
    pub fixture_idx: Res<'w, SelectedFixtureIndex>,
    pub active_phase: Res<'w, SelectedPhase>,
    pub backend: Res<'w, SelectedBackend>,
    pub hud_vis: Res<'w, VfxHudVisibility>,
    pub catalog: Res<'w, SpellVfxCatalog>,
}

fn setup_scene(
    mut commands: Commands,
    selected: Res<SelectedEffect>,
    backend: Res<SelectedBackend>,
    hanabi_assets: Res<HanabiVfxAssets>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::new(Vec3::Y, Vec2::splat(6.0)).mesh().build())),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.2, 0.2, 0.22),
            perceptual_roughness: 0.95,
            ..default()
        })),
    ));

    spawn_effect(&mut commands, &hanabi_assets, EFFECTS[selected.0].kind, backend.0);

    let orbit = OrbitCam {
        target: Vec3::new(0.0, 1.5, 0.0),
        yaw: 0.7,
        pitch: 0.35,
        distance: 9.0,
    };
    let offset = orbit_offset(&orbit);
    commands.spawn((
        Camera3d::default(),
        Hdr,
        Tonemapping::SomewhatBoringDisplayTransform,
        Exposure { ev100: 7.0 },
        Bloom::default(),
        Transform::from_translation(orbit.target + offset).looking_at(orbit.target, Vec3::Y),
        orbit,
    ));

    commands.spawn((
        DirectionalLight {
            illuminance: 9000.0,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_xyz(3.0, 5.0, 3.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    commands.insert_resource(GlobalAmbientLight {
        color: Color::WHITE,
        brightness: 500.0,
        ..default()
    });

    // HUD 2D Overlay
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(10.0),
                left: Val::Px(10.0),
                max_width: Val::Px(640.0),
                padding: UiRect::all(Val::Px(12.0)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(6.0),
                ..default()
            },
            BackgroundColor(Color::srgba(0.04, 0.05, 0.08, 0.90)),
            VfxHudRoot,
        ))
        .with_children(|parent| {
            // Header
            parent.spawn((
                Text::new("✨ QUEST3D VFX PREVIEW STUDIO"),
                TextFont::from_font_size(16.0),
                TextColor(Color::srgb(1.0, 0.82, 0.2)),
                VfxHudHeader,
            ));
            // Main info
            parent.spawn((
                Text::new("Chargement du catalogue VFX..."),
                TextFont::from_font_size(14.0),
                TextColor(Color::srgb(0.95, 0.95, 1.0)),
                VfxHudMainInfo,
            ));
            // Details
            parent.spawn((
                Text::new(""),
                TextFont::from_font_size(12.0),
                TextColor(Color::srgb(0.7, 0.85, 0.95)),
                VfxHudDetails,
            ));
            // Nearby preview
            parent.spawn((
                Text::new(""),
                TextFont::from_font_size(11.0),
                TextColor(Color::srgb(0.65, 0.7, 0.75)),
                VfxHudNearby,
            ));
            // Controls
            parent.spawn((
                Text::new(""),
                TextFont::from_font_size(11.0),
                TextColor(Color::srgb(0.9, 0.75, 0.4)),
                VfxHudControls,
            ));
        });
}

fn spawn_effect(
    commands: &mut Commands,
    hanabi_assets: &HanabiVfxAssets,
    kind: ParticleEffectKind,
    backend: Backend,
) {
    match backend {
        Backend::Cpu => {
            spawn_aoe_particle_emitter(commands, Vec3::new(0.0, 0.0, 0.0), 2.0, kind, 3600.0);
        }
        Backend::Gpu => {
            spawn_hanabi_effect(commands, hanabi_assets, Vec3::new(0.0, 0.0, 0.0), kind);
        }
    }
}

fn orbit_offset(orbit: &OrbitCam) -> Vec3 {
    Vec3::new(
        orbit.distance * orbit.pitch.cos() * orbit.yaw.sin(),
        orbit.distance * orbit.pitch.sin(),
        orbit.distance * orbit.pitch.cos() * orbit.yaw.cos(),
    )
}

fn orbit_camera_system(
    mut motion: MessageReader<MouseMotion>,
    mut wheel: MessageReader<MouseWheel>,
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    mut query: Query<(&mut OrbitCam, &mut Transform)>,
) {
    let Ok((mut orbit, mut transform)) = query.single_mut() else { return };

    if mouse_buttons.pressed(MouseButton::Left) {
        for ev in motion.read() {
            orbit.yaw -= ev.delta.x * 0.005;
            orbit.pitch = (orbit.pitch + ev.delta.y * 0.005).clamp(-1.5, 1.5);
        }
    } else {
        motion.clear();
    }
    for ev in wheel.read() {
        orbit.distance = (orbit.distance - ev.y * 0.6).clamp(1.5, 40.0);
    }

    let offset = orbit_offset(&orbit);
    transform.translation = orbit.target + offset;
    *transform = transform.looking_at(orbit.target, Vec3::Y);
}

fn despawn_all_effects(
    commands: &mut Commands,
    emitters_q: &Query<Entity, With<ParticleEmitter>>,
    particles_q: &Query<Entity, With<ParticleInstance>>,
    hanabi_effects_q: &Query<Entity, With<ParticleEffect>>,
    preview_roots_q: &Query<Entity, With<PreviewActiveRoot>>,
) {
    for e in emitters_q.iter() {
        commands.entity(e).despawn();
    }
    for e in particles_q.iter() {
        commands.entity(e).despawn();
    }
    for e in hanabi_effects_q.iter() {
        commands.entity(e).despawn();
    }
    for e in preview_roots_q.iter() {
        commands.entity(e).despawn();
    }
}

fn spawn_catalog_vfx_preview(
    commands: &mut Commands,
    catalog: &SpellVfxCatalog,
    hanabi_assets: &HanabiVfxAssets,
    spell_id_str: &str,
    phase: VfxPhase,
) {
    let layers = catalog.layers_for_spell(spell_id_str, phase);
    let mesh_parts = catalog.detailed_mesh_parts_for_spell(spell_id_str, phase);
    let spell_name = catalog
        .table
        .as_ref()
        .and_then(|t| t.spells.get(spell_id_str))
        .map(|s| s.name.as_str())
        .unwrap_or("Inconnu");

    if layers.is_empty() && mesh_parts.is_empty() {
        println!("Sort {spell_id_str} ({spell_name}) : 0 couche GPU pour la phase {phase:?}");
        return;
    }
    let root = commands
        .spawn((
            Transform::from_translation(Vec3::new(0.0, 1.0, 0.0)),
            Visibility::default(),
            PreviewActiveRoot,
        ))
        .id();
    for layer in &layers {
        commands.spawn((
            Transform::default(),
            ChildOf(root),
            ParticleEffect::new(layer.effect.clone()),
            EffectMaterial {
                images: vec![layer.texture.clone().unwrap_or_else(|| hanabi_assets.round_mask())],
            },
            quest3d_vfx::spell_visual::VfxBoneAttachment(layer.bone),
        ));
    }
    for part in &mesh_parts {
        let mut mesh_cmd = commands.spawn((
            Transform::default(),
            ChildOf(root),
            Mesh3d(part.mesh.clone()),
            MeshMaterial3d(part.material.clone()),
            bevy::light::NotShadowCaster,
        ));
        if let Some(speed) = part.uv_scroll {
            if speed != [0.0, 0.0] {
                mesh_cmd.insert(quest3d_vfx::spell_visual::VfxUvAnimation {
                    speed: Vec2::from_array(speed),
                    base_uvs: part.base_uvs.clone(),
                });
            }
        }
    }
    let spell_id_u32: u32 = spell_id_str.parse().unwrap_or(0);
    let recipe = quest3d_vfx::art_recipes::get_spell_art_recipe(spell_id_u32);

    commands.spawn((
        Transform::default(),
        ChildOf(root),
        PointLight {
            color: recipe.light_color,
            intensity: recipe.light_intensity,
            range: recipe.light_range,
            shadow_maps_enabled: false,
            ..default()
        },
        quest3d_vfx::spell_visual::VfxDynamicLight {
            initial_intensity: recipe.light_intensity,
            max_duration: 10.0,
            pulsation: recipe.pulsation,
        },
    ));

    println!(
        "vfx_preview: Sort {} ({}) [{:?}] -> {} couches particules/rubans, {} maillages | Recette: {} ({})",
        spell_id_str,
        spell_name,
        phase,
        layers.len(),
        mesh_parts.len(),
        recipe.name,
        recipe.artistic_description,
    );
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
fn vfx_keyboard_input_system(
    mut commands: Commands,
    keys: Res<ButtonInput<KeyCode>>,
    mut state: VfxStateParams,
    initial_target: Res<InitialTargetSpell>,
    catalog: Res<SpellVfxCatalog>,
    hanabi_assets: Res<HanabiVfxAssets>,
    emitters_q: Query<Entity, With<ParticleEmitter>>,
    particles_q: Query<Entity, With<ParticleInstance>>,
    hanabi_effects_q: Query<Entity, With<ParticleEffect>>,
    preview_roots_q: Query<Entity, With<PreviewActiveRoot>>,
    mut orbit_q: Query<(&mut OrbitCam, &mut Transform)>,
) {
    let sorted_spells = get_sorted_catalog_spells(&catalog);
    let mut effect_changed = false;

    // Initialisation au premier frame avec catalogue chargé
    if !state.initialized.0 && catalog.table.is_some() {
        state.initialized.0 = true;
        if let Some(target) = &initial_target.0 {
            if let Some(pos) = sorted_spells.iter().position(|(id, _)| id == target) {
                state.catalog_idx.0 = pos;
            }
        }
        effect_changed = true;
    }

    // Basculer mode direct : 1 (Catalog Sorts WoW), 2 (Fixtures Lot D), 3 (Legacy Procédural)
    if keys.just_pressed(KeyCode::Digit1) && *state.mode != PanelMode::Catalog {
        *state.mode = PanelMode::Catalog;
        despawn_all_effects(&mut commands, &emitters_q, &particles_q, &hanabi_effects_q, &preview_roots_q);
        effect_changed = true;
        println!("Mode: Catalogue de Sorts Réels (WotLK HD / Ascension) - {} sorts disponibles", sorted_spells.len());
    } else if keys.just_pressed(KeyCode::Digit2) && *state.mode != PanelMode::Fixtures {
        *state.mode = PanelMode::Fixtures;
        despawn_all_effects(&mut commands, &emitters_q, &particles_q, &hanabi_effects_q, &preview_roots_q);
        effect_changed = true;
        println!("Mode: Galerie de Fixtures Lot D (Géométrie, Particules, Rubans, Combinée)");
    } else if keys.just_pressed(KeyCode::Digit3) && *state.mode != PanelMode::Legacy {
        *state.mode = PanelMode::Legacy;
        despawn_all_effects(&mut commands, &emitters_q, &particles_q, &hanabi_effects_q, &preview_roots_q);
        effect_changed = true;
        println!("Mode: Legacy (13 effets procéduraux CPU/GPU)");
    }

    // Basculer mode cyclique (Touche M ou Tab)
    if keys.just_pressed(KeyCode::KeyM) || (keys.just_pressed(KeyCode::Tab) && !keys.pressed(KeyCode::ShiftLeft) && *state.mode != PanelMode::Legacy) {
        *state.mode = match *state.mode {
            PanelMode::Catalog => PanelMode::Fixtures,
            PanelMode::Fixtures => PanelMode::Legacy,
            PanelMode::Legacy => PanelMode::Catalog,
        };
        despawn_all_effects(&mut commands, &emitters_q, &particles_q, &hanabi_effects_q, &preview_roots_q);
        effect_changed = true;
    }

    // Basculer backend CPU / GPU (Touche B ou Tab en mode Legacy)
    if keys.just_pressed(KeyCode::KeyB) || (keys.just_pressed(KeyCode::Tab) && *state.mode == PanelMode::Legacy) {
        state.backend.0 = match state.backend.0 {
            Backend::Cpu => Backend::Gpu,
            Backend::Gpu => Backend::Cpu,
        };
        effect_changed = true;
        println!("Backend changé -> {:?}", state.backend.0);
    }

    // Navigation des phases avec Flèche Gauche / Droite ou Touches H / L
    if *state.mode == PanelMode::Catalog {
        if keys.just_pressed(KeyCode::ArrowLeft) || keys.just_pressed(KeyCode::KeyH) {
            state.active_phase.0 = match state.active_phase.0 {
                VfxPhase::Precast => VfxPhase::Zone,
                VfxPhase::Cast => VfxPhase::Precast,
                VfxPhase::Missile => VfxPhase::Cast,
                VfxPhase::Impact => VfxPhase::Missile,
                VfxPhase::Sustained => VfxPhase::Impact,
                VfxPhase::Zone => VfxPhase::Sustained,
            };
            effect_changed = true;
        } else if keys.just_pressed(KeyCode::ArrowRight) || keys.just_pressed(KeyCode::KeyL) {
            state.active_phase.0 = match state.active_phase.0 {
                VfxPhase::Precast => VfxPhase::Cast,
                VfxPhase::Cast => VfxPhase::Missile,
                VfxPhase::Missile => VfxPhase::Impact,
                VfxPhase::Impact => VfxPhase::Sustained,
                VfxPhase::Sustained => VfxPhase::Zone,
                VfxPhase::Zone => VfxPhase::Precast,
            };
            effect_changed = true;
        }
    }

    // Effet précédent / suivant (Flèche Haut / Bas ou K / J)
    if keys.just_pressed(KeyCode::ArrowUp) || keys.just_pressed(KeyCode::KeyK) {
        match *state.mode {
            PanelMode::Legacy => {
                state.selected.0 = if state.selected.0 > 0 { state.selected.0 - 1 } else { EFFECTS.len() - 1 };
            }
            PanelMode::Catalog => {
                let count = sorted_spells.len().max(1);
                state.catalog_idx.0 = if state.catalog_idx.0 > 0 { state.catalog_idx.0 - 1 } else { count - 1 };
            }
            PanelMode::Fixtures => {
                state.fixture_idx.0 = if state.fixture_idx.0 > 0 { state.fixture_idx.0 - 1 } else { FIXTURES.len() - 1 };
            }
        }
        effect_changed = true;
    } else if keys.just_pressed(KeyCode::ArrowDown) || keys.just_pressed(KeyCode::KeyJ) {
        match *state.mode {
            PanelMode::Legacy => {
                state.selected.0 = if state.selected.0 + 1 < EFFECTS.len() { state.selected.0 + 1 } else { 0 };
            }
            PanelMode::Catalog => {
                let count = sorted_spells.len().max(1);
                state.catalog_idx.0 = if state.catalog_idx.0 + 1 < count { state.catalog_idx.0 + 1 } else { 0 };
            }
            PanelMode::Fixtures => {
                state.fixture_idx.0 = if state.fixture_idx.0 + 1 < FIXTURES.len() { state.fixture_idx.0 + 1 } else { 0 };
            }
        }
        effect_changed = true;
    }

    // Saut par pas de 10 (PageUp / PageDown)
    if keys.just_pressed(KeyCode::PageUp) {
        if *state.mode == PanelMode::Catalog {
            state.catalog_idx.0 = state.catalog_idx.0.saturating_sub(10);
            effect_changed = true;
        }
    } else if keys.just_pressed(KeyCode::PageDown) {
        if *state.mode == PanelMode::Catalog {
            let count = sorted_spells.len().max(1);
            state.catalog_idx.0 = (state.catalog_idx.0 + 10).min(count - 1);
            effect_changed = true;
        }
    } else if keys.just_pressed(KeyCode::Home) {
        match *state.mode {
            PanelMode::Catalog => state.catalog_idx.0 = 0,
            PanelMode::Fixtures => state.fixture_idx.0 = 0,
            PanelMode::Legacy => state.selected.0 = 0,
        }
        effect_changed = true;
    } else if keys.just_pressed(KeyCode::End) {
        match *state.mode {
            PanelMode::Catalog => state.catalog_idx.0 = sorted_spells.len().saturating_sub(1),
            PanelMode::Fixtures => state.fixture_idx.0 = FIXTURES.len().saturating_sub(1),
            PanelMode::Legacy => state.selected.0 = EFFECTS.len().saturating_sub(1),
        }
        effect_changed = true;
    }

    // Réinitialiser caméra / replay (Touche R)
    if keys.just_pressed(KeyCode::KeyR) {
        if let Ok((mut orbit, mut transform)) = orbit_q.single_mut() {
            orbit.target = Vec3::new(0.0, 1.5, 0.0);
            orbit.yaw = 0.7;
            orbit.pitch = 0.35;
            orbit.distance = 9.0;
            let offset = orbit_offset(&orbit);
            transform.translation = orbit.target + offset;
            *transform = transform.looking_at(orbit.target, Vec3::Y);
        }
        effect_changed = true;
    }

    // Masquer / Afficher le HUD (Touche U ou F1)
    if keys.just_pressed(KeyCode::KeyU) || keys.just_pressed(KeyCode::F1) {
        state.hud_vis.0 = !state.hud_vis.0;
    }

    if effect_changed {
        despawn_all_effects(&mut commands, &emitters_q, &particles_q, &hanabi_effects_q, &preview_roots_q);
        match *state.mode {
            PanelMode::Legacy => {
                let info = &EFFECTS[state.selected.0];
                spawn_effect(&mut commands, &hanabi_assets, info.kind, state.backend.0);
                println!("Effet Legacy: {} ({:?}) - {}", info.name, state.backend.0, info.description);
            }
            PanelMode::Catalog => {
                if let Some((spell_id, _)) = sorted_spells.get(state.catalog_idx.0) {
                    spawn_catalog_vfx_preview(&mut commands, &catalog, &hanabi_assets, spell_id, state.active_phase.0);
                }
            }
            PanelMode::Fixtures => {
                let fix = &FIXTURES[state.fixture_idx.0];
                spawn_catalog_vfx_preview(&mut commands, &catalog, &hanabi_assets, fix.spell_id, state.active_phase.0);
                println!("Fixture [{}] : {} - {}", fix.category, fix.name, fix.description);
            }
        }
    }

    // Capture d'écran (Espace ou F12)
    if keys.just_pressed(KeyCode::Space) || keys.just_pressed(KeyCode::F12) {
        state.screenshot_counter.0 += 1;
        let tag = match *state.mode {
            PanelMode::Legacy => EFFECTS[state.selected.0].name.to_lowercase(),
            PanelMode::Catalog => {
                let id_str = sorted_spells.get(state.catalog_idx.0).map(|(id, _)| id.as_str()).unwrap_or("unknown");
                format!("spell_{}_{:?}", id_str, state.active_phase.0).to_lowercase()
            }
            PanelMode::Fixtures => FIXTURES[state.fixture_idx.0].name.to_lowercase().replace(' ', "_"),
        };
        let out_path = format!("screenshots/vfx_preview_{}_{:03}.png", tag, state.screenshot_counter.0);
        if let Some(dir) = std::path::Path::new(&out_path).parent() {
            let _ = quest3d_plateforme::fs::create_dir_all(dir);
        }
        println!("vfx_preview: capture -> {out_path}");
        commands.spawn(Screenshot::primary_window()).observe(save_to_disk(out_path));
    }
}

#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
fn vfx_hud_update_system(
    read: VfxHudReadParams,
    mut root_q: Query<&mut Visibility, With<VfxHudRoot>>,
    mut header_q: Query<&mut Text, (With<VfxHudHeader>, Without<VfxHudMainInfo>, Without<VfxHudDetails>, Without<VfxHudNearby>, Without<VfxHudControls>)>,
    mut main_info_q: Query<&mut Text, (With<VfxHudMainInfo>, Without<VfxHudHeader>, Without<VfxHudDetails>, Without<VfxHudNearby>, Without<VfxHudControls>)>,
    mut details_q: Query<&mut Text, (With<VfxHudDetails>, Without<VfxHudHeader>, Without<VfxHudMainInfo>, Without<VfxHudNearby>, Without<VfxHudControls>)>,
    mut nearby_q: Query<&mut Text, (With<VfxHudNearby>, Without<VfxHudHeader>, Without<VfxHudMainInfo>, Without<VfxHudDetails>, Without<VfxHudControls>)>,
    mut controls_q: Query<&mut Text, (With<VfxHudControls>, Without<VfxHudHeader>, Without<VfxHudMainInfo>, Without<VfxHudDetails>, Without<VfxHudNearby>)>,
) {
    if let Ok(mut vis) = root_q.single_mut() {
        *vis = if read.hud_vis.0 { Visibility::Visible } else { Visibility::Hidden };
    }
    if !read.hud_vis.0 {
        return;
    }

    let sorted_spells = get_sorted_catalog_spells(&read.catalog);

    // 1. Header
    if let Ok(mut text) = header_q.single_mut() {
        let (tab1, tab2, tab3) = match *read.mode {
            PanelMode::Catalog => ("▶ [1] 🧪 Sorts WoW ◀", "[2] 📦 Fixtures", "[3] 📜 Legacy"),
            PanelMode::Fixtures => ("[1] 🧪 Sorts WoW", "▶ [2] 📦 Fixtures ◀", "[3] 📜 Legacy"),
            PanelMode::Legacy => ("[1] 🧪 Sorts WoW", "[2] 📦 Fixtures", "▶ [3] 📜 Legacy ◀"),
        };
        **text = format!("✨ VFX PREVIEW STUDIO  |  {tab1}  {tab2}  {tab3}");
    }

    // 2. Main Info & Phase
    if let Ok(mut text) = main_info_q.single_mut() {
        let phase_badge = |p: VfxPhase| {
            if read.active_phase.0 == p {
                format!("▶ {:?} ◀", p).to_uppercase()
            } else {
                format!("{:?}", p).to_lowercase()
            }
        };

        match *read.mode {
            PanelMode::Catalog => {
                if let Some((spell_id, name)) = sorted_spells.get(read.catalog_idx.0) {
                    let phase_str = format!(
                        "{} | {} | {} | {} | {}",
                        phase_badge(VfxPhase::Precast),
                        phase_badge(VfxPhase::Cast),
                        phase_badge(VfxPhase::Missile),
                        phase_badge(VfxPhase::Impact),
                        phase_badge(VfxPhase::Sustained),
                    );
                    **text = format!(
                        "#{} / {} — [ID: {}] {}\nPhase : [←] {} [→]",
                        read.catalog_idx.0 + 1,
                        sorted_spells.len(),
                        spell_id,
                        name,
                        phase_str
                    );
                } else {
                    **text = "Catalogue vide ou non chargé".into();
                }
            }
            PanelMode::Fixtures => {
                if let Some(fix) = FIXTURES.get(read.fixture_idx.0) {
                    **text = format!(
                        "#{} / {} — [{}] {} (Sort ID: {})\nPhase : [←] {:?} [→]",
                        read.fixture_idx.0 + 1,
                        FIXTURES.len(),
                        fix.category,
                        fix.name,
                        fix.spell_id,
                        read.active_phase.0
                    );
                }
            }
            PanelMode::Legacy => {
                if let Some(eff) = EFFECTS.get(read.selected.0) {
                    **text = format!(
                        "#{} / {} — Effet Procédural : {}  [Backend: {:?}]",
                        read.selected.0 + 1,
                        EFFECTS.len(),
                        eff.name,
                        read.backend.0
                    );
                }
            }
        }
    }

    // 3. Details (Layers, Mesh, Recipe)
    if let Ok(mut text) = details_q.single_mut() {
        match *read.mode {
            PanelMode::Catalog => {
                if let Some((spell_id, _)) = sorted_spells.get(read.catalog_idx.0) {
                    let layers = read.catalog.layers_for_spell(spell_id, read.active_phase.0);
                    let mesh_parts = read.catalog.detailed_mesh_parts_for_spell(spell_id, read.active_phase.0);
                    let spell_id_u32: u32 = spell_id.parse().unwrap_or(0);
                    let recipe = quest3d_vfx::art_recipes::get_spell_art_recipe(spell_id_u32);
                    **text = format!(
                        "⚡ {} couche(s) GPU (Particules/Rubans) | 🎨 {} maillage(s) M2\nRecette : {} ({})",
                        layers.len(),
                        mesh_parts.len(),
                        recipe.name,
                        recipe.artistic_description,
                    );
                }
            }
            PanelMode::Fixtures => {
                if let Some(fix) = FIXTURES.get(read.fixture_idx.0) {
                    let layers = read.catalog.layers_for_spell(fix.spell_id, read.active_phase.0);
                    let mesh_parts = read.catalog.detailed_mesh_parts_for_spell(fix.spell_id, read.active_phase.0);
                    **text = format!(
                        "⚡ {} couche(s) GPU | 🎨 {} maillage(s) M2\nDescription : {}",
                        layers.len(),
                        mesh_parts.len(),
                        fix.description
                    );
                }
            }
            PanelMode::Legacy => {
                if let Some(eff) = EFFECTS.get(read.selected.0) {
                    **text = format!("Description : {}", eff.description);
                }
            }
        }
    }

    // 4. Nearby preview (prev 2, curr, next 2)
    if let Ok(mut text) = nearby_q.single_mut() {
        match *read.mode {
            PanelMode::Catalog => {
                let count = sorted_spells.len();
                if count > 0 {
                    let idx = read.catalog_idx.0;
                    let p2 = if idx >= 2 { format!("[{}] {}", sorted_spells[idx - 2].0, sorted_spells[idx - 2].1) } else { "".into() };
                    let p1 = if idx >= 1 { format!("[{}] {}", sorted_spells[idx - 1].0, sorted_spells[idx - 1].1) } else { "".into() };
                    let curr = format!("▶ [{}] {} ◀", sorted_spells[idx].0, sorted_spells[idx].1);
                    let n1 = if idx + 1 < count { format!("[{}] {}", sorted_spells[idx + 1].0, sorted_spells[idx + 1].1) } else { "".into() };
                    let n2 = if idx + 2 < count { format!("[{}] {}", sorted_spells[idx + 2].0, sorted_spells[idx + 2].1) } else { "".into() };
                    **text = format!("Liste : {}  {}  {}  {}  {}", p2, p1, curr, n1, n2);
                }
            }
            PanelMode::Fixtures => {
                let idx = read.fixture_idx.0;
                let items: Vec<_> = FIXTURES.iter().enumerate().map(|(i, f)| {
                    if i == idx {
                        format!("▶ {} ◀", f.name)
                    } else {
                        f.name.to_string()
                    }
                }).collect();
                **text = format!("Fixtures : {}", items.join("  |  "));
            }
            PanelMode::Legacy => {
                let count = EFFECTS.len();
                let idx = read.selected.0;
                let p1 = if idx > 0 { EFFECTS[idx - 1].name } else { "" };
                let curr = format!("▶ {} ◀", EFFECTS[idx].name);
                let n1 = if idx + 1 < count { EFFECTS[idx + 1].name } else { "" };
                **text = format!("Effets : {}  {}  {}", p1, curr, n1);
            }
        }
    }

    // 5. Controls
    if let Ok(mut text) = controls_q.single_mut() {
        **text = "Contrôles : [1/2/3] Mode  |  [↑/↓] Sort  |  [PgUp/PgDn] ±10  |  [←/→] Phase  |  [Tab/B] Backend/Cycle  |  [R] Reset  |  [Espace] Capture  |  [U] HUD".into();
    }
}
