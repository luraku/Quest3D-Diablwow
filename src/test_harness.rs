//! TSK-365 -- Harnais de test End-to-End automatisé (CLI `--auto-login`).
//!
//! Pilote le flux normal de connexion (`connection.rs`/`net_movement.rs`) par programme plutôt
//! que par clics UI : authentification -> sélection de personnage -> entrée en jeu -> exécution
//! d'un scénario scripté -> sortie du process avec un code d'erreur explicite. Réutilise
//! volontairement les primitives réseau déjà en place (`quest3d_net::auth::handler::authenticate`,
//! `net_movement::connect_world`, `WorldCommand`) plutôt que de les redéfinir.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::sync::mpsc::Receiver;
use std::sync::Mutex;

use bevy::app::AppExit;
use bevy::prelude::*;
use bevy::render::view::screenshot::{save_to_disk, Screenshot};

use quest3d_gui::input::GuiInputEvent;
use quest3d_gui::render::GuiState;
use quest3d_net::auth::handler::{authenticate, AuthSession};
use quest3d_net::world::{CharCreateRequest, WorldCommand};

use crate::camera_follow::Avatar;
use crate::connection::ConnectionParams;
use crate::gossip_ui::GossipWindow;
use crate::net_entities::{NameKey, PendingInventoryErrors, PlayerStats, QuestLog, RemoteEntity};
use crate::net_movement::{connect_world, WorldConnection, WorldStatus, WorldStatusRes};
use crate::AppState;

/// Distance de recherche du PNJ le plus proche pour `quest_turnin` -- même valeur que
/// `gossip_ui::INTERACT_DISTANCE`, le harnais simule une interaction manuelle classique.
const HARNESS_INTERACT_DISTANCE: f32 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Scenario {
    #[default]
    VisualSnapshot,
    QuestTurnin,
    EquipSwap,
    ShamanSpells,
    CharacterSheet,
    GuiTour,
    /// TSK-565 : clic souris synthétique sur un emplacement de la barre d'action,
    /// pour distinguer un défaut de test de survol d'un défaut d'exécution du script.
    ActionClick,
    /// TSK-578 : parcours complet des sacs — barre des sacs, ouverture du sac à
    /// dos puis du sac équipé, fermeture — avec journal des treize conteneurs et
    /// captures à chaque étape.
    Bags,
    Qualification,
    /// Suite de gestes lue sur `--steps` (voir `harnais_etapes`).
    Etapes,
}

impl Scenario {
    fn from_arg(value: &str) -> Self {
        match value {
            "qualification" => Scenario::Qualification,
            "quest_turnin" => Scenario::QuestTurnin,
            "equip_swap" => Scenario::EquipSwap,
            "shaman" | "shaman_spells" => Scenario::ShamanSpells,
            "character" | "character_sheet" | "sheet" | "c" => Scenario::CharacterSheet,
            "tour" | "gui_tour" | "windows" => Scenario::GuiTour,
            "action_click" | "click" => Scenario::ActionClick,
            "bags" | "bag" => Scenario::Bags,
            "etapes" | "steps" => Scenario::Etapes,
            _ => Scenario::VisualSnapshot,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Scenario::Qualification => "qualification",
            Scenario::VisualSnapshot => "visual_snapshot",
            Scenario::QuestTurnin => "quest_turnin",
            Scenario::EquipSwap => "equip_swap",
            Scenario::ShamanSpells => "shaman_spells",
            Scenario::CharacterSheet => "character_sheet",
            Scenario::GuiTour => "gui_tour",
            Scenario::ActionClick => "action_click",
            Scenario::Bags => "bags",
            Scenario::Etapes => "etapes",
        }
    }
}

#[derive(Resource, Clone)]
pub struct TestHarnessConfig {
    pub enabled: bool,
    pub username: String,
    pub password: String,
    pub char_index: usize,
    /// Nom du personnage à jouer, prioritaire sur `char_index` : l'ordre de la
    /// liste envoyée par le serveur n'est pas celui de l'écran du joueur.
    pub char_name: Option<String>,
    pub scenario: Scenario,
    pub screenshot_delay_secs: f32,
    pub timeout_secs: f32,
    /// TSK-370 -- au lieu de piloter un personnage existant (`--char-index`), crée un
    /// personnage temporaire dédié à ce run (nom `E2E<timestamp>`, apparence copiée du premier
    /// personnage du compte) et le supprime en sortie -- isole les scénarios mutants
    /// (`quest_turnin`, `equip_swap`) d'un run à l'autre sans polluer la base de personnages.
    pub ephemeral_char: bool,
    /// `--ephemeral-race-class R:C` -- impose la race et la classe du personnage
    /// éphémère au lieu de copier celles du gabarit (TSK-815, matrice classes/races).
    pub ephemeral_race_class: Option<(u8, u8)>,
    /// Gestes du scenario `etapes`, bruts (`--steps`).
    pub etapes: String,
    /// TSK-550 -- `--avant-jeu` : les gestes partent de l'ecran de connexion,
    /// sans authentification par le harnais ; c'est le scenario qui se
    /// connecte, par les ecrans du client.
    pub avant_jeu: bool,
}

/// Extrait la valeur de `--flag <v>` ou `--flag=<v>` -- même pattern que
/// `world_source::parse_cli_data_source`.
fn parse_flag_value(args: &[String], name: &str) -> Option<String> {
    let it = args.iter().enumerate().peekable();
    for (i, arg) in it {
        if arg == name {
            return args.get(i + 1).filter(|v| !v.starts_with("--")).cloned();
        }
        if let Some(v) = arg.strip_prefix(&format!("{name}=")) {
            return Some(v.to_string());
        }
    }
    None
}

fn has_flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name || a.starts_with(&format!("{name}=")))
}

pub fn resolve_test_harness_config() -> TestHarnessConfig {
    let args: Vec<String> = crate::arguments::args().skip(1).collect();
    let avant_jeu = has_flag(&args, "--avant-jeu");
    let enabled = has_flag(&args, "--auto-login") || avant_jeu;
    let account = parse_flag_value(&args, "--auto-login").unwrap_or_else(|| "admin:admin".to_string());
    let (username, password) = account
        .split_once(':')
        .map(|(u, p)| (u.to_string(), p.to_string()))
        .unwrap_or_else(|| (account.clone(), account.clone()));
    let char_index = parse_flag_value(&args, "--char-index").and_then(|v| v.parse().ok()).unwrap_or(0);
    let char_name = parse_flag_value(&args, "--char-name");
    let scenario = parse_flag_value(&args, "--test-scenario")
        .as_deref()
        .map(Scenario::from_arg)
        .unwrap_or_default();
    let screenshot_delay_secs = parse_flag_value(&args, "--screenshot-delay-secs")
        .and_then(|v| v.parse().ok())
        .unwrap_or(4.0);
    let timeout_secs = parse_flag_value(&args, "--timeout-secs").and_then(|v| v.parse().ok()).unwrap_or(15.0 + crate::loading::DUREE_PLAFOND);
    let ephemeral_char = has_flag(&args, "--ephemeral-char");
    let ephemeral_race_class = parse_flag_value(&args, "--ephemeral-race-class")
        .and_then(|v| v.split_once(':').and_then(|(r, c)| Some((r.parse().ok()?, c.parse().ok()?))));

    let etapes = parse_flag_value(&args, "--steps").unwrap_or_default();

    TestHarnessConfig { enabled, username, password, char_index, char_name, scenario, screenshot_delay_secs, timeout_secs, ephemeral_char, ephemeral_race_class, etapes, avant_jeu }
}

type AuthResult = Result<AuthSession, String>;

/// Poignée vers le thread d'authentification -- même pattern `Mutex<Option<Receiver>>` que
/// `ConnectionChannels` (`connection.rs`), pour rester `Send + Sync` en `Resource` Bevy.
#[derive(Resource, Default)]
struct AuthChannel(Mutex<Option<Receiver<AuthResult>>>);

#[derive(PartialEq, Eq, Clone, Copy, Debug, Default)]
enum Phase {
    #[default]
    Authenticating,
    WaitingCharacters,
    WaitingInWorld,
    ScenarioDelay,
    ScenarioRunning,
    Exiting,
}

#[derive(Resource, Default)]
struct HarnessState {
    phase: Phase,
    delay_timer: Timer,
    /// TSK-365 -- scénario `quest_turnin` : PNJ ciblé + quête en cours de rendu, pour ne
    /// renvoyer chaque commande qu'une seule fois par étape.
    quest_npc: Option<u64>,
    quest_id: Option<u32>,
    quest_stage_sent: QuestStage,
    /// TSK-365 -- scénario `equip_swap` : slot de sac équipé, pour détecter le succès/échec.
    equip_slot_sent: Option<u8>,
    /// Objet envoye a `equip_swap` : le succes est qu'il quitte sa case, pas l'absence d'erreur.
    equip_guid: Option<u64>,
    /// TSK-370 -- nom du personnage éphémère envoyé dans `CMSG_CHAR_CREATE`, pour le retrouver
    /// par nom dans le `SMSG_CHAR_ENUM` rafraîchi (le serveur ne renvoie pas son guid directement).
    ephemeral_name: Option<String>,
    /// TSK-370 -- évite de renvoyer `CMSG_CHAR_CREATE` à chaque frame tant que
    /// `WorldEvent::Characters` rafraîchi n'est pas encore arrivé.
    ephemeral_create_sent: bool,
    /// TSK-370 -- guid du personnage éphémère une fois créé, pour le supprimer en sortie.
    ephemeral_guid: Option<u64>,
    /// TSK-415 -- scénario ShamanSpells (soin + totem)
    shaman_step: usize,
    shaman_timer: Timer,
    /// DEBUG-TSK-483-VERIF (temporaire) : évite de reprendre une capture d'écran à chaque frame
    /// une fois la caméra orientée vers le PNJ pour la vérification visuelle des nameplates.
    shaman_camera_shot_taken: bool,
    /// Scénario CharacterSheet (capture in-game + touche C + capture fiche de personnage)
    sheet_step: usize,
    sheet_timer: Timer,
    /// Scénario GuiTour (parcours complet de toutes les fenêtres)
    gui_tour_step: usize,
    /// TSK-1013 : la capture du tour est prise, la bascule vers l'ecran suivant attend 0,5 s (la capture
    /// de Bevy lit la trame rendue : basculer dans la meme trame montrait l'ecran suivant).
    gui_tour_capture_faite: bool,
    /// TSK-1013 : capture de `bags` differee d'un pas (l'arene n'est reexportee qu'apres le clic).
    bags_capture_en_attente: Option<String>,
    gui_tour_timer: Timer,
    /// TSK-578 -- scénario `bags` : étape courante et minuterie entre deux gestes.
    /// Le scénario enchaîne barre des sacs, ouverture du sac à dos, ouverture du
    /// sac équipé, fermeture, en journalisant l'état des treize conteneurs à
    /// chaque étape et en capturant l'écran. Il rend l'aller-retour avec
    /// l'utilisateur inutile pour tout ce qui n'est pas un jugement visuel final.
    bags_step: usize,
    bags_timer: Timer,
    bags_attempts: usize,
    /// TSK-565 -- scénario ActionClick (clic souris synthétique sur `ActionButton2`)
    action_click_step: usize,
    action_click_timer: Timer,
    /// TSK-631 -- position du curseur que le pas `hover_widget` maintient.
    ///
    /// Une position posée une seule fois ne survit pas à la frame : winit
    /// réécrit le curseur de la fenêtre depuis la souris réelle, restée hors
    /// d'elle, et `cursor_position()` retombe à `None`. Le clic n'en souffrait
    /// pas — il est enfoncé dans la frame même — mais un survol doit durer pour
    /// que `gui_input_system` voie le changement, émette `OnEnter`, et que
    /// l'infobulle reste à l'écran le temps de la capture.
    curseur_maintenu: Option<Vec2>,
}

#[derive(PartialEq, Eq, Clone, Copy, Debug, Default)]
enum QuestStage {
    #[default]
    None,
    CompleteSent,
    RequestRewardSent,
    ChooseRewardSent,
}

#[derive(Resource)]
struct TestWatchdog(Timer);

pub struct TestHarnessPlugin;

impl Plugin for TestHarnessPlugin {
    fn build(&self, app: &mut App) {
        let config = resolve_test_harness_config();
        if !config.enabled {
            app.insert_resource(config);
            return;
        }

        println!("╔════════════════════════════════════════════════════════════════╗");
        println!(
            "║ [quest3d] Harnais de test E2E -- scénario '{}', timeout {:.1}s   ",
            config.scenario.as_str(),
            config.timeout_secs
        );
        println!("╚════════════════════════════════════════════════════════════════╝");

        let watchdog = TestWatchdog(Timer::from_seconds(config.timeout_secs, TimerMode::Once));
        app.insert_resource(config)
            .insert_resource(watchdog)
            .init_resource::<AuthChannel>()
            .init_resource::<HarnessState>()
            .init_resource::<crate::harnais_etapes::EtapesDuScenario>()
            .init_resource::<crate::harnais_etapes::GesteMonde>()
            .add_systems(Startup, start_authentication_system)
            .add_systems(Startup, appliquer_l_echelle_de_temps)
            .add_systems(
                Update,
                (
                    poll_authentication_system,
                    select_character_system,
                    enter_world_system,
                    // Le clic synthétique du scénario `action_click` doit être posé
                    // avant que le test de survol ne consomme l'état de la souris :
                    // `just_pressed` est purgé au début de la frame suivante.
                    run_scenario_system.before(quest3d_gui::input::gui_input_system),
                    log_gui_clicks_system,
                    run_qualification_system,
                    maintenir_le_curseur_system.before(quest3d_gui::input::gui_input_system),
                    exit_delay_system,
                    watchdog_system,
                    activer_les_etapes_system,
                    crate::harnais_etapes::derouler_les_etapes_system
                        .before(quest3d_gui::input::gui_input_system),
                    crate::harnais_etapes::gestes_monde_system
                        .after(crate::harnais_etapes::derouler_les_etapes_system),
                    crate::harnais_etapes::capture_par_sort_system,
                ),
            )
            // TSK-370 -- `Last` tourne dans la même frame que le `Update` qui envoie
            // `AppExit` (succès ou échec de scénario), donc avant que le runner Bevy ne
            // sorte de la boucle -- garantit le nettoyage même sur les chemins d'échec
            // (watchdog, assertions négatives) et pas seulement le chemin de succès.
            .add_systems(Last, ephemeral_cleanup_on_exit_system);
    }
}

