//! Module `settings_native` (TSK-459 phase 3) : remplacement natif FrameXML
//! du panneau d'options egui (`settings::settings_ui_system`). `SettingsFrame`
//! est injecté dans le document unique `hud_native::HUD_FRAMEXML` (même
//! convention que `merchant_native`/`loot_native`), ouvert/fermé par la même
//! ressource `VisualOptionsOpen` (touche 'O').
//!
//! Écarts assumés par rapport à `settings.rs` (première passe native) :
//! - `quest3d-gui` déclare les genres `Slider`/`CheckButton` dans
//!   `WidgetKind` mais ne les rend ni ne les rend interactifs (aucun bras de
//!   `match` dans `render.rs`/`input.rs`) -- tous les réglages continus
//!   (curseurs) sont donc remplacés par des boutons à valeurs discrètes
//!   (même idiome que la distance de vue/vitesse de déplacement déjà
//!   présentes dans `settings.rs`), et toutes les cases à cocher par des
//!   boutons bascule dont le texte affiche l'état courant.
//! - Luminosité (exposition caméra / lumière ambiante / soleil), distance et
//!   biais des ombres, intensité/turbulence de la brume volumétrique et
//!   vitesse du défilement du temps restent aux valeurs par défaut
//!   (`Default::default()` de chaque ressource) : pas de curseur fin pour
//!   les régler, seuls les interrupteurs marche/arrêt sont exposés.
//! - Pas d'infobulle au survol (pas de `GameTooltip`).
//! - Le dossier de musique locale (`MusicPlaylist::directory`) est édité via
//!   un `EditBox` natif (`SettingsDirectoryEditBox`, masqué si
//!   `zone_driven`) ; la frappe clavier passe par le système générique
//!   `quest3d_gui::focus::keyboard_text_input_system`, et le bouton
//!   "Rafraichir" (`SettingsMusicRescanButton`) applique le texte saisi via
//!   `MusicPlaylist::rescan()`. Le champ n'est resynchronisé depuis
//!   `playlist.directory` qu'une seule fois (`SettingsNativeState::directory_synced`)
//!   pour ne jamais écraser la frappe en cours.

use bevy::prelude::*;
use quest3d_gui::{GuiInputEvent, GuiState};

use crate::gui_widget_sync::{reload, set_text, set_visible};
use crate::music::MusicPlaylist;
use crate::settings::{GraphicFilter, GraphicFilterMode, PlayerMovementSpeed, QuestTrailOption, VisualOptionsOpen};
use crate::shadows::ShadowSettings;
use crate::sky::{
    GameTimeState, WeatherSettings, WEATHER_TYPE_FINE, WEATHER_TYPE_RAIN, WEATHER_TYPE_SNOW, WEATHER_TYPE_STORM,
};
use crate::tiles::ViewDistance;
use crate::volumetric::VolumetricSettings;

#[derive(PartialEq, Eq, Clone, Copy, Default)]
enum SettingsTab {
    #[default]
    Video,
    Audio,
}

#[derive(Resource, Default)]
pub struct SettingsNativeState {
    tab: SettingsTab,
    /// Le champ `SettingsDirectoryEditBox` n'est initialisé qu'une fois avec
    /// `MusicPlaylist::directory` -- ensuite laissé à la frappe utilisateur,
    /// jamais réécrasé à chaque frame (comme le ferait un `set_text`
    /// inconditionnel).
    directory_synced: bool,
}

fn small_button_xml(name: &str, label: &str, x: i32, y: i32, width: i32) -> String {
    // TSK-676 : `<< Precedent` posait un `<` brut dans l'attribut `text` ;
    // le parseur y perdait l'imbrication et tout le bloc suivant du HUD
    // (`TradeSkillFrame`) devenait enfant de `SettingsFrame`, donc cache.
    let label = label.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        r#"
                <Button name="{name}">
                    <Size><AbsDimension x="{width}" y="24"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="{x}" y="{y}"/></Offset></Anchor></Anchors>
                    <Layers>
                        <Layer level="BACKGROUND">
                            <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                                <Size><AbsDimension x="{width}" y="24"/></Size>
                                <Anchors><Anchor point="CENTER"/></Anchors>
                            <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                        </Texture>
                        </Layer>
                        <Layer level="ARTWORK"><FontString name="{name}Text" text="{label}"/></Layer>
                    </Layers>
                </Button>
"#
    )
}

