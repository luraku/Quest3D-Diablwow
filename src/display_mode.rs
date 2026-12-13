//! TSK-460 : Gestion du mode plein écran et des options d'affichage.
//!
//! Supporte 3 modes de fenêtre :
//! 1. `BorderlessFullscreen` (Plein écran sans bordures, actif par défaut au lancement)
//! 2. `Fullscreen` (Plein écran exclusif)
//! 3. `Windowed` (Fenêtré standard)
//!
//! Permet la bascule dynamique via raccourcis clavier (`Alt+Entrée`, `F11`, `Cmd+F`)
//! et la persistance des préférences d'affichage.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use bevy::prelude::*;
#[allow(unused_imports)]
use bevy::window::{Monitor, MonitorSelection, PrimaryMonitor, PrimaryWindow, VideoModeSelection, WindowMode};
use serde::{Deserialize, Serialize};
use quest3d_plateforme::fs;
use std::path::PathBuf;

/// Les 3 modes d'affichage supportés par Quest3D (TSK-460).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DisplayModeKind {
    /// Mode 1 (Défaut) : Plein écran sans bordures adapté au bureau
    #[default]
    BorderlessFullscreen,
    /// Mode 2 : Plein écran matériel exclusif
    Fullscreen,
    /// Mode 3 : Fenêtre redimensionnable classique
    Windowed,
}

impl DisplayModeKind {
    /// Mode de la fenetre a sa creation. winit ne connait pas encore l'ecran
    /// courant : creer la fenetre en plein ecran exclusif paniquait (« Unable
    /// to get monitor », bevy_winit, retour du 27/09). Elle nait sans bordure
    /// et `apply_initial_display_mode_system` passe en exclusif ensuite.
    pub fn mode_a_la_creation(self) -> WindowMode {
        match self {
            Self::Fullscreen => Self::BorderlessFullscreen.to_bevy_window_mode(),
            autre => autre.to_bevy_window_mode(),
        }
    }

    /// Convertit le mode logique en `WindowMode` Bevy.
    pub fn to_bevy_window_mode(self) -> WindowMode {
        match self {
            Self::BorderlessFullscreen => WindowMode::BorderlessFullscreen(MonitorSelection::Current),
            #[cfg(target_os = "macos")]
            Self::Fullscreen => WindowMode::BorderlessFullscreen(MonitorSelection::Current),
            #[cfg(not(target_os = "macos"))]
            Self::Fullscreen => WindowMode::Fullscreen(MonitorSelection::Current, VideoModeSelection::Current),
            Self::Windowed => WindowMode::Windowed,
        }
    }

    /// Détermine le mode logique à partir d'un `WindowMode` Bevy.
    pub fn from_bevy_window_mode(mode: &WindowMode) -> Self {
        match mode {
            WindowMode::BorderlessFullscreen(_) => Self::BorderlessFullscreen,
            WindowMode::Fullscreen(..) => Self::Fullscreen,
            WindowMode::Windowed => Self::Windowed,
        }
    }

}

/// Événement de demande de changement de mode d'affichage.
#[derive(Message, Debug, Clone, Copy)]
pub struct SetDisplayModeEvent(pub DisplayModeKind);

/// Configuration et état persistant des options d'affichage.
#[derive(Resource, Debug, Clone, Serialize, Deserialize)]
pub struct DisplaySettings {
    /// Mode d'affichage configuré (Mode 1 par défaut au lancement).
    pub current_mode: DisplayModeKind,
    /// Mode plein écran préféré lors d'une bascule depuis le mode fenêtré.
    pub preferred_fullscreen: DisplayModeKind,
    /// TSK-593 -- taille de la fenêtre en mode fenêtré, en pixels logiques.
    /// `None` laisse Bevy choisir. Le champ est absent des fichiers écrits
    /// avant TSK-593, d'où le `serde(default)` : sans lui, un fichier existant
    /// deviendrait illisible et le mode choisi par l'utilisateur serait perdu.
    #[serde(default)]
    pub window_size: Option<(f32, f32)>,
}

