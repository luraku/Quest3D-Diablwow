mod adt_loader;
mod memoire;
#[cfg(target_arch = "wasm32")]
mod fichiers_web;
mod tirs_de_munition;
/// TSK-1451 : references differentielles (production sur optim, verification sur diablwow).
#[cfg(test)]
mod references_tsk1451;
mod socle;
mod proximite;
mod dormance_des_animations;
mod effets_de_decor;
mod uv_animees;
mod meteo_gpu;
#[cfg(feature = "rt")]
mod rendu_rt;
#[cfg(feature = "dlss")]
mod rendu_dlss;
mod zero_extraction;
mod correctifs_ui;
mod sonde_bake;
mod loading;
mod fond_connexion;
mod movie_player;
mod enregistrement_video;
#[cfg(feature = "direct")]
mod diffusion;
/// TSK-1002 : sans la feature `direct`, un greffon vide tient la place de la diffusion.
#[cfg(not(feature = "direct"))]
mod diffusion {
    pub struct DiffusionPlugin;
    impl bevy::app::Plugin for DiffusionPlugin {
        fn build(&self, _: &mut bevy::app::App) {}
    }
}
mod cadence;
mod rechargement;
mod ecran_large;
mod api_quest3d;
mod accessibilite;
mod resolution;
mod tts;
#[cfg(feature = "traduction")]
mod traduction;
#[cfg(not(feature = "traduction"))]
mod traduction {
    pub struct TraductionPlugin;
    impl bevy::app::Plugin for TraductionPlugin {
        fn build(&self, _: &mut bevy::app::App) {}
    }
}
mod filtre_couleur;
mod tonemap_epaule;
mod manette;
mod ecran_partage;
// TSK-991 etape 4 ter : la carte du joueur 2 quand elle differe de celle du joueur 1.
mod carte_2;
mod ciel_joueur_2;
// TSK-991 : souris du joueur 1 en ecran partage pour les lecteurs du binaire.
mod souris_du_joueur_1;
mod hud_joueur_2;
mod interface_joueur_2;
mod familles_joueur_2;
mod marques_joueur_2;
mod routage_joueur_2;
mod contexte_joueur;
mod pile_joueur_2;
mod scenario_lua;
mod qa;
#[cfg(feature = "direct")]
mod diffusion_audio;
#[cfg(feature = "direct")]
mod diffusion_capture;
#[cfg(feature = "direct")]
mod diffusion_chat;
#[cfg(feature = "direct")]
mod diffusion_eventsub;
mod replay;
mod transmog;
mod profileur;
mod compteur_de_degats;
mod camera_cinema;
mod cinematique;
mod lacher_monde;
mod modificateurs;
mod faction_templates;
mod cvars_moteur; // TSK-700
mod avatar_equipment;
mod camera_fps;
mod camera_follow;
mod camera_orbit;
mod journal_de_combat;
mod harnais_etapes;
mod familles_reseau;
mod grimoire;
mod social;
mod declencheurs;
mod transports;
mod vehicules;
mod trajectoire_imposee;
mod suivi_d_unite;
mod monture_serveur;
#[cfg(test)]
mod tsk1150_spoken;
#[cfg(test)]
mod tsk1419_budgets_lua;
mod lumieres_de_decor;
mod canaux_du_serveur;
mod titres;
mod gemmes;
mod ambiance_serveur;
mod ambiance_sonore;
mod sons_des_doodads;
mod son_a_deux;
mod gameobjects_animes;
mod sessions;
mod decors_animes;
mod effets_animes;
mod guilde;
mod character_native;
mod combat_log;
mod combat_target;
mod echecs_de_sort;
mod wdt_instance;
mod connection;
mod connection_native;
mod logging;
mod coords;
mod foliage;
mod gossip_ui;
mod gui_widget_sync;
mod light_fx;
mod icon_cache;
mod spell_text;
mod inventory;
mod inventory_native;
mod keybindings;
mod loot_ui;
mod menu;
mod minimap;
mod nameplates;
mod net_entities;
mod player_frame;
mod player_sheet;
mod net_movement;
mod net_shared;
mod placements;
mod prechauffe_pipelines;
mod questgiver_status;
mod role_icons;
mod noeuds_recolte;
mod quest_tracker;
mod resurrect;
mod profil_systemes;
// TSK-1440 : objets GPU crees par image, etages de materiaux, file des pipelines, decoupe de `groupes_et_pipelines`.
mod profil_rendu;
mod settings;
mod sky;
mod smsg_log;
mod split_screen;
mod test_harness;
mod tiles_log;
mod spawn_points;
mod spell_ui;
mod tiles;
// TSK-1416 : couture des normales du terrain entre tuiles voisines.
mod couture_terrain;
mod mail_ui;
mod mail_native;
mod bank_ui;
mod bank_native;
mod vendor_ui;
mod water;
mod reflet_d_eau;
mod fenetres;
mod pack_de_textures;
mod shadows;
mod texture_sampler;
mod wmo_loader;
mod m2_loader;
mod mode_cata;
mod phases_cata;
mod world_source;
mod professions_ui;
mod talent_catalog;
mod talents_ui;
mod spell_mechanics;
mod pet_ui;
mod particle_vfx;
mod volumetric;
mod m2_anim_loader;
mod world_db;
mod chat_ui;
mod skills;
mod auras;
mod footsteps;
mod ground_clutter;
mod melee_sounds;
mod spell_sounds;
mod sound_system;
mod music;
mod zone_music;
mod combat_ratings;
mod factions;
mod char_composite;
mod char_select_backdrop;
mod screenshot;
mod nom_capture;
mod armes_distantes;
mod armurerie_cache;
mod char_preview;
mod window_layout;
mod gui_bridge;
// TSK-1103 : arguments du bureau ou de l'Intent Android.
mod arguments;
// TSK-1002 : doigt comme souris et clavier Android.
#[cfg(target_os = "android")]
mod tactile;
// TSK-1104 : regles des commandes tactiles (testees sur le bureau, appliquees sous Android).
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
mod tactile_logique;
// TSK-1107 : resolution de rendu reduite sous Android (echelle 1 sur le bureau).
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
mod echelle_rendu;
mod hud_native;
mod montage_lua;
/// TSK-1295 : interface de jeu 4.4 en mode Cata.
#[cfg(feature = "cata")]
mod hud_cata;
#[cfg(not(feature = "cata"))]
#[path = "hud_cata_absent.rs"]
mod hud_cata;
mod spellbook_native;
mod fish;
mod model_widget;
// TSK-1422, TSK-666, TSK-1420, TSK-1421 : portraits 3D, barbier 3.3.5a, cabine d'essayage, entraineur FrameXML.
mod portrait_3d;
mod barbier_wotlk;
mod cabine_essayage;
mod entraineur_lua;
mod quest_log_native;
mod gossip_native;
mod chat_native;
mod game_menu_native;
mod keybinding_native;
mod minimap_native;
mod minimap_lua;
mod auras_lua;
mod dialogue_lua;
mod journal_lua;
mod disposition;
mod banque_lua;
mod coffre_guilde_lua;
mod fetes_calendrier;
mod carte_du_monde;
mod chemins;
mod butin_lua;
mod livre_lua;
mod marchand_lua;
mod metiers;
mod courrier_lua;
mod donjons_lfg;
mod glue_lua;
/// TSK-1031 : decor des ecrans d'avant-jeu (scenes d'origine ou decor Quest3D).
mod decor_avant_jeu;
mod options_quest3d;
mod orage;
mod buff_native;
mod loot_native;
mod merchant_native;
mod settings_native;
mod display_mode;
mod talent_native;
mod tradeskill_native;
mod trainer_native;
mod casting_bar_native;
mod mirror_timer_native;
mod modele_de_forme;
mod shapeshift_native;
mod pet_native;
pub mod gui_host;
mod prereglage_classique;
mod steamdeck;
mod panneaux_m2;
mod passe_statique;
mod solo;
mod survie_ui;
// TSK-1439 : vue du dessus facon Diablo (crate quest3d-vue-dessus).
mod vue_dessus;
mod vue_dessus_commandes;
mod vue_dessus_deux;
mod vue_dessus_interface;
mod vue_dessus_souris;
mod erreurs_systemes;
mod ajouts_rapides;
mod ordre_des_systemes;
mod personnages_hd;
mod filet_de_chute;




use avian3d::prelude::*;
use avatar_equipment::{avatar_equipment_attachment_system, toggle_sheath_system, AvatarEquipmentState, SheathState};
use shadows::{build_directional_shadow_config, update_blob_shadows_system, BlobShadowAssets};
use bevy::animation::graph::AnimationGraph;
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::camera::Exposure;
use bevy::diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin};
use bevy::log::LogPlugin;
use bevy::pbr::{DistanceFog, FogFalloff};
use bevy::audio::AddAudioSource;
use bevy::prelude::*;
use bevy_hanabi::HanabiPlugin;

use camera_fps::{fps_camera_system, FpsCamera, EYE_HEIGHT};
use camera_follow::{
    attach_avatar_animation_player, drive_avatar_animation_system, follow_camera_system, log_avatar_skinned_mesh, Avatar,
    AvatarAnimState, AvatarAnimations, AvatarModelRoot, FollowCamera, PlayerJumpState, SpawnStabilization,
    AVATAR_HALF_HEIGHT,
};
use camera_orbit::{orbit_camera_system, OrbitCamera};
use connection::{CharCreateFormRes, ConnectionChannels, ConnectionParams, ConnectionState};
use light_fx::{apply_flame_material, flicker_light_system, FlameMaterial, FlameMaterialCache};
use foliage::{apply_foliage_wind_material, FoliageMaterial, FoliageMaterialCache};
use gossip_ui::{apply_gossip_events_system, interact_system, GossipWindow};
use combat_target::{
    auto_combat_exit_system, engage_combat_system, mouse_target_picking_system,
    select_self_on_player_frame_click_system, target_nearest_enemy_system,
    update_selection_halo_system, AutoAttacking, CurrentTarget,
};
use keybindings::{
    action_just_pressed, keybindings_toggle_system, Action, KeyBindings,
    KeybindingsMenuOpen,
};
use questgiver_status::{
    render_quest_turnin_trail_system, render_questgiver_status_system,
    send_questgiver_status_queries_system, QuestgiverStatusQueryTimer,
};
use menu::{MenuOpen, SpawnConfig, TeleportEvent};
use minimap::{minimap_toggle_system, MinimapVisible, MinimapZoom};
use minimap_native::minimap_native_ui_system;
use buff_native::buff_native_ui_system;
use loot_native::loot_native_ui_system;
use merchant_native::merchant_native_ui_system;
use settings_native::{settings_native_ui_system, SettingsNativeState};
use nameplates::{nameplate_toggle_system, nameplate_ui_system, NameplateMode};
use player_sheet::{player_sheet_toggle_system, PlayerSheetOpen};
use character_native::character_native_ui_system;
use inventory::{inventory_toggle_system, InventoryOpen};
use inventory_native::container_native_ui_system;
use loot_ui::{apply_loot_events_system, LootWindowState, PendingLootEvents};
use quest_tracker::{quest_tracker_toggle_system, CompletedQuests, QuestLogTab, QuestTrackerOpen};
use quest_log_native::quest_log_native_ui_system;
use gossip_native::gossip_native_ui_system;
use chat_native::chat_native_ui_system;
use game_menu_native::game_menu_native_ui_system;
use keybinding_native::keybinding_native_ui_system;
use resurrect::resurrect_system;
use combat_log::combat_log_toggle_system;
use bevy::render::view::ColorGrading;
use net_entities::{
    apply_combat_events_system, apply_object_updates_system, apply_remote_death_pose_system,
    attach_remote_animation_player_system, drive_remote_animation_state_system,
    interpolate_remote_movement_system, send_name_queries_system,
    CombatLog, NameCache, NameQueryTimer, PendingCombatEvents, PendingGossipEvents,
    PendingInventoryErrors, PendingObjectUpdates, PlayerStats, QuestLog, QuestTitles,
    QuestgiverStatuses, TrackedEntities,
};
use net_movement::{
    send_movement_system, world_events_system, CharCreateStatusRes, CharDeleteStatusRes, LocalPlayerAppearance, LocalPlayerGuid, PlayerWorldPos,
    ServerLoginPos, WorldConnection, WorldStatus, WorldStatusRes,
};
use settings::{
    apply_graphic_filter_system, update_far_plane_system, update_fog_system, visual_options_toggle_system,
    GraphicFilter, PlayerMovementSpeed, QuestTrailOption, VisualOptionsOpen,
};
use sky::{
    follow_camera_sky_system, setup_sky, update_ambient_birds_system, update_day_night_and_weather_system,
    GameTimeState, WeatherState,
};
use smsg_log::init_smsg_log_system;
use spell_ui::{
    spell_input_system, update_spell_rush_system,
    ActiveSpellRush, DraggedAction, Spellbook, TrainerWindowState,
};
use tiles::{stream_tiles_system, PlacementSpawnQueue, PrechauffeModeles, StreamedTiles, ViewDistance, WorldOrigin};

/// Root of the data already baked by quest-manager's Python pipeline
/// (`_TURTLE_OBJECTS_DIR` in backend/routers/maps.py). Quest3D reads these
/// files directly — no HTTP call to the quest-manager backend.
///
/// TSK-335 (DEC-015) : résolu au RUNTIME (au lieu d'une simple constante
/// compilée) -- priorité à la variable d'env `QUEST3D_OBJECTS_DIR`
/// (déjà supportée par `connection.rs::ConnectionParams::default`, mais
/// jusqu'ici jamais réellement appliquée au chargement), sinon le champ
/// `custom_data_dir` sauvegardé sur l'écran de connexion (`connection.json`),
/// sinon le chemin historique. Mis en cache (`OnceLock`) : résolu une seule
/// fois par lancement, comme une vraie constante une fois le process
/// démarré.
pub fn objects_dir() -> &'static str {
    static CACHE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        if let Ok(v) = quest3d_plateforme::env::var("QUEST3D_OBJECTS_DIR") {
            if !v.trim().is_empty() {
                return v;
            }
        }
        if let Some((_, _, bake_dir, _, _)) = connection::saved_pipeline_choice_full() {
            if !bake_dir.trim().is_empty() {
                return bake_dir;
            }
        }
        chemins::objets_par_defaut()
    })
}

/// Continent/tile are chosen at runtime from the launch menu (`menu.rs`,
/// `spawn_points.rs`) rather than hardcoded — see `SpawnConfig`.
#[derive(States, Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AppState {
    #[default]
    MainMenu,
    /// DEC-040 / TSK-736 : le monde se monte derriere un ecran de chargement.
    Loading,
    InGame,
}

#[derive(Resource, PartialEq, Eq, Clone, Copy, Debug, Default)]
pub enum CameraMode {
    Orbit,
    Fps,
    #[default]
    Follow,
    /// TSK-961 : camera de cinema, decouplee de l'avatar (`/cam on`).
    Cinema,
}

/// TSK-1430 : `QUEST3D_WGPU_SANS` = noms de `wgpu::Features` séparés par des virgules (`TEXTURE_BINDING_ARRAY`),
/// `NATIF` pour toutes les fonctions propres au pilote (la compression BC n'en est pas), `!NOM` pour en garder une ;
/// vide pour tout garder.
#[cfg(not(target_arch = "wasm32"))]
fn fonctions_gpu_retirees() -> Option<bevy::render::settings::WgpuFeatures> {
    // Sous Android, le prétraitement GPU de Bevy (culling et dessin indirects) bloque l'Adreno 840 plus de 3 s au
    // chargement du monde (fence, puis DeviceLost) ; sans `INDIRECT_FIRST_INSTANCE`, Bevy le passe en mode limité.
    let defaut = if cfg!(target_os = "android") { Some("INDIRECT_FIRST_INSTANCE".to_string()) } else { None };
    lire_fonctions_gpu(&quest3d_plateforme::env::var("QUEST3D_WGPU_SANS").ok().or(defaut)?)
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn lire_fonctions_gpu(texte: &str) -> Option<bevy::render::settings::WgpuFeatures> {
    use bevy::render::settings::WgpuFeatures as F;
    let mut sans = F::empty();
    for nom in texte.split(',').map(str::trim).filter(|n| !n.is_empty()) {
        let (garder, nom) = nom.strip_prefix('!').map_or((false, nom), |n| (true, n));
        let Some(f) = (if nom == "NATIF" { Some(F::all_native_mask()) } else { F::from_name(nom) }) else {
            eprintln!("[gpu] QUEST3D_WGPU_SANS : fonction inconnue « {nom} »");
            continue;
        };
        if garder { sans.remove(f) } else { sans.insert(f) }
    }
    eprintln!("[gpu] fonctions retirees : {sans:?}");
    Some(sans)
}

fn main() {
    #[cfg(not(target_arch = "wasm32"))]
    demarrer();
}

/// TSK-1202 : dans le navigateur, la page appelle `quest3d_demarrer` apres avoir declare le dossier
/// `Data` du joueur et les variables (`quest3d_env`) ; `main` s'execute des le chargement du module.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn quest3d_demarrer() {
    demarrer();
}

