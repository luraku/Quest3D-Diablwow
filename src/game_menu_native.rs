//! Module `game_menu_native` (TSK-454 étape 3.8) : remplacement natif
//! FrameXML de l'overlay de téléportation en jeu (`menu::menu_ui_system`,
//! branche `!is_main_menu`, ouverte par `toggle_menu_system` sur Échap).
//! `GameMenuFrame` est injecté dans le document unique `hud_native::
//! HUD_FRAMEXML` (même contrainte "document global unique" que les autres
//! portages natifs, cf. TSK-443/444/454).
//!
//! L'écran de lancement (`AppState::MainMenu`, choix du continent/point de
//! spawn avant de se connecter) reste en `egui` dans `menu.rs` -- même
//! logique que `connection_native.rs` qui garde la sélection de personnage
//! hors scope (combo/liste déroulante non représentable avec les widgets
//! `quest3d-gui` actuels sans un nouveau `WidgetKind`).
//!
//! Écarts assumés :
//! - Les listes déroulantes (continent/point de spawn) sont remplacées par
//!   un sélecteur Précédent/Suivant cyclique (pas de `WidgetKind` combo/liste
//!   dans `quest3d-gui`), même idiome que la pagination des autres portages
//!   natifs (`QuestLogFrame`, `MailFrame`...).

use bevy::prelude::*;
use quest3d_gui::{GuiInputEvent, GuiState};

use crate::gui_widget_sync::{reload, set_text, set_visible};
use crate::menu::{MenuOpen, SpawnConfig, TeleportEvent};
use crate::spawn_points::CONTINENTS;

pub fn game_menu_framexml() -> String {
    r#"
    <!-- 12. MENU PRINCIPAL / GAME MENU (GameMenuFrame, TSK-454 / TSK-552) --
         Textures officielles Blizzard UI-DialogBox-Background et UI-DialogBox-Border. -->
    <Frame name="GameMenuFrame" frameStrata="DIALOG" hidden="true">
        <Size><AbsDimension x="360" y="230"/></Size>
        <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
        <Layers>
            <Layer level="BACKGROUND">
                <Texture name="GameMenuFrameBackground" file="Interface\DialogFrame\UI-DialogBox-Background">
                    <Size><AbsDimension x="360" y="230"/></Size>
                    <Anchors><Anchor point="CENTER"><Offset><AbsDimension x="0" y="0"/></Offset></Anchor></Anchors>
                </Texture>
            </Layer>
            <Layer level="ARTWORK">
                <FontString name="GameMenuFrameTitle" text="Menu de jeu">
                    <Size><AbsDimension x="340" y="18"/></Size>
                    <Anchors><Anchor point="TOP"><Offset><AbsDimension x="0" y="-12"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="GameMenuContinentLabel" text="Continent">
                    <Size><AbsDimension x="340" y="16"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="16" y="-36"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="GameMenuContinentText" text="">
                    <Size><AbsDimension x="180" y="18"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="90" y="-56"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="GameMenuPointLabel" text="Ville / point de spawn">
                    <Size><AbsDimension x="340" y="16"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="16" y="-82"/></Offset></Anchor></Anchors>
                </FontString>
                <FontString name="GameMenuPointText" text="">
                    <Size><AbsDimension x="180" y="18"/></Size>
                    <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="90" y="-102"/></Offset></Anchor></Anchors>
                </FontString>
            </Layer>
        </Layers>
        <Frames>
            <Button name="GameMenuContinentPrevButton">
                <Size><AbsDimension x="28" y="22"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="16" y="-54"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="28" y="22"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="GameMenuContinentPrevButtonText" text="<"/></Layer>
                </Layers>
            </Button>
            <Button name="GameMenuContinentNextButton">
                <Size><AbsDimension x="28" y="22"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="280" y="-54"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="28" y="22"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="GameMenuContinentNextButtonText" text=">"/></Layer>
                </Layers>
            </Button>
            <Button name="GameMenuPointPrevButton">
                <Size><AbsDimension x="28" y="22"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="16" y="-100"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="28" y="22"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="GameMenuPointPrevButtonText" text="<"/></Layer>
                </Layers>
            </Button>
            <Button name="GameMenuPointNextButton">
                <Size><AbsDimension x="28" y="22"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="280" y="-100"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="28" y="22"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="GameMenuPointNextButtonText" text=">"/></Layer>
                </Layers>
            </Button>
            <Button name="GameMenuTeleportButton">
                <Size><AbsDimension x="150" y="24"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="16" y="-136"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="150" y="24"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="GameMenuTeleportButtonText" text="Téléporter"/></Layer>
                </Layers>
            </Button>
            <Button name="GameMenuCloseButton">
                <Size><AbsDimension x="150" y="24"/></Size>
                <Anchors><Anchor point="TOPRIGHT"><Offset><AbsDimension x="-16" y="-136"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="150" y="24"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="GameMenuCloseButtonText" text="Fermer (Échap)"/></Layer>
                </Layers>
            </Button>
            <Button name="GameMenuButtonLogout">
                <Size><AbsDimension x="150" y="24"/></Size>
                <Anchors><Anchor point="TOPLEFT"><Offset><AbsDimension x="16" y="-172"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="150" y="24"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="GameMenuButtonLogoutText" text="Déconnexion"/></Layer>
                </Layers>
            </Button>
            <Button name="GameMenuButtonQuit">
                <Size><AbsDimension x="150" y="24"/></Size>
                <Anchors><Anchor point="TOPRIGHT"><Offset><AbsDimension x="-16" y="-172"/></Offset></Anchor></Anchors>
                <Layers>
                    <Layer level="BACKGROUND">
                        <Texture file="Interface\Buttons\UI-Panel-Button-Up" sliceBorder="8">
                            <Size><AbsDimension x="150" y="24"/></Size>
                            <Anchors><Anchor point="CENTER"/></Anchors>
                        <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
                    </Texture>
                    </Layer>
                    <Layer level="ARTWORK"><FontString name="GameMenuButtonQuitText" text="Quitter le jeu"/></Layer>
                </Layers>
            </Button>
        </Frames>
    </Frame>
"#
    .to_string()
}