fn label_xml(name: &str, x: i32, y: i32, width: i32) -> String {
    format!(
        r#"
                <FontString name="{name}" text="">
                    <Size><AbsDimension x="{width}" y="20"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="{x}" y="{y}"/></Offset></Anchor></Anchors>
                </FontString>
"#
    )
}

fn full_width_toggle_xml(name: &str, y: i32) -> String {
    small_button_xml(name, "", 0, y, 420)
}

fn edit_box_xml(name: &str, x: i32, y: i32, width: i32) -> String {
    format!(
        r#"
                <EditBox name="{name}">
                    <Size><AbsDimension x="{width}" y="24"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="{x}" y="{y}"/></Offset></Anchor></Anchors>
                </EditBox>
"#
    )
}

pub fn settings_framexml() -> String {
    let mut video = String::new();
    video.push_str(&label_xml("SettingsFilterLabel", 0, -4, 260));
    video.push_str(&small_button_xml("SettingsFilterNextButton", "Suivant >", 264, -4, 90));
    video.push_str(&small_button_xml("SettingsFilterResetButton", "Defaut", 358, -4, 62));

    video.push_str(&label_xml("SettingsDistanceLabel", 0, -34, 180));
    video.push_str(&small_button_xml("SettingsDistance1Button", "1", 184, -34, 44));
    video.push_str(&small_button_xml("SettingsDistance3Button", "3", 231, -34, 44));
    video.push_str(&small_button_xml("SettingsDistance5Button", "5", 278, -34, 44));
    video.push_str(&small_button_xml("SettingsDistance8Button", "8", 325, -34, 44));

    video.push_str(&label_xml("SettingsSpeedLabel", 0, -64, 180));
    video.push_str(&small_button_xml("SettingsSpeedWowButton", "7", 184, -64, 44));
    video.push_str(&small_button_xml("SettingsSpeedFastButton", "20", 231, -64, 44));
    video.push_str(&small_button_xml("SettingsSpeedDevButton", "40", 278, -64, 44));
    video.push_str(&small_button_xml("SettingsSpeedFlashButton", "80", 325, -64, 44));

    video.push_str(&label_xml("SettingsFovLabel", 0, -94, 180));
    video.push_str(&small_button_xml("SettingsFov50Button", "50", 184, -94, 58));
    video.push_str(&small_button_xml("SettingsFov60Button", "60", 245, -94, 58));
    video.push_str(&small_button_xml("SettingsFov90Button", "90", 306, -94, 58));

    video.push_str(&full_width_toggle_xml("SettingsQuestTrailButton", -128));
    video.push_str(&full_width_toggle_xml("SettingsShadowsButton", -158));
    video.push_str(&full_width_toggle_xml("SettingsVolumetricButton", -188));
    video.push_str(&full_width_toggle_xml("SettingsDayNightButton", -218));

    video.push_str(&label_xml("SettingsTimeLabel", 0, -248, 180));
    video.push_str(&small_button_xml("SettingsTimeDawnButton", "06h", 184, -248, 58));
    video.push_str(&small_button_xml("SettingsTimeNoonButton", "12h", 245, -248, 58));
    video.push_str(&small_button_xml("SettingsTimeDuskButton", "18h", 306, -248, 58));
    video.push_str(&small_button_xml("SettingsTimeNightButton", "00h", 367, -248, 53));

    video.push_str(&full_width_toggle_xml("SettingsWeatherParticlesButton", -278));
    video.push_str(&full_width_toggle_xml("SettingsWeatherManualButton", -308));

    video.push_str(&label_xml("SettingsWeatherLabel", 0, -338, 180));
    video.push_str(&small_button_xml("SettingsWeatherClearButton", "Clair", 184, -338, 58));
    video.push_str(&small_button_xml("SettingsWeatherRainButton", "Pluie", 245, -338, 58));
    video.push_str(&small_button_xml("SettingsWeatherSnowButton", "Neige", 306, -338, 58));
    video.push_str(&small_button_xml("SettingsWeatherStormButton", "Orage", 367, -338, 53));

    let mut audio = String::new();
    audio.push_str(&label_xml("SettingsMusicLabel", 0, -4, 200));
    audio.push_str(&small_button_xml("SettingsMusicVolDownButton", "-10%", 204, -4, 54));
    audio.push_str(&small_button_xml("SettingsMusicVolUpButton", "+10%", 262, -4, 54));
    audio.push_str(&small_button_xml("SettingsMusicMuteButton", "Mute", 320, -4, 54));

    audio.push_str(&label_xml("SettingsAmbienceLabel", 0, -34, 200));
    audio.push_str(&small_button_xml("SettingsAmbienceVolDownButton", "-10%", 204, -34, 54));
    audio.push_str(&small_button_xml("SettingsAmbienceVolUpButton", "+10%", 262, -34, 54));
    audio.push_str(&small_button_xml("SettingsAmbienceMuteButton", "Mute", 320, -34, 54));

    audio.push_str(&label_xml("SettingsEffectsLabel", 0, -64, 200));
    audio.push_str(&small_button_xml("SettingsEffectsVolDownButton", "-10%", 204, -64, 54));
    audio.push_str(&small_button_xml("SettingsEffectsVolUpButton", "+10%", 262, -64, 54));
    audio.push_str(&small_button_xml("SettingsEffectsMuteButton", "Mute", 320, -64, 54));

    // TSK-496 -- lecteur MP3 d'ambiance ; les widgets ci-dessus
    // (Musique/Ambiance/Effets, TSK-467) restent décoratifs (pas de volume
    // séparé câblé pour l'instant), le lecteur MP3 réel vit dans ce bloc.
    audio.push_str(&full_width_toggle_xml("SettingsMusicEnabledButton", -100));
    audio.push_str(&label_xml("SettingsVolumeLabel", 0, -134, 420));
    audio.push_str(&small_button_xml("SettingsVolume0Button", "0%", 0, -158, 78));
    audio.push_str(&small_button_xml("SettingsVolume25Button", "25%", 84, -158, 78));
    audio.push_str(&small_button_xml("SettingsVolume50Button", "50%", 168, -158, 78));
    audio.push_str(&small_button_xml("SettingsVolume75Button", "75%", 252, -158, 78));
    audio.push_str(&small_button_xml("SettingsVolume100Button", "100%", 336, -158, 84));
    audio.push_str(&small_button_xml("SettingsMusicPrevButton", "<< Precedent", 0, -192, 136));
    audio.push_str(&small_button_xml("SettingsMusicPlayPauseButton", "Lecture", 140, -192, 136));
    audio.push_str(&small_button_xml("SettingsMusicStopButton", "Stop", 280, -192, 60));
    audio.push_str(&small_button_xml("SettingsMusicSkipButton", "Suivant >>", 344, -192, 76));
    audio.push_str(&full_width_toggle_xml("SettingsMusicShuffleButton", -226));
    audio.push_str(&label_xml("SettingsMusicTrackText", 0, -256, 420));
    audio.push_str(&label_xml("SettingsMusicStatusText", 0, -280, 420));
    audio.push_str(&label_xml("SettingsMusicZoneText", 0, -304, 420));
    audio.push_str(&label_xml("SettingsMusicDirectoryLabel", 0, -334, 420));
    audio.push_str(&edit_box_xml("SettingsDirectoryEditBox", 0, -358, 300));
    audio.push_str(&small_button_xml("SettingsMusicRescanButton", "Rafraichir", 308, -358, 112));

    format!(
        r#"
    <!-- 14. REGLAGES VIDEO/AUDIO (SettingsFrame, TSK-459 phase 3 / TSK-467) --
         Textures officielles Blizzard UI-DialogBox-Background et UI-DialogBox-Border. -->
    <Frame name="SettingsFrame" frameStrata="DIALOG" hidden="true" movable="true">
        <Size>
            <AbsDimension x="480" y="470"/>
        </Size>
        <Anchors>
            <Anchor point="CENTER">
                <Offset>
                    <AbsDimension x="0" y="0"/>
                </Offset>
            </Anchor>
        </Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <Texture name="SettingsFrameBackground" file="Interface\DialogFrame\UI-DialogBox-Background">
                    <Size><AbsDimension x="480" y="470"/></Size>
                    <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                </Texture>
            </Layer>
            <Layer level="ARTWORK">
                <FontString name="SettingsFrameTitle" text="Options">
                    <Size><AbsDimension x="300" y="16"/></Size>
                    <Anchors><Anchor point="TOP"><Offset><AbsDimension x="0" y="-12"/></Offset></Anchor></Anchors>
                </FontString>
            </Layer>
        </Layers>
        <Frames>
            <Button name="SettingsFrameCloseButton">
                <Size><AbsDimension x="32" y="32"/></Size>
                <Anchors><Anchor point="TOPRIGHT"><Offset><AbsDimension x="-14" y="-8"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="ARTWORK">
                        <Texture file="Interface\Buttons\UI-Panel-MinimizeButton-Up">
                            <Size><AbsDimension x="32" y="32"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        </Texture>
                    </Layer>
                </Layers>
            </Button>
            <Button name="SettingsFrameTabVideoButton">
                <Size><AbsDimension x="130" y="24"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="20" y="-36"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="130" y="24"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="SettingsFrameTabVideoButtonText" text="Vidéo"/></Layer>
                </Layers>
            </Button>
            <Button name="SettingsFrameTabAudioButton">
                <Size><AbsDimension x="130" y="24"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="156" y="-36"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="130" y="24"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="SettingsFrameTabAudioButtonText" text="Audio"/></Layer>
                </Layers>
            </Button>
            <Frame name="SettingsVideoPanel" hidden="true">
                <Size><AbsDimension x="440" y="390"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="20" y="-68"/></Offset></Anchor></Anchors>
                <Frames>
{video}
                </Frames>
            </Frame>
            <Frame name="SettingsAudioPanel" hidden="true">
                <Size><AbsDimension x="440" y="390"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="20" y="-68"/></Offset></Anchor></Anchors>
                <Frames>
{audio}
                </Frames>
            </Frame>
        </Frames>
    </Frame>
"#
    )
}