fn demarrer() {
    // Releve de la memoire (lancements erratiques sous Android) : avant tout chargement.
    memoire::demarrer_le_releve();
    memoire::etape("demarrage");
    // TSK-1039 : avant tout le reste, `chemins::racine()` se fige au premier appel.
    if let Some(r) = chemins::poser_la_racine_des_assets() {
        eprintln!("[quest3d] BEVY_ASSET_ROOT absent : assets trouves dans {}", r.display());
    }
    test_harness::purger_personnage_si_demande();
    // TSK-1288 : un client Cata designe par son dossier parent (`Whitemane/` pour `Whitemane/Games/`) : tout le
    // programme lit ensuite le vrai dossier, sinon l'avant-jeu 4.4 restait un ecran gris.
    if let Some(c) = quest3d_plateforme::env::var("QUEST3D_CASC_CLIENT").ok().map(std::path::PathBuf::from) {
        if let Some(vrai) = mode_cata::dossier_du_client_casc(&c).filter(|v| *v != c) {
            eprintln!("[quest3d] QUEST3D_CASC_CLIENT : client trouve dans {}", vrai.display());
            quest3d_plateforme::env::set_var("QUEST3D_CASC_CLIENT", &vrai);
        }
    }
    // TSK-097 : réinitialise le journal SMSG avant même de construire l'app
    // (pas de dépendance ECS, pas besoin d'un système `Startup`).
    init_smsg_log_system();
    // TSK-294 : journal dédié au streaming des tuiles (voir tiles_log.rs).
    tiles_log::init_tiles_log_system();

    // TSK-321 (DEC-015) : applique le choix pipeline/répertoire MPQ fait sur
    // l'écran de connexion LA SESSION PRÉCÉDENTE (persisté dans
    // TSK-321 / TSK-337 : applique le choix pipeline/répertoire MPQ/CDN fait sur
    // l'écran de connexion LA SESSION PRÉCÉDENTE (persisté dans
    // `connection.json` par `connection::save`) -- en le posant comme
    // variables d'environnement AVANT `resolve_data_source()`, SEULEMENT si
    // la variable n'est pas déjà définie explicitement dans l'environnement
    // du process (préserve la précédence CLI > env > choix sauvegardé >
    // défaut). Pas de hot-swap en cours de session : le changement fait sur
    // l'écran de connexion s'applique au PROCHAIN lancement.
    if let Some((mode, mpq_dir, _, cdn_product, cdn_region)) = connection::saved_pipeline_choice_full() {
        if !mode.is_empty() && quest3d_plateforme::env::var("QUEST3D_DATA_SOURCE").is_err() {
            quest3d_plateforme::env::set_var("QUEST3D_DATA_SOURCE", &mode);
        }
        if !mpq_dir.is_empty() && quest3d_plateforme::env::var("QUEST3D_MPQ_CLIENT").is_err() {
            quest3d_plateforme::env::set_var("QUEST3D_MPQ_CLIENT", &mpq_dir);
        }
        if !cdn_product.is_empty() && quest3d_plateforme::env::var("QUEST3D_CDN_PRODUCT").is_err() {
            quest3d_plateforme::env::set_var("QUEST3D_CDN_PRODUCT", &cdn_product);
        }
        if !cdn_region.is_empty() && quest3d_plateforme::env::var("QUEST3D_CDN_REGION").is_err() {
            quest3d_plateforme::env::set_var("QUEST3D_CDN_REGION", &cdn_region);
        }
    }
    // TSK-1028 : effets de sorts calcules depuis le client s'ils ne sont pas installes.
    zero_extraction::preparer_les_effets();
    // TSK-1030 : interface compilee depuis le client si le pack n'est pas installe.
    zero_extraction::preparer_l_interface(chemins::racine());
    // TSK-1124 : polices du client si elles ne sont pas installees (sinon aucun texte).
    zero_extraction::preparer_les_polices(chemins::racine());

    // TSK-313 / TSK-337 (DEC-012/DEC-016) : source de données monde -- CLI `--data-source
    // bake|mpq|auto|dual|cdn` > env `QUEST3D_DATA_SOURCE` > choix sauvegardé
    // (écran de connexion, TSK-321) > défaut `mpq` (mode natif prioritaire). En
    // mode forcé (`bake`/`mpq`/`dual`/`cdn`), le choix est GLOBAL à la session.
    let data_source = world_source::resolve_data_source();

    // DEC-038 (TSK-691) : l'interface Lua (FrameXML compile) est le defaut
    // pour toutes les familles ; `--ui-legacy` / `QUEST3D_UI_LEGACY=1` remet
    // l'ancien chemin natif partout, jusqu'au retrait des `*_native.rs`.
    let mut bags_config = gui_host::BagsUiConfig::default();
    let mut ui_registry = gui_host::UiFamilyRegistry::default();
    let cli_args: Vec<String> = crate::arguments::args().collect();
    // TSK-1002 : sous Android (bibliotheque chargee par GameActivity) `args()` est vide, pas meme le
    // nom du programme : `[1..]` y paniquait au demarrage.
    let options_ui = match lire_les_options_ui(
        cli_args.get(1..).unwrap_or(&[]),
        quest3d_plateforme::env::var("QUEST3D_UI_LEGACY").ok().as_deref(),
        quest3d_plateforme::env::var("QUEST3D_QA").ok().as_deref(),
        quest3d_plateforme::env::var("QUEST3D_QA_MANIFEST").ok().as_deref(),
    ) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("[quest3d] {e}");
            std::process::exit(2);
        }
    };
    for avertissement in &options_ui.avertissements {
        eprintln!("[quest3d] {avertissement}");
    }
    // TSK-985 : `--replay-info <fichier>` resume un journal de paquets et s'arrete la.
    if let Some(fichier) = options_ui.replay_info.as_deref() {
        match quest3d_net::world::replay::resume(std::path::Path::new(fichier)) {
            Ok(texte) => {
                print!("{texte}");
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("[quest3d] {e}");
                std::process::exit(2);
            }
        }
    }
    // TSK-958 : journal binaire des paquets (`paquets.q3p`), sauf en relecture ou si `QUEST3D_PAQUETS=0`.
    let replay_demande = options_ui.replay.clone().or_else(|| quest3d_plateforme::env::var("QUEST3D_REPLAY").ok().filter(|v| !v.trim().is_empty()));
    if replay_demande.is_none() && quest3d_plateforme::env::var("QUEST3D_PAQUETS").map(|v| v != "0").unwrap_or(true) {
        quest3d_net::world::replay::definir_le_journal(Some(&chemins::fichier_de_log("paquets.q3p")));
    }
    if options_ui.legacy {
        ui_registry.en_mode_legacy();
    }
    let qa_options = (options_ui.qa, options_ui.qa_manifest.clone());
    if let Some(profil) = options_ui.profil {
        bags_config.profile = profil.clone();
        ui_registry.profile = profil;
    }
    println!("╔════════════════════════════════════════════════════════════════╗");
    println!("║ Quest3D v0.8.1 — Client WoW 3.3.5a / Bevy 0.19                 ║");
    println!("║ Source de données : {:<42} ║", format!("{} ({})", data_source.mode.as_str(), data_source.origin));
    println!("║ Interface         : {:<42} ║", ui_registry.ligne_de_journal());
    println!("╚════════════════════════════════════════════════════════════════╝");
    // Avant le journal Bevy (pas encore monte) : sortie standard, reprise
    // telle quelle dans les journaux archives des campagnes.
    println!("[quest3d] {}", ui_registry.ligne_de_journal());
    // TSK-1009 : les assets derives du client (interface compilee, polices, modeles, VFX) ne sont pas
    // dans git ; dire en clair s'ils manquent ou viennent d'un autre client, et la commande a lancer.
    {
        let client = world_source::resolve_mpq_client_dir().and_then(|d| quest3d_assets::detecter_le_client(&d).ok());
        let diagnostic = quest3d_assets::diagnostiquer(&chemins::racine().join("assets"), &ui_registry.profile, client.as_ref().map(|c| c.empreinte.as_str()));
        if diagnostic.est_complet() {
            println!("[quest3d] {}", diagnostic.message(&ui_registry.profile));
        } else if client.is_some() {
            // TSK-1117 : zero extraction, l'interface, les polices et les effets se calculent depuis le client.
            println!("[quest3d] assets derives calcules au lancement depuis le client (zero extraction)");
        } else {
            eprintln!("[quest3d] ATTENTION : {}", diagnostic.message(&ui_registry.profile));
        }
    }
    match data_source.mode {
        world_source::DataSource::Bake => println!(
            "[quest3d] Mode BAKE forcé : fichiers pré-calculés (JSON/GLB/PNG) -- services partagés DBC/icônes/son sur MPQ"
        ),
        world_source::DataSource::Mpq => println!(
            "[quest3d] Mode MPQ 100% natif : lecture directe ADT/M2/WMO depuis les archives du client WoW"
        ),
        world_source::DataSource::Auto => println!(
            "[quest3d] Mode AUTO : bake prioritaire par tuile, repli MPQ natif si tuile manquante"
        ),
        world_source::DataSource::Dual => println!(
            "[quest3d] Mode DUAL (TSK-320) : bake ET MPQ simultanés, affichage split-screen comparatif"
        ),
        world_source::DataSource::Cdn => println!(
            "[quest3d] Mode CDN Streaming (TSK-337 Axe B / NGDP) : téléchargement à la volée depuis Blizzard CDN (produit: {}, région: {})",
            world_source::cdn_product(),
            world_source::cdn_region()
        ),
    }
    // En mode `mpq` forcé (ou `dual`, TSK-320), les caches modèles monde sont
    // remontés après la construction de l'app sur un MpqSet FILTRÉ (voir plus
    // bas) ; les autres modes conservent le montage historique des caches
    // (init_resource).
    let world_mpq_set = if matches!(data_source.mode, world_source::DataSource::Mpq | world_source::DataSource::Dual) {
        let set = world_source::open_world_mpq_set(true);
        if set.is_none() {
            println!("[quest3d] ATTENTION : mode mpq/dual mais aucune archive MPQ montable -- le côté natif sera vide");
        }
        set
    } else {
        None
    };
    // TSK-498 : l'art d'interface (icônes, bordures, boutons des fenêtres
    // FrameXML natives) vient exclusivement des MPQ via `GuiFileSource`
    // (`gui_bridge::create_gui_file_source`), indépendamment du choix de
    // pipeline pour la géométrie du MONDE (`data_source.mode`) -- en mode
    // `bake`/`auto`/`cdn`, `world_mpq_set` reste `None` et l'UI entière
    // (fonds, icônes de sorts, cadres, grilles) disparaissait faute de repli
    // MPQ. Réutilise `world_mpq_set` s'il est déjà monté (mode mpq/dual),
    // sinon monte un jeu MPQ dédié pour l'UI seule.
    let gui_mpq_set = world_mpq_set.clone().or_else(|| world_source::open_world_mpq_set(true));

        let log_config = logging::LoggingConfig::from_env_and_args();
        let log_filter = log_config.to_filter_string();
        // TSK-1061 : la physique a un pas par image par defaut ; cette variable rend le pas fixe.
        let physique_fixe = quest3d_plateforme::env::var("QUEST3D_PHYSIQUE_FIXE").is_ok_and(|v| v == "1");

        // TSK-590 -- `--hidden-window` : la fenetre existe et le GPU rend
        // reellement (le harnais a besoin du hit-test et des captures), mais
        // elle n'est ni visible ni plein ecran, pour ne pas voler le focus
        // pendant qu'un scenario tourne.
        let hidden_window = cli_args.iter().any(|a| a == "--hidden-window");

        // TSK-593 -- `--window-size LARGEURxHAUTEUR` : lance en fenetre a la
        // taille demandee plutot qu'en plein ecran. Sert aux runs du harnais,
        // qui sinon occupent tout l'ecran. Volontairement **non persiste** :
        // un run d'audit ne doit pas changer le reglage du prochain lancement
        // manuel. Seul le menu du jeu ecrira dans `display_settings.json`.
        let mut display_settings = display_mode::DisplaySettings::load();
        if let Some(spec) = cli_args
            .iter()
            .position(|a| a == "--window-size")
            .and_then(|i| cli_args.get(i + 1))
        {
            match display_mode::parse_window_size(spec) {
                Some(size) => {
                    display_settings.window_size = Some(size);
                    display_settings.current_mode = display_mode::DisplayModeKind::Windowed;
                }
                None => eprintln!(
                    "--window-size : taille illisible « {spec} », attendu LARGEURxHAUTEUR (ex. 1280x720)"
                ),
            }
        }
        // TSK-1053 -- `--window-pos XxY` : coin haut-gauche de la fenetre, en pixels d'ecran. Deux
        // clients d'un meme scenario ne se recouvrent plus (macOS ne dessine pas une fenetre
        // masquee : ses captures sortaient noires).
        let window_position = cli_args
            .iter()
            .position(|a| a == "--window-pos")
            .and_then(|i| cli_args.get(i + 1))
            .and_then(|v| v.split_once('x'))
            .and_then(|(x, y)| Some(bevy::window::WindowPosition::At(IVec2::new(x.parse().ok()?, y.parse().ok()?))))
            .unwrap_or_default();
        let mut window_resolution = if display_settings.current_mode == display_mode::DisplayModeKind::Windowed {
            display_settings
                .window_size
                .map(|(w, h)| bevy::window::WindowResolution::new(w as u32, h as u32))
                .unwrap_or_default()
        } else {
            bevy::window::WindowResolution::default()
        };
        // TSK-767 -- `QUEST3D_SCALE_FACTOR=1` : fixe le facteur d'echelle de la fenetre. Sur un
        // ecran Retina (facteur 2) un `--window-size 1280x720` rend en 2560x1440 (4x les pixels),
        // ce qui rendait les mesures de FPS dependantes de l'ecran ou la fenetre s'ouvre.
        // TSK-1107 : sous Android la surface est reduite (`echelle_rendu`) ; le facteur suit pour que
        // la taille logique, donc l'interface, reste la meme. Echelle 1 sur le bureau : inchange.
        let facteur_demande = quest3d_plateforme::env::var("QUEST3D_SCALE_FACTOR").ok().and_then(|v| v.parse::<f32>().ok());
        if let Some(facteur) = echelle_rendu::facteur_d_echelle_fenetre(facteur_demande, echelle_rendu::echelle_rendu()) {
            window_resolution = window_resolution.with_scale_factor_override(facteur);
        }

        // TSK-1168 C02 : DLSS ne tourne que sous Vulkan ; Windows choisit DX12 par defaut. Un
        // WGPU_BACKEND pose par le joueur garde la main.
        #[cfg(feature = "dlss")]
        if quest3d_plateforme::env::var_os("WGPU_BACKEND").is_none() {
            quest3d_plateforme::env::set_var("WGPU_BACKEND", "vulkan");
        }
        memoire::etape("construction de l'application");
        let mut app = App::new();
        // Une commande visant une entite deja detruite (tuile dechargee, equipement, teleportation `.go`)
        // faisait mourir le client en panique « Entity despawned » (TSK-734 et suivants, vue encore le
        // 2026-10-13 apres un `.go xyz`) : on la journalise (WARN) au lieu d'arreter la session.
        // TSK-1164 : paniques de systemes comprises (Bevy 0.20), une fois par systeme, dans `logs/`.
        app.set_error_handler(erreurs_systemes::gestionnaire);
        // TSK-1168 : DLSS lit l'identifiant de projet a l'initialisation de Vulkan (avant DefaultPlugins).
        #[cfg(feature = "dlss")]
        app.insert_resource(rendu_dlss::PROJET_DLSS);
        app.add_systems(First, erreurs_systemes::lever_l_empoisonnement_system);
        // TSK-304 -- source d'assets "file://" pour charger les MP3 de
        // musique d'ambiance depuis un dossier absolu hors de `assets/`
        // (doit être enregistrée avant `AssetPlugin`, donc avant
        // `DefaultPlugins`). TSK-1202 : dans le navigateur, le systeme de fichiers en memoire.
        #[cfg(target_arch = "wasm32")]
        app.register_asset_source(
            bevy::asset::io::AssetSourceId::from("file"),
            bevy::asset::io::AssetSourceBuilder::new(|| Box::new(fichiers_web::LecteurDuNavigateur)),
        );
        #[cfg(not(target_arch = "wasm32"))]
        app.register_asset_source(
            bevy::asset::io::AssetSourceId::from("file"),
            bevy::asset::io::AssetSourceBuilder::new(|| {
                Box::new(bevy::asset::io::file::FileAssetReader::new("/"))
            }),
        );
        // TSK-1417 : sans les features `rt` et `dlss`, leur plugin est `()` (aucun plugin) ; `unit_arg` le signale.
        #[allow(clippy::unit_arg)]
        app
        .add_plugins({
            // TSK-825 (diagnostic) : QUEST3D_SANS_PIPELINE=1 rend le rendu sur le fil principal, pour savoir si
            // l'abort de bevy_hanabi (entite de rendu absente) tient au rendu en parallele.
            #[allow(unused_mut)]
            let mut defaut = DefaultPlugins.build();
            #[cfg(not(target_arch = "wasm32"))]
            if quest3d_plateforme::env::var_os("QUEST3D_SANS_PIPELINE").is_some() {
                defaut = defaut.disable::<bevy::render::pipelined_rendering::PipelinedRenderingPlugin>();
            }
            // TSK-1430 : fonctions du GPU à ne pas demander (DeviceLost de l'Adreno 840 au chargement du monde).
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(sans) = fonctions_gpu_retirees() {
                defaut = defaut.set(bevy::render::RenderPlugin {
                    render_creation: bevy::render::settings::RenderCreation::Automatic(Box::new(bevy::render::settings::WgpuSettings {
                        disabled_features: Some(sans),
                        ..default()
                    })),
                    ..default()
                });
            }
            defaut
        }.set(WindowPlugin {
            primary_window: Some(Window {
                title: "Quest3D".into(),
                mode: if hidden_window {
                    bevy::window::WindowMode::Windowed
                } else {
                    display_settings.current_mode.mode_a_la_creation()
                },
                resolution: window_resolution,
                position: window_position,
                visible: !hidden_window,
                // Sans cela, macOS active l'application au lancement et vole le
                // focus meme si la fenetre reste invisible.
                focused: !hidden_window,
                // TSK-1202 : le canevas `#quest3d` de la page, a la taille de son parent.
                #[cfg(target_arch = "wasm32")]
                canvas: Some("#quest3d".into()),
                #[cfg(target_arch = "wasm32")]
                fit_canvas_to_parent: true,
                ..default()
            }),
            ..default()
        }).set(LogPlugin {
            filter: log_filter,
            custom_layer: logging::custom_logging_layer,
            ..default()
        }).set(AssetPlugin {
            unapproved_path_mode: bevy::asset::UnapprovedPathMode::Allow,
            // TSK-964 : `QUEST3D_SHADERS_WATCH=1` recharge les WGSL du depot a la volee (feature
            // Cargo `shaders_watch`, qui active `bevy/file_watcher`).
            watch_for_changes_override: quest3d_plateforme::env::var_os("QUEST3D_SHADERS_WATCH").map(|_| true),
            // TSK-1202 : le depot n'a aucun `.meta` ; dans le navigateur, chaque recherche est une requete 404.
            #[cfg(target_arch = "wasm32")]
            meta_check: bevy::asset::AssetMetaCheck::Never,
            ..default()
        }))
        // TSK-1061 : la physique ne porte que des corps statiques (terrain, batiments, decor) et les
        // requetes de collision du personnage. En pas fixe (64 Hz, 6 sous-pas), elle rattrapait 4 a
        // 5 pas par image a 15 i/s ; un seul pas par image, sans sous-pas, suffit.
        // `QUEST3D_PHYSIQUE_FIXE=1` rend l'ancien comportement (pas fixe 64 Hz, 6 sous-pas).
        .add_plugins(if physique_fixe { PhysicsPlugins::default() } else { PhysicsPlugins::new(PostUpdate) })
        .insert_resource(avian3d::prelude::SubstepCount(if physique_fixe { 6 } else { 1 }))
        // TSK-984 suite : source audio filtree (effets sous l'eau).
        .add_audio_source::<sound_system::SourceFiltree>()
        .add_plugins(FrameTimeDiagnosticsPlugin::default())
        .add_plugins(HanabiPlugin)
        .add_plugins({
            #[cfg(feature = "rt")]
            { rendu_rt::RenduRtPlugin }
            #[cfg(not(feature = "rt"))]
            {}
        })
        .add_plugins({
            #[cfg(feature = "dlss")]
            { rendu_dlss::RenduDlssPlugin }
            #[cfg(not(feature = "dlss"))]
            {}
        })
        .add_plugins(quest3d_gui::GuiPlugin)
        .add_plugins(display_mode::DisplayModePlugin)
        .add_systems(Update, journaliser_taille_fenetre_system)
        // TSK-593 -- le plugin relit le fichier de reglages ; cette insertion
        // vient apres pour que `--window-size` garde la main sur le mode,
        // sinon `apply_initial_display_mode_system` remettrait le plein ecran.
        .insert_resource(display_settings.clone())
        .add_plugins(bevy::pbr::MaterialPlugin::<sky::SkyMaterial>::default())
        .add_plugins(bevy::pbr::MaterialPlugin::<quest3d_monde::TerrainMaterial>::default())
        .add_plugins(bevy::pbr::MaterialPlugin::<water::WaterMaterial>::default())
        .add_plugins(bevy::pbr::MaterialPlugin::<FoliageMaterial>::default())
        // TSK-1325 : feuillage fusionne par la passe statique (vent par arbre).
        .add_plugins(bevy::pbr::MaterialPlugin::<foliage::MateriauFeuillageFusionne>::default())
        .init_resource::<passe_statique::TamponsDeFeuillage>()
        .add_systems(Update, passe_statique::liberer_le_feuillage_fusionne_system)
        .add_plugins(bevy::pbr::MaterialPlugin::<FlameMaterial>::default())
        .add_plugins(screenshot::ScreenshotPlugin)
        .add_plugins(test_harness::TestHarnessPlugin)
        .insert_resource(gui_bridge::create_gui_file_source(gui_mpq_set.clone()))
        .insert_resource(bags_config)
        .init_resource::<gui_bridge::LuaRuntime>()
        .init_resource::<FoliageMaterialCache>()
        .init_resource::<FlameMaterialCache>()

        .init_resource::<icon_cache::IconCache>()
        .init_resource::<talent_catalog::PlayerTalents>()
        .init_resource::<wmo_loader::WmoModelCache>()
        .init_resource::<m2_loader::M2ModelCache>()
        .insert_resource(world_db::WorldDatabase::open_or_create())
        .init_resource::<GameTimeState>()
        .init_resource::<WeatherState>()
        .init_state::<AppState>()
        .init_resource::<SpawnConfig>()
        .init_resource::<ViewDistance>()
        .init_resource::<MenuOpen>()
        .init_resource::<KeyBindings>()
        .init_resource::<journal_de_combat::JournalDeCombatStructure>()
        .init_resource::<familles_reseau::EvenementsDesFamilles>()
        .init_resource::<social::EvenementsSociaux>()
        .init_resource::<social::ContactsBruts>()
        .add_systems(
            PreUpdate,
            (keybindings::suivre_la_saisie_system, keybindings::repartir_les_touches_system)
                .chain()
                .after(bevy::input::InputSystems),
        )
        .add_systems(Update, gui_host::sync_lua_groupe_system.run_if(in_state(AppState::InGame)))
        // TSK-1032 : cache local de l'armurerie (vue depuis la selection).
        .add_systems(Update, armurerie_cache::instantane_periodique_system.run_if(in_state(AppState::InGame)))
        .add_systems(Update, (armes_distantes::armes_des_joueurs_distants_system, armes_distantes::casque_et_epaulieres_distants_system).run_if(in_state(AppState::InGame)))
        .init_resource::<KeybindingsMenuOpen>()
        .init_resource::<ConnectionParams>()
        .init_resource::<ConnectionChannels>()
        .init_resource::<ConnectionState>()
        .init_resource::<char_select_backdrop::CharSelectBackdrop>()
        .init_resource::<CharCreateFormRes>()
        .init_resource::<WorldConnection>()
        .init_resource::<WorldStatusRes>()
        .init_resource::<PendingObjectUpdates>()
        .init_resource::<net_entities::EquipementDistant>()
        .add_systems(Update, (gui_host::sync_lua_recharges_system, gui_host::binder_lua_system, gui_host::publier_les_descriptions_system, m2_loader::animer_les_uv_system).run_if(in_state(AppState::InGame)))
        .init_resource::<PendingCombatEvents>()
        .init_resource::<PendingGossipEvents>()
        .init_resource::<PendingInventoryErrors>()
        .init_resource::<GossipWindow>()
        .init_resource::<CurrentTarget>()
        .init_resource::<AutoAttacking>()
        .init_resource::<echecs_de_sort::ErreursUi>()
        .init_resource::<net_entities::TotemsDuServeur>()
        .init_resource::<echecs_de_sort::InfosUi>()
        .init_resource::<CursorCaptured>()
        .init_resource::<QuestgiverStatuses>()
        .init_resource::<auras::AurasDesUnites>()
        .init_resource::<net_entities::IncantationsDesUnites>()
        .init_resource::<nameplates::PlaquesEnrichies>()
        .init_resource::<camera_follow::CameraDAction>()
        .init_resource::<dialogue_lua::TextesDesPnj>()
        .init_resource::<journal_lua::FichesDeQuete>()
        .init_resource::<metiers::SortsAboutis>()
        .init_resource::<metiers::SortsEchoues>()
        .init_resource::<courrier_lua::ReponsesDeCourrier>()
        .init_resource::<donjons_lfg::InfosLfgRecues>()
        .init_resource::<donjons_lfg::EvenementsLfgRecus>()
        .init_resource::<guilde::EvenementsGuilde>()
        .init_resource::<guilde::EvenementsCalendrier>()
        .init_resource::<guilde::EvenementsHautsFaits>()
        .init_resource::<QuestgiverStatusQueryTimer>()
        .init_resource::<LocalPlayerAppearance>()
        .init_resource::<LocalPlayerGuid>()
        .init_resource::<PlayerStats>()
        .init_resource::<TrackedEntities>()
        .init_resource::<net_entities::EtatsVisuelsDistants>()
        .init_resource::<crate::net_entities::MortsDetruits>()
        .init_resource::<crate::net_entities::VueDistante>()
        .init_resource::<PlayerWorldPos>()
        .init_resource::<ServerLoginPos>()
        .init_resource::<CharCreateStatusRes>()
        .init_resource::<CharDeleteStatusRes>()
        .init_resource::<net_movement::ServicePersonnageRes>()
        .init_resource::<SpawnStabilization>()
        .add_message::<TeleportEvent>()
        // TSK-385: Mode de caméra par défaut au lancement et à la connexion : Follow (3e personne MMO avec contrôle d'avatar)
        .init_resource::<CameraMode>()
        .insert_resource(StreamedTiles::default())
        .insert_resource(PlacementSpawnQueue::default())
        .insert_resource(PrechauffeModeles::default())
        .init_resource::<sky::LumiereDuMonde>()
        .init_resource::<orage::Orage>()
        .init_resource::<sky::AmbianceDbc>()
        .init_resource::<resurrect::ResurrectionProposee>()
        .init_resource::<sky::AmbianceCourante>()
        .init_resource::<net_movement::IntentionDeMouvement>()
        .init_resource::<net_movement::ProjectionEnAttente>()
        .init_resource::<camera_follow::SecousseDeCamera>()
        .init_resource::<net_entities::AttentesDePrechauffe>()
        .init_resource::<net_entities::GraphesPartages>()
        // TSK-313 (DEC-012) : point de bascule unique de la source de données
        // monde (voir `world_source.rs`).
        .insert_resource(world_source::WorldDataSources {
            mode: data_source.mode,
            origin: data_source.origin.clone(),
            bake: quest3d_bake::BakeDataSource::new(objects_dir()),
        })
        .insert_resource(MinimapVisible(true))
        .init_resource::<MinimapZoom>()
        .init_resource::<NameplateMode>()
        .init_resource::<PlayerSheetOpen>()
        .init_resource::<InventoryOpen>()
        .init_resource::<QuestLog>()
        .init_resource::<QuestTitles>()
        .init_resource::<QuestTrackerOpen>()
        .init_resource::<QuestLogTab>()
        .init_resource::<CompletedQuests>()
        .init_resource::<CombatLog>()
        .init_resource::<NameCache>()
        .init_resource::<NameQueryTimer>()
        .init_resource::<LootWindowState>()
        .init_resource::<PendingLootEvents>()
        .init_resource::<livre_lua::LivreHote>()
        .init_resource::<Spellbook>()
        .init_resource::<ActiveSpellRush>()
        .init_resource::<TrainerWindowState>()
        .init_resource::<professions_ui::ProfessionsWindowState>()
        .init_resource::<talents_ui::TalentsWindowState>()
        .init_resource::<vendor_ui::VendorWindowState>()
        .init_resource::<mail_ui::MailWindowState>()
        .init_resource::<bank_ui::BankWindowState>()
        .init_resource::<bank_ui::GuildBankWindowState>()
        .init_resource::<AvatarEquipmentState>()
        .init_resource::<SheathState>()
        .init_resource::<char_composite::AvatarCompositeSkinState>()
        .init_resource::<VisualOptionsOpen>()
        .init_resource::<SettingsNativeState>()
        .init_resource::<PlayerMovementSpeed>()
        .init_resource::<settings::VitessesServeur>()
        .add_systems(Update, profil_systemes::suivi_de_trame_system)
        .init_resource::<settings::VitessesDesUnites>()
        .init_resource::<settings::EtatsDesUnites>()
        .init_resource::<settings::ControleDuJoueur>()
        .init_resource::<vehicules::AvatarSurVehicule>()
        .init_resource::<trajectoire_imposee::TrajectoireImposee>()
        // TSK-779 / TSK-789 : suivi d'une unite (`FollowUnit`, `/follow`).
        .init_resource::<suivi_d_unite::SuiviDUnite>()
        .init_resource::<ambiance_serveur::AmbianceDuServeur>()
        .insert_resource(ambiance_sonore::EtatDesAmbiances::nouveau())
        .init_resource::<ambiance_sonore::ApparencesDesUnites>()
        .init_resource::<sons_des_doodads::CacheDeSonsM2>()
        // TSK-989 : objets de jeu animes, batiments destructibles, decors animes.
        .init_resource::<gameobjects_animes::EtatsRecus>()
        .init_resource::<gameobjects_animes::EvenementsDeGameobject>()
        .init_resource::<gameobjects_animes::CreationsDeBatiments>()
        .init_resource::<gameobjects_animes::ModelesDestructibles>()
        .init_resource::<gameobjects_animes::BatimentsARemplacer>()
        .init_resource::<decors_animes::DecorsAnimes>()
        // TSK-1094 : modeles d'effet de sort animes.
        .init_resource::<effets_animes::EffetsAnimes>()
        // TSK-990 : sessions indexees.
        .init_resource::<sessions::Sessions>()
        .init_resource::<contexte_joueur::Contextes>()
        .init_resource::<sessions::Possession>()
        .init_resource::<spell_mechanics::TirAutomatique>()
        .init_resource::<tirs_de_munition::TirsDeMunition>()
        // TSK-1188 : munitions des tirs a repetition.
        .add_systems(Update, (tirs_de_munition::lancer_les_tirs_system, tirs_de_munition::faire_voler_les_tirs_system).chain())
        // TSK-942 : sons, musique et lumiere demandes par le serveur.
        .add_systems(Update, ambiance_serveur::appliquer_l_ambiance_du_serveur_system.run_if(in_state(AppState::InGame)))
        // TSK-941 / TSK-943 / TSK-944 : trajectoire imposee avant la camera (qui ne fait alors que
        // suivre), pilotage apres la camera (il ecrit l'intention), l'avatar passager suit ensuite.
        .add_systems(
            Update,
            (
                trajectoire_imposee::suivre_la_trajectoire_imposee_system.before(follow_camera_system),
                suivi_d_unite::suivre_une_unite_system.before(follow_camera_system),
                trajectoire_imposee::publier_le_taxi_au_lua_system,
                vehicules::piloter_le_vehicule_system.after(follow_camera_system),
                // TSK-1339 : filet de securite contre la chute sans fin (passe sous une surface).
                filet_de_chute::filet_de_chute_system.after(follow_camera_system),
                vehicules::suivre_le_vehicule_system.after(vehicules::piloter_le_vehicule_system),
                monture_serveur::afficher_la_monture_du_serveur_system,
                // TSK-1146 : monture animee (graphe a elle, sequence selon le mouvement et le vol).
                monture_serveur::attacher_le_lecteur_de_monture_system.after(monture_serveur::afficher_la_monture_du_serveur_system),
                monture_serveur::animer_la_monture_system.after(monture_serveur::attacher_le_lecteur_de_monture_system),
                // TSK-945 : pool de lumieres du decor.
                lumieres_de_decor::lumieres_de_decor_system,
            )
                .run_if(in_state(AppState::InGame)),
        )
        // TSK-995 suite 2 : decalage des etats diffuses, juste apres l'interpolation reseau.
        .add_systems(
            Update,
            net_entities::appliquer_les_etats_distants_system
                .after(interpolate_remote_movement_system)
                .run_if(in_state(AppState::InGame)),
        )
        .init_resource::<GraphicFilter>()
        // TSK-947 : anticrenelage choisi dans les options.
        .init_resource::<settings::AntiCrenelage>()
        .init_resource::<settings::LumiereRt>()
        .init_resource::<settings::DlssVoulu>()
        .init_resource::<settings::PostTraitement>()
        .add_systems(Update, (settings::appliquer_le_post_traitement_system, settings::appliquer_l_anticrenelage_system).chain().run_if(in_state(AppState::InGame)))
        // TSK-1025 : l'interface suit le MSAA de la camera principale (sinon l'image 3D n'est pas composee).
        .add_systems(Update, settings::aligner_le_msaa_des_cameras_2d_system)
        .init_resource::<DraggedAction>()
        .init_resource::<quest_tracker::SelectedQuestId>()
        .init_resource::<PlayerJumpState>()
        .init_resource::<filet_de_chute::FiletDeChute>()
        .init_resource::<QuestTrailOption>()
        .init_resource::<BlobShadowAssets>()
        .init_resource::<shadows::ShadowSettings>()
        .init_resource::<particle_vfx::ParticleVfxAssets>()
        .init_resource::<particle_vfx::HanabiVfxAssets>()
        .init_resource::<volumetric::VolumetricSettings>()
        .init_resource::<water::QualiteDeLEau>()
        .init_resource::<quest3d_vfx::FloatingTextManager>()
        .init_resource::<spell_mechanics::LocalPlayerStealth>()
        .init_resource::<spell_mechanics::GroundTargetingState>()
        .init_resource::<spell_mechanics::PlayerCastingState>()
        .init_resource::<pet_ui::LocalPetState>()
        .init_resource::<spell_mechanics::PlayerShapeshiftState>()
        .init_resource::<spell_mechanics::PlayerMountState>()
        .init_resource::<spell_mechanics::PlayerCrowdControlState>()
        .init_resource::<spell_mechanics::SpellCooldowns>()
        .init_resource::<spell_mechanics::LocalTotemsState>()
        .init_resource::<spell_mechanics::ActiveChannels>()
        .init_resource::<chat_ui::ChatVisible>()
        .init_resource::<chat_ui::ChatLog>()
        .init_resource::<chat_ui::ChatInputState>()
        .init_resource::<chat_ui::ChatBubbles>()
        .init_resource::<skills::PlayerSkills>()
        .init_resource::<factions::PlayerReputations>()
        .add_systems(Update, faction_templates::synchroniser_reputation) // TSK-729
        .init_resource::<auras::AurasVisible>()
        .init_resource::<auras::PlayerAuras>()
        .init_resource::<auras::AuraVfxInstances>()
        .init_resource::<water::WaterVolumes>()
        .init_resource::<volumetric::TextureDeNuages>()
        .init_resource::<water::PlayerBreathState>()
        .add_message::<sound_system::SoundEvent>()
        .init_resource::<sound_system::AudioSystemState>()
        .init_resource::<footsteps::TerrainDuJoueur>()
        .init_resource::<music::MusicPlaylist>()
        .init_resource::<sky::WeatherSettings>()
        .init_resource::<char_preview::CharSelectPreviewState>()
        .init_resource::<window_layout::WindowPositionsState>()
        // TSK-1296 : pas de HUD natif 3.3.5 en Cata ; l'interface 4.4 le remplace.
        .insert_resource(hud_native::NativeHudActive(!hud_cata::cata_actif()))
        .insert_resource(decor_avant_jeu_au_lancement())
        .init_resource::<decor_avant_jeu::SceneDAvantJeu>()
        .insert_resource(glue_lua::GlueActif::depuis(&ui_registry))
        .init_resource::<glue_lua::GlueMonte>()
        .init_resource::<hud_cata::HudCataMonte>()
        .init_resource::<hud_cata::MonnaiesCata>()
        .init_resource::<glue_lua::MoteurDuJeu>()
        .insert_resource(ui_registry)
        .init_resource::<minimap_native::TacticalDroneState>()
        .init_resource::<fish::FishAssets>()
        .init_resource::<model_widget::ModelPreviewLayers>()
        .init_resource::<portrait_3d::Portraits3d>()
        .add_systems(Update, portrait_3d::portraits_3d_system)
        .add_systems(
            Update,
            (
                barbier_wotlk::apercu_du_barbier_system.before(modele_de_forme::modele_de_forme_system),
                cabine_essayage::cabine_essayage_system.after(model_widget::setup_model_preview_widgets_system),
                cabine_essayage::couches_des_armes_essayees_system.after(cabine_essayage::cabine_essayage_system),
                entraineur_lua::sync_lua_entraineur_system,
            )
                .run_if(in_state(AppState::InGame)),
        )
        .add_plugins(quest3d_vfx::SpellVisualRuntimePlugin)
        .add_systems(Startup, (setup_main_menu_camera, gui_bridge::setup_gui_camera_system, texture_sampler::detecter_la_compression_bc_system, socle::detecter_le_socle_system))
        .add_systems(OnEnter(AppState::MainMenu), (setup_main_menu_camera, gui_bridge::setup_gui_camera_system))
        .add_systems(
            OnEnter(AppState::Loading),
            (
                cleanup_main_menu_camera,
                char_preview::cleanup_char_preview,
                char_select_backdrop::cleanup_char_select_backdrop,
            ),
        )
        .add_systems(
            OnEnter(AppState::Loading),
            glue_lua::quitter_le_glue_system
                .run_if(glue_lua::glue_actif)
                .before(hud_native::setup_native_hud_system),
        )
        .add_systems(
            OnEnter(AppState::Loading),
            (
                setup,
                setup_sky,
                gui_bridge::setup_gui_camera_system,
                hud_native::setup_native_hud_system,
                // TSK-928 etape 0 : les familles Lua et les addons, apres l'arene native.
                // TSK-1295 : en Cata, l'interface de jeu 4.4 du client a la place des familles 3.3.5.
                montage_lua::monter_les_familles_lua_system.run_if(not(hud_cata::cata_actif)),
                hud_cata::monter_le_hud_cata_system.run_if(hud_cata::cata_actif),
            )
                .chain(),
        )
        .add_systems(Last, gui_host::sauvegarder_a_la_sortie_system)
        .add_systems(
            OnExit(AppState::InGame),
            (
                hud_cata::oublier_le_hud_cata_system,
                // TSK-930 : avant le nettoyage, les SavedVariables des addons.
                gui_host::sauvegarder_les_saved_variables_system,
                armurerie_cache::instantane_a_la_sortie_system,
                cleanup_in_game_system,
                // TSK-607 : files et etat du personnage de la session quittee.
                net_entities::oublier_la_session_system,
                gui_host::cleanup_lua_bags_system,
            )
                .chain(),
        )
        // TSK-736 : un `Loading` interrompu (coupure, refus) revient au menu
        // avec le meme nettoyage que la sortie de `InGame`, sans entite orpheline.
        .add_systems(
            OnTransition { exited: AppState::Loading, entered: AppState::MainMenu },
            (cleanup_in_game_system, net_entities::oublier_la_session_system, gui_host::cleanup_lua_bags_system).chain(),
        )
        .add_plugins(fond_connexion::plugin)
        .add_plugins(movie_player::plugin)
        .add_plugins(cinematique::plugin)
        .add_plugins(lacher_monde::plugin)
        .add_plugins(modificateurs::plugin)
        .add_plugins(role_icons::RoleIconsPlugin)
        .add_plugins(noeuds_recolte::NoeudsRecoltePlugin)
        .init_resource::<transports::PosesDeTransport>()
        .add_systems(Update, transports::deplacer_transports_system)
        // TSK-819 : le passager est porte par son transport avant la camera ; montee, descente et bloc transport
        // apres elle, avant l'envoi du mouvement.
        .init_resource::<transports::ArrimageDuJoueur>()
        .add_systems(
            Update,
            (
                transports::porter_le_joueur_system.after(transports::deplacer_transports_system).before(follow_camera_system),
                transports::arrimer_le_joueur_system.after(follow_camera_system).before(send_movement_system),
            )
                .run_if(in_state(AppState::InGame)),
        )
        .add_plugins(prechauffe_pipelines::PrechauffePipelinesPlugin)
        .add_plugins(enregistrement_video::EnregistrementVideoPlugin)
        .add_plugins(diffusion::DiffusionPlugin)
        .add_plugins(cadence::CadencePlugin)
        .add_plugins(rechargement::RechargementPlugin)
        .add_plugins(ecran_large::EcranLargePlugin)
        .add_plugins(api_quest3d::ApiQuest3DPlugin)
        .add_plugins(accessibilite::AccessibilitePlugin)
        .add_plugins(resolution::ResolutionPlugin)
        .add_plugins(tonemap_epaule::TonemapEpaulePlugin)
        .add_plugins(tts::TtsPlugin)
        .add_plugins(reflet_d_eau::RefletDEauPlugin)
        .add_plugins(fenetres::FenetresPlugin)
        .add_systems(Update, pack_de_textures::commandes_system)
        .add_plugins(traduction::TraductionPlugin)
        .add_plugins(manette::ManettePlugin)
        .add_plugins(scenario_lua::ScenarioLuaPlugin)
        .insert_resource(scenario_lua::ScenarioLua {
            fichier: options_ui.scenario_lua.clone().map(std::path::PathBuf::from),
            quitter_a_la_fin: options_ui.scenario_lua.is_some(),
            ..Default::default()
        })
        .add_plugins(transmog::TransmogPlugin)
        .add_plugins(profileur::ProfileurPlugin)
        // TSK-1316 : reference de proximite (camera principale) pour endormir ce qui est loin ou hors champ.
        .add_plugins(proximite::ProximitePlugin)
        // TSK-1317 : squelettes lointains ou hors champ endormis (en jeu seulement).
        .add_systems(Update, dormance_des_animations::dormance_des_animations_system.run_if(in_state(AppState::InGame)))
        // TSK-1318 : fumee et vapeur des decors sur le GPU, cachees au loin.
        .add_plugins(effets_de_decor::EffetsDeDecorPlugin)
        // TSK-1320 : UV animees des M2 calculees dans le shader (plus de materiau modifie a chaque image).
        .add_plugins(uv_animees::UvAnimeesPlugin)
        // TSK-1322 : meteo sur le GPU (pluie, neige, tempetes de neige et de sable, orage, tornade).
        .add_plugins(meteo_gpu::MeteoGpuPlugin)
        // TSK-1060 etape 4 : passe statique des decors.
        .init_resource::<passe_statique::PasseStatique>()
        .add_systems(Update, passe_statique::passe_statique_system)
        // TSK-1066 : halos des os panneaux des M2 tournes vers la camera, avant la propagation.
        .add_systems(PostUpdate, panneaux_m2::orienter_les_panneaux_system.before(bevy::transform::TransformSystems::Propagate))
        // TSK-1061 : bornes de la trame pour le profileur (monde principal et monde de rendu).
        .add_systems(First, || profil_systemes::borne(profil_systemes::Borne::PrincipalDebut))
        .add_systems(
            PostUpdate,
            (|| profil_systemes::borne(profil_systemes::Borne::PrincipalAvantTransformes))
                .before(avian3d::prelude::PhysicsSystems::First)
                .before(bevy::transform::TransformSystems::Propagate)
                .before(bevy::camera::visibility::VisibilitySystems::CalculateBounds),
        )
        .add_systems(
            PostUpdate,
            (|| profil_systemes::borne(profil_systemes::Borne::PrincipalApresVisibilite)).after(bevy::camera::visibility::VisibilitySystems::CheckVisibility),
        )
        .add_systems(Last, || profil_systemes::borne(profil_systemes::Borne::PrincipalFin))
        .add_systems(PostUpdate, (|| profil_systemes::borne(profil_systemes::Borne::PhysiqueDebut)).in_set(avian3d::prelude::PhysicsSystems::First))
        .add_systems(PostUpdate, (|| profil_systemes::borne(profil_systemes::Borne::PhysiqueFin)).in_set(avian3d::prelude::PhysicsSystems::Last))
        .add_plugins(compteur_de_degats::CompteurDeDegatsPlugin)
        .add_plugins(camera_cinema::CameraCinemaPlugin)
        .add_plugins(replay::ReplayPlugin { fichier: replay_demande.clone().map(std::path::PathBuf::from) })
        .add_systems(OnEnter(AppState::Loading), loading::demarrer_chargement)
        .add_systems(OnEnter(AppState::Loading), || memoire::etape("debut du chargement du monde"))
        .add_systems(OnEnter(AppState::InGame), || memoire::etape("en jeu"))
        .add_systems(Last, memoire::noter_la_trame)
        .add_systems(OnExit(AppState::Loading), loading::retirer_chargement)
        // TSK-1200 : apres les systemes qui vident les files qu'il lit (placements, creations) : sinon, selon
        // l'ordre choisi par l'executeur a chaque trame, il voyait la file juste remplie par le reseau.
        .add_systems(
            Update,
            loading::chargement_system
                .after(stream_tiles_system)
                .after(tiles::poser_les_etapes_differees_system)
                .after(apply_object_updates_system)
                .run_if(in_state(AppState::Loading)),
        )
        // TSK-671 : doit passer avant `keyboard_text_input_system`, qui renonce
        // si ce systeme a leve `ClavierInterface::consommee` -- sans quoi le
        // texte d'un `EditBox` FrameXML aurait deux domiciles. Enregistre a
        // part : le tuple ci-dessous est deja a la limite de vingt systemes.
        .add_systems(
            Update,
            gui_bridge::clavier_lua_system.before(quest3d_gui::keyboard_text_input_system),
        )
        .add_systems(Update, gui_host::sync_lua_pet_system.run_if(in_state(AppState::InGame)))
        .add_systems(
            Update,
            (
                gui_bridge::bridge_gui_input_system,
                // TSK-623/624 : aucun cadre du FrameXML ne declare
                // `OnDoubleClick`, donc le pont generique ne peut pas le router.
                gui_bridge::double_clic_objet_system,
                gui_bridge::sync_lua_game_state_system,
                hud_native::sync_native_hud_system.run_if(in_state(AppState::InGame)),
                spellbook_native::spellbook_native_ui_system
                    .run_if(in_state(AppState::InGame))
                    .run_if(gui_host::famille_native(gui_host::UiFamily::Spellbook)),
                container_native_ui_system
                    .run_if(in_state(AppState::InGame))
                    .run_if(gui_host::famille_native(gui_host::UiFamily::Bags)),
                gui_host::sync_lua_bags_system
                    .run_if(in_state(AppState::InGame))
                    .run_if(not(gui_host::famille_native(gui_host::UiFamily::Bags))),
                (
                    // TSK-633 : la geometrie resolue repart vers le Lua avant que
                    // les synchronisations n'en tirent des scripts qui la lisent.
                    gui_host::publier_la_geometrie_resolue_system,
                    gui_host::sync_lua_infobulle_system,
                    gui_host::sync_lua_player_system,
                )
                    .chain()
                    .run_if(in_state(AppState::InGame)),
                gui_host::sync_lua_target_system.run_if(in_state(AppState::InGame)),
                gui_host::sync_lua_casting_bar_system.run_if(in_state(AppState::InGame)),
                gui_host::sync_lua_action_bars_system.run_if(in_state(AppState::InGame)),
                (
                    gui_host::sync_lua_video_options_system,
                    gui_host::sync_lua_chat_system,
                )
                    .run_if(in_state(AppState::InGame)),
                (
                    gui_host::sync_lua_character_system,
                    gui_host::sync_lua_talent_system,
                    gui_host::sync_lua_lfd_system,
                    gui_host::lua_lfd_toggle_system,
                )
                    .run_if(in_state(AppState::InGame)),
                // TSK-928 : chaque systeme natif ne tourne que si sa famille est native.
                character_native_ui_system
                    .run_if(in_state(AppState::InGame))
                    .run_if(gui_host::famille_native(gui_host::UiFamily::Character)),
                mail_native::mail_native_ui_system
                    .run_if(in_state(AppState::InGame))
                    .run_if(gui_host::famille_native(gui_host::UiFamily::Mail)),
                quest_log_native_ui_system
                    .run_if(in_state(AppState::InGame))
                    .run_if(gui_host::famille_native(gui_host::UiFamily::Quest)),
                gossip_native_ui_system
                    .run_if(in_state(AppState::InGame))
                    .run_if(gui_host::famille_native(gui_host::UiFamily::Dialogue)),
                chat_native_ui_system
                    .run_if(in_state(AppState::InGame))
                    .run_if(gui_host::famille_native(gui_host::UiFamily::Chat)),
                game_menu_native_ui_system
                    .run_if(in_state(AppState::InGame))
                    .run_if(gui_host::famille_native(gui_host::UiFamily::GameMenu)),
                keybinding_native_ui_system
                    .run_if(in_state(AppState::InGame))
                    .run_if(gui_host::famille_native(gui_host::UiFamily::GameMenu)),
            ),
        )
        .add_systems(
            Update,
            (
                buff_native_ui_system
                    .run_if(in_state(AppState::InGame))
                    .run_if(gui_host::famille_native(gui_host::UiFamily::Buffs)),
                loot_native_ui_system
                    .run_if(in_state(AppState::InGame))
                    .run_if(gui_host::famille_native(gui_host::UiFamily::Loot)),
                merchant_native_ui_system
                    .run_if(in_state(AppState::InGame))
                    .run_if(gui_host::famille_native(gui_host::UiFamily::Merchant)),
                talent_native::talent_native_ui_system
                    .run_if(in_state(AppState::InGame))
                    .run_if(gui_host::famille_native(gui_host::UiFamily::Talents)),
                tradeskill_native::tradeskill_native_ui_system
                    .run_if(in_state(AppState::InGame))
                    .run_if(gui_host::famille_native(gui_host::UiFamily::TradeSkill)),
                // TSK-1421 : l'entraineur est le FrameXML (`entraineur_lua`) ; le natif reste pour `--ui-legacy`.
                trainer_native::trainer_native_ui_system
                    .run_if(in_state(AppState::InGame))
                    .run_if(gui_host::famille_native(gui_host::UiFamily::Trainer)),
                settings_native_ui_system.run_if(in_state(AppState::InGame)),
                casting_bar_native::sync_casting_bar_native_system
                    .run_if(in_state(AppState::InGame))
                    .run_if(gui_host::famille_native(gui_host::UiFamily::CastingBar)),
                // TSK-679 : natif en `--ui-legacy` seulement ; sinon `MirrorTimer.xml` (famille CastingBar).
                mirror_timer_native::sync_mirror_timer_native_system
                    .run_if(in_state(AppState::InGame))
                    .run_if(gui_host::famille_native(gui_host::UiFamily::CastingBar)),
                shapeshift_native::sync_shapeshift_native_system
                    .run_if(in_state(AppState::InGame))
                    .run_if(gui_host::famille_native(gui_host::UiFamily::ActionBars)),
                modele_de_forme::modele_de_forme_system.run_if(in_state(AppState::InGame)),
                pet_native::sync_pet_native_system
                    .run_if(in_state(AppState::InGame))
                    .run_if(gui_host::famille_native(gui_host::UiFamily::PlayerFrame)),
                // TSK-591 : plus de second chemin de glisser (`item_drag.rs` retire) : tout
                // deplacement d'objet passe par le curseur de `quest3d-lua` et `gui_bridge`.
                // TSK-617 : liberer avant d'allouer, pour qu'une couche rendue
                // a la fermeture d'un sac serve a sa reouverture dans la meme
                // frame plutot qu'a la suivante.
                model_widget::liberer_apercus_modeles_system
                    .before(model_widget::setup_model_preview_widgets_system)
                    .run_if(in_state(AppState::InGame)),
                model_widget::setup_model_preview_widgets_system.run_if(in_state(AppState::InGame)),
                model_widget::sync_model_preview_parts_system.run_if(in_state(AppState::InGame)),
                model_widget::rotate_model_preview_system.run_if(in_state(AppState::InGame)),
                (
                    minimap_native_ui_system.run_if(gui_host::famille_native(gui_host::UiFamily::Minimap)),
                    minimap_lua::minicarte_lua_system,
                    minimap_lua::fleche_de_carte_system,
                    minimap_lua::curseur_lua_system,
                    auras_lua::sync_lua_auras_system,
                    dialogue_lua::sync_lua_dialogue_system,
                    journal_lua::sync_lua_journal_system,
                    disposition::disposition_system,
                    disposition::redimension_souris_system,
                    disposition::fenetres_de_discussion_system,
                    banque_lua::sync_lua_banque_system,
                    coffre_guilde_lua::sync_lua_coffre_guilde_system,
                    butin_lua::sync_lua_butin_system,
                    livre_lua::sync_lua_livre_system,
                    courrier_lua::sync_lua_courrier_system,
                    options_quest3d::options_quest3d_system,
                    marchand_lua::sync_lua_marchand_system,
                    // Avant `gui_bridge`, qui enverrait au serveur le sort d'un metier
                    // (le client l'ouvre sans lui).
                    metiers::sync_lua_metiers_system.before(gui_bridge::sync_lua_game_state_system),
                    // Groupe imbrique : un tuple de systemes compte au plus 20 elements.
                    (
                        minimap_native::setup_tactical_drone_camera_system,
                        minimap_native::update_tactical_drone_camera_system,
                        minimap_native::tactical_drone_native_ui_system,
                    )
                        .chain(),
                )
                    .chain()
                    .run_if(in_state(AppState::InGame)),
                connection_native::connection_native_ui_system
                    .run_if(in_state(AppState::MainMenu))
                    .run_if(not(test_harness::harness_active))
                    .run_if(not(glue_lua::glue_actif)),
                // TSK-550 : en `--ui-lua`, l'avant-jeu est celui du client.
                glue_lua::glue_lua_system
                    .run_if(in_state(AppState::MainMenu))
                    .run_if(glue_lua::glue_actif)
                    .run_if(not(test_harness::harness_se_connecte)),
            ),
        )
        .add_systems(
            Update,
            (
                bank_native::bank_native_ui_system
                    .run_if(in_state(AppState::InGame))
                    .run_if(gui_host::famille_native(gui_host::UiFamily::Bank)),
                bank_native::guild_bank_native_ui_system
                    .run_if(in_state(AppState::InGame))
                    .run_if(gui_host::famille_native(gui_host::UiFamily::Bank)),
            ),
        )
        .add_systems(
            Update,
            (
                // TSK-1031 : la scene d'origine se pose avant le personnage, qui se place sur sa marque.
                decor_avant_jeu::scene_d_avant_jeu_system
                    .run_if(decor_avant_jeu::decor_origine)
                    .run_if(glue_lua::glue_actif),
                char_preview::char_select_preview_system,
                char_preview::char_select_interaction_system,
                char_select_backdrop::char_select_backdrop_system.run_if(decor_avant_jeu::decor_quest3d),
            )
                .chain()
                .run_if(in_state(AppState::MainMenu)),
        )
        .add_systems(OnExit(AppState::MainMenu), decor_avant_jeu::retirer_la_scene)
        .add_systems(
            Update,
            (
                orbit_camera_system,
                fps_camera_system,
                follow_camera_system,
                drive_avatar_animation_system,
                log_avatar_skinned_mesh,
                toggle_camera_mode,
                toggle_menu_system,
                teleport_system,
            )
                // TSK-670 : les cameras passent apres le routage de la molette,
                // pour lire un `MoletteInterface` de cette frame-ci. Sinon,
                // selon l'ordre tire par Bevy, un cran pris par la fenetre de
                // discussion eloignerait quand meme la camera une frame sur deux.
                .after(quest3d_gui::gui_mouse_wheel_system)
                .run_if(in_state(AppState::InGame)),
        )
        .add_systems(
            Update,
            (
                update_fps_text,
                // TSK-1322 : avant la meteo, qui applique son facteur a la portee posee ici.
                update_fog_system.before(update_day_night_and_weather_system),
                update_far_plane_system,
                follow_camera_sky_system,
                sky::diag_gros_maillages_system,
                sky::diag_sol_avatar_system,
                sky::diag_proches_system,
                sky::diag_de_ciel_system,
                sky::diag_masquer_system,
                sky::diag_autour_du_feu_system,
                sky::calculer_l_ambiance_dbc_system.before(update_day_night_and_weather_system),
                update_day_night_and_weather_system,
                sky::appliquer_la_lumiere_du_monde_system.after(update_day_night_and_weather_system),
                update_ambient_birds_system,
                fish::spawn_ambient_fish_system,
                fish::update_ambient_fish_system,
                send_movement_system,
                interpolate_remote_movement_system,
                drive_remote_animation_state_system,
                // TSK-1183 : apres les creations de l'image (point de synchronisation insere par Bevy) : une cible
                // creee dans la meme image que le tir avait deja son entite mais pas encore sa position.
                apply_combat_events_system.after(apply_object_updates_system),
            )
                .run_if(in_state(AppState::InGame)),
        )
        // TSK-782 : eclairs d'orage, sur l'eclairage que le cycle jour/nuit vient de poser.
        .add_systems(
            Update,
            orage::eclairs_system
                .after(update_day_night_and_weather_system)
                .before(sky::appliquer_la_lumiere_du_monde_system)
                .run_if(in_state(AppState::InGame)),
        )

        // TSK-736 : ce qui monte le monde tourne aussi pendant `Loading`
        // (le reste, entrees et gameplay, attend `InGame`).
        .add_systems(
            Update,
            (
                attach_avatar_animation_player,
                sync_login_position_system,
                stream_tiles_system,
                tiles::poser_les_etapes_differees_system.after(stream_tiles_system),
                couture_terrain::coudre_les_bords_du_terrain_system.after(tiles::poser_les_etapes_differees_system),
                apply_object_updates_system,
                attach_remote_animation_player_system,
            )
                .run_if(monde_se_monte),
        )
        // TSK-103 -- interaction PNJ (gossip/questgiver)
        .add_systems(
            Update,
            (interact_system, apply_gossip_events_system)
                .chain()
                .run_if(in_state(AppState::InGame)),
        )
        // TSK-123 / TSK-216 -- icônes !/? au-dessus des PNJ et fil d'Ariane 3D vers le donneur de quête
        .add_systems(
            Update,
            (
                send_questgiver_status_queries_system,
                render_quest_turnin_trail_system,
            )
                .run_if(in_state(AppState::InGame)),
        )
        // TSK-149 / TSK-199 -- minimap, touches et options visuelles
        .add_systems(
            Update,
            (
                minimap_toggle_system,
                apply_foliage_wind_material,
                flicker_light_system,
                apply_flame_material,
                keybindings_toggle_system,
                visual_options_toggle_system,
            )
                .run_if(in_state(AppState::InGame)),
        )
        // TSK-156 -- nameplates (vie/ressource/niveau)
        .add_systems(
            Update,
            nameplate_toggle_system.run_if(in_state(AppState::InGame)),
        )
        // TSK-319 (portage Quest3Debug, ex-TSK-010/DEC-013/DEC-014) : culling
        // indoor/outdoor des groupes WMO (containment AABB + hystérésis).
        .add_systems(
            Update,
            wmo_loader::wmo_indoor_culling_system.run_if(in_state(AppState::InGame)),
        )
        // TSK-157 / TSK-191 -- fiche personnage et badge joueur façon WoW
        .add_systems(
            Update,
            (
                player_sheet_toggle_system
                    .run_if(in_state(AppState::InGame))
                    .run_if(gui_host::famille_native(gui_host::UiFamily::Character)),
                // En mode Lua le raccourci doit passer par `ToggleCharacter`,
                // sinon la touche devient inerte des que le natif cede la place.
                gui_host::lua_character_toggle_system
                    .run_if(in_state(AppState::InGame))
                    .run_if(not(gui_host::famille_native(gui_host::UiFamily::Character))),
            ),
        )
        // TSK-170 -- inventaire / sac à dos
        .add_systems(
            Update,
            // TSK-1301 : en Cata, la touche des sacs suit `ToggleAllBags` (`hud_cata::basculer_les_sacs_system`) ; la bascule
            // native rappelait `OpenBackpack`, qui marque le sac « deja ouvert » et fait refuser sa fermeture.
            inventory_toggle_system.run_if(in_state(AppState::InGame)).run_if(not(hud_cata::cata_actif)),
        )
        // TSK-187 -- système et interface de fouille / butin (Loot UI)
        .add_systems(
            Update,
            (apply_loot_events_system, apply_remote_death_pose_system, crate::net_entities::detruire_apres_mort_system, settings::purger_vitesses_des_unites_system)
                .run_if(in_state(AppState::InGame)),
        )
        // TSK-155 -- panneau des quêtes en cours
        .add_systems(
            Update,
            quest_tracker_toggle_system.run_if(in_state(AppState::InGame)),
        )
        // TSK-104 -- journal de combat + TSK-082 (suite) résolution de noms
        .add_systems(
            Update,
            (combat_log_toggle_system, send_name_queries_system)
                .run_if(in_state(AppState::InGame)),
        )
        // TSK-162 / TSK-201 -- ciblage, combat et sortie automatique de posture
        .add_systems(
            Update,
            (
                mouse_target_picking_system,
                select_self_on_player_frame_click_system,
                target_nearest_enemy_system,
                engage_combat_system,
                crate::combat_target::face_target_on_attack_system,
                auto_combat_exit_system,
                update_selection_halo_system,
                crate::combat_target::effacer_cible_disparue_system,
                apply_graphic_filter_system,
                resurrect_system,
                resurrect::proposer_la_resurrection_system,
                logout_to_char_select_system,
            )
                .run_if(in_state(AppState::InGame)),
        )
        // TSK-180 / TSK-194 / TSK-210 -- Sorts et combat
        .add_systems(
            Update,
            spell_input_system.run_if(in_state(AppState::InGame)),
        )
        // TSK-252 / TSK-271 / TSK-347 / TSK-404 -- Équipement, Sheath/Unsheath, Skin Compositing, FX de combat, projectiles et ruée
        .add_systems(
            Update,
            (
                toggle_sheath_system,
                avatar_equipment_attachment_system,
                char_composite::avatar_composite_skin_system,
                update_blob_shadows_system,
                quest3d_vfx::update_spell_projectiles_system,
                quest3d_vfx::update_spell_impacts_system,
                particle_vfx::update_lightning_arcs_system,
                update_spell_rush_system,
            )
                .run_if(in_state(AppState::InGame)),
        )
        // TSK-204 -- Arbre de talents et spécialisations
        .add_systems(
            Update,
            (
                talents_ui::talents_toggle_system
                    .run_if(in_state(AppState::InGame))
                    .run_if(gui_host::famille_native(gui_host::UiFamily::Talents)),
                // En mode Lua la touche doit passer par `ToggleTalentFrame` :
                // c'est le FrameXML qui decide d'ouvrir, pas nous.
                gui_host::lua_talent_toggle_system
                    .run_if(in_state(AppState::InGame))
                    .run_if(not(gui_host::famille_native(gui_host::UiFamily::Talents))),
                // TSK-674 : les panneaux du client sans touche d'usine. Pas de
                // garde `lua_*_active` : chaque ligne de la table s'assure
                // elle-meme que la fonction du FrameXML existe, et elle
                // n'existe que si la famille est montee en Lua.
                gui_host::lua_panel_toggle_system.run_if(in_state(AppState::InGame)),
                gui_host::lua_chat_open_system.run_if(in_state(AppState::InGame)),
                gui_host::reexporter_les_familles_system.run_if(in_state(AppState::InGame)).run_if(not(hud_cata::cata_actif)),
                hud_cata::suivre_la_page_de_forme_system.run_if(in_state(AppState::InGame)).run_if(hud_cata::cata_actif),
                hud_cata::publier_les_monnaies_system.run_if(in_state(AppState::InGame)).run_if(hud_cata::cata_actif),
                hud_cata::reexporter_le_hud_cata_system.run_if(in_state(AppState::InGame)).run_if(hud_cata::cata_actif),
                hud_cata::basculer_les_sacs_system.run_if(in_state(AppState::InGame)).run_if(hud_cata::cata_actif),
                familles_reseau::sync_familles_reseau_system.run_if(in_state(AppState::InGame)),
                grimoire::sync_lua_grimoire_system.run_if(in_state(AppState::InGame)),
                grimoire::monter_les_rangs_sur_les_barres_system.run_if(in_state(AppState::InGame)),
                social::sync_social_system.run_if(in_state(AppState::InGame)),
                declencheurs::declencheurs_system.run_if(in_state(AppState::InGame)),
                guilde::guilde_system.run_if(in_state(AppState::InGame)),
                declencheurs::instance_courante_system.run_if(in_state(AppState::InGame)),
                journal_de_combat::sync_lua_combat_log_system.run_if(in_state(AppState::InGame)),
                journal_de_combat::suivre_le_nom_du_joueur_system.run_if(in_state(AppState::InGame)),
            ),
        )
        // TSK-273 / TSK-275 / TSK-276 / TSK-280 -- Mécaniques de sorts, Camouflage, Visée au Sol & Téléportations
        .add_systems(
            Update,
            (
                spell_mechanics::camouflage_par_auras_system.before(spell_mechanics::update_stealth_visuals_system),
                spell_mechanics::update_stealth_visuals_system,
                spell_mechanics::ground_targeting_system,
                quest3d_vfx::update_ground_aoe_system,
                spell_mechanics::update_player_casting_system,
                spell_mechanics::update_mage_portals_system,
                spell_mechanics::update_spell_cooldowns_system,
                spell_mechanics::spawn_and_update_totems_system,
            )
                .run_if(in_state(AppState::InGame)),
        )
        .add_systems(
            Update,
            spell_mechanics::sync_channel_linked_vfx_system.run_if(in_state(AppState::InGame)),
        )
        // TSK-274 -- Système de familier du chasseur
        .add_systems(
            Update,
            pet_ui::pet_input_system.run_if(in_state(AppState::InGame)),
        )
        // TSK-277 / TSK-278 / TSK-279 / TSK-281 / TSK-282 -- Métamorphoses, montures, CC, ombres CSM et particules VFX
        .add_systems(
            Update,
            (
                spell_mechanics::stance_input_system,
                spell_mechanics::update_mount_visual_system,
                spell_mechanics::update_crowd_control_system,
                shadows::update_directional_shadows_system,
                particle_vfx::update_particle_emitters_system,
                particle_vfx::update_particles_system,
                particle_vfx::update_weather_particles_system,
                volumetric::update_volumetric_lighting_system,
                volumetric::volume_de_brouillard_system,
                volumetric::nuages_system,
                volumetric::garde_fou_de_cadence_system,
                volumetric::lumieres_volumetriques_system,
                water::parametres_de_l_eau_system,
            )
                .run_if(in_state(AppState::InGame)),
        )
        // TSK-236 -- Système d'Auras & Buffs/Débuffs Visuels Permanents
        .add_systems(
            Update,
            (
                auras::auras_toggle_system,
                auras::player_auras_tick_system,
                auras::aura_vfx_lifecycle_system,
            )
                .run_if(in_state(AppState::InGame)),
        )
        // TSK-289 -- Système Audio & Effets Sonores WotLK
        .add_systems(
            Update,
            (
                footsteps::pas_du_joueur_system,
                footsteps::pas_des_autres_system,
                footsteps::pas_de_monture_system,
                footsteps::plongeon_du_joueur_system, // TSK-732
                sound_system::pont_cvars_son_system,
                ground_clutter::pont_cvars_fouillis_system,
                ground_clutter::portee_du_fouillis_system,
                placements::portee_des_doodads_system,
                placements::colliders_de_proximite_system,
                placements::diag_des_lots_de_rendu_system,
                placements::diag_des_transformes_system,
                placements::diag_recensement_des_maillages_system,
                sound_system::forward_spell_impact_arrival_to_sound_system,
                sound_system::sound_event_listener_system,
                sound_system::fondu_des_voix_system,
            )
                .run_if(in_state(AppState::InGame)),
        )
        // TSK-700 : CVars des panneaux d'options reliees au moteur.
        .add_systems(
            Update,
            (cvars_moteur::pont_cvars_moteur_system, cvars_moteur::densite_des_particules_system, cvars_moteur::fin_d_absence_system)
                .run_if(in_state(AppState::InGame)),
        )
        // TSK-304 / TSK-314 -- Musique d'ambiance
        .add_systems(
            Update,
            zone_music::track_zone_music_system.run_if(in_state(AppState::InGame)),
        )
        // TSK-984 lot A : ambiances de zone, emetteurs du monde, CVars d'ambiance.
        .add_systems(
            Update,
            (
                ambiance_sonore::pont_cvars_ambiance_system,
                ambiance_sonore::ambiance_de_zone_system,
                ambiance_sonore::emetteurs_du_monde_system,
                sons_des_doodads::attacher_les_sons_des_doodads_system,
                sons_des_doodads::sons_des_doodads_system,
                // TSK-989
                gameobjects_animes::appliquer_les_etats_recus_system,
                gameobjects_animes::attacher_les_lecteurs_system,
                gameobjects_animes::jouer_les_etats_system,
                gameobjects_animes::evenements_de_gameobject_system,
                gameobjects_animes::remplacer_les_batiments_system,
                // TSK-480 : avant le dechargement des tuiles, qui emporte la racine du decor ; apres lui, les
                // insertions visaient une entite detruite et les os du squelette restaient sans parent.
                decors_animes::animer_les_decors_system.before(stream_tiles_system),
                decors_animes::attacher_les_lecteurs_des_decors_system,
                decors_animes::cadencer_les_decors_system,
                // TSK-1094
                effets_animes::animer_les_effets_de_sort_system,
                effets_animes::attacher_les_lecteurs_des_effets_system,
                effets_animes::effacer_les_effets_finis_system,
                effets_animes::animer_les_opacites_system,
                // TSK-990
                sessions::ouvrir_la_session_secondaire_system,
                // TSK-991 etape 4 ter : les sorties d'une carte quittee par la session 2 (en tete de la file
                // commune) sont appliquees avant que la carte 2 ne recree ses objets (`carte_2.rs`).
                sessions::session_secondaire_system.before(apply_object_updates_system),
                sessions::etiqueter_les_avatars_secondaires_system,
            )
                .run_if(in_state(AppState::InGame)),
        )
        // TSK-991 : ecran partage a deux joueurs (systemes dans `EcranPartagePlugin`).
        .add_plugins(ecran_partage::EcranPartagePlugin)
        // TSK-421 -- Musique d'ambiance sur l'écran de sélection de personnage
        // (zone du personnage sélectionné, avant `InWorld`).
        .add_systems(Update, zone_music::track_char_select_music_system)
        .add_systems(Update, music::music_playback_system)
        // TSK-422 -- Système d'apnée et dégâts de noyade
        .add_systems(
            Update,
            water::player_breath_system.run_if(in_state(AppState::InGame)),
        )
        // Drainé même hors `InGame` -- l'écran de connexion (`MainMenu`)
        // affiche déjà le statut monde (bouton "Rejoindre" dans
        // `connection.rs`) avant même qu'une partie soit démarrée.
        .add_systems(Update, (world_events_system, toggle_cursor_capture_system))
        // TSK-607 : une coupure du socket pendant le chargement ou en jeu ramene a l'avant-jeu.
        .add_systems(Update, net_movement::revenir_au_menu_apres_coupure_system.after(world_events_system).run_if(monde_se_monte))
        // TSK-320 (DEC-015) : mode `Dual` -- ces systèmes sont des no-op
        // tant qu'aucune entité `CameraMpq`/`RenderLayers` non-défaut
        // n'existe (modes Bake/Mpq/Auto, comportement inchangé).
        .add_systems(
            Update,
            (
                split_screen::update_split_viewports_system,
                split_screen::propagate_render_layers_system,
            ),
        )
        .add_systems(PostUpdate, split_screen::sync_secondary_camera_transform_system)
        // TSK-1036 : main qui tient un objet = doigts fermes, apres l'animation et avant la propagation.
        .add_systems(
            PostUpdate,
            m2_anim_loader::fermer_les_mains_system
                .after(bevy::app::AnimationSystems)
                .before(bevy::transform::TransformSystems::Propagate),
        )
        .add_systems(
            Update,
            (
                render_questgiver_status_system,
                nameplate_ui_system,
                nameplates::plaques_lua_system,
                quest3d_vfx::fct::floating_combat_text_ui_system,
                spell_mechanics::portal_interaction_system,
                chat_ui::render_chat_bubbles_system,
                debug_cameras_system,
            )
                .run_if(in_state(AppState::InGame)),
        );

    // TSK-313 : en mode `mpq` forcé, les caches modèles monde (WMO/M2, dont
    // dépend le chargement natif des tuiles ADT) sont remontés sur le MpqSet
    // FILTRÉ (`backup-*.MPQ` exclues, recommandation annexe TSK-311). Le
    // logger tracing est déjà installé à ce stade (DefaultPlugins construits
    // dans la chaîne ci-dessus) : les logs de montage/DBC restent visibles.
    if let Some(ref mpq_set) = world_mpq_set {
        app.world_mut()
            .insert_resource(wmo_loader::WmoModelCache::with_mpq_set(mpq_set.clone()));
    }
    // TSK-1029 : personnages, creatures et objets de jeu viennent toujours des M2 du client, quel que soit
    // le mode du monde (`bake`/`auto`/`cdn` y compris) : plus de repli `.glb`.
    if let Some(mpq_set) = world_mpq_set.as_ref().or(gui_mpq_set.as_ref()) {
        app.world_mut()
            .insert_resource(m2_loader::M2ModelCache::with_mpq_set(mpq_set.clone()));
    }

    // TSK-1436 : sur un Steam Deck, 40 i/s des l'avant-jeu (le preregleur complet vient a l'amorce des
    // options), sauf cadence enregistree par le joueur.
    if let Some(modele) = steamdeck::modele() {
        info!("[steamdeck] Steam Deck detecte ({modele:?})");
        let enregistrees = quest3d_features::charger(quest3d_features::chemin_des_cvars().as_deref());
        if let Some(fps) = steamdeck::cadence_de_depart(true, &enregistrees) {
            app.world_mut().resource_mut::<cadence::Cadence>().max_fps = fps;
        }
    }
    // TSK-1060 : `--solo` (ou `--graphismes classique`) joue avec le preregleur graphique classique.
    if prereglage_classique::classique_demande(&crate::arguments::args().skip(1).collect::<Vec<_>>()) {
        app.insert_resource(prereglage_classique::ClassiquePourLaSession);
    }
    // TSK-1050 : `--solo` heberge le monde ; l'avant-jeu vise ses ports avec son compte.
    // TSK-1050 C02b : capture de l'avant-jeu (sans effet sans QUEST3D_CAPTURE_AVANT_JEU).
    app.add_systems(Update, solo::capture_avant_jeu_system.run_if(in_state(AppState::MainMenu)));
    if let Some(options) = solo::lire_les_options(&crate::arguments::args().skip(1).collect::<Vec<_>>()) {
        match solo::demarrer(&options) {
            Ok(partie) => {
                eprintln!("[quest3d] partie solo : monde {} sur le port {}, {} bot(s)", options.zone, partie.port_auth, options.bots);
                let params = ConnectionParams {
                    host: "127.0.0.1".into(),
                    port: partie.port_auth.to_string(),
                    username: solo::COMPTE.0.into(),
                    protocole: connection::PROTOCOLE_3_3_5.into(),
                    ..Default::default()
                };
                app.insert_resource(params);
                app.insert_resource(partie);
                app.add_systems(Update, solo::capture_en_jeu_system.run_if(in_state(AppState::InGame)));
            }
            Err(e) => {
                eprintln!("[quest3d] partie solo impossible : {e}");
                std::process::exit(2);
            }
        }
    }

    // Le harnais signale ses echecs par `AppExit::from_code(1)` ; sans cette
    // propagation, le processus rendait 0 meme apres un « ÉCHEC », et un
    // script ne pouvait pas distinguer un run rate d'un run conforme.
    // TSK-1061 : bornes du monde de rendu (fil de rendu en parallele).
    if let Some(rendu) = app.get_sub_app_mut(bevy::render::RenderApp) {
        use bevy::render::RenderSystems;
        rendu.add_systems(bevy::render::Render, (|| profil_systemes::borne(profil_systemes::Borne::RenduDebut)).in_set(RenderSystems::ExtractCommands));
        rendu.add_systems(bevy::render::Render, (|| profil_systemes::borne(profil_systemes::Borne::RenduApresClassement)).in_set(RenderSystems::PhaseSort));
        // TSK-1133 : decoupe de actifs_vues_files.
        rendu.add_systems(bevy::render::Render, (|| profil_systemes::borne(profil_systemes::Borne::RenduAvantVues)).in_set(RenderSystems::CreateViews));
        rendu.add_systems(bevy::render::Render, (|| profil_systemes::borne(profil_systemes::Borne::RenduAvantSpecialisation)).in_set(RenderSystems::Specialize));
        rendu.add_systems(bevy::render::Render, (|| profil_systemes::borne(profil_systemes::Borne::RenduAvantFiles)).in_set(RenderSystems::Queue));
        // TSK-1440 : la borne est posee juste avant `PrepareBindGroups` (et non dans l'ensemble, ou elle
        // pouvait partir apres certains de ses systemes).
        rendu.add_systems(
            bevy::render::Render,
            (|| profil_systemes::borne(profil_systemes::Borne::RenduApresPreparation))
                .in_set(RenderSystems::Prepare)
                .after(RenderSystems::PrepareResourcesFlush)
                .before(RenderSystems::PrepareBindGroups),
        );
        rendu.add_systems(bevy::render::Render, (|| profil_systemes::borne(profil_systemes::Borne::RenduFin)).in_set(RenderSystems::Cleanup));
        // TSK-991 (2026-12-04) : `rendu:dessin` decoupe (encodage des vues, soumission, presentation) et
        // encodage de chaque vue 3D (camera 1, camera 2 du joueur 2).
        use bevy::render::renderer::{RenderGraph, RenderGraphSystems};
        rendu.add_systems(
            RenderGraph,
            (
                (|| profil_systemes::borne(profil_systemes::Borne::RenduGrapheDebut)).in_set(RenderGraphSystems::Begin),
                (|| profil_systemes::borne(profil_systemes::Borne::RenduGrapheEncode)).after(RenderGraphSystems::Render).before(RenderGraphSystems::Submit),
                (|| profil_systemes::borne(profil_systemes::Borne::RenduGrapheSoumis)).in_set(RenderGraphSystems::Finish),
            ),
        );
        rendu.add_systems(
            bevy::render::Render,
            profil_systemes::compter_les_appels_par_vue_system.after(RenderSystems::PhaseSort).in_set(RenderSystems::PrepareResources),
        );
        // TSK-1440 : decoupe de `rendu:dessin:groupes_et_pipelines`, objets GPU crees par image.
        profil_rendu::installer(rendu);
        use bevy::core_pipeline::{Core3d, Core3dSystems};
        rendu.add_systems(
            Core3d,
            (
                (|| profil_systemes::debut_de_vue_3d()).before(Core3dSystems::Prepass),
                (|vue: Option<Res<bevy::render::renderer::CurrentView>>, cameras: Query<&bevy::render::camera::ExtractedCamera>| {
                    let ordre = vue.and_then(|v| cameras.get(v.0).ok().map(|c| c.order)).unwrap_or(isize::MIN);
                    profil_systemes::fin_de_vue_3d(ordre);
                })
                .after(Core3dSystems::PostProcess)
                .after(bevy::core_pipeline::upscaling::upscaling),
            ),
        );
    }
    // TSK-1002 : doigt comme souris et clavier Android.
    #[cfg(target_os = "android")]
    app.add_plugins(tactile::TactilePlugin);
    // TSK-1157 : interface du mode survie (archetypes, partie, cartes, objets, bilan).
    app.add_plugins(survie_ui::SurviePlugin);
    // TSK-1439 : vue du dessus facon Diablo (par defaut en survie, F6 en jeu libre).
    app.add_plugins(vue_dessus::VueDessusPlugin);
    // TSK-1430 : pas d'effet de particules sur le GPU sous Android (voir `effets_gpu_retires`).
    if effets_gpu_retires() {
        info!("[effets] particules GPU (hanabi) retirees a leur creation (QUEST3D_SANS_EFFETS_GPU=0 pour les garder)");
        app.add_observer(retirer_l_effet_gpu);
    }
    // TSK-1153 : reglage des personnages HD recopie pour le chargeur de modeles.
    app.add_systems(Startup, personnages_hd::reglage_enregistre_system);
    app.add_systems(First, personnages_hd::suivre_le_reglage_system);
    // TSK-1165 : QUEST3D_AMBIGUITES / QUEST3D_ORDRE_ALEATOIRE.
    ordre_des_systemes::configurer(&mut app);
    // TSK-1202 : dans le navigateur, une erreur de validation WebGPU (un pipeline refuse) est journalisee et
    // le rendu continue, au lieu de fermer le jeu : le reste de l'image s'affiche et toutes les erreurs sont
    // visibles dans la console. Memoire epuisee et erreurs internes ferment toujours.
    #[cfg(target_arch = "wasm32")]
    app.insert_resource(bevy::render::error_handler::RenderErrorHandler(|erreur, monde, _| {
        use bevy::render::error_handler::{ErrorType, RenderErrorPolicy};
        if matches!(erreur.ty, ErrorType::Validation) {
            return RenderErrorPolicy::Ignore;
        }
        bevy::log::error!("Quitting the application due to {:?} RenderError", erreur.ty);
        monde.write_message(AppExit::error());
        RenderErrorPolicy::StopRendering
    }));
    if qa_options.0 {
        app.insert_resource(qa::ServiceQa::nouveau(qa_options.1.as_deref()))
            .add_plugins(qa::QaPlugin);
    }
    if let AppExit::Error(code) = app.run() {
        std::process::exit(code.get() as i32);
    }
}