/// TSK-1414 : `PLAYER_FLAGS_GM` (3.3.5a, `UnitFlags`/`PLAYER_FLAGS`) : pose par le serveur quand le
/// compte est MJ en mode MJ (`.gm on`). C'est la seule marque de MJ que le client recoit.
pub const PLAYER_FLAGS_GM: u32 = 0x8;

/// TSK-1414 : vrai si le personnage est MJ en mode MJ (le serveur accepte alors `.go xyz`).
pub fn est_maitre_du_jeu(player_flags: Option<u32>) -> bool {
    player_flags.is_some_and(|f| f & PLAYER_FLAGS_GM != 0)
}

/// TSK-1414 : carte (`Map.dbc`) d'un dossier de continent du menu ; `None` pour un donjon ou un
/// continent sans carte serveur 3.3.5 (TurtleWoW...).
pub fn carte_du_continent(dossier: &str) -> Option<u32> {
    [0u32, 1, 530, 571].into_iter().find(|m| crate::net_movement::continent_dir_for_map_id(*m) == Some(dossier))
}

/// TSK-1414 : position monde (x, y) d'un point du menu (centre de tuile + decalage de scene).
pub fn position_monde(tile_x: i32, tile_y: i32, offset_x: f32, offset_z: f32) -> (f32, f32) {
    let (cx, cy) = crate::coords::tile_center_world(tile_x, tile_y);
    crate::coords::to_world(offset_x, offset_z, cx, cy)
}

