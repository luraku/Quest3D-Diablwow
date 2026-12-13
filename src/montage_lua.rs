//! TSK-928 etape 0 : montage des familles d'interface ecrites en Lua (FrameXML officiel) et des
//! addons tiers, sorti de `hud_native.rs` pour que le HUD natif et l'interface Lua aient chacun
//! leur systeme. L'ordre des familles porte des causes mesurees (voir les commentaires), il est
//! conserve tel quel. Tourne juste apres `hud_native::setup_native_hud_system`, dans la meme
//! chaine `OnEnter(AppState::Loading)` : l'arene native doit etre chargee avant que les
//! sous-arenes Lua s'y ajoutent.

use bevy::prelude::*;
use quest3d_gui::GuiState;

/// Monte dans l'arene chaque famille que le registre declare en Lua, puis charge les addons
/// tiers (TSK-930), apres le FrameXML comme dans le client.
pub fn monter_les_familles_lua_system(
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    bags_config: Res<crate::gui_host::BagsUiConfig>,
    registry: Option<Res<crate::gui_host::UiFamilyRegistry>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
) {
    // TSK-1296 : en Cata, l'interface est celle du client 4.4 (`hud_cata`) ; le FrameXML 3.3.5 de ces familles,
    // charge dans le meme moteur, ecrasait ses fonctions globales (`TutorialFrameAlertButton`, `UIParent.lua` 3.3.5...).
    if crate::hud_cata::cata_actif() {
        return;
    }
    let Ok(window) = windows.single() else { return };
    let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
    let is_lua_actions = registry.as_ref().map(|r| r.is_lua(crate::gui_host::UiFamily::ActionBars)).unwrap_or(false);
    let is_lua_bags = registry.as_ref().map(|r| r.is_lua(crate::gui_host::UiFamily::Bags)).unwrap_or(false);
    let is_lua_castbar = registry.as_ref().map(|r| r.is_lua(crate::gui_host::UiFamily::CastingBar)).unwrap_or(false);
    let is_lua_character = registry.as_ref().map(|r| r.is_lua(crate::gui_host::UiFamily::Character)).unwrap_or(false);
    let is_lua_chat = registry.as_ref().map(|r| r.is_lua(crate::gui_host::UiFamily::Chat)).unwrap_or(false);
    let is_lua_player = registry.as_ref().map(|r| r.is_lua(crate::gui_host::UiFamily::PlayerFrame)).unwrap_or(false);
    let is_lua_talents = registry.as_ref().map(|r| r.is_lua(crate::gui_host::UiFamily::Talents)).unwrap_or(false);
    let is_lua_target = registry.as_ref().map(|r| r.is_lua(crate::gui_host::UiFamily::TargetFrame)).unwrap_or(false);

    if let Some(runtime) = lua_runtime {
        if let Ok(engine) = runtime.0.read() {
            if is_lua_bags {
                let _ = crate::gui_host::init_ui_family(&engine, crate::gui_host::UiFamily::Bags, &bags_config.profile);
                if let Ok(c) = crate::gui_host::mount_ui_family(&engine.lua, &mut gui_state, crate::gui_host::UiFamily::Bags, screen) {
                    info!("[gui_host] Famille Bags montée en Lua ({} widgets)", c);
                }
            }
            if is_lua_player {
                let _ = crate::gui_host::init_ui_family(&engine, crate::gui_host::UiFamily::PlayerFrame, &bags_config.profile);
                if let Ok(c) = crate::gui_host::mount_ui_family(&engine.lua, &mut gui_state, crate::gui_host::UiFamily::PlayerFrame, screen) {
                    info!("[gui_host] Famille PlayerFrame montée en Lua ({} widgets)", c);
                }
            }
            if is_lua_target {
                let _ = crate::gui_host::init_ui_family(&engine, crate::gui_host::UiFamily::TargetFrame, &bags_config.profile);
                if let Ok(c) = crate::gui_host::mount_ui_family(&engine.lua, &mut gui_state, crate::gui_host::UiFamily::TargetFrame, screen) {
                    info!("[gui_host] Famille TargetFrame montée en Lua ({} widgets)", c);
                }
            }
            if is_lua_castbar {
                let _ = crate::gui_host::init_ui_family(&engine, crate::gui_host::UiFamily::CastingBar, &bags_config.profile);
                if let Ok(c) = crate::gui_host::mount_ui_family(&engine.lua, &mut gui_state, crate::gui_host::UiFamily::CastingBar, screen) {
                    info!("[gui_host] Famille CastingBar montée en Lua ({} widgets)", c);
                }
            }
            if is_lua_actions {
                let _ = crate::gui_host::init_ui_family(&engine, crate::gui_host::UiFamily::ActionBars, &bags_config.profile);
                if let Ok(c) = crate::gui_host::mount_ui_family(&engine.lua, &mut gui_state, crate::gui_host::UiFamily::ActionBars, screen) {
                    info!("[gui_host] Famille ActionBars montée en Lua ({} widgets)", c);
                }

                // TSK-593 : le panneau des options graphiques. Monte seul, sans
                // le GameMenuFrame du FrameXML : le menu Echap est encore le
                // natif de `game_menu_native.rs`, et monter les deux ferait
                // deux menus concurrents. Le bouton qui l'ouvre viendra avec la
                // migration du menu (famille TSK-581).
                let _ = crate::gui_host::init_ui_family(&engine, crate::gui_host::UiFamily::VideoOptions, &bags_config.profile);
                if let Ok(c) = crate::gui_host::mount_ui_family(&engine.lua, &mut gui_state, crate::gui_host::UiFamily::VideoOptions, screen) {
                    info!("[gui_host] Famille VideoOptions montée en Lua ({} widgets)", c);
                }
            }
            // Character vient après ActionBars, et l'ordre porte une cause
            // mesurée (TSK-542) : `CharacterFrame_OnLoad` appelle
            // `TextStatusBar_UpdateTextString(MainMenuExpBar)`, une barre que
            // la famille ActionBars crée. Montée avant, la fiche mourait dans
            // son `OnLoad` juste avant `PanelTemplates_SetNumTabs`. Son
            // `numTabs` restait nil, et chaque `ToggleCharacter` avortait donc
            // sur `PanelTemplates_SetTab` sans jamais atteindre
            // `ShowUIPanel(CharacterFrame)` : l'écran ne montrait rien.
            if is_lua_character {
                let _ = crate::gui_host::init_ui_family(&engine, crate::gui_host::UiFamily::Character, &bags_config.profile);
                if let Ok(c) = crate::gui_host::mount_ui_family(&engine.lua, &mut gui_state, crate::gui_host::UiFamily::Character, screen) {
                    info!("[gui_host] Famille Character montee en Lua ({} widgets)", c);
                }
            }
            // TSK-645 : les talents apres la fiche de personnage. Leur
            // `Blizzard_TalentUI` s'appuie sur les modeles de cadres et le
            // micro-bouton que les familles precedentes ont deja poses.
            if is_lua_talents {
                let _ = crate::gui_host::init_ui_family(&engine, crate::gui_host::UiFamily::Talents, &bags_config.profile);
                if let Ok(c) = crate::gui_host::mount_ui_family(&engine.lua, &mut gui_state, crate::gui_host::UiFamily::Talents, screen) {
                    info!("[gui_host] Famille Talents montee en Lua ({} widgets)", c);
                }
            }
            // TSK-656/661/662/663/664 : ces familles avaient leur FrameXML et
            // leur API Lua, mais rien ne les montait en jeu -- le micro-bouton
            // JcJ ouvrait `PVPParentFrame` cote Lua sans que rien ne s'affiche.
            // Leur reexport suit l'affichage (`reexporter_les_familles_system`).
            for famille in crate::gui_host::FAMILLES_A_LA_DEMANDE {
                if registry.as_ref().is_some_and(|r| r.is_lua(*famille)) {
                    if let Err(e) = crate::gui_host::init_ui_family(&engine, *famille, &bags_config.profile) {
                        warn!("[gui_host] Famille {famille:?} : initialisation en echec : {e}");
                        continue;
                    }
                    match crate::gui_host::mount_ui_family(&engine.lua, &mut gui_state, *famille, screen) {
                        Ok(c) => info!("[gui_host] Famille {famille:?} montee en Lua ({c} widgets)"),
                        Err(e) => warn!("[gui_host] Famille {famille:?} : montage en echec : {e}"),
                    }
                }
            }
            // TSK-650 : les fenetres de discussion officielles.
            if is_lua_chat {
                let _ = crate::gui_host::init_ui_family(&engine, crate::gui_host::UiFamily::Chat, &bags_config.profile);
                if let Ok(c) = crate::gui_host::mount_ui_family_avec_geometrie(&engine, &mut gui_state, crate::gui_host::UiFamily::Chat, screen) {
                    info!("[gui_host] Famille Chat montee en Lua ({} widgets)", c);
                }
            }
            // TSK-930 : les addons tiers, apres le FrameXML comme dans le client.
            crate::gui_host::charger_les_addons_tiers(&engine);
        }
    }
}
