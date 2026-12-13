//! TSK-462 : Système de gestion des logs unifié, modulaire et hautement configurable.
//!
//! Permet d'activer et filtrer les traces à la demande par canal de sous-système :
//! - `gui` : Layouting FrameXML, hit-tests, clics, focus EditBox, visibilité des cadres.
//! - `net` : Paquets réseau CMSG/SMSG, authentification SRP6, mouvement, entités.
//! - `lua` : Exécution des scripts Lua, enregistrement des AddOns, dispatch d'événements Blizzard.
//! - `vfx` : Émission de particules Hanabi, sorts 3D, billboards et effets visuels.
//! - `audio` : Décodage MP3/WAV, flux audio, musiques et bruitages.
//! - `render` : Caméras, culling WMO/ADT, animations squelettiques M2.
//!
//! ### Configuration :
//! - Variable d'environnement : `QUEST3D_LOG="gui=trace,net=debug,lua=info"` ou `QUEST3D_LOG="trace"`
//! - Arguments CLI : `--log-channels gui,net --log-level debug` ou `--log-all`
//! - Fichiers de sortie dans `logs/` du dossier du depot (ou `QUEST3D_LOGS_DIR`) :
//!   - `quest3d.log` : Journal consolidé complet
//!   - `gui.log`     : Traces ciblées FrameXML & UI
//!   - `net.log`     : Traces réseau et paquets
//!   - `lua.log`     : Traces d'exécution Lua

use std::collections::HashMap;
use quest3d_plateforme::fs::{create_dir_all, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use bevy::log::{tracing_subscriber, BoxedLayer};
use bevy::prelude::*;
use tracing_subscriber::layer::Layer;
use tracing_subscriber::filter::filter_fn;

/// TSK-708 : plus de chemin propre a une machine, voir `chemins::dossier_des_logs`.
pub fn logs_dir() -> &'static Path {
    crate::chemins::dossier_des_logs()
}
fn main_log_path() -> PathBuf { crate::chemins::fichier_de_log("quest3d.log") }
fn gui_log_path() -> PathBuf { crate::chemins::fichier_de_log("gui.log") }
fn net_log_path() -> PathBuf { crate::chemins::fichier_de_log("net.log") }
fn lua_log_path() -> PathBuf { crate::chemins::fichier_de_log("lua.log") }

/// Configuration active des logs
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoggingConfig {
    pub default_level: String,
    pub channel_levels: HashMap<String, String>,
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            default_level: "info".to_string(),
            channel_levels: HashMap::new(),
        }
    }
}

impl LoggingConfig {
    /// Parse la configuration depuis les variables d'environnement et les arguments CLI
    pub fn from_env_and_args() -> Self {
        let mut config = Self::default();

        // 1. Lecture de QUEST3D_LOG (format: "gui=debug,net=trace,info" ou "debug")
        if let Ok(env_val) = quest3d_plateforme::env::var("QUEST3D_LOG") {
            config.parse_directive_string(&env_val);
        }

        // 2. Lecture des arguments de ligne de commande
        let args: Vec<String> = crate::arguments::args().collect();
        let mut i = 1;
        while i < args.len() {
            match args[i].as_str() {
                "--log-all" => {
                    config.default_level = "debug".to_string();
                    config.channel_levels.insert("gui".to_string(), "debug".to_string());
                    config.channel_levels.insert("net".to_string(), "debug".to_string());
                    config.channel_levels.insert("lua".to_string(), "debug".to_string());
                    config.channel_levels.insert("vfx".to_string(), "debug".to_string());
                }
                "--log-level" if i + 1 < args.len() => {
                    config.default_level = args[i + 1].to_lowercase();
                    i += 1;
                }
                "--log-channels" if i + 1 < args.len() => {
                    let channels = &args[i + 1];
                    for ch in channels.split(',') {
                        let ch = ch.trim().to_lowercase();
                        if !ch.is_empty() {
                            config.channel_levels.insert(ch, config.default_level.clone());
                        }
                    }
                    i += 1;
                }
                _ => {}
            }
            i += 1;
        }

        config
    }