/// TSK-593 -- lit une taille de fenêtre écrite `LARGEURxHAUTEUR` (`1280x720`).
pub fn parse_window_size(spec: &str) -> Option<(f32, f32)> {
    let (w, h) = spec.split_once(['x', 'X'])?;
    let w: f32 = w.trim().parse().ok()?;
    let h: f32 = h.trim().parse().ok()?;
    (w > 0.0 && h > 0.0).then_some((w, h))
}

impl Default for DisplaySettings {
    fn default() -> Self {
        Self {
            current_mode: DisplayModeKind::BorderlessFullscreen,
            preferred_fullscreen: DisplayModeKind::BorderlessFullscreen,
            window_size: None,
        }
    }
}

impl DisplaySettings {
    /// Chemin du fichier de configuration des préférences d'affichage.
    fn config_path() -> PathBuf {
        if let Some(mut dir) = dirs::config_dir() {
            dir.push("quest3d");
            dir.push("display_settings.json");
            dir
        } else {
            PathBuf::from("display_settings.json")
        }
    }

    /// Charge les paramètres d'affichage depuis le disque, ou renvoie les valeurs par défaut.
    pub fn load() -> Self {
        Self::load_from(&Self::config_path())
    }

    /// Sauvegarde les paramètres actuels sur le disque.
    pub fn save(&self) {
        self.save_to(&Self::config_path());
    }

    /// TSK-593 -- même lecture, sur un chemin choisi : l'aller-retour du
    /// réglage de taille se mesure ainsi sans écrire dans le fichier de
    /// configuration réel de l'utilisateur.
    pub fn load_from(path: &std::path::Path) -> Self {
        if path.existe() {
            if let Ok(data) = fs::read_to_string(path) {
                if let Ok(settings) = serde_json::from_str::<Self>(&data) {
                    return settings;
                }
            }
        }
        Self::default()
    }

    /// Pendant de [`Self::load_from`] pour l'écriture.
    pub fn save_to(&self, path: &std::path::Path) {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, json);
        }
    }
}

/// Système de démarrage appliquant le mode d'affichage configuré (BorderlessFullscreen par défaut).
pub fn apply_initial_display_mode_system(
    settings: Res<DisplaySettings>,
    monitors: Query<&Monitor, With<PrimaryMonitor>>,
    mut window_q: Query<&mut Window, With<PrimaryWindow>>,
    mut images: Local<u32>,
) {
    // Une fois : quand l'ecran est connu et la fenetre creee depuis quelques
    // images (voir `mode_a_la_creation`).
    if *images > 3 {
        return;
    }
    if monitors.is_empty() {
        return;
    }
    *images += 1;
    if *images <= 3 {
        return;
    }
    if let Ok(mut window) = window_q.single_mut() {
        let target_mode = settings.current_mode.to_bevy_window_mode();
        if window.mode != target_mode {
            info!(
                "TSK-460: Application du mode d'affichage initial : {:?}",
                settings.current_mode
            );
            window.mode = target_mode;
        }
    }
}

/// Système de bascule dynamique du mode plein écran, sur la touche
/// configurée (`Action::ToggleFullscreen`). Alt+Entrée et Cmd+F étaient
/// acceptés en dur : Entrée ouvrait aussi le chat, et F la touche d'interaction.
pub fn toggle_fullscreen_system(
    keyboard: Res<ButtonInput<KeyCode>>,
    bindings: Option<Res<crate::keybindings::KeyBindings>>,
    mut settings: ResMut<DisplaySettings>,
    mut window_q: Query<&mut Window, With<PrimaryWindow>>,
) {
    let should_toggle = bindings.is_some_and(|b| {
        crate::keybindings::action_just_pressed(&b, &keyboard, crate::keybindings::Action::ToggleFullscreen)
    });

    if should_toggle {
        if let Ok(mut window) = window_q.single_mut() {
            let current = DisplayModeKind::from_bevy_window_mode(&window.mode);
            let next_mode = match current {
                DisplayModeKind::Windowed => settings.preferred_fullscreen,
                DisplayModeKind::BorderlessFullscreen | DisplayModeKind::Fullscreen => {
                    DisplayModeKind::Windowed
                }
            };

            info!(
                "TSK-460: Bascule du mode d'affichage : {:?} -> {:?}",
                current, next_mode
            );
            window.mode = next_mode.to_bevy_window_mode();
            settings.current_mode = next_mode;
            if next_mode != DisplayModeKind::Windowed {
                settings.preferred_fullscreen = next_mode;
            }
            settings.save();
        }
    }
}