/// Options d'interface lues sur la ligne de commande (DEC-038).
#[derive(Debug, Default, PartialEq)]
struct OptionsUi {
    legacy: bool,
    profil: Option<String>,
    avertissements: Vec<String>,
    /// TSK-958 : `--replay <fichier>` rejoue un journal de paquets au lieu de se connecter.
    replay: Option<String>,
    /// TSK-985 : `--replay-info <fichier>` resume un journal et quitte.
    replay_info: Option<String>,
    /// TSK-980 : `--scenario-lua <fichier>` joue les scenarios Lua du fichier puis quitte.
    scenario_lua: Option<String>,
    /// TSK-1405 : services QA explicites, absents des lancements ordinaires.
    qa: bool,
    qa_manifest: Option<String>,
}

/// `--ui-legacy` (ou `QUEST3D_UI_LEGACY=1`) remet le natif ; `--ui-lua` est
/// accepte sans effet ; les options par famille retirees par DEC-038 et toute
/// autre `--ui-*` inconnue sont refusees plutot qu'ignorees.
fn lire_les_options_ui(args: &[String], env_legacy: Option<&str>, env_qa: Option<&str>, env_qa_manifest: Option<&str>) -> Result<OptionsUi, String> {
    let mut o = OptionsUi {
        legacy: env_legacy.is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true")),
        qa: env_qa.is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true")),
        qa_manifest: env_qa_manifest.map(str::to_string),
        ..Default::default()
    };
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--ui-legacy" => o.legacy = true,
            "--qa" => o.qa = true,
            "--no-qa" => o.qa = false,
            "--qa-manifest" => {
                i += 1;
                o.qa_manifest = Some(args.get(i).ok_or("--qa-manifest attend un fichier JSON")?.clone());
                o.qa = true;
            }
            _ if a.starts_with("--qa-manifest=") => {
                o.qa_manifest = Some(a["--qa-manifest=".len()..].to_string());
                o.qa = true;
            }
            "--replay" => {
                i += 1;
                o.replay = Some(args.get(i).ok_or("--replay attend un fichier de paquets (.q3p)")?.clone());
            }
            "--replay-info" => {
                i += 1;
                o.replay_info = Some(args.get(i).ok_or("--replay-info attend un fichier de paquets (.q3p)")?.clone());
            }
            _ if a.starts_with("--replay-info=") => o.replay_info = Some(a["--replay-info=".len()..].to_string()),
            "--scenario-lua" => {
                i += 1;
                o.scenario_lua = Some(args.get(i).ok_or("--scenario-lua attend un fichier .lua")?.clone());
            }
            _ if a.starts_with("--scenario-lua=") => o.scenario_lua = Some(a["--scenario-lua=".len()..].to_string()),
            _ if a.starts_with("--replay=") => o.replay = Some(a["--replay=".len()..].to_string()),
            "--ui-lua" => o.avertissements.push("--ui-lua est deja le comportement par defaut (DEC-038)".into()),
            "--profile" => {
                i += 1;
                let v = args.get(i).ok_or("--profile attend un profil")?;
                if !gui_host::is_valid_profile(v) {
                    return Err(format!("profil inconnu : {v}"));
                }
                o.profil = Some(v.clone());
            }
            _ if a.starts_with("--profile=") => {
                let v = &a["--profile=".len()..];
                if !gui_host::is_valid_profile(v) {
                    return Err(format!("profil inconnu : {v}"));
                }
                o.profil = Some(v.to_string());
            }
            _ if a.starts_with("--bags-ui") || a.starts_with("--hud-ui") => {
                return Err(format!("{a} n'existe plus (DEC-038) : l'interface Lua est le defaut, --ui-legacy remet l'ancienne"));
            }
            _ if a.starts_with("--ui-") => return Err(format!("option d'interface inconnue : {a}")),
            _ => {}
        }
        i += 1;
    }
    if o.legacy && args.iter().any(|a| a == "--ui-lua") {
        o.avertissements.push("--ui-legacy l'emporte sur --ui-lua".into());
    }
    Ok(o)
}