/// TSK-1414 : la commande MJ de teleportation vers un point du menu. Sur la meme carte, la hauteur
/// est laissee au serveur (`.go xyz x y` : sol ou eau du serveur) ; vers une autre carte, AzerothCore
/// exige z avant la carte : `z_du_sol` (lu dans l'ADT du client) est alors necessaire.
pub fn commande_go_xyz(
    dossier: &str,
    tile_x: i32,
    tile_y: i32,
    offset_x: f32,
    offset_z: f32,
    carte_courante: Option<u32>,
    z_du_sol: Option<f32>,
) -> Result<String, &'static str> {
    let carte = carte_du_continent(dossier).ok_or("destination hors des continents du serveur")?;
    let (x, y) = position_monde(tile_x, tile_y, offset_x, offset_z);
    if carte_courante == Some(carte) {
        return Ok(format!(".go xyz {x:.1} {y:.1}"));
    }
    // Deux metres de marge : le MJ en mode MJ ne prend pas de degats de chute.
    let z = z_du_sol.ok_or("hauteur du sol inconnue pour ce point")? + 2.0;
    Ok(format!(".go xyz {x:.1} {y:.1} {z:.1} {carte}"))
}

/// TSK-1414 : hauteur du sol d'un point du menu, lue dans l'ADT des archives du client.
fn z_du_sol(mpq: &quest3d_mpq::MpqSet, dossier: &str, tile_x: i32, tile_y: i32, offset_x: f32, offset_z: f32) -> Option<f32> {
    let (x, y) = position_monde(tile_x, tile_y, offset_x, offset_z);
    let octets = crate::adt_loader::read_adt_bytes(mpq, dossier, tile_x as u32, tile_y as u32)?;
    let tuile = quest3d_formats::adt::AdtTile::parse(&octets).ok()?;
    quest3d_formats::adt::hauteur_du_sol(&tuile, tile_x, tile_y, x, y)
}