fn on_off(value: bool) -> &'static str {
    if value {
        "ON"
    } else {
        "OFF"
    }
}

fn filter_label(mode: GraphicFilterMode) -> &'static str {
    match mode {
        GraphicFilterMode::Standard => "Standard (WoW Classique)",
        GraphicFilterMode::CartoonCelShading => "Cartoon / Cel-Shading",
        GraphicFilterMode::FantasyVibrant => "Fantasy Feerique",
        GraphicFilterMode::CinematicRealistic => "Cinematique Realiste",
        GraphicFilterMode::FilmNoirVintage => "Film Noir & Vintage",
        GraphicFilterMode::StealthShadows => "Vision des Ombres (Furtivite)",
    }
}

fn next_filter(mode: GraphicFilterMode) -> GraphicFilterMode {
    match mode {
        GraphicFilterMode::Standard => GraphicFilterMode::CartoonCelShading,
        GraphicFilterMode::CartoonCelShading => GraphicFilterMode::FantasyVibrant,
        GraphicFilterMode::FantasyVibrant => GraphicFilterMode::CinematicRealistic,
        GraphicFilterMode::CinematicRealistic => GraphicFilterMode::FilmNoirVintage,
        GraphicFilterMode::FilmNoirVintage => GraphicFilterMode::StealthShadows,
        GraphicFilterMode::StealthShadows => GraphicFilterMode::Standard,
    }
}