/// Donne le depart au scenario `etapes` une fois le delai d'entree en jeu ecoule.
fn activer_les_etapes_system(
    state: Res<HarnessState>,
    config: Res<TestHarnessConfig>,
    mut etapes: ResMut<crate::harnais_etapes::EtapesDuScenario>,
    mut exit: MessageWriter<AppExit>,
) {
    if etapes.actif || config.scenario != Scenario::Etapes || state.phase != Phase::ScenarioRunning {
        return;
    }
    match crate::harnais_etapes::lire_les_etapes(&config.etapes) {
        Ok(liste) if !liste.is_empty() => {
            println!("[quest3d][harness] [Etapes] {} gestes à dérouler", liste.len());
            etapes.liste = liste;
            etapes.actif = true;
        }
        Ok(_) => {
            eprintln!("[quest3d][harness] ÉCHEC : scénario `etapes` sans `--steps`");
            exit.write(AppExit::from_code(1));
        }
        Err(e) => {
            eprintln!("[quest3d][harness] ÉCHEC : --steps illisible : {e}");
            exit.write(AppExit::from_code(1));
        }
    }
}

/// TSK-631 -- repose, à chaque frame, le curseur du dernier `hover_widget`.
///
/// Voir `HarnessState::curseur_maintenu` : sans cela le survol ne dure pas une
/// frame et aucun `OnEnter` n'est jamais émis.
fn maintenir_le_curseur_system(state: Res<HarnessState>, mut window_q: Query<&mut Window>) {
    let Some(pos) = state.curseur_maintenu else { return };
    let Ok(mut window) = window_q.single_mut() else { return };
    if window.cursor_position() != Some(pos) {
        window.set_cursor_position(Some(pos));
    }
}

/// `--time-scale <facteur>` : ralentit l'horloge virtuelle du jeu (0,1 = dix fois
/// plus lent). Pour attraper un effet plus court qu'une capture (~1 s) : le vol
/// du missile de Colere dure ~0,5 s (TSK-554). Le reseau garde son horloge.
fn appliquer_l_echelle_de_temps(mut temps: ResMut<Time<Virtual>>) {
    let args: Vec<String> = crate::arguments::args().skip(1).collect();
    if let Some(f) = parse_flag_value(&args, "--time-scale").and_then(|v| v.parse::<f32>().ok()) {
        if f > 0.0 {
            temps.set_relative_speed(f);
            println!("[quest3d][harness] horloge virtuelle x{f}");
        }
    }
}

fn start_authentication_system(
    config: Res<TestHarnessConfig>,
    params: Res<ConnectionParams>,
    auth: Res<AuthChannel>,
    mut state: ResMut<HarnessState>,
) {
    if config.avant_jeu {
        println!("[quest3d][harness] Avant-jeu -- attente de {:.1}s avant les gestes", config.screenshot_delay_secs);
        state.delay_timer = Timer::from_seconds(config.screenshot_delay_secs, TimerMode::Once);
        state.phase = Phase::ScenarioDelay;
        return;
    }
    let args: Vec<String> = crate::arguments::args().skip(1).collect();
    let host = parse_flag_value(&args, "--test-auth-host").unwrap_or_else(|| params.host.clone());
    let port: u16 = parse_flag_value(&args, "--test-auth-port").unwrap_or_else(|| params.port.clone()).parse().unwrap_or(3724);
    let username = config.username.clone();
    let password = config.password.clone();
    // TSK-1386 : Retail 12.1.5 : Battle.net puis monde Retail ; la session est installee comme celle de l'ecran Cata.
    #[cfg(feature = "retail")]
    if params.protocole == crate::connection::PROTOCOLE_RETAIL {
        println!("[quest3d][harness] Connexion Retail en cours ({username}@{host}:{port})...");
        let rest = quest3d_plateforme::env::var("QUEST3D_REST_PORT").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(8081);
        let p = quest3d_client_retail::ParametresRetail { hote: host, port_bnet: port, port_rest: rest, rest_https: false, compte: username, mot_de_passe: password };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(quest3d_client_retail::lister_les_personnages(&p));
        });
        *RETAIL_RX.lock().unwrap() = Some(rx);
        state.phase = Phase::Authenticating;
        return;
    }
    println!("[quest3d][harness] Authentification en cours ({username}@{host}:{port})...");

    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result = authenticate(&host, port, &username, &password).map_err(|e| e.to_string());
        let _ = tx.send(result);
    });
    *auth.0.lock().unwrap() = Some(rx);
}

/// TSK-1386 : reponse de la connexion Retail (liste et session), lue par `poll_authentication_system`.
/// TSK-1386 : choix de personnalisation des personnages Retail du compte, par GUID du jeu.
#[cfg(feature = "retail")]
#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
static RETAIL_CHOIX: Mutex<Vec<(u64, Vec<(u32, u32)>)>> = Mutex::new(Vec::new());

#[cfg(feature = "retail")]
static RETAIL_RX: Mutex<Option<Receiver<Result<quest3d_client_retail::ListeRetail, String>>>> = Mutex::new(None);

fn poll_authentication_system(
    mut state: ResMut<HarnessState>,
    config: Res<TestHarnessConfig>,
    auth: Res<AuthChannel>,
    world_conn: Res<WorldConnection>,
    mut world_status: ResMut<WorldStatusRes>,
) {
    if state.phase != Phase::Authenticating {
        return;
    }
    #[cfg(feature = "retail")]
    {
        let recu = RETAIL_RX.lock().ok().and_then(|r| r.as_ref().and_then(|r| r.try_recv().ok()));
        match recu {
            Some(Ok(mut liste)) => {
                println!("[quest3d][harness] Royaume Retail '{}' : {} personnage(s)", liste.royaume, liste.personnages.len());
                if let (Some(h), Ok(mut slot)) = (liste.session.take(), world_conn.handle.lock()) {
                    *slot = Some(h);
                }
                *RETAIL_CHOIX.lock().unwrap() = std::mem::take(&mut liste.choix).into_iter().collect();
                world_status.0 = WorldStatus::SelectingCharacter(liste.personnages);
                state.phase = Phase::WaitingCharacters;
                return;
            }
            Some(Err(e)) => {
                eprintln!("[quest3d][harness] ÉCHEC de la connexion Retail : {e}");
                std::process::exit(1);
            }
            None => {}
        }
    }
    let _ = &mut world_status;
    let Ok(mut guard) = auth.0.lock() else { return };
    let Some(rx) = guard.as_ref() else { return };
    let Ok(result) = rx.try_recv() else { return };
    *guard = None;
    drop(guard);

    match result {
        Ok(session) => {
            let Some(realm) = session.realms.first() else {
                eprintln!("[quest3d][harness] ÉCHEC : aucun royaume disponible sur ce compte");
                std::process::exit(1);
            };
            let Some((host, port)) = realm.address.rsplit_once(':').and_then(|(h, p)| p.parse::<u16>().ok().map(|p| (h.to_string(), p))) else {
                eprintln!("[quest3d][harness] ÉCHEC : adresse de royaume invalide ({})", realm.address);
                std::process::exit(1);
            };
            println!("[quest3d][harness] Authentifié, connexion au royaume '{}' ({host}:{port})...", realm.name);
            connect_world(&world_conn, host, port, config.username.clone(), session.session_key.clone(), realm.id as u32);
            state.phase = Phase::WaitingCharacters;
        }
        Err(e) => {
            eprintln!("[quest3d][harness] ÉCHEC d'authentification : {e}");
            std::process::exit(1);
        }
    }
}

fn select_character_system(mut state: ResMut<HarnessState>, config: Res<TestHarnessConfig>, world_conn: Res<WorldConnection>, world_status: Res<WorldStatusRes>) {
    if state.phase != Phase::WaitingCharacters {
        return;
    }
    let WorldStatus::SelectingCharacter(characters) = &world_status.0 else { return };
    // Un compte de QA dédié est vide par construction : en mode éphémère la
    // liste vide est l'état normal, pas un échec (elle ne l'est que pour les
    // scénarios qui jouent un personnage existant).
    if characters.is_empty() && !config.ephemeral_char {
        eprintln!("[quest3d][harness] ÉCHEC : aucun personnage sur ce compte");
        std::process::exit(1);
    }

    if config.ephemeral_char {
        select_ephemeral_character_system(&mut state, &config, &world_conn, characters);
        return;
    }

    let chosen = if config.scenario == Scenario::ShamanSpells {
        characters.iter().find(|c| c.class == 7).or_else(|| characters.get(config.char_index)).or_else(|| characters.first())
    } else if let Some(nom) = &config.char_name {
        let Some(c) = characters.iter().find(|c| c.name.eq_ignore_ascii_case(nom)) else {
            let noms: Vec<&str> = characters.iter().map(|c| c.name.as_str()).collect();
            eprintln!("[quest3d][harness] ÉCHEC : personnage « {nom} » absent de la liste {noms:?}");
            std::process::exit(1);
        };
        Some(c)
    } else {
        characters.get(config.char_index).or_else(|| characters.first())
    };
    let Some(chosen) = chosen else {
        eprintln!("[quest3d][harness] ÉCHEC : index de personnage {} hors limites", config.char_index);
        std::process::exit(1);
    };
    println!("[quest3d][harness] Personnage sélectionné : {} (guid=0x{:X}, class={})", chosen.name, chosen.guid, chosen.class);
    #[cfg(feature = "retail")]
    if let Some(c) = RETAIL_CHOIX.lock().ok().and_then(|m| m.iter().find(|(g, _)| *g == chosen.guid).map(|(_, c)| c.clone())) {
        crate::personnages_hd::poser_les_choix_du_joueur(c);
    }
    world_conn.send(WorldCommand::SelectCharacter(chosen.guid));
    state.phase = Phase::WaitingInWorld;
}

#[derive(bevy::ecs::system::SystemParam)]
struct HarnessCombatParams<'w, 's> {
    world_status: Option<Res<'w, WorldStatusRes>>,
    target: Option<Res<'w, crate::combat_target::CurrentTarget>>,
    player_casting: Option<ResMut<'w, crate::spell_mechanics::PlayerCastingState>>,
    cooldowns: Option<ResMut<'w, crate::spell_mechanics::SpellCooldowns>>,
    totems: Option<ResMut<'w, crate::spell_mechanics::LocalTotemsState>>,
    player_sheet_open: Option<ResMut<'w, crate::player_sheet::PlayerSheetOpen>>,
    inventory_open: Option<ResMut<'w, crate::inventory::InventoryOpen>>,
    spellbook: Option<ResMut<'w, crate::spell_ui::Spellbook>>,
    talents_state: Option<ResMut<'w, crate::talents_ui::TalentsWindowState>>,
    professions_state: Option<ResMut<'w, crate::professions_ui::ProfessionsWindowState>>,
    visual_options_open: Option<ResMut<'w, crate::settings::VisualOptionsOpen>>,
    mail_state: Option<ResMut<'w, crate::mail_ui::MailWindowState>>,
    name_cache: Res<'w, crate::net_entities::NameCache>,
    avatar_mut_tf: Query<'w, 's, &'static mut Transform, (With<Avatar>, Without<RemoteEntity>)>,
    /// TSK-570 : le cap de vue est porté par la caméra, pas par la rotation de
    /// l'avatar. Sans lui, un scénario peut viser une cible située derrière le
    /// personnage : le sort part, mais la capture ne prouve rien de ce qui
    /// s'affiche, faute de montrer la cible.
    follow_cam: Query<'w, 's, &'static mut crate::camera_follow::FollowCamera>,
}

/// TSK-370 -- crée (si pas déjà fait) un personnage temporaire `E2E<timestamp>` copiant
/// l'apparence du premier personnage du compte, puis le sélectionne dès qu'il apparaît dans le
/// `SMSG_CHAR_ENUM` rafraîchi (`CreateCharacter` -> `Characters` via `dispatch.rs`).
fn select_ephemeral_character_system(
    state: &mut HarnessState,
    config: &TestHarnessConfig,
    world_conn: &WorldConnection,
    characters: &[quest3d_net::world::CharacterSummary],
) {
    if let Some(name) = state.ephemeral_name.clone() {
        let Some(chosen) = characters.iter().find(|c| c.name == name) else {
            return; // pas encore visible dans la liste rafraîchie -- réessaie à la frame suivante
        };
        println!("[quest3d][harness] Personnage éphémère créé : {} (guid=0x{:X})", chosen.name, chosen.guid);
        state.ephemeral_guid = Some(chosen.guid);
        world_conn.send(WorldCommand::SelectCharacter(chosen.guid));
        state.phase = Phase::WaitingInWorld;
        return;
    }
    if state.ephemeral_create_sent {
        return; // création déjà envoyée, en attente de `WorldEvent::Characters` rafraîchi
    }
    // Sur un compte vide il n'y a rien à copier : un humain guerrier
    // d'apparence zéro suffit, le harnais ne juge jamais l'apparence du
    // personnage éphémère.
    let gabarit_par_defaut = quest3d_net::world::CharacterSummary {
        guid: 0, name: String::new(), race: 1, class: 1, gender: 0,
        skin: 0, face: 0, hair_style: 0, hair_color: 0, facial_hair: 0,
        level: 1, map_id: 0, x: 0.0, y: 0.0, z: 0.0, equipment: [(0, 0); 23], flags: 0, customization: 0 };
    let template = characters.get(config.char_index).or_else(|| characters.first()).unwrap_or(&gabarit_par_defaut);
    let secs = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    // Character names must be alphabetic in the real server protocol.
    let suffix: String = (0..6).map(|i| (b'a' + ((secs / 26u64.pow(i)) % 26) as u8) as char).collect();
    // `QUEST3D_EPHEMERAL_SUFFIX` impose le suffixe (lettres) : des tests a plusieurs clients doivent se
    // connaitre par leur nom (invitation de groupe), et deux clients lances a la meme seconde tireraient le meme.
    let suffix = quest3d_plateforme::env::var("QUEST3D_EPHEMERAL_SUFFIX").ok().filter(|v| !v.is_empty() && v.chars().all(|c| c.is_ascii_alphabetic())).unwrap_or(suffix);
    let name = nom_sans_triple(&format!("Qatest{suffix}"));
    let (race, class) = config.ephemeral_race_class.unwrap_or((template.race, template.class));
    println!("[quest3d][harness] Création du personnage éphémère '{name}' (race={race}, classe={class})");
    world_conn.send(WorldCommand::CreateCharacter(CharCreateRequest {
        name: name.clone(),
        race,
        class,
        gender: template.gender,
        skin: template.skin,
        face: template.face,
        hair_style: template.hair_style,
        hair_color: template.hair_color,
        facial_hair: template.facial_hair,
    }));
    state.ephemeral_name = Some(name);
    state.ephemeral_create_sent = true;
}

fn enter_world_system(mut state: ResMut<HarnessState>, config: Res<TestHarnessConfig>, app_state: Res<State<AppState>>) {
    if state.phase != Phase::WaitingInWorld {
        return;
    }
    if *app_state.get() != AppState::InGame {
        return;
    }
    println!("[quest3d][harness] Entrée en jeu -- attente de {:.1}s avant le scénario '{}'", config.screenshot_delay_secs, config.scenario.as_str());
    state.delay_timer = Timer::from_seconds(config.screenshot_delay_secs, TimerMode::Once);
    state.phase = Phase::ScenarioDelay;
}