/// Système appliquant les événements explicites de changement de mode d'affichage.
pub fn apply_display_mode_events_system(
    mut events: MessageReader<SetDisplayModeEvent>,
    mut settings: ResMut<DisplaySettings>,
    mut window_q: Query<&mut Window, With<PrimaryWindow>>,
) {
    for event in events.read() {
        let new_mode = event.0;
        if let Ok(mut window) = window_q.single_mut() {
            info!("TSK-460: Changement explicite du mode d'affichage vers {:?}", new_mode);
            window.mode = new_mode.to_bevy_window_mode();
            settings.current_mode = new_mode;
            if new_mode != DisplayModeKind::Windowed {
                settings.preferred_fullscreen = new_mode;
            }
            settings.save();
        }
    }
}

/// TSK-593 -- Résolutions classiques de jeu, jusqu'au 1440p. Servent de repli
/// quand aucun moniteur n'expose ses modes vidéo (certains pilotes n'en
/// publient aucun, et un contexte sans écran n'en a pas).
pub const RESOLUTIONS_DE_REPLI: [(u32, u32); 10] = [
    (800, 600),
    (1024, 768),
    (1280, 720),
    (1280, 800),
    (1366, 768),
    (1600, 900),
    (1680, 1050),
    (1920, 1080),
    (1920, 1200),
    (2560, 1440),
];

/// TSK-593 -- Met en forme la liste proposée par le menu vidéo : doublons
/// retirés (un même format existe à plusieurs fréquences), ordre croissant,
/// repli sur les presets classiques si les moniteurs n'ont rien dit.
pub fn resolutions_proposees(modes: &[(u32, u32)]) -> Vec<(u32, u32)> {
    let mut tailles: Vec<(u32, u32)> = modes.to_vec();
    tailles.sort_unstable();
    tailles.dedup();
    if tailles.is_empty() {
        RESOLUTIONS_DE_REPLI.to_vec()
    } else {
        tailles
    }
}

/// Publie dans l'état Lua les résolutions des moniteurs (primaire et
/// secondaires) et la position de la fenêtre dans cette liste, pour que
/// `GetScreenResolutions` et `GetCurrentResolution` répondent au panneau vidéo.
pub fn publish_video_modes_system(
    lua: Option<Res<crate::gui_bridge::LuaRuntime>>,
    monitors: Query<&Monitor>,
    window_q: Query<&Window, With<PrimaryWindow>>,
) {
    let Some(lua) = lua else { return };
    let Ok(window) = window_q.single() else { return };

    let modes: Vec<(u32, u32)> = monitors
        .iter()
        .flat_map(|m| {
            m.video_modes
                .iter()
                .map(|v| (v.physical_size.x, v.physical_size.y))
        })
        .collect();
    let mut frequences: Vec<u32> = monitors
        .iter()
        .flat_map(|m| {
            m.video_modes
                .iter()
                .map(|v| v.refresh_rate_millihertz / 1000)
        })
        .collect();
    frequences.sort_unstable();
    frequences.dedup();
    if frequences.is_empty() {
        frequences.push(60);
    }

    let mut tailles = resolutions_proposees(&modes);
    let actuelle = (
        window.resolution.physical_width(),
        window.resolution.physical_height(),
    );
    // Une fenetre d'une taille absente des modes des moniteurs (fenetre
    // redimensionnee) est ajoutee a la liste : le client repond toujours par
    // une entree, et `UpdateMenuBarTop` (`UIParent.lua`) divise sa largeur
    // par sa hauteur sans garde (retour du 28/09).
    if actuelle.0 > 0 && actuelle.1 > 0 && !tailles.contains(&actuelle) {
        tailles.push(actuelle);
        tailles.sort_unstable();
    }
    let index = tailles
        .iter()
        .position(|t| *t == actuelle)
        .map(|i| i as u32 + 1)
        .unwrap_or(0);

    let Ok(engine) = lua.0.read() else { return };
    let mut st = engine.state.write();
    let nouvelles: Vec<String> = tailles.iter().map(|(w, h)| format!("{w}x{h}")).collect();
    if st.screen_resolutions != nouvelles {
        info!(
            "TSK-593: {} resolutions proposees au menu video ({} modes lus sur les moniteurs)",
            nouvelles.len(),
            modes.len()
        );
        st.screen_resolutions = nouvelles;
    }
    st.refresh_rates = frequences;
    st.current_resolution = index;
}