#[cfg(test)]
mod tests_options_ui {
    use super::*;

    fn lire(args: &[&str], env: Option<&str>) -> Result<OptionsUi, String> {
        lire_les_options_ui(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>(), env, None, None)
    }

    /// TSK-1133 : sans changement de capture, les options du curseur ne sont plus marquees changees
    /// (bevy_winit refaisait la capture de la souris a chaque image).
    #[test]
    fn le_curseur_n_est_reecrit_qu_au_changement() {
        #[derive(Resource, Default)]
        struct Changes(u32);
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<KeyBindings>()
            .insert_resource(CursorCaptured(false))
            .init_resource::<Changes>()
            .add_systems(Update, (toggle_cursor_capture_system, |q: Query<(), Changed<bevy::window::CursorOptions>>, mut c: ResMut<Changes>| c.0 += q.iter().count() as u32).chain());
        app.world_mut().spawn(bevy::window::CursorOptions::default());
        for _ in 0..5 {
            app.update();
        }
        let premieres = app.world().resource::<Changes>().0;
        assert!(premieres <= 1, "{premieres} changements sur 5 images sans rien toucher");
        app.world_mut().resource_mut::<CursorCaptured>().0 = true;
        app.update();
        assert_eq!(app.world().resource::<Changes>().0, premieres + 1, "la capture change : une ecriture");
    }