fn watchdog_system(mut watchdog: ResMut<TestWatchdog>, time: Res<Time>, state: Res<HarnessState>, mut exit: MessageWriter<AppExit>) {
    if state.phase == Phase::Exiting {
        return;
    }
    watchdog.0.tick(time.delta());
    if watchdog.0.just_finished() {
        eprintln!("[quest3d][harness] ÉCHEC : timeout dépassé sans que le scénario n'aboutisse (phase={:?})", state.phase);
        exit.write(AppExit::from_code(1));
    }
}

#[allow(clippy::too_many_arguments)]
fn run_scenario_system(
    mut state: ResMut<HarnessState>,
    config: Res<TestHarnessConfig>,
    time: Res<Time>,
    world_conn: Res<WorldConnection>,
    mut combat: HarnessCombatParams,
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
    avatar_q: Query<Entity, With<Avatar>>,
    remote_q: Query<(&RemoteEntity, &Transform)>,
    gossip_window: Res<GossipWindow>,
    quest_log: Res<QuestLog>,
    inventory_errors: Res<PendingInventoryErrors>,
    player_stats: Res<PlayerStats>,
    primary_cam_q: Query<Entity, With<crate::split_screen::PrimaryCamera>>,
    mut pointer: HarnessPointerParams,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
) {
    match state.phase {
        Phase::ScenarioDelay => {
            state.delay_timer.tick(time.delta());
            if !state.delay_timer.just_finished() {
                return;
            }
            println!("[quest3d][harness] Démarrage du scénario '{}'", config.scenario.as_str());
            state.phase = Phase::ScenarioRunning;
        }
        Phase::ScenarioRunning => {}
        _ => return,
    }

    match config.scenario {
        Scenario::Qualification => {},
        Scenario::VisualSnapshot => {
            if avatar_q.single().is_err() {
                // Avatar pas encore spawné -- réessaie à la frame suivante (timeout gère l'échec).
                return;
            }
            let dir = std::path::PathBuf::from("screenshots");
            if let Err(e) = quest3d_plateforme::fs::create_dir_all(&dir) {
                eprintln!("[quest3d][harness] ÉCHEC : impossible de créer screenshots/ : {e}");
                exit.write(AppExit::from_code(1));
                return;
            }
            let timestamp = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            let path = dir.join(format!("test_snapshot_{}_{timestamp}.jpg", config.scenario.as_str()));
            println!("[quest3d][harness] Capture d'écran : {}", path.display());
            commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path));
            // Laisse 1s à l'observer de capture pour flusher sur disque avant de quitter --
            // `save_to_disk` est asynchrone (attend le prochain readback GPU).
            state.phase = Phase::Exiting;
            commands.insert_resource(ExitDelay(Timer::from_seconds(1.0, TimerMode::Once)));
        }
        Scenario::QuestTurnin => {
            run_quest_turnin_step(&mut state, &world_conn, &remote_q, &mut combat.avatar_mut_tf, &gossip_window, &quest_log, &mut exit, &mut commands, &time, &primary_cam_q, combat.mail_state.as_deref_mut());
        }
        Scenario::EquipSwap => run_equip_swap_step(&mut state, &world_conn, &player_stats, &combat.name_cache, &inventory_errors, &mut exit),
        Scenario::ShamanSpells => run_shaman_spells_step(
            &mut state,
            &time,
            &mut commands,
            &world_conn,
            combat.world_status.as_deref(),
            combat.target.as_deref(),
            combat.player_casting.as_deref_mut(),
            combat.cooldowns.as_deref_mut(),
            combat.totems.as_deref_mut(),
            &mut combat.avatar_mut_tf,
            &mut exit,
        ),
        Scenario::CharacterSheet => run_character_sheet_step(
            &mut state,
            &time,
            &mut commands,
            combat.player_sheet_open.as_deref_mut(),
            &lua_runtime,
            &avatar_q,
            &mut exit,
        ),
        Scenario::GuiTour => run_gui_tour_step(
            &mut state,
            &time,
            &mut commands,
            &mut combat,
            &lua_runtime,
            &avatar_q,
            &mut exit,
        ),
        Scenario::Bags => run_bags_step(
            &mut state,
            &time,
            &mut commands,
            &lua_runtime,
            &avatar_q,
            &mut exit,
        ),
        // Deroule par `harnais_etapes::derouler_les_etapes_system`, qui n'attend
        // que ce signal.
        Scenario::Etapes => {}
        Scenario::ActionClick => run_action_click_step(
            &mut state,
            &time,
            &mut commands,
            &mut pointer,
            &avatar_q,
            &remote_q,
            &mut combat.avatar_mut_tf,
            &mut combat.follow_cam,
            &world_conn,
            &mut exit,
        ),
    }
}

/// TSK-565 -- accès au pointeur et à l'arène d'interface pour le scénario `action_click`,
/// regroupés pour tenir dans la limite de paramètres d'un système Bevy.
#[derive(bevy::ecs::system::SystemParam)]
pub struct HarnessPointerParams<'w, 's> {
    pub gui_state: Res<'w, GuiState>,
    pub window_q: Query<'w, 's, &'static mut Window>,
    pub mouse: ResMut<'w, ButtonInput<MouseButton>>,
    pub clavier: ResMut<'w, ButtonInput<KeyCode>>,
    pub frappes: MessageWriter<'w, bevy::input::keyboard::KeyboardInput>,
    pub molette: MessageWriter<'w, bevy::input::mouse::MouseWheel>,
    pub fenetre: Query<'w, 's, Entity, With<Window>>,
    /// TSK-991 : en ecran partage, le curseur pose vise l'interface du joueur 1 dans sa moitie.
    pub moitie: crate::souris_du_joueur_1::MoitieDuJoueur1<'w, 's>,
}

/// TSK-584 -- de quoi rejouer le geste de ciblage de la touche T depuis un
/// script de qualification, sans dupliquer sa logique (`combat_target`).
#[derive(bevy::ecs::system::SystemParam)]
#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
pub struct HarnessTargetParams<'w, 's> {
    pub camera_mode: Res<'w, crate::CameraMode>,
    pub avatar_q: Query<'w, 's, &'static Transform, (With<crate::camera_follow::Avatar>, Without<Camera3d>)>,
    pub camera_q: Query<'w, 's, &'static Transform, (With<Camera3d>, Without<crate::camera_follow::Avatar>, With<crate::split_screen::PrimaryCamera>)>,
    pub remote_q: Query<'w, 's, (&'static crate::net_entities::RemoteEntity, &'static crate::net_entities::NameplateStats, &'static Transform)>,
    pub name_cache: Res<'w, crate::net_entities::NameCache>,
    pub guid_local: Res<'w, crate::net_shared::LocalPlayerGuid>,
    pub position: Res<'w, crate::net_shared::PlayerWorldPos>,
    pub target: ResMut<'w, crate::combat_target::CurrentTarget>,
    pub combat_log: ResMut<'w, crate::net_entities::CombatLog>,
    pub appearance: Res<'w, crate::net_movement::LocalPlayerAppearance>,
}

/// TSK-565 -- scénario `action_click` : place le curseur au centre d'`ActionButton2`
/// et y injecte un clic gauche, puis capture le résultat. Le clavier déclenchant
/// déjà les sorts, seul ce chemin souris reste à éprouver en jeu connecté ; les
/// événements d'interface émis sont journalisés par `log_gui_clicks_system`.
#[allow(clippy::too_many_arguments)]
fn run_action_click_step(
    state: &mut HarnessState,
    time: &Res<Time>,
    commands: &mut Commands,
    pointer: &mut HarnessPointerParams,
    avatar_q: &Query<Entity, With<Avatar>>,
    remote_q: &Query<(&RemoteEntity, &Transform)>,
    avatar_tf_q: &mut Query<&mut Transform, (With<Avatar>, Without<RemoteEntity>)>,
    follow_cam_q: &mut Query<&mut crate::camera_follow::FollowCamera>,
    world_conn: &WorldConnection,
    exit: &mut MessageWriter<AppExit>,
) {
    if avatar_q.single().is_err() {
        return;
    }
    let Ok(mut window) = pointer.window_q.single_mut() else { return };

    match state.action_click_step {
        0 => {
            // Laisse la barre d'action se peupler avant de viser un emplacement.
            state.action_click_timer = Timer::from_seconds(2.0, TimerMode::Once);
            state.action_click_step = 6;
        }
        6 => {
            state.action_click_timer.tick(time.delta());
            if state.action_click_timer.just_finished() {
                state.action_click_step = 4;
            }
        }
        // Une cible est indispensable : sans elle le serveur refuse l'incantation,
        // ce qui masquerait le résultat du clic (TSK-565 / TSK-566).
        4 => {
            let Ok(mut player_tf) = avatar_tf_q.single_mut() else { return };
            let player_pos = player_tf.translation;
            let nearest = remote_q
                .iter()
                .filter(|(r, _)| r.guid != 0)
                .map(|(r, tf)| (r.guid, tf.translation, tf.translation.distance(player_pos)))
                .filter(|(_, _, d)| *d < 40.0)
                .min_by(|a, b| a.2.total_cmp(&b.2));
            let Some((guid, target_pos, dist)) = nearest else {
                eprintln!("[quest3d][harness] ÉCHEC : aucune créature à moins de 40 m pour servir de cible");
                exit.write(AppExit::from_code(1));
                return;
            };
            println!("[quest3d][harness] [ActionClick] Cible retenue 0x{guid:016X} à {dist:.1} m");
            // TSK-570 : la cible la plus proche peut se trouver dans le dos du
            // personnage. Le sort part quand même, mais la capture d'écran ne
            // montre alors ni la cible ni les effets visuels -- ce qui s'était lu
            // à tort comme une absence de VFX. On tourne donc la vue vers elle.
            // Même convention que `camera_follow` : `yaw` oriente `Vec3::NEG_Z`,
            // et l'avatar reçoit le décalage de modèle `M2_YAW_OFF`.
            let horiz = (target_pos - player_pos).with_y(0.0);
            if horiz.length_squared() > 1e-4 {
                if let Ok(mut cam) = follow_cam_q.single_mut() {
                    cam.yaw = (-horiz.x).atan2(-horiz.z);
                }
                player_tf.rotation = Quat::from_rotation_y(
                    (-horiz.x).atan2(-horiz.z) + crate::camera_follow::M2_YAW_OFF);
                println!("[quest3d][harness] [ActionClick] Vue orientée vers la cible");
            }
            commands.insert_resource(crate::CurrentTarget(Some(guid)));
            if let Ok(guard) = world_conn.handle.lock() {
                if let Some(handle) = guard.as_ref() {
                    let _ = handle.commands_tx.send(WorldCommand::SetSelection(guid));
                }
            }
            state.action_click_timer = Timer::from_seconds(1.0, TimerMode::Once);
            state.action_click_step = 5;
        }
        5 => {
            state.action_click_timer.tick(time.delta());
            if state.action_click_timer.just_finished() {
                state.action_click_timer = Timer::from_seconds(0.5, TimerMode::Once);
                state.action_click_step = 1;
            }
        }
        1 => {
            state.action_click_timer.tick(time.delta());
            if !state.action_click_timer.just_finished() {
                return;
            }
            let Some(&idx) = pointer.gui_state.arena.by_name.get("ActionButton2") else {
                eprintln!("[quest3d][harness] ÉCHEC : ActionButton2 absent de l'arène d'interface");
                exit.write(AppExit::from_code(1));
                return;
            };
            let Some(rect) = pointer.gui_state.rects.get(&idx).copied() else {
                eprintln!("[quest3d][harness] ÉCHEC : ActionButton2 sans géométrie résolue");
                exit.write(AppExit::from_code(1));
                return;
            };
            // `GuiState` raisonne en coordonnées écran WoW (origine en bas à gauche),
            // la fenêtre en coordonnées curseur (origine en haut à gauche).
            // TSK-594 : l'arène est en unités d'interface, le curseur en
            // pixels -- sans le facteur d'échelle le clic tomberait à côté dès
            // que la fenêtre n'a pas la hauteur de l'espace virtuel.
            // TSK-1315 : la bande du format borne (TSK-970) est comprise.
            let cursor = crate::souris_du_joueur_1::point_en_fenetre(Vec2::new(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0), &window, &pointer.moitie);
            println!(
                "[quest3d][harness] [ActionClick] ActionButton2 en {rect:?} -> curseur fenêtre {cursor:?}"
            );
            window.set_cursor_position(Some(cursor));
            pointer.mouse.press(MouseButton::Left);
            state.action_click_step = 2;
        }
        2 => {
            pointer.mouse.release(MouseButton::Left);
            println!("[quest3d][harness] [ActionClick] Clic gauche relâché sur ActionButton2");
            state.action_click_timer = Timer::from_seconds(2.0, TimerMode::Once);
            state.action_click_step = 3;
        }
        3 => {
            state.action_click_timer.tick(time.delta());
            if !state.action_click_timer.just_finished() {
                return;
            }
            let dir = std::path::PathBuf::from("screenshots");
            if let Err(e) = quest3d_plateforme::fs::create_dir_all(&dir) {
                eprintln!("[quest3d][harness] ÉCHEC : impossible de créer screenshots/ : {e}");
                exit.write(AppExit::from_code(1));
                return;
            }
            let timestamp = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            let path = dir.join(format!("action_click_{timestamp}.jpg"));
            println!("[quest3d][harness] [ActionClick] Capture : {}", path.display());
            commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path));
            state.phase = Phase::Exiting;
            commands.insert_resource(ExitDelay(Timer::from_seconds(1.0, TimerMode::Once)));
        }
        _ => {}
    }
}

/// TSK-565 -- journalise les événements d'interface produits par le test de survol,
/// pour savoir si un clic atteint bien le cadre attendu avec son script.
fn log_gui_clicks_system(
    mut events: MessageReader<GuiInputEvent>,
    gui_state: Res<GuiState>,
) {
    for ev in events.read() {
        if ev.script != "OnClick" && ev.script != "OnMouseDown" && ev.script != "OnMouseUp" {
            continue;
        }
        let script_source = gui_state
            .arena
            .nodes
            .get(ev.widget)
            .and_then(|n| n.scripts.get(ev.script))
            .map_or("<aucun>", |s| s.as_str());
        println!(
            "[quest3d][harness] [GuiInput] {} sur '{}' (bouton {:?}) script={script_source}",
            ev.script, ev.widget_name, ev.button
        );
    }
}

#[derive(Resource)]
pub struct ExitDelay(pub Timer);