/// TSK-593 -- Taille correspondant à l'index 1-based choisi dans le menu
/// vidéo. L'index `0` est la convention FrameXML pour « taille personnalisée »
/// (la fenêtre ne correspond à aucune entrée) et ne désigne donc aucune
/// résolution ; un index hors liste non plus, la liste étant republiée à
/// chaque frame depuis les moniteurs réellement branchés.
pub fn taille_pour_index(resolutions: &[String], index: u32) -> Option<(f32, f32)> {
    let rang = (index as usize).checked_sub(1)?;
    parse_window_size(resolutions.get(rang)?)
}

/// Taille de fenetre qui tient sur un ecran de `ecran` pixels physiques : au
/// plus 90 % de chaque dimension, proportions gardees. Une fenetre de la
/// taille de l'ecran (3456x2234 sur un Retina) est rognee par macOS sous la
/// barre de menus (1946) alors que Bevy garde la taille demandee pour ses
/// textures de profondeur : le rendu s'arretait sur « Attachments differing
/// sizes » (retour du 27/09).
pub fn taille_qui_tient(taille: (f32, f32), ecran: (f32, f32)) -> (f32, f32) {
    let (w, h) = taille;
    let echelle = (ecran.0 * 0.9 / w).min(ecran.1 * 0.9 / h).min(1.0);
    ((w * echelle).floor(), (h * echelle).floor())
}

/// Taille physique de l'ecran principal, si connue.
fn ecran_principal(monitors: &Query<&Monitor, With<PrimaryMonitor>>) -> Option<(f32, f32)> {
    monitors.iter().next().map(|m| (m.physical_width as f32, m.physical_height as f32))
}

/// Au demarrage, ramene une taille enregistree trop grande (fichier ecrit
/// avant ce correctif).
pub fn borner_la_fenetre_au_demarrage_system(
    monitors: Query<&Monitor, With<PrimaryMonitor>>,
    mut settings: ResMut<DisplaySettings>,
    mut window_q: Query<&mut Window, With<PrimaryWindow>>,
    mut fait: Local<bool>,
) {
    if *fait {
        return;
    }
    let Some(ecran) = ecran_principal(&monitors) else { return };
    *fait = true;
    if settings.current_mode != DisplayModeKind::Windowed {
        return;
    }
    let Some(taille) = settings.window_size else { return };
    let bornee = taille_qui_tient(taille, ecran);
    if bornee == taille {
        return;
    }
    warn!("TSK-696: fenetre {taille:?} plus grande que l'ecran {ecran:?}, ramenee a {bornee:?}");
    if let Ok(mut window) = window_q.single_mut() {
        window.resolution.set_physical_resolution(bornee.0 as u32, bornee.1 as u32);
    }
    settings.window_size = Some(bornee);
    settings.save();
}