    /// DEC-038 : Lua par defaut, legacy par option ou variable, options par
    /// famille refusees, `--ui-lua` tolere.
    #[test]
    fn options_d_interface() {
        let o = lire(&[], None).unwrap();
        assert!(!o.legacy && o.avertissements.is_empty());
        assert!(lire(&["--ui-legacy"], None).unwrap().legacy);
        assert!(lire(&[], Some("1")).unwrap().legacy);
        assert!(!lire(&[], Some("0")).unwrap().legacy);
        let o = lire(&["--ui-lua", "--ui-legacy"], None).unwrap();
        assert!(o.legacy && o.avertissements.len() == 2);
        assert_eq!(lire(&["--profile", "wotlk-hd"], None).unwrap().profil.as_deref(), Some("wotlk-hd"));
        assert!(lire(&["--bags-ui=native"], None).is_err());
        assert!(lire(&["--hud-ui", "lua"], None).is_err());
        assert!(lire(&["--ui-natif"], None).is_err());
        assert!(lire(&["--auto-login", "qatest:qatest"], None).is_ok(), "les autres options passent");
        assert!(!lire(&[], None).unwrap().qa);
        assert!(lire(&["--qa"], None).unwrap().qa);
        assert!(lire(&["--qa-manifest", "qa.json"], None).unwrap().qa);
        assert_eq!(
            lire_les_options_ui(&[], None, Some("1"), Some("studio.json"))
                .unwrap()
                .qa_manifest
                .as_deref(),
            Some("studio.json")
        );
    }