fn exit_delay_system(mut delay: Option<ResMut<ExitDelay>>, time: Res<Time>, mut exit: MessageWriter<AppExit>) {
    let Some(delay) = delay.as_mut() else { return };
    delay.0.tick(time.delta());
    if delay.0.just_finished() {
        println!("[quest3d][harness] Scénario terminé avec succès.");
        exit.write(AppExit::Success);
    }
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
fn run_quest_turnin_step(
    state: &mut HarnessState,
    world_conn: &WorldConnection,
    remote_q: &Query<(&RemoteEntity, &Transform)>,
    avatar_transform_q: &mut Query<&mut Transform, (With<Avatar>, Without<RemoteEntity>)>,
    gossip_window: &GossipWindow,
    quest_log: &QuestLog,
    exit: &mut MessageWriter<AppExit>,
    commands: &mut Commands,
    _time: &Time,
    primary_cam_q: &Query<Entity, With<crate::split_screen::PrimaryCamera>>,
    mail_state: Option<&mut crate::mail_ui::MailWindowState>,
) {
    // Étape 1 : trouve le PNJ le plus proche et ouvre le dialogue (une seule fois).
    if state.quest_npc.is_none() {
        // DEBUG-TSK-483-VERIF (temporaire) : phase 1a, remplace la caméra `PrimaryCamera` par une
        // caméra libre visant directement le PNJ (le `FollowCamera` orbite toujours autour de
        // l'avatar et ne peut donc jamais regarder "au loin" vers le PNJ -- confirmé après un
        // premier essai infructueux qui ne montrait que l'avatar lui-même de près). Retirer le
        // marqueur `PrimaryCamera` de la vraie caméra et le poser sur la caméra de secours garantit
        // que `nameplate_ui_system` oriente le nameplate face à CETTE caméra (sinon le nameplate
        // resterait orienté vers l'ancienne caméra et apparaîtrait de profil, donc invisible).
        if state.shaman_step == 0 {
            let Ok(avatar_transform) = avatar_transform_q.single() else { return };
            let player_pos = avatar_transform.translation;
            // DEBUG-TSK-483-VERIF : ne cible qu'une créature/joueur distant (avec `name_key`,
            // donc éligible à un nameplate) -- le PNJ le plus proche trouvé par la vraie logique
            // `quest_turnin` plus bas s'est avéré être une boîte aux lettres (GameObject sans
            // nameplate), pas une créature vivante.
            let nearest = remote_q
                .iter()
                .filter(|(remote, _)| matches!(remote.name_key, Some(NameKey::Creature(_)) | Some(NameKey::Player(_))))
                .map(|(remote, transform)| (remote.guid, transform.translation, transform.translation.distance(player_pos)))
                .filter(|(_, _, dist)| *dist <= 40.0)
                .min_by(|a, b| a.2.total_cmp(&b.2));
            let Some((_, npc_pos, dist)) = nearest else {
                eprintln!("[DEBUG-NAMEPLATE-VERIF] aucune créature/joueur distant dans un rayon de 40 -- passage à l'étape suivante");
                state.shaman_step = 1;
                state.shaman_timer = Timer::from_seconds(0.1, TimerMode::Once);
                return;
            };
            eprintln!("[DEBUG-NAMEPLATE-VERIF] player_pos={player_pos:?} npc_pos={npc_pos:?} dist={dist:.2}");
            // DEBUG-TSK-488-VERIF : despawn (pas seulement retrait du marqueur) pour éviter deux
            // `Camera3d` au même `order=0` sur la même fenêtre -- un ordre ambigu entre les deux
            // aurait pu faire clignoter/écraser l'image selon laquelle est rendue en dernier,
            // fausse mais la caméra HUD `GuiCamera` (order=1, `ClearColorConfig::None`) au-dessus.
            for primary in primary_cam_q {
                commands.entity(primary).despawn();
            }
            let horiz = (npc_pos - player_pos).with_y(0.0).normalize_or_zero();
            let target = npc_pos + Vec3::Y * 1.2;
            let cam_pos = target - horiz * 5.0 + Vec3::Y * 2.5;
            commands.spawn((
                Camera3d::default(),
                Camera { order: 0, ..default() },
                bevy::camera::visibility::RenderLayers::from_layers(&[0, 1, 2, 3]),
                Transform::from_translation(cam_pos).looking_at(target, Vec3::Y),
                crate::split_screen::PrimaryCamera,
            ));
            let _ = dist;
            state.shaman_step = 1;
            state.shaman_timer = Timer::from_seconds(0.6, TimerMode::Once);
            return;
        }
        state.shaman_timer.tick(_time.delta());
        if !state.shaman_timer.just_finished() {
            return;
        }
        if !state.shaman_camera_shot_taken {
            state.shaman_camera_shot_taken = true;
            let dir_path = std::path::PathBuf::from("screenshots");
            let _ = quest3d_plateforme::fs::create_dir_all(&dir_path);
            let timestamp = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            let path = dir_path.join(format!("test_snapshot_nameplate_verif_{timestamp}.jpg"));
            eprintln!("[DEBUG-NAMEPLATE-VERIF] capture caméra orientée : {}", path.display());
            commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path));
        }
        let Ok(avatar_transform) = avatar_transform_q.single() else { return };
        let player_pos = avatar_transform.translation;
        let nearest = remote_q
            .iter()
            .map(|(remote, transform)| (remote.guid, transform.translation.distance(player_pos)))
            .filter(|(_, dist)| *dist <= HARNESS_INTERACT_DISTANCE)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        // DEBUG-TSK-488-VERIF (temporaire) : reproduit `gossip_ui::interact_system` -- si la cible
        // est un GameObject (ex. boîte aux lettres, guid high-bits 0xF110), envoie CMSG_GAMEOBJ_USE
        // au lieu de CMSG_GOSSIP_HELLO, pour vérifier si `MailFrame` s'affiche bien après coup.
        // Si aucune entité n'est à portée, passe directement à l'étape suivante (ouverture forcée
        // de `MailWindowState` sans réseau) plutôt que de rester bloqué indéfiniment.
        match nearest {
            Some((guid, dist)) => {
                let is_gameobject = (guid >> 48) == 0xF110;
                if is_gameobject {
                    println!("[quest3d][harness] GameObject trouvé à {dist:.2} unités (guid=0x{guid:X}) -- envoi GAMEOBJ_USE");
                    world_conn.send(WorldCommand::GameObjectUse(guid));
                } else {
                    println!("[quest3d][harness] PNJ trouvé à {dist:.2} unités (guid=0x{guid:X}) -- envoi GOSSIP_HELLO");
                    world_conn.send(WorldCommand::GossipHello(guid));
                }
                state.quest_npc = Some(guid);
            }
            None => {
                eprintln!("[DEBUG-TSK-488-VERIF] aucune entité à moins de {HARNESS_INTERACT_DISTANCE}m -- étape GAMEOBJ_USE ignorée");
                state.quest_npc = Some(0);
            }
        }
        state.shaman_step = 2;
        state.shaman_timer = Timer::from_seconds(1.5, TimerMode::Once);
        return;
    }
    // DEBUG-TSK-488-VERIF (temporaire) : capture d'écran après un court délai pour vérifier
    // visuellement si `MailFrame` (ou tout autre fenêtre déclenchée par GAMEOBJ_USE) s'affiche.
    if state.shaman_step == 2 {
        state.shaman_timer.tick(_time.delta());
        if !state.shaman_timer.just_finished() {
            return;
        }
        let dir_path = std::path::PathBuf::from("screenshots");
        let _ = quest3d_plateforme::fs::create_dir_all(&dir_path);
        let timestamp = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let path = dir_path.join(format!("test_snapshot_mailbox_verif_{timestamp}.jpg"));
        eprintln!("[DEBUG-TSK-488-VERIF] capture post-interact : {}", path.display());
        commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path));
        // Les etapes 3 et 4 forcent l'ouverture du courrier (sonde TSK-488) : cela ferme le
        // dialogue du PNJ avant la remise de quete. On les saute pour atteindre la remise.
        state.shaman_step = 5;
        return;
    }
    // DEBUG-TSK-488-VERIF (temporaire) : force l'ouverture de `MailWindowState` sans passer par le
    // réseau (bypass SMSG_SHOW_MAILBOX), pour vérifier si `MailFrame` peut s'afficher au moins dans
    // ce cas -- isole si le bug vient du déclenchement de l'ouverture (réseau/interact) ou du rendu
    // du widget FrameXML lui-même une fois `MailWindowState::open == true`.
    if state.shaman_step == 3 {
        state.shaman_timer.tick(_time.delta());
        if !state.shaman_timer.just_finished() {
            return;
        }
        if let Some(mail_state) = mail_state {
            eprintln!("[DEBUG-TSK-488-VERIF] force mail_state.open = true (bypass réseau)");
            mail_state.open = true;
        } else {
            eprintln!("[DEBUG-TSK-488-VERIF] MailWindowState introuvable en tant que Resource");
        }
        state.shaman_step = 4;
        state.shaman_timer = Timer::from_seconds(1.0, TimerMode::Once);
        return;
    }
    if state.shaman_step == 4 {
        state.shaman_timer.tick(_time.delta());
        if !state.shaman_timer.just_finished() {
            return;
        }
        let dir_path = std::path::PathBuf::from("screenshots");
        let _ = quest3d_plateforme::fs::create_dir_all(&dir_path);
        let timestamp = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let path = dir_path.join(format!("test_snapshot_mailbox_forced_{timestamp}.jpg"));
        eprintln!("[DEBUG-TSK-488-VERIF] capture après ouverture forcée : {}", path.display());
        commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path));
        state.shaman_step = 5;
        return;
    }
    // Les sondes DEBUG-TSK-488 ci-dessus finissent a l'etape 5 ; la remise de quete
    // qui suit etait inatteignable (retour anticipe), et le scenario finissait en timeout.
    let npc_guid = state.quest_npc.unwrap();
    if npc_guid == 0 {
        return;
    }

    // Succes = la quete a quitte le journal apres le choix de la recompense, quel que soit
    // l'etat de la fenetre (le serveur peut la laisser ouverte sur un nouveau menu).
    if state.quest_stage_sent == QuestStage::ChooseRewardSent {
        if let Some(quest_id) = state.quest_id {
            if !quest_log.entries.iter().any(|e| e.as_ref().map(|x| x.quest_id) == Some(quest_id)) {
                println!("[quest3d][harness] Quête {quest_id} sortie du journal : remise confirmée par le serveur");
                state.phase = Phase::Exiting;
                exit.write(AppExit::Success);
                return;
            }
        }
    }
    match gossip_window {
        GossipWindow::Menu(msg) if state.quest_id.is_none() => {
            if msg.quests.is_empty() {
                eprintln!("[quest3d][harness] ÉCHEC : aucune quête proposée par ce PNJ");
                exit.write(AppExit::from_code(1));
                return;
            }
            // Le menu liste aussi les quetes a prendre : on rend celle qui est dans le journal.
            let rendable = |q: &&_| {
                let q: &quest3d_net::world::gossip::GossipQuestItem = q;
                quest_log.entries.iter().any(|e| e.as_ref().map(|x| x.quest_id) == Some(q.quest_id)) || matches!(q.quest_icon, 5 | 6 | 10)
            };
            let Some(quest) = msg.quests.iter().find(rendable) else {
                eprintln!("[quest3d][harness] ÉCHEC : aucune des {} quêtes de ce PNJ n'est à rendre", msg.quests.len());
                exit.write(AppExit::from_code(1));
                return;
            };
            println!("[quest3d][harness] Rendu de la quête '{}' (id={})", quest.title, quest.quest_id);
            world_conn.send(WorldCommand::QuestgiverCompleteQuest { npc_guid, quest_id: quest.quest_id });
            state.quest_id = Some(quest.quest_id);
            state.quest_stage_sent = QuestStage::CompleteSent;
        }
        GossipWindow::RequestItems(req) if state.quest_stage_sent == QuestStage::CompleteSent => {
            println!("[quest3d][harness] Demande de récompense pour la quête id={}", req.quest_id);
            world_conn.send(WorldCommand::QuestgiverRequestReward { npc_guid, quest_id: req.quest_id });
            state.quest_stage_sent = QuestStage::RequestRewardSent;
        }
        GossipWindow::OfferReward(offer) if matches!(state.quest_stage_sent, QuestStage::CompleteSent | QuestStage::RequestRewardSent) => {
            println!("[quest3d][harness] Choix de la récompense pour la quête id={}", offer.quest_id);
            world_conn.send(WorldCommand::QuestgiverChooseReward { npc_guid, quest_id: offer.quest_id, reward_index: 0 });
            state.quest_stage_sent = QuestStage::ChooseRewardSent;
        }
        GossipWindow::Closed if state.quest_stage_sent == QuestStage::ChooseRewardSent => {
            let Some(quest_id) = state.quest_id else { return };
            let still_in_log = quest_log.entries.iter().any(|e| e.as_ref().map(|x| x.quest_id) == Some(quest_id));
            if !still_in_log {
                state.phase = Phase::Exiting;
                exit.write(AppExit::Success);
            }
        }
        _ => {}
    }
}

fn run_equip_swap_step(
    state: &mut HarnessState,
    world_conn: &WorldConnection,
    player_stats: &PlayerStats,
    name_cache: &crate::net_entities::NameCache,
    inventory_errors: &PendingInventoryErrors,
    exit: &mut MessageWriter<AppExit>,
) {
    if !inventory_errors.0.is_empty() {
        eprintln!("[quest3d][harness] ÉCHEC : SMSG_INVENTORY_CHANGE_FAILURE reçu (code={:#x})", inventory_errors.0.front().copied().unwrap_or(0));
        exit.write(AppExit::from_code(1));
        return;
    }

    match (state.equip_slot_sent, state.equip_guid) {
        (None, _) => {
            // Un objet que le serveur a decrit comme portable (`inventory_type` non nul) : le
            // premier objet du sac peut etre une potion ou un composant, refuse en code 0x14.
            let Some((idx, guid)) = player_stats
                .backpack_items
                .iter()
                .enumerate()
                .filter_map(|(i, g)| g.filter(|g| *g != 0).map(|g| (i, g)))
                .find(|(_, g)| crate::gui_bridge::objet_se_porte(name_cache, *g))
            else {
                // Aucun objet portable connu -- réessaie à la frame suivante (le timeout gère
                // l'échec si le personnage de test n'a vraiment rien à équiper).
                return;
            };
            let slot = 23 + idx as u8;
            println!("[quest3d][harness] Équipement automatique de l'objet en sac (slot={slot}, guid={guid:#x})");
            world_conn.send(WorldCommand::AutoEquipItem { bag: 255, slot });
            state.equip_slot_sent = Some(slot);
            state.equip_guid = Some(guid);
        }
        (Some(slot), Some(guid)) => {
            // Succes = l'objet a quitte sa case (equipe, ou echange contre l'ancien). Le
            // watchdog global conclut en echec si le serveur ne repond jamais.
            let idx = (slot - 23) as usize;
            if player_stats.backpack_items[idx] != Some(guid) {
                println!("[quest3d][harness] Objet {guid:#x} sorti de la case {slot} : équipement confirmé par le serveur");
                exit.write(AppExit::Success);
                state.phase = Phase::Exiting;
            }
        }
        _ => {}
    }
}

