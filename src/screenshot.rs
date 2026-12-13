use bevy::prelude::*;
use bevy::render::view::screenshot::{save_to_disk, Screenshot};
use std::path::PathBuf;

use crate::keybindings::{Action, KeyBindings};

/// Ressource gérant l'affichage éphémère du message Toast de capture d'écran
#[derive(Resource, Default)]
pub struct ScreenshotToast {
    pub message: Option<String>,
    pub timer: f32,
}

impl ScreenshotToast {
    pub fn trigger(&mut self, path: &str) {
        self.message = Some(format!("📸 Capture d'écran enregistrée : {path}"));
        self.timer = 3.5;
    }
}

/// Plugin gérant les captures d'écran en jeu (PrintScreen / F11)
pub struct ScreenshotPlugin;

impl Plugin for ScreenshotPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ScreenshotToast>()
            .add_systems(Update, screenshot_input_system);
    }
}

/// Écoute les touches de capture d'écran et déclenche l'enregistrement dans screenshots/
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn screenshot_input_system(
    mut commands: Commands,
    keyboard: Res<ButtonInput<KeyCode>>,
    bindings: Option<Res<KeyBindings>>,
    mut toast: ResMut<ScreenshotToast>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    names: Option<Res<crate::net_entities::NameCache>>,
    guid: Option<Res<crate::net_shared::LocalPlayerGuid>>,
    position: Option<Res<crate::net_shared::PlayerWorldPos>>,
) {
    // PrintScreen, F12, F10 et Cmd/Ctrl+S etaient aussi acceptees en dur :
    // F12 est la deconnexion et F10 le menu des touches, qui partaient donc
    // avec chaque capture.
    // Interface Lua : la touche passe par la commande SCREENSHOT du client,
    // dont le corps appelle `TakeScreenshot()`.
    let demandee_par_le_lua = lua_runtime
        .as_ref()
        .and_then(|r| r.0.read().ok())
        .is_some_and(|e| std::mem::take(&mut e.state.write().capture_demandee));
    let triggered = demandee_par_le_lua
        || bindings.is_some_and(|b| crate::keybindings::action_just_pressed(&b, &keyboard, Action::TakeScreenshot));

    if triggered {
        let dir = PathBuf::from("screenshots");
        if let Err(e) = quest3d_plateforme::fs::create_dir_all(&dir) {
            warn!("screenshot: impossible de créer le dossier screenshots/ : {e}");
            return;
        }

        let now = quest3d_plateforme::time::SystemTime::now();
        let timestamp = now
            .duration_since(quest3d_plateforme::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        // TSK-798 : personnage, zone et coordonnees dans le nom.
        let perso = names
            .as_ref()
            .zip(guid.as_ref())
            .and_then(|(n, g)| n.players.get(&g.0).cloned())
            .or_else(|| {
                // Le joueur local n'est pas toujours dans `NameCache` : son nom
                // est celui que le Lua affiche sur `UnitName("player")`.
                let e = lua_runtime.as_ref()?.0.read().ok()?;
                let st = e.state.read();
                st.player.exists.then(|| st.player.name.clone())
            });
        let zone = lua_runtime
            .as_ref()
            .and_then(|r| r.0.read().ok())
            .map(|e| e.state.read().zone_courante.zone.clone())
            .unwrap_or_default();
        let pos = position.as_ref().and_then(|p| p.0).map(|v| (v.x, v.y));
        let nanos = now.duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
        let path = dir.join(format!("{}.jpg", crate::nom_capture::nom(perso.as_deref(), &zone, pos, timestamp, nanos)));
        crate::nom_capture::ecrire_meta(&path, perso.as_deref(), &zone, pos);
        let path_str = path.to_string_lossy().to_string();

        info!("📸 Capture d'écran enregistrée (JPEG optimisé) : {path_str}");
        toast.trigger(&path_str);
        if let Some(engine) = lua_runtime.as_ref().and_then(|r| r.0.read().ok()) {
            if let Err(e) = engine.fire_event("SCREENSHOT_SUCCEEDED", &[]) {
                warn!("screenshot: SCREENSHOT_SUCCEEDED en echec : {e}");
            }
        }

        commands
            .spawn(Screenshot::primary_window())
            .observe(save_to_disk(path));
    }
}