/// Applique le changement de résolution demandé depuis le menu vidéo.
pub fn apply_pending_resolution_system(
    lua: Option<Res<crate::gui_bridge::LuaRuntime>>,
    monitors: Query<&Monitor, With<PrimaryMonitor>>,
    mut settings: ResMut<DisplaySettings>,
    mut window_q: Query<&mut Window, With<PrimaryWindow>>,
) {
    let Some(lua) = lua else { return };
    let demande = {
        let Ok(engine) = lua.0.read() else { return };
        let mut st = engine.state.write();
        let Some(index) = st.pending_resolution.take() else {
            return;
        };
        taille_pour_index(&st.screen_resolutions, index)
    };
    let Some(demande) = demande else { return };
    let (w, h) = ecran_principal(&monitors).map(|e| taille_qui_tient(demande, e)).unwrap_or(demande);
    let Ok(mut window) = window_q.single_mut() else {
        return;
    };

    info!("TSK-593: resolution demandee par le menu video : {w}x{h}");
    window.resolution.set_physical_resolution(w as u32, h as u32);
    // Une taille n'a de sens qu'en fenêtre : en plein écran la fenêtre suit
    // l'écran et la demande resterait sans effet visible.
    window.mode = WindowMode::Windowed;
    settings.current_mode = DisplayModeKind::Windowed;
    settings.window_size = Some((w, h));
    settings.save();
}

/// TSK-696 -- Mode demande par les cases « Windowed Mode » (`gxWindow`) et
/// « Maximized » (`gxMaximize`) du panneau video du client : decocher la
/// premiere est le plein ecran exclusif ; « Maximized » ne compte qu'en fenetre.
pub fn mode_depuis_cvars(gx_window: &str, gx_maximize: &str) -> DisplayModeKind {
    match (gx_window.trim() == "1", gx_maximize.trim() == "1") {
        (false, _) => DisplayModeKind::Fullscreen,
        (true, true) => DisplayModeKind::BorderlessFullscreen,
        (true, false) => DisplayModeKind::Windowed,
    }
}

/// Pendant de [`mode_depuis_cvars`] : valeurs `(gxWindow, gxMaximize)` qui
/// decrivent le mode reel.
pub fn cvars_depuis_mode(mode: DisplayModeKind) -> (&'static str, &'static str) {
    match mode {
        DisplayModeKind::Fullscreen => ("0", "0"),
        DisplayModeKind::BorderlessFullscreen => ("1", "1"),
        DisplayModeKind::Windowed => ("1", "0"),
    }
}

/// TSK-696 -- Relie les deux CVars au mode d'affichage. Le mode reel est
/// reecrit dans les CVars au demarrage et a chaque changement (touche de
/// bascule, resolution) ; une valeur posee par le panneau (Okay) qui differe
/// de la derniere ecrite demande le mode correspondant.
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn pont_cvars_affichage_system(
    lua: Option<Res<crate::gui_bridge::LuaRuntime>>,
    settings: Res<DisplaySettings>,
    mut events: MessageWriter<SetDisplayModeEvent>,
    mut ecrit: Local<Option<(usize, DisplayModeKind, (String, String))>>,
) {
    let Some(lua) = lua else { return };
    let Ok(engine) = lua.0.read() else { return };
    let Ok(cvars) = engine.lua.globals().get::<quest3d_lua::mlua::Table>("__QUEST3D_CVARS__") else { return };
    let lire = |nom: &str| cvars.get::<Option<String>>(nom).ok().flatten().unwrap_or_default();
    let lues = (lire("gxWindow"), lire("gxMaximize"));

    // Une table recreee (runtime Lua recharge) repart des valeurs par defaut
    // du client : ce n'est pas un choix du joueur, on y reecrit le mode reel.
    let table = cvars.to_pointer() as usize;
    let mode = settings.current_mode;
    let a_jour = ecrit.as_ref().is_some_and(|(t, m, _)| *t == table && *m == mode);
    if !a_jour {
        let (w, m) = cvars_depuis_mode(mode);
        let _ = cvars.set("gxWindow", w);
        let _ = cvars.set("gxMaximize", m);
        *ecrit = Some((table, mode, (w.to_string(), m.to_string())));
        return;
    }
    let Some((_, _, derniere)) = ecrit.as_mut() else { return };
    if lues == *derniere {
        return;
    }
    let demande = mode_depuis_cvars(&lues.0, &lues.1);
    info!("TSK-696: gxWindow={} gxMaximize={} -> {:?}", lues.0, lues.1, demande);
    *derniere = lues;
    if demande != mode {
        events.write(SetDisplayModeEvent(demande));
    }
}