/// TSK-370 -- déclenché une seule fois (`Local<bool>`) dès qu'un `AppExit` est émis, avant que le
/// runner Bevy ne quitte réellement la boucle (voir `Last` dans `TestHarnessPlugin::build`).
/// Ne s'applique pas aux `std::process::exit` directs des phases pré-sélection (auth échouée,
/// aucun personnage) : le personnage éphémère n'existe pas encore à ce stade, rien à nettoyer.
fn ephemeral_cleanup_on_exit_system(
    mut exit_events: MessageReader<AppExit>,
    mut done: Local<bool>,
    config: Res<TestHarnessConfig>,
    params: Res<ConnectionParams>,
    state: Res<HarnessState>,
) {
    if *done || exit_events.read().next().is_none() {
        return;
    }
    *done = true;
    if !config.ephemeral_char {
        return;
    }
    // TSK-1013 : `--keep-ephemeral` garde le personnage cree (personnage de QA durable du compte).
    if has_flag(&crate::arguments::args().skip(1).collect::<Vec<_>>(), "--keep-ephemeral") {
        println!("[quest3d][harness] Personnage cree conserve (--keep-ephemeral) : {}", state.ephemeral_name.as_deref().unwrap_or("?"));
        return;
    }
    let Some(guid) = state.ephemeral_guid else { return };
    cleanup_ephemeral_character(&config, &params, guid, state.ephemeral_name.as_deref().unwrap_or(""));
}

/// TSK-370 -- rouvre une connexion indépendante (auth + `connect_and_enum`) jusqu'à l'écran de
/// sélection de personnage puis envoie `CMSG_CHAR_DELETE` -- la session "in world" du run est déjà
/// terminée à ce stade (le process va quitter), `CMSG_CHAR_DELETE` ne peut être envoyé que depuis
/// cet état `PendingWorldSession` (vérifié dans wowee, `deleteCharacter` n'est jamais appelé
/// en jeu). Best-effort : un échec réseau ici n'empêche pas la sortie du process, il laisse
/// juste le personnage `E2E<timestamp>` orphelin sur le compte de test (préfixe reconnaissable).
fn cleanup_ephemeral_character(config: &TestHarnessConfig, params: &ConnectionParams, guid: u64, expected_name: &str) {
    println!("[quest3d][harness] Suppression du personnage éphémère (guid=0x{guid:X})...");
    let args: Vec<String> = crate::arguments::args().skip(1).collect();
    let host = parse_flag_value(&args, "--test-auth-host").unwrap_or_else(|| params.host.clone());
    let port: u16 = parse_flag_value(&args, "--test-auth-port").unwrap_or_else(|| params.port.clone()).parse().unwrap_or(3724);
    let result = supprimer_personnage_qatest(&host, port, &config.username, &config.password, guid, expected_name);

    match result {
        Ok(()) => println!("[quest3d][harness] Personnage éphémère supprimé."),
        Err(e) => eprintln!("[quest3d][harness] AVERTISSEMENT : échec de suppression du personnage éphémère : {e}"),
    }
}

/// Supprime par le protocole (`CMSG_CHAR_DELETE`) le personnage `guid`/`expected_name` du compte,
/// à condition que son nom commence par `Qatest` : garde-fou commun au nettoyage éphémère et à
/// `--purge-char`.
fn supprimer_personnage_qatest(host: &str, port: u16, username: &str, password: &str, guid: u64, expected_name: &str) -> Result<(), String> {
    // Le serveur garde la session de jeu quelques secondes après la sortie :
    // une reconnexion immédiate expire (os error 35), d'où les nouvelles tentatives.
    let tenter = || -> Result<(), String> {
        let session = authenticate(host, port, username, password).map_err(|e| e.to_string())?;
        let realm = session.realms.first().ok_or_else(|| "aucun royaume disponible".to_string())?;
        let (rhost, rport) = realm
            .address
            .rsplit_once(':')
            .and_then(|(h, p)| p.parse::<u16>().ok().map(|p| (h.to_string(), p)))
            .ok_or_else(|| format!("adresse de royaume invalide ({})", realm.address))?;
        let mut pending = quest3d_net::world::socket::connect_and_enum(&rhost, rport, username, &session.session_key, realm.id as u32)
            .map_err(|e| e.to_string())?;
        if !pending.characters.iter().any(|c| c.guid == guid && c.name == expected_name && c.name.starts_with("Qatest")) {
            return Err("refusing cleanup: exact ephemeral name/GUID not found on selected realm".into());
        }
        match pending.delete_character(guid).map_err(|e| e.to_string())? {
            quest3d_net::world::CharDeleteResult::Success => Ok(()),
            quest3d_net::world::CharDeleteResult::Failed(code) => Err(format!("code de refus serveur 0x{code:X}")),
        }
    };
    let mut result = tenter();
    for _ in 0..3 {
        if result.is_ok() {
            break;
        }
        std::thread::sleep(quest3d_plateforme::time::Duration::from_secs(15));
        result = tenter();
    }
    result
}

/// Le serveur refuse un nom ou trois lettres identiques se suivent (`CHAR_NAME_THREE_CONSECUTIVE`, 0x62) :
/// le client restait alors sur l'ecran de choix du personnage. « Qatest » finit par `t`, donc un suffixe
/// qui commence par `tt` suffisait (« Qatestttefvu »).
fn nom_sans_triple(nom: &str) -> String {
    let mut sortie: Vec<char> = Vec::new();
    for c in nom.chars() {
        let mut c = c;
        let n = sortie.len();
        if n >= 2 && sortie[n - 1] == c && sortie[n - 2] == c {
            c = if c == 'z' { 'a' } else { ((c as u8) + 1) as char };
        }
        sortie.push(c);
    }
    sortie.into_iter().collect()
}

#[cfg(test)]
mod tests_nom_ephemere {
    use super::nom_sans_triple;

    #[test]
    fn un_nom_sans_triple_reste_tel_quel_et_un_triple_est_casse() {
        assert_eq!(nom_sans_triple("Qatestabcdef"), "Qatestabcdef");
        assert_eq!(nom_sans_triple("Qatestttefvu"), "Qatesttuefvu");
        assert_eq!(nom_sans_triple("Qatestzzzzzz"), "Qatestzzazza");
    }
}

/// `--purge-char GUID:NOM` (avec `--auto-login`) : supprime un personnage `Qatest*` resté sur le
/// compte (suppression de fin de run expirée) puis quitte, sans ouvrir de fenêtre (TSK-815).
pub fn purger_personnage_si_demande() {
    let args: Vec<String> = crate::arguments::args().skip(1).collect();
    let Some(cible) = parse_flag_value(&args, "--purge-char") else { return };
    let Some((guid, nom)) = cible.split_once(':').and_then(|(g, n)| Some((g.parse::<u64>().ok()?, n))) else {
        eprintln!("[quest3d][harness] --purge-char attend GUID:NOM");
        std::process::exit(2);
    };
    let config = resolve_test_harness_config();
    let host = parse_flag_value(&args, "--test-auth-host").unwrap_or_else(|| "127.0.0.1".to_string());
    let port: u16 = parse_flag_value(&args, "--test-auth-port").and_then(|p| p.parse().ok()).unwrap_or(3724);
    match supprimer_personnage_qatest(&host, port, &config.username, &config.password, guid, nom) {
        Ok(()) => println!("[quest3d][harness] Personnage '{nom}' (guid={guid}) supprimé."),
        Err(e) => {
            eprintln!("[quest3d][harness] échec de la purge de '{nom}' : {e}");
            std::process::exit(1);
        }
    }
    std::process::exit(0);
}

/// Désactive le rendu de l'écran de connexion (login/royaume/personnage) quand le harnais est
/// actif -- il pilote la même machine à états par programme, afficher l'UI par-dessus n'aurait
/// aucun intérêt et pourrait geler egui sur un focus de champ de texte inexistant en CLI.
pub fn harness_active(config: Option<Res<TestHarnessConfig>>) -> bool {
    config.map(|c| c.enabled).unwrap_or(false)
}

/// TSK-550 -- le harnais se connecte lui-meme (`--auto-login`) : les ecrans
/// d'avant-jeu n'ont rien a montrer.
pub fn harness_se_connecte(config: Option<Res<TestHarnessConfig>>) -> bool {
    config.map(|c| c.enabled && !c.avant_jeu).unwrap_or(false)
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
fn run_shaman_spells_step(
    state: &mut HarnessState,
    time: &Time,
    commands: &mut Commands,
    world_conn: &WorldConnection,
    world_status: Option<&WorldStatusRes>,
    target: Option<&crate::combat_target::CurrentTarget>,
    mut player_casting: Option<&mut crate::spell_mechanics::PlayerCastingState>,
    mut cooldowns: Option<&mut crate::spell_mechanics::SpellCooldowns>,
    mut totems: Option<&mut crate::spell_mechanics::LocalTotemsState>,
    avatar_tf_q: &mut Query<&mut Transform, (With<Avatar>, Without<RemoteEntity>)>,
    _exit: &mut MessageWriter<AppExit>,
) {
    let Ok(mut avatar_tf) = avatar_tf_q.single_mut() else { return };
    let Some(world_status) = world_status else { return };
    let default_target = crate::combat_target::CurrentTarget(None);
    let target = target.unwrap_or(&default_target);

    let dir = std::path::PathBuf::from("screenshots");
    let _ = quest3d_plateforme::fs::create_dir_all(&dir);

    match state.shaman_step {
        0 => {
            println!("[quest3d][harness] Shaman Step 1 : Incantation de Vague de soins (spell_id=331)");
            crate::spell_mechanics::execute_spell_cast(
                331,
                target,
                world_status,
                world_conn,
                None,
                None,
                None,
                None,
                Some(&mut *avatar_tf),
                None,
                player_casting.as_deref_mut(),
                None,
                None,
                None,
                cooldowns.as_deref_mut(),
                totems.as_deref_mut(),
                None,
            );
            state.shaman_step = 1;
            state.shaman_timer = Timer::from_seconds(1.2, TimerMode::Once);
        }
        1 => {
            state.shaman_timer.tick(time.delta());
            if state.shaman_timer.just_finished() {
                let timestamp = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                let path = dir.join(format!("test_shaman_healing_wave_{timestamp}.jpg"));
                println!("[quest3d][harness] Capture d'écran du sort de soin : {}", path.display());
                commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path));

                println!("[quest3d][harness] Shaman Step 2 : Pose du Totem de Peau de pierre (spell_id=8071)");
                crate::spell_mechanics::execute_spell_cast(
                    8071,
                    target,
                    world_status,
                    world_conn,
                    None,
                    None,
                    None,
                    None,
                    Some(&mut *avatar_tf),
                    None,
                    player_casting.as_deref_mut(),
                    None,
                    None,
                    None,
                    cooldowns.as_deref_mut(),
                    totems.as_deref_mut(),
                    None,
                );
                state.shaman_step = 2;
                state.shaman_timer = Timer::from_seconds(2.5, TimerMode::Once);
            }
        }
        2 => {
            state.shaman_timer.tick(time.delta());
            if state.shaman_timer.just_finished() {
                let timestamp = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                let path = dir.join(format!("test_shaman_totem_spawn_{timestamp}.jpg"));
                println!("[quest3d][harness] Capture d'écran de la pose de totem : {}", path.display());
                commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path));

                println!("[quest3d][harness] Shaman Step 3 : Incantation d'Éclair (spell_id=403)");
                crate::spell_mechanics::execute_spell_cast(
                    403,
                    target,
                    world_status,
                    world_conn,
                    None,
                    None,
                    None,
                    None,
                    Some(&mut *avatar_tf),
                    None,
                    player_casting,
                    None,
                    None,
                    None,
                    cooldowns,
                    totems,
                    None,
                );
                state.shaman_step = 3;
                state.shaman_timer = Timer::from_seconds(2.0, TimerMode::Once);
            }
        }
        3 => {
            state.shaman_timer.tick(time.delta());
            if state.shaman_timer.just_finished() {
                let timestamp = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                let path = dir.join(format!("test_shaman_lightning_bolt_{timestamp}.jpg"));
                println!("[quest3d][harness] Capture d'écran du projectile d'éclair : {}", path.display());
                commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path));

                state.shaman_step = 4;
                state.phase = Phase::Exiting;
                commands.insert_resource(ExitDelay(Timer::from_seconds(1.5, TimerMode::Once)));
            }
        }
        _ => {}
    }
}

fn run_character_sheet_step(
    state: &mut HarnessState,
    time: &Res<Time>,
    commands: &mut Commands,
    player_sheet_open: Option<&mut crate::player_sheet::PlayerSheetOpen>,
    lua_runtime: &Option<Res<crate::gui_bridge::LuaRuntime>>,
    avatar_q: &Query<Entity, With<Avatar>>,
    exit: &mut MessageWriter<AppExit>,
) {
    if avatar_q.single().is_err() {
        return;
    }
    let dir = std::path::PathBuf::from("screenshots");
    if let Err(e) = quest3d_plateforme::fs::create_dir_all(&dir) {
        eprintln!("[quest3d][harness] ÉCHEC : impossible de créer screenshots/ : {e}");
        exit.write(AppExit::from_code(1));
        return;
    }

    match state.sheet_step {
        0 => {
            let timestamp = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            let path = dir.join(format!("test_snapshot_ingame_{timestamp}.jpg"));
            println!("[quest3d][harness] Capture d'écran InGame (rendu 3D + GUI) : {}", path.display());
            commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path));

            println!("[quest3d][harness] Simulation appui touche 'C' -> Ouverture Fiche de Personnage...");
            if !appeler_ecran_lua(lua_runtime, "CharacterFrame", "ToggleCharacter", "ToggleCharacter(\"PaperDollFrame\")") {
                if let Some(sheet) = player_sheet_open {
                    sheet.0 = true;
                }
            }
            state.sheet_timer = Timer::from_seconds(1.5, TimerMode::Once);
            state.sheet_step = 1;
        }
        1 => {
            state.sheet_timer.tick(time.delta());
            if state.sheet_timer.just_finished() {
                let timestamp = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                let path = dir.join(format!("test_snapshot_character_sheet_{timestamp}.jpg"));
                println!("[quest3d][harness] Capture d'écran Fiche Personnage ouverte : {}", path.display());
                commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path));

                state.sheet_step = 2;
                state.phase = Phase::Exiting;
                commands.insert_resource(ExitDelay(Timer::from_seconds(1.5, TimerMode::Once)));
            }
        }
        _ => {}
    }
}

/// TSK-645 / TSK-654 -- bascule un ecran par la fonction du FrameXML.
///
/// Sous `--ui-lua`, poser `TalentsWindowState.open` n'ouvre plus rien : le
/// systeme natif est desactive (`main.rs`, `famille_native(UiFamily::Talents)`) et c'est
/// `ToggleTalentFrame` qui decide. Un tour qui ne pousse que la ressource
/// native capture donc un ecran vide et le fait passer pour une regression.
/// Renvoie `true` si le cadre Lua existait et que le verbe a ete appele --
/// c'est aussi la facon de savoir si la famille tourne en Lua, sans
/// interroger le registre : un cadre monte est un cadre present dans la VM.
fn basculer_ecran_lua(
    lua_runtime: &Option<Res<crate::gui_bridge::LuaRuntime>>,
    cadre: &str,
    verbe: &str,
) -> bool {
    appeler_ecran_lua(lua_runtime, cadre, verbe, &format!("{verbe}()"))
}