/// TSK-1414 : ce qu'il faut pour que la teleportation du menu passe par le serveur en ligne.
#[derive(bevy::ecs::system::SystemParam)]
pub struct TeleportationEnLigne<'w> {
    pub stats: Option<Res<'w, crate::net_entities::PlayerStats>>,
    pub cache_m2: Option<Res<'w, crate::m2_loader::M2ModelCache>>,
    pub apparence: Option<Res<'w, crate::net_movement::LocalPlayerAppearance>>,
    pub chat: Option<ResMut<'w, crate::chat_ui::ChatLog>>,
    pub solo: Option<Res<'w, crate::solo::PartieSolo>>,
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn game_menu_native_ui_system(
    mut teleportation: TeleportationEnLigne,
    mut gui_state: ResMut<GuiState>,
    mut menu_open: ResMut<MenuOpen>,
    mut spawn_config: ResMut<SpawnConfig>,
    mut teleport_events: MessageWriter<TeleportEvent>,
    mut app_exit: MessageWriter<bevy::app::AppExit>,
    mut selection: Local<(usize, usize)>,
    mut gui_events: MessageReader<GuiInputEvent>,
    world_conn: Option<Res<crate::net_movement::WorldConnection>>,
    mut world_status: Option<ResMut<crate::net_movement::WorldStatusRes>>,
    mut captured: Option<ResMut<crate::CursorCaptured>>,
    mut cursor_options: Query<&mut bevy::window::CursorOptions>,
    mut next_state: Option<ResMut<NextState<crate::AppState>>>,
) {
    if !gui_state.arena.by_name.contains_key("GameMenuFrame") {
        gui_events.clear();
        return;
    }

    let (continent_idx, point_idx) = &mut *selection;
    let clicks: Vec<String> = gui_events.read().filter(|e| e.script == "OnClick").map(|e| e.widget_name.clone()).collect();

    let mut close = false;
    for click in &clicks {
        match click.as_str() {
            "MainMenuMicroButton" => menu_open.0 = !menu_open.0,
            "GameMenuCloseButton" => close = true,
            "GameMenuButtonQuit" => {
                info!("[game_menu] Clic sur 'Quitter le jeu' -> Arrêt complet du processus (AppExit::Success)");
                app_exit.write(bevy::app::AppExit::Success);
                close = true;
            }
            "GameMenuButtonLogout" => {
                info!("[game_menu] Clic sur 'Déconnexion' -> Retour au menu principal");
                if let Some(ref conn) = world_conn {
                    if let Ok(mut guard) = conn.handle.lock() {
                        *guard = None;
                    }
                }
                if let Some(ref mut st) = world_status {
                    st.0 = crate::net_movement::WorldStatus::Idle;
                }
                if let Some(ref mut cap) = captured {
                    cap.0 = false;
                }
                if let Ok(mut cursor) = cursor_options.single_mut() {
                    cursor.grab_mode = bevy::window::CursorGrabMode::None;
                    cursor.visible = true;
                }
                if let Some(ref mut nstate) = next_state {
                    nstate.set(crate::AppState::MainMenu);
                }
                close = true;
            }
            "GameMenuContinentPrevButton" => {
                *continent_idx = (*continent_idx + CONTINENTS.len() - 1) % CONTINENTS.len();
                *point_idx = 0;
            }
            "GameMenuContinentNextButton" => {
                *continent_idx = (*continent_idx + 1) % CONTINENTS.len();
                *point_idx = 0;
            }
            "GameMenuPointPrevButton" => {
                let points_len = CONTINENTS[*continent_idx].points.len();
                *point_idx = (*point_idx + points_len - 1) % points_len;
            }
            "GameMenuPointNextButton" => {
                let points_len = CONTINENTS[*continent_idx].points.len();
                *point_idx = (*point_idx + 1) % points_len;
            }
            "GameMenuTeleportButton" => {
                let c = &CONTINENTS[*continent_idx];
                let p = &c.points[*point_idx];
                // TSK-1414 : en ligne (hors partie solo), le serveur garde la position : une
                // teleportation locale le desynchronise. Elle passe par `.go xyz` si le compte
                // est MJ ; sinon rien ne bouge et un message le dit.
                let carte_courante = match world_status.as_deref().map(|s| &s.0) {
                    Some(crate::net_movement::WorldStatus::InWorld { map_id, .. }) => Some(Some(*map_id)),
                    _ => None,
                };
                if let (Some(carte_courante), None) = (carte_courante, teleportation.solo.as_ref()) {
                    let mj = est_maitre_du_jeu(teleportation.stats.as_ref().and_then(|s| s.player_flags));
                    let resultat = if !mj {
                        Err("reservee aux MJ en ligne (.gm on)")
                    } else {
                        let z = teleportation
                            .cache_m2
                            .as_ref()
                            .and_then(|c| c.mpq_set.as_deref())
                            .and_then(|m| z_du_sol(m, c.dir, p.tile_x, p.tile_y, p.offset_x, p.offset_z));
                        commande_go_xyz(c.dir, p.tile_x, p.tile_y, p.offset_x, p.offset_z, carte_courante, z)
                    };
                    match (resultat, world_conn.as_ref()) {
                        (Ok(commande), Some(conn)) => {
                            info!("[game_menu] TSK-1414 : teleportation par le serveur : {commande}");
                            conn.send(quest3d_net::world::WorldCommand::SendChatMessage {
                                chat_type: quest3d_net::world::chat::CHAT_MSG_SAY as u32,
                                language: crate::chat_ui::langue_parlee(teleportation.apparence.as_deref()),
                                target: None,
                                text: commande,
                            });
                        }
                        (Ok(_), None) => {}
                        (Err(raison), _) => {
                            info!("[game_menu] TSK-1414 : teleportation refusee : {raison}");
                            if let Some(chat) = teleportation.chat.as_mut() {
                                chat.push_system(&format!("Teleportation {raison}."));
                            }
                        }
                    }
                    close = true;
                    continue;
                }
                spawn_config.continent = c.dir;
                spawn_config.tile_x = p.tile_x;
                spawn_config.tile_y = p.tile_y;
                spawn_config.offset_x = p.offset_x;
                spawn_config.offset_z = p.offset_z;
                teleport_events.write(TeleportEvent);
                close = true;
            }
            _ => {}
        }
    }

    if close {
        menu_open.0 = false;
    }

    let mut modified = set_visible(&mut gui_state, "GameMenuFrame", menu_open.0);
    if menu_open.0 {
        let continent = &CONTINENTS[*continent_idx];
        let point = &continent.points[*point_idx];
        modified |= set_text(&mut gui_state, "GameMenuContinentText", continent.label);
        modified |= set_text(&mut gui_state, "GameMenuPointText", point.label);
        // TSK-1414 : le bouton dit ce qu'il fera (locale, par le serveur, ou refusee).
        let en_ligne = teleportation.solo.is_none()
            && matches!(world_status.as_deref().map(|s| &s.0), Some(crate::net_movement::WorldStatus::InWorld { .. }));
        let libelle = match (en_ligne, est_maitre_du_jeu(teleportation.stats.as_ref().and_then(|s| s.player_flags))) {
            (false, _) => "Téléporter",
            (true, true) => "Téléporter (MJ)",
            (true, false) => "Téléporter : MJ requis",
        };
        modified |= set_text(&mut gui_state, "GameMenuTeleportButtonText", libelle);
    }

    if modified {
        reload(&mut gui_state);
    }
}