    #[test]
    fn toutes_les_familles_en_lua_par_defaut() {
        let mut r = gui_host::UiFamilyRegistry::default();
        assert_eq!(r.ligne_de_journal(), "ui: lua profil=wotlk-stock");
        assert!(r.is_lua(gui_host::UiFamily::Bags) && r.is_lua(gui_host::UiFamily::GameMenu));
        r.en_mode_legacy();
        assert_eq!(r.ligne_de_journal(), "ui: legacy");
        assert!(!r.is_lua(gui_host::UiFamily::Chat));
    }
}

/// TSK-542 / TSK-645 / TSK-616 / TSK-444 : le cadre Lua et le cadre natif d'une
/// famille portent le meme nom dans l'arene ; un seul proprietaire, choisi par le
/// registre. TSK-928 : la condition est `gui_host::famille_native(UiFamily)`.

#[derive(Component)]
struct FpsText;

#[cfg(test)]
#[test]
fn tsk1430_les_fonctions_gpu_retirees_se_lisent() {
    use bevy::render::settings::WgpuFeatures as F;
    let f = lire_fonctions_gpu("TEXTURE_BINDING_ARRAY, MULTI_DRAW_INDIRECT_COUNT, INCONNUE").unwrap();
    assert_eq!(f, F::TEXTURE_BINDING_ARRAY | F::MULTI_DRAW_INDIRECT_COUNT);
    let n = lire_fonctions_gpu("NATIF,!TEXTURE_BINDING_ARRAY").unwrap();
    assert!(n.contains(F::MULTI_DRAW_INDIRECT_COUNT) && !n.contains(F::TEXTURE_BINDING_ARRAY) && !n.contains(F::TEXTURE_COMPRESSION_BC));
}

/// TSK-1430 : les effets de particules simules par le GPU (`bevy_hanabi` : fumee des decors, sorts, projectiles)
/// bloquent l'Adreno 840 plus de 3 s puis le perdent (`DeviceLost`), des la premiere fumee de maison en foret
/// d'Elwynn. Sous Android ils sont retires a leur creation ; `QUEST3D_SANS_EFFETS_GPU=0` les garde, `=1` les retire
/// ailleurs aussi.
fn effets_gpu_retires() -> bool {
    match quest3d_plateforme::env::var("QUEST3D_SANS_EFFETS_GPU").ok().as_deref() {
        Some("0") => false,
        Some("1") => true,
        _ => cfg!(target_os = "android"),
    }
}

/// Observateur : l'effet est retire au moment meme de son ajout, avant qu'hanabi ne le compile (un systeme
/// d'`Update` arrivait une image trop tard).
fn retirer_l_effet_gpu(ev: On<Add<bevy_hanabi::ParticleEffect>>, mut commands: Commands) {
    commands.entity(ev.event().entity).remove::<bevy_hanabi::ParticleEffect>();
}

fn update_fps_text(diagnostics: Res<DiagnosticsStore>, mut query: Query<&mut Text, With<FpsText>>) {
    let Some(mut text) = query.iter_mut().next() else {
        return;
    };
    let fps = diagnostics
        .get(&FrameTimeDiagnosticsPlugin::FPS)
        .and_then(|d| d.smoothed())
        .unwrap_or(0.0);
    text.0 = format!("{fps:.0} FPS");
}

#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
fn toggle_camera_mode(
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<KeyBindings>,
    mut mode: ResMut<CameraMode>,
    spatial_query: SpatialQuery,
    mut cam_query: Query<(&mut Transform, &mut FollowCamera, &mut OrbitCamera, &mut FpsCamera), (With<Camera3d>, Without<Avatar>, With<split_screen::PrimaryCamera>)>,
    mut avatar_query: Query<&mut Transform, (With<Avatar>, Without<Camera3d>)>,
) {
    if action_just_pressed(&bindings, &keys, Action::CycleCameraMode) {
        let next = match *mode {
            CameraMode::Orbit => CameraMode::Fps,
            CameraMode::Fps => CameraMode::Follow,
            CameraMode::Follow => CameraMode::Orbit,
            CameraMode::Cinema => CameraMode::Follow,
        };
        let Ok((mut cam_transform, mut follow, mut orbit, mut fps)) = cam_query.single_mut() else {
            return;
        };
        let avatar = avatar_query.single().ok().map(|t| t.translation);

        // TSK-1125 : en jeu, Orbit tourne autour de l'avatar (elle visait l'origine du monde, a 200 m),
        // et FPS part des yeux de l'avatar (il partait de la camera Orbit, et ce saut partait au
        // serveur, `net_movement` envoyant la position de la camera FPS).
        if next == CameraMode::Orbit {
            if let Some(a) = avatar {
                *orbit = camera_orbit::orbite_autour_de(a, follow.yaw);
            }
        } else if next == CameraMode::Fps {
            if let Some(a) = avatar {
                cam_transform.translation = a + Vec3::Y * (EYE_HEIGHT - AVATAR_HALF_HEIGHT);
                fps.yaw = orbit.yaw;
                fps.pitch = 0.0;
                cam_transform.rotation = Quat::from_rotation_y(fps.yaw);
            } else {
                let hits = spatial_query.ray_hits(
                    cam_transform.translation,
                    Dir3::NEG_Y,
                    f32::MAX,
                    10,
                    true,
                    &SpatialQueryFilter::default(),
                );
                if let Some(hit) = hits.iter().filter(|h| h.normal.y >= 0.342).max_by(|a, b| a.distance.total_cmp(&b.distance)) {
                    cam_transform.translation.y = cam_transform.translation.y - hit.distance + EYE_HEIGHT;
                }
            }
        } else if next == CameraMode::Follow {
            let forward = cam_transform.forward();
            follow.yaw = (-forward.x).atan2(-forward.z);
            if let Ok(mut avatar_transform) = avatar_query.single_mut() {
                avatar_transform.translation = cam_transform.translation;
                let hits = spatial_query.ray_hits(
                    avatar_transform.translation,
                    Dir3::NEG_Y,
                    f32::MAX,
                    10,
                    true,
                    &SpatialQueryFilter::default(),
                );
                if let Some(hit) = hits.iter().filter(|h| h.normal.y >= 0.342).max_by(|a, b| a.distance.total_cmp(&b.distance)) {
                    avatar_transform.translation.y = avatar_transform.translation.y - hit.distance + AVATAR_HALF_HEIGHT;
                }
            }
        }

        *mode = next;
        info!("camera mode -> {:?}", next);
    }
}

/// Reopens the launch menu as an overlay on top of the running game, so a
/// new continent/point can be picked without quitting — Escape closes it
/// again (the menu button itself also closes it once a teleport is sent).
fn toggle_menu_system(
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<KeyBindings>,
    mut menu_open: ResMut<MenuOpen>,
    registre: Option<Res<gui_host::UiFamilyRegistry>>,
    lua_runtime: Option<Res<gui_bridge::LuaRuntime>>,
) {
    // TSK-616 : en mode Lua, Echap suit le client -- `ToggleGameMenu` ferme
    // d'abord la fenetre ouverte, puis montre le menu de jeu. Le menu de
    // teleportation reste joignable par sa propre action.
    let menu_lua = registre.as_ref().is_some_and(|r| r.is_lua(gui_host::UiFamily::GameMenu));
    if action_just_pressed(&bindings, &keys, Action::ToggleMenu) {
        if menu_lua {
            if let Some(engine) = lua_runtime.as_ref().and_then(|r| r.0.read().ok()) {
                if let Err(e) = engine.lua.load("if ToggleGameMenu then ToggleGameMenu() end").exec() {
                    warn!("[menu] ToggleGameMenu en echec : {e}");
                }
            }
        } else {
            menu_open.0 = !menu_open.0;
        }
    }
    if action_just_pressed(&bindings, &keys, Action::ToggleTeleportMenu) {
        menu_open.0 = !menu_open.0;
    }
}

/// TSK-119 -- souris capturée (verrouillée + invisible, pour le
/// mouse-look FPS) ou relâchée (visible + libre, pour cliquer dans une
/// fenêtre egui) selon la touche `$`. Capturée par défaut, comme le
/// comportement d'origine avant ce ticket.
#[derive(Resource, Default)]
pub struct CursorCaptured(pub bool);

fn toggle_cursor_capture_system(
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<KeyBindings>,
    mut captured: ResMut<CursorCaptured>,
    mut cursor_options: Query<&mut bevy::window::CursorOptions>,
) {
    // Touche par défaut `BracketRight` (`KeyCode` = position physique,
    // disposition US -- sur un clavier AZERTY c'est la touche qui tape
    // `$`), réassignable via `KeyBindings` (TSK-154).
    if action_just_pressed(&bindings, &keys, Action::ToggleCursorCapture) {
        captured.0 = !captured.0;
    }
    let Ok(mut cursor) = cursor_options.single_mut() else {
        return;
    };
    // TSK-1133 : n'ecrire que ce qui change. Une ecriture a chaque image marquait CursorOptions
    // change, et bevy_winit rappelait `attempt_grab` a chaque image (0,4 ms, mesure Tracy).
    let voulu = cible_du_curseur(captured.0);
    if (cursor.grab_mode, cursor.visible) != voulu {
        (cursor.grab_mode, cursor.visible) = voulu;
    }
}

/// Mode de capture et visibilite du curseur voulus selon la capture.
fn cible_du_curseur(capture: bool) -> (bevy::window::CursorGrabMode, bool) {
    if capture {
        (bevy::window::CursorGrabMode::Locked, false)
    } else {
        (bevy::window::CursorGrabMode::None, true)
    }
}


/// TSK-736 : le monde se monte pendant `Loading` et continue en `InGame`.
fn monde_se_monte(state: Res<State<AppState>>) -> bool {
    matches!(state.get(), AppState::Loading | AppState::InGame)
}

/// TSK-178 -- Nettoyage systématique de la scène monde lors de la sortie de AppState::InGame
#[derive(bevy::ecs::system::SystemParam)]
struct UIWindowsCleanup<'w> {
    pub gossip_win: ResMut<'w, GossipWindow>,
    pub loot_win: ResMut<'w, LootWindowState>,
    pub spellbook: ResMut<'w, Spellbook>,
    pub trainer_win: ResMut<'w, TrainerWindowState>,
    pub equip_state: ResMut<'w, AvatarEquipmentState>,
    pub visual_options: ResMut<'w, VisualOptionsOpen>,
    pub professions_win: ResMut<'w, professions_ui::ProfessionsWindowState>,
    pub talents_win: ResMut<'w, talents_ui::TalentsWindowState>,
    pub stealth: ResMut<'w, spell_mechanics::LocalPlayerStealth>,
    pub ground_targeting: ResMut<'w, spell_mechanics::GroundTargetingState>,
    pub player_casting: ResMut<'w, spell_mechanics::PlayerCastingState>,
    pub pet: ResMut<'w, pet_ui::LocalPetState>,
    pub shapeshift: ResMut<'w, spell_mechanics::PlayerShapeshiftState>,
    pub mount: ResMut<'w, spell_mechanics::PlayerMountState>,
    pub cc: ResMut<'w, spell_mechanics::PlayerCrowdControlState>,
    pub cooldowns: ResMut<'w, spell_mechanics::SpellCooldowns>,
    pub totems: ResMut<'w, spell_mechanics::LocalTotemsState>,
    /// TSK-503 : index des VFX d'aura du joueur local -- les entités qu'il référence sont
    /// despawnées par `spell_vfx_q` dans `cleanup_in_game_system`, mais l'index lui-même doit
    /// être vidé pour ne pas garder de références obsolètes après un changement de carte.
    pub aura_vfx: ResMut<'w, auras::AuraVfxInstances>,
}