/// Comme `basculer_ecran_lua`, pour un verbe qui prend un argument
/// (`ToggleCharacter("PaperDollFrame")`, `ToggleSpellBook("spell")`) ou qui
/// ferme un cadre (`HideUIPanel(CharacterFrame)`). `verbe` est la fonction dont
/// l'existence est testee, `appel` l'expression Lua executee.
fn appeler_ecran_lua(
    lua_runtime: &Option<Res<crate::gui_bridge::LuaRuntime>>,
    cadre: &str,
    verbe: &str,
    appel: &str,
) -> bool {
    let Some(rt) = lua_runtime else { return false };
    let Ok(engine) = rt.0.read() else { return false };
    let chunk = format!("if {cadre} and {verbe} then {appel} return true end return false");
    match engine.lua.load(chunk).eval::<bool>() {
        Ok(fait) => fait,
        Err(e) => {
            eprintln!("[quest3d][harness] {verbe} en echec : {e}");
            false
        }
    }
}

fn run_gui_tour_step(
    state: &mut HarnessState,
    time: &Res<Time>,
    commands: &mut Commands,
    combat: &mut HarnessCombatParams,
    lua_runtime: &Option<Res<crate::gui_bridge::LuaRuntime>>,
    avatar_q: &Query<Entity, With<Avatar>>,
    exit: &mut MessageWriter<AppExit>,
) {
    if avatar_q.single().is_err() {
        return;
    }
    let dir = std::path::PathBuf::from("screenshots");
    if let Err(e) = quest3d_plateforme::fs::create_dir_all(&dir) {
        eprintln!("[quest3d][harness] ÉCHEC : impossible de créer screenshots/ : {e}");
        exit.write(AppExit::from_code(1));
        return;
    }

    match state.gui_tour_step {
        0 => {
            // Étape 1 : Monde 3D + HUD InGame par défaut
            if state.gui_tour_capture_faite {
                state.gui_tour_timer.tick(time.delta());
                if !state.gui_tour_timer.just_finished() {
                    return;
                }
            }
            let timestamp = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            let path = dir.join(format!("tour_1_world_hud_{timestamp}.jpg"));
            println!("[quest3d][harness] [Tour 1/8] Capture Monde 3D + HUD : {}", path.display());
            if !state.gui_tour_capture_faite {
                commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path));
                state.gui_tour_capture_faite = true;
                state.gui_tour_timer = Timer::from_seconds(0.5, TimerMode::Once);
                return;
            }
            state.gui_tour_capture_faite = false;

            // Ouvrir Fiche de Personnage
            println!("[quest3d][harness] [Tour 2/8] Ouverture Fiche de Personnage (CharacterFrame)...");
            if !appeler_ecran_lua(lua_runtime, "CharacterFrame", "ToggleCharacter", "ToggleCharacter(\"PaperDollFrame\")") {
                if let Some(ref mut sheet) = combat.player_sheet_open {
                    sheet.0 = true;
                }
            }
            state.gui_tour_timer = Timer::from_seconds(1.4, TimerMode::Once);
            state.gui_tour_step = 1;
        }
        1 => {
            state.gui_tour_timer.tick(time.delta());
            if state.gui_tour_timer.just_finished() {
                let timestamp = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                let path = dir.join(format!("tour_2_character_sheet_{timestamp}.jpg"));
                println!("[quest3d][harness] [Tour 2/8] Capture Fiche de Personnage : {}", path.display());
                if !state.gui_tour_capture_faite {
                    commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path));
                    state.gui_tour_capture_faite = true;
                    state.gui_tour_timer = Timer::from_seconds(0.5, TimerMode::Once);
                    return;
                }
                state.gui_tour_capture_faite = false;

                // Fermer Fiche perso, Ouvrir Grimoire
                if !appeler_ecran_lua(lua_runtime, "CharacterFrame", "HideUIPanel", "HideUIPanel(CharacterFrame)") {
                    if let Some(ref mut sheet) = combat.player_sheet_open {
                        sheet.0 = false;
                    }
                }
                println!("[quest3d][harness] [Tour 3/8] Ouverture Grimoire / SpellBookFrame...");
                if !appeler_ecran_lua(lua_runtime, "SpellBookFrame", "ToggleSpellBook", "ToggleSpellBook(\"spell\")") {
                    if let Some(ref mut sb) = combat.spellbook {
                        sb.open = true;
                    }
                }
                state.gui_tour_timer = Timer::from_seconds(1.4, TimerMode::Once);
                state.gui_tour_step = 2;
            }
        }
        2 => {
            state.gui_tour_timer.tick(time.delta());
            if state.gui_tour_timer.just_finished() {
                let timestamp = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                let path = dir.join(format!("tour_3_spellbook_{timestamp}.jpg"));
                println!("[quest3d][harness] [Tour 3/8] Capture Grimoire : {}", path.display());
                if !state.gui_tour_capture_faite {
                    commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path));
                    state.gui_tour_capture_faite = true;
                    state.gui_tour_timer = Timer::from_seconds(0.5, TimerMode::Once);
                    return;
                }
                state.gui_tour_capture_faite = false;

                // Fermer Grimoire, Ouvrir Sacs
                if !appeler_ecran_lua(lua_runtime, "SpellBookFrame", "HideUIPanel", "HideUIPanel(SpellBookFrame)") {
                    if let Some(ref mut sb) = combat.spellbook {
                        sb.open = false;
                    }
                }
                if let Some(ref mut inv) = combat.inventory_open {
                    println!("[quest3d][harness] [Tour 4/8] Ouverture Sacs (ContainerFrame)...");
                    inv.0 = true;
                }
                state.gui_tour_timer = Timer::from_seconds(1.4, TimerMode::Once);
                state.gui_tour_step = 3;
            }
        }
        3 => {
            state.gui_tour_timer.tick(time.delta());
            if state.gui_tour_timer.just_finished() {
                let timestamp = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                let path = dir.join(format!("tour_4_bags_{timestamp}.jpg"));
                println!("[quest3d][harness] [Tour 4/8] Capture Sacs : {}", path.display());
                if !state.gui_tour_capture_faite {
                    commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path));
                    state.gui_tour_capture_faite = true;
                    state.gui_tour_timer = Timer::from_seconds(0.5, TimerMode::Once);
                    return;
                }
                state.gui_tour_capture_faite = false;

                // Fermer Sacs, Ouvrir Talents
                if let Some(ref mut inv) = combat.inventory_open {
                    inv.0 = false;
                }
                if basculer_ecran_lua(lua_runtime, "PlayerTalentFrame", "ToggleTalentFrame") {
                    println!("[quest3d][harness] [Tour 5/8] Ouverture Talents (PlayerTalentFrame, Lua)...");
                } else if let Some(ref mut tal) = combat.talents_state {
                    println!("[quest3d][harness] [Tour 5/8] Ouverture Talents (TalentFrame, natif)...");
                    tal.open = true;
                }
                state.gui_tour_timer = Timer::from_seconds(1.4, TimerMode::Once);
                state.gui_tour_step = 4;
            }
        }
        4 => {
            state.gui_tour_timer.tick(time.delta());
            if state.gui_tour_timer.just_finished() {
                let timestamp = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                let path = dir.join(format!("tour_5_talents_{timestamp}.jpg"));
                println!("[quest3d][harness] [Tour 5/8] Capture Talents : {}", path.display());
                if !state.gui_tour_capture_faite {
                    commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path));
                    state.gui_tour_capture_faite = true;
                    state.gui_tour_timer = Timer::from_seconds(0.5, TimerMode::Once);
                    return;
                }
                state.gui_tour_capture_faite = false;

                // Fermer Talents, Ouvrir Métiers
                if !basculer_ecran_lua(lua_runtime, "PlayerTalentFrame", "ToggleTalentFrame") {
                    if let Some(ref mut tal) = combat.talents_state {
                        tal.open = false;
                    }
                }
                if let Some(ref mut prof) = combat.professions_state {
                    println!("[quest3d][harness] [Tour 6/8] Ouverture Métiers (TradeSkillFrame)...");
                    prof.open = true;
                }
                state.gui_tour_timer = Timer::from_seconds(1.4, TimerMode::Once);
                state.gui_tour_step = 5;
            }
        }
        5 => {
            state.gui_tour_timer.tick(time.delta());
            if state.gui_tour_timer.just_finished() {
                let timestamp = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                let path = dir.join(format!("tour_6_tradeskills_{timestamp}.jpg"));
                println!("[quest3d][harness] [Tour 6/8] Capture Métiers : {}", path.display());
                if !state.gui_tour_capture_faite {
                    commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path));
                    state.gui_tour_capture_faite = true;
                    state.gui_tour_timer = Timer::from_seconds(0.5, TimerMode::Once);
                    return;
                }
                state.gui_tour_capture_faite = false;

                // Fermer Métiers, Ouvrir Options / Settings
                if let Some(ref mut prof) = combat.professions_state {
                    prof.open = false;
                }
                if let Some(ref mut opt) = combat.visual_options_open {
                    println!("[quest3d][harness] [Tour 7/8] Ouverture Options Graphiques (SettingsFrame)...");
                    opt.0 = true;
                }
                state.gui_tour_timer = Timer::from_seconds(1.4, TimerMode::Once);
                state.gui_tour_step = 6;
            }
        }
        6 => {
            state.gui_tour_timer.tick(time.delta());
            if state.gui_tour_timer.just_finished() {
                let timestamp = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                let path = dir.join(format!("tour_7_settings_{timestamp}.jpg"));
                println!("[quest3d][harness] [Tour 7/8] Capture Options Graphiques : {}", path.display());
                if !state.gui_tour_capture_faite {
                    commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path));
                    state.gui_tour_capture_faite = true;
                    state.gui_tour_timer = Timer::from_seconds(0.5, TimerMode::Once);
                    return;
                }
                state.gui_tour_capture_faite = false;

                if let Some(ref mut opt) = combat.visual_options_open {
                    opt.0 = false;
                }

                // TSK-654 : la recherche de donjon. `ToggleLFDParentFrame`
                // refuse sous `SHOW_LFD_LEVEL`, comme les talents sous le
                // niveau 10 -- un ecran absent ne dit donc rien tant que le
                // niveau du personnage n'est pas lu avec.
                if basculer_ecran_lua(lua_runtime, "LFDParentFrame", "ToggleLFDParentFrame") {
                    println!("[quest3d][harness] [Tour 8/8] Ouverture Recherche de donjon (LFDParentFrame)...");
                }
                state.gui_tour_timer = Timer::from_seconds(1.4, TimerMode::Once);
                state.gui_tour_step = 7;
            }
        }
        7 => {
            state.gui_tour_timer.tick(time.delta());
            if state.gui_tour_timer.just_finished() {
                let timestamp = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                let path = dir.join(format!("tour_8_dungeon_finder_{timestamp}.jpg"));
                println!("[quest3d][harness] [Tour 8/8] Capture Recherche de donjon : {}", path.display());
                if !state.gui_tour_capture_faite {
                    commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path));
                    state.gui_tour_capture_faite = true;
                    state.gui_tour_timer = Timer::from_seconds(0.5, TimerMode::Once);
                    return;
                }
                state.gui_tour_capture_faite = false;

                println!("[quest3d][harness] Tour complet des fenêtres GUI terminé avec succès !");
                state.gui_tour_step = 8;
                state.phase = Phase::Exiting;
                commands.insert_resource(ExitDelay(Timer::from_seconds(1.5, TimerMode::Once)));
            }
        }
        _ => {}
    }
}

/// TSK-578 -- interroge la VM Lua et renvoie le texte produit, ou le message d'erreur.
///
/// Les gestes du scénario passent délibérément par `__scripts.OnClick` appelé
/// directement, et non par `Frame:Click()` : ce dernier avale l'erreur du
/// gestionnaire (`let _ = on_click.call(...)`), ce qui a déjà fait passer un test
/// au vert alors que le geste échouait en jeu.
fn harness_lua_probe(lua_runtime: &Option<Res<crate::gui_bridge::LuaRuntime>>, chunk: &str) -> String {
    let Some(rt) = lua_runtime else { return "pas de VM Lua".into() };
    let Ok(engine) = rt.0.read() else { return "VM Lua verrouillée".into() };
    match engine.lua.load(chunk).eval::<String>() {
        Ok(text) => text,
        Err(e) => format!("ERREUR : {e}"),
    }
}