#[cfg(test)]
mod tests_tsk1414 {
    use super::*;

    #[test]
    fn tsk1414_seul_le_drapeau_mj_ouvre_la_teleportation_en_ligne() {
        assert!(!est_maitre_du_jeu(None));
        assert!(!est_maitre_du_jeu(Some(0x20)));
        assert!(est_maitre_du_jeu(Some(0x8 | 0x20)));
    }

    #[test]
    fn tsk1414_carte_des_continents_du_menu() {
        assert_eq!(carte_du_continent("Azeroth"), Some(0));
        assert_eq!(carte_du_continent("Kalimdor"), Some(1));
        assert_eq!(carte_du_continent("wotlk/Expansion01"), Some(530));
        assert_eq!(carte_du_continent("wotlk/Northrend"), Some(571));
        assert_eq!(carte_du_continent("Stratholme"), None);
        for c in CONTINENTS.iter().filter(|c| carte_du_continent(c.dir).is_some()) {
            assert!(!c.points.is_empty(), "{}", c.dir);
        }
    }

    /// Melithar Staghelm (quete 458) : `tw_world.creature` x=10389.8 y=763.477, carte 1.
    #[test]
    fn tsk1414_la_commande_vise_la_position_du_point() {
        let (x, y) = position_monde(12, 30, 36.523, 10.2);
        assert!((x - 10389.8).abs() < 1.0 && (y - 763.477).abs() < 1.0, "({x}, {y})");
        // Meme carte : le serveur pose la hauteur.
        assert_eq!(commande_go_xyz("Kalimdor", 12, 30, 36.523, 10.2, Some(1), None).unwrap(), format!(".go xyz {x:.1} {y:.1}"));
        // Autre carte : z (sol + 2 m) puis la carte, comme `HandleGoXYZCommand` d'AzerothCore.
        assert_eq!(
            commande_go_xyz("Kalimdor", 12, 30, 36.523, 10.2, Some(0), Some(1320.0)).unwrap(),
            format!(".go xyz {x:.1} {y:.1} 1322.0 1")
        );
        assert!(commande_go_xyz("Kalimdor", 12, 30, 0.0, 0.0, Some(0), None).is_err(), "sans hauteur, pas de saut de carte");
        assert!(commande_go_xyz("Stratholme", 30, 30, 0.0, 0.0, Some(0), Some(0.0)).is_err(), "donjon : pas de carte serveur");
    }
}