/// TSK-178 -- Nettoyage systématique de la scène monde lors de la sortie de AppState::InGame
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
fn cleanup_in_game_system(
    mut commands: Commands,
    mut streamed: ResMut<StreamedTiles>,
    mut water_volumes: ResMut<water::WaterVolumes>,
    mut spawn_queue: ResMut<PlacementSpawnQueue>,
    mut tracked: ResMut<TrackedEntities>,
    mut login_pos: ResMut<ServerLoginPos>,
    mut target: ResMut<CurrentTarget>,
    mut auto_attack: ResMut<AutoAttacking>,
    mut ui_clean: UIWindowsCleanup,
    mut mode: ResMut<CameraMode>,
) {
    info!("cleanup_in_game_system: nettoyage complet de la scène InGame");
    // TSK-920 : les types d'objets memorises par GUID appartiennent a la session qui se termine.
    quest3d_net::world::update_object::oublier_les_types_d_objets();
    *mode = CameraMode::Follow;
    streamed.despawn_all(&mut commands, &mut water_volumes);
    spawn_queue.clear();
    // TSK-1163 : une suppression en masse (Bevy 0.20 `despawn_all`) plutot qu'une commande par entite.
    // TSK-503 : les racines de VFX de sort ne sont pas des enfants Bevy de l'avatar ou des entites
    // suivies (rattachement par `FollowTarget`) : elles sont visees a part.
    commands.despawn_all::<Or<(
        With<quest3d_vfx::SpellVisualInstance>,
        With<quest3d_vfx::GroundAoeAreaFx>,
        With<net_entities::RemoteEntity>,
        With<Camera3d>,
        With<Avatar>,
        With<DirectionalLight>,
        With<sky::SkyDome>,
    )>>();
    // TSK-1132 : tout maillage 3D sans parent restant appartient au monde quitte (le decor du menu n'est cree
    // qu'apres, a l'entree du menu) : plus de 8 000 restaient en memoire apres une deconnexion.
    commands.despawn_all::<(With<Mesh3d>, Without<ChildOf>)>();
    ui_clean.aura_vfx.0.clear();
    // Les entites suivies sans `RemoteEntity` (modeles animes, objets de jeu) : par leur identifiant.
    for (_, entity) in tracked.0.drain() {
        if let Ok(mut cmd) = commands.get_entity(entity) {
            cmd.despawn();
        }
    }
    login_pos.applied = false;
    login_pos.pos = None;
    target.0 = None;
    auto_attack.0 = false;
    *ui_clean.gossip_win = GossipWindow::Closed;
    ui_clean.loot_win.current = None;
    ui_clean.spellbook.open = false;
    ui_clean.trainer_win.open = false;
    ui_clean.trainer_win.data = None;
    *ui_clean.equip_state = AvatarEquipmentState::default();
    ui_clean.visual_options.0 = false;
    ui_clean.professions_win.open = false;
    ui_clean.talents_win.open = false;
    *ui_clean.stealth = spell_mechanics::LocalPlayerStealth::default();
    *ui_clean.ground_targeting = spell_mechanics::GroundTargetingState::default();
    *ui_clean.player_casting = spell_mechanics::PlayerCastingState::default();
    *ui_clean.pet = pet_ui::LocalPetState::default();
    *ui_clean.shapeshift = spell_mechanics::PlayerShapeshiftState::default();
    *ui_clean.mount = spell_mechanics::PlayerMountState::default();
    *ui_clean.cc = spell_mechanics::PlayerCrowdControlState::default();
    *ui_clean.cooldowns = spell_mechanics::SpellCooldowns::default();
    *ui_clean.totems = spell_mechanics::LocalTotemsState::default();
}

/// TSK-165 -- touche de déconnexion (F12 par défaut) : ferme la session et
/// revient à l'écran de sélection de personnage. Le nettoyage de la scène
/// est assuré par `cleanup_in_game_system` sur `OnExit(AppState::InGame)`.
fn logout_to_char_select_system(
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<KeyBindings>,
    world_conn: Res<WorldConnection>,
    mut world_status: ResMut<WorldStatusRes>,
    mut captured: ResMut<CursorCaptured>,
    mut cursor_options: Query<&mut bevy::window::CursorOptions>,
    mut next_state: ResMut<NextState<AppState>>,
) {
    if !action_just_pressed(&bindings, &keys, Action::LogoutToCharSelect) {
        return;
    }
    info!("LogoutToCharSelect: déconnexion de la session monde et retour au menu");
    if let Ok(mut guard) = world_conn.handle.lock() {
        *guard = None;
    }
    world_status.0 = WorldStatus::Idle;
    captured.0 = false;
    if let Ok(mut cursor) = cursor_options.single_mut() {
        cursor.grab_mode = bevy::window::CursorGrabMode::None;
        cursor.visible = true;
    }
    next_state.set(AppState::MainMenu);
}

/// Handles a `TeleportEvent` sent by the reopened menu: resets the world
/// origin to the newly picked tile, despawns every currently streamed tile
/// (they're far from the new origin now) and resets the camera/avatar back
/// to scene origin — mirrors `setup`'s initial placement. `stream_tiles_system`
/// then streams the new area in on its next tick, same as on first launch.
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
fn teleport_system(
    mut events: MessageReader<TeleportEvent>,
    mut commands: Commands,
    spawn_config: Res<SpawnConfig>,
    mut origin: ResMut<WorldOrigin>,
    mut streamed: ResMut<StreamedTiles>,
    mut water_volumes: ResMut<water::WaterVolumes>,
    mut spawn_queue: ResMut<PlacementSpawnQueue>,
    mut mode: ResMut<CameraMode>,
    mut cam_query: Query<
        (&mut Transform, &mut OrbitCamera, &mut FpsCamera, &mut FollowCamera),
        (With<Camera3d>, Without<Avatar>, With<split_screen::PrimaryCamera>),
    >,
    mut avatar_query: Query<&mut Transform, (With<Avatar>, Without<Camera3d>)>,
    mut spawn_stab: ResMut<SpawnStabilization>,
) {
    if events.is_empty() {
        return;
    }
    events.clear();

    let (origin_x, origin_y) = coords::tile_center_world(spawn_config.tile_x, spawn_config.tile_y);
    origin.x = origin_x;
    origin.y = origin_y;

    streamed.despawn_all(&mut commands, &mut water_volumes);
    spawn_queue.clear();
    // TSK-111 : Passer directement en mode Follow (vue MMO 3e personne) au lieu de rester bloqué en Orbit à +2000m
    *mode = CameraMode::Follow;

    // Offsets the fine-grained spawn spot within the tile — see
    // `SpawnPoint::offset_x/offset_z` (e.g. an exact quest-giver position).
    let start = Vec3::new(spawn_config.offset_x, 0.0, spawn_config.offset_z);
    spawn_stab.trigger(start.y);
    if let Ok((mut transform, mut orbit, mut fps, mut follow)) = cam_query.single_mut() {
        *transform =
            Transform::from_translation(start + Vec3::new(0.0, 3.0, 6.0)).looking_at(start + Vec3::new(0.0, 1.5, 0.0), Vec3::Y);
        *orbit = OrbitCamera {
            target: start,
            ..default()
        };
        *fps = FpsCamera::default();
        *follow = FollowCamera::default();
    }

    if let Ok(mut avatar_transform) = avatar_query.single_mut() {
        avatar_transform.translation = start;
    }
}

/// Repositionne la scène sur la vraie position de login dès qu'elle est
/// connue (`ServerLoginPos`, TSK-108), à la place du point choisi dans le
/// menu (`SpawnConfig`) qui n'a aucun lien avec l'état réel du personnage
/// côté serveur -- sans ça, le premier `MSG_MOVE_HEARTBEAT` envoyé
/// "téléportait" le joueur vers un point arbitraire, empêchant le serveur
/// d'envoyer les créatures proches de la vraie position. Même structure
/// que `teleport_system` (tuile/origine recalculées, caméra+avatar remis
/// au point de départ), mais tuile dérivée de la position serveur plutôt
/// que de `SpawnConfig` -- suppose que le continent déjà chargé (choisi
/// dans le menu) est le bon, vrai pour les points de spawn par défaut
/// (ex. Shadowglen/Kalimdor) ; un vrai changement de continent au login
/// n'est pas géré ici.
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
fn sync_login_position_system(
    mut login_pos: ResMut<ServerLoginPos>,
    mut commands: Commands,
    mut origin: ResMut<WorldOrigin>,
    mut streamed: ResMut<StreamedTiles>,
    mut water_volumes: ResMut<water::WaterVolumes>,
    mut spawn_queue: ResMut<PlacementSpawnQueue>,
    mut cam_query: Query<
        (&mut Transform, &mut OrbitCamera, &mut FpsCamera, &mut FollowCamera),
        (With<Camera3d>, Without<Avatar>, With<split_screen::PrimaryCamera>),
    >,
    mut avatar_query: Query<&mut Transform, (With<Avatar>, Without<Camera3d>)>,
    mut spawn_stab: ResMut<SpawnStabilization>,
    mut mode: ResMut<CameraMode>,
) {
    if login_pos.applied {
        return;
    }
    let Some((x, y, z)) = login_pos.pos else {
        return;
    };
    login_pos.applied = true;
    *mode = CameraMode::Follow;

    let (tile_x, tile_y) = coords::world_to_tile(x, y);
    let (origin_x, origin_y) = coords::tile_center_world(tile_x, tile_y);
    origin.x = origin_x;
    origin.y = origin_y;

    streamed.despawn_all(&mut commands, &mut water_volumes);
    spawn_queue.clear();
    let start = coords::to_scene(x, y, z, origin_x, origin_y);
    spawn_stab.trigger(start.y);
    if let Ok((mut transform, mut orbit, mut fps, mut follow)) = cam_query.single_mut() {
        // TSK-238 : Positionnement direct à la hauteur exacte transmise par le serveur (Z_server + EYE_HEIGHT)
        // Ne JAMAIS projeter la caméra à +2000m dans le ciel car le raycast descendant
        // heurterait le sommet de la canopée des arbres géants (ex: Aldrassil à Teldrassil).
        *transform = Transform::from_translation(start + Vec3::new(0.0, EYE_HEIGHT, 0.0))
            .looking_to(Vec3::NEG_Z, Vec3::Y);
        *orbit = OrbitCamera { target: start, ..default() };
        *fps = FpsCamera::default();
        *follow = FollowCamera::default();
    }
    if let Ok(mut avatar_transform) = avatar_query.single_mut() {
        avatar_transform.translation = start;
        // TSK-760 : orientation fournie par SMSG_NEW_WORLD, même convention que
        // `net_entities.rs` (`from_rotation_y(orientation + M2_YAW_OFF)`).
        if let Some(orientation) = login_pos.orientation.take() {
            avatar_transform.rotation = Quat::from_rotation_y(orientation + camera_follow::M2_YAW_OFF);
        }
    }

    info!(
        "sync_login_position -- origine et avatar calés sur la vraie position serveur ({x:.1}, {y:.1}, {z:.1}) (tuile {tile_x},{tile_y})"
    );
}

/// TSK-399 : Marqueur pour la caméra active dans les menus (nécessaire à bevy_egui 0.42 / Bevy 0.19 pour afficher l'UI)
#[derive(Component)]
pub struct MainMenuCamera;

/// TSK-1031 : `--decor-avant-jeu`, `QUEST3D_DECOR_AVANT_JEU` ou `quest3dGlueDecor` ; une valeur
/// inconnue est signalee et le defaut (`origine`) s'applique.
fn decor_avant_jeu_au_lancement() -> decor_avant_jeu::DecorAvantJeu {
    let d = decor_avant_jeu::DecorAvantJeu::au_lancement().unwrap_or_else(|e| {
        eprintln!("[quest3d] {e}");
        decor_avant_jeu::DecorAvantJeu::Origine
    });
    println!("[quest3d] decor d'avant-jeu : {d:?}");
    d
}

fn setup_main_menu_camera(
    mut commands: Commands,
    camera_q: Query<Entity, With<MainMenuCamera>>,
) {
    if camera_q.is_empty() {
        commands.spawn((
            Camera3d::default(),
            Transform::from_xyz(0.0, 1.2, 3.8).looking_at(Vec3::new(0.0, 1.0, 0.0), Vec3::Y),
            MainMenuCamera,
        ));
    }
}