    /// Parse une chaîne de directive du type "gui=trace,net=debug,info"
    pub fn parse_directive_string(&mut self, s: &str) {
        for part in s.split(',') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            if let Some((k, v)) = part.split_once('=') {
                self.channel_levels.insert(k.trim().to_lowercase(), v.trim().to_lowercase());
            } else {
                self.default_level = part.to_lowercase();
            }
        }
    }

    /// Construit la chaîne de filtrage pour `LogPlugin.filter`
    #[allow(clippy::vec_init_then_push)] // TSK-1417 : une directive de filtre par bloc commente
    pub fn to_filter_string(&self) -> String {
        let mut directives = Vec::new();

        // Règle par défaut pour le client
        directives.push(self.default_level.clone());

        // Règles silencieuses pour les crates très bavardes par défaut
        directives.push("symphonia_bundle_mp3=error".to_string());
        directives.push("symphonia_core=error".to_string());
        directives.push("wgpu=error".to_string());
        directives.push("naga=error".to_string());
        // TSK-1440 : les spans `system` de Bevy (niveau info) nourrissent la couche de `profil_rendu`.
        #[cfg(feature = "profil-systemes")]
        directives.push("bevy_ecs::system::function_system=info".to_string());

        for (channel, level) in &self.channel_levels {
            match channel.as_str() {
                "gui" => {
                    directives.push(format!("quest3d_gui={level}"));
                    directives.push(format!("quest3d::gui_bridge={level}"));
                    directives.push(format!("quest3d::connection_native={level}"));
                    directives.push(format!("gui={level}"));
                }
                "net" => {
                    directives.push(format!("quest3d_net={level}"));
                    directives.push(format!("quest3d::net_movement={level}"));
                    directives.push(format!("quest3d::net_entities={level}"));
                    directives.push(format!("net={level}"));
                }
                "lua" => {
                    directives.push(format!("quest3d_lua={level}"));
                    directives.push(format!("lua={level}"));
                }
                "vfx" => {
                    directives.push(format!("quest3d_vfx={level}"));
                    directives.push(format!("vfx={level}"));
                }
                other => {
                    directives.push(format!("{other}={level}"));
                }
            }
        }

        directives.join(",")
    }
}

/// Initialise les fichiers de log (vide les fichiers au lancement)
pub fn init_log_files() {
    let dir = logs_dir();
    let _ = create_dir_all(dir);

    for path in &[main_log_path(), gui_log_path(), net_log_path(), lua_log_path()] {
        if let Ok(mut f) = File::create(path) {
            let _ = writeln!(f, "=== Quest3D Session Log Started at {} ===", chrono_timestamp());
        }
    }
}

fn chrono_timestamp() -> String {
    let now = quest3d_plateforme::time::SystemTime::now();
    let d = now.duration_since(quest3d_plateforme::time::UNIX_EPOCH).unwrap_or_default();
    format!("{}.{:03}s", d.as_secs(), d.subsec_millis())
}

/// Layer de journalisation Bevy `LogPlugin::custom_layer`
pub fn custom_logging_layer(_app: &mut App) -> Option<BoxedLayer> {
    init_log_files();

    let main_file = OpenOptions::new().create(true).append(true).open(main_log_path()).ok()?;
    let gui_file = OpenOptions::new().create(true).append(true).open(gui_log_path()).ok()?;
    let net_file = OpenOptions::new().create(true).append(true).open(net_log_path()).ok()?;
    let lua_file = OpenOptions::new().create(true).append(true).open(lua_log_path()).ok()?;

    let main_layer = tracing_subscriber::fmt::layer()
        .with_writer(main_file)
        .with_ansi(false)
        .with_target(true)
        .with_timer(tracing_subscriber::fmt::time::uptime());

    let gui_layer = tracing_subscriber::fmt::layer()
        .with_writer(gui_file)
        .with_ansi(false)
        .with_target(true)
        .with_timer(tracing_subscriber::fmt::time::uptime())
        .with_filter(filter_fn(|meta| {
            let t = meta.target();
            t.contains("gui") || t.contains("FrameXML") || t.contains("connection_native") || t.contains("hud_native")
        }));

    let net_layer = tracing_subscriber::fmt::layer()
        .with_writer(net_file)
        .with_ansi(false)
        .with_target(true)
        .with_timer(tracing_subscriber::fmt::time::uptime())
        .with_filter(filter_fn(|meta| {
            let t = meta.target();
            t.contains("net") || t.contains("smsg") || t.contains("cmsg") || t.contains("auth")
        }));

    let lua_layer = tracing_subscriber::fmt::layer()
        .with_writer(lua_file)
        .with_ansi(false)
        .with_target(true)
        .with_timer(tracing_subscriber::fmt::time::uptime())
        .with_filter(filter_fn(|meta| {
            let t = meta.target();
            t.contains("lua")
        }));

    let couches = main_layer.and_then(gui_layer).and_then(net_layer).and_then(lua_layer);
    // TSK-1440 : feature `profil-systemes` (bevy/trace) : chronometre chaque systeme Bevy.
    #[cfg(feature = "profil-systemes")]
    let couches = couches.and_then(crate::profil_rendu::couche::CoucheDesSystemes);
    Some(Box::new(couches))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_directive_string() {
        let mut config = LoggingConfig::default();
        config.parse_directive_string("gui=trace,net=debug,warn");
        assert_eq!(config.default_level, "warn");
        assert_eq!(config.channel_levels.get("gui").map(String::as_str), Some("trace"));
        assert_eq!(config.channel_levels.get("net").map(String::as_str), Some("debug"));
    }

    #[test]
    fn test_to_filter_string_contains_channels() {
        let mut config = LoggingConfig::default();
        config.parse_directive_string("gui=trace");
        let filter = config.to_filter_string();
        assert!(filter.contains("quest3d_gui=trace"));
        assert!(filter.contains("gui=trace"));
    }
}