/// Décrit les treize conteneurs : lequel existe, quel sac il porte, s'il est vu.
const BAGS_FRAMES_PROBE: &str = r#"
    local parts = {}
    for i = 1, NUM_CONTAINER_FRAMES do
        local f = _G["ContainerFrame"..i]
        if f and f:IsShown() then
            parts[#parts+1] = string.format("F%d(sac=%s,cases=%s)", i, tostring(f:GetID()), tostring(f.size))
        end
    end
    if #parts == 0 then parts[1] = "aucun conteneur affiché" end
    return string.format("bagsShown=%s | %s",
        tostring(ContainerFrame1 and ContainerFrame1.bagsShown), table.concat(parts, " "))
"#;

/// TSK-578 -- scénario `bags` : parcours complet des sacs, sans intervention humaine.
///
/// Objectif du ticket : icône des sacs dans la barre, ouverture côte à côte du sac
/// à dos et du sac équipé, le premier ouvert le plus à droite, et l'argent lisible.
/// Chaque étape journalise l'état des conteneurs *et* capture l'écran — le journal
/// dit ce que l'interface croit, la capture dit ce qu'elle dessine, et c'est leur
/// désaccord qui a livré les deux dernières causes du ticket.
fn run_bags_step(
    state: &mut HarnessState,
    time: &Res<Time>,
    commands: &mut Commands,
    lua_runtime: &Option<Res<crate::gui_bridge::LuaRuntime>>,
    avatar_q: &Query<Entity, With<Avatar>>,
    exit: &mut MessageWriter<AppExit>,
) {
    if avatar_q.single().is_err() {
        return;
    }
    let dir = std::path::PathBuf::from("screenshots");
    if let Err(e) = quest3d_plateforme::fs::create_dir_all(&dir) {
        eprintln!("[quest3d][harness] ÉCHEC : impossible de créer screenshots/ : {e}");
        exit.write(AppExit::from_code(1));
        return;
    }
    let shot = |state: &mut HarnessState, nom: &str| {
        state.bags_capture_en_attente = Some(nom.to_string());
    };

    // Les gestes s'espacent d'une seconde : le pont ne réexporte l'arène qu'au
    // changement, et la capture est asynchrone.
    state.bags_timer.tick(time.delta());
    if state.bags_step > 0 && !state.bags_timer.just_finished() {
        return;
    }
    // TSK-1013 : la capture du geste precedent, une fois l'arene reexportee.
    if let Some(nom) = state.bags_capture_en_attente.take() {
        let path = dir.join(format!("bags_{nom}.jpg"));
        println!("[quest3d][harness] [bags] capture : {}", path.display());
        commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path));
        state.bags_timer = Timer::from_seconds(0.6, TimerMode::Once);
        return;
    }
    state.bags_timer = Timer::from_seconds(1.2, TimerMode::Once);

    match state.bags_step {
        0 => {
            // On attend que le serveur ait livré le sac équipé, sinon on mesure
            // l'interface d'avant les sacs — c'est ce qui m'a fait conclure trois
            // fois de travers.
            let pret = harness_lua_probe(lua_runtime, r#"
                return string.format("sac0=%d sac1=%d sac2=%d sac3=%d",
                    GetContainerNumSlots(0), GetContainerNumSlots(1),
                    GetContainerNumSlots(2), GetContainerNumSlots(3))
            "#);
            // Attente bornée : au-delà, on poursuit quand même et on le dit. Un
            // scénario qui tourne en rond jusqu'au chien de garde n'apprend rien ;
            // un scénario qui poursuit sans son sac le dit et mesure le reste.
            state.bags_attempts += 1;
            if pret.contains("sac1=0") && state.bags_attempts < 20 {
                println!("[quest3d][harness] [bags] attente du sac équipé ({}/20) — {pret}", state.bags_attempts);
                state.bags_timer = Timer::from_seconds(0.5, TimerMode::Once);
                return;
            }
            println!("[quest3d][harness] [bags] 0/5 conteneurs connus — {pret}");
            println!("[quest3d][harness] [bags] 1/5 barre des sacs — {}", harness_lua_probe(lua_runtime, r#"
                local parts = {}
                for n = 0, 3 do
                    local b = _G["CharacterBag"..n.."Slot"]
                    local icon = _G["CharacterBag"..n.."SlotIconTexture"]
                    parts[#parts+1] = string.format("sac%d(id=%s,icone=%s)", n,
                        tostring(b and b:GetID()), tostring(icon and icon:GetTexture()))
                end
                return table.concat(parts, " ")
            "#));
            shot(state, "1_barre");
            state.bags_step = 1;
        }
        1 => {
            println!("[quest3d][harness] [bags] 2/5 clic sur le sac à dos — {}", harness_lua_probe(lua_runtime, r#"
                local b = MainMenuBarBackpackButton
                if not b or not b.__scripts or not b.__scripts.OnClick then return "bouton ou script absent" end
                b.__scripts.OnClick(b, "LeftButton")
                return "clic exécuté"
            "#));
            println!("[quest3d][harness] [bags]     conteneurs : {}", harness_lua_probe(lua_runtime, BAGS_FRAMES_PROBE));
            shot(state, "2_sac_a_dos");
            state.bags_step = 2;
        }
        2 => {
            println!("[quest3d][harness] [bags] 3/5 clic sur l'emplacement du sac équipé — {}", harness_lua_probe(lua_runtime, r#"
                local b = CharacterBag0Slot
                if not b or not b.__scripts or not b.__scripts.OnClick then return "bouton ou script absent" end
                b.__scripts.OnClick(b, "LeftButton")
                return "clic exécuté"
            "#));
            println!("[quest3d][harness] [bags]     conteneurs : {}", harness_lua_probe(lua_runtime, BAGS_FRAMES_PROBE));
            shot(state, "3_deux_sacs");
            state.bags_step = 3;
        }
        3 => {
            // Le premier ouvert doit rester le plus à droite ; les suivants
            // s'alignent vers la gauche. On mesure les abscisses plutôt que de
            // les déduire de `updateContainerFrameAnchors`.
            println!("[quest3d][harness] [bags] 4/5 alignement — {}", harness_lua_probe(lua_runtime, r#"
                local parts = {}
                for i = 1, NUM_CONTAINER_FRAMES do
                    local f = _G["ContainerFrame"..i]
                    if f and f:IsShown() then
                        parts[#parts+1] = string.format("F%d(sac=%s,gauche=%s)", i, tostring(f:GetID()), tostring(f:GetLeft()))
                    end
                end
                if #parts == 0 then parts[1] = "aucun conteneur affiché" end
                return table.concat(parts, " ")
            "#));
            println!("[quest3d][harness] [bags]     argent — {}", harness_lua_probe(lua_runtime, r#"
                local m = ContainerFrame1MoneyFrame
                if not m then return "ContainerFrame1MoneyFrame absent" end
                local function txt(n) local f = _G["ContainerFrame1MoneyFrame"..n.."ButtonText"] return f and f:GetText() or "?" end
                return string.format("argent=%s or=%s argent=%s cuivre=%s",
                    tostring(GetMoney()), txt("Gold"), txt("Silver"), txt("Copper"))
            "#));
            shot(state, "4_argent");
            state.bags_step = 4;
        }
        4 => {
            println!("[quest3d][harness] [bags] 5/5 fermeture du sac à dos — {}", harness_lua_probe(lua_runtime, r#"
                local b = MainMenuBarBackpackButton
                if not b or not b.__scripts or not b.__scripts.OnClick then return "bouton ou script absent" end
                b.__scripts.OnClick(b, "LeftButton")
                return "clic exécuté"
            "#));
            println!("[quest3d][harness] [bags]     conteneurs après fermeture : {}", harness_lua_probe(lua_runtime, BAGS_FRAMES_PROBE));
            shot(state, "5_apres_fermeture");
            state.bags_step = 5;
        }
        5 => {
            // La derniere capture a ete prise au passage precedent (capture differee).
            state.bags_step = 6;
            state.phase = Phase::Exiting;
            commands.insert_resource(ExitDelay(Timer::from_seconds(1.5, TimerMode::Once)));
        }
        _ => {}
    }
}



/// Scripted qualification runs on the real game VM/network/renderer, never preview fixtures.
#[derive(serde::Deserialize, Clone)]
#[serde(tag = "action", rename_all = "snake_case")]
enum QualificationAction {
    Wait { seconds: f32 },
    Lua { script: String },
    AssertLua { expression: String },
    Gm { command: String },
    EquipFixture { entry: u32 },
    Capture { file: String },
    /// TSK-590 -- clic réel sur un widget, visé par sa géométrie résolue dans
    /// l'arène, comme le fait `action_click` sur `ActionButton2`.
    ///
    /// Indispensable et non substituable par `Lua` : appeler `__scripts.OnClick`
    /// à la main saute le hit-test, le `GuiInputEvent` et `bridge_gui_input_system`
    /// — soit précisément les maillons qu'un ticket de régression doit mesurer.
    /// Un test qui interroge la structure qu'il prétend valider ne prouve rien.
    ClickWidget { name: String, button: Option<String> },
    /// TSK-584 -- acquiert la créature vivante la plus proche, par le chemin
    /// exact de la touche `TargetNearestEnemy` : `CMSG_SET_SELECTION` part
    /// vraiment, et le TargetFrame se peuple de ce que le serveur renvoie.
    /// Échoue tant qu'aucune créature n'est à portée, donc le chien de garde
    /// distingue « pas de cible » d'une cible ignorée.
    TargetNearest,
    /// TSK-584 -- abandonne la cible (`CMSG_SET_SELECTION` sur 0), pour voir
    /// le cadre disparaître comme dans le client.
    ClearTarget,
    /// TSK-781 -- ouvre le dialogue du PNJ le plus proche (`CMSG_GOSSIP_HELLO`), comme la touche d'interaction.
    InteractNearest,
    /// TSK-595 -- ce que l'arène d'interface sait d'un widget, au moment du pas.
    ///
    /// `AssertLua` ne voit que la VM : un cadre peut s'y déclarer visible alors
    /// que l'arène garde l'export d'avant, et l'écran reste vide sans qu'aucun
    /// pas n'échoue. Ce pas lit l'autre bout de la chaîne — présence, géométrie
    /// résolue, indicateur de visibilité — et ne peut donc pas être remplacé
    /// par du Lua.
    ProbeWidget { name: String },
    /// TSK-631 -- pose le curseur au centre d'un widget, sans cliquer.
    ///
    /// C'est le seul chemin qui fait naitre une infobulle comme en jeu : le
    /// hit-test de `quest3d-gui` designe le widget survole, emet `OnEnter`, et
    /// le gestionnaire FrameXML appelle `GameTooltip:SetBagItem`. Appeler
    /// `__scripts.OnEnter` en Lua sauterait le hit-test — et c'est justement
    /// lui qu'un ticket d'infobulle doit mesurer.
    HoverWidget { name: String },
    /// TSK-779 -- frappe au clavier : chaque caractère est un vrai
    /// `KeyboardInput` (et la touche correspondante dans `ButtonInput<KeyCode>`),
    /// `\n` valant Entrée, `\u{1b}` Échap. C'est le chemin de `clavier_lua_system`
    /// et de `lua_chat_open_system`, sans raccourci par `SetText`.
    Touches { texte: String },
    /// TSK-797 -- cran(s) de molette au-dessus d'un widget : curseur pose sur son
    /// centre, puis un vrai `MouseWheel` (`y` > 0 vers le haut).
    Molette { name: String, crans: f32 },
    /// TSK-742 -- cadre la camera de suivi : `pitch` en radians (positif = vue
    /// plongeante), `distance` en yards. Pour juger l'eau d'en haut.
    Camera { pitch: f32, distance: f32, yaw: Option<f32> },
}
#[derive(Default)]
struct QualificationRunner {
    actions: Option<Vec<QualificationAction>>,
    index: usize,
    since: f32,
    capture_requested: bool,
    /// TSK-798 : nom resolu d'une capture `{auto}`, tenu pendant le pas.
    capture_auto: Option<String>,
    /// Un clic occupe deux passages : enfoncement, puis relâchement à la frame
    /// suivante — un appui relâché dans la même frame n'est jamais vu.
    click_pressed: bool,
    out: std::path::PathBuf,
}

#[allow(clippy::too_many_arguments)]
fn run_qualification_system(
    mut runner: Local<QualificationRunner>, mut state: ResMut<HarnessState>,
    config: Res<TestHarnessConfig>, time: Res<Time>,
    runtime: Res<crate::gui_bridge::LuaRuntime>, conn: Res<WorldConnection>,
    stats: Res<PlayerStats>, names: Res<crate::net_entities::NameCache>,
    mut inventory: ResMut<crate::inventory::InventoryOpen>,
    mut pointer: HarnessPointerParams,
    mut ciblage: HarnessTargetParams,
    apparence: Option<Res<crate::net_movement::LocalPlayerAppearance>>,
    mut commands: Commands, mut exit: MessageWriter<AppExit>,
) {
    if config.scenario != Scenario::Qualification || state.phase != Phase::ScenarioRunning { return; }
    let args: Vec<String> = crate::arguments::args().skip(1).collect();
    if runner.actions.is_none() {
        let load = || -> Result<(Vec<QualificationAction>, std::path::PathBuf), String> {
            let file = parse_flag_value(&args, "--qualification-script").ok_or("missing --qualification-script")?;
            let out = std::path::PathBuf::from(parse_flag_value(&args, "--qualification-out").ok_or("missing --qualification-out")?);
            quest3d_plateforme::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            let actions = serde_json::from_str(&quest3d_plateforme::fs::read_to_string(file).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            Ok((actions, out))
        };
        match load() {
            Ok((actions, out)) => { runner.actions = Some(actions); runner.out = out; runner.since = time.elapsed_secs(); },
            Err(e) => { eprintln!("[qualification] FAILED {e}"); exit.write(AppExit::from_code(1)); state.phase=Phase::Exiting; return; }
        }
        inventory.0 = true;
    }
    let index=runner.index;
    // Copie : le pas `click_widget` a besoin de `runner` et du pointeur en
    // écriture, ce qu'un emprunt sur la liste d'actions interdirait.
    let Some(action) = runner.actions.as_ref().and_then(|a| a.get(index)).cloned() else {
        println!("[qualification] PASSED {} executed steps; connected game only, human/visual comparison still separate", index);
        let summary = serde_json::json!({"executed_steps":index,"status":"PASSED","human_signed_off":false,"comparison":"NOT_EVALUATED"});
        if let Err(e) = quest3d_plateforme::fs::write(runner.out.join("steps-result.json"), serde_json::to_vec_pretty(&summary).unwrap()) {
            eprintln!("[qualification] FAILED saving report: {e}"); exit.write(AppExit::from_code(1)); state.phase=Phase::Exiting; return;
        }
        state.phase=Phase::Exiting; commands.insert_resource(ExitDelay(Timer::from_seconds(1.5,TimerMode::Once))); return;
    };
    let mut click_pressed_next: Option<bool> = None;
    let mut curseur_maintenu_next: Option<Option<Vec2>> = None;
    let result: Result<bool,String> = (|| {
        match &action {
            QualificationAction::Wait { seconds } => Ok(time.elapsed_secs()-runner.since >= *seconds),
            QualificationAction::Lua { script } => {
                runtime.0.read().map_err(|e| e.to_string())?.execute(script).map_err(|e| e.to_string())?; Ok(true)
            },
            QualificationAction::AssertLua { expression } => {
                // Poll state after network propagation; watchdog fails the run if it never becomes true.
                runtime.0.read().map_err(|e| e.to_string())?.eval::<bool>(expression).map_err(|e|e.to_string())
            },
            QualificationAction::Gm { command } => {
                if !config.ephemeral_char || !command.starts_with('.') { return Err("GM fixture setup requires an ephemeral test character and a dot command".into()); }
                // La langue 0 (universelle) est refusee au joueur : le serveur y
                // voit une tentative de triche et jette le paquet avant meme de
                // lire la commande. Elle partait bien, personne ne la recevait,
                // et le pas passait quand meme -- c'est ce qui a laisse
                // TSK-619 C04 infaisable sans que rien n'echoue.
                conn.send(WorldCommand::SendChatMessage {
                    chat_type: 1,
                    language: crate::chat_ui::langue_parlee(apparence.as_deref()),
                    target: None,
                    text: command.clone(),
                });
                Ok(true)
            },
            QualificationAction::EquipFixture { entry } => {
                if !config.ephemeral_char { return Err("fixture equipment requires ephemeral character".into()); }
                let slot=stats.backpack_items.iter().position(|g| g.is_some_and(|g| names.item_guid_to_entry.get(&g).or_else(||names.item_guid_to_entry.get(&(g&0xffff_ffff))).copied()==Some(*entry)));
                if let Some(slot)=slot { conn.send(WorldCommand::AutoEquipItem {bag:255,slot:23+slot as u8}); Ok(true) } else { Ok(false) }
            },
            QualificationAction::Capture { file } => {
                if std::path::Path::new(file).components().count()!=1 { return Err("capture must be a file name".into()); }
                // TSK-798 : `{auto}` dans le nom devient « Personnage_date_zone_x_y_suffixe »,
                // fixe pour toute la duree du pas (le pas est rejoue a chaque image).
                let sortie = runner.out.clone();
                let fichier = if file.contains("{auto}") {
                    runner.capture_auto.get_or_insert_with(|| {
                        let maintenant = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).unwrap_or_default();
                        let perso = ciblage.name_cache.players.get(&ciblage.guid_local.0).cloned().or_else(|| {
                            let e = runtime.0.read().ok()?;
                            let st = e.state.read();
                            st.player.exists.then(|| st.player.name.clone())
                        });
                        let zone = runtime.0.read().ok().map(|e| e.state.read().zone_courante.zone.clone()).unwrap_or_default();
                        let pos = ciblage.position.0.map(|v| (v.x, v.y));
                        let nom = crate::nom_capture::nom(perso.as_deref(), &zone, pos, maintenant.as_secs(), maintenant.subsec_nanos());
                        crate::nom_capture::ecrire_meta(&sortie.join(file.replace("{auto}", &nom)), perso.as_deref(), &zone, pos);
                        file.replace("{auto}", &nom)
                    }).clone()
                } else {
                    file.clone()
                };
                let path=runner.out.join(&fichier);
                if !runner.capture_requested {
                    if path.existe() { return Err(format!("capture already exists: {}",path.display())); }
                    commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path));
                    return Ok(false);
                }
                Ok(path.metadata().is_ok_and(|m|m.len()>0))
            },
            QualificationAction::ClickWidget { name, button } => {
                // `@expression` : le nom du widget est calculé en Lua au moment
                // du clic. Les boutons d'un sac sont posés à l'envers (Item1 =
                // dernière case) et l'occupation des cases dépend du
                // personnage : viser un nom figé revient à tester une fixture
                // supposée plutôt que l'état réel.
                let name = match name.strip_prefix('@') {
                    Some(expr) => runtime.0.read().map_err(|e| e.to_string())?
                        .eval::<String>(expr).map_err(|e| e.to_string())?,
                    None => name.clone(),
                };
                let Some(&idx) = pointer.gui_state.arena.by_name.get(name.as_str()) else {
                    return Err(format!("widget absent de l'arène d'interface : {name}"));
                };
                let Some(rect) = pointer.gui_state.rects.get(&idx).copied() else {
                    return Err(format!("widget sans géométrie résolue : {name}"));
                };
                let Ok(mut window) = pointer.window_q.single_mut() else {
                    return Err("aucune fenêtre".into());
                };
                let mouse_button = match button.as_deref() {
                    Some("Right") | Some("RightButton") => MouseButton::Right,
                    _ => MouseButton::Left,
                };
                if !runner.click_pressed {
                    // L'arène raisonne en coordonnées WoW (origine en bas à gauche),
                    // la fenêtre en coordonnées curseur (origine en haut à gauche).
                    // TSK-1315 : la bande du format borne (TSK-970) est comprise.
                    let cursor = crate::souris_du_joueur_1::point_en_fenetre(Vec2::new(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0), &window, &pointer.moitie);
                    window.set_cursor_position(Some(cursor));
                    pointer.mouse.press(mouse_button);
                    println!("[qualification] clic {mouse_button:?} enfoncé sur {name} ({rect:?} -> curseur {cursor:?})");
                    click_pressed_next = Some(true);
                    return Ok(false);
                }
                pointer.mouse.release(mouse_button);
                println!("[qualification] clic {mouse_button:?} relâché sur {name}");
                click_pressed_next = Some(false);
                Ok(true)
            },
            QualificationAction::Touches { texte } => {
                use bevy::input::keyboard::{Key, KeyboardInput};
                use bevy::input::ButtonState;
                let Ok(fenetre) = pointer.fenetre.single() else {
                    return Err("aucune fenêtre".into());
                };
                for c in texte.chars() {
                    let (code, logique) = match c {
                        '\n' => (KeyCode::Enter, Key::Enter),
                        '\u{1b}' => (KeyCode::Escape, Key::Escape),
                        '\u{8}' => (KeyCode::Backspace, Key::Backspace),
                        ' ' => (KeyCode::Space, Key::Space),
                        '/' => (KeyCode::Slash, Key::Character("/".into())),
                        c if c.is_ascii_alphabetic() => {
                            let code = match c.to_ascii_lowercase() {
                                'a' => KeyCode::KeyA, 'b' => KeyCode::KeyB, 'c' => KeyCode::KeyC, 'd' => KeyCode::KeyD,
                                'e' => KeyCode::KeyE, 'f' => KeyCode::KeyF, 'g' => KeyCode::KeyG, 'h' => KeyCode::KeyH,
                                'i' => KeyCode::KeyI, 'j' => KeyCode::KeyJ, 'k' => KeyCode::KeyK, 'l' => KeyCode::KeyL,
                                'm' => KeyCode::KeyM, 'n' => KeyCode::KeyN, 'o' => KeyCode::KeyO, 'p' => KeyCode::KeyP,
                                'q' => KeyCode::KeyQ, 'r' => KeyCode::KeyR, 's' => KeyCode::KeyS, 't' => KeyCode::KeyT,
                                'u' => KeyCode::KeyU, 'v' => KeyCode::KeyV, 'w' => KeyCode::KeyW, 'x' => KeyCode::KeyX,
                                'y' => KeyCode::KeyY, _ => KeyCode::KeyZ,
                            };
                            (code, Key::Character(c.to_string().into()))
                        }
                        c => (KeyCode::Unidentified(bevy::input::keyboard::NativeKeyCode::Unidentified), Key::Character(c.to_string().into())),
                    };
                    pointer.clavier.press(code);
                    pointer.frappes.write(KeyboardInput {
                        key_code: code,
                        logical_key: logique.clone(),
                        state: ButtonState::Pressed,
                        text: match &logique { Key::Character(t) => Some(t.clone()), _ => None },
                        repeat: false,
                        window: fenetre,
                    });
                    pointer.frappes.write(KeyboardInput {
                        key_code: code,
                        logical_key: logique,
                        state: ButtonState::Released,
                        text: None,
                        repeat: false,
                        window: fenetre,
                    });
                    pointer.clavier.release(code);
                }
                println!("[qualification] touches frappées : {texte:?}");
                Ok(true)
            },
            QualificationAction::Molette { name, crans } => {
                let Some(&idx) = pointer.gui_state.arena.by_name.get(name.as_str()) else {
                    return Err(format!("widget absent de l'arène d'interface : {name}"));
                };
                let Some(rect) = pointer.gui_state.rects.get(&idx).copied() else {
                    return Err(format!("widget sans géométrie résolue : {name}"));
                };
                let Ok(fenetre) = pointer.fenetre.single() else { return Err("aucune fenêtre".into()) };
                let Ok(mut window) = pointer.window_q.single_mut() else { return Err("aucune fenêtre".into()) };
                let cursor = crate::souris_du_joueur_1::point_en_fenetre(Vec2::new(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0), &window, &pointer.moitie);
                window.set_cursor_position(Some(cursor));
                pointer.molette.write(bevy::input::mouse::MouseWheel {
                    unit: bevy::input::mouse::MouseScrollUnit::Line,
                    x: 0.0,
                    y: *crans,
                    window: fenetre,
                    phase: bevy::input::touch::TouchPhase::Moved,
                });
                println!("[qualification] molette {crans} sur {name}");
                Ok(true)
            },
            QualificationAction::Camera { pitch, distance, yaw } => {
                let (p, d, y) = (*pitch, *distance, *yaw);
                commands.queue(move |world: &mut World| {
                    let mut q = world.query::<&mut crate::camera_follow::FollowCamera>();
                    for mut cam in q.iter_mut(world) {
                        cam.pitch = p;
                        cam.distance = d;
                        cam.current_distance = d;
                        if let Some(y) = y { cam.yaw = y; }
                    }
                });
                println!("[qualification] camera pitch {pitch} distance {distance}");
                Ok(true)
            },
            QualificationAction::HoverWidget { name } => {
                let name = match name.strip_prefix('@') {
                    Some(expr) => runtime.0.read().map_err(|e| e.to_string())?
                        .eval::<String>(expr).map_err(|e| e.to_string())?,
                    None => name.clone(),
                };
                let Some(&idx) = pointer.gui_state.arena.by_name.get(name.as_str()) else {
                    return Err(format!("widget absent de l'arène d'interface : {name}"));
                };
                let Some(rect) = pointer.gui_state.rects.get(&idx).copied() else {
                    return Err(format!("widget sans géométrie résolue : {name}"));
                };
                let Ok(mut window) = pointer.window_q.single_mut() else {
                    return Err("aucune fenêtre".into());
                };
                let cursor = crate::souris_du_joueur_1::point_en_fenetre(Vec2::new(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0), &window, &pointer.moitie);
                window.set_cursor_position(Some(cursor));
                curseur_maintenu_next = Some(Some(cursor));
                // Ce que le hit-test vise reellement a ce point : sans cela, un
                // survol capte par un autre widget et un survol jamais recu
                // produisent la meme absence de trace.
                let point = Vec2::new(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
                let vise = quest3d_gui::input::topmost_widget_at(&pointer.gui_state, point)
                    .map(|i| pointer.gui_state.arena.nodes[i].name.clone());
                println!("[qualification] curseur pose sur {name} ({rect:?} -> curseur {cursor:?}) ; hit-test vise {vise:?}");
                Ok(true)
            },
            QualificationAction::TargetNearest => {
                match crate::combat_target::cibler_creature_la_plus_proche(
                    ciblage.camera_mode.as_ref(), &ciblage.avatar_q, &ciblage.camera_q,
                    &ciblage.remote_q, &ciblage.name_cache, &conn,
                    &mut ciblage.target, &mut ciblage.combat_log,
                    crate::net_entities::race_is_horde(ciblage.appearance.race),
                ) {
                    Some((guid, nom)) => {
                        println!("[qualification] cible acquise : {nom} (0x{guid:X})");
                        Ok(true)
                    }
                    // Le monde n'a peut-être pas fini de se peupler : on
                    // réessaie à la frame suivante, le chien de garde tranche.
                    None => Ok(false),
                }
            },
            QualificationAction::InteractNearest => {
                let pos = ciblage.avatar_q.single().ok().map(|t| t.translation);
                let plus_proche = pos.and_then(|p| {
                    ciblage.remote_q.iter()
                        .map(|(r, _, t)| (r.guid, t.translation.distance(p)))
                        .filter(|(g, d)| *d < 12.0 && (*g >> 48) == 0xF130)
                        .min_by(|a, b| a.1.total_cmp(&b.1))
                });
                match plus_proche {
                    Some((guid, d)) => {
                        println!("[qualification] interaction avec 0x{guid:X} ({d:.1})");
                        conn.send(WorldCommand::GossipHello(guid));
                        Ok(true)
                    }
                    None => Ok(false),
                }
            },
            QualificationAction::ClearTarget => {
                ciblage.target.0 = None;
                conn.send(WorldCommand::SetSelection(0));
                println!("[qualification] cible abandonnée");
                Ok(true)
            },
            QualificationAction::ProbeWidget { name } => {
                match pointer.gui_state.arena.by_name.get(name.as_str()) {
                    None => println!("[qualification] sonde {name} : absent de l'arène"),
                    Some(&idx) => {
                        let visible = pointer.gui_state.arena.nodes.get(idx).map(|n| n.visible);
                        let rect = pointer.gui_state.rects.get(&idx).copied();
                        // Un widget peut être présent, visible et bien placé et
                        // ne rien dessiner : le rendu ne pose un sprite que s'il
                        // trouve un fichier de texture sur le nœud.
                        let genre = pointer.gui_state.arena.nodes.get(idx).and_then(|n| n.kind);
                        // Le rendu ne regarde pas le drapeau du nœud mais la
                        // chaîne complète : un parent caché suffit à effacer un
                        // widget qui se déclare visible.
                        let visible_en_chaine = pointer.gui_state.arena.is_visible(idx);
                        let mut ascendance = Vec::new();
                        let mut courant = pointer.gui_state.arena.nodes.get(idx).and_then(|n| n.parent);
                        while let Some(p) = courant {
                            let node = pointer.gui_state.arena.nodes.get(p);
                            ascendance.push(format!(
                                "{}({})",
                                node.map(|n| n.name.clone()).unwrap_or_default(),
                                node.map(|n| n.visible).unwrap_or(false)
                            ));
                            courant = node.and_then(|n| n.parent);
                        }
                        let texture = pointer
                            .gui_state
                            .arena
                            .nodes
                            .get(idx)
                            .and_then(|n| n.texture_file.clone());
                        // `by_name` ne garde qu'un indice par nom : d'éventuels
                        // homonymes restent dans l'arène sans que la sonde les voie.
                        let homonymes: Vec<usize> = pointer
                            .gui_state
                            .arena
                            .nodes
                            .iter()
                            .enumerate()
                            .filter(|(_, n)| n.name == *name)
                            .map(|(i, _)| i)
                            .collect();
                        println!(
                            "[qualification] sonde {name} : écran={:?} arène idx={idx} genre={genre:?} visible={visible:?} visible_en_chaine={visible_en_chaine} rect={rect:?} texture={texture:?} ascendance={ascendance:?} homonymes={homonymes:?}",
                            pointer.gui_state.screen
                        );
                    }
                }
                Ok(true)
            },
        }
    })();
    if let Some(v) = click_pressed_next { runner.click_pressed = v; }
    if let Some(v) = curseur_maintenu_next { state.curseur_maintenu = v; }
    let is_capture=matches!(action,QualificationAction::Capture{..});
    if is_capture { runner.capture_requested=true; }
    match result {
        Ok(true) => { println!("[qualification] step={index} PASSED at={:.3}s",time.elapsed_secs()); runner.index+=1; runner.since=time.elapsed_secs(); runner.capture_requested=false; runner.capture_auto=None; },
        Ok(false) => {},
        Err(e) => { eprintln!("[qualification] step={index} FAILED {e}"); exit.write(AppExit::from_code(1)); state.phase=Phase::Exiting; },
    }
}

#[cfg(test)]
mod tsk619_langue_des_commandes_gm {
    use crate::chat_ui::langue_parlee;
    use crate::net_movement::LocalPlayerAppearance;

    fn de_race(race: u8) -> LocalPlayerAppearance {
        LocalPlayerAppearance { race, ..Default::default() }
    }

    /// Le serveur refuse la langue universelle d'un joueur et jette le paquet
    /// avant de lire la commande. Zero ne doit donc jamais sortir d'ici.
    #[test]
    fn la_langue_universelle_n_est_jamais_choisie() {
        for race in 0u8..=12 {
            assert_ne!(langue_parlee(Some(&de_race(race))), 0, "race {race}");
        }
        assert_ne!(langue_parlee(None), 0, "sans apparence connue");
    }

    #[test]
    fn chaque_faction_parle_la_langue_que_ses_races_connaissent() {
        for race in [2, 5, 6, 8, 9, 10] {
            assert_eq!(langue_parlee(Some(&de_race(race))), 1, "horde, race {race}");
        }
        for race in [1, 3, 4, 7, 11] {
            assert_eq!(langue_parlee(Some(&de_race(race))), 7, "alliance, race {race}");
        }
    }
}