fn cleanup_main_menu_camera(
    mut commands: Commands,
    cam_q: Query<Entity, With<MainMenuCamera>>,
) {
    for e in cam_q.iter() {
        if let Ok(mut cmd) = commands.get_entity(e) {
            cmd.despawn();
        }
    }
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
fn setup(
    mut commands: Commands,
    mut animation_graphs: ResMut<Assets<AnimationGraph>>,
    spawn_config: Res<SpawnConfig>,
    appearance: Res<LocalPlayerAppearance>,
    mut login_pos: ResMut<ServerLoginPos>,
    mut m2_cache: Option<ResMut<crate::m2_loader::M2ModelCache>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut animation_clips: ResMut<Assets<AnimationClip>>,
    mut inverse_bindposes: ResMut<Assets<bevy::render::mesh::skinning::SkinnedMeshInverseBindposes>>,
    mut audio_state: ResMut<sound_system::AudioSystemState>,
    mut music_playlist: ResMut<music::MusicPlaylist>,
    data_sources: Res<world_source::WorldDataSources>,
    mut mode: ResMut<CameraMode>,
) {
    // Mode Follow par défaut dès l'entrée dans le monde
    *mode = CameraMode::Follow;
    // TSK-313 : rappel du mode de source de données monde dans le log
    // (tee'd vers smsg.log, contrairement au println! de main()).
    info!(
        "source de données monde : {} ({}) -- choix global pour la session",
        data_sources.mode.as_str(),
        data_sources.origin
    );
    let world_mpq_set = m2_cache.as_ref().and_then(|c| c.mpq_set.clone());
    if let Some(ref mpq) = world_mpq_set {
        if let Some(dbc_bytes) = mpq.read(r"DBFilesClient\SoundEntries.dbc") {
            audio_state.load_from_mpq(&dbc_bytes);
            // TSK-1411 : entrees de patch-4 sans fichier -> table d'origine (son seulement).
            audio_state.completer_par_l_origine(mpq);
        }
        // TSK-730 : sons des sorts d'après SpellVisual et ses kits.
        match (mpq.read(r"DBFilesClient\SpellVisual.dbc"), mpq.read(r"DBFilesClient\SpellVisualKit.dbc")) {
            (Some(v), Some(k)) => match spell_sounds::SonsDesSorts::depuis_dbc(&v, &k) {
                Some(t) => commands.insert_resource(t),
                None => warn!("[sons] SpellVisual/SpellVisualKit illisibles : sorts silencieux"),
            },
            _ => warn!("[sons] SpellVisual/SpellVisualKit absents : sorts silencieux"),
        }
        // TSK-942 : textes des emotes (`/wave`, `/dance`...) recus du serveur.
        commands.insert_resource(ambiance_serveur::TextesDEmotes::load(mpq));
        // TSK-950 : canaux du serveur (General, Commerce...).
        canaux_du_serveur::installer(mpq);
        // TSK-953 : titres.
        titres::installer(mpq);
        // TSK-955 : gemmes et barbier.
        gemmes::installer(mpq);
        // TSK-737 : reaction des creatures d'apres FactionTemplate.dbc.
        match mpq.read(r"DBFilesClient\FactionTemplate.dbc").and_then(|d| faction_templates::lire(&d)) {
            Some(t) => {
                info!("[factions] {} modeles de faction lus", t.len());
                faction_templates::installer(t);
            }
            None => warn!("[factions] FactionTemplate.dbc illisible : reaction par la liste de secours"),
        }
        // TSK-729 : reputations de base de Faction.dbc (race/classe), pour la reaction.
        if let Some(t) = mpq.read(r"DBFilesClient\Faction.dbc").and_then(|d| faction_templates::lire_factions(&d)) {
            faction_templates::installer_factions(t);
        }
        // TSK-700 : sorts amicaux de Spell.dbc, pour `autoSelfCast`.
        if let Some(t) = mpq.read(r"DBFilesClient\Spell.dbc").and_then(|d| cvars_moteur::lire_sorts_amicaux(&d)) {
            info!("[cvars] {} sorts amicaux (autoSelfCast)", t.len());
            cvars_moteur::installer_sorts_amicaux(t);
        }
        // TSK-730 : sons de mêlée d'après WeaponSwingSounds2, ItemSubClass et WeaponImpactSounds.
        match (
            mpq.read(r"DBFilesClient\WeaponSwingSounds2.dbc"), mpq.read(r"DBFilesClient\ItemSubClass.dbc"),
            mpq.read(r"DBFilesClient\WeaponImpactSounds.dbc"),
        ) {
            (Some(a), Some(b), Some(c)) => match melee_sounds::SonsDeMelee::depuis_dbc(&a, &b, &c) {
                Some(t) => commands.insert_resource(t),
                None => warn!("[sons] tables de mêlée illisibles : mêlée silencieuse"),
            },
            _ => warn!("[sons] tables de mêlée absentes : mêlée silencieuse"),
        }
        // TSK-730 : pas du joueur d'après les tables du client.
        let lire = |nom: &str| mpq.read(&format!(r"DBFilesClient\{nom}.dbc"));
        match (
            lire("FootstepTerrainLookup"), lire("GroundEffectTexture"), lire("TerrainType"),
            lire("CreatureModelData"), lire("CreatureSoundData"), lire("CreatureDisplayInfo"),
        ) {
            (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)) => match footsteps::PasTables::depuis_dbc(&a, &b, &c, &d, &e, &f) {
                Some(tables) => commands.insert_resource(tables),
                None => warn!("[pas] tables de pas illisibles : pas silencieux"),
            },
            _ => warn!("[pas] DBC de pas absents du client : pas silencieux"),
        }
        // TSK-347: Indexation DBC pour la composition de skin et d'équipements du personnage
        commands.insert_resource(char_composite::CharSectionsIndex::load(mpq));
        commands.insert_resource(char_composite::ItemDisplayInfoIndex::load(mpq));
    }
    // TSK-314 : en mode MPQ, la musique d'ambiance est pilotée par la zone
    // du joueur (`zone_music::track_zone_music_system`) au lieu du dossier
    // local (TSK-304) -- indexe `AreaTable.dbc`/`ZoneMusic.dbc` une fois ici.
    if data_sources.mode == world_source::DataSource::Mpq {
        music_playlist.zone_driven = true;
        match &world_mpq_set {
            Some(mpq) => {
                commands.insert_resource(zone_music::ZoneMusicIndex::load(mpq));
                // TSK-984 lot A : ambiances, voix, emotes, emetteurs.
                commands.insert_resource(ambiance_sonore::TablesDAmbiance::load(mpq));
                // TSK-984 lot V : films du serveur (`Movie.dbc`).
                commands.insert_resource(movie_player::TableDesFilms::load(mpq));
                // TSK-995 suite : amplitude, frequence et duree des secousses (`CameraShakes.dbc`).
                commands.insert_resource(camera_follow::SecousseDeCamera::load(mpq));
                // TSK-989 suite 2 : les sequences des gameobjects par leur nom.
                gameobjects_animes::charger_la_table(mpq);
            }
            None => warn!("zone_music: MpqSet indisponible au démarrage, musique de zone désactivée"),
        }
    }
    // TSK-628 : l'onglet « Réputation » lit le nom, la description et l'arbre
    // de groupes des factions dans `Faction.dbc` -- le serveur, lui, n'envoie
    // que des standings indexés. Sans la table, l'onglet reste vide.
    if let Some(mpq) = &world_mpq_set {
        commands.insert_resource(factions::FactionIndex::load(mpq));
        // TSK-1051 : noms et en-tetes de l'onglet Competences (`SkillLine.dbc`).
        commands.insert_resource(skills::TableDesCompetences::load(mpq));
        // TSK-656 : la liste des champs de bataille de la fenetre JcJ.
        commands.insert_resource(familles_reseau::ChampsDeBataille::load(mpq));
        // TSK-940 : l'AlwaysUpFrame (etats du monde) par carte et zone.
        commands.insert_resource(familles_reseau::InterfaceDesEtatsDuMonde::load(mpq));
        // TSK-941 : sieges et indicateurs des vehicules.
        commands.insert_resource(vehicules::TablesDeVehicules::load(mpq));
        // TSK-444 : onglets, rangs et passifs du grimoire du FrameXML.
        commands.insert_resource(grimoire::TablesDuGrimoire::load(mpq));
        // TSK-658 : noms de zones, classes et races pour la fenetre sociale.
        commands.insert_resource(social::NomsDuClient::load(mpq));
        // TSK-786 : declencheurs de zone (portails d'instance).
        commands.insert_resource(declencheurs::Declencheurs::load(mpq));
        // TSK-819 : trajets des navires et animations des plateformes.
        commands.insert_resource(transports::DonneesDeTransport::load(mpq));
        // TSK-657 : catalogue des hauts faits.
        commands.insert_resource(guilde::CatalogueHautsFaits::load(mpq));
        commands.insert_resource(banque_lua::PrixDesSacsDeBanque::load(mpq));
        commands.insert_resource(metiers::TablesDesMetiers::load(mpq));
        commands.insert_resource(spell_mechanics::RechargesDuClient::load(mpq));
        // TSK-654 : la liste de la recherche de donjons.
        commands.insert_resource(donjons_lfg::CatalogueDesDonjons::load(mpq));
        // TSK-816 : fetes du calendrier (`Holidays.dbc`).
        commands.insert_resource(fetes_calendrier::CatalogueDesFetes::load(mpq));
        // TSK-541 : tuiles de minicarte et zones du joueur.
        commands.insert_resource(minimap_lua::DonneesDeMinicarte::load(mpq.clone()));
    }
    // TSK-619 : la fiche de personnage convertit ses cotes de combat en
    // pourcentages avec `gtCombatRatings.dbc`. Sans la table, les conversions
    // rendent zero et le disent ; la ressource reste alors absente.
    if let Some(mpq) = &world_mpq_set {
        if let Some(table) = combat_ratings::CombatRatingTable::load(mpq) {
            commands.insert_resource(table);
        }
        // TSK-619 : critique tire des caracteristiques et multiplicateurs de cote par classe.
        if let Some(tables) = combat_ratings::TablesDeConversionRes::load(mpq) {
            commands.insert_resource(tables);
        }
    }
    let (origin_x, origin_y, start, _is_server_spawn) = if let Some((x, y, z)) = login_pos.pos {
        login_pos.applied = true;
        let (tile_x, tile_y) = coords::world_to_tile(x, y);
        let (ox, oy) = coords::tile_center_world(tile_x, tile_y);
        let s = coords::to_scene(x, y, z, ox, oy);
        (ox, oy, s, true)
    } else {
        let (ox, oy) = coords::tile_center_world(spawn_config.tile_x, spawn_config.tile_y);
        let s = Vec3::new(spawn_config.offset_x, 0.0, spawn_config.offset_z);
        (ox, oy, s, false)
    };

    commands.insert_resource(WorldOrigin {
        x: origin_x,
        y: origin_y,
    });
    commands.insert_resource(SpawnStabilization {
        timer: Timer::from_seconds(2.0, TimerMode::Once),
        spawn_scene_y: Some(start.y),
        settled: false,
    });

    commands.spawn((
        DirectionalLight {
            illuminance: 3200.0,
            shadow_maps_enabled: true,
            // TSK-298 / TSK-432 : alignés sur `shadows::ShadowSettings::default()`
            shadow_depth_bias: 0.032,
            shadow_normal_bias: 1.6,
            ..default()
        },
        build_directional_shadow_config(),
        Transform::from_rotation(Quat::from_euler(EulerRot::XYZ, -1.0, 0.6, 0.0)),
    ));

    // TSK-432 : Ambiance céleste douce bleutée (110 cd/m²) pour adoucir le contraste des ombres sur neige/terrain
    commands.insert_resource(GlobalAmbientLight {
        color: Color::srgb(0.92, 0.95, 1.0),
        brightness: 110.0,
        ..default()
    });

    // Caméra principale en vue à la 3ème personne (FollowCamera)
    let cam_transform = Transform::from_translation(start + Vec3::new(0.0, 5.0, 10.0))
        .looking_at(start + Vec3::new(0.0, 1.2, 0.0), Vec3::Y);

    let mut primary_camera_cmd = commands.spawn((
        Camera3d::default(),
        Camera::default(),
        Tonemapping::SomewhatBoringDisplayTransform,
        Exposure { ev100: 7.0 },
        cam_transform,
        bevy::pbr::ContactShadows::default(),
        OrbitCamera {
            target: start,
            ..default()
        },
        FpsCamera::default(),
        FollowCamera::default(),
        DistanceFog {
            color: Color::srgb(0.75, 0.8, 0.85),
            falloff: FogFalloff::Linear {
                start: 150.0,
                end: 600.0,
            },
            ..default()
        },
        ColorGrading::default(),
    ));

    // TSK-320 (DEC-015, retour utilisateur) : la caméra existante ci-dessus
    // reste TOUJOURS la caméra primaire/de contrôle (marqueur
    // `PrimaryCamera`, posé dans TOUS les modes -- inerte hors `Dual`). En
    // mode `Dual`, elle est taguée côté `CameraMpq` (MPQ = caméra
    // interactive, cohérent avec MPQ défaut du mode simple, TSK-321) ; une
    // seconde caméra PASSIVE (`CameraBake`, aucun composant de contrôle --
    // son transform est recopié depuis la primaire chaque frame par
    // `split_screen::sync_secondary_camera_transform_system`) est ajoutée
    // côté bake. Dans tout autre mode, rien ne change hormis le marqueur
    // `PrimaryCamera` (sans effet, une seule caméra existe de toute façon).
    primary_camera_cmd.insert(split_screen::PrimaryCamera);
    // TSK-1023 : couches du mode simple (l'eau est sur `LAYER_EAU`) ; le mode `Dual` les remplace ci-dessous.
    primary_camera_cmd.insert(split_screen::primary_render_layers());
    // TSK-841 : occlusion GPU de Bevy (rien n'est dessine derriere un mur) ; demande une passe de profondeur.
    // Active par `QUEST3D_OCCLUSION=1` le temps de mesurer son effet (quest-manager/audits/TSK-841).
    if quest3d_plateforme::env::var("QUEST3D_OCCLUSION").is_ok_and(|v| v != "0") {
        primary_camera_cmd.insert((
            bevy::core_pipeline::prepass::DepthPrepass,
            bevy::render::occlusion_culling::OcclusionCulling,
        ));
        info!("[rendu] occlusion GPU activee (QUEST3D_OCCLUSION)");
    }
    if data_sources.mode == world_source::DataSource::Dual {
        primary_camera_cmd.insert((split_screen::CameraMpq, split_screen::mpq_render_layers()));
        commands.spawn((
            Camera3d::default(),
            Camera::default(),
            Tonemapping::SomewhatBoringDisplayTransform,
            Exposure { ev100: 7.0 },
            cam_transform,
            bevy::pbr::ContactShadows::default(),
            DistanceFog {
                color: Color::srgb(0.75, 0.8, 0.85),
                falloff: FogFalloff::Linear {
                    start: 150.0,
                    end: 600.0,
                },
                ..default()
            },
            ColorGrading::default(),
            split_screen::CameraBake,
            split_screen::bake_render_layers(),
        ));
    }

    // TSK-286/TSK-290/TSK-291 : le chargement M2 natif Zéro-Bake de l'avatar
    // local avait été DÉSACTIVÉ (rollback demandé par l'utilisateur) -- le mesh
    // M2-natif du personnage joueur s'avérait totalement invisible. Cause
    // racine identifiée (TSK-367/368) : `load_animated_character` jetait les
    // `parts` (un mesh+matériau par batch, AlphaMode forcé Opaque pour les
    // batches corps/cheveux) au profit d'un mesh+matériau combiné dont
    // `build_standard_material` choisit un AlphaMode "dominant" sur tout le
    // modèle -- pouvant retomber en Blend à cause d'un batch sans rapport
    // (cape/cheveux), ce qui rend invisibles les texels du skin corps
    // encodés en DXT1 1-bit-alpha (alpha=0 pour le code 3, ignoré en Opaque
    // mais pas en Blend). Réactivé en utilisant désormais `loaded.parts`
    // (même chemin que les créatures multi-batch, TSK-258/361, déjà
    // fonctionnel) -- si les régressions de chargement de zone undead/tauren
    // constatées à l'époque persistent, elles sont indépendantes de ce bug
    // et resteraient à investiguer séparément.
    let mut m2_avatar_loaded = false;
    if true {
    if let Some(ref mut cache) = m2_cache {
        // TSK-367 : sans HumanoidExtraInfo, l'avatar joueur ne recevait aucune texture
        let mut player_equipped = [None; 19];
        for (slot, &(disp_id, _)) in appearance.initial_equipment.iter().enumerate().take(19) {
            if disp_id > 0 {
                player_equipped[slot] = Some(disp_id);
            }
        }
        let player_extra_info = crate::m2_loader::HumanoidExtraInfo {
            race_id: appearance.race,
            sex_id: appearance.gender,
            skin_id: appearance.skin,
            face_id: appearance.face,
            hair_style_id: appearance.hair_style,
            hair_color_id: appearance.hair_color,
            facial_hair_id: appearance.facial_hair,
            equipped_display_ids: player_equipped,
            cape_display_id: appearance.initial_equipment.get(14).map(|&(id, _)| id).filter(|&id| id > 0),
            ..Default::default()
        };
        if let Some((loaded, joints, m2_model, m2_raw)) =
            cache.load_animated_character(appearance.race, appearance.gender, Some(&player_extra_info), &mut meshes, &mut materials, &mut images)
        {
            info!(
                "TSK-286: Avatar joueur chargé en M2 natif (race={}, gender={}) avec {} joints",
                appearance.race, appearance.gender, joints.len()
            );

            let (graph_handle, avatar_nodes) = crate::m2_anim_loader::build_avatar_animation_graph(
                &m2_model,
                &m2_raw,
                &joints,
                &mut animation_clips,
                &mut animation_graphs,
            );
            let melange = animation_graphs.get_mut(&graph_handle).and_then(|mut g| {
                crate::m2_anim_loader::ajouter_le_melange(&m2_model, &joints, &mut g, &avatar_nodes)
            });

            // TSK-290 : construction *synchrone* du squelette (SkinnedMesh + joints +
            // AnimationPlayer) -- l'avatar local M2-natif (TSK-286) spawnait le mesh
            // avec `AnimationPlayer::default()` mais sans jamais attacher `SkinnedMesh`,
            // alors que `build_bevy_mesh` (m2_loader.rs) attache systématiquement les
            // attributs de squelettage dès que le modèle a des bones -- Bevy spécialise
            // alors le pipeline PBR en mode skinned (basé sur le layout du mesh)
            // indépendamment de la présence de `SkinnedMesh`, d'où un panic wgpu
            // ("skinned_mesh_layout" incompatible) dès la première frame de rendu de
            // l'avatar, en boucle continue puisqu'il est dessiné chaque frame.
            //
            // `AvatarModelRoot` est placé sur la racine (et non sur l'entité mesh) pour
            // que `attach_avatar_animation_player` (qui ne vérifie que les ANCÊTRES du
            // nouvel `AnimationPlayer`, jamais l'entité elle-même) retrouve bien
            // `is_avatar=true` : l'`AnimationPlayer` est désormais un enfant séparé (via
            // `build_m2_skeleton`/`build_m2_skeleton_multi`), pas l'entité mesh elle-même.
            //
            // Le personnage joueur a toujours plusieurs batches de skin (corps, cheveux,
            // ...) : on utilise `loaded.parts` (un mesh+matériau Opaque par batch, comme
            // pour les créatures multi-parties) plutôt que le mesh+matériau combiné --
            // voir le commentaire au-dessus du `if true` pour la cause du bug d'invisibilité
            // que ceci corrige.
            // TSK-1146 C02 : `Avatar` (position du serveur, physique, camera) porte un enfant « corps »
            // (`AvatarModelRoot`) sous lequel vivent maillages et os : la monture remonte ce corps au siege.
            let avatar_entity = commands.spawn((Transform::from_translation(start), Visibility::default(), Avatar)).id();
            let root_entity = commands.spawn((Transform::IDENTITY, Visibility::default(), AvatarModelRoot)).id();
            commands.entity(avatar_entity).add_child(root_entity);
            if loaded.parts.is_empty() {
                let has_skin = meshes.get(&loaded.mesh).is_some_and(|m| m.attribute(Mesh::ATTRIBUTE_JOINT_INDEX).is_some());
                let mesh_entity = commands
                    .spawn((
                        Mesh3d(loaded.mesh),
                        MeshMaterial3d(loaded.material),
                        Transform::from_rotation(coords::zup_rotation()),
                        crate::camera_follow::M2NativeAvatarMesh,
                        crate::camera_follow::AvatarBodyMesh,
                    ))
                    .id();
                commands.entity(root_entity).add_child(mesh_entity);
                if has_skin {
                    crate::m2_anim_loader::build_m2_skeleton(
                        &mut commands,
                        root_entity,
                        mesh_entity,
                        &joints,
                        &mut inverse_bindposes,
                    );
                }
            } else {
                let mut part_entities = Vec::with_capacity(loaded.parts.len());
                let mut skinned_part_entities = Vec::with_capacity(loaded.parts.len());
                for (idx, (part_mesh, part_material)) in loaded.parts.iter().enumerate() {
                    let has_skin = meshes.get(part_mesh).is_some_and(|m| m.attribute(Mesh::ATTRIBUTE_JOINT_INDEX).is_some());
                    let tex_type = loaded.part_texture_types.get(idx).copied().flatten();
                    let is_body = tex_type.map(|t| matches!(t, 1 | 11 | 12 | 13)).unwrap_or(idx == 0);
                    let mut entity_cmds = commands
                        .spawn((
                            Mesh3d(part_mesh.clone()),
                            MeshMaterial3d(part_material.clone()),
                            Transform::from_rotation(coords::zup_rotation()),
                            crate::camera_follow::M2NativeAvatarMesh,
                        ));
                    // TSK-1153 : la peau HD est deja composee ; l'atlas 3.3.5a la recouvrirait.
                    if is_body && !loaded.hd {
                        entity_cmds.insert(crate::camera_follow::AvatarBodyMesh);
                    }
                    let part_entity = entity_cmds.id();
                    commands.entity(root_entity).add_child(part_entity);
                    part_entities.push(part_entity);
                    if has_skin {
                        skinned_part_entities.push(part_entity);
                    }
                }
                if !skinned_part_entities.is_empty() {
                    crate::m2_anim_loader::build_m2_skeleton_with_attachments(
                        &mut commands,
                        root_entity,
                        &skinned_part_entities,
                        &joints,
                        &m2_model.attachments,
                        &m2_model.bones,
                        &mut inverse_bindposes,
                    );
                }
            }

            commands.insert_resource(AvatarAnimations {
                graph: graph_handle,
                nodes: avatar_nodes,
                player_entities: Vec::new(),
                current: AvatarAnimState::default(),
                action_timer: None,
                is_resting: false,
                melange,
            });

            m2_avatar_loaded = true;
        }
    }
    }

    if !m2_avatar_loaded {
        // TSK-1029 : plus de repli `characters/*.glb`. Avatar sans modele (camera, deplacement intacts), signale.
        error!(
            "Avatar joueur : M2 introuvable (race={}, genre={}) -- aucun modele affiche",
            appearance.race, appearance.gender
        );
        commands.spawn((Transform::from_translation(start), Visibility::default(), Avatar))
            .with_children(|c| {
                c.spawn((Transform::IDENTITY, Visibility::default(), AvatarModelRoot));
            });
        commands.insert_resource(AvatarAnimations {
            graph: animation_graphs.add(AnimationGraph::new()),
            nodes: Vec::new(),
            player_entities: Vec::new(),
            current: AvatarAnimState::default(),
            action_timer: None,
            is_resting: false,
            melange: None,
        });
    }

    commands.spawn((
        Text::new("-- FPS"),
        TextFont {
            font_size: bevy::text::FontSize::Px(24.0),
            ..default()
        },
        TextColor(Color::srgb(1.0, 1.0, 0.0)),
        Node {
            position_type: PositionType::Absolute,
            top: Val::Px(10.0),
            left: Val::Px(10.0),
            ..default()
        },
        FpsText,
    ));

    // TSK-798 : le numero de build, petit, en bas a droite, en permanence -- il
    // figure donc aussi sur les captures. `*` : binaire construit avec des
    // modifications non commitees.
    commands.spawn((
        Text::new(env!("QUEST3D_BUILD")),
        TextFont {
            font_size: bevy::text::FontSize::Px(11.0),
            ..default()
        },
        TextColor(Color::srgba(1.0, 1.0, 1.0, 0.55)),
        Node {
            position_type: PositionType::Absolute,
            bottom: Val::Px(2.0),
            right: Val::Px(4.0),
            ..default()
        },
        GlobalZIndex(1000),
    ));
}

#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
fn debug_cameras_system(
    time: Res<Time>,
    mut timer: Local<Option<Timer>>,
    cams: Query<(Entity, &Camera, &Transform, Option<&split_screen::PrimaryCamera>, Option<&Camera3d>, Option<&Camera2d>)>,
    avatars: Query<(Entity, &Transform), With<Avatar>>,
    meshes: Query<Entity, With<Mesh3d>>,
) {
    let t = timer.get_or_insert_with(|| Timer::from_seconds(1.0, TimerMode::Repeating));
    t.tick(time.delta());
    if !t.just_finished() {
        return;
    }

    // Trace de mise au point, émise chaque seconde : au niveau `info` elle noyait
    // les journaux de jeu. `QUEST3D_LOG="quest3d=debug"` la rallume au besoin.
    debug!(
        "[DEBUG_CAMERAS] === Meshes 3D dans la scène : {} ===",
        meshes.iter().count()
    );
    for (e, tf) in avatars.iter() {
        debug!("[DEBUG_CAMERAS] Avatar entity={:?} pos={:?}", e, tf.translation);
    }
    for (e, cam, tf, primary, c3d, c2d) in cams.iter() {
        debug!(
            "[DEBUG_CAMERAS] Cam entity={:?} order={} is_active={} is_primary={} is_3d={} is_2d={} pos={:?} rot={:?}",
            e,
            cam.order,
            cam.is_active,
            primary.is_some(),
            c3d.is_some(),
            c2d.is_some(),
            tf.translation,
            tf.rotation
        );
    }
}

/// TSK-767 : journalise une fois la taille reelle de rendu et le facteur d'echelle de la fenetre,
/// pour detecter qu'un essai a tourne a une autre resolution que les precedents.
fn journaliser_taille_fenetre_system(
    fenetre: Query<&Window, With<bevy::window::PrimaryWindow>>,
    mut fait: Local<bool>,
    mut trames: Local<u32>,
) {
    *trames += 1;
    if *fait || *trames < 30 {
        return;
    }
    if let Ok(w) = fenetre.single() {
        *fait = true;
        info!(
            "[fenetre] rendu {}x{} px, facteur d'echelle {}, mode {:?}",
            w.physical_width(),
            w.physical_height(),
            w.scale_factor(),
            w.mode
        );
    }
}