fn get_text(gui_state: &GuiState, name: &str) -> String {
    gui_state
        .arena
        .by_name
        .get(name)
        .and_then(|&idx| gui_state.arena.nodes[idx].text.clone())
        .unwrap_or_default()
}

fn weather_label(weather_type: u32) -> &'static str {
    match weather_type {
        WEATHER_TYPE_RAIN => "Pluie",
        WEATHER_TYPE_SNOW => "Neige",
        WEATHER_TYPE_STORM => "Orage",
        crate::sky::WEATHER_TYPE_HEAVY_RAIN => "Pluie battante",
        crate::sky::WEATHER_TYPE_BLIZZARD => "Tempete de neige",
        crate::sky::WEATHER_TYPE_FOG => "Brouillard",
        crate::sky::WEATHER_TYPE_SANDSTORM => "Tempete de sable",
        crate::sky::WEATHER_TYPE_TORNADO => "Tornade",
        _ => "Ciel clair",
    }
}

#[allow(clippy::too_many_arguments)]
pub fn settings_native_ui_system(
    mut gui_state: ResMut<GuiState>,
    mut state: ResMut<SettingsNativeState>,
    mut open: ResMut<VisualOptionsOpen>,
    mut view_distance: ResMut<ViewDistance>,
    mut move_speed: ResMut<PlayerMovementSpeed>,
    mut filter: ResMut<GraphicFilter>,
    mut quest_trail: ResMut<QuestTrailOption>,
    mut proj_q: Query<&mut Projection, (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    mut shadow_settings: ResMut<ShadowSettings>,
    mut volumetric_settings: ResMut<VolumetricSettings>,
    mut playlist: ResMut<MusicPlaylist>,
    mut game_time: ResMut<GameTimeState>,
    mut weather_settings: ResMut<WeatherSettings>,
    mut gui_events: MessageReader<GuiInputEvent>,
) {
    if !gui_state.arena.by_name.contains_key("SettingsFrame") {
        gui_events.clear();
        return;
    }

    if !open.0 {
        gui_events.clear();
        let modified = set_visible(&mut gui_state, "SettingsFrame", false);
        if modified {
            reload(&mut gui_state);
        }
        return;
    }

    for ev in gui_events.read() {
        if ev.script != "OnClick" {
            continue;
        }
        match ev.widget_name.as_str() {
            "SettingsFrameCloseButton" => open.0 = false,
            "SettingsFrameTabVideoButton" => state.tab = SettingsTab::Video,
            "SettingsFrameTabAudioButton" => state.tab = SettingsTab::Audio,
            "SettingsFilterNextButton" => filter.0 = next_filter(filter.0),
            "SettingsFilterResetButton" => filter.0 = GraphicFilterMode::Standard,
            "SettingsDistance1Button" => view_distance.radius = 1,
            "SettingsDistance3Button" => view_distance.radius = 3,
            "SettingsDistance5Button" => view_distance.radius = 5,
            "SettingsDistance8Button" => view_distance.radius = 8,
            "SettingsSpeedWowButton" => {
                move_speed.run_speed = 7.0;
                move_speed.walk_speed = 2.5;
            }
            "SettingsSpeedFastButton" => {
                move_speed.run_speed = 20.0;
                move_speed.walk_speed = 6.0;
            }
            "SettingsSpeedDevButton" => {
                move_speed.run_speed = 40.0;
                move_speed.walk_speed = 12.0;
            }
            "SettingsSpeedFlashButton" => {
                move_speed.run_speed = 80.0;
                move_speed.walk_speed = 20.0;
            }
            "SettingsFov50Button" => set_fov(&mut proj_q, 50.0),
            "SettingsFov60Button" => set_fov(&mut proj_q, 60.0),
            "SettingsFov90Button" => set_fov(&mut proj_q, 90.0),
            "SettingsQuestTrailButton" => quest_trail.0 = !quest_trail.0,
            "SettingsShadowsButton" => {
                shadow_settings.directional_shadows_enabled = !shadow_settings.directional_shadows_enabled;
                shadow_settings.texel_snapping_enabled = shadow_settings.directional_shadows_enabled;
                shadow_settings.blob_shadows_enabled = false;
            }
            "SettingsVolumetricButton" => volumetric_settings.enabled = !volumetric_settings.enabled,
            "SettingsDayNightButton" => game_time.enabled = !game_time.enabled,
            "SettingsTimeDawnButton" => game_time.time_of_day_secs = 6.0 * 3600.0,
            "SettingsTimeNoonButton" => game_time.time_of_day_secs = 12.0 * 3600.0,
            "SettingsTimeDuskButton" => game_time.time_of_day_secs = 18.0 * 3600.0,
            "SettingsTimeNightButton" => game_time.time_of_day_secs = 0.0,
            "SettingsWeatherParticlesButton" => weather_settings.particles_enabled = !weather_settings.particles_enabled,
            "SettingsWeatherManualButton" => {
                weather_settings.manual_override = !weather_settings.manual_override;
                if weather_settings.manual_override && weather_settings.manual_grade <= 0.01 && weather_settings.manual_type != WEATHER_TYPE_FINE {
                    weather_settings.manual_grade = 1.0;
                }
            }
            "SettingsWeatherClearButton" => {
                weather_settings.manual_override = true;
                weather_settings.manual_type = WEATHER_TYPE_FINE;
                weather_settings.manual_grade = 0.0;
            }
            "SettingsWeatherRainButton" => {
                weather_settings.manual_override = true;
                weather_settings.manual_type = WEATHER_TYPE_RAIN;
                weather_settings.manual_grade = 1.0;
            }
            "SettingsWeatherSnowButton" => {
                weather_settings.manual_override = true;
                weather_settings.manual_type = WEATHER_TYPE_SNOW;
                weather_settings.manual_grade = 1.0;
            }
            "SettingsWeatherStormButton" => {
                weather_settings.manual_override = true;
                weather_settings.manual_type = WEATHER_TYPE_STORM;
                weather_settings.manual_grade = 1.0;
            }
            "SettingsMusicEnabledButton" => playlist.enabled = !playlist.enabled,
            "SettingsVolume0Button" => playlist.volume = 0.0,
            "SettingsVolume25Button" => playlist.volume = 0.25,
            "SettingsVolume50Button" => playlist.volume = 0.5,
            "SettingsVolume75Button" => playlist.volume = 0.75,
            "SettingsVolume100Button" => playlist.volume = 1.0,
            "SettingsMusicSkipButton" => playlist.skip_requested = true,
            "SettingsMusicPrevButton" => playlist.back_requested = true,
            "SettingsMusicPlayPauseButton" => {
                if playlist.stopped {
                    // Relance la lecture depuis un arrêt ("Stop") : repart
                    // sur un nouveau morceau plutôt que de "dépauser" une
                    // piste qui n'existe plus.
                    playlist.stopped = false;
                    playlist.skip_requested = true;
                } else {
                    playlist.paused = !playlist.paused;
                }
            }
            "SettingsMusicStopButton" => {
                playlist.stopped = true;
                playlist.paused = false;
            }
            "SettingsMusicShuffleButton" => {
                let shuffle = !playlist.shuffle;
                playlist.set_shuffle(shuffle);
            }
            "SettingsMusicRescanButton" => {
                playlist.directory = get_text(&gui_state, "SettingsDirectoryEditBox");
                playlist.rescan();
            }
            _ => {}
        }
    }

    let mut modified = set_visible(&mut gui_state, "SettingsFrame", true);

    let is_video = state.tab == SettingsTab::Video;
    modified |= set_visible(&mut gui_state, "SettingsVideoPanel", is_video);
    modified |= set_visible(&mut gui_state, "SettingsAudioPanel", !is_video);

    modified |= set_text(&mut gui_state, "SettingsFilterLabel", &format!("Filtre : {}", filter_label(filter.0)));
    modified |= set_text(&mut gui_state, "SettingsDistanceLabel", &format!("Distance de vue : {} tuile(s)", view_distance.radius));
    modified |= set_text(&mut gui_state, "SettingsSpeedLabel", &format!("Vitesse de course : {:.0} m/s", move_speed.run_speed));

    let fov_deg = proj_q
        .iter_mut()
        .next()
        .and_then(|p| if let Projection::Perspective(persp) = &*p { Some(persp.fov.to_degrees()) } else { None })
        .unwrap_or(60.0);
    modified |= set_text(&mut gui_state, "SettingsFovLabel", &format!("Champ de vision : {fov_deg:.0} deg"));

    modified |= set_text(&mut gui_state, "SettingsQuestTrailButtonText", &format!("Fil d'Ariane 3D : {}", on_off(quest_trail.0)));
    modified |= set_text(
        &mut gui_state,
        "SettingsShadowsButtonText",
        &format!("Ombres Dynamiques : {}", on_off(shadow_settings.directional_shadows_enabled)),
    );
    modified |= set_text(
        &mut gui_state,
        "SettingsVolumetricButtonText",
        &format!("Eclairage Volumetrique : {}", on_off(volumetric_settings.enabled)),
    );
    modified |= set_text(&mut gui_state, "SettingsDayNightButtonText", &format!("Cycle Jour/Nuit : {}", on_off(game_time.enabled)));

    let hours = (game_time.time_of_day_secs / 3600.0) % 24.0;
    let h = hours as u32;
    let m = ((game_time.time_of_day_secs % 3600.0) / 60.0) as u32;
    modified |= set_text(&mut gui_state, "SettingsTimeLabel", &format!("Heure du monde : {h:02}h{m:02}"));

    modified |= set_text(
        &mut gui_state,
        "SettingsWeatherParticlesButtonText",
        &format!("Particules Meteo : {}", on_off(weather_settings.particles_enabled)),
    );
    modified |= set_text(
        &mut gui_state,
        "SettingsWeatherManualButtonText",
        &format!("Meteo Manuelle (forcee) : {}", on_off(weather_settings.manual_override)),
    );
    modified |= set_text(&mut gui_state, "SettingsWeatherLabel", &format!("Type force : {}", weather_label(weather_settings.manual_type)));

    modified |= set_text(&mut gui_state, "SettingsMusicEnabledButtonText", &format!("Musique d'Ambiance : {}", on_off(playlist.enabled)));
    modified |= set_text(&mut gui_state, "SettingsVolumeLabel", &format!("Volume : {:.0}%", playlist.volume * 100.0));
    let play_pause_label = if playlist.stopped {
        "Lecture"
    } else if playlist.paused {
        "Reprendre"
    } else {
        "Pause"
    };
    modified |= set_text(&mut gui_state, "SettingsMusicPlayPauseButtonText", play_pause_label);
    modified |= set_text(&mut gui_state, "SettingsMusicShuffleButtonText", &format!("Lecture Aleatoire : {}", on_off(playlist.shuffle)));
    let track = playlist.current_track.clone().unwrap_or_else(|| "Aucune piste".to_string());
    modified |= set_text(&mut gui_state, "SettingsMusicTrackText", &format!("En cours : {track}"));
    modified |= set_text(&mut gui_state, "SettingsMusicStatusText", &playlist.status.clone());
    let zone_text = if playlist.zone_driven {
        format!("Zone courante : {} (musique MPQ)", playlist.zone_label.clone().unwrap_or_else(|| "?".to_string()))
    } else {
        String::new()
    };
    modified |= set_text(&mut gui_state, "SettingsMusicZoneText", &zone_text);

    modified |= set_text(
        &mut gui_state,
        "SettingsMusicDirectoryLabel",
        if playlist.zone_driven { "" } else { "Dossier de musique locale :" },
    );
    modified |= set_visible(&mut gui_state, "SettingsDirectoryEditBox", !playlist.zone_driven);
    modified |= set_visible(&mut gui_state, "SettingsMusicRescanButton", !playlist.zone_driven);
    if !state.directory_synced {
        modified |= set_text(&mut gui_state, "SettingsDirectoryEditBox", &playlist.directory);
        state.directory_synced = true;
    }

    if modified {
        reload(&mut gui_state);
    }
}

fn set_fov(proj_q: &mut Query<&mut Projection, (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>, degrees: f32) {
    if let Some(mut proj) = proj_q.iter_mut().next() {
        if let Projection::Perspective(persp) = &mut *proj {
            persp.fov = degrees.to_radians();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_gui::parse_framexml;

    /// TSK-496 -- garde-fou anti-régression : TSK-467 avait remplacé les
    /// widgets du lecteur MP3 par des espaces réservés décoratifs sans
    /// mettre à jour `settings_native_ui_system`, rendant la musique
    /// d'ambiance muette silencieusement (aucun test ne parsait le
    /// FrameXML généré). Vérifie que tous les widgets référencés par les
    /// handlers de clic/synchronisation existent bien dans le XML généré.
    #[test]
    fn test_settings_framexml_parses_with_music_player_widgets() {
        let xml = format!(r#"<Ui xmlns="http://www.blizzard.com/wow/ui/">{}</Ui>"#, settings_framexml());
        let arena = parse_framexml(&xml);
        for name in [
            "SettingsMusicEnabledButton",
            "SettingsVolume0Button",
            "SettingsVolume25Button",
            "SettingsVolume50Button",
            "SettingsVolume75Button",
            "SettingsVolume100Button",
            "SettingsMusicPrevButton",
            "SettingsMusicPlayPauseButton",
            "SettingsMusicStopButton",
            "SettingsMusicSkipButton",
            "SettingsMusicShuffleButton",
            "SettingsMusicTrackText",
            "SettingsMusicStatusText",
            "SettingsMusicZoneText",
            "SettingsMusicDirectoryLabel",
            "SettingsDirectoryEditBox",
            "SettingsMusicRescanButton",
        ] {
            assert!(arena.by_name.contains_key(name), "widget manquant du FrameXML : {name}");
        }
    }
}