/// Plugin Bevy autonome gérant les modes plein écran de Quest3D.
pub struct DisplayModePlugin;

impl Plugin for DisplayModePlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(DisplaySettings::load())
            .add_message::<SetDisplayModeEvent>()

            .add_systems(
                Update,
                (
                    apply_initial_display_mode_system,
                    toggle_fullscreen_system,
                    apply_display_mode_events_system,
                    publish_video_modes_system,
                    apply_pending_resolution_system,
                    pont_cvars_affichage_system,
                    borner_la_fenetre_au_demarrage_system,
                ),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Retour du 27/09 : jamais d'exclusif a la creation de la fenetre.
    #[test]
    fn la_fenetre_ne_nait_pas_en_exclusif() {
        assert!(matches!(DisplayModeKind::Fullscreen.mode_a_la_creation(), WindowMode::BorderlessFullscreen(_)));
        assert_eq!(DisplayModeKind::Windowed.mode_a_la_creation(), WindowMode::Windowed);
    }

    /// Retour du 27/09 : une fenetre de la taille de l'ecran est ramenee.
    #[test]
    fn une_fenetre_trop_grande_est_ramenee_sur_l_ecran() {
        let ecran = (3456.0, 2234.0);
        let (w, h) = taille_qui_tient((3456.0, 2234.0), ecran);
        assert!(w <= 3456.0 * 0.9 && h <= 2234.0 * 0.9);
        assert!(((w / h) - 3456.0 / 2234.0).abs() < 0.01, "proportions gardees");
        assert_eq!(taille_qui_tient((1280.0, 720.0), ecran), (1280.0, 720.0));
    }

    /// TSK-696 -- les trois modes et les deux cases du panneau video.
    #[test]
    fn les_cases_du_panneau_video_choisissent_le_mode() {
        assert_eq!(mode_depuis_cvars("0", "0"), DisplayModeKind::Fullscreen);
        assert_eq!(mode_depuis_cvars("0", "1"), DisplayModeKind::Fullscreen, "Maximized seul est sans effet");
        assert_eq!(mode_depuis_cvars("1", "1"), DisplayModeKind::BorderlessFullscreen);
        assert_eq!(mode_depuis_cvars("1", "0"), DisplayModeKind::Windowed);
        for mode in [DisplayModeKind::Fullscreen, DisplayModeKind::BorderlessFullscreen, DisplayModeKind::Windowed] {
            let (w, m) = cvars_depuis_mode(mode);
            assert_eq!(mode_depuis_cvars(w, m), mode, "aller-retour {mode:?}");
        }
    }

    #[test]
    fn test_display_mode_default_is_borderless() {
        let settings = DisplaySettings::default();
        assert_eq!(settings.current_mode, DisplayModeKind::BorderlessFullscreen);
        assert_eq!(
            settings.preferred_fullscreen,
            DisplayModeKind::BorderlessFullscreen
        );
    }

    #[test]
    fn test_window_mode_conversions() {
        let borderless = DisplayModeKind::BorderlessFullscreen;
        let bevy_mode = borderless.to_bevy_window_mode();
        assert_eq!(
            DisplayModeKind::from_bevy_window_mode(&bevy_mode),
            DisplayModeKind::BorderlessFullscreen
        );

        let windowed = DisplayModeKind::Windowed;
        let bevy_mode = windowed.to_bevy_window_mode();
        assert_eq!(
            DisplayModeKind::from_bevy_window_mode(&bevy_mode),
            DisplayModeKind::Windowed
        );
    }

    #[test]
    fn taille_de_fenetre_lue_depuis_la_ligne_de_commande() {
        assert_eq!(parse_window_size("1280x720"), Some((1280.0, 720.0)));
        assert_eq!(parse_window_size("800X600"), Some((800.0, 600.0)));
        assert_eq!(parse_window_size("1280"), None);
        assert_eq!(parse_window_size("0x720"), None);
        assert_eq!(parse_window_size("largexhaut"), None);
    }

    #[test]
    fn la_liste_vient_des_moniteurs_et_retombe_sur_les_presets() {
        // Un meme format revient a chaque frequence de rafraichissement : sans
        // dedup le menu afficherait la meme ligne plusieurs fois.
        let modes = [(1920, 1080), (1280, 720), (1920, 1080), (2560, 1440)];
        assert_eq!(
            resolutions_proposees(&modes),
            vec![(1280, 720), (1920, 1080), (2560, 1440)]
        );

        let repli = resolutions_proposees(&[]);
        assert_eq!(repli, RESOLUTIONS_DE_REPLI.to_vec());
        assert_eq!(repli.last(), Some(&(2560, 1440)), "presets jusqu'au 1440p");
    }

    #[test]
    fn le_choix_du_menu_designe_une_taille_ou_rien() {
        let liste = vec!["1280x720".to_string(), "1920x1080".to_string()];
        assert_eq!(taille_pour_index(&liste, 1), Some((1280.0, 720.0)));
        assert_eq!(taille_pour_index(&liste, 2), Some((1920.0, 1080.0)));

        // « Taille personnalisee » : la fenetre ne correspond a aucune entree.
        // L'index est 1-based, donc ce cas doit sortir avant toute soustraction.
        assert_eq!(taille_pour_index(&liste, 0), None);

        // La liste est republiee a chaque frame depuis les moniteurs branches :
        // un index choisi avant un debranchement peut la deborder.
        assert_eq!(taille_pour_index(&liste, 3), None);
        assert_eq!(taille_pour_index(&[], 1), None);
    }

    #[test]
    fn la_taille_choisie_dans_le_menu_est_relue_au_lancement_suivant() {
        // Ecrit dans un fichier temporaire : le reglage reel de l'utilisateur
        // ne doit pas bouger parce qu'un test tourne.
        let fichier = quest3d_plateforme::env::temp_dir().join(format!(
            "quest3d_display_settings_{}.json",
            std::process::id()
        ));
        let _ = fs::remove_file(&fichier);

        // Ce qu'ecrit `apply_pending_resolution_system` apres un choix dans le
        // menu video : la taille, et le mode fenetre qu'elle implique.
        let choisi = DisplaySettings {
            current_mode: DisplayModeKind::Windowed,
            preferred_fullscreen: DisplayModeKind::BorderlessFullscreen,
            window_size: Some((1600.0, 900.0)),
        };
        choisi.save_to(&fichier);

        let relu = DisplaySettings::load_from(&fichier);
        assert_eq!(relu.window_size, Some((1600.0, 900.0)));
        assert_eq!(relu.current_mode, DisplayModeKind::Windowed);
        assert_eq!(
            relu.preferred_fullscreen,
            DisplayModeKind::BorderlessFullscreen,
            "le mode plein ecran prefere survit au passage en fenetre"
        );

        let _ = fs::remove_file(&fichier);
        // Un fichier absent ne doit pas empecher le lancement.
        assert_eq!(DisplaySettings::load_from(&fichier).window_size, None);
    }

    #[test]
    fn un_reglage_ecrit_avant_tsk593_reste_lisible() {
        // Sans `serde(default)` sur `window_size`, ce JSON serait rejete et le
        // mode choisi par l'utilisateur retomberait sur la valeur par defaut.
        let ancien = r#"{"current_mode":"Windowed","preferred_fullscreen":"Fullscreen"}"#;
        let settings: DisplaySettings = serde_json::from_str(ancien).expect("lecture");
        assert_eq!(settings.current_mode, DisplayModeKind::Windowed);
        assert_eq!(settings.window_size, None);
    }
}
