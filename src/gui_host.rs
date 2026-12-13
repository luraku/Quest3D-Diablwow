//! `gui_host` : Module partagé d'hébergement Lua GUI (TSK-526 / DEC-030).
//!
//! Ce module centralise :
//! 1. La configuration et les modes d'UI (`BagsUiMode`, `BagsUiConfig`).
//! 2. Le chargeur de fichiers compilés et l'injection du hook `__WOW_LOAD_FILE__`.
//! 3. La conversion hiérarchique d'un environnement Lua vers une `WidgetArena` (`build_widget_arena_from_lua`).
//! 4. L'initialisation des packs de frames (ex: `init_container_frame_lua`).
//! 5. La fusion et le nettoyage sécurisés des sous-arènes Lua dans `GuiState` sans écraser le HUD natif.
//! 6. La synchronisation bidirectionnelle du backpack et de l'argent réel.
//! 7. La conversion des indices Lua vers le protocole réseau WoW 3.3.5a (`lua_bag_slot_to_network`).

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use bevy::prelude::*;
use quest3d_gui::{
    Anchor, AnchorPoint, Backdrop, FrameStrata, GuiInputEvent, GuiState, Rect, WidgetArena, WidgetKind,
    WidgetNode,
};
use quest3d_lua::mlua::prelude::*;
use quest3d_lua::LuaEngine;
use quest3d_net::world::skills::{skill_meta, SkillCategory};
use crate::net_entities::PlayerStats;

// -- Journal des erreurs Lua (TSK-614) ---------------------------------------
//
// Les ponts Rust -> FrameXML jetaient leur erreur (`let _ = ...exec()`). Trois
// API absentes (`IsCurrentAction`, `IsAttackAction`, `Cooldown:SetCooldown`)
// ont ainsi interrompu `ActionButton_Update` sans un mot au journal : a
// l'ecran, le bouton etait simplement vide, et il a fallu trois sessions
// connectees et des sondes jetables pour lire ce que l'erreur disait deja.
//
// Une erreur Lua ne doit toujours pas arreter le client : on journalise, on
// continue. Ces ponts tournent a chaque frame, donc chaque couple
// (origine, message) n'apparait qu'une fois — sinon la prochaine erreur se
// noierait dans la repetition de la precedente.

/// (origine, message) de chaque erreur Lua deja journalisee, dans l'ordre.
static JOURNAL_ERREURS_LUA: OnceLock<Mutex<Vec<(String, String)>>> = OnceLock::new();

fn journal_erreurs_lua() -> &'static Mutex<Vec<(String, String)>> {
    JOURNAL_ERREURS_LUA.get_or_init(|| Mutex::new(Vec::new()))
}

/// Journalise une erreur Lua venue du pont `origine`, une seule fois.
pub fn journaliser_erreur_lua(origine: &str, erreur: &LuaError) {
    let message = erreur.to_string();
    let mut journal = journal_erreurs_lua().lock().unwrap();
    if journal.iter().any(|(o, m)| o == origine && m == &message) {
        return;
    }
    error!("[lua] {origine} : {message}");
    journal.push((origine.to_string(), message));
}

/// Les erreurs Lua journalisees depuis le dernier `vider_journal_erreurs_lua`.
pub fn erreurs_lua_journalisees() -> Vec<(String, String)> {
    journal_erreurs_lua().lock().unwrap().clone()
}

/// Vide le journal. Sert aux tests, et a rien d'autre : en session, une erreur
/// vue une fois reste vue.
pub fn vider_journal_erreurs_lua() {
    journal_erreurs_lua().lock().unwrap().clear();
}

/// Execute un script du pont `origine` et journalise son erreur eventuelle.
pub fn executer_script_lua(engine: &LuaEngine, origine: &str, script: &str) {
    executer_sur_lua(&engine.lua, origine, script);
}

/// TSK-929 : idem sur un `Lua` nu (ponts qui n'ont pas le `LuaEngine`), et
/// remise de l'erreur au gestionnaire pose par `seterrorhandler` (TSK-929).
pub fn executer_sur_lua(lua: &Lua, origine: &str, script: &str) {
    if let Err(erreur) = lua.load(script).exec() {
        journaliser_erreur_lua(origine, &erreur);
        quest3d_lua::api::system::remettre_au_gestionnaire_d_erreur(lua, &erreur.to_string());
    }
}

/// TSK-930 : charge les addons tiers (`chemins::dossier_des_addons`) une fois les familles
/// Blizzard montees, comme le client qui les charge apres le FrameXML ; leurs SavedVariables
/// reviennent de `chemins::dossier_des_saved_variables`.
pub fn charger_les_addons_tiers(engine: &LuaEngine) {
    let dossier = crate::chemins::dossier_des_addons();
    if !dossier.est_dossier() {
        info!("[addons] aucun dossier d'addons tiers ({})", dossier.display());
        return;
    }
    let sauvegardes = crate::chemins::dossier_des_saved_variables();
    noter_les_cadres_avant_addons(&engine.lua);
    let charges = engine.charger_les_addons_tiers(&dossier, &sauvegardes);
    // TSK-964 : `ReloadAddOn` ecrit les SavedVariables la ; `/reload <nom>` recharge un seul addon.
    let _ = engine.lua.globals().set("__QUEST3D_SAVED_VARIABLES_DIR__", sauvegardes.to_string_lossy().to_string());
    executer_script_lua(engine, "charger_les_addons_tiers", "if Quest3D_EnvelopperReload then Quest3D_EnvelopperReload() end if Quest3D_InstallerTTS then Quest3D_InstallerTTS() end");
    if charges.is_empty() {
        info!("[addons] aucun addon tiers charge depuis {}", dossier.display());
    } else {
        info!("[addons] {} addon(s) tiers charge(s) : {}", charges.len(), charges.join(", "));
        // Le client diffuse `PLAYER_LOGIN` puis `PLAYER_ENTERING_WORLD` des que les addons sont charges ; rien ne
        // les emettait (MILE-004 C5 : l'addon de validation ne les recevait jamais, et les addons reels initialisent
        // leur etat sur ces deux evenements).
        for evenement in ["PLAYER_LOGIN", "PLAYER_ENTERING_WORLD"] {
            if let Err(e) = engine.fire_event(evenement, &[]) {
                warn!("[addons] {evenement} en echec : {e}");
            }
        }
    }
}

/// TSK-930 : a la sortie de l'application (fermeture de fenetre, `AppExit` du harnais) on ne passe pas par
/// `OnExit(InGame)` : les SavedVariables s'ecrivent aussi ici (MILE-004 C5 : jamais ecrites a la sortie).
pub fn sauvegarder_a_la_sortie_system(mut sorties: MessageReader<bevy::app::AppExit>, lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>) {
    if sorties.read().next().is_some() {
        sauvegarder_les_saved_variables_system(lua_runtime);
    }
}

/// TSK-930 : a la sortie du monde, les SavedVariables des addons charges sont ecrites.
pub fn sauvegarder_les_saved_variables_system(lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>) {
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    if engine.addon_loader.read().addons_charges().is_empty() {
        return;
    }
    let dossier = crate::chemins::dossier_des_saved_variables();
    let n = engine.sauvegarder_les_saved_variables(&dossier);
    info!("[addons] {n} SavedVariables ecrites dans {}", dossier.display());
}

/// TSK-929 : `executer_sur_lua` avec l'origine `gui_host.rs:<ligne>` de l'appel.
macro_rules! executer_lua {
    ($lua:expr, $script:expr $(,)?) => {
        executer_sur_lua($lua, &format!("gui_host.rs:{}", line!()), $script)
    };
}

/// TSK-929 : charge un fichier compile du FrameXML et journalise (une fois) son
/// absence ou son erreur, au lieu de la jeter.
pub fn charger_le_fichier_compile(lua: &Lua, rel_path: &str, profile: &str) {
    if let Err(message) = load_compiled_file(lua, rel_path, profile) {
        journaliser_message_lua(&format!("load_compiled_file({rel_path})"), message);
    }
}

/// TSK-929 : journalise un message d'erreur deja formate, une seule fois par
/// couple (origine, message), comme `journaliser_erreur_lua`.
pub fn journaliser_message_lua(origine: &str, message: String) {
    let mut journal = journal_erreurs_lua().lock().unwrap();
    if journal.iter().any(|(o, m)| o == origine && m == &message) {
        return;
    }
    error!("[lua] {origine} : {message}");
    journal.push((origine.to_string(), message));
}

/// Distribue un evenement depuis le pont `origine` et journalise son erreur.
pub fn declencher_evenement_lua(engine: &LuaEngine, origine: &str, evenement: &str, args: &[&str]) {
    if let Err(erreur) = engine.fire_event(evenement, args) {
        journaliser_erreur_lua(&format!("{origine} / {evenement}"), &erreur);
    }
}

/// Idem avec des valeurs Lua quelconques (`fire_event_with_values`).
pub fn declencher_evenement_lua_avec_valeurs(
    engine: &LuaEngine,
    origine: &str,
    evenement: &str,
    valeurs: LuaMultiValue,
) {
    if let Err(erreur) = engine.fire_event_with_values(evenement, valeurs) {
        journaliser_erreur_lua(&format!("{origine} / {evenement}"), &erreur);
    }
}

/// Mode de rendu pour les familles d'interface (TSK-538 / DEC-030)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Resource, serde::Serialize, serde::Deserialize)]
pub enum BagsUiMode {
    #[default]
    Native,
    Lua,
}

impl BagsUiMode {
    #[allow(clippy::should_implement_trait)] // TSK-1417 : rend une Option (pas FromStr) ; nom garde pour les appelants
    pub fn from_str(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "native" => Some(BagsUiMode::Native),
            "lua" => Some(BagsUiMode::Lua),
            _ => None,
        }
    }
}

/// Familles d'interface utilisateur supportées pour le montage, la coexistence et le retour arrière (TSK-538 / DEC-030)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum UiFamily {
    Bags,
    PlayerFrame,
    TargetFrame,
    /// TSK-779 : cadres des membres du groupe (`PartyMemberFrame1..4`).
    Party,
    CastingBar,
    ActionBars,
    Minimap,
    Buffs,
    Chat,
    Character,
    Spellbook,
    Talents,
    Bank,
    Merchant,
    /// TSK-807 : ecurie du chasseur (`PetStableFrame`).
    Stable,
    Quest,
    GameMenu,
    /// TSK-593 : panneau des options graphiques, monte separement du menu de
    /// jeu tant que celui-ci reste natif (`game_menu_native.rs`).
    VideoOptions,
    /// TSK-646 : Recherche de donjons (LFD / LFG).
    LFD,
    /// TSK-662 : Maître de vol et trajets aériens (TaxiFrame).
    Taxi,
    /// TSK-661 : Hôtel des Ventes (Blizzard_AuctionUI).
    Auction,
    /// TSK-656 : JcJ, Champs de bataille et Arènes (PVPFrame, BattlefieldFrame).
    PVP,
    /// TSK-664 : Échange sécurisé entre joueurs (TradeFrame).
    Trade,
    /// TSK-663 : Inspection de joueur (Blizzard_InspectUI / InspectFrame).
    Inspect,
    /// TSK-547 : metiers (`Blizzard_TradeSkillUI`).
    TradeSkill,
    /// TSK-548 : boite aux lettres (`MailFrame`, `OpenMailFrame`).
    Mail,
    /// TSK-681 : fenetre de butin (`LootFrame`).
    Loot,
    /// TSK-688 : livres et lettres (`ItemTextFrame`).
    ItemText,
    /// TSK-544 : boites de confirmation du client (`StaticPopup1..4`).
    /// Chargees par plusieurs familles, exportees par aucune : l'abandon d'une
    /// quete demandait confirmation dans une fenetre qui n'atteignait jamais
    /// l'ecran.
    Popups,
    /// TSK-658 : amis, ignores, recherche « Qui ».
    Social,
    /// TSK-544 : dialogues avec les PNJ (GossipFrame, QuestFrame).
    Dialogue,
    /// TSK-683 : Carte du monde (WorldMapFrame en plein écran et mode fenêtré réduit).
    WorldMap,
    /// TSK-668 : calendrier (`Blizzard_Calendar`).
    Calendar,
    /// TSK-657 : hauts faits (`Blizzard_AchievementUI`).
    Achievements,
    /// TSK-686 : maitre de guilde et charte (`GuildRegistrarFrame`, `PetitionFrame`).
    Registrar,
    /// TSK-1032 : armurerie plein ecran (`Quest3D_Armory`).
    Armory,
    /// TSK-1420 : cabine d'essayage (`DressUpFrame`).
    DressUp,
    /// TSK-1421 : entraineur (`Blizzard_TrainerUI`, `ClassTrainerFrame`).
    Trainer,
}

impl UiFamily {
    pub fn as_str(&self) -> &'static str {
        match self {
            UiFamily::Bags => "Bags",
            UiFamily::PlayerFrame => "PlayerFrame",
            UiFamily::TargetFrame => "TargetFrame",
            UiFamily::Party => "Party",
            UiFamily::CastingBar => "CastingBar",
            UiFamily::ActionBars => "ActionBars",
            UiFamily::Minimap => "Minimap",
            UiFamily::Buffs => "Buffs",
            UiFamily::Chat => "Chat",
            UiFamily::Character => "Character",
            UiFamily::Spellbook => "Spellbook",
            UiFamily::Talents => "Talents",
            UiFamily::Bank => "Bank",
            UiFamily::Merchant => "Merchant",
            UiFamily::Stable => "Stable",
            UiFamily::Quest => "Quest",
            UiFamily::GameMenu => "GameMenu",
            UiFamily::VideoOptions => "VideoOptions",
            UiFamily::LFD => "LFD",
            UiFamily::Taxi => "Taxi",
            UiFamily::Auction => "Auction",
            UiFamily::PVP => "PVP",
            UiFamily::Trade => "Trade",
            UiFamily::Inspect => "Inspect",
            UiFamily::Social => "Social",
            UiFamily::Dialogue => "Dialogue",
            UiFamily::Popups => "Popups",
            UiFamily::TradeSkill => "TradeSkill",
            UiFamily::Mail => "Mail",
            UiFamily::Loot => "Loot",
            UiFamily::ItemText => "ItemText",
            UiFamily::WorldMap => "WorldMap",
            UiFamily::Calendar => "Calendar",
            UiFamily::Achievements => "Achievements",
            UiFamily::Registrar => "Registrar",
            UiFamily::Armory => "Armory",
            UiFamily::DressUp => "DressUp",
            UiFamily::Trainer => "Trainer",
        }
    }

    #[allow(clippy::should_implement_trait)] // TSK-1417 : rend une Option (pas FromStr) ; nom garde pour les appelants
    pub fn from_str(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "bags" | "container" => Some(UiFamily::Bags),
            "player" | "playerframe" => Some(UiFamily::PlayerFrame),
            "target" | "targetframe" => Some(UiFamily::TargetFrame),
            "party" | "partyframe" => Some(UiFamily::Party),
            "castingbar" | "castbar" | "castingbarframe" => Some(UiFamily::CastingBar),
            "actionbars" | "actionbar" | "mainmenubar" => Some(UiFamily::ActionBars),
            "minimap" => Some(UiFamily::Minimap),
            "buffs" | "buffframe" => Some(UiFamily::Buffs),
            "chat" | "chatframe" => Some(UiFamily::Chat),
            "character" | "characterframe" => Some(UiFamily::Character),
            "spellbook" | "spellbookframe" => Some(UiFamily::Spellbook),
            "talents" | "talentframe" => Some(UiFamily::Talents),
            "bank" | "bankframe" => Some(UiFamily::Bank),
            "merchant" | "merchantframe" => Some(UiFamily::Merchant),
            "stable" | "petstableframe" => Some(UiFamily::Stable),
            "quest" | "questlog" | "questlogframe" => Some(UiFamily::Quest),
            "gamemenu" | "gamemenuframe" | "menu" => Some(UiFamily::GameMenu),
            "lfd" | "lfg" | "dungeon" | "lfdparentframe" => Some(UiFamily::LFD),
            "taxi" | "taxiframe" => Some(UiFamily::Taxi),
            "auction" | "auctionframe" | "ah" => Some(UiFamily::Auction),
            "pvp" | "pvpframe" | "battleground" | "battlefield" | "arena" => Some(UiFamily::PVP),
            "trade" | "tradeframe" => Some(UiFamily::Trade),
            "inspect" | "inspectframe" | "blizzard_inspectui" => Some(UiFamily::Inspect),
            "social" | "friends" | "friendsframe" => Some(UiFamily::Social),
            "dialogue" | "gossip" | "gossipframe" | "questframe" => Some(UiFamily::Dialogue),
            "popups" | "staticpopup" => Some(UiFamily::Popups),
            "tradeskill" | "tradeskillframe" | "professions" => Some(UiFamily::TradeSkill),
            "mail" | "mailframe" => Some(UiFamily::Mail),
            "loot" | "lootframe" => Some(UiFamily::Loot),
            "itemtext" | "itemtextframe" | "livre" => Some(UiFamily::ItemText),
            "worldmap" | "map" | "worldmapframe" => Some(UiFamily::WorldMap),
            "calendar" | "calendrier" | "calendarframe" => Some(UiFamily::Calendar),
            "achievements" | "achievement" | "achievementframe" | "hautsfaits" => Some(UiFamily::Achievements),
            "armory" | "armurerie" | "quest3d_armory" => Some(UiFamily::Armory),
            "registrar" | "guildregistrar" | "guildregistrarframe" | "petition" | "petitionframe" | "charte" => Some(UiFamily::Registrar),
            "dressup" | "dressupframe" | "cabine" => Some(UiFamily::DressUp),
            "trainer" | "classtrainerframe" | "entraineur" => Some(UiFamily::Trainer),
            _ => None,
        }
    }

    pub fn root_frames(&self) -> Vec<&'static str> {
        match self {
            UiFamily::Bags => vec![
                "ContainerFrame1", "ContainerFrame2", "ContainerFrame3", "ContainerFrame4",
                "ContainerFrame5", "ContainerFrame6", "ContainerFrame7", "ContainerFrame8",
                "ContainerFrame9", "ContainerFrame10", "ContainerFrame11", "ContainerFrame12",
                "ContainerFrame13",
            ],
            UiFamily::PlayerFrame => vec!["PlayerFrame", "PetFrame"],
            UiFamily::TargetFrame => vec!["TargetFrame"],
            UiFamily::Party => vec!["PartyMemberFrame1", "PartyMemberFrame2", "PartyMemberFrame3", "PartyMemberFrame4"],
            // `UIErrorsFrame` : le texte rouge des refus de sort (TSK-801 C03), re-exporte avec la barre d'incantation.
            // TSK-679 : les trois minuteries miroir (souffle, fatigue, feu) de `MirrorTimer.xml`.
            UiFamily::CastingBar => vec!["CastingBarFrame", "UIErrorsFrame", "MirrorTimer1", "MirrorTimer2", "MirrorTimer3"],
            UiFamily::ActionBars => vec![
                "MainMenuBar", "PetActionBarFrame", "BonusActionBarFrame", "MultiBarBottomLeft",
                "MultiBarBottomRight", "MultiBarRight", "MultiBarLeft",
                "ActionButton1", "ActionButton2", "ActionButton3", "ActionButton4",
                "ActionButton5", "ActionButton6", "ActionButton7", "ActionButton8",
                "ActionButton9", "ActionButton10", "ActionButton11", "ActionButton12",
            ],
            UiFamily::Minimap => vec!["MinimapCluster", "TimeManagerFrame"],
            UiFamily::Buffs => vec!["BuffFrame", "TemporaryEnchantFrame", "ConsolidatedBuffs"],
            UiFamily::Chat => vec![
                // `NUM_CHAT_WINDOWS` vaut 10 (`ChatFrame.lua:5`) : le XML cree
                // les dix, et les trois dernieres etaient laissees hors de
                // l'arene. Sans rectangle, leur `OnLoad` ne pouvait pas etre
                // rejoue et s'arretait sur `GetRight()` nil (TSK-670).
                "ChatFrame1", "ChatFrame2", "ChatFrame3", "ChatFrame4", "ChatFrame5",
                "ChatFrame6", "ChatFrame7", "ChatFrame8", "ChatFrame9", "ChatFrame10",
                // Les onglets, le gestionnaire d'ancrage et le bouton de menu
                // sont des cadres de premier niveau dans `FloatingChatFrame.xml`,
                // pas des enfants des fenetres : sans eux dans les racines, ils
                // ne sont pas montes du tout (TSK-650).
                "ChatFrame1Tab", "ChatFrame2Tab", "ChatFrame3Tab", "ChatFrame4Tab",
                "ChatFrame5Tab", "ChatFrame6Tab", "ChatFrame7Tab", "ChatFrame8Tab",
                "ChatFrame9Tab", "ChatFrame10Tab",
                "GeneralDockManager", "ChatFrameMenuButton",
                // La zone de saisie est, elle aussi, un cadre de premier niveau
                // (`ChatFrameEditBoxTemplate`, parent UIParent). Hors des
                // racines, elle n'avait aucun noeud dans l'arene : le Lua
                // croyait le focus pris, l'hote le lachait faute de widget, et
                // chaque frappe etait jetee (TSK-779).
                "ChatFrame1EditBox", "ChatFrame2EditBox", "ChatFrame3EditBox",
                "ChatFrame4EditBox", "ChatFrame5EditBox", "ChatFrame6EditBox",
                "ChatFrame7EditBox", "ChatFrame8EditBox", "ChatFrame9EditBox",
                "ChatFrame10EditBox",
            ],
            UiFamily::Character => vec![
                "CharacterFrame",
                "PaperDollFrame",
                "PetPaperDollFrame",
                "ReputationFrame",
                "SkillFrame",
                "TokenFrame",
                "TokenFramePopup",
            ],
            UiFamily::Spellbook => vec!["SpellBookFrame"],
            UiFamily::Talents => vec!["PlayerTalentFrame"],
            // TSK-545 : le coffre de guilde (`Blizzard_GuildBankUI`) et sa fenetre d'onglet vivent avec la banque.
            UiFamily::Bank => vec!["BankFrame", "GuildBankFrame", "GuildBankPopupFrame"],
            UiFamily::Merchant => vec!["MerchantFrame"],
            UiFamily::Stable => vec!["PetStableFrame"],
            // TSK-544 : `QuestFrame` appartient aux dialogues (`Dialogue`) ;
            // le journal a deux cadres de premier niveau, le panneau de
            // commande (abandon, suivi) s'y rattachant par `SetParent`.
            UiFamily::Quest => vec!["QuestLogFrame", "QuestLogDetailFrame", "WatchFrame"],
            UiFamily::Popups => vec!["StaticPopup1", "StaticPopup2", "StaticPopup3", "StaticPopup4"],
            UiFamily::TradeSkill => vec!["TradeSkillFrame"],
            UiFamily::Mail => vec!["MailFrame", "OpenMailFrame"],
            // TSK-681 : les quatre fenetres de jet de groupe sont des racines
            // de `LootFrame.xml`, au meme titre que la fenetre de butin.
            UiFamily::Calendar => vec!["CalendarFrame"],
            UiFamily::Achievements => vec!["AchievementFrame"],
            UiFamily::Registrar => vec!["GuildRegistrarFrame", "PetitionFrame"],
            UiFamily::Armory => vec!["Quest3DArmoryFrame"],
            UiFamily::DressUp => vec!["DressUpFrame"],
            UiFamily::Trainer => vec!["ClassTrainerFrame"],
            UiFamily::Loot => vec!["LootFrame", "GroupLootFrame1", "GroupLootFrame2", "GroupLootFrame3", "GroupLootFrame4"],
            UiFamily::ItemText => vec!["ItemTextFrame"],
            // TSK-593 : le bouton « Options graphiques » du menu de jeu appelle
            // `ShowUIPanel(VideoOptionsFrame)` ; le cadre doit donc etre monte
            // dans l'arene avec le menu lui-meme.
            // TSK-616/660 : l'aide vit avec le menu -- `ToggleGameMenu` lit
            // `HelpFrame` a chaque appel, et le menu l'ouvre.
            UiFamily::GameMenu => vec!["GameMenuFrame", "VideoOptionsFrame", "AudioOptionsFrame", "InterfaceOptionsFrame", "HelpFrame", "TicketStatusFrame", "KeyBindingFrame"],
            // TSK-595 : les listes deroulantes sont des cadres racines, poses
            // sous `UIParent` et non sous le panneau. Sans elles, le menu de
            // resolution s'ouvrait cote Lua sans jamais atteindre l'arene.
            UiFamily::VideoOptions => vec!["VideoOptionsFrame", "DropDownList1", "DropDownList2"],
            // `LFDDungeonReadyDialog` et `LFDDungeonReadyStatus` n'ont pas de
            // drapeau cache : c'est leur parent `LFDDungeonReadyPopup` qui porte
            // le `Hide()` du XML, et lui seul. Les monter comme racines les
            // detachait de ce parent : la proposition de donjon s'affichait des
            // la connexion, etiree sur tout l'ecran (le `SetAllPoints()` sans
            // argument du dialogue retombait sur `UIParent`) et impossible a
            // fermer. On monte le popup, ses deux enfants viennent avec.
            UiFamily::LFD => vec!["LFDParentFrame", "LFDDungeonReadyPopup", "LFDRoleCheckPopup"],
            UiFamily::Taxi => vec!["TaxiFrame"],
            UiFamily::Auction => vec!["AuctionFrame", "AuctionProgressFrame"],
            UiFamily::PVP => vec!["PVPParentFrame", "BattlefieldFrame"],
            UiFamily::Trade => vec!["TradeFrame"],
            UiFamily::Inspect => vec!["InspectFrame"],
            // TSK-659 : `GuildFrame`, `GuildInfoFrame` et le detail d'un membre sont des enfants de
            // `FriendsFrame` ; seule la fenetre des rangs est une racine a part.
            UiFamily::Social => vec!["FriendsFrame", "AddFriendFrame", "FriendsFriendsFrame", "GuildControlPopupFrame"],
            UiFamily::Dialogue => vec!["GossipFrame", "QuestFrame"],
            // TSK-683 : les menus continent/zone ouvrent `DropDownList1`, cadre
            // racine distinct du panneau (cf. VideoOptions, TSK-595).
            UiFamily::WorldMap => vec!["WorldMapFrame", "DropDownList1", "DropDownList2"],
        }
    }
}

/// Registre global des familles d'UI et de leur mode d'exécution (TSK-538 / DEC-030)
#[derive(Debug, Clone, Resource)]
pub struct UiFamilyRegistry {
    pub profile: String,
    pub modes: HashMap<UiFamily, BagsUiMode>,
    pub mounted_families: HashSet<UiFamily>,
}

/// DEC-038 (TSK-691) : toutes les familles demarrent en Lua ; `--ui-legacy`
/// remet le natif partout (`UiFamilyRegistry::en_mode_legacy`).
impl Default for UiFamilyRegistry {
    fn default() -> Self {
        let mut modes = HashMap::new();
        modes.insert(UiFamily::Bags, BagsUiMode::Lua);
        modes.insert(UiFamily::PlayerFrame, BagsUiMode::Lua);
        modes.insert(UiFamily::TargetFrame, BagsUiMode::Lua);
        modes.insert(UiFamily::Party, BagsUiMode::Lua);
        modes.insert(UiFamily::CastingBar, BagsUiMode::Lua);
        modes.insert(UiFamily::ActionBars, BagsUiMode::Lua);
        modes.insert(UiFamily::Minimap, BagsUiMode::Lua);
        modes.insert(UiFamily::Buffs, BagsUiMode::Lua);
        modes.insert(UiFamily::Chat, BagsUiMode::Lua);
        modes.insert(UiFamily::Character, BagsUiMode::Lua);
        modes.insert(UiFamily::Spellbook, BagsUiMode::Lua);
        modes.insert(UiFamily::Talents, BagsUiMode::Lua);
        modes.insert(UiFamily::Bank, BagsUiMode::Lua);
        modes.insert(UiFamily::Merchant, BagsUiMode::Lua);
        modes.insert(UiFamily::Stable, BagsUiMode::Lua);
        modes.insert(UiFamily::Quest, BagsUiMode::Lua);
        modes.insert(UiFamily::LFD, BagsUiMode::Lua);
        modes.insert(UiFamily::Taxi, BagsUiMode::Lua);
        modes.insert(UiFamily::Auction, BagsUiMode::Lua);
        modes.insert(UiFamily::PVP, BagsUiMode::Lua);
        modes.insert(UiFamily::Trade, BagsUiMode::Lua);
        modes.insert(UiFamily::Inspect, BagsUiMode::Lua);
        modes.insert(UiFamily::Social, BagsUiMode::Lua);
        modes.insert(UiFamily::Dialogue, BagsUiMode::Lua);
        modes.insert(UiFamily::Popups, BagsUiMode::Lua);
        modes.insert(UiFamily::TradeSkill, BagsUiMode::Lua);
        modes.insert(UiFamily::Mail, BagsUiMode::Lua);
        modes.insert(UiFamily::Loot, BagsUiMode::Lua);
        modes.insert(UiFamily::ItemText, BagsUiMode::Lua);
        modes.insert(UiFamily::GameMenu, BagsUiMode::Lua);
        modes.insert(UiFamily::WorldMap, BagsUiMode::Lua);
        modes.insert(UiFamily::Calendar, BagsUiMode::Lua);
        modes.insert(UiFamily::Achievements, BagsUiMode::Lua);
        modes.insert(UiFamily::Registrar, BagsUiMode::Lua);
        modes.insert(UiFamily::Armory, BagsUiMode::Lua);
        modes.insert(UiFamily::DressUp, BagsUiMode::Lua);
        modes.insert(UiFamily::Trainer, BagsUiMode::Lua);

        Self {
            profile: "wotlk-stock".to_string(),
            modes,
            mounted_families: HashSet::new(),
        }
    }
}

impl UiFamilyRegistry {
    /// DEC-038 : `--ui-legacy`, toutes les familles en natif.
    pub fn en_mode_legacy(&mut self) {
        for mode in self.modes.values_mut() {
            *mode = BagsUiMode::Native;
        }
    }

    /// Ligne du journal exigee par DEC-038 pour toute preuve.
    pub fn ligne_de_journal(&self) -> String {
        if self.modes.values().all(|m| *m == BagsUiMode::Lua) {
            format!("ui: lua profil={}", self.profile)
        } else {
            "ui: legacy".to_string()
        }
    }

    pub fn is_lua(&self, family: UiFamily) -> bool {
        self.modes.get(&family).copied().unwrap_or(BagsUiMode::Native) == BagsUiMode::Lua
    }
}

/// TSK-928 : la condition d'ordonnancement unique des systemes natifs : la
/// famille n'est pas en Lua (sans registre, tout est natif). Remplace les
/// `run_if(not(lua_*_active))` de `main.rs` et les retours anticipes sur le
/// registre dans chaque `*_native.rs`.
pub fn famille_native(famille: UiFamily) -> impl Fn(Option<Res<UiFamilyRegistry>>) -> bool + Clone {
    move |registre: Option<Res<UiFamilyRegistry>>| registre.map(|r| !r.is_lua(famille)).unwrap_or(true)
}

impl UiFamilyRegistry {

    pub fn set_mode(&mut self, family: UiFamily, mode: BagsUiMode) {
        self.modes.insert(family, mode);
    }

    pub fn is_mounted(&self, family: UiFamily) -> bool {
        self.mounted_families.contains(&family)
    }
}

/// TSK-632 -- l'empreinte d'une case de sac : son GUID, ce que la mise a jour
/// d'objet en dit (entree, icone, pile, verrou), la fiche du modele quand le
/// serveur y a repondu, et la durabilite de cet exemplaire.
type CaseDeSac = (
    u64,
    Option<(u32, String, u32, bool)>,
    Option<crate::net_entities::ItemInfo>,
    Option<(u32, u32)>,
);

/// Configuration globale du sous-système de sacs
#[derive(Debug, Clone, Resource)]
pub struct BagsUiConfig {
    pub profile: String,
    pub last_synced_money: Option<u32>,
    pub last_synced_bags: [Option<Vec<u64>>; 13],
    pub is_initialized: bool,
    // Includes owner, GUIDs and metadata: a split may keep the same item GUID.
    // TSK-632 : la fiche du modele et la durabilite font partie de l'empreinte.
    // Elles arrivent apres le contenu ; sans elles, le sac ne se resynchronise
    // pas au moment ou « Item 6948 » devient un nom.
    /// 0..=4 sacs du personnage, 5..=11 sacs de banque, 12 la banque (TSK-545).
    last_synced_contents: [Option<(u64, Vec<CaseDeSac>)>; 13],
}

impl Default for BagsUiConfig {
    fn default() -> Self {
        Self {
            profile: "wotlk-stock".to_string(),
            last_synced_money: None,
            last_synced_bags: std::array::from_fn(|_| None),
            is_initialized: false,
            last_synced_contents: std::array::from_fn(|_| None),
        }
    }
}

/// Vérifie si le profil FrameXML demandé est supporté
pub fn is_valid_profile(profile: &str) -> bool {
    matches!(profile, "wotlk-stock" | "wotlk-hd" | "ascension")
}

/// Enregistre le chargeur dynamique `__WOW_LOAD_FILE__` dans la VM Lua
pub fn register_wow_file_loader(lua: &Lua, profile: &str) -> Result<(), String> {
    let profile_str = profile.to_string();
    let load_fn = lua
        .create_function(move |lua, file_path: String| {
            let clean = file_path.trim().replace('\\', "/");
            if clean.is_empty() {
                return Ok(true);
            }
            let file_name = clean.rsplit('/').next().unwrap_or(&clean);
            let suffixes = [
                clean.clone(),
                format!("{clean}.lua"),
                format!("Interface/FrameXML/{clean}"),
                format!("Interface/FrameXML/{clean}.lua"),
                format!("Interface/FrameXML/{file_name}"),
                format!("Interface/FrameXML/{file_name}.lua"),
                format!("Interface/GlueXML/{clean}"),
                format!("Interface/GlueXML/{clean}.lua"),
                format!("Interface/GlueXML/{file_name}"),
                format!("Interface/GlueXML/{file_name}.lua"),
            ];
            let candidates: Vec<(std::path::PathBuf, &String)> =
                crate::chemins::packs_d_interface(&profile_str).iter().flat_map(|b| suffixes.iter().map(move |s| (b.join(s), s))).collect();

            let mut loaded = false;
            for (p, rel) in &candidates {
                if p.existe() {
                    if let Ok(code) = quest3d_plateforme::fs::read_to_string(p) {
                        lua.load(&code).set_name(p.to_string_lossy()).exec()?;
                        // TSK-682 : `<Script file="UIParent.lua"/>` rejoue le fichier : ses correctifs aussi.
                        crate::correctifs_ui::apres(lua, rel).map_err(LuaError::RuntimeError)?;
                        loaded = true;
                        break;
                    }
                }
            }

            if !loaded {
                return Err(LuaError::RuntimeError(format!(
                    "__WOW_LOAD_FILE__: fichier requis introuvable dans le pack {} : {}",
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

/// Copie de `SlashCmdList` avant le chargement de `ChatFrame.lua`, qui la remet a zero.
const GARDER_LES_COMMANDES: &str = r#"
    __QUEST3D_COMMANDES_GARDEES = {}
    for nom, fonction in pairs(SlashCmdList or {}) do __QUEST3D_COMMANDES_GARDEES[nom] = fonction end
"#;

/// Remet les commandes gardees que la nouvelle table n'a pas (celles du client restent prioritaires).
const REPOSER_LES_COMMANDES: &str = r#"
    SlashCmdList = SlashCmdList or {}
    for nom, fonction in pairs(__QUEST3D_COMMANDES_GARDEES or {}) do
        if SlashCmdList[nom] == nil then SlashCmdList[nom] = fonction end
    end
    __QUEST3D_COMMANDES_GARDEES = nil
"#;

/// TSK-1134 : vide les fenetres de discussion au changement de personnage.
pub const VIDER_LES_DISCUSSIONS: &str = "for _, n in ipairs(CHAT_FRAMES or {}) do local f = _G[n] if f and f.Clear then f:Clear() end end";

/// Helper pour charger un fichier Lua compilé depuis les chemins candidats
pub fn load_compiled_file(lua: &Lua, rel_path: &str, profile: &str) -> Result<(), String> {
    if !is_valid_profile(profile) {
        return Err(format!("Profil invalide ou non reconnu : {}", profile));
    }

    let trouver = |rel: &str| -> Option<std::path::PathBuf> {
        crate::chemins::packs_d_interface(profile).into_iter().map(|b| b.join(rel)).find(|p| p.est_fichier())
    };
    let executer = |chemin: &Path, rel: &str| -> Result<(), String> {
        let code = quest3d_plateforme::fs::read_to_string(chemin).map_err(|e| format!("Lecture {} : {e}", chemin.display()))?;
        lua.load(&code)
            .set_name(chemin.to_string_lossy())
            .exec()
            .map_err(|e| format!("Erreur exécution {} : {:?}", chemin.display(), e))?;
        // TSK-1113 : retouches du projet, apres le fichier du client qu'elles corrigent.
        crate::correctifs_ui::apres(lua, rel)
    };
    let compile_xml = rel_path.ends_with(".xml.lua");
    if let Some(chemin) = trouver(rel_path) {
        // TSK-1009 : un `.xml.lua` deja execute par le repli ci-dessous ne l'est pas deux fois.
        if compile_xml {
            if marque_xml(lua, rel_path).as_deref() == Some("repli") {
                return Ok(());
            }
            marquer_xml(lua, rel_path, "direct");
        }
        return executer(&chemin, rel_path);
    }
    // TSK-1009 : le pack du Mac (compilateur Python) portait aussi, sous `X.lua`, une ancienne
    // compilation de `X.xml` quand le client n'a pas de `X.lua` (`Fonts.lua`, `BasicControls.lua`...).
    // Le pack produit par `quest3d-assets` n'a que `X.xml.lua` : on l'execute a la place, une fois.
    if let Some(soeur) = rel_path.strip_suffix(".lua").filter(|_| !compile_xml).map(|b| format!("{b}.xml.lua")) {
        if let Some(chemin) = trouver(&soeur) {
            // Deja execute (directement ou par ce repli) : rien a refaire.
            if marque_xml(lua, &soeur).is_some() {
                return Ok(());
            }
            marquer_xml(lua, &soeur, "repli");
            return executer(&chemin, &soeur);
        }
    }

    Err(format!("Fichier compilé introuvable pour le profil {} : {}", profile, rel_path))
}

/// Table Lua des `.xml.lua` executes, avec leur voie : « direct » ou « repli » (TSK-1009).
const XML_EXECUTES: &str = "__QUEST3D_XML_EXECUTES__";

fn marque_xml(lua: &Lua, rel: &str) -> Option<String> {
    lua.globals().get::<LuaTable>(XML_EXECUTES).ok()?.get::<Option<String>>(rel.to_ascii_lowercase()).ok().flatten()
}

fn marquer_xml(lua: &Lua, rel: &str, voie: &str) {
    let g = lua.globals();
    if let Some(t) = g.get::<LuaTable>(XML_EXECUTES).ok().or_else(|| lua.create_table().ok()) {
        let _ = t.set(rel.to_ascii_lowercase(), voie);
        let _ = g.set(XML_EXECUTES, t);
    }
}

/// Convertit un couple (bag_id, slot_id) Lua (1-based) en couple réseau WoW (bag, slot)
/// - Sac à dos (bag 0) : slots 1..16 -> (bag 255, slot 23..38)
/// - Sacs équipés (bags 1..4) : slots 1..36 -> (bag 19..22, slot 0..35)
pub fn lua_bag_slot_to_network(bag_id: u32, slot_id: u32) -> Option<(u8, u8)> {
    if bag_id == 0 {
        if (1..=16).contains(&slot_id) {
            Some((255, (22 + slot_id) as u8))
        } else {
            None
        }
    } else if (1..=4).contains(&bag_id) {
        if (1..=36).contains(&slot_id) {
            Some(((18 + bag_id) as u8, (slot_id - 1) as u8))
        } else {
            None
        }
    } else if bag_id == quest3d_lua::state::SAC_BANQUE {
        // TSK-545 : les 28 cases de la banque, emplacements 39 a 66 du sac 255.
        (1..=28).contains(&slot_id).then(|| (255, (38 + slot_id) as u8))
    } else if (5..=11).contains(&bag_id) {
        // Sacs de banque : le sac 255 les porte en 67 a 73.
        (1..=36).contains(&slot_id).then(|| ((62 + bag_id) as u8, (slot_id - 1) as u8))
    } else {
        None
    }
}

thread_local! {
    /// TSK-1303 : pendant l'export du HUD de jeu 4.4 (`hud_cata::arene_du_jeu`), un cadre cache est exporte sans
    /// ses regions ni ses enfants (rien n'en serait dessine). L'interface 4.4 a des milliers de cadres caches
    /// (talents, hauts faits, collections...) : leur parcours coutait 640 a 790 ms par reexport, a chaque Show/Hide.
    /// Tout Show/Hide reexporte l'arene : un sous-arbre qui reapparait est donc reconstruit a ce moment-la.
    pub static ELAGUER_LES_CACHES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Construit une `WidgetArena` complète directement à partir de l'état Lua (DEC-028 / DEC-030)
pub fn build_widget_arena_from_lua(lua: &Lua, root_frames: &[&str]) -> WidgetArena {
    let _chrono = crate::profil_systemes::Chrono::demarrer("arene_lua_construire");
    let _famille = crate::profil_systemes::Chrono::demarrer_nomme("construire:", root_frames.first().copied().unwrap_or(""));
    let mut arena = WidgetArena::default();
    let globals = lua.globals();

    for &name in root_frames {
        if let Ok(frame_table) = globals.get::<LuaTable>(name) {
            add_frame_to_arena(lua, &mut arena, &frame_table, None, 1.0, 1.0);
        }
    }

    arena
}

#[allow(clippy::only_used_in_recursion)] // TSK-1417 : signature publique conservee
pub fn add_frame_to_arena(
    lua: &Lua,
    arena: &mut WidgetArena,
    table: &LuaTable,
    parent_idx: Option<usize>,
    parent_inherited_scale: f32,
    parent_inherited_alpha: f32,
) -> Option<usize> {
    // TSK-583 : `__name` et non `name` — voir `quest3d_lua::api::frame::nom_de_widget`.
    let name: String = quest3d_lua::api::frame::nom_de_widget(table).unwrap_or_default();

    if !name.is_empty() && parent_idx.is_none() && arena.nodes.iter().any(|n| n.name == name) {
        return None;
    }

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
    // La visibilité descend, comme l'échelle et l'alpha juste au-dessus : masquer
    // un cadre masque tout ce qu'il porte. Sans cet héritage, les régions d'un
    // bouton caché continuaient d'être dessinées — les pièces d'or et d'argent
    // restaient à l'écran alors que `MoneyFrame_Update` les avait repliées, d'où
    // les trois pièces alignées sous le sac à dos.
    let parent_visible = parent_idx.map(|i| arena.nodes[i].visible).unwrap_or(true);
    // TSK-587 : les textures d'état d'un bouton (enfoncé, survolé, désactivé)
    // ne se montrent que pendant l'interaction, que le moteur n'implémente pas.
    // Dessinées en permanence, elles recouvraient l'icône de l'objet — d'où des
    // cases de sac noires malgré une icône correctement posée.
    let mut etat_interaction = table
        .get::<Option<bool>>("__etatInteraction")
        .ok()
        .flatten()
        .unwrap_or(false);
    // TSK-676 : l'etat desactive, lui, n'a pas besoin de la souris -- c'est le
    // FrameXML qui le pose (`TalentMicroButton:Disable()` sous le niveau 10,
    // `UpdateMicroButtons`). Sans lui, le bouton restait dessine actif et le
    // clic, refuse a raison par `ToggleTalentFrame`, semblait perdu.
    if let Some(proprietaire) = table.get::<Option<LuaTable>>("__parent").ok().flatten() {
        let desactive = proprietaire.get::<Option<bool>>("enabled").ok().flatten() == Some(false);
        let region = |champ: &str| proprietaire.get::<Option<LuaTable>>(champ).ok().flatten();
        let est = |r: Option<LuaTable>| r.is_some_and(|r| r.to_pointer() == table.to_pointer());
        if desactive && region("__disabledTextureRegion").is_some() {
            if est(region("__normalTextureRegion")) {
                etat_interaction = true;
            } else if est(region("__disabledTextureRegion")) {
                etat_interaction = false;
            }
        }
        // TSK-652 : la coche suit l'etat de la case, pas une interaction.
        // Toujours cachee, aucune case ne montrait jamais son etat.
        // TSK-1122 : la region donnee a `SetStatusBarTexture` est dessinee par la barre (teinte, coupee a sa
        // valeur) ; dessinee aussi seule, elle couvrait la barre de vie d'un aplat blanc pleine largeur.
        if est(region("barTextureObjet")) {
            etat_interaction = true;
        }
        let coche = proprietaire.get::<Option<bool>>("checked").ok().flatten().unwrap_or(false);
        if est(region("__checkedTextureRegion")) {
            etat_interaction = !(coche && !desactive);
        } else if est(region("__disabledCheckedTextureRegion")) {
            etat_interaction = !(coche && desactive);
        }
    }
    let visible = parent_visible
        && !etat_interaction
        && table
            .get::<Option<bool>>("isShown")
            .ok()
            .flatten()
            .unwrap_or(true);
    // TSK-1301 : en Cata, un cadre d'alpha nul (bouton de defilement de la discussion, `alpha="0"` en attendant le
    // survol) n'est pas dessine. shortcut: alpha local seul (l'heritage est calcule plus bas) ; WotLK inchange.
    let visible = visible && !(crate::hud_cata::cata_actif() && table.get::<Option<f32>>("alpha").ok().flatten().is_some_and(|a| a <= 0.001));
    let parent_strata = parent_idx.map(|i| arena.nodes[i].strata).unwrap_or(FrameStrata::Medium);
    let strata = table
        .get::<Option<String>>("frameStrata")
        .ok()
        .flatten()
        .and_then(|s| FrameStrata::from_str(&s))
        .unwrap_or(parent_strata);
    // TSK-761 : les boutons d'un menu deroulant portent leur strate DIALOG propre, sous celle de la
    // liste (FULLSCREEN_DIALOG) : le clic tombait sur la liste et jamais sur l'entree choisie.
    let strata = match parent_idx {
        Some(i) if arena.nodes[i].name.starts_with("DropDownList") => strata.max(parent_strata),
        _ => strata,
    };
    // Le niveau de dessin descend comme dans WoW : un cadre enfant se place un
    // cran au-dessus de son parent, une région (texture, texte) reste au niveau
    // du cadre qui la porte. Sans cette propagation, tout partageait le niveau 1
    // et l'ordre de dessin tombait au hasard de l'insertion : les cases 5 et 6
    // du sac de six étaient correctement posées (y=120..157) mais passaient
    // sous le fond du sac (`BackgroundTop`, y=124..194), qui portait le même
    // niveau — d'où un sac de six cases n'en montrant que quatre.
    let parent_level = parent_idx.map(|i| arena.nodes[i].level).unwrap_or(0);
    let is_region = matches!(kind, Some(WidgetKind::Texture) | Some(WidgetKind::FontString));
    let level = table
        .get::<Option<i32>>("frameLevel")
        .ok()
        .flatten()
        .unwrap_or(if is_region { parent_level.max(1) } else { parent_level + 1 });
    // Le calque de la région, posé par `CreateTexture(nom, "BORDER")` et
    // consorts. Deuxième moitié de la même histoire que le niveau ci-dessus :
    // toutes les régions d'un cadre y partageaient la même profondeur, si bien
    // que l'icône d'un objet (BORDER) pouvait passer sous le fond de sa case
    // (BACKGROUND) — l'arène portait la bonne texture, l'écran montrait une
    // case noire (TSK-587).
    let draw_layer = table
        .get::<Option<String>>("layer")
        .ok()
        .flatten()
        .map(|l| match l.to_ascii_uppercase().as_str() {
            "BACKGROUND" => 0,
            "BORDER" => 1,
            "ARTWORK" => 2,
            "OVERLAY" => 3,
            "HIGHLIGHT" => 4,
            _ => 0,
        })
        .unwrap_or(0);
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
        // TSK-637 : la texture normale d'un bouton existe en deux exemplaires.
        // `SetNormalTexture` range le chemin dans le champ `normalTexture` et
        // construit en plus une vraie region nommee `$parentNormalTexture`,
        // que l'export publie comme noeud enfant. Prendre aussi le champ ici
        // dessinait donc deux fois la meme image -- et a deux tailles, la
        // region ayant ses propres dimensions et ancres. C'est ce que l'ecran
        // montrait sous les micro-boutons : deux dessins decales l'un sur
        // l'autre. Quand la region existe, c'est elle qui dessine.
        .or_else(|| {
            table
                .get::<Option<LuaTable>>("__normalTextureRegion")
                .ok()
                .flatten()
                .is_none()
                .then(|| table.get::<Option<String>>("__normalTexture").ok().flatten())
                .flatten()
        })
        .filter(|s| !s.is_empty());
    // TSK-1358 : dessinee en disque tant que la texture est celle posee par `SetPortraitToTexture`.
    let portrait_rond = texture_file.is_some() && table.get::<Option<String>>("__portrait").ok().flatten() == texture_file;

    // Les coordonnées de découpe. Un bouton porte le chemin de sa texture normale
    // dans `normalTexture`, mais la découpe reste sur la région adoptée par
    // `SetNormalTexture` : il faut aller l'y chercher, sinon l'atlas entier est
    // dessiné. C'est le cas des trois pièces, taillées dans `UI-MoneyIcons` par
    // `CreateMoneyButtonNormalTexture` — sans découpe, chaque bouton montrait l'or,
    // l'argent et le cuivre côte à côte, le chiffre par-dessus.
    let read_tex_coords = |t: &LuaTable| -> Option<(f32, f32, f32, f32)> {
        t.contains_key("texCoordL").unwrap_or(false).then(|| {
            (
                t.get::<f32>("texCoordL").unwrap_or(0.0),
                t.get::<f32>("texCoordR").unwrap_or(1.0),
                t.get::<f32>("texCoordT").unwrap_or(0.0),
                t.get::<f32>("texCoordB").unwrap_or(1.0),
            )
        })
    };
    let tex_coords = read_tex_coords(table).or_else(|| {
        table
            .get::<Option<LuaTable>>("__normalTextureRegion")
            .ok()
            .flatten()
            .and_then(|region| read_tex_coords(&region))
    });

    let local_alpha = table.get::<Option<f32>>("alpha").ok().flatten().unwrap_or(1.0);
    let effective_alpha = (parent_inherited_alpha * local_alpha).clamp(0.0, 1.0);

    let color = if table.contains_key("colorR").unwrap_or(false) {
        let cr = table.get::<f32>("colorR").unwrap_or(1.0);
        let cg = table.get::<f32>("colorG").unwrap_or(1.0);
        let cb = table.get::<f32>("colorB").unwrap_or(1.0);
        let ca = table.get::<f32>("colorA").unwrap_or(1.0) * effective_alpha;
        Some((cr, cg, cb, ca))
    } else if matches!(kind, Some(WidgetKind::FontString)) && table.contains_key("textColorR").unwrap_or(false) {
        // TSK-725 : la couleur d'un texte vient de son objet de police
        // (`QuestFont` = noir sur le parchemin) tant que le FrameXML n'a pas
        // appele `SetTextColor` sur le texte lui-meme. `appliquer_police` la
        // recopie sous `textColor*` ; sans cette lecture le texte restait blanc.
        let cr = table.get::<f32>("textColorR").unwrap_or(1.0);
        let cg = table.get::<f32>("textColorG").unwrap_or(1.0);
        let cb = table.get::<f32>("textColorB").unwrap_or(1.0);
        let ca = table.get::<f32>("textColorA").unwrap_or(1.0) * effective_alpha;
        Some((cr, cg, cb, ca))
    } else if table.contains_key("barColorR").unwrap_or(false) {
        let cr = table.get::<f32>("barColorR").unwrap_or(1.0);
        let cg = table.get::<f32>("barColorG").unwrap_or(1.0);
        let cb = table.get::<f32>("barColorB").unwrap_or(1.0);
        let ca = table.get::<f32>("barColorA").unwrap_or(1.0) * effective_alpha;
        Some((cr, cg, cb, ca))
    } else if effective_alpha < 1.0 && (texture_file.is_some() || !matches!(kind, Some(WidgetKind::Frame) | Some(WidgetKind::Button) | Some(WidgetKind::CheckButton))) {
        // Teinte neutre qui ne porte que l'alpha : pour une texture, un texte,
        // une barre. Un cadre ou un bouton sans texture n'a rien a teindre ;
        // la couleur etait dessinee comme un aplat blanc translucide (le
        // rectangle clair sous les onglets du chat, TSK-701).
        Some((1.0, 1.0, 1.0, effective_alpha))
    } else {
        None
    };
    // TSK-1291 : une texture videe (`SetTexture(nil)`) ne dessine rien, meme teintee par `SetVertexColor` ; seul un
    // aplat (`SetTexture(r, g, b)`, `SetColorTexture`, `<Color>` du XML) dessine sa couleur. Les bordures du backdrop
    // 4.4 sans fichier de bord (`BACKDROP_WRATH_CHARACTER_CREATE_TOOLTIP_32_32`) peignaient l'encadre en blanc.
    let videe = matches!(kind, Some(WidgetKind::Texture))
        && texture_file.is_none()
        && table.get::<Option<String>>("texturePath").ok().flatten().is_some_and(|p| p.is_empty())
        && !table.get::<bool>("__aplat").unwrap_or(false);
    let color = if videe { None } else { color };

    // TSK-630 : le fond bordé, posé par `SetBackdrop` — soit depuis le XML
    // compilé, soit par un addon, c'est le même chemin. Les tailles sont en
    // unités d'interface, comme les décalages d'ancre : sans l'échelle, la
    // bordure d'une infobulle naît à la moitié de son épaisseur sur un écran
    // haut et au double sur un écran court.
    let backdrop = table
        .get::<Option<LuaTable>>("__backdrop")
        .ok()
        .flatten()
        .and_then(|bd| {
            let bg_file = bd.get::<Option<String>>("bgFile").ok().flatten().filter(|s| !s.is_empty());
            let edge_file = bd.get::<Option<String>>("edgeFile").ok().flatten().filter(|s| !s.is_empty());
            // Ni fond ni bordure : il n'y a rien à dessiner, et peindre le
            // rectangle à la place le remplirait d'un aplat blanc, la teinte
            // par défaut (le piège des textures absentes de TSK-542).
            if bg_file.is_none() && edge_file.is_none() {
                return None;
            }
            let edge_size = bd.get::<Option<f32>>("edgeSize").ok().flatten().unwrap_or(16.0);
            let tile_size = bd.get::<Option<f32>>("tileSize").ok().flatten().unwrap_or(edge_size);
            let insets = bd
                .get::<Option<LuaTable>>("insets")
                .ok()
                .flatten()
                .map(|i| {
                    (
                        i.get::<Option<f32>>("left").ok().flatten().unwrap_or(0.0),
                        i.get::<Option<f32>>("right").ok().flatten().unwrap_or(0.0),
                        i.get::<Option<f32>>("top").ok().flatten().unwrap_or(0.0),
                        i.get::<Option<f32>>("bottom").ok().flatten().unwrap_or(0.0),
                    )
                })
                .unwrap_or((0.0, 0.0, 0.0, 0.0));
            let lire_couleur = |cle: &str| -> Option<(f32, f32, f32, f32)> {
                let v = table.get::<Option<Vec<f32>>>(cle).ok().flatten()?;
                Some((
                    *v.first()?,
                    *v.get(1)?,
                    *v.get(2)?,
                    v.get(3).copied().unwrap_or(1.0) * effective_alpha,
                ))
            };
            Some(Backdrop {
                bg_file,
                edge_file,
                tile: bd.get::<Option<bool>>("tile").ok().flatten().unwrap_or(false),
                tile_size: tile_size * inherited_scale,
                edge_size: edge_size * inherited_scale,
                insets: (
                    insets.0 * inherited_scale,
                    insets.1 * inherited_scale,
                    insets.2 * inherited_scale,
                    insets.3 * inherited_scale,
                ),
                color: lire_couleur("backdropColor"),
                border_color: lire_couleur("backdropBorderColor"),
            })
        });

    let justify_h = table.get::<Option<String>>("justifyH").ok().flatten();
    let justify_v = table.get::<Option<String>>("justifyV").ok().flatten();

    // Min / Max and Value mapping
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
        draw_layer,
        visible,
        movable,
        mouse_enabled,
        texture_file,
        tex_coords,
        tex_rot90: table.get::<Option<bool>>("texRot90").ok().flatten().unwrap_or(false),
        blend_mode: table.get::<Option<String>>("blendMode").ok().flatten().filter(|m| m != "BLEND"),
        slice_border: None,
        font_size: table.get::<Option<f32>>("fontHeight").ok().flatten().map(|s| s * inherited_scale),
        font_file: table.get::<Option<String>>("font").ok().flatten(),
        text,
        scripts: {
            let mut scripts = HashMap::new();
            if let Ok(scripts_tbl) = table.get::<LuaTable>("__scripts") {
                for (k, _) in scripts_tbl.pairs::<String, LuaValue>().flatten() {
                    scripts.insert(k, String::new());
                }
            }
            scripts
        },
        // TSK-1106 : le compilateur FrameXML perd `password="true"` ; les seuls champs de mot de
        // passe du client portent le mot dans leur nom (`AccountLoginPasswordEdit`,
        // `ChannelFrameDaughterFrameChannelPassword`). Masque le texte (`*`) et, sous Android,
        // ouvre le clavier en mode mot de passe, sans suggestions.
        is_password: kind == Some(quest3d_gui::WidgetKind::EditBox) && (name.contains("Password") || table.get::<Option<bool>>("isPassword").ok().flatten() == Some(true)),
        color,
        justify_h,
        justify_v,
        value,
        backdrop,
        // TSK-544 : l'enfant defilant d'un `ScrollFrame` (`SetScrollChild`) est
        // decoupe a sa fenetre et suit son defilement.
        enfant_defilant: table
            .get::<Option<LuaTable>>("__parent")
            .ok()
            .flatten()
            .and_then(|p| p.get::<Option<LuaTable>>("scrollChildFrame").ok().flatten())
            .is_some_and(|enfant| enfant.to_pointer() == table.to_pointer()),
        defilement_vertical: table.get::<Option<f32>>("verticalScroll").ok().flatten().unwrap_or(0.0) * inherited_scale,
        sans_clic_gauche: table.get::<Option<bool>>("__clicsGauches").ok().flatten() == Some(false),
        sans_retour_a_la_ligne: table.get::<Option<bool>>("__sansRetour").ok().flatten() == Some(true),
        portrait_rond,
        decoupe_ses_enfants: table.get::<Option<bool>>("__decoupeEnfants").ok().flatten() == Some(true),
        // TSK-544 : curseur d'une glissiere, place selon sa valeur.
        fraction_curseur: table
            .get::<Option<LuaTable>>("__parent")
            .ok()
            .flatten()
            .filter(|g| {
                g.get::<Option<LuaTable>>("__thumbTexture")
                    .ok()
                    .flatten()
                    .is_some_and(|t| t.to_pointer() == table.to_pointer())
            })
            .map(|g| {
                let min = g.get::<Option<f32>>("minVal").ok().flatten().unwrap_or(0.0);
                let max = g.get::<Option<f32>>("maxVal").ok().flatten().unwrap_or(0.0);
                let val = g.get::<Option<f32>>("val").ok().flatten().unwrap_or(min);
                if max > min { (val - min) / (max - min) } else { 0.0 }
            }),
    };

    let my_idx = arena.push(node);
    if parent_idx.is_none() {
        arena.roots.push(my_idx);
    }

    if !visible && parent_idx.is_some() && ELAGUER_LES_CACHES.with(|e| e.get()) {
        return Some(my_idx);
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

/// Initialise l'environnement Lua pour le ContainerFrame et ses dépendances
/// TSK-623/624 -- aiguillage du double-clic sur un objet vers la voie
/// authentique du client.
///
/// Le double-clic n'existe pas dans le FrameXML de 3.3.5a : chez Blizzard, ces
/// deux gestes passent par le clic droit, qui appelle `UseInventoryItem` sur la
/// fiche et `UseContainerItem` dans un sac. Le geste demande est donc nouveau,
/// mais il ne double aucune logique : il rejoint ces deux fonctions.
///
/// L'aiguillage vit en Lua parce que c'est la que `GetID` et `GetParent`
/// repondent : la case d'un sac ne se deduit pas du nom du bouton, son cadre
/// porte le numero de sac, et les boutons de conteneur sont crees a l'execution
/// — rien ne pourrait leur poser un script a l'initialisation.
/// TSK-631 -- fait de `GameTooltip` un vrai cadre.
///
/// Jusqu'ici, `_G.GameTooltip` etait une table posee a la main (`api/system.rs`),
/// qui rangeait ses lignes dans un champ `lines` qu'aucune chaine de police ne
/// lisait : elle n'etait dans aucune arene, n'avait ni position ni taille, et
/// ne pouvait rien montrer. Le vrai cadre existait pourtant deja dans la
/// famille compilee, avec ses huit lignes `TextLeftN` — simplement, aucune
/// famille ne le chargeait.
///
/// Deux temps, donc : charger les deux fichiers, puis **greffer** sur le cadre
/// les methodes d'infobulle de la souche. Chez Blizzard, `AddLine`,
/// `SetBagItem` et les autres sont du C sur l'objet infobulle ; ici elles
/// vivent sur la table-souche, et `CreateFrame` rend un cadre ordinaire qui ne
/// les connait pas.
pub fn init_infobulle(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;

    // La souche est mise de cote avant le chargement, qui va ecraser la
    // globale par le cadre.
    lua.load("Quest3D_SoucheInfobulle = _G.GameTooltip")
        .exec()
        .map_err(|e| e.to_string())?;

    // Le gabarit avant le cadre : un gabarit absent au moment du `CreateFrame`
    // est ignore sans bruit (TSK-578), et l'infobulle naitrait sans ses lignes.
    for fichier in [
        "Interface/FrameXML/GameTooltipTemplate.xml.lua",
        "Interface/FrameXML/GameTooltip.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en échec : {e}");
        }
    }

    lua.load(
        r#"
        do
            local souche = Quest3D_SoucheInfobulle
            local cadre = _G.GameTooltip
            if souche and cadre and cadre ~= souche then
                for _, nom in ipairs({
                    "SetOwner", "GetOwner", "IsOwned", "AddLine", "AddDoubleLine", "ClearLines",
                    "SetBagItem", "SetInventoryItem", "SetAction", "SetText",
                    "AppendText", "NumLines",
                }) do
                    if souche[nom] then cadre[nom] = souche[nom] end
                end
                -- TSK-636 : la liste ci-dessus s'ecrit a la main, donc elle
                -- oublie. `NumLines` y manquait, et le cadre reel -- celui qui
                -- s'affiche en jeu -- n'en avait pas, alors que la souche si.
                -- Second passage : tout ce que la souche sait faire et que le
                -- cadre ne sait pas. Ce que le cadre sait deja n'est pas
                -- touche : c'est le FrameXML qui fait foi.
                for nom, valeur in pairs(souche) do
                    if type(valeur) == "function" and cadre[nom] == nil then
                        cadre[nom] = valeur
                    end
                end
                cadre.lines = cadre.lines or {}
            end
            -- TSK-750 : les infobulles de comparaison du client sont des
            -- `GameTooltip` comme lui : elles ont besoin des memes methodes.
            for _, nom_cmp in ipairs({ "ShoppingTooltip1", "ShoppingTooltip2", "ShoppingTooltip3", "WorldMapTooltip" }) do
                local comp = _G[nom_cmp]
                if souche and comp and comp ~= souche then
                    for nom, valeur in pairs(souche) do
                        if type(valeur) == "function" and comp[nom] == nil then
                            comp[nom] = valeur
                        end
                    end
                    comp.lines = comp.lines or {}
                    -- Le gabarit des infobulles de comparaison n'a que quatre
                    -- lignes ; un objet en demande davantage (emplacement,
                    -- degats, vitesse, dps, armure, statistiques).
                    for i = 5, 8 do
                        local gauche = _G[nom_cmp .. "TextLeft" .. i]
                        local precedente = _G[nom_cmp .. "TextLeft" .. (i - 1)]
                        if not gauche and precedente and comp.CreateFontString then
                            gauche = comp:CreateFontString(nom_cmp .. "TextLeft" .. i, "ARTWORK", "GameTooltipText")
                            gauche:SetPoint("TOPLEFT", nom_cmp .. "TextLeft" .. (i - 1), "BOTTOMLEFT", 0, -2)
                            gauche:Hide()
                            local droite = comp:CreateFontString(nom_cmp .. "TextRight" .. i, "ARTWORK", "GameTooltipText")
                            droite:SetPoint("RIGHT", nom_cmp .. "TextLeft" .. i, "LEFT", 40, 0)
                            droite:Hide()
                        end
                    end
                end
            end
            -- TSK-1034 : `SetText`/`AddLine` precedent `Show` dans les OnEnter du
            -- FrameXML, et le report n'ecrit que dans un cadre affiche : le premier
            -- survol montrait un cadre vide, seul le second avait ses lignes. Le
            -- `Show` du vrai cadre (celui de la souche le faisait deja) reporte donc
            -- les lignes en attente.
            for _, nom_t in ipairs({ "GameTooltip", "ShoppingTooltip1", "ShoppingTooltip2", "ShoppingTooltip3", "WorldMapTooltip" }) do
                local t = _G[nom_t]
                if t and t ~= souche and t.Show and not t.Quest3D_ShowReporte then
                    local montrer = t.Show
                    t.Show = function(self, ...)
                        montrer(self, ...)
                        if self.lines and #self.lines > 0 and Quest3D_InfobulleRafraichir then
                            Quest3D_InfobulleRafraichir(self)
                        end
                    end
                    t.Quest3D_ShowReporte = true
                end
            end
        end

        -- Reporte les lignes rangees par `AddLine` dans les chaines de police
        -- du gabarit. Appele par la souche a chaque changement de lignes.
        function Quest3D_InfobulleRafraichir(cadre)
            if not cadre or not cadre.GetName or not cadre.SetWidth then return end
            local nom = cadre:GetName()
            if not nom then return end
            local lignes = cadre.lines or {}
            local largeur, compte = cadre.GetMinimumWidth and (cadre:GetMinimumWidth() - 20) or 0, 0
            local maximum = 320
            local hauteur = 0
            for i = 1, 30 do
                local fs = _G[nom .. "TextLeft" .. i]
                if not fs then break end
                local ligne = lignes[i]
                if ligne and cadre.isShown then
                    fs:SetText(ligne.text or "")
                    if ligne.wrap and fs.SetWidth then
                        fs:SetWidth(maximum)
                        if fs.SetWordWrap then fs:SetWordWrap(true) end
                    end
                    if fs.SetTextColor then
                        fs:SetTextColor(ligne.r or 1, ligne.g or 1, ligne.b or 1)
                    end
                    -- Sans hauteur, la ligne suivante, ancree sous celle-ci,
                    -- retombe exactement dessus : les huit lignes se
                    -- superposeraient en une seule.
                    if fs.SetHeight and fs.GetStringHeight then
                        fs:SetHeight(fs:GetStringHeight())
                    end
                    fs:Show()
                    compte = i
                    local lh = (ligne.wrap and fs.GetHeight) and fs:GetHeight() or 14
                    hauteur = hauteur + lh
                    if fs.GetStringWidth then
                        local l = fs:GetStringWidth()
                        if l > maximum then l = maximum end
                        if ligne.right_text and _G[nom .. "TextRight" .. i] then
                            local fr = _G[nom .. "TextRight" .. i]
                            fr:SetText(ligne.right_text)
                            l = l + 10 + (fr.GetStringWidth and fr:GetStringWidth() or 0)
                        end
                        if l > largeur then largeur = l end
                    end
                else
                    fs:SetText("")
                    fs:Hide()
                end

                local fsR = _G[nom .. "TextRight" .. i]
                if fsR then
                    if ligne and ligne.right_text and cadre.isShown then
                        fsR:SetText(ligne.right_text or "")
                        if fsR.SetTextColor then
                            fsR:SetTextColor(ligne.right_r or 1, ligne.right_g or 1, ligne.right_b or 1)
                        end
                        if fsR.SetHeight and fsR.GetStringHeight then
                            fsR:SetHeight(fsR:GetStringHeight())
                        end
                        fsR:Show()
                    else
                        fsR:SetText("")
                        fsR:Hide()
                    end
                end
            end
            -- Le gabarit pose la premiere ligne a 10 du bord et espace les
            -- suivantes de 2 : la taille du cadre se deduit des lignes, elle
            -- n'est ecrite nulle part.
            if compte > 0 then
                cadre:SetWidth(largeur + 20)
                cadre:SetHeight(hauteur + (compte - 1) * 2 + 20)
                -- TSK-1032 : le gabarit ancre la colonne droite a 40 du debut de la ligne
                -- (`RIGHT` sur `LEFT` de la colonne gauche) ; le client la repousse au bord
                -- droit une fois la largeur connue. Sans cela « Speed 2.90 » s'ecrivait sur
                -- « 3 - 5 Damage ». Meme ancre verticale que la colonne gauche.
                for i = 1, compte do
                    local fsL, fsR = _G[nom .. "TextLeft" .. i], _G[nom .. "TextRight" .. i]
                    if fsL and fsR and fsR.ClearAllPoints and lignes[i] and lignes[i].right_text then
                        fsR:ClearAllPoints()
                        fsR:SetPoint("RIGHT", fsL, "LEFT", largeur, 0)
                    end
                end
            end
        end
        "#,
    )
    .exec()
    .map_err(|e| e.to_string())?;

    Ok(())
}

pub fn init_double_clic_objet(lua: &Lua) -> Result<(), String> {
    lua.load(
        r#"
        function Quest3D_DoubleClicObjet(nom)
            if type(nom) ~= "string" then return false end
            local bouton = _G[nom]
            if not bouton or not bouton.GetID then return false end

            -- Case de sac : le bouton porte le numero de case, son cadre le
            -- numero de sac.
            if string.match(nom, "^ContainerFrame%d+Item%d+$") and bouton.GetParent then
                local cadre = bouton:GetParent()
                if cadre and cadre.GetID then
                    UseContainerItem(cadre:GetID(), bouton:GetID())
                    return true
                end
                return false
            end

            -- Emplacement de la fiche de personnage. Les quatre emplacements de
            -- sacs portent le meme genre de nom ; `UseInventoryItem` les ecarte
            -- elle-meme, ils ne sont pas des pieces d'equipement.
            if string.match(nom, "^Character.+Slot$") then
                UseInventoryItem(bouton:GetID())
                return true
            end

            return false
        end
    "#,
    )
    .set_name("Quest3D_DoubleClicObjet.lua")
    .exec()
    .map_err(|e| format!("Erreur d'installation du double-clic sur objet: {e:?}"))
}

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

        MainMenuBarBackpackButton = MainMenuBarBackpackButton or CreateFrame("CheckButton", "MainMenuBarBackpackButton", UIParent)
        function MainMenuBarBackpackButton:SetChecked(checked) self.checked = checked end

        -- TSK-807 : `UIParent_ManageFramePositions` (appelee par `ShowPetActionBar`) interroge le bouton
        -- d'alerte du tutoriel ; le tutoriel n'est pas porte, un cadre masque suffit.
        TutorialFrameAlertButton = TutorialFrameAlertButton or CreateFrame("Button", "TutorialFrameAlertButton", UIParent)
        TutorialFrameAlertButton:Hide()

        -- TSK-578 : la vraie `updateContainerFrameAnchors` demande à la banque
        -- sa bordure droite pour ne pas empiler les sacs par-dessus. Tant que
        -- la banque n'est pas portée, un cadre masqué suffit : `IsShown()` y
        -- répond faux et le calcul prend sa branche normale.
        BankFrame = BankFrame or CreateFrame("Frame", "BankFrame", UIParent)
        BankFrame:Hide()

        function IsOptionFrameOpen() return false end
        function CanOpenPanels() return true end
        function UnitIsDead(unit) return false end
        function NotWhileDeadError() end
        -- TSK-576 : ne pas écraser la vraie `UpdateMicroButtons` de
        -- MainMenuBarMicroButtons.lua quand elle a déjà été chargée. L'ordre
        -- d'initialisation entre sacs et barres d'action n'est pas garanti, et
        -- un bouchon inconditionnel rendait les micro-boutons inertes selon
        -- l'ordre — une panne dépendante du chemin, donc intermittente.
        UpdateMicroButtons = UpdateMicroButtons or function() end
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
        strtrim = function(s) return s:match("^%s*(.-)%s*$") end

        function UpdateBagButtonHighlight(id) end
        function SetClampedToScreen(frame, clamped) end
        function ResetCursor() end
        function GetCursorMoney() return 0 end
        function CursorHasMoney() return false end
        function GetPlayerTradeMoney() return 0 end
        function GetTargetTradeMoney() return 0 end
        function GetSendMailMoney() return 0 end
        function PickupPlayerMoney(amount) end
        function DropCursorMoney() end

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

        MoneyTypeInfo = MoneyTypeInfo or {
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

    charger_le_fichier_compile(lua, "Interface/FrameXML/MoneyFrame.lua", profile);
    charger_le_fichier_compile(lua, "Interface/FrameXML/ContainerFrame.lua", profile);

    // TSK-582 : les vingt-deux fonctions `ContainerFrame*` qui vivaient ici ont
    // ete supprimees. Elles doublaient celles de `ContainerFrame.lua` et etaient
    // mortes : `ContainerFrame.xml.lua`, charge plus bas, recharge son compagnon
    // `ContainerFrame.lua` et redefinissait donc les memes noms par-dessus.
    // Mesure : ouverture, fermeture et aller-retour d'objet se comportent a
    // l'identique sans elles (quest-manager/audits/TSK-582/run4, run5).

    // TSK-578 : les cadres eux-mêmes viennent maintenant du XML compilé, dans
    // l'ordre de ses dépendances — les gabarits d'abord, `ContainerFrame.xml.lua`
    // ensuite, qui recharge au passage son compagnon `ContainerFrame.lua`.
    for fichier in [
        "Interface/FrameXML/ItemButtonTemplate.xml.lua",
        // TSK-587 : `MoneyFrame.xml` ne déclare aucun `<Script file=...>` —
        // dans WoW, `MoneyFrame.lua` vient du `.toc`. Sans ce chargement
        // explicite, l'`OnLoad` du cadre d'argent du sac appelait un
        // `SmallMoneyFrame_OnLoad` inexistant et les trois pièces restaient
        // sans chiffre.
        "Interface/FrameXML/MoneyFrame.lua",
        "Interface/FrameXML/MoneyFrame.xml.lua",
        // TSK-590 : tout clic gauche sur une case se termine par
        // `StackSplitFrame:Hide()`, sans garde. Ce cadre manquant, le
        // gestionnaire s'interrompait juste après la prise, avant le
        // rafraîchissement du sac. C'est aussi le cadre du fractionnement par
        // Maj+clic, donc il est dû de toute façon.
        "Interface/FrameXML/StackSplitFrame.lua",
        "Interface/FrameXML/StackSplitFrame.xml.lua",
        "Interface/FrameXML/ContainerFrame.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en échec : {e}");
        }
    }

    init_double_clic_objet(lua)?;
    init_infobulle(engine, profile)?;

    Ok(())
}

/// Initialise l'environnement Lua pour le PlayerFrame (TSK-539 / DEC-030)
///
/// TSK-583 : un extrait manuscrit vivait ici. Il creait sept widgets et
/// redefinissait `PlayerFrame_OnLoad`, `_Update` et `_OnEvent` **apres** le
/// chargement de `PlayerFrame.lua`, qui n'avait donc aucun effet. Le pack vient
/// desormais de `PlayerFrame.xml.lua`, qui declare les quarante regions du
/// cadre et recharge au passage son compagnon `PlayerFrame.lua`.
pub fn init_player_frame_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;

    // Socle du FrameXML, avant tout le reste : `UnitPopup.lua` compose ses
    // libelles avec `format(OPT_OUT_LOOT_TITLE, ...)` et recevait nil (TSK-584).
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;

    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        "Interface/FrameXML/TextStatusBar.lua",
        // TSK-544 : `HealthBar_OnValueChanged`, que la barre de vie appelle
        // depuis que `SetValue` annonce `OnValueChanged` comme le client.
        "Interface/FrameXML/HealthBar.lua",
        "Interface/FrameXML/UnitFrame.lua",
        // `PlayerFrame_OnLoad` appelle `CombatFeedback_Initialize` des sa
        // troisieme ligne, pour le nombre de degats qui monte au-dessus du
        // portrait.
        "Interface/FrameXML/CombatFeedback.lua",
        // Les gabarits dont heritent `PlayerFrame` et ses enfants. Un gabarit
        // absent au moment du `CreateFrame` est ignore sans bruit (TSK-578),
        // donc ils passent tous avant le `.xml.lua` qui s'en sert.
        "Interface/FrameXML/SecureTemplates.xml.lua",
        "Interface/FrameXML/TextStatusBar.xml.lua",
        // Le fond des menus deroulants lit `TOOLTIP_DEFAULT_COLOR` et
        // `TOOLTIP_DEFAULT_BACKGROUND_COLOR`, definies ici (TSK-601).
        "Interface/FrameXML/GameTooltip.lua",
        // `UIDropDownMenuTemplates.xml` ne declare aucun `<Script file=...>` :
        // sans ce chargement explicite, `PlayerFrameDropDown` naitrait sans sa
        // logique, comme le cadre d'argent des sacs de TSK-587.
        "Interface/FrameXML/UIDropDownMenu.lua",
        "Interface/FrameXML/UIDropDownMenuTemplates.xml.lua",
        // Les cadres `DropDownList1/2` que `UIDropDownMenu_Initialize` attend :
        // sans eux, l'`OnLoad` de `PlayerFrameDropDown` s'arrete sur un
        // `dropDownList` nil.
        "Interface/FrameXML/UIDropDownMenu.xml.lua",
        // `UnitPopup.lua` porte le menu contextuel du portrait, que
        // `PlayerFrameDropDown_OnLoad` appelle. Il vient du `.toc` dans le
        // client, pas d'un `<Script file=...>`.
        "Interface/FrameXML/UnitPopup.lua",
        "Interface/FrameXML/VoiceChat.xml.lua",
        "Interface/FrameXML/ReadyCheck.xml.lua",
        "Interface/FrameXML/PlayerFrame.xml.lua",
        // `PlayerFrame_OnEvent` appelle `ComboFrame_Update` sur `PLAYER_ENTERING_WORLD` (diffuse depuis que les
        // addons sont charges) : sans ce fichier, le global est nil.
        "Interface/FrameXML/ComboFrame.lua",
        "Interface/FrameXML/ComboFrame.xml.lua",
        // Retour du 28/09 : barre de mana du druide en forme ; `CharacterFrame`
        // l'indexe a l'ouverture (`PlayerFrameAlternateManaBar`).
        "Interface/FrameXML/AlternatePowerBar.lua",
        "Interface/FrameXML/AlternatePowerBar.xml.lua",
        // `CharacterFrame` indexe aussi `PetFrameHealthBar` a l'ouverture.
        "Interface/FrameXML/PetFrame.lua",
        "Interface/FrameXML/PetFrame.xml.lua",
        // TSK-1092 : `PetFrame_OnShow` appelle `TotemFrame_Update` ; sans ce fichier, le cadre du
        // familier s'arretait en erreur a chaque apparition (campagne de nuit TSK-1071).
        "Interface/FrameXML/TotemFrame.lua",
        "Interface/FrameXML/TotemFrame.xml.lua",
        // TSK-1099 : `PlayerFrame_OnEvent` (PLAYER_REGEN_ENABLED) appelle `LowHealthFrame_StopFlashing`,
        // qui indexe `LowHealthFrame` : sans ce fichier, erreur a chaque sortie de combat.
        "Interface/FrameXML/CombatFeedback.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en échec : {e}");
        }
    }

    Ok(())
}

/// Initialise l'environnement Lua pour le TargetFrame (TSK-539 / DEC-030)
pub fn init_target_frame_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;

    // TSK-584 : le socle du FrameXML. `UnitPopup.lua` compose le libelle du
    // menu contextuel avec `format(OPT_OUT_LOOT_TITLE, ...)` : sans les chaines
    // globales, `format` recevait nil et l'`OnLoad` du cadre s'arretait la.
    // Socle, pas agrement : leur echec doit se voir.
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;

    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        "Interface/FrameXML/TextStatusBar.lua",
        // TSK-544 : `HealthBar_OnValueChanged`, que la barre de vie appelle
        // depuis que `SetValue` annonce `OnValueChanged` comme le client.
        "Interface/FrameXML/HealthBar.lua",
        "Interface/FrameXML/UnitFrame.lua",
        "Interface/FrameXML/CombatFeedback.lua",
        // Les gabarits dont herite `TargetFrame`, avant le `.xml.lua` qui s'en
        // sert : un gabarit absent au moment du `CreateFrame` est ignore sans
        // bruit (TSK-578).
        "Interface/FrameXML/SecureTemplates.xml.lua",
        "Interface/FrameXML/TextStatusBar.xml.lua",
        // `TargetSpellBarTemplate` herite de `CastingBarFrameTemplate`.
        "Interface/FrameXML/CastingBarFrame.xml.lua",
        // Le fond des menus deroulants lit `TOOLTIP_DEFAULT_COLOR` et
        // `TOOLTIP_DEFAULT_BACKGROUND_COLOR`, definies ici (TSK-601).
        "Interface/FrameXML/GameTooltip.lua",
        // Le menu contextuel du portrait, comme pour le PlayerFrame (TSK-583).
        "Interface/FrameXML/UIDropDownMenu.lua",
        "Interface/FrameXML/UIDropDownMenuTemplates.xml.lua",
        "Interface/FrameXML/UIDropDownMenu.xml.lua",
        "Interface/FrameXML/UnitPopup.lua",
        // `TargetFrame.xml.lua` declare le cadre et recharge au passage son
        // compagnon `TargetFrame.lua`.
        "Interface/FrameXML/TargetFrame.xml.lua",
    ] {
        charger_le_fichier_compile(lua, fichier, profile);
    }

    Ok(())
}

/// TSK-779 -- les cadres des membres du groupe. Memes prerequis que le
/// `TargetFrame` (barres, `UnitFrame`, menu contextuel du portrait), puis les
/// gabarits et le pack `PartyFrame.xml.lua`, qui recharge `PartyMemberFrame.lua`.
pub fn init_party_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        "Interface/FrameXML/TextStatusBar.lua",
        "Interface/FrameXML/HealthBar.lua",
        "Interface/FrameXML/UnitFrame.lua",
        "Interface/FrameXML/SecureTemplates.xml.lua",
        "Interface/FrameXML/TextStatusBar.xml.lua",
        "Interface/FrameXML/GameTooltip.lua",
        "Interface/FrameXML/UIDropDownMenu.lua",
        "Interface/FrameXML/UIDropDownMenuTemplates.xml.lua",
        "Interface/FrameXML/UIDropDownMenu.xml.lua",
        "Interface/FrameXML/UnitPopup.lua",
        "Interface/FrameXML/PartyFrameTemplates.xml.lua",
        "Interface/FrameXML/PartyFrame.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en échec : {e}");
        }
    }
    // TSK-1011 : le cadre du familier de groupe est construit par le gabarit pendant `CreateFrame`,
    // avant que le compilateur n'ait posé `SetID` sur son parent : son OnLoad lit alors l'identifiant 0
    // et ne trouve ni `Name` ni `Portrait`. Maintenant que les identifiants sont connus, on rejoue
    // l'initialisation du familier puis le dessin du cadre.
    let rejouer = "for i = 1, 4 do local m = _G['PartyMemberFrame'..i]; local p = _G['PartyMemberFrame'..i..'PetFrame'] \
        if m and p and not p.name then local h = p:GetScript('OnLoad'); if h then pcall(h, p) end; \
        if PartyMemberFrame_UpdateArt then pcall(PartyMemberFrame_UpdateArt, m) end end end";
    if let Err(e) = lua.load(rejouer).exec() {
        error!("[gui_host] TSK-1011 : réinitialisation des familiers de groupe en échec : {e}");
    }
    Ok(())
}

/// Nom anglais de la classe, comme `UnitClass` le rend.
pub(crate) fn nom_de_classe(id: u8) -> &'static str {
    match id {
        1 => "Warrior",
        2 => "Paladin",
        3 => "Hunter",
        4 => "Rogue",
        5 => "Priest",
        6 => "Death Knight",
        7 => "Shaman",
        8 => "Mage",
        9 => "Warlock",
        11 => "Druid",
        _ => "Warrior",
    }
}

/// TSK-779 -- tient les unites `party1..4` a jour : points de vie, niveau et
/// nom viennent de l'entite distante quand elle est a portee ; sinon l'unite
/// garde ce que `SMSG_GROUP_LIST` a donne. Un changement tire `UNIT_HEALTH`
/// pour que `PartyMemberFrame` redessine sa barre.
pub fn sync_lua_groupe_system(
    remote_query: Query<(&crate::net_entities::RemoteEntity, Option<&crate::net_entities::NameplateStats>)>,
    name_cache: Res<crate::net_entities::NameCache>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    world_conn: Option<Res<crate::net_movement::WorldConnection>>,
    mut interroges: Local<HashSet<u64>>,
) {
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    // La liste du groupe arrive a la connexion, avant que la famille soit
    // montee : les cadres n'ont jamais vu `PARTY_MEMBERS_CHANGED`. On rejoue
    // l'annonce des que `PartyMemberFrame1` existe et que la composition
    // annoncee differe de la composition courante.
    let composition: String = engine.state.read().groupe.iter().map(|u| format!("{},", u.guid)).collect();
    let globals = engine.lua.globals();
    let annoncee = globals.get::<Option<String>>("__groupe_annonce").ok().flatten().unwrap_or_default();
    if annoncee != composition && globals.get::<Option<LuaTable>>("PartyMemberFrame1").ok().flatten().is_some() {
        if let Err(e) = globals.set("__groupe_annonce", composition.as_str()) {
            journaliser_erreur_lua("sync_lua_groupe_system / __groupe_annonce", &e);
        }
        declencher_evenement_lua(&engine, "sync_lua_groupe_system", "PARTY_MEMBERS_CHANGED", &[]);
        declencher_evenement_lua(&engine, "sync_lua_groupe_system", "PARTY_LEADER_CHANGED", &[]);
        declencher_evenement_lua(&engine, "sync_lua_groupe_system", "RAID_ROSTER_UPDATE", &[]);
    }
    let mut a_tirer: Vec<String> = Vec::new();
    {
        let mut st = engine.state.write();
        if st.groupe.is_empty() {
            return;
        }
        for (i, membre) in st.groupe.iter_mut().enumerate() {
            // La classe vient de la requete de nom ; elle est demandee une fois.
            match name_cache.classes_joueurs.get(&membre.guid) {
                Some(&classe) if membre.class_id != classe => {
                    membre.class_id = classe;
                    membre.class_name = nom_de_classe(classe).to_string();
                    a_tirer.push(format!("portrait:party{}", i + 1));
                }
                None if interroges.insert(membre.guid) => {
                    if let Some(conn) = world_conn.as_ref() {
                        conn.send(quest3d_net::world::WorldCommand::QueryPlayerName(membre.guid));
                    }
                }
                _ => {}
            }
            let vue = unite_distante(membre.guid, &remote_query, &name_cache);
            let a_portee = remote_query.iter().any(|(r, _)| r.guid == membre.guid);
            if !a_portee {
                continue;
            }
            if membre.health != vue.health || membre.max_health != vue.max_health || membre.level != vue.level {
                membre.health = vue.health;
                membre.max_health = vue.max_health;
                membre.level = vue.level;
                a_tirer.push(format!("party{}", i + 1));
            }
        }
    }
    for unite in a_tirer {
        if let Some(u) = unite.strip_prefix("portrait:") {
            declencher_evenement_lua(&engine, "sync_lua_groupe_system", "UNIT_PORTRAIT_UPDATE", &[u]);
            continue;
        }
        declencher_evenement_lua(&engine, "sync_lua_groupe_system", "UNIT_HEALTH", &[unite.as_str()]);
        declencher_evenement_lua(&engine, "sync_lua_groupe_system", "UNIT_MAXHEALTH", &[unite.as_str()]);
        declencher_evenement_lua(&engine, "sync_lua_groupe_system", "UNIT_LEVEL", &[unite.as_str()]);
    }
}

/// Initialise l'environnement Lua pour le CastingBarFrame (TSK-539 / DEC-030)
pub fn init_casting_bar_frame_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;

    // TSK-585 : un extrait manuscrit vivait ici. Il creait six widgets et
    // redefinissait `CastingBarFrame_OnLoad` et `_OnEvent` apres le chargement
    // de `CastingBarFrame.lua`, qui n'avait donc aucun effet. Le pack vient
    // desormais de `CastingBarFrame.xml.lua`, qui declare le gabarit, ses
    // regions et l'instance ancree sous le personnage.
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;

    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        // `CastingBarFrameTemplate` herite de `TextStatusBar`.
        "Interface/FrameXML/TextStatusBar.lua",
        "Interface/FrameXML/TextStatusBar.xml.lua",
        // `CastingBarFrame.xml.lua` recharge au passage son compagnon
        // `CastingBarFrame.lua`.
        "Interface/FrameXML/CastingBarFrame.xml.lua",
        // TSK-679 : jauges de souffle et de fatigue (`MirrorTimer1..3`) ; correctif `MirrorTimer.lua`.
        "Interface/FrameXML/MirrorTimer.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en échec : {e}");
        }
    }

    Ok(())
}

/// Initialise l'environnement Lua pour les Barres d'action et les Cooldowns (TSK-540 / DEC-030)
pub fn init_action_bars_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;

    // Les deux socles du FrameXML, à charger avant tout le reste : `Constants.lua`
    // définit `BACKPACK_CONTAINER`, `NUM_BAG_SLOTS`, `KEYRING_CONTAINER`… et
    // `GlobalStrings.lua` les 9000 chaînes localisées (`EQUIP_CONTAINER`,
    // `NORMAL_FONT_COLOR_CODE`…). Sans eux, `MainMenuBarBackpackButton_OnEvent`
    // comparait nil à un nombre à chaque `BAG_UPDATE`, et l'infobulle d'un
    // emplacement de sac passait nil à `SetText`.
    // Ces deux-là sont un socle, pas un agrément : leur échec doit se voir.
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    charger_le_fichier_compile(lua, "Interface/FrameXML/Fonts.lua", profile);
    charger_le_fichier_compile(lua, "Interface/FrameXML/Fonts.xml.lua", profile);
    charger_le_fichier_compile(lua, "Interface/FrameXML/FontStyles.lua", profile);
    charger_le_fichier_compile(lua, "Interface/FrameXML/FontStyles.xml.lua", profile);
    charger_le_fichier_compile(lua, "Interface/FrameXML/BasicControls.lua", profile);
    charger_le_fichier_compile(lua, "Interface/FrameXML/ActionButtonTemplate.lua", profile);
    // TSK-577 : `ActionBarFrame.lua` pose un `OnEnter` qui appelle
    // `ActionButton_SetTooltip`, défini ici. Sans ce chargement, tout survol d'un
    // bouton d'action levait « attempt to call global 'ActionButton_SetTooltip' ».
    // Il doit précéder `ActionBarFrame.lua`, qui s'en sert.
    charger_le_fichier_compile(lua, "Interface/FrameXML/ActionButton.lua", profile);
    // TSK-586 : surtout pas `ActionBarFrame.lua`. Dans ce profil compilé, ce nom
    // porte la compilation d'`ActionBarFrame.xml`, pas un `.lua` compagnon : il
    // bâtissait `ActionButton1..12` ici, avant les gabarits sécurisés, et les
    // douze `OnLoad` s'interrompaient sur `SecureButton_GetEffectiveButton`.
    // Les boutons naissent désormais dans l'ordre, plus bas.
    charger_le_fichier_compile(lua, "Interface/FrameXML/MainMenuBar.lua", profile);
    // Dépendances des `OnLoad` de la barre, mesurées une à une :
    // `MainMenuExpBar` appelle `TextStatusBar_Initialize`, la pièce du marchand
    // `SmallMoneyFrame_OnLoad`, et `MerchantFrame` `PanelTemplates_SetNumTabs`.
    charger_le_fichier_compile(lua, "Interface/FrameXML/TextStatusBar.lua", profile);
    charger_le_fichier_compile(lua, "Interface/FrameXML/MoneyFrame.lua", profile);
    charger_le_fichier_compile(lua, "Interface/FrameXML/UIPanelTemplates.lua", profile);
    // TSK-586 : `MainMenuBar` eleve le niveau de son cadre d'art dans son
    // `OnLoad` (`RaiseFrameLevel`), fonction de la racine de l'interface. Ce
    // fichier se charge proprement une fois `GetItemQualityColor` disponible ;
    // il apporte aussi `UIParent_ManageFramePositions`, que la barre d'XP et
    // le cadre de niveau maximal posent en `OnShow`.
    charger_le_fichier_compile(lua, "Interface/FrameXML/UIParent.lua", profile);
    charger_le_fichier_compile(lua, "Interface/FrameXML/Cooldown.lua", profile);
    // TSK-578 : `BagSlotButton_UpdateChecked`, qui clôt tout clic et tout dépôt
    // sur un emplacement de sac, balaie `NUM_CONTAINER_FRAMES` cadres — constante
    // qui vit ici.
    //
    // Le seul `.lua`, surtout pas le XML : celui-ci crée ses propres
    // `ContainerFrame1..13`, que `init_container_frame_lua` réutilise ensuite par
    // `_G[...] or CreateFrame(...)` au lieu de bâtir les siens. Les sacs ne
    // s'ouvraient alors plus du tout.
    charger_le_fichier_compile(lua, "Interface/FrameXML/ContainerFrame.lua", profile);
    // TSK-578 : les `OnLoad` des emplacements de sacs appellent
    // `PaperDollItemSlotButton_OnLoad`, et `KeyRingButton` lit `KEYRING_CONTAINER`.
    // Les deux vivent hors de la barre d'action, d'où leur absence jusqu'ici.
    charger_le_fichier_compile(lua, "Interface/FrameXML/PaperDollFrame.lua", profile);
    // `PaperDollItemSlotButton_Update` termine par deux appels inconditionnels à
    // `MerchantFrame_*`. Dans le client d'origine tout le FrameXML est chargé ;
    // ici on n'en charge que des fragments, d'où ce voisinage inattendu.
    //
    // C'est le XML qu'on charge, pas le seul `.lua` : `MerchantFrame_UpdateGuildBankRepair`
    // appelle `MerchantGuildBankRepairButton:Disable()` sans garde, donc le bouton
    // doit exister. Le XML crée ses 28 cadres déjà masqués (`MerchantFrame:Hide()`),
    // et charge lui-même `MerchantFrame.lua` via `__WOW_LOAD_FILE__`.
    //
    // `CharacterFrameTemplates.xml` d'abord : les deux onglets du marchand en
    // heritent (`MerchantFrame.xml.lua:520`), et c'est lui qui leur donne leurs
    // textures `$parentLeft/Middle/Right`. Un gabarit absent au `CreateFrame`
    // est ignore sans bruit (TSK-578) : les onglets naissaient nus, et
    // `MerchantFrame_OnLoad` s'arretait dans `PanelTemplates_SelectTab` sur
    // `_G[name.."Left"]:Hide()` (`UIPanelTemplates.lua:128`).
    charger_le_fichier_compile(
        lua,
        "Interface/FrameXML/CharacterFrameTemplates.xml.lua",
        profile,
    );
    charger_le_fichier_compile(lua, "Interface/FrameXML/MerchantFrame.xml.lua", profile);

    // `PVPMicroButton_SetPushed` ne vit pas dans `MainMenuBarMicroButtons.lua`
    // comme ses voisins, mais dans `PVPFrame.lua` : sans lui, tout clic sur le
    // micro-bouton JcJ échouait.
    charger_le_fichier_compile(lua, "Interface/FrameXML/PVPFrame.lua", profile);
    lua.load(
        r#"
        -- TSK-578 : `PaperDollItemSlotButton_Update` interroge ce cadre en fin de
        -- parcours. Il vit dans `PaperDollFrame.xml`, que l'écran de personnage
        -- chargera le moment venu ; d'ici là un cadre masqué suffit, et évite
        -- d'interrompre la mise à jour des emplacements de sacs.
        GearManagerDialog = GearManagerDialog
            or CreateFrame("Frame", "GearManagerDialog", UIParent)
        GearManagerDialog:Hide()

        -- TSK-645 : `UpdateMicroButtons` demande a chaque panneau s'il est
        -- ouvert, sans garde, pour enfoncer le micro-bouton correspondant. Le
        -- client d'origine les a tous ; Quest3D n'en monte qu'une partie, et le
        -- premier absent interrompait toute mise a jour des micro-boutons —
        -- donc l'ouverture de l'ecran des talents, qui la declenche. Un cadre
        -- masque repond « non » jusqu'a ce que sa famille le remplace.
        for _, nom in ipairs({
            "CharacterFrame", "SpellBookFrame", "QuestLogFrame", "GameMenuFrame",
            "InterfaceOptionsFrame", "PVPParentFrame", "FriendsFrame",
            "LFDParentFrame", "AchievementFrame", "HelpFrame",
            -- TSK-616 : `ToggleGameMenu` (Echap) demande si le menu des totems
            -- du chaman est ouvert ; la barre de totems n'est pas montee.
            "MultiCastFlyoutFrame",
            -- `GetMaxUIPanelsWidth` (ouverture et fermeture de tout panneau)
            -- evite la minicarte ; elle est native tant que TSK-541 n'est pas
            -- fait. Masquee, elle ne compte pas.
            "Minimap", "MinimapCluster",
            -- TSK-660 : `TicketStatusFrame` decale les auras consolidees sous
            -- lui ; les auras sont natives tant que TSK-572 n'est pas fait.
            "ConsolidatedBuffs",
            -- Retour du 28/09 : `UIParentManageFramePositions` interroge les
            -- barres d'action secondaires, non montees (masquees par defaut).
            "MultiBarBottomLeft", "MultiBarBottomRight", "MultiBarRight", "MultiBarLeft",
            -- TSK-1067 : la barre de reputation suivie vient de `ReputationFrame.xml` (fiche de
            -- personnage) ; `UIParent_ManageFramePositions` l'interroge des que la barre des formes
            -- s'affiche.
            "ReputationWatchBar", "TutorialFrameAlertButton", "VehicleMenuBar", "MultiCastActionBarFrame",
            -- et, en fin de parcours, le suivi des quetes (famille Quest).
            "WatchFrame",
        }) do
            if not _G[nom] then
                local cadre = CreateFrame("Frame", nom, UIParent)
                cadre:Hide()
                -- TSK-656 : le vrai cadre, quand sa famille le cree, reprend
                -- les enfants rattaches entre-temps a ce bouche-trou.
                cadre.__bouche_trou = true
                _G[nom] = cadre
            end
        end

        -- TSK-1067 : la barre des totems du chaman (`MultiCastActionBarFrame.lua`) n'est pas
        -- montee ; `UIParentManageFramePositions` la cache ou la montre a chaque repositionnement.
        HideMultiCastActionBar = HideMultiCastActionBar or function() end
        ShowMultiCastActionBar = ShowMultiCastActionBar or function() end
        -- TSK-1092 : `PetActionBarFrame_IsAboveShapeshift` l'interroge a chaque repositionnement ;
        -- absente, `UIParentManageFramePositions` s'arretait en erreur (barre non montee : aucune case).
        HasMultiCastActionBar = HasMultiCastActionBar or function() return false end

        -- TSK-645 : Quest3D n'a pas de hauts faits. `UpdateMicroButtons` les
        -- interroge quand meme pour savoir s'il peut activer leur bouton :
        -- repondre « non » est la verite du moment, et n'interrompt rien.
        CanShowAchievementUI = CanShowAchievementUI or function() return false end
        HasCompletedAnyAchievement = HasCompletedAnyAchievement or function() return false end
    "#,
    )
        .set_name("ActionBars_Constants.lua")
        .exec()
        .map_err(|e| format!("Erreur constantes barres d'action : {e:?}"))?;

    // TSK-586 : la barre principale, son cadre d'art et les douze boutons
    // d'action etaient bati a la main ici, avec deux fonctions qui masquaient
    // `ActionButton.lua`. Tout cela vit dans le vrai FrameXML.
    init_main_menu_bar_art_children(lua, profile)?;

    Ok(())
}

/// TSK-576 : micro-boutons et emplacements de sacs, chargés depuis le FrameXML
/// d'origine plutôt que réécrits à la main.
///
/// TSK-586 : `MainMenuBarArtFrame` était créé ici à la main, faute de barre
/// principale chargée depuis sa source. `MainMenuBar.xml` le crée lui-même, avec
/// son habillage et ses ancres d'origine ; il ouvre donc désormais la liste.
fn init_main_menu_bar_art_children(lua: &Lua, profile: &str) -> Result<(), String> {
    // Contrairement aux `charger_le_fichier_compile(..)` qui précèdent, les
    // erreurs remontent ici. L'absence silencieuse de ces fichiers est
    // précisément ce qui a laissé la barre amputée sans que rien ne le signale.
    for file in [
        // La barre elle-même, son cadre d'art, les quatre pans d'habillage nain et
        // les deux embouts. Doit précéder tout le reste : les fichiers suivants
        // ancrent leurs boutons sur `MainMenuBarArtFrame`.
        "Interface/FrameXML/MainMenuBar.xml.lua",
        // TSK-578 : les boutons de sacs héritent de `ItemButtonTemplate`, qui crée
        // leur icône. Si le template n'est pas encore enregistré, `CreateFrame`
        // l'ignore sans bruit et le bouton naît sans texture ni enfants.
        "Interface/FrameXML/ItemButtonTemplate.xml.lua",
        // `ActionBarButtonTemplate` hérite de `SecureActionButtonTemplate`, qui
        // vit dans les gabarits sécurisés : sans eux le bouton naît sans ses
        // attributs, donc sans action.
        // TSK-1069 : `SecureButton_GetEffectiveButton` (`OnLoad` des boutons bonus) vit dans le `.lua`.
        "Interface/FrameXML/SecureTemplates.lua",
        "Interface/FrameXML/SecureTemplates.xml.lua",
        "Interface/FrameXML/ActionButtonTemplate.xml.lua",
        // Les douze `ActionButton1..12` et leur gabarit.
        "Interface/FrameXML/ActionBarFrame.xml.lua",
        // TSK-795 : les quatre barres supplementaires et `MultiActionBar_Update`,
        // jusqu'ici remplaces par des cadres vides.
        "Interface/FrameXML/MultiActionBars.xml.lua",
        // TSK-807 : la barre du familier, fille de `MainMenuBar` ; `AutoCastShineTemplate` vit dans `UIPanelTemplates`.
        "Interface/FrameXML/UIPanelTemplates.xml.lua",
        "Interface/FrameXML/PetActionBarFrame.lua",
        "Interface/FrameXML/PetActionBarFrame.xml.lua",
        // TSK-1067 / TSK-1069 : barre bonus (page de la forme : chat, ours, postures) et barre des
        // formes (`ShapeshiftBarFrame`), filles de `MainMenuBar` ; jamais chargees jusqu'ici.
        // Apres la barre du familier : `PossessBar_Update` appelle `ShowPetActionBar`.
        "Interface/FrameXML/BonusActionBarFrame.lua",
        "Interface/FrameXML/BonusActionBarFrame.xml.lua",
        // L'indicateur d'usure, que `UIParentManageFramePositions` place sous la minicarte.
        "Interface/FrameXML/DurabilityFrame.lua",
        "Interface/FrameXML/DurabilityFrame.xml.lua",
        "Interface/FrameXML/MainMenuBarMicroButtons.xml.lua",
        "Interface/FrameXML/MainMenuBarBagButtons.xml.lua",
    ] {
        load_compiled_file(lua, file, profile)?;
    }

    // TSK-705 : Les 12 boutons d'action de la barre principale doivent avoir
    // `showgrid = 1` et être affichés (`Show()`) pour être interactifs et
    // receveurs de glisser-déposer (`OnReceiveDrag`) même lorsqu'ils sont vides.
    let showgrid_script = r#"
        for i = 1, 12 do
            local btn = _G["ActionButton"..i]
            if btn then
                btn:SetAttribute("showgrid", 1)
                btn:Show()
            end
        end
    "#;
    executer_lua!(lua, showgrid_script);

    Ok(())
}

/// Initialise le menu de jeu principal GameMenuFrame (TSK-552)
pub fn init_game_menu_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    // Les libelles (`MAIN_MENU`, `OPTIONS`...) sont lus a la creation des
    // cadres : sans les chaines, le titre restait « MAIN_MENU » et les boutons
    // vides, selon qu'une autre famille les avait chargees avant ou non.
    register_wow_file_loader(lua, profile)?;
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    charger_le_fichier_compile(lua, "Interface/FrameXML/Fonts.lua", profile);
    charger_le_fichier_compile(lua, "Interface/FrameXML/Fonts.xml.lua", profile);
    charger_le_fichier_compile(lua, "Interface/FrameXML/FontStyles.lua", profile);
    charger_le_fichier_compile(lua, "Interface/FrameXML/FontStyles.xml.lua", profile);
    charger_le_fichier_compile(lua, "Interface/FrameXML/BasicControls.lua", profile);
    charger_le_fichier_compile(lua, "Interface/FrameXML/UIPanelTemplates.lua", profile);
    // `GameMenuFrame.xml` n'a pas de compagnon `.lua` dans le client : le
    // `GameMenuFrame.lua` du dossier compile est une ancienne compilation du
    // XML (sans les chaines), qui recreait le menu par-dessus -- titre
    // « MAIN_MENU », boutons vides.
    load_compiled_file(lua, "Interface/FrameXML/GameMenuFrame.xml.lua", profile)?;

    let script = r#"
        local _G = _G or getfenv(0)
        local GameMenuFrame = _G["GameMenuFrame"]
        if GameMenuFrame then
            GameMenuFrame:Hide()
        end
    "#;
    lua.load(script)
        .set_name("GameMenu_Logic.lua")
        .exec()
        .map_err(|e| format!("Erreur exécution GameMenu: {:?}", e))?;

    Ok(())
}

/// Initialise l'ecran de personnage : fiche, equipement, competences et
/// reputation (TSK-542).
///
/// L'ordre suit les dependances mesurees une a une par le test
/// `l_ecran_de_personnage_se_monte_depuis_le_framexml`, pas la lecture des
/// `<Include>` : ce profil compile ne porte pas toujours le compagnon attendu
/// sous le nom attendu.
pub fn init_character_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    // Sans ce hook, chaque `.xml.lua` saute silencieusement le chargement de son
    // `.lua` compagnon.
    register_wow_file_loader(lua, profile)?;
    // Socle commun, comme pour les autres familles : les constantes
    // (`NUM_BAG_SLOTS`, `INVSLOT_*`) et les chaines localisees dont la fiche se
    // sert a chaque ligne de statistique. Leur echec doit se voir.
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    lua.load("SlashCmdList = SlashCmdList or {}").exec().map_err(|e| e.to_string())?;

    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        // Mesure : `TOOLTIP_DEFAULT_COLOR` est declaree dans `GameTooltip.lua`,
        // pas dans `Constants.lua` ; sans elle l'`OnLoad` de chaque
        // `$parentMenuBackdrop` s'interrompt.
        "Interface/FrameXML/GameTooltip.lua",
        // Gabarits et onglets : `CharacterFrame` est un `UIPanel` a onglets,
        // dont l'`OnLoad` appelle `PanelTemplates_SetNumTabs`.
        "Interface/FrameXML/UIPanelTemplates.lua",
        "Interface/FrameXML/UIPanelTemplates.xml.lua",
        "Interface/FrameXML/UIDropDownMenu.lua",
        "Interface/FrameXML/UIDropDownMenuTemplates.xml.lua",
        "Interface/FrameXML/UIDropDownMenu.xml.lua",
        // `UIParent.lua` apporte `UIParent_ManageFramePositions`, `ShowUIPanel`
        // et `GetItemQualityColor`, que la fiche appelle des son ouverture.
        "Interface/FrameXML/UIParent.lua",
        // TSK-542 : et son XML, qui n'etait charge nulle part. `UIParent` y
        // porte `TOP_OFFSET`, `LEFT_OFFSET` et `CENTER_OFFSET` ;
        // `UpdateUIPanelPositions` les lit des la premiere ouverture de
        // panneau, et s'arretait sur leur absence — le micro-bouton du
        // personnage ne pouvait donc rien ouvrir.
        "Interface/FrameXML/UIParent.xml.lua",
        "Interface/FrameXML/ItemButtonTemplate.lua",
        "Interface/FrameXML/ItemButtonTemplate.xml.lua",
        "Interface/FrameXML/MoneyFrame.lua",
        "Interface/FrameXML/MoneyFrame.xml.lua",
        // Mesure : l'`OnLoad` de `CharacterFrame` appelle
        // `SetTextStatusBarTextPrefix`, qui vit ici.
        "Interface/FrameXML/TextStatusBar.lua",
        // Mesure : le selecteur de titres (`PlayerTitlePickerScrollFrame`) est
        // une liste a recyclage, dont l'`OnLoad` appelle `HybridScrollFrame_OnLoad`.
        "Interface/FrameXML/HybridScrollFrame.lua",
        "Interface/FrameXML/HybridScrollFrame.xml.lua",
        // Les onglets lateraux de la fiche (`CharacterFrameTab*`) et le gabarit
        // de sa bordure vivent la.
        "Interface/FrameXML/CharacterFrameTemplates.lua",
        "Interface/FrameXML/CharacterFrameTemplates.xml.lua",
        "Interface/FrameXML/PaperDollFrame.lua",
        "Interface/FrameXML/ReputationFrame.lua",
        "Interface/FrameXML/SkillFrame.lua",
        // Mesure : `CharacterFrame_ShowSubFrame` montre l'onglet demande et
        // cache les quatre autres d'un seul parcours de
        // `CHARACTERFRAME_SUBFRAMES`. Les deux derniers manquaient, et
        // l'ouverture s'arretait sur le premier absent.
        "Interface/FrameXML/PetPaperDollFrame.lua",
        "Interface/FrameXML/CharacterFrame.lua",
        // Les XML en dernier : ils batissent les cadres, et leurs `OnLoad`
        // appellent les fonctions chargees ci-dessus.
        "Interface/FrameXML/CharacterFrame.xml.lua",
        "Interface/FrameXML/PaperDollFrame.xml.lua",
        "Interface/FrameXML/PetPaperDollFrame.xml.lua",
        // Retour du 28/09 : `PaperDollFrame_SetLevel` ecrit aussi le niveau
        // de l'onglet d'honneur (`HonorLevelText`).
        "Interface/FrameXML/HonorFrame.lua",
        "Interface/FrameXML/HonorFrame.xml.lua",
        "Interface/FrameXML/ReputationFrame.xml.lua",
        "Interface/FrameXML/SkillFrame.xml.lua",
        // L'onglet « Monnaies » est un module chargeable a la demande chez
        // Blizzard ; ici il est monte avec la famille, faute de mecanisme de
        // chargement differe cote hote.
        "Interface/AddOns/Blizzard_TokenUI/Blizzard_TokenUI.lua",
        "Interface/AddOns/Blizzard_TokenUI/Blizzard_TokenUI.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    init_double_clic_objet(lua)?;
    init_infobulle(engine, profile)?;

    // TSK-629 : Initialiser les libellés et le dimensionnement des 5 onglets
    lua.load(
        r#"
        if CharacterFrameTab1 then
            CharacterFrameTab1:SetText(CHARACTER_INFO or "Personnage")
            PanelTemplates_TabResize(CharacterFrameTab1, 0)
        end
        if CharacterFrameTab2 then
            CharacterFrameTab2:SetText(PETS or "Familier")
            PanelTemplates_TabResize(CharacterFrameTab2, 0)
        end
        if CharacterFrameTab3 then
            CharacterFrameTab3:SetText(REPUTATION or "Réputation")
            PanelTemplates_TabResize(CharacterFrameTab3, 0)
        end
        if CharacterFrameTab4 then
            CharacterFrameTab4:SetText(SKILLS or "Compétences")
            PanelTemplates_TabResize(CharacterFrameTab4, 0)
        end
        if CharacterFrameTab5 then
            CharacterFrameTab5:SetText(CURRENCY or "Monnaies")
            CharacterFrameTab5:Show()
            PanelTemplates_TabResize(CharacterFrameTab5, 0)
        end
        if CharacterFrame then
            PanelTemplates_SetNumTabs(CharacterFrame, 5)
            PanelTemplates_SetTab(CharacterFrame, 1)
        end
    "#,
    )
    .exec()
    .map_err(|e| e.to_string())?;

    Ok(())
}

/// Initialise l'ecran des talents `PlayerTalentFrame` (TSK-645).
///
/// Chez Blizzard, `Blizzard_TalentUI` est un module charge a la demande par le
/// micro-bouton ; ici il est monte avec sa famille, faute de chargement
/// differe cote hote. Ses dependances viennent de `FrameXML` : les gabarits de
/// bouton de talent (`TalentFrameTemplates`) et la logique commune aux arbres
/// du joueur, du familier et de l'inspection (`TalentFrameBase`).
/// TSK-658 : la fenetre sociale (`FriendsFrame`). Ses donnees viennent de
/// `social::sync_social_system` ; la guilde et Battle.net y restent vides.
pub fn init_social_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    register_wow_file_loader(lua, profile)?;
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    lua.load("SlashCmdList = SlashCmdList or {}").exec().map_err(|e| e.to_string())?;
    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        "Interface/FrameXML/GameTooltip.lua",
        "Interface/FrameXML/UIPanelTemplates.lua",
        "Interface/FrameXML/UIPanelTemplates.xml.lua",
        "Interface/FrameXML/UIDropDownMenu.lua",
        "Interface/FrameXML/UIDropDownMenuTemplates.xml.lua",
        "Interface/FrameXML/UIDropDownMenu.xml.lua",
        "Interface/FrameXML/UIParent.lua",
        "Interface/FrameXML/UIParent.xml.lua",
        "Interface/FrameXML/Cooldown.lua",
        "Interface/FrameXML/Cooldown.xml.lua",
        "Interface/FrameXML/ActionButtonTemplate.lua",
        "Interface/FrameXML/ActionButtonTemplate.xml.lua",
        "Interface/FrameXML/AutoComplete.lua",
        "Interface/FrameXML/AutoComplete.xml.lua",
        // Avant `StaticPopup`, dont les cadres d'argent l'appellent a l'`OnLoad`.
        "Interface/FrameXML/MoneyFrame.lua",
        "Interface/FrameXML/MoneyFrame.xml.lua",
        "Interface/FrameXML/StaticPopup.lua",
        "Interface/FrameXML/StaticPopup.xml.lua",
        // Les onglets heritent de `CharacterFrameTabButtonTemplate` ; sans lui
        // ils naissent sans leurs textures et `FriendsFrame_OnLoad` s'arrete
        // sur `PanelTemplates_SelectTab`.
        "Interface/FrameXML/CharacterFrameTemplates.lua",
        "Interface/FrameXML/CharacterFrameTemplates.xml.lua",
        "Interface/FrameXML/UnitPopup.lua",
        // TSK-1185 : `FriendsFrame_OnEvent` appelle `SynchronizeBNetStatus` (BNet.lua) a chaque
        // PLAYER_FLAGS_CHANGED (absent, inactif) ; le fichier ne pose que des tables et des fonctions.
        "Interface/FrameXML/BNet.lua",
        "Interface/FrameXML/FriendsFrame.lua",
        "Interface/FrameXML/FriendsFrame.xml.lua",
        // `FriendsFrame_ShowSubFrame` montre l'un et cache les six autres de
        // `FRIENDSFRAME_SUBFRAMES`, dont les canaux et le raid : un seul absent
        // interrompait la boucle, et la liste d'amis n'etait jamais affichee.
        "Interface/FrameXML/HybridScrollFrame.lua",
        "Interface/FrameXML/HybridScrollFrame.xml.lua",
        "Interface/FrameXML/ChannelFrame.lua",
        "Interface/FrameXML/ChannelFrame.xml.lua",
        "Interface/FrameXML/RaidFrame.lua",
        "Interface/FrameXML/RaidFrame.xml.lua",
        // Les groupes et les boutons de membres de l'onglet Raid vivent dans
        // ce module, que `RaidFrame_LoadUI` demande a `LoadAddOn` (sans effet
        // ici) : sans lui l'onglet n'avait que « Raid Info ». Le `.xml.lua`
        // charge lui-meme `Blizzard_RaidUI.lua`.
        "Interface/AddOns/Blizzard_RaidUI/Localization.lua",
        "Interface/AddOns/Blizzard_RaidUI/Blizzard_RaidUI.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    // Le compilateur XML a perdu `parent="RaidFrame"` des groupes et des
    // boutons de classe/groupe de `Blizzard_RaidUI` : nes sans parent, ils
    // s'ancraient a l'ecran (« Group 1 » en haut a gauche) et restaient
    // invisibles dans l'onglet. On les rattache apres chargement.
    lua.load(
        r#"
        if RaidFrame and RaidGroup1 then
            for i = 1, 8 do local g = _G["RaidGroup"..i]; if g then g:SetParent(RaidFrame) end end
            for i = 1, 40 do local b = _G["RaidGroupButton"..i]; if b then b:SetParent(RaidFrame) end end
            for i = 1, 11 do local b = _G["RaidClassButton"..i]; if b then b:SetParent(RaidFrame) end end
            RaidGroup1:ClearAllPoints()
            RaidGroup1:SetPoint("TOPLEFT", RaidFrame, "TOPLEFT", 16, -70)
        end
    "#,
    )
    .set_name("RaidUI_parents.lua")
    .exec()
    .map_err(|e| format!("Erreur rattachement du module de raid : {e:?}"))?;
    init_infobulle(engine, profile)?;
    Ok(())
}

/// TSK-444 : le grimoire du FrameXML (`SpellBookFrame`). Ses donnees viennent
/// de `grimoire::sync_lua_grimoire_system` (onglets, rangs, passifs) ; ce qui
/// suit ne charge que les fichiers, dans l'ordre de leurs dependances.
pub fn init_spellbook_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    register_wow_file_loader(lua, profile)?;
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    lua.load("SlashCmdList = SlashCmdList or {}").exec().map_err(|e| e.to_string())?;
    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        "Interface/FrameXML/GameTooltip.lua",
        "Interface/FrameXML/UIPanelTemplates.lua",
        "Interface/FrameXML/UIPanelTemplates.xml.lua",
        "Interface/FrameXML/UIParent.lua",
        "Interface/FrameXML/UIParent.xml.lua",
        "Interface/FrameXML/SecureTemplates.lua",
        "Interface/FrameXML/SecureTemplates.xml.lua",
        // `ShowAllSpellRanksCheckBox` herite d'`OptionsSmallCheckButtonTemplate`.
        "Interface/FrameXML/OptionsPanelTemplates.lua",
        "Interface/FrameXML/OptionsPanelTemplates.xml.lua",
        // `SpellButton_UpdateButton` pose le temps de recharge de chaque sort.
        "Interface/FrameXML/Cooldown.lua",
        "Interface/FrameXML/SpellBookFrame.lua",
        "Interface/FrameXML/SpellBookFrame.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    init_infobulle(engine, profile)?;
    Ok(())
}

pub fn init_talent_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    // Sans ce hook, chaque `.xml.lua` saute silencieusement le chargement de son
    // `.lua` compagnon.
    register_wow_file_loader(lua, profile)?;
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    lua.load("SlashCmdList = SlashCmdList or {}").exec().map_err(|e| e.to_string())?;

    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        "Interface/FrameXML/GameTooltip.lua",
        // `PlayerTalentFrame` est un `UIPanel` a onglets : son `OnLoad` passe
        // par `PanelTemplates_SetNumTabs`, et son ouverture par `ShowUIPanel`.
        "Interface/FrameXML/UIPanelTemplates.lua",
        "Interface/FrameXML/UIPanelTemplates.xml.lua",
        "Interface/FrameXML/UIDropDownMenu.lua",
        "Interface/FrameXML/UIDropDownMenuTemplates.xml.lua",
        "Interface/FrameXML/UIDropDownMenu.xml.lua",
        "Interface/FrameXML/UIParent.lua",
        "Interface/FrameXML/UIParent.xml.lua",
        "Interface/FrameXML/ItemButtonTemplate.lua",
        "Interface/FrameXML/ItemButtonTemplate.xml.lua",
        // Les arbres defilent : chaque onglet est un `ScrollFrame`.
        "Interface/FrameXML/HybridScrollFrame.lua",
        "Interface/FrameXML/HybridScrollFrame.xml.lua",
        // Le coeur de la famille : gabarits de bouton/fleche de talent, puis
        // la logique partagee par les trois arbres.
        // Mesure : la toute premiere ligne de `Blizzard_TalentUI.lua` declare
        // sa boite de dialogue `CONFIRM_LEARN_PREVIEW_TALENTS` dans
        // `StaticPopupDialogs`, qui nait ici. Sans elle, le module entier
        // s'interrompt avant sa premiere fonction. `AutoComplete.lua` le
        // precede : `StaticPopup.lua` s'arrete a mi-chemin sur son
        // `AUTOCOMPLETE_LIST`, et `StaticPopup_Show` ne serait jamais definie.
        "Interface/FrameXML/AutoComplete.lua",
        "Interface/FrameXML/StaticPopup.lua",
        // Chacune des quatre modales porte un `$parentMoneyFrame` : son
        // `OnLoad` appelle `SmallMoneyFrame_OnLoad` (le `.lua`), qui descend
        // dans `MoneyFrame_SetType` et y indexe les boutons poses par le
        // gabarit `SmallMoneyFrameTemplate` (le `.xml`, qui ne cree aucun
        // cadre). Il faut les deux.
        "Interface/FrameXML/MoneyFrame.lua",
        "Interface/FrameXML/MoneyFrame.xml.lua",
        // Le `.lua` seul ne donne que les fonctions ; les quatre cadres
        // `StaticPopup1..4` naissent dans le `.xml`. Sans eux,
        // `StaticPopup_Hide` boucle sur `_G["StaticPopup"..index]` nil et
        // rompt le relais d'evenement qui l'appelle (PLAYER_ALIVE, UIParent.lua:495).
        "Interface/FrameXML/StaticPopup.xml.lua",
        "Interface/FrameXML/TalentFrameTemplates.lua",
        "Interface/FrameXML/TalentFrameTemplates.xml.lua",
        "Interface/FrameXML/TalentFrameBase.lua",
        // Le module lui-meme, XML en dernier : ses `OnLoad` appellent les
        // fonctions chargees ci-dessus.
        "Interface/AddOns/Blizzard_TalentUI/Localization.lua",
        "Interface/AddOns/Blizzard_TalentUI/Blizzard_TalentUI.lua",
        "Interface/AddOns/Blizzard_TalentUI/Blizzard_TalentUI.xml.lua",
        // Le quatrieme onglet de l'ecran est celui des glyphes, qui vit dans
        // son propre module. `GlyphFrame_OnLoad` se donne une bordure animee
        // (`SparkleFrame:New`), d'ou ces deux fichiers avant lui.
        "Interface/FrameXML/SparkleFrame.lua",
        "Interface/FrameXML/SparkleFrame.xml.lua",
        "Interface/AddOns/Blizzard_GlyphUI/Localization.lua",
        "Interface/AddOns/Blizzard_GlyphUI/Blizzard_GlyphUI.lua",
        "Interface/AddOns/Blizzard_GlyphUI/Blizzard_GlyphUI.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    init_infobulle(engine, profile)?;

    // TSK-645 : chez Blizzard, les deux modules ci-dessus se chargent a la
    // demande — `TalentFrame_LoadUI` appelle `LoadAddOn("Blizzard_TalentUI")`,
    // et le clic sur le micro-bouton s'arretait la. Quest3D les monte d'avance,
    // faute de chargement differe : `LoadAddOn` n'a donc plus qu'a dire ce qui
    // est deja en place. La table reste ouverte pour les familles suivantes.
    lua.load(
        r#"
        Quest3D_MODULES_MONTES = Quest3D_MODULES_MONTES or {}
        Quest3D_MODULES_MONTES["Blizzard_TalentUI"] = true
        Quest3D_MODULES_MONTES["Blizzard_GlyphUI"] = true
        IsAddOnLoaded = IsAddOnLoaded or function(nom)
            return Quest3D_MODULES_MONTES[nom] == true
        end
        LoadAddOn = LoadAddOn or function(nom)
            if Quest3D_MODULES_MONTES[nom] then return true, nil end
            return false, "DISABLED"
        end

        -- TSK-647 : les APIs de glyphes (GetGlyphSocketInfo, GetGlyphLink, GameTooltip:SetGlyph)
        -- sont enregistrées nativement dans quest3d_lua::api::talents.
        SpellIsTargeting = SpellIsTargeting or function() return false end
        SetCursor = SetCursor or function() end
    "#,
    )
    .set_name("Talents_LoadAddOn.lua")
    .exec()
    .map_err(|e| format!("Erreur declaration des modules de talents : {e:?}"))?;

    Ok(())
}

/// Initialise l'ecran de recherche de donjons `LFDParentFrame` (TSK-646).
///
/// L'ordre suit les dépendances du FrameXML WotLK 3.3.5a : gabarits communs de
/// rôles et sélecteurs (`LFGFrame`), animations d'oeil (`Minimap`), puis
/// l'écran principal `LFDParentFrame` (`LFDFrame`).
pub fn init_lfd_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    register_wow_file_loader(lua, profile)?;
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    lua.load("SlashCmdList = SlashCmdList or {}").exec().map_err(|e| e.to_string())?;

    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        "Interface/FrameXML/GameTooltip.lua",
        "Interface/FrameXML/UIPanelTemplates.lua",
        "Interface/FrameXML/UIPanelTemplates.xml.lua",
        "Interface/FrameXML/UIDropDownMenu.lua",
        "Interface/FrameXML/UIDropDownMenuTemplates.xml.lua",
        "Interface/FrameXML/UIDropDownMenu.xml.lua",
        "Interface/FrameXML/UIParent.lua",
        "Interface/FrameXML/UIParent.xml.lua",
        "Interface/FrameXML/ItemButtonTemplate.lua",
        "Interface/FrameXML/ItemButtonTemplate.xml.lua",
        "Interface/FrameXML/MoneyFrame.lua",
        "Interface/FrameXML/MoneyFrame.xml.lua",
        "Interface/FrameXML/HybridScrollFrame.lua",
        "Interface/FrameXML/HybridScrollFrame.xml.lua",
        "Interface/FrameXML/Minimap.lua",
        "Interface/FrameXML/Minimap.xml.lua",
        "Interface/FrameXML/LFGFrame.lua",
        "Interface/FrameXML/LFGFrame.xml.lua",
        "Interface/FrameXML/LFDFrame.lua",
        "Interface/FrameXML/LFDFrame.xml.lua",
    ] {
        if fichier.contains("/Minimap.") && minicarte_deja_chargee(lua) {
            continue;
        }
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    init_infobulle(engine, profile)?;

    // TSK-654 : `LFGFrame.lua` tient les deux panneaux ensemble -- la liste
    // des donjons, les verrous et les roles mettent aussi a jour le navigateur
    // de raids (`LFRParentFrame`, ses boutons de role). Sans lui, chaque
    // reponse du serveur s'arretait en route. Ses onglets viennent des
    // gabarits de la fiche, ses colonnes de ceux de la fenetre sociale, montee
    // avant dans le jeu ; seule elle charge `FriendsFrame.xml.lua`.
    let sociale_montee = lua.load("return FriendsFrame ~= nil").eval::<bool>().unwrap_or(false);
    if !sociale_montee {
        init_social_lua(engine, profile)?;
    }
    for fichier in [
        "Interface/FrameXML/CharacterFrameTemplates.lua",
        "Interface/FrameXML/CharacterFrameTemplates.xml.lua",
        "Interface/FrameXML/LFRFrame.lua",
        "Interface/FrameXML/LFRFrame.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }

    // Autoriser l'accès au LFD dès le niveau 1 et activer le micro-bouton
    executer_lua!(lua, r#"
        SHOW_LFD_LEVEL = 1
        if LFDMicroButton then
            LFDMicroButton.minLevel = 1
            LFDMicroButton:Enable()
            LFDMicroButton:SetButtonState("NORMAL")
        end
        "#,);

    Ok(())
}

/// Initialise les fenetres de discussion officielles (TSK-650).
///
/// `FloatingChatFrame.xml` pose `ChatFrame1..7`, leurs onglets, le gestionnaire
/// d'ancrage `GeneralDockManager` et la zone de saisie ; `ChatFrame.xml` n'apporte
/// que les menus deroulants et le gabarit de la saisie, mais `ChatFrame.lua` porte
/// tout le dispatch d'evenements. Les deux, plus les gabarits flottants dont
/// heritent les cadres.
pub fn init_chat_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    register_wow_file_loader(lua, profile)?;
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    lua.load("SlashCmdList = SlashCmdList or {}").exec().map_err(|e| e.to_string())?;

    // `sort` et `tinsert` sont des alias WoW des fonctions de `table`. Le
    // `tinsert` de `api/system.rs` ignore la forme a trois arguments
    // (`tinsert(t, position, valeur)`) et empile la position comme valeur :
    // `FCFDock_AddChatFrame` remplissait donc `DOCKED_CHAT_FRAMES` de nombres,
    // et `FCFDock_UpdateTabs` tombait sur `chatFrame:GetName()` (un nombre).
    // `table.insert` traite les deux formes. A remonter dans `api/system.rs`,
    // qui appartient a un autre agent pour l'instant (TSK-662).
    // `gsub` manque de la liste d'alias Lua 5.0 de `api/system.rs` -- qui a
    // pourtant `gmatch` juste a cote. `ChatFrame_MessageEventHandler`
    // (`ChatFrame.lua:2877`) s'en sert pour echapper le texte recu : sans lui,
    // aucun message du reseau n'arrive a l'ecran. Alias local, meme raison que
    // `tinsert` : le fichier appartient a un autre agent (TSK-662).
    lua.load("sort = sort or table.sort\ntinsert = table.insert\ngsub = gsub or string.gsub")
        .exec()
        .map_err(|e| e.to_string())?;

    // Les commandes slash deja posees, avant que `ChatFrame.lua` ne remette la table a zero.
    if let Err(e) = lua.load(GARDER_LES_COMMANDES).exec() {
        warn!("[gui_host] commandes slash non gardees : {e}");
    }
    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        // `TOOLTIP_DEFAULT_COLOR` est declaree la, et le fond de chaque menu
        // deroulant (`$parentMenuBackdrop`) l'indexe des son `OnLoad` : elle
        // doit donc arriver avant les gabarits de menu, pas apres.
        "Interface/FrameXML/GameTooltip.lua",
        "Interface/FrameXML/UIPanelTemplates.lua",
        "Interface/FrameXML/UIPanelTemplates.xml.lua",
        "Interface/FrameXML/UIDropDownMenu.lua",
        "Interface/FrameXML/UIDropDownMenuTemplates.xml.lua",
        "Interface/FrameXML/UIDropDownMenu.xml.lua",
        "Interface/FrameXML/UIParent.lua",
        "Interface/FrameXML/UIParent.xml.lua",
        // TSK-1038 : `UIParent_OnEvent` appelle `WorldStateFrame_CanShowBattlefieldMinimap` des
        // `VARIABLES_LOADED` (`UIParent.lua:458`), et le panneau d'options d'interface appelle
        // `WorldStateAlwaysUpFrame_Update` a `PLAYER_ENTERING_WORLD`. Sans ce fichier, les deux
        // gestionnaires s'arretaient la, et tout ce qui suit (reveil, `lastTalkedToGM`...) etait
        // saute. Les fonctions seules suffisent : sans etat du monde, elles ne creent aucun cadre.
        // Les cadres (`WorldStateFrame.xml`) relevent de TSK-940.
        "Interface/FrameXML/WorldStateFrame.lua",
        // Les menus contextuels de la discussion (`ChatMenu`, `EmoteMenu`,
        // `LanguageMenu`) heritent de `UIMenuTemplate` et appellent
        // `UIMenu_Initialize` des leur `OnLoad`.
        "Interface/FrameXML/UIMenu.lua",
        // Sans le `.xml`, le gabarit `UIMenuTemplate` n'existe pas : les menus
        // naissent sans leurs boutons et `UIMenu_Initialize` s'arrete sur le
        // premier `_G[nom.."Button1"]` nil (`UIMenu.lua:16`). Un gabarit absent
        // au `CreateFrame` est ignore sans bruit (TSK-578).
        "Interface/FrameXML/UIMenu.xml.lua",
        // `ChatFrame.lua:4115` lit `AUTOCOMPLETE_LIST.ALL` au chargement, hors
        // de toute protection : sans ce fichier, tout ce qui suit la ligne
        // 4115 n'existe pas.
        "Interface/FrameXML/AutoComplete.lua",
        "Interface/FrameXML/AutoComplete.xml.lua",
        // `ChatFrame_MessageEventHandler` (`ChatFrame.lua:2935`) demande a
        // `ChatHistory_GetAccessID` un identifiant par expediteur, pour ne pas
        // reecrire deux fois la meme ligne. Il vit ici, et rien d'autre ne
        // l'amenait : sans ce fichier, aucun message du reseau n'arrivait.
        "Interface/FrameXML/HistoryKeeper.lua",
        "Interface/FrameXML/ChatFrame.lua",
        "Interface/FrameXML/ChatFrame.xml.lua",
        "Interface/FrameXML/FloatingChatFrame.lua",
        "Interface/FrameXML/FloatingChatFrame.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    // `ChatFrame.lua:1431` remet `SlashCmdList = { }` : les commandes deja posees (celles de Quest3D,
    // `/stream`, `/twitch`, `/cam`, `/dps`... et des addons charges avant) disparaissaient, et
    // `/stream start` ne faisait plus rien. Elles reviennent, sans remplacer celles du client.
    if let Err(e) = lua.load(REPOSER_LES_COMMANDES).exec() {
        warn!("[gui_host] commandes slash non reposees : {e}");
    }

    // Le client officiel envoie `UPDATE_CHAT_WINDOWS` a la connexion. C'est lui
    // qui fait passer `FloatingChatFrame_Update` (`FloatingChatFrame.lua:129`)
    // par sa branche `onUpdateEvent`, donc qui teinte le fond et lui applique
    // son alpha. Sans cet envoi, les textures gardent leur couleur brute : le
    // premier montage affichait un rectangle blanc opaque (TSK-650).
    // TSK-1038 : a ce stade aucun cadre n'a de geometrie, et `FCF_UpdateButtonSide`
    // (`FloatingChatFrame.lua:1281`) bute sur `GetLeft()` nil. L'evenement est rejoue
    // geometrie connue par `mount_ui_family_avec_geometrie`, qui signale un vrai echec.
    if let Err(e) = engine.fire_event("UPDATE_CHAT_WINDOWS", &[]) {
        debug!("[gui_host] UPDATE_CHAT_WINDOWS avant geometrie (rejoue au montage) : {e}");
    }

    // Les couleurs par type ne sont pas dans le FrameXML : `ChatTypeInfo` n'y
    // porte que `sticky` et le clignotement d'onglet (`ChatFrame.lua:34`). Le
    // client les envoie a la connexion, un `UPDATE_CHAT_COLOR` par type, et
    // c'est `ChatFrame_ConfigEventHandler` (`:2516`) qui les y depose. Sans
    // cela tout sortait blanc, y compris les messages systeme.
    for chat_type in 0u8..=17 {
        let Some(evenement) = evenement_de_type_de_message(chat_type) else {
            continue;
        };
        let nom = evenement.trim_start_matches("CHAT_MSG_");
        let couleur = crate::chat_ui::color_for_chat_type(chat_type).to_srgba();
        let valeurs = LuaMultiValue::from_vec(vec![
            LuaValue::String(lua.create_string(nom).map_err(|e| e.to_string())?),
            LuaValue::Number(couleur.red as f64),
            LuaValue::Number(couleur.green as f64),
            LuaValue::Number(couleur.blue as f64),
        ]);
        if let Err(e) = engine.fire_event_with_values("UPDATE_CHAT_COLOR", valeurs) {
            warn!("[gui_host] UPDATE_CHAT_COLOR {nom} en echec : {e}");
        }
    }

    // TSK-670 : la molette. Le FrameXML n'installe `FloatingChatFrame_OnMouseScroll`
    // que sur `VARIABLES_LOADED`, et seulement si le CVar `chatMouseScroll` est
    // leve (`ChatFrame.lua:2548`) -- il l'est dans un compte 3.3.5 neuf. Le CVar
    // se pose ici plutot que dans la table de `api/system.rs`, qui appartient a
    // un autre agent (meme raison que les alias de `tinsert`/`gsub`, TSK-662).
    if let Err(e) = lua.load("SetCVar(\"chatMouseScroll\", \"1\")").exec() {
        warn!("[gui_host] CVar chatMouseScroll : {e}");
    }
    if let Err(e) = engine.fire_event("VARIABLES_LOADED", &[]) {
        error!("[gui_host] VARIABLES_LOADED en echec : {e}");
    }

    // TSK-675 : le journal de combat. Le client le charge sur `PLAYER_LOGIN`
    // (`CombatLog_LoadUI`, `UIParent.lua:482`), donc apres les fenetres : son
    // `COMBATLOG = ChatFrame2` suppose qu'elles existent. Sans lui, l'onglet
    // « Combat Log » restait sans libelle (32 de large contre 102) et la
    // fenetre ne recevait rien.
    //
    // Seul le `.xml.lua` est charge : il charge lui-meme `localization.lua` et
    // `Blizzard_CombatLog.lua` (balises `<Script>`). Les charger aussi ici
    // executait l'AddOn deux fois, et le crochet pose sur `FCF_DockUpdate` par
    // la premiere copie lisait une upvalue que seule la seconde renseignait.
    let fichier = "Interface/AddOns/Blizzard_CombatLog/Blizzard_CombatLog.xml.lua";
    if let Err(e) = load_compiled_file(lua, fichier, profile) {
        error!("[gui_host] Chargement de {fichier} en echec : {e}");
    }
    let nom = LuaValue::String(lua.create_string("Blizzard_CombatLog").map_err(|e| e.to_string())?);
    if let Err(e) = engine.fire_event_with_values("ADDON_LOADED", LuaMultiValue::from_vec(vec![nom])) {
        error!("[gui_host] ADDON_LOADED Blizzard_CombatLog en echec : {e}");
    }
    Ok(())
}

/// Initialise le panneau des options graphiques VideoOptionsFrame (TSK-593).
///
/// `GameMenuFrame` a deja le bouton qui appelle `ShowUIPanel(VideoOptionsFrame)` ;
/// il ne manquait que le cadre. Les fichiers sont charges dans l'ordre de leurs
/// dependances : gabarits d'options et menus deroulants d'abord, panneaux
/// ensuite.
pub fn init_video_options_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    // Sans ce hook, chaque `.xml.lua` saute silencieusement le chargement de son
    // `.lua` compagnon : le pack se montait sans aucune de ses fonctions.
    register_wow_file_loader(lua, profile)?;
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    lua.load("SlashCmdList = SlashCmdList or {}").exec().map_err(|e| e.to_string())?;

    // TSK-593 : l'`OnLoad` de `VideoOptionsFrame` appelle `UIErrorsFrame:RegisterEvent`,
    // qui requiert que ce cadre existe dans l'environnement global.
    lua.load(
        r#"
        -- TSK-1055 : seulement si le HUD ne l'a pas deja cree (sinon ses reglages d'origine
        -- -- 5 s, insertion en haut -- etaient ecrases par 2,5 s).
        if not UIErrorsFrame then
            UIErrorsFrame = CreateFrame("MessageFrame", "UIErrorsFrame", UIParent)
            UIErrorsFrame:SetSize(512, 60)
            UIErrorsFrame:SetPoint("TOP", UIParent, "TOP", 0, -122)
            if UIErrorsFrame.SetJustifyH then UIErrorsFrame:SetJustifyH("CENTER") end
            if UIErrorsFrame.SetInsertMode then UIErrorsFrame:SetInsertMode("TOP") end
            if UIErrorsFrame.SetTimeVisible then UIErrorsFrame:SetTimeVisible(5) end
        end
        UIErrorsFrame:RegisterEvent("CVAR_UPDATE")
        "#,
    )
    .exec()
    .map_err(|e| format!("Erreur creation UIErrorsFrame: {e:?}"))?;

    for fichier in [
        // Les gabarits de barre de defilement et leurs fonctions. Sans eux,
        // `UIPanelScrollBarTemplate` n'existe pas quand la liste de categories
        // cree sa barre : celle-ci nait sans aucun enfant (mesure : zero
        // enfant sur `VideoOptionsFrameCategoryFrameListScrollBar`), puis
        // `FauxScrollFrame_OnLoad` s'interrompt sur ses boutons manquants et
        // emporte la fin de l'`OnLoad` des panneaux -- d'ou les libelles et
        // les menus deroulants restes vides.
        "Interface/FrameXML/UIPanelTemplates.lua",
        "Interface/FrameXML/UIPanelTemplates.xml.lua",
        "Interface/FrameXML/UIDropDownMenu.lua",
        "Interface/FrameXML/UIDropDownMenuTemplates.xml.lua",
        // Les cadres `DropDownList1/2` vivent ici, pas dans les gabarits :
        // sans eux `UIDropDownMenu_Initialize` echoue des l'`OnLoad`.
        "Interface/FrameXML/UIDropDownMenu.xml.lua",
        "Interface/FrameXML/OptionsPanelTemplates.lua",
        "Interface/FrameXML/OptionsFrameTemplates.lua",
        "Interface/FrameXML/OptionsFrameTemplates.xml.lua",
        "Interface/FrameXML/OptionsPanelTemplates.xml.lua",
        "Interface/FrameXML/InterfaceOptionsFrame.lua",
        "Interface/FrameXML/InterfaceOptionsFrame.xml.lua",
        "Interface/FrameXML/VideoOptionsFrame.lua",
        "Interface/FrameXML/VideoOptionsPanels.lua",
        "Interface/FrameXML/VideoOptionsFrame.xml.lua",
        "Interface/FrameXML/VideoOptionsPanels.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    // TSK-652 : les panneaux d'options preparent leurs controles sur
    // `PLAYER_ENTERING_WORLD` (`BlizzardOptionsPanel_OnEvent` : libelles,
    // bornes des glissieres, `SetValue` qui ecrit le CVar). La famille est
    // montee apres l'entree en jeu : sans ce rappel, aucun reglage n'atteignait
    // son CVar et les glissieres gardaient des bornes 0..100.
    if let Err(e) = lua
        .load(
            "for _, p in ipairs({VideoOptionsResolutionPanel, VideoOptionsEffectsPanel, VideoOptionsStereoPanel}) do
                if p and BlizzardOptionsPanel_OnEvent then BlizzardOptionsPanel_OnEvent(p, 'PLAYER_ENTERING_WORLD') end
             end",
        )
        .exec()
    {
        error!("[gui_host] PLAYER_ENTERING_WORLD des panneaux video en echec : {e}");
    }
    Ok(())
}

/// TSK-616 : les panneaux que le menu de jeu ouvre, en plus de la video --
/// Son et Interface -- et `VoiceChat.lua`, que la fenetre sociale et le menu
/// appellent a l'affichage (`VoiceChat_Toggle`).
fn init_options_du_menu_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    for fichier in [
        "Interface/FrameXML/AudioOptionsFrame.lua",
        "Interface/FrameXML/AudioOptionsFrame.xml.lua",
        "Interface/FrameXML/AudioOptionsPanels.lua",
        "Interface/FrameXML/AudioOptionsPanels.xml.lua",
        "Interface/FrameXML/InterfaceOptionsPanels.lua",
        "Interface/FrameXML/InterfaceOptionsPanels.xml.lua",
        "Interface/FrameXML/VoiceChat.lua",
        // `OpacityFrame`, que `ToggleGameMenu` (Echap) consulte, et le
        // selecteur de couleur des options d'interface et du chat.
        "Interface/FrameXML/ColorPickerFrame.lua",
        "Interface/FrameXML/ColorPickerFrame.xml.lua",
        // TSK-660 : aide et tickets MJ. `HelpFrame.xml` avant la base de
        // connaissances, comme dans `FrameXML.toc` : il definit le gabarit du
        // bouton Annuler (`HelpFrameCancelButtonTemplate`) ; charge apres, le
        // bouton naissait sans script et Echap ne fermait plus l'aide.
        "Interface/FrameXML/HelpFrame.lua",
        "Interface/FrameXML/HelpFrame.xml.lua",
        "Interface/FrameXML/KnowledgeBaseFrame.lua",
        "Interface/FrameXML/KnowledgeBaseFrame.xml.lua",
        // TSK-682 : menu des touches du client, sur les commandes de
        // `Bindings.xml` (TSK-694). Charge a la demande chez Blizzard
        // (`KeyBindingFrame_LoadUI`), monte ici d'avance.
        "Interface/AddOns/Blizzard_BindingUI/Localization.lua",
        "Interface/AddOns/Blizzard_BindingUI/Blizzard_BindingUI.lua",
        "Interface/AddOns/Blizzard_BindingUI/Blizzard_BindingUI.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    if let Err(e) = lua
        .load(
            r#"
            Quest3D_MODULES_MONTES = Quest3D_MODULES_MONTES or {}
            Quest3D_MODULES_MONTES["Blizzard_BindingUI"] = true
            IsAddOnLoaded = IsAddOnLoaded or function(nom) return Quest3D_MODULES_MONTES[nom] == true end
            LoadAddOn = LoadAddOn or function(nom)
                if Quest3D_MODULES_MONTES[nom] then return true, nil end
                return false, "DISABLED"
            end
        "#,
        )
        .exec()
    {
        error!("[gui_host] module Blizzard_BindingUI : {e}");
    }
    // Comme les panneaux video (TSK-652) : montes apres l'entree en jeu, les
    // panneaux Son et Interface n'ont jamais recu `PLAYER_ENTERING_WORLD`, qui
    // pose les libelles de leurs cases (`BlizzardOptionsPanel_OnEvent`).
    // Un panneau en erreur ne doit pas priver les suivants de leurs libelles.
    match lua
        .load(
            "local echecs = {}
             for nom, p in pairs(_G) do
                if type(p) == 'table' and p.options and p.controls and type(nom) == 'string'
                    and (nom:find('^InterfaceOptions') or nom:find('^AudioOptions')) then
                    local ok, err = pcall(BlizzardOptionsPanel_OnEvent, p, 'PLAYER_ENTERING_WORLD')
                    if not ok then echecs[#echecs + 1] = nom .. ' : ' .. tostring(err) end
                end
             end
             return echecs",
        )
        .eval::<Vec<String>>()
    {
        Ok(echecs) => {
            for echec in echecs {
                warn!("[gui_host] PLAYER_ENTERING_WORLD en echec pour {echec}");
            }
        }
        Err(e) => error!("[gui_host] PLAYER_ENTERING_WORLD des panneaux d'options en echec : {e}"),
    }
    Ok(())
}

/// Initialise la fenêtre des maîtres de vol et trajets aériens (`TaxiFrame`, TSK-662).
pub fn init_taxi_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    register_wow_file_loader(lua, profile)?;
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    lua.load("SlashCmdList = SlashCmdList or {}").exec().map_err(|e| e.to_string())?;

    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        "Interface/FrameXML/GameTooltip.lua",
        "Interface/FrameXML/UIPanelTemplates.lua",
        "Interface/FrameXML/UIPanelTemplates.xml.lua",
        "Interface/FrameXML/UIParent.lua",
        "Interface/FrameXML/UIParent.xml.lua",
        "Interface/FrameXML/MoneyFrame.lua",
        "Interface/FrameXML/MoneyFrame.xml.lua",
        "Interface/FrameXML/TaxiFrame.lua",
        "Interface/FrameXML/TaxiFrame.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    init_infobulle(engine, profile)?;
    Ok(())
}

/// Fichiers du client communs aux ecrans qui s'ouvrent depuis un addon ou une fenetre isolee
/// (calendrier, hauts faits, maitre de guilde) : polices, gabarits, listes deroulantes, infobulle.
const SOCLE_D_ECRAN_ISOLE: &[&str] = &[
    "Interface/FrameXML/Fonts.lua",
    "Interface/FrameXML/Fonts.xml.lua",
    "Interface/FrameXML/FontStyles.lua",
    "Interface/FrameXML/FontStyles.xml.lua",
    "Interface/FrameXML/BasicControls.lua",
    "Interface/FrameXML/GameTooltip.lua",
    "Interface/FrameXML/UIPanelTemplates.lua",
    "Interface/FrameXML/UIPanelTemplates.xml.lua",
    "Interface/FrameXML/UIDropDownMenu.lua",
    "Interface/FrameXML/UIDropDownMenuTemplates.xml.lua",
    "Interface/FrameXML/UIDropDownMenu.xml.lua",
    "Interface/FrameXML/UIParent.lua",
    "Interface/FrameXML/UIParent.xml.lua",
    "Interface/FrameXML/ItemButtonTemplate.lua",
    "Interface/FrameXML/ItemButtonTemplate.xml.lua",
    "Interface/FrameXML/Cooldown.lua",
    "Interface/FrameXML/Cooldown.xml.lua",
    "Interface/FrameXML/MoneyFrame.lua",
    "Interface/FrameXML/MoneyFrame.xml.lua",
    "Interface/FrameXML/AutoComplete.lua",
    "Interface/FrameXML/StaticPopup.lua",
    "Interface/FrameXML/StaticPopup.xml.lua",
    // Listes defilantes a boutons reutilises : categories des hauts faits, listes du calendrier.
    "Interface/FrameXML/HybridScrollFrame.lua",
    "Interface/FrameXML/HybridScrollFrame.xml.lua",
    // `MAX_ARENA_TEAMS` : le menu du calendrier le lit des son `OnLoad`.
    "Interface/FrameXML/PVPFrame.lua",
];

/// Charge le socle puis les fichiers de l'ecran, et marque l'addon comme monte.
fn init_ecran_isole(engine: &LuaEngine, profile: &str, fichiers: &[&str], addon: Option<&str>) -> Result<(), String> {
    let lua = &engine.lua;
    register_wow_file_loader(lua, profile)?;
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    lua.load("SlashCmdList = SlashCmdList or {}").exec().map_err(|e| e.to_string())?;
    for fichier in SOCLE_D_ECRAN_ISOLE {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    // `HybridScrollFrame_CreateButtons` dimensionne la liste d'apres `GetHeight()`. Au chargement la geometrie des
    // cadres n'est pas encore publiee par l'hote : la hauteur vaut 0 et la liste n'aurait qu'un seul bouton. Le client
    // d'origine la calcule a la demande ; ici on prete une hauteur de repli (le plus grand cadre de ces ecrans fait 500)
    // le temps de la creation, puis on rend la main a la geometrie reelle.
    lua.load(
        r#"
        if HybridScrollFrame_CreateButtons and not Quest3D_CreateButtonsOriginal then
            Quest3D_CreateButtonsOriginal = HybridScrollFrame_CreateButtons
            HybridScrollFrame_CreateButtons = function(self, ...)
                local h = self:GetHeight()
                if h == nil or h <= 0 then
                    self:SetHeight(450)
                    Quest3D_CreateButtonsOriginal(self, ...)
                    self:SetHeight(0)
                else
                    Quest3D_CreateButtonsOriginal(self, ...)
                end
            end
        end
    "#,
    )
    .exec()
    .map_err(|e| e.to_string())?;
    for fichier in fichiers {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    init_infobulle(engine, profile)?;
    if let Some(addon) = addon {
        lua.load(format!(
            "Quest3D_MODULES_MONTES = Quest3D_MODULES_MONTES or {{}}\nQuest3D_MODULES_MONTES[\"{addon}\"] = true"
        ))
        .exec()
        .map_err(|e| e.to_string())?;
        // Le client tire `ADDON_LOADED` apres le chargement d'un addon a la demande ; plusieurs ecrans (hauts faits :
        // boutons des categories) construisent leur contenu sur cet evenement.
        let nom = LuaValue::String(lua.create_string(addon).map_err(|e| e.to_string())?);
        if let Err(e) = engine.fire_event_with_values("ADDON_LOADED", LuaMultiValue::from_vec(vec![nom])) {
            error!("[gui_host] ADDON_LOADED {addon} en echec : {e}");
        }
    }
    Ok(())
}

/// TSK-668 : calendrier du client (`Blizzard_Calendar`).
pub fn init_calendrier_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    init_ecran_isole(
        engine,
        profile,
        &[
            // `GameTime_GetFormattedTime` : l'heure des evenements de la grille.
            "Interface/FrameXML/GameTime.lua",
            "Interface/AddOns/Blizzard_Calendar/Localization.lua",
            "Interface/AddOns/Blizzard_Calendar/Blizzard_CalendarTemplates.lua",
            "Interface/AddOns/Blizzard_Calendar/Blizzard_CalendarTemplates.xml.lua",
            "Interface/AddOns/Blizzard_Calendar/Blizzard_Calendar.lua",
            "Interface/AddOns/Blizzard_Calendar/Blizzard_Calendar.xml.lua",
        ],
        Some("Blizzard_Calendar"),
    )
}

/// TSK-657 : hauts faits du client (`Blizzard_AchievementUI`).
pub fn init_hauts_faits_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    init_ecran_isole(
        engine,
        profile,
        &[
            "Interface/AddOns/Blizzard_AchievementUI/Localization.lua",
            "Interface/AddOns/Blizzard_AchievementUI/Blizzard_AchievementUI.lua",
            "Interface/AddOns/Blizzard_AchievementUI/Blizzard_AchievementUI.xml.lua",
        ],
        Some("Blizzard_AchievementUI"),
    )
}

/// TSK-686 : maitre de guilde (`GuildRegistrarFrame`) et charte (`PetitionFrame`).
/// TSK-1032 : armurerie plein ecran, addon Quest3D (`Quest3D_Armory`) bati sur l'API par unite du
/// client (`GetInventoryItemLink(unit)`, `GetTalentInfo(…, inspect)`...).
pub fn init_armurerie_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    init_ecran_isole(engine, profile, &["Interface/AddOns/Quest3D_Armory/Quest3D_Armory.lua"], None)
}

pub fn init_charte_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    init_ecran_isole(
        engine,
        profile,
        &[
            "Interface/FrameXML/GuildRegistrarFrame.lua",
            "Interface/FrameXML/GuildRegistrarFrame.xml.lua",
            "Interface/FrameXML/PetitionFrame.lua",
            "Interface/FrameXML/PetitionFrame.xml.lua",
        ],
        None,
    )
}

/// TSK-1420 : cabine d'essayage du client (`DressUpFrame.xml`) ; `HandleModifiedItemClick` (Ctrl + clic) l'ouvre par
/// `DressUpItemLink`, que ce fichier definit (il remplace le bouchon de l'hotel des ventes).
pub fn init_cabine_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    init_ecran_isole(
        engine,
        profile,
        // `ModelFrames.lua` : `Model_OnLoad` (rotation de depart 0.61), `Model_RotateLeft/Right` et `Model_OnUpdate`
        // (bouton de rotation tenu enfonce), que les scripts de `DressUpModel` appellent.
        &[
            "Interface/FrameXML/ModelFrames.lua",
            "Interface/FrameXML/ModelFrames.xml.lua",
            "Interface/FrameXML/DressUpFrame.lua",
            "Interface/FrameXML/DressUpFrame.xml.lua",
        ],
        None,
    )
}

/// TSK-1421 : entraineur du client (`Blizzard_TrainerUI`), monte comme l'addon a la demande ; `TRAINER_SHOW`
/// l'ouvre (`entraineur_lua`).
pub fn init_entraineur_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    init_ecran_isole(
        engine,
        profile,
        &[
            "Interface/FrameXML/ClassTrainerFrameTemplates.lua",
            "Interface/FrameXML/ClassTrainerFrameTemplates.xml.lua",
            "Interface/AddOns/Blizzard_TrainerUI/Localization.lua",
            "Interface/AddOns/Blizzard_TrainerUI/Blizzard_TrainerUI.xml.lua",
        ],
        Some("Blizzard_TrainerUI"),
    )
}

/// Initialise l'interface de l'Hôtel des Ventes officielle (`Blizzard_AuctionUI`, TSK-661).
pub fn init_auction_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    register_wow_file_loader(lua, profile)?;
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    lua.load("SlashCmdList = SlashCmdList or {}").exec().map_err(|e| e.to_string())?;

    // Primitives attendues par Blizzard_AuctionDressUp / Blizzard_AuctionUI
    lua.load(
        r#"
        DressUpItemLink = DressUpItemLink or function() end
        DressUpTexturePath = DressUpTexturePath or function() return "" end
        "#,
    )
    .exec()
    .map_err(|e| e.to_string())?;

    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        "Interface/FrameXML/GameTooltip.lua",
        "Interface/FrameXML/UIPanelTemplates.lua",
        "Interface/FrameXML/UIPanelTemplates.xml.lua",
        "Interface/FrameXML/UIDropDownMenu.lua",
        "Interface/FrameXML/UIDropDownMenuTemplates.xml.lua",
        "Interface/FrameXML/UIDropDownMenu.xml.lua",
        "Interface/FrameXML/UIParent.lua",
        "Interface/FrameXML/UIParent.xml.lua",
        "Interface/FrameXML/ItemButtonTemplate.lua",
        "Interface/FrameXML/ItemButtonTemplate.xml.lua",
        "Interface/FrameXML/MoneyFrame.lua",
        "Interface/FrameXML/MoneyFrame.xml.lua",
        "Interface/FrameXML/MoneyInputFrame.lua",
        "Interface/FrameXML/MoneyInputFrame.xml.lua",
        "Interface/FrameXML/CastingBarFrame.lua",
        "Interface/FrameXML/CastingBarFrame.xml.lua",
        "Interface/FrameXML/AutoComplete.lua",
        "Interface/FrameXML/StaticPopup.lua",
        "Interface/FrameXML/StaticPopup.xml.lua",
        // Module Blizzard_AuctionUI
        "Interface/AddOns/Blizzard_AuctionUI/Blizzard_AuctionUITemplates.lua",
        "Interface/AddOns/Blizzard_AuctionUI/Blizzard_AuctionUITemplates.xml.lua",
        "Interface/AddOns/Blizzard_AuctionUI/Blizzard_AuctionDressUp.lua",
        "Interface/AddOns/Blizzard_AuctionUI/Blizzard_AuctionDressUp.xml.lua",
        "Interface/AddOns/Blizzard_AuctionUI/Blizzard_AuctionUI.lua",
        "Interface/AddOns/Blizzard_AuctionUI/Blizzard_AuctionUI.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    init_infobulle(engine, profile)?;

    // Déclarer Blizzard_AuctionUI dans Quest3D_MODULES_MONTES
    executer_lua!(lua, r#"
        Quest3D_MODULES_MONTES = Quest3D_MODULES_MONTES or {}
        Quest3D_MODULES_MONTES["Blizzard_AuctionUI"] = true
        IsAddOnLoaded = IsAddOnLoaded or function(nom)
            return Quest3D_MODULES_MONTES[nom] == true
        end
        LoadAddOn = LoadAddOn or function(nom)
            if Quest3D_MODULES_MONTES[nom] then return true, nil end
            return false, "DISABLED"
        end
        "#,);

    Ok(())
}

/// Initialise la fenêtre JcJ et champs de bataille (`PVPParentFrame`, `BattlefieldFrame`, TSK-656).
pub fn init_pvp_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    register_wow_file_loader(lua, profile)?;
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    lua.load("SlashCmdList = SlashCmdList or {}").exec().map_err(|e| e.to_string())?;

    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        "Interface/FrameXML/GameTooltip.lua",
        "Interface/FrameXML/UIPanelTemplates.lua",
        "Interface/FrameXML/UIPanelTemplates.xml.lua",
        "Interface/FrameXML/UIDropDownMenu.lua",
        "Interface/FrameXML/UIDropDownMenuTemplates.xml.lua",
        "Interface/FrameXML/UIDropDownMenu.xml.lua",
        "Interface/FrameXML/UIParent.lua",
        "Interface/FrameXML/UIParent.xml.lua",
        "Interface/FrameXML/ItemButtonTemplate.lua",
        "Interface/FrameXML/ItemButtonTemplate.xml.lua",
        "Interface/FrameXML/PVPFrameTemplates.lua",
        "Interface/FrameXML/PVPFrameTemplates.xml.lua",
        // TSK-1117 : gabarit des onglets de PVPParentFrame (charge avant PVPFrame dans le .toc).
        "Interface/FrameXML/CharacterFrameTemplates.xml.lua",
        // BattlefieldFrame définit PVPQueueInfoScrollFrameTemplate requis par PVPBattlegroundFrame
        "Interface/FrameXML/BattlefieldFrame.lua",
        "Interface/FrameXML/BattlefieldFrame.xml.lua",
        // TSK-1117 : ordre du FrameXML.toc (PVPFrame puis PVPBattlegroundFrame) : l'OnLoad du cadre
        // des champs de bataille lit `PVPParentFrame.numTabs`, pose par l'OnLoad du parent.
        "Interface/FrameXML/PVPFrame.lua",
        "Interface/FrameXML/PVPFrame.xml.lua",
        "Interface/FrameXML/PVPBattlegroundFrame.lua",
        "Interface/FrameXML/PVPBattlegroundFrame.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    init_infobulle(engine, profile)?;

    // Permet l'ouverture du PVPFrame dès le niveau 1
    executer_lua!(lua, "SHOW_PVP_LEVEL = 1");

    Ok(())
}

/// Initialise la fenêtre d'échange sécurisé (`TradeFrame`, TSK-664).
pub fn init_trade_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    register_wow_file_loader(lua, profile)?;
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    lua.load("SlashCmdList = SlashCmdList or {}").exec().map_err(|e| e.to_string())?;

    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        "Interface/FrameXML/GameTooltip.lua",
        "Interface/FrameXML/UIPanelTemplates.lua",
        "Interface/FrameXML/UIPanelTemplates.xml.lua",
        "Interface/FrameXML/UIParent.lua",
        "Interface/FrameXML/UIParent.xml.lua",
        "Interface/FrameXML/ItemButtonTemplate.lua",
        "Interface/FrameXML/ItemButtonTemplate.xml.lua",
        "Interface/FrameXML/MoneyFrame.lua",
        "Interface/FrameXML/MoneyFrame.xml.lua",
        "Interface/FrameXML/MoneyInputFrame.lua",
        "Interface/FrameXML/MoneyInputFrame.xml.lua",
        "Interface/FrameXML/TradeFrame.lua",
        "Interface/FrameXML/TradeFrame.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    init_infobulle(engine, profile)?;
    Ok(())
}

/// Initialise les dialogues avec les PNJ (`GossipFrame.xml`,
/// `QuestFrame.xml` et ses gabarits `QuestInfo`, TSK-544).
pub fn init_dialogue_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    register_wow_file_loader(lua, profile)?;
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    lua.load("SlashCmdList = SlashCmdList or {}").exec().map_err(|e| e.to_string())?;
    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        "Interface/FrameXML/GameTooltip.lua",
        "Interface/FrameXML/UIPanelTemplates.lua",
        "Interface/FrameXML/UIPanelTemplates.xml.lua",
        "Interface/FrameXML/UIParent.lua",
        "Interface/FrameXML/UIParent.xml.lua",
        "Interface/FrameXML/ItemButtonTemplate.lua",
        "Interface/FrameXML/ItemButtonTemplate.xml.lua",
        "Interface/FrameXML/MoneyFrame.lua",
        "Interface/FrameXML/MoneyFrame.xml.lua",
        "Interface/FrameXML/QuestFrameTemplates.lua",
        "Interface/FrameXML/QuestFrameTemplates.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    charger_quest_info(lua, profile);
    for fichier in [
        "Interface/FrameXML/QuestFrame.lua",
        "Interface/FrameXML/QuestFrame.xml.lua",
        "Interface/FrameXML/GossipFrame.lua",
        "Interface/FrameXML/GossipFrame.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    // TSK-712 : Désactivation du fondu progressif pour affichage instantané de tout le texte de quête
    executer_lua!(lua, "QUEST_FADING_DISABLE = '1'");
    init_infobulle(engine, profile)?;
    Ok(())
}

/// TSK-544 : charge `QuestInfo` (gabarits partages du dialogue et du journal)
/// une seule fois. Le recharger creait un second `QuestInfoFrame` : la
/// famille chargee en premier gardait des references vers l'ancien, dont les
/// elements ne figuraient plus dans aucune arene.
fn charger_quest_info(lua: &Lua, profile: &str) {
    executer_lua!(lua, "QUEST_FADING_DISABLE = '1'");
    let deja = lua.globals().get::<LuaValue>("QuestInfoFrame").map(|v| !v.is_nil()).unwrap_or(false);
    if deja {
        return;
    }
    for fichier in ["Interface/FrameXML/QuestInfo.lua", "Interface/FrameXML/QuestInfo.xml.lua"] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    executer_lua!(lua, r#"
        QUEST_FADING_DISABLE = "1"
        function QuestInfo_ShowFadingFrame()
            if QUEST_FADING_DISABLE == "1" then
                if QuestInfoFadingFrame then
                    QuestInfoFadingFrame.fading = nil
                    QuestInfoFadingFrame:SetAlpha(1)
                end
                if QuestInfoFrame and QuestInfoFrame.acceptButton then
                    QuestInfoFrame.acceptButton:Enable()
                end
                if QuestInfoDescriptionText then
                    QuestInfoDescriptionText:SetAlphaGradient(1024, 0)
                end
            else
                QuestInfoFadingFrame:SetAlpha(0)
                if QuestInfoFrame and QuestInfoFrame.acceptButton then
                    QuestInfoFrame.acceptButton:Disable()
                end
                QuestInfoFadingFrame.fading = 1
                QuestInfoFadingFrame.fadingProgress = 0
                QuestInfoDescriptionText:SetAlphaGradient(0, QUEST_DESCRIPTION_GRADIENT_LENGTH)
            end
            return QuestInfoFadingFrame
        end
        if QUEST_TEMPLATE_DETAIL1 and QUEST_TEMPLATE_DETAIL1.elements then
            QUEST_TEMPLATE_DETAIL1.elements[7] = QuestInfo_ShowFadingFrame
        end
    "#);
}

/// Initialise la banque personnelle (`BankFrame.xml`, TSK-545). Son contenu
/// passe par l'API des conteneurs ; ses sacs s'ouvrent dans les
/// `ContainerFrame` de la famille des sacs.
/// TSK-681 : fenetre de butin du client (`LootFrame.xml`).
pub fn init_butin_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    register_wow_file_loader(lua, profile)?;
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        "Interface/FrameXML/UIPanelTemplates.lua",
        "Interface/FrameXML/UIPanelTemplates.xml.lua",
        "Interface/FrameXML/UIParent.lua",
        "Interface/FrameXML/UIParent.xml.lua",
        "Interface/FrameXML/ItemButtonTemplate.lua",
        "Interface/FrameXML/ItemButtonTemplate.xml.lua",
        "Interface/FrameXML/UIDropDownMenu.lua",
        "Interface/FrameXML/UIDropDownMenu.xml.lua",
        "Interface/FrameXML/LootFrame.lua",
        "Interface/FrameXML/LootFrame.xml.lua",
        // `GroupLootFrame_OnShow` appelle `AlertFrame_FixAnchors`, qui lit
        // `DungeonCompletionAlertFrame1` (TSK-681).
        "Interface/FrameXML/AlertFrames.lua",
        "Interface/FrameXML/AlertFrames.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    // TSK-710 : Bouton « Tout prendre » et fiabilisation des ancres de LootButton1..4
    executer_lua!(lua, r#"
        if LootFrame then
            for i = 1, 4 do
                local b = _G["LootButton"..i]
                if b then
                    b:ClearAllPoints()
                    b:SetPoint("TOPLEFT", LootFrame, "TOPLEFT", 24, -80 - (i - 1) * 41)
                end
            end
            if not _G["LootFrameLootAllButton"] then
                local btn = CreateFrame("Button", "LootFrameLootAllButton", LootFrame, "UIPanelButtonTemplate")
                btn:SetSize(96, 22)
                btn:ClearAllPoints()
                btn:SetPoint("BOTTOM", LootFrame, "BOTTOM", 0, 14)
                btn:SetText("Tout prendre")
                btn:SetScript("OnClick", function()
                    local num = GetNumLootItems()
                    for i = 1, num do
                        LootSlot(i)
                    end
                end)
                _G["LootFrameLootAllButton"] = btn
            end
        end
    "#);
    init_infobulle(engine, profile)?;
    Ok(())
}

/// TSK-688 : livres et lettres du client (`ItemTextFrame.xml`).
pub fn init_livre_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    register_wow_file_loader(lua, profile)?;
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        "Interface/FrameXML/UIPanelTemplates.lua",
        "Interface/FrameXML/UIPanelTemplates.xml.lua",
        "Interface/FrameXML/UIParent.lua",
        "Interface/FrameXML/UIParent.xml.lua",
        "Interface/FrameXML/ItemTextFrame.lua",
        "Interface/FrameXML/ItemTextFrame.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    Ok(())
}

pub fn init_banque_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    register_wow_file_loader(lua, profile)?;
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    // TSK-545 : `MAX_GUILDBANK_TABS` vient de `FriendsFrame.lua`, absent de cette famille ; sans lui
    // `GuildBankFrame_OnLoad` (`GuildBankFrame_UpdateTabs`) s'arretait et aucune case n'etait remplie.
    executer_lua!(lua, "MAX_GUILDBANK_TABS = MAX_GUILDBANK_TABS or 6",);
    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        "Interface/FrameXML/UIPanelTemplates.lua",
        "Interface/FrameXML/UIPanelTemplates.xml.lua",
        "Interface/FrameXML/UIParent.lua",
        "Interface/FrameXML/UIParent.xml.lua",
        "Interface/FrameXML/Cooldown.lua",
        "Interface/FrameXML/Cooldown.xml.lua",
        "Interface/FrameXML/ItemButtonTemplate.lua",
        "Interface/FrameXML/ItemButtonTemplate.xml.lua",
        "Interface/FrameXML/MoneyFrame.lua",
        "Interface/FrameXML/MoneyFrame.xml.lua",
        "Interface/FrameXML/BankFrame.xml.lua",
        // TSK-545 : coffre de guilde. Onglets (`CharacterFrameTabButtonTemplate`), texte d'onglet
        // (`ClassTrainerListScrollFrameTemplate`), boites de depot et de retrait d'or (`StaticPopup`).
        "Interface/FrameXML/CharacterFrameTemplates.xml.lua",
        "Interface/FrameXML/ClassTrainerFrameTemplates.xml.lua",
        "Interface/FrameXML/MoneyInputFrame.lua",
        "Interface/FrameXML/MoneyInputFrame.xml.lua",
        "Interface/FrameXML/AutoComplete.lua",
        "Interface/FrameXML/StaticPopup.lua",
        "Interface/FrameXML/StaticPopup.xml.lua",
        "Interface/AddOns/Blizzard_GuildBankUI/Localization.lua",
        "Interface/AddOns/Blizzard_GuildBankUI/Blizzard_GuildBankUI.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    init_infobulle(engine, profile)?;
    // `GuildBankFrame_LoadUI` (`UIParent.lua`) charge l'addon a la demande : il est deja monte.
    executer_lua!(lua, r#"
        Quest3D_MODULES_MONTES = Quest3D_MODULES_MONTES or {}
        Quest3D_MODULES_MONTES["Blizzard_GuildBankUI"] = true
        "#,);
    Ok(())
}

/// Initialise le marchand (`MerchantFrame.xml`, TSK-546).
pub fn init_marchand_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    register_wow_file_loader(lua, profile)?;
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        "Interface/FrameXML/UIPanelTemplates.lua",
        "Interface/FrameXML/UIPanelTemplates.xml.lua",
        "Interface/FrameXML/UIParent.lua",
        "Interface/FrameXML/UIParent.xml.lua",
        "Interface/FrameXML/ItemButtonTemplate.lua",
        "Interface/FrameXML/ItemButtonTemplate.xml.lua",
        "Interface/FrameXML/MoneyFrame.lua",
        "Interface/FrameXML/MoneyFrame.xml.lua",
        "Interface/FrameXML/MerchantFrame.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    init_infobulle(engine, profile)?;
    Ok(())
}

/// TSK-807 : l'ecurie du chasseur (`PetStableFrame`) et ses dependances.
pub fn init_ecurie_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    register_wow_file_loader(lua, profile)?;
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        "Interface/FrameXML/UIPanelTemplates.lua",
        "Interface/FrameXML/UIPanelTemplates.xml.lua",
        "Interface/FrameXML/UIParent.lua",
        "Interface/FrameXML/UIParent.xml.lua",
        "Interface/FrameXML/ItemButtonTemplate.lua",
        "Interface/FrameXML/ItemButtonTemplate.xml.lua",
        "Interface/FrameXML/MoneyFrame.lua",
        "Interface/FrameXML/MoneyFrame.xml.lua",
        "Interface/FrameXML/PetStable.lua",
        "Interface/FrameXML/PetStable.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    init_infobulle(engine, profile)?;
    Ok(())
}

/// Initialise les metiers (`Blizzard_TradeSkillUI`, TSK-547). Dans le client,
/// le module se charge a la demande (`TradeSkillFrame_LoadUI`) ; il est
/// charge ici d'avance, comme celui des talents.
pub fn init_metiers_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    register_wow_file_loader(lua, profile)?;
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        "Interface/FrameXML/UIPanelTemplates.lua",
        "Interface/FrameXML/UIPanelTemplates.xml.lua",
        "Interface/FrameXML/UIDropDownMenu.lua",
        "Interface/FrameXML/UIDropDownMenuTemplates.xml.lua",
        "Interface/FrameXML/UIDropDownMenu.xml.lua",
        "Interface/FrameXML/UIParent.lua",
        "Interface/FrameXML/UIParent.xml.lua",
        "Interface/FrameXML/ItemButtonTemplate.lua",
        "Interface/FrameXML/ItemButtonTemplate.xml.lua",
        "Interface/FrameXML/MoneyFrame.lua",
        "Interface/FrameXML/MoneyFrame.xml.lua",
        // `ClassTrainerListScrollFrameTemplate` et `ClassTrainerSkillButtonTemplate`,
        // dont heritent la liste et les lignes des metiers.
        "Interface/FrameXML/ClassTrainerFrameTemplates.lua",
        "Interface/FrameXML/ClassTrainerFrameTemplates.xml.lua",
        "Interface/AddOns/Blizzard_TradeSkillUI/Localization.lua",
        "Interface/AddOns/Blizzard_TradeSkillUI/Blizzard_TradeSkillUI.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    init_infobulle(engine, profile)?;
    Ok(())
}

/// Initialise la boite aux lettres (`MailFrame.xml`, TSK-548).
pub fn init_courrier_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    register_wow_file_loader(lua, profile)?;
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        "Interface/FrameXML/UIPanelTemplates.lua",
        "Interface/FrameXML/UIPanelTemplates.xml.lua",
        "Interface/FrameXML/UIParent.lua",
        "Interface/FrameXML/UIParent.xml.lua",
        "Interface/FrameXML/ItemButtonTemplate.lua",
        "Interface/FrameXML/ItemButtonTemplate.xml.lua",
        "Interface/FrameXML/MoneyFrame.lua",
        "Interface/FrameXML/MoneyFrame.xml.lua",
        "Interface/FrameXML/MoneyInputFrame.lua",
        "Interface/FrameXML/MoneyInputFrame.xml.lua",
        "Interface/FrameXML/MailFrame.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    init_infobulle(engine, profile)?;
    Ok(())
}

/// Initialise les boites de confirmation (`StaticPopup.xml`, TSK-544). Une
/// autre famille les a peut-etre deja chargees (talents, fiche) : on ne les
/// recree pas, on les exporte seulement.
pub fn init_popups_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    register_wow_file_loader(lua, profile)?;
    if lua.globals().get::<LuaValue>("StaticPopup1").map(|v| !v.is_nil()).unwrap_or(false) {
        return Ok(());
    }
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        "Interface/FrameXML/UIPanelTemplates.lua",
        "Interface/FrameXML/UIPanelTemplates.xml.lua",
        "Interface/FrameXML/UIParent.lua",
        "Interface/FrameXML/UIParent.xml.lua",
        // Meme ordre que la famille des talents (TSK-645) : `AutoComplete`
        // avant `StaticPopup.lua`, l'argent avant les quatre cadres.
        "Interface/FrameXML/AutoComplete.lua",
        "Interface/FrameXML/StaticPopup.lua",
        "Interface/FrameXML/MoneyFrame.lua",
        "Interface/FrameXML/MoneyFrame.xml.lua",
        "Interface/FrameXML/StaticPopup.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    Ok(())
}

/// Initialise le journal des quetes (`QuestLogFrame.xml`, TSK-544 palier 2).
pub fn init_journal_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    register_wow_file_loader(lua, profile)?;
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    lua.load("SlashCmdList = SlashCmdList or {}").exec().map_err(|e| e.to_string())?;
    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        "Interface/FrameXML/GameTooltip.lua",
        "Interface/FrameXML/UIPanelTemplates.lua",
        "Interface/FrameXML/UIPanelTemplates.xml.lua",
        "Interface/FrameXML/UIParent.lua",
        "Interface/FrameXML/UIParent.xml.lua",
        "Interface/FrameXML/ItemButtonTemplate.lua",
        "Interface/FrameXML/ItemButtonTemplate.xml.lua",
        "Interface/FrameXML/MoneyFrame.lua",
        "Interface/FrameXML/MoneyFrame.xml.lua",
        "Interface/FrameXML/HybridScrollFrame.lua",
        "Interface/FrameXML/HybridScrollFrame.xml.lua",
        "Interface/FrameXML/QuestFrameTemplates.lua",
        "Interface/FrameXML/QuestFrameTemplates.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    charger_quest_info(lua, profile);
    // `QuestLog_UpdateMapButton` lit `WatchFrame.showObjectives` a chaque
    // ouverture : le suivi (palier 3) passe avant le journal.
    for fichier in [
        "Interface/FrameXML/QuestPOI.lua",
        "Interface/FrameXML/QuestPOI.xml.lua",
        "Interface/FrameXML/WatchFrame.xml.lua",
        "Interface/FrameXML/QuestLogFrame.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    // Dans le client, `VARIABLES_LOADED` part apres le chargement de tout le
    // FrameXML ; ici il est deja passe quand le suivi nait. Le lui remettre,
    // a lui seul : c'est la qu'il lit son filtre (`trackerFilter`), sans quoi
    // il n'affiche aucune quete de la zone.
    // TSK-573 : le joueur deplace le suivi par son en-tete. Le client 3.3.5
    // n'expose pas ce deplacement mais en connait l'etat (`IsUserPlaced`,
    // respecte par `UIParent_ManageFramePositions`) ; la position est reportee
    // et gardee par `disposition.rs`.
    // `WatchFrame.showObjectives` vient de `WorldMapFrame_OnLoad` (case
    // « objectifs » de la carte, CVar `questPOI`). Tant que la carte n'est pas
    // montee, personne ne le posait, et le suivi ignorait `QUEST_POI_UPDATE`.
    // TSK-752 : Sécurisation de l'initialisation de WatchFrame.
    // Lors de l'initialisation avant le premier layout pass, GetTop() et GetBottom()
    // renvoient nil. WatchFrame_SetWidth appelle WatchFrame_Update qui fait (GetTop() - GetBottom()).
    // On pose directement les CVars et variables de suivi, et on n'appelle WatchFrame_OnEvent
    // que si les bornes géométriques sont déjà résolues.
    if let Err(e) = lua
        .load(
            "if WatchFrame then WatchFrame:SetMovable(true) end
             if WatchFrame and not WorldMapFrame then WatchFrame.showObjectives = GetCVarBool('questPOI') or nil end
             if WatchFrame then
                 WATCHFRAME_SORT_TYPE = tonumber(GetCVar('trackerSorting'))
                 WATCHFRAME_FILTER_TYPE = tonumber(GetCVar('trackerFilter'))
                 local width = GetCVar('watchFrameWidth')
                 if width == '0' then
                     WATCHFRAME_EXPANDEDWIDTH = 204
                     WATCHFRAME_MAXLINEWIDTH = 192
                 else
                     WATCHFRAME_EXPANDEDWIDTH = 306
                     WATCHFRAME_MAXLINEWIDTH = 294
                 end
                 if WatchFrame:GetTop() and WatchFrame:GetBottom() and WatchFrame_OnEvent then
                     WatchFrame_OnEvent(WatchFrame, 'VARIABLES_LOADED')
                 end
             end",
        )
        .exec()
    {
        error!("[gui_host] VARIABLES_LOADED du suivi en echec : {e}");
    }
    // TSK-712 : Désactivation du fondu progressif pour affichage instantané de tout le texte de quête
    executer_lua!(lua, "QUEST_FADING_DISABLE = '1'");
    init_infobulle(engine, profile)?;
    Ok(())
}

/// Initialise le bandeau d'auras du joueur (`BuffFrame.xml`, TSK-541).
pub fn init_buffs_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    register_wow_file_loader(lua, profile)?;
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    lua.load("SlashCmdList = SlashCmdList or {}").exec().map_err(|e| e.to_string())?;
    // Ce que `InterfaceOptionsFrame.lua` pose au chargement des variables
    // (`uvarInfo` : durees masquees par defaut, « 0 ») quand le menu n'est
    // pas monte.
    lua.load(r#"SHOW_BUFF_DURATIONS = SHOW_BUFF_DURATIONS or GetCVar("buffDurations") or "0""#)
        .exec()
        .map_err(|e| e.to_string())?;
    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        "Interface/FrameXML/GameTooltip.lua",
        "Interface/FrameXML/UIPanelTemplates.lua",
        "Interface/FrameXML/UIPanelTemplates.xml.lua",
        "Interface/FrameXML/UIParent.lua",
        "Interface/FrameXML/UIParent.xml.lua",
        "Interface/FrameXML/BuffFrame.lua",
        "Interface/FrameXML/BuffFrame.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    init_infobulle(engine, profile)?;
    Ok(())
}

/// `Minimap.xml` est lu par deux familles (minicarte, et recherche de
/// donjons pour `MiniMapLFGFrame`). Relu, il recreait un second
/// `MinimapCluster` qui remplacait le premier, sans l'horloge ni
/// `GameTimeFrame` rattaches a l'ancien.
fn minicarte_deja_chargee(lua: &Lua) -> bool {
    lua.load("return MinimapCluster ~= nil and not MinimapCluster.__bouche_trou")
        .eval::<bool>()
        .unwrap_or(false)
}

/// Initialise la minicarte (`MinimapCluster`, TSK-541) : la carte, l'horloge
/// de `Blizzard_TimeManager` (`showClock` a 1 par defaut, comme le client) et
/// le bouton jour/nuit de `GameTime.xml`.
pub fn init_minimap_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    register_wow_file_loader(lua, profile)?;
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    lua.load("SlashCmdList = SlashCmdList or {}").exec().map_err(|e| e.to_string())?;
    lua.load(
        r#"for nom, valeur in pairs({ showClock = "1", rotateMinimap = "0", timeMgrUseMilitaryTime = "0",
            timeMgrUseLocalTime = "0", timeMgrAlarmEnabled = "0", timeMgrAlarmTime = "0",
            timeMgrAlarmMessage = "" }) do
            if GetCVar(nom) == nil then SetCVar(nom, valeur) end
        end"#,
    )
    .exec()
    .map_err(|e| e.to_string())?;
    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        "Interface/FrameXML/GameTooltip.lua",
        "Interface/FrameXML/UIPanelTemplates.lua",
        "Interface/FrameXML/UIPanelTemplates.xml.lua",
        "Interface/FrameXML/UIDropDownMenu.lua",
        "Interface/FrameXML/UIDropDownMenuTemplates.xml.lua",
        "Interface/FrameXML/UIDropDownMenu.xml.lua",
        "Interface/FrameXML/UIParent.lua",
        "Interface/FrameXML/UIParent.xml.lua",
        "Interface/FrameXML/GameTime.lua",
        "Interface/FrameXML/GameTime.xml.lua",
        "Interface/FrameXML/Minimap.lua",
        "Interface/FrameXML/Minimap.xml.lua",
        "Interface/AddOns/Blizzard_TimeManager/Localization.lua",
        "Interface/AddOns/Blizzard_TimeManager/Blizzard_TimeManager.lua",
        "Interface/AddOns/Blizzard_TimeManager/Blizzard_TimeManager.xml.lua",
    ] {
        if fichier.contains("/Minimap.") && minicarte_deja_chargee(lua) {
            continue;
        }
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    // Ce que fait `InterfaceOptionsDisplayPanelShowClock_SetFunc` au
    // chargement des variables quand l'horloge est demandee.
    lua.load(r#"if GetCVar("showClock") == "1" and TimeManagerClockButton_Show then TimeManagerClockButton_Show() end"#)
        .exec()
        .map_err(|e| e.to_string())?;
    init_infobulle(engine, profile)?;
    Ok(())
}

/// Initialise la carte du monde (`WorldMapFrame`, TSK-683).
pub fn init_world_map_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    register_wow_file_loader(lua, profile)?;
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        "Interface/FrameXML/GameTooltip.lua",
        "Interface/FrameXML/UIPanelTemplates.lua",
        "Interface/FrameXML/UIPanelTemplates.xml.lua",
        "Interface/FrameXML/UIDropDownMenu.lua",
        "Interface/FrameXML/UIDropDownMenuTemplates.xml.lua",
        "Interface/FrameXML/UIDropDownMenu.xml.lua",
        "Interface/FrameXML/UIParent.lua",
        "Interface/FrameXML/UIParent.xml.lua",
        "Interface/FrameXML/OptionsPanelTemplates.xml.lua",
        "Interface/FrameXML/WorldMapFrameTemplates.lua",
        "Interface/FrameXML/WorldMapFrameTemplates.xml.lua",
        "Interface/FrameXML/WorldMapFrame.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    // TSK-761 : le client natif cree lui-meme la fleche du joueur (`CWorldMap::CreatePlayerArrowFrame`) ;
    // `WorldMapFrame_OnLoad` s'en sert (`PlayerArrowEffectFrame:SetAlpha`) et s'interrompait sans elle.
    // Le cadre est un `Model` dont l'image (`MinimapCarteFleche`) est tournee par l'hote a
    // l'orientation du joueur ; il est rattache a `WorldMapButton` une fois le XML charge.
    lua.load(
        r#"
        PlayerArrowFrame = CreateFrame("Model", "MinimapCarteFleche", UIParent)
        PlayerArrowFrame:SetWidth(40)
        PlayerArrowFrame:SetHeight(40)
        PlayerArrowFrame:Hide()
        PlayerArrowEffectFrame = CreateFrame("Frame", "PlayerArrowEffectFrame", UIParent)
        PlayerArrowEffectFrame:SetWidth(1)
        PlayerArrowEffectFrame:SetHeight(1)
        PlayerArrowEffectFrame:Hide()
        function UpdateWorldMapArrowFrames() end
        function CreateWorldMapArrowFrame(cadre) return cadre end
        function CreatePlayerArrowFrame(cadre) return cadre end
        function ShowWorldMapArrowFrame(afficher)
            if afficher then PlayerArrowFrame:Show() else PlayerArrowFrame:Hide() end
        end
        function PositionWorldMapArrowFrame(point, relatif, point_relatif, x, y)
            PlayerArrowFrame:ClearAllPoints()
            PlayerArrowFrame:SetPoint(point, relatif, point_relatif, x, y)
            Quest3D_CarteFleche = string.format("%d,%d", x or 0, y or 0)
        end
        -- `SetupFullscreenScale` : le mode agrandi tient dans l'ecran.
        function SetupFullscreenScale(cadre)
            local l, h = cadre:GetWidth(), cadre:GetHeight()
            if l and h and l > 0 and h > 0 then
                cadre:SetScale(math.min(UIParent:GetWidth() / l, UIParent:GetHeight() / h))
            end
        end
        "#,
    )
    .exec()
    .map_err(|e| e.to_string())?;
    if let Err(e) = load_compiled_file(lua, "Interface/FrameXML/WorldMapFrame.xml.lua", profile) {
        error!("[gui_host] Chargement de WorldMapFrame.xml.lua en echec : {e}");
    }
    lua.load(
        r#"if WorldMapButton then
            PlayerArrowFrame:SetParent(WorldMapButton)
            PlayerArrowEffectFrame:SetParent(WorldMapButton)
            PlayerArrowFrame:SetFrameLevel(WorldMapButton:GetFrameLevel() + 6)
        end
        -- Sur la carte d'un continent aucune zone n'est choisie : le menu des zones se vide,
        -- au lieu de garder le nom de la zone precedente.
        if WorldMapZoneDropDown_Update then
            local mise_a_jour = WorldMapZoneDropDown_Update
            function WorldMapZoneDropDown_Update()
                mise_a_jour()
                if GetCurrentMapZone() == 0 then UIDropDownMenu_SetText(WorldMapZoneDropDown, "") end
            end
        end"#,
    )
    .exec()
    .map_err(|e| e.to_string())?;
    // Initialise l'état de la zone courante et rafraîchit la carte
    executer_lua!(lua, r#"if WorldMapFrame then
            SetMapToCurrentZone()
            if WorldMapFrame_Update then WorldMapFrame_Update() end
        end"#,);
    init_infobulle(engine, profile)?;
    Ok(())
}


/// Initialise la fenêtre d'inspection de joueur (`InspectFrame` / `Blizzard_InspectUI`, TSK-663).
pub fn init_inspect_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    register_wow_file_loader(lua, profile)?;
    load_compiled_file(lua, "Interface/FrameXML/Constants.lua", profile)?;
    load_compiled_file(lua, "Interface/FrameXML/GlobalStrings.lua", profile)?;
    lua.load("SlashCmdList = SlashCmdList or {}").exec().map_err(|e| e.to_string())?;

    for fichier in [
        "Interface/FrameXML/Fonts.lua",
        "Interface/FrameXML/Fonts.xml.lua",
        "Interface/FrameXML/FontStyles.lua",
        "Interface/FrameXML/FontStyles.xml.lua",
        "Interface/FrameXML/BasicControls.lua",
        "Interface/FrameXML/GameTooltip.lua",
        "Interface/FrameXML/UIPanelTemplates.lua",
        "Interface/FrameXML/UIPanelTemplates.xml.lua",
        "Interface/FrameXML/UIParent.lua",
        "Interface/FrameXML/UIParent.xml.lua",
        "Interface/FrameXML/ItemButtonTemplate.lua",
        "Interface/FrameXML/ItemButtonTemplate.xml.lua",
        "Interface/FrameXML/CharacterFrameTemplates.lua",
        "Interface/FrameXML/CharacterFrameTemplates.xml.lua",
        "Interface/FrameXML/TalentFrameTemplates.lua",
        "Interface/FrameXML/TalentFrameTemplates.xml.lua",
        "Interface/FrameXML/TalentFrameBase.lua",
        "Interface/FrameXML/PVPFrame.lua",
        "Interface/FrameXML/PVPFrameTemplates.lua",
        "Interface/FrameXML/PVPFrameTemplates.xml.lua",
        // Module Blizzard_InspectUI : InspectFrame doit exister avant ses sous-cadres enfants
        "Interface/AddOns/Blizzard_InspectUI/Blizzard_InspectUI.lua",
        "Interface/AddOns/Blizzard_InspectUI/Blizzard_InspectUI.xml.lua",
        "Interface/AddOns/Blizzard_InspectUI/InspectPaperDollFrame.lua",
        "Interface/AddOns/Blizzard_InspectUI/InspectPaperDollFrame.xml.lua",
        "Interface/AddOns/Blizzard_InspectUI/InspectPVPFrame.lua",
        "Interface/AddOns/Blizzard_InspectUI/InspectPVPFrame.xml.lua",
        "Interface/AddOns/Blizzard_InspectUI/InspectTalentFrame.lua",
        "Interface/AddOns/Blizzard_InspectUI/InspectTalentFrame.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }
    init_infobulle(engine, profile)?;

    // Déclarer Blizzard_InspectUI dans Quest3D_MODULES_MONTES
    executer_lua!(lua, r#"
        Quest3D_MODULES_MONTES = Quest3D_MODULES_MONTES or {}
        Quest3D_MODULES_MONTES["Blizzard_InspectUI"] = true
        IsAddOnLoaded = IsAddOnLoaded or function(nom)
            return Quest3D_MODULES_MONTES[nom] == true
        end
        LoadAddOn = LoadAddOn or function(nom)
            if Quest3D_MODULES_MONTES[nom] then return true, nil end
            return false, "DISABLED"
        end
        "#,);

    Ok(())
}

/// Initialise la famille GlueXML : les ecrans d'avant-jeu (connexion, liste des
/// royaumes, selection et creation de personnage) (TSK-519).
///
/// L'ordre de chargement est celui de `Interface\GlueXML\GlueXML.toc` du client
/// 3.3.5a, lu depuis les MPQ : il declare ses dependances mieux qu'une liste
/// reconstituee a la main. Seuls les `.xml` du TOC sont cites ici, leurs `.lua`
/// compagnons partant par `__WOW_LOAD_FILE__` depuis le prologue de chaque
/// `.xml.lua` compile.
pub fn init_glue_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    let lua = &engine.lua;
    // TSK-1419 : le GlueXML se charge dans le budget d'un chargement.
    let _entree = quest3d_lua::budget::Entree::ouvrir(lua, quest3d_lua::budget::GenreEntree::Chargement);
    register_wow_file_loader(lua, profile)?;
    // TSK-1184 : `GetBuildInfo` a cinq retours de l'avant-jeu (l'`OnLoad` d'`AccountLogin` echouait).
    quest3d_lua::api::glue::get_build_info_de_l_avant_jeu(lua).map_err(|e| e.to_string())?;
    // `GlueStrings.lua` est la premiere ligne du TOC et n'a pas de XML : tous
    // les libelles des ecrans d'avant-jeu en viennent.
    load_compiled_file(lua, "Interface/GlueXML/GlueStrings.lua", profile)?;

    for fichier in [
        "Interface/GlueXML/GlueFonts.xml.lua",
        "Interface/GlueXML/GlueFontStyles.xml.lua",
        "Interface/GlueXML/GlueLocalization.xml.lua",
        "Interface/GlueXML/GlueBasicControls.xml.lua",
        "Interface/GlueXML/GlueParent.xml.lua",
        "Interface/GlueXML/GlueButtons.xml.lua",
        "Interface/GlueXML/GlueTemplates.xml.lua",
        "Interface/GlueXML/GlueDialog.xml.lua",
        "Interface/GlueXML/GlueDropDownMenu.xml.lua",
        "Interface/GlueXML/GlueSplash.xml.lua",
        "Interface/GlueXML/RealmList.xml.lua",
        "Interface/GlueXML/AddonList.xml.lua",
        // Ecart assume a l'ordre du TOC, qui place `GlueTooltip.xml` et les
        // gabarits d'options apres les trois ecrans. Ici l'`OnLoad` d'un cadre
        // part a sa creation, pendant le chargement : `CharacterCreateTooltip`
        // et `OptionsTooltip` appelaient alors `GlueTooltip_SetFont` et
        // `OptionsTooltip_OnLoad` avant que leur fichier ne soit lu.
        "Interface/GlueXML/GlueTooltip.xml.lua",
        "Interface/GlueXML/OptionsFrameTemplates.xml.lua",
        "Interface/GlueXML/OptionsPanelTemplates.xml.lua",
        // TSK-732 : `OptionsButton` de l'ecran de connexion appelle
        // `OptionsSelectFrame:Show()` ; sans ces fichiers le cadre etait nil.
        "Interface/GlueXML/VideoOptionsFrame.xml.lua",
        "Interface/GlueXML/VideoOptionsPanels.xml.lua",
        "Interface/GlueXML/AudioOptionsFrame.xml.lua",
        "Interface/GlueXML/AudioOptionsPanels.xml.lua",
        "Interface/GlueXML/OptionsSelect.xml.lua",
        // TSK-739 : boutons Cinematiques et Credits de l'ecran de connexion.
        "Interface/GlueXML/MovieFrame.xml.lua",
        "Interface/GlueXML/CreditsFrame.xml.lua",
        "Interface/GlueXML/AccountLogin.xml.lua",
        "Interface/GlueXML/CharacterSelect.xml.lua",
        "Interface/GlueXML/CharacterCreate.xml.lua",
        // `GlueLocalizationPost.xml` clot le TOC ("This Always Runs Last").
        "Interface/GlueXML/GlueLocalizationPost.xml.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            error!("[gui_host] Chargement de {fichier} en echec : {e}");
        }
    }

    // TSK-519 : nos trois reglages (serveur, port, provenance des assets)
    // viennent APRES la chaine de Blizzard, en s'ajoutant a `AccountLoginUI`
    // plutot qu'en modifiant son Lua. Le fichier est embarque dans le binaire :
    // c'est du code de l'hote, pas un artefact compile depuis le client, et il
    // ne doit dependre ni du profil ni de `BEVY_ASSET_ROOT`.
    // TSK-740 : repond tout de suite a `MovieFrame:StartMovie` (ffmpeg et fichier
    // presents ?), avant que le lecteur ne demarre.
    lua.globals()
        .set(
            "Quest3D_MovieAvailable",
            lua.create_function(|_, chemin: String| Ok(crate::movie_player::resoudre(&chemin).is_some()))
                .map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
    lua.load(include_str!("lua/glue_quest3d_login.lua"))
        .set_name("glue_quest3d_login.lua")
        .exec()
        .map_err(|e| format!("reglages Quest3D de l'ecran de connexion : {e}"))?;

    // TSK-1032 C05 : l'armurerie depuis la selection. L'addon se pose sur `UIParent`, qui
    // n'existe pas avant le jeu : il prend `GlueParent` (exporte avec les ecrans d'avant-jeu).
    // Sans `GameTooltip` ici, ses cases n'ont pas d'infobulle ; la vue vient du cache.
    // Le moteur a deja un `UIParent` de base, hors des racines exportees : on le remplace le
    // temps du chargement (l'addon s'y ancre a sa creation), puis on le remet.
    lua.load("Quest3D_UIParentAvantJeu = UIParent UIParent = GlueParent").exec().map_err(|e| e.to_string())?;
    if let Err(e) = load_compiled_file(lua, "Interface/AddOns/Quest3D_Armory/Quest3D_Armory.lua", profile) {
        error!("[gui_host] armurerie dans l'avant-jeu : {e}");
    }
    lua.load("UIParent = Quest3D_UIParentAvantJeu Quest3D_UIParentAvantJeu = nil").exec().map_err(|e| e.to_string())?;

    Ok(())
}

/// Initialise l'ensemble du HUD de jeu (MainMenuBar, PlayerFrame, TargetFrame, CastingBarFrame, GameMenuFrame, etc.)
pub fn init_hud_lua(engine: &LuaEngine, profile: &str) -> Result<(), String> {
    // Chaque `.xml.lua` charge son `.lua` compagnon par ce hook. Seule la
    // synchronisation des sacs l'enregistrait, et elle passe après : les scripts
    // de `ItemButtonTemplate`, `MainMenuBarBagButtons` et `MainMenuBarMicroButtons`
    // étaient donc absents, d'où `BagSlotButton_OnEnter` et consorts introuvables
    // au survol.
    register_wow_file_loader(&engine.lua, profile)?;
    init_player_frame_lua(engine, profile)?;
    init_target_frame_lua(engine, profile)?;
    init_casting_bar_frame_lua(engine, profile)?;
    init_action_bars_lua(engine, profile)?;
    init_game_menu_lua(engine, profile)?;
    init_video_options_lua(engine, profile)?;
    Ok(())
}

/// Initialise une famille spécifique d'interface dans l'environnement Lua (TSK-538 / DEC-030)
/// Retour du 28/09 (erreurs au demarrage) : constantes et fonctions que le
/// FrameXML d'une famille emprunte au fichier d'une autre, jamais charge.
/// Une fois par moteur : les `.lua` du client qui ne creent pas de cadres.
fn socle_commun(engine: &LuaEngine, profile: &str) {
    let lua = &engine.lua;
    if lua.globals().get::<Option<bool>>("__QUEST3D_SOCLE__").ok().flatten() == Some(true) {
        return;
    }
    for fichier in [
        // MAX_PARTY_MEMBERS, HidePartyFrame, ShowPartyFrame.
        "Interface/FrameXML/PartyMemberFrame.lua",
        // MAX_BATTLEFIELD_QUEUES.
        "Interface/FrameXML/BattlefieldFrame.lua",
        // Localize, LocalizeFrames (vides en enUS), appeles a VARIABLES_LOADED.
        "Interface/FrameXML/Localization.lua",
        // CastingBarFrame_OnLoad : la barre de l'hotel des ventes et celle du
        // familier en heritent, parfois montees avant la famille CastingBar.
        "Interface/FrameXML/CastingBarFrame.lua",
    ] {
        if let Err(e) = load_compiled_file(lua, fichier, profile) {
            warn!("[gui_host] socle commun : {fichier} en echec : {e}");
        }
    }
    // Sans cadres de groupe montes, masquer ou montrer le groupe ne touche rien
    // (`RaidFrame_OnLoad` appelle `HidePartyFrame`, qui indexe `PartyMemberFrame1`).
    executer_lua!(lua, r#"
            local cacher, montrer = HidePartyFrame, ShowPartyFrame
            HidePartyFrame = function(...) if PartyMemberFrame1 and cacher then return cacher(...) end end
            ShowPartyFrame = function(...) if PartyMemberFrame1 and montrer then return montrer(...) end end
        "#,);
    if let Err(e) = lua.globals().set("__QUEST3D_SOCLE__", true) {
        journaliser_erreur_lua("init_hud_lua / __QUEST3D_SOCLE__", &e);
    }
}

pub fn init_ui_family(engine: &LuaEngine, family: UiFamily, profile: &str) -> Result<(), String> {
    // TSK-1419 : une famille FrameXML se charge dans le budget d'un chargement.
    let _entree = quest3d_lua::budget::Entree::ouvrir(&engine.lua, quest3d_lua::budget::GenreEntree::Chargement);
    // Même raison que dans `init_hud_lua` : sans ce hook, les `.xml.lua` sautent
    // silencieusement le chargement de leur `.lua` compagnon.
    register_wow_file_loader(&engine.lua, profile)?;
    socle_commun(engine, profile);
    match family {
        UiFamily::Bags => init_container_frame_lua(engine, profile),
        UiFamily::PlayerFrame => init_player_frame_lua(engine, profile),
        UiFamily::TargetFrame => init_target_frame_lua(engine, profile),
        UiFamily::Party => init_party_lua(engine, profile),
        UiFamily::CastingBar => init_casting_bar_frame_lua(engine, profile),
        UiFamily::ActionBars => init_action_bars_lua(engine, profile),
        UiFamily::GameMenu => {
            init_game_menu_lua(engine, profile)?;
            init_video_options_lua(engine, profile)?;
            init_options_du_menu_lua(engine, profile)
        }
        UiFamily::VideoOptions => init_video_options_lua(engine, profile),
        UiFamily::Character => init_character_lua(engine, profile),
        UiFamily::Talents => init_talent_lua(engine, profile),
        UiFamily::Spellbook => init_spellbook_lua(engine, profile),
        UiFamily::LFD => init_lfd_lua(engine, profile),
        UiFamily::Taxi => init_taxi_lua(engine, profile),
        UiFamily::Auction => init_auction_lua(engine, profile),
        UiFamily::PVP => init_pvp_lua(engine, profile),
        UiFamily::Trade => init_trade_lua(engine, profile),
        UiFamily::Inspect => init_inspect_lua(engine, profile),
        UiFamily::Social => init_social_lua(engine, profile),
        UiFamily::Dialogue => init_dialogue_lua(engine, profile),
        UiFamily::Quest => init_journal_lua(engine, profile),
        UiFamily::Popups => init_popups_lua(engine, profile),
        UiFamily::Bank => init_banque_lua(engine, profile),
        UiFamily::Merchant => init_marchand_lua(engine, profile),
        UiFamily::Stable => init_ecurie_lua(engine, profile),
        UiFamily::TradeSkill => init_metiers_lua(engine, profile),
        UiFamily::Mail => init_courrier_lua(engine, profile),
        UiFamily::Loot => init_butin_lua(engine, profile),
        UiFamily::ItemText => init_livre_lua(engine, profile),
        UiFamily::Minimap => init_minimap_lua(engine, profile),
        UiFamily::Buffs => init_buffs_lua(engine, profile),
        UiFamily::Chat => init_chat_lua(engine, profile),
        UiFamily::WorldMap => init_world_map_lua(engine, profile),
        UiFamily::Calendar => init_calendrier_lua(engine, profile),
        UiFamily::Achievements => init_hauts_faits_lua(engine, profile),
        UiFamily::Registrar => init_charte_lua(engine, profile),
        UiFamily::Armory => init_armurerie_lua(engine, profile),
        UiFamily::DressUp => init_cabine_lua(engine, profile),
        UiFamily::Trainer => init_entraineur_lua(engine, profile),
    }
}

/// Monte une famille Lua dans `GuiState` (TSK-538 / DEC-030)
pub fn mount_ui_family(
    lua: &Lua,
    gui_state: &mut GuiState,
    family: UiFamily,
    screen: Rect,
) -> Result<usize, String> {
    let roots = family.root_frames();
    let sub_arena = build_widget_arena_from_lua(lua, &roots);
    let count = sub_arena.nodes.len();
    merge_lua_sub_arena_into_gui_state(gui_state, sub_arena, &roots, screen);
    Ok(count)
}

/// Démonte proprement une famille Lua de `GuiState` sans impacter les autres sous-arbres (TSK-538 / DEC-030)
pub fn unmount_ui_family(
    gui_state: &mut GuiState,
    family: UiFamily,
    screen: Rect,
) -> usize {
    let roots = family.root_frames();
    let before = gui_state.arena.nodes.len();
    remove_lua_sub_arena_from_gui_state(gui_state, &roots, screen);
    before.saturating_sub(gui_state.arena.nodes.len())
}

/// Remise à zéro complète de session UI (TSK-538 / DEC-030)
pub fn reset_ui_session(
    engine: &LuaEngine,
    gui_state: &mut GuiState,
    registry: &mut UiFamilyRegistry,
    screen: Rect,
) {
    // 1. Démonter toutes les familles montées
    let mounted = registry.mounted_families.clone();
    for fam in mounted {
        unmount_ui_family(gui_state, fam, screen);
    }
    registry.mounted_families.clear();

    // 2. Vider les files d'attente d'intentions et commandes
    {
        let mut state = engine.state.write();
        state.pending_casts.clear();
        state.pending_actions.clear();
        state.pending_item_moves.clear();
        state.pending_item_splits.clear();
        state.pending_item_unequips.clear();
        state.pending_item_equips.clear();
        state.pending_equip_swaps.clear();
        state.pending_item_uses.clear();
        state.pending_played_sounds.clear();
        state.pending_chat_messages.clear();
        state.cursor_item = None;
        state.cursor_bag_slot = None;
        state.cursor_equipped_slot = None;
        state.cursor_split_count = None;
    }
}

/// Helper pour convertir class_id en nom de classe WoW et type d'énergie
pub fn get_class_name(class_id: u8) -> (&'static str, u8) {
    match class_id {
        1 => ("WARRIOR", 1),    // Rage
        2 => ("PALADIN", 0),    // Mana
        3 => ("HUNTER", 0),     // Mana (3.3.5a)
        4 => ("ROGUE", 3),      // Energy
        5 => ("PRIEST", 0),     // Mana
        6 => ("DEATHKNIGHT", 6), // Runic Power
        7 => ("SHAMAN", 0),     // Mana
        8 => ("MAGE", 0),       // Mana
        9 => ("WARLOCK", 0),    // Mana
        11 => ("DRUID", 0),     // Mana (base)
        _ => ("WARRIOR", 1),
    }
}

/// Nom localise (enUS) de la race, tel que le renvoie `UnitRace` en premier retour.
fn nom_de_race(id: u8) -> &'static str {
    match id {
        1 => "Human",
        2 => "Orc",
        3 => "Dwarf",
        4 => "Night Elf",
        5 => "Undead",
        6 => "Tauren",
        7 => "Gnome",
        8 => "Troll",
        10 => "Blood Elf",
        11 => "Draenei",
        _ => "Human",
    }
}

/// Helper pour convertir race_id en nom de race WoW
pub fn get_race_name(race_id: u8) -> &'static str {
    match race_id {
        1 => "HUMAN",
        2 => "ORC",
        3 => "DWARF",
        4 => "NIGHTELF",
        5 => "SCOURGE",
        6 => "TAUREN",
        7 => "GNOME",
        8 => "TROLL",
        10 => "BLOODELF",
        11 => "DRAENEI",
        _ => "HUMAN",
    }
}

/// Synchronise l'état du joueur vers le PlayerFrame Lua (TSK-539 / DEC-030)
pub fn sync_game_state_to_lua_player_frame(
    engine: &LuaEngine,
    player_stats: &PlayerStats,
    player_guid: u64,
    player_appearance: Option<&crate::net_movement::LocalPlayerAppearance>,
    is_dead: bool,
) -> Result<bool, String> {
    let mut changed = false;
    let mut forme_changee = false;
    {
        let mut st = engine.state.write();
        if st.player.guid != player_guid {
            st.player.guid = player_guid;
            st.player.exists = player_guid != 0;
            changed = true;
        }
        if let Some(app) = player_appearance {
            // `UnitData::default` porte `class_id: 1` sans `power_type` de guerrier : un guerrier ne
            // changeait donc jamais de classe et gardait le mana. Un nouveau personnage force la relecture.
            let nouveau_personnage = st.player.name != app.name;
            if nouveau_personnage {
                // TSK-1134 : le client recharge l'interface a chaque entree en jeu ; ici le moteur est garde,
                // donc les fenetres de discussion (journal de combat compris) gardaient le personnage precedent.
                let precedent = !st.player.name.is_empty();
                st.player.name = app.name.clone();
                changed = true;
                if precedent {
                    drop(st);
                    if let Err(e) = engine.lua.load(VIDER_LES_DISCUSSIONS).exec() {
                        warn!("[gui_host] discussions non videes : {e}");
                    }
                    st = engine.state.write();
                }
            }
            if st.player.class_id != app.class || nouveau_personnage {
                let (cls_name, p_type) = get_class_name(app.class);
                st.player.class_id = app.class;
                let _ = cls_name;
                st.player.class_name = nom_de_classe(app.class).into();
                st.player.power_type = p_type;
                changed = true;
            }
            if st.player.race_id != app.race {
                st.player.race_id = app.race;
                st.player.race_name = nom_de_race(app.race).into();
                changed = true;
            }
        }
        if let Some(h) = player_stats.health {
            if st.player.health != h {
                st.player.health = h;
                changed = true;
            }
        }
        if let Some(mh) = player_stats.max_health {
            if st.player.max_health != mh {
                st.player.max_health = mh;
                changed = true;
            }
        }
        if let Some(p) = player_stats.power {
            if st.player.power != p {
                st.player.power = p;
                changed = true;
            }
        }
        if let Some(mp) = player_stats.max_power {
            if st.player.max_power != mp {
                st.player.max_power = mp;
                changed = true;
            }
        }
        if let Some(bm) = player_stats.base_mana {
            if st.player.base_mana != bm {
                st.player.base_mana = bm;
                changed = true;
            }
        }
        if let Some(bh) = player_stats.base_health {
            if st.player.base_health != bh {
                st.player.base_health = bh;
                changed = true;
            }
        }
        // TSK-1093 : `IsMounted()`.
        st.joueur_monte = player_stats.mount_display_id.is_some_and(|d| d != 0);
        // TSK-811 : le coût réel des sorts dépend de ceci ; pas de réexport de l'interface.
        let mut couts = player_stats.couts.clone();
        couts.vitesse_arme_ms = player_stats.base_attack_time[0].unwrap_or(0);
        couts.forme = player_stats.forme.unwrap_or(0);
        if st.contexte_de_cout != couts {
            forme_changee = st.contexte_de_cout.forme != couts.forme;
            st.contexte_de_cout = couts;
        }
        if let Some(lvl) = player_stats.level {
            if st.player.level != lvl {
                st.player.level = lvl;
                changed = true;
            }
        }
        if st.player.is_dead != is_dead {
            st.player.is_dead = is_dead;
            changed = true;
        }
    }

    // TSK-1067 / TSK-1069 : changement de forme : bouton actif de la barre des formes et page de
    // la barre d'action (`BonusActionBarFrame`), comme le client.
    if forme_changee {
        declencher_evenement_lua(engine, "sync_game_state_to_lua_player_frame", "UPDATE_SHAPESHIFT_FORM", &[]);
        declencher_evenement_lua(engine, "sync_game_state_to_lua_player_frame", "UPDATE_BONUS_ACTIONBAR", &[]);
        declencher_evenement_lua(engine, "sync_game_state_to_lua_player_frame", "ACTIONBAR_PAGE_CHANGED", &[]);
    }
    if changed {
        declencher_evenement_lua(engine, "sync_game_state_to_lua_player_frame", "UNIT_HEALTH", &["player"]);
        declencher_evenement_lua(engine, "sync_game_state_to_lua_player_frame", "UNIT_MAXHEALTH", &["player"]);
        declencher_evenement_lua(engine, "sync_game_state_to_lua_player_frame", "UNIT_MANA", &["player"]);
        declencher_evenement_lua(engine, "sync_game_state_to_lua_player_frame", "UNIT_RAGE", &["player"]);
        declencher_evenement_lua(engine, "sync_game_state_to_lua_player_frame", "UNIT_ENERGY", &["player"]);
        declencher_evenement_lua(engine, "sync_game_state_to_lua_player_frame", "UNIT_RUNIC_POWER", &["player"]);
        declencher_evenement_lua(engine, "sync_game_state_to_lua_player_frame", "UNIT_MAXPOWER", &["player"]);
        declencher_evenement_lua(engine, "sync_game_state_to_lua_player_frame", "UNIT_LEVEL", &["player"]);
        declencher_evenement_lua(engine, "sync_game_state_to_lua_player_frame", "UNIT_NAME_UPDATE", &["player"]);
        if is_dead {
            declencher_evenement_lua(engine, "sync_game_state_to_lua_player_frame", "PLAYER_DEAD", &[]);
        } else {
            declencher_evenement_lua(engine, "sync_game_state_to_lua_player_frame", "PLAYER_ALIVE", &[]);
        }
        executer_script_lua(engine, "sync_game_state_to_lua_player_frame", "if PlayerFrame_Update then PlayerFrame_Update() end if UnitFrame_Update and PlayerFrame then UnitFrame_Update(PlayerFrame) end");
    }

    Ok(changed)
}

/// Synchronise l'état de la cible vers le TargetFrame Lua (TSK-539 / DEC-030)
pub fn sync_game_state_to_lua_target_frame(
    engine: &LuaEngine,
    target_guid: Option<u64>,
    target_unit: Option<&quest3d_lua::UnitData>,
) -> Result<bool, String> {
    let mut changed = false;
    let old_guid = engine.state.read().target.as_ref().map(|u| u.guid);

    if old_guid != target_guid {
        changed = true;
    }

    {
        let mut st = engine.state.write();
        if let Some(guid) = target_guid {
            if let Some(unit) = target_unit {
                // TSK-541 : les auras de la cible sont tenues par
                // `auras_lua` ; l'unite rebatie ici n'en porte pas. Les
                // comparer effacait les auras et signalait un changement a
                // chaque image.
                let mut neuve = unit.clone();
                neuve.auras = st.target.as_ref().filter(|t| t.guid == unit.guid).map(|t| t.auras.clone()).unwrap_or_default();
                if st.target.as_ref() != Some(&neuve) {
                    st.target = Some(neuve);
                    changed = true;
                }
            } else {
                st.target = Some(quest3d_lua::UnitData {
                    guid,
                    name: "Target".into(),
                    exists: true,
                    ..default()
                });
            }
        } else {
            st.target = None;
        }
    }

    if changed {
        declencher_evenement_lua(engine, "sync_game_state_to_lua_target_frame", "PLAYER_TARGET_CHANGED", &[]);
        declencher_evenement_lua(engine, "sync_game_state_to_lua_target_frame", "UNIT_HEALTH", &["target"]);
        declencher_evenement_lua(engine, "sync_game_state_to_lua_target_frame", "UNIT_MAXHEALTH", &["target"]);
        declencher_evenement_lua(engine, "sync_game_state_to_lua_target_frame", "UNIT_MANA", &["target"]);
        declencher_evenement_lua(engine, "sync_game_state_to_lua_target_frame", "UNIT_MAXPOWER", &["target"]);
        declencher_evenement_lua(engine, "sync_game_state_to_lua_target_frame", "UNIT_LEVEL", &["target"]);
        declencher_evenement_lua(engine, "sync_game_state_to_lua_target_frame", "UNIT_NAME_UPDATE", &["target"]);
        executer_script_lua(engine, "sync_game_state_to_lua_target_frame", "if TargetFrame_Update and TargetFrame then TargetFrame_Update(TargetFrame) end if TargetofTarget_Update and TargetFrameToT then TargetofTarget_Update(TargetFrameToT) end");
    }

    Ok(changed)
}

/// Synchronise l'état du CastingBarFrame Lua (TSK-539 / DEC-030 / TSK-711)
pub fn sync_game_state_to_lua_casting_bar(
    engine: &LuaEngine,
    casting: Option<&quest3d_lua::CastingInfo>,
    channeling: Option<&quest3d_lua::CastingInfo>,
) -> Result<bool, String> {
    let mut changed = false;
    let old_casting = engine.state.read().player.casting.clone();
    let old_channeling = engine.state.read().player.channeling.clone();

    let casting_changed = match (&old_casting, &casting) {
        (None, None) => false,
        (Some(o), Some(n)) => o.cast_id != n.cast_id || o.name != n.name,
        _ => true,
    };
    if casting_changed {
        changed = true;
    }

    let channeling_changed = match (&old_channeling, &channeling) {
        (None, None) => false,
        (Some(o), Some(n)) => o.cast_id != n.cast_id || o.name != n.name,
        _ => true,
    };
    if channeling_changed {
        changed = true;
    }

    {
        let mut st = engine.state.write();
        if !casting_changed && casting.is_some() {
            if let Some(mut new_c) = casting.cloned() {
                if let Some(old) = &old_casting {
                    new_c.start_time = old.start_time;
                    new_c.end_time = old.end_time;
                }
                st.player.casting = Some(new_c);
            }
        } else {
            st.player.casting = casting.cloned();
        }

        if !channeling_changed && channeling.is_some() {
            if let Some(mut new_ch) = channeling.cloned() {
                if let Some(old) = &old_channeling {
                    new_ch.start_time = old.start_time;
                    new_ch.end_time = old.end_time;
                }
                st.player.channeling = Some(new_ch);
            }
        } else {
            st.player.channeling = channeling.cloned();
        }
    }

    if changed {
        if casting_changed {
            if let Some(c) = casting {
                declencher_evenement_lua_avec_valeurs(
                    engine,
                    "sync_game_state_to_lua_casting_bar",
                    "UNIT_SPELLCAST_START",
                    LuaMultiValue::from_vec(vec![
                        LuaValue::String(engine.lua.create_string("player").unwrap()),
                        LuaValue::String(engine.lua.create_string(&c.name).unwrap()),
                        LuaValue::String(engine.lua.create_string("").unwrap()),
                        LuaValue::Integer(c.cast_id as _),
                        LuaValue::Integer(c.cast_id as _),
                    ]),
                );
            } else if let Some(old) = &old_casting {
                declencher_evenement_lua_avec_valeurs(
                    engine,
                    "sync_game_state_to_lua_casting_bar",
                    "UNIT_SPELLCAST_STOP",
                    LuaMultiValue::from_vec(vec![
                        LuaValue::String(engine.lua.create_string("player").unwrap()),
                        LuaValue::String(engine.lua.create_string(&old.name).unwrap()),
                        LuaValue::String(engine.lua.create_string("").unwrap()),
                        LuaValue::Integer(old.cast_id as _),
                        LuaValue::Integer(old.cast_id as _),
                    ]),
                );
            }
        }

        if channeling_changed {
            if let Some(ch) = channeling {
                declencher_evenement_lua_avec_valeurs(
                    engine,
                    "sync_game_state_to_lua_casting_bar",
                    "UNIT_SPELLCAST_CHANNEL_START",
                    LuaMultiValue::from_vec(vec![
                        LuaValue::String(engine.lua.create_string("player").unwrap()),
                        LuaValue::String(engine.lua.create_string(&ch.name).unwrap()),
                        LuaValue::String(engine.lua.create_string("").unwrap()),
                        LuaValue::Integer(ch.cast_id as _),
                        LuaValue::Integer(ch.cast_id as _),
                    ]),
                );
            } else if let Some(old_ch) = &old_channeling {
                declencher_evenement_lua_avec_valeurs(
                    engine,
                    "sync_game_state_to_lua_casting_bar",
                    "UNIT_SPELLCAST_CHANNEL_STOP",
                    LuaMultiValue::from_vec(vec![
                        LuaValue::String(engine.lua.create_string("player").unwrap()),
                        LuaValue::String(engine.lua.create_string(&old_ch.name).unwrap()),
                        LuaValue::String(engine.lua.create_string("").unwrap()),
                        LuaValue::Integer(old_ch.cast_id as _),
                        LuaValue::Integer(old_ch.cast_id as _),
                    ]),
                );
            }
        }

        executer_script_lua(engine, "sync_game_state_to_lua_casting_bar", r#"
            if CastingBarFrame and CastingBarFrame_OnEvent then
                if UnitCastingInfo and UnitCastingInfo("player") then
                    CastingBarFrame_OnEvent(CastingBarFrame, "UNIT_SPELLCAST_START", "player")
                elseif UnitChannelInfo and UnitChannelInfo("player") then
                    CastingBarFrame_OnEvent(CastingBarFrame, "UNIT_SPELLCAST_CHANNEL_START", "player")
                else
                    CastingBarFrame_OnEvent(CastingBarFrame, "UNIT_SPELLCAST_STOP", "player")
                end
            end
        "#);
    }

    Ok(changed)
}

/// TSK-613 : `UNIT_SPELLCAST_FAILED` / `_FAILED_QUIET` / `_INTERRUPTED` du joueur, avec les arguments
/// du client 3.3.5 (`unit, spellName, spellRank, castID` ; `castID` = celui d'`UnitCastingInfo`).
pub fn emettre_fins_d_incantation(engine: &LuaEngine, fins: &[crate::spell_mechanics::FinIncantation]) {
    for fin in fins {
        let valeurs = (|| -> LuaResult<LuaMultiValue> {
            Ok(LuaMultiValue::from_vec(vec![
                LuaValue::String(engine.lua.create_string("player")?),
                LuaValue::String(engine.lua.create_string(&fin.nom)?),
                LuaValue::String(engine.lua.create_string("")?),
                LuaValue::Integer(fin.spell_id as _),
                LuaValue::Integer(fin.spell_id as _),
            ]))
        })();
        if let Ok(v) = valeurs {
            declencher_evenement_lua_avec_valeurs(engine, "emettre_fins_d_incantation", fin.motif.evenement(), v);
        }
    }
}

/// Synchronise les barres d'action et les cooldowns vers Lua (TSK-540 / DEC-030)
#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
pub fn sync_game_state_to_lua_action_bars(
    engine: &LuaEngine,
    slots: &[(u32, &str, &str, u32, bool, f32, f32, bool)], // (slot, type, texture, id, is_usable, cd_start, cd_duration, in_range)
) -> Result<bool, String> {
    let mut changed = false;
    {
        let mut st = engine.state.write();
        for &(slot, act_type, tex, id, is_usable, cd_start, cd_duration, in_range) in slots {
            // TSK-991 (essai du 2026-12-03, barre du joueur 2 couverte de « ? ») : une case vide n'a pas
            // d'action. Gardee avec l'icone `INV_Misc_QuestionMark`, `GetActionTexture` la rendait et
            // `ActionButton_Update` (qui ne regarde que la texture) montrait un point d'interrogation.
            if act_type == "empty" {
                if st.action_slots.remove(&slot).is_some() {
                    changed = true;
                }
                continue;
            }
            let entry = st.action_slots.entry(slot).or_default();
            if entry.id != id
                || entry.texture != tex
                || entry.is_usable != is_usable
                || (entry.cooldown_start - cd_start).abs() > 0.001
                || (entry.cooldown_duration - cd_duration).abs() > 0.001
                || entry.is_in_range != in_range
            {
                entry.slot = slot;
                entry.action_type = act_type.to_string();
                entry.id = id;
                entry.texture = tex.to_string();
                entry.is_usable = is_usable;
                entry.cooldown_start = cd_start;
                entry.cooldown_duration = cd_duration;
                entry.is_in_range = in_range;
                changed = true;
            }
        }
    }

    if changed {
        declencher_evenement_lua(engine, "sync_game_state_to_lua_action_bars", "ACTIONBAR_UPDATE_COOLDOWN", &[]);
        declencher_evenement_lua(engine, "sync_game_state_to_lua_action_bars", "ACTIONBAR_UPDATE_USABLE", &[]);
        declencher_evenement_lua_avec_valeurs(engine, "sync_game_state_to_lua_action_bars", "ACTIONBAR_SLOT_CHANGED", LuaMultiValue::from_vec(vec![LuaValue::Integer(0)]));
        executer_script_lua(engine, "sync_game_state_to_lua_action_bars", r#"
            for i = 1, 12 do
                local btn = _G["ActionButton"..i]
                if btn then
                    btn:SetAttribute("showgrid", 1)
                    if ActionButton_Update then
                        ActionButton_Update(btn)
                    end
                    btn:Show()
                end
                -- TSK-795 : les quatre barres supplementaires, meme geste.
                for _, nom in ipairs({"MultiBarBottomLeftButton", "MultiBarBottomRightButton", "MultiBarRightButton", "MultiBarLeftButton"}) do
                    local mb = _G[nom..i]
                    if mb then
                        mb:SetAttribute("showgrid", 1)
                        if ActionButton_Update then ActionButton_Update(mb) end
                        mb:Show()
                    end
                end
            end
        "#);
    }

    Ok(changed)
}

/// Fusionne une sous-arène Lua dans `gui_state.arena` en remplaçant proprement les nœuds
/// portant les noms de racines spécifiés (`root_names`) et en conservant l'intégrité de tous les autres widgets (HUD, etc.).
pub fn merge_lua_sub_arena_into_gui_state(
    gui_state: &mut GuiState,
    sub_arena: WidgetArena,
    root_names: &[&str],
    screen: Rect,
) {
    // TSK-1296 : en jeu Cata, seule l'interface 4.4 entre dans l'arene (DEC-043/044).
    if !crate::hud_cata::fusion_admise(root_names) {
        return;
    }
    let _chrono = crate::profil_systemes::Chrono::demarrer("arene_lua_fusionner");
    let _famille = crate::profil_systemes::Chrono::demarrer_nomme("fusionner:", root_names.first().copied().unwrap_or(""));

    // TSK-1061 : seuls les sous-arbres remplaces sont retires ; rectangles et decoupes des noeuds
    // conserves suivent leur nouvel index sans copie de l'interface entiere.
    let mut rects_conserves = std::mem::take(&mut gui_state.rects);
    let mut decoupes_conservees = std::mem::take(&mut gui_state.decoupes);
    if let Some(table) = retirer_les_sous_arbres(&mut gui_state.arena, root_names) {
        table.renumeroter(&mut rects_conserves);
        table.renumeroter(&mut decoupes_conservees);
    }

    // 3. Injecter la sous-arène
    let offset = gui_state.arena.nodes.len();
    for mut node in sub_arena.nodes {
        node.parent = node.parent.map(|p| p + offset);
        node.children = node.children.iter().map(|&c| c + offset).collect();
        gui_state.arena.push(node);
    }
    for r in sub_arena.roots {
        gui_state.arena.roots.push(r + offset);
    }

    let rects = {
        let _c = crate::profil_systemes::Chrono::demarrer("fusion_solve");
        quest3d_gui::layout::solve_layout_partiel(&gui_state.arena, screen, rects_conserves)
    };
    let _c = crate::profil_systemes::Chrono::demarrer("fusion_decoupe");
    let mut decoupes = decoupes_conservees;
    decoupes.extend(quest3d_gui::layout::rectangles_de_decoupe_depuis(&gui_state.arena, &rects, offset));
    if quest3d_plateforme::env::var_os("QUEST3D_VERIF_FUSION").is_some() {
        let complet = quest3d_gui::layout::solve_layout(&gui_state.arena, screen);
        let ecarts = complet.iter().filter(|(k, v)| rects.get(k) != Some(v)).count();
        if ecarts > 0 {
            bevy::log::warn!("[fusion] {ecarts} rectangles differents du calcul complet sur {}", complet.len());
        }
    }
    gui_state.rects = rects;
    gui_state.decoupes = decoupes;
    gui_state.screen = screen;
    gui_state.dirty = true;
}

/// Retire les nœuds appartenant aux racines `root_names` de `GuiState`
pub fn remove_lua_sub_arena_from_gui_state(
    gui_state: &mut GuiState,
    root_names: &[&str],
    screen: Rect,
) {
    if retirer_les_sous_arbres(&mut gui_state.arena, root_names).is_none() {
        return;
    }

    let arena = gui_state.arena.clone();
    gui_state.load(arena, screen);
}

/// TSK-1061 : correspondance ancien -> nouvel index apres un retrait. Les noeuds places avant le
/// premier noeud retire gardent leur index : seuls ceux d'apres sont decrits.
pub(crate) struct Renumerotation {
    premier: usize,
    apres: Vec<Option<usize>>,
}

impl Renumerotation {
    pub(crate) fn nouvel_index(&self, ancien: usize) -> Option<usize> {
        if ancien < self.premier {
            Some(ancien)
        } else {
            self.apres.get(ancien - self.premier).copied().flatten()
        }
    }

    /// Re-indexe une table par noeud (rectangles, decoupes) en ne touchant que les entrees
    /// placees apres le premier noeud retire.
    fn renumeroter(&self, table: &mut HashMap<usize, Rect>) {
        let mut deplaces = Vec::new();
        for ancien in self.premier..self.premier + self.apres.len() {
            if let Some(r) = table.remove(&ancien) {
                if let Some(nouveau) = self.nouvel_index(ancien) {
                    deplaces.push((nouveau, r));
                }
            }
        }
        table.extend(deplaces);
    }
}

/// TSK-1061 : retire de l'arene les sous-arbres des cadres nommes `root_names`, en place. Les
/// noeuds d'avant le premier retire ne bougent pas : une famille republiee souvent finit en queue
/// d'arene (la fusion l'y remet), et la republier ne coute alors que sa propre taille. `None` si
/// rien n'est retire.
#[allow(clippy::needless_range_loop)] // TSK-1417 : compactage en place : indices de lecture et d'ecriture
fn retirer_les_sous_arbres(arena: &mut WidgetArena, root_names: &[&str]) -> Option<Renumerotation> {
    let n = arena.nodes.len();
    let mut pile: Vec<usize> = arena
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| !node.name.is_empty() && root_names.iter().any(|r| *r == node.name))
        .map(|(i, _)| i)
        .collect();
    if pile.is_empty() {
        return None;
    }
    let mut retire = vec![false; n];
    let mut premier = n;
    while let Some(i) = pile.pop() {
        if i < n && !retire[i] {
            retire[i] = true;
            premier = premier.min(i);
            pile.extend(arena.nodes[i].children.iter().copied());
        }
    }
    let mut apres = vec![None; n - premier];
    let mut k = premier;
    for i in premier..n {
        if !retire[i] {
            apres[i - premier] = Some(k);
            k += 1;
        }
    }
    let table = Renumerotation { premier, apres };

    // Noms des noeuds retires (seulement s'ils designent ce noeud-la), puis compaction en place.
    for i in premier..n {
        if retire[i] {
            let nom = &arena.nodes[i].name;
            if !nom.is_empty() && arena.by_name.get(nom.as_str()) == Some(&i) {
                arena.by_name.remove(nom.as_str());
            }
        }
    }
    let mut ecriture = premier;
    for lecture in premier..n {
        if retire[lecture] {
            continue;
        }
        if ecriture != lecture {
            arena.nodes.swap(ecriture, lecture);
            let nom = &arena.nodes[ecriture].name;
            if !nom.is_empty() {
                if let Some(v) = arena.by_name.get_mut(nom.as_str()) {
                    if *v == lecture {
                        *v = ecriture;
                    }
                }
            }
        }
        ecriture += 1;
    }
    arena.nodes.truncate(ecriture);

    // Liens parent / enfants : seuls ceux qui pointent apres le premier retire changent.
    for node in &mut arena.nodes {
        if let Some(p) = node.parent {
            if p >= premier {
                node.parent = table.nouvel_index(p);
            }
        }
        if node.children.iter().any(|&c| c >= premier) {
            node.children.retain(|&c| table.nouvel_index(c).is_some());
            for c in &mut node.children {
                *c = table.nouvel_index(*c).unwrap_or(*c);
            }
        }
    }
    arena.roots.retain(|&r| table.nouvel_index(r).is_some());
    for r in &mut arena.roots {
        *r = table.nouvel_index(*r).unwrap_or(*r);
    }
    Some(table)
}

/// Sous-arbre en ordre de parcours (racine, puis enfants dans l'ordre).
fn sous_arbre_ordonne(arena: &WidgetArena, idx: usize, sortie: &mut Vec<usize>) {
    if idx < arena.nodes.len() {
        sortie.push(idx);
        for &enfant in &arena.nodes[idx].children {
            sous_arbre_ordonne(arena, enfant, sortie);
        }
    }
}

/// TSK-1061 : decale en place un cadre ancre par un seul point sur l'ecran (plaque de nom) de
/// `ancienne` a `nouvelle` (coordonnees passees a `SetPoint`, y vers le haut), lui et tout son
/// sous-arbre, sans reconstruire depuis Lua. Faux si le cadre n'a pas la forme attendue : la
/// reconstruction complete prend alors le relais.
pub fn decaler_le_cadre(gui_state: &mut GuiState, nom: &str, ancienne: (f32, f32), nouvelle: (f32, f32)) -> bool {
    let Some(&idx) = gui_state.arena.by_name.get(nom) else { return false };
    let (dx, dy) = (nouvelle.0 - ancienne.0, nouvelle.1 - ancienne.1);
    if dx == 0.0 && dy == 0.0 {
        return true;
    }
    let [ancre] = gui_state.arena.nodes[idx].anchors.as_mut_slice() else { return false };
    // Le pont multiplie le decalage par l'echelle heritee (echelle de l'interface) et peut
    // retourner l'axe vertical : on retrouve ces facteurs sur l'ancre en place.
    if ancienne.0.abs() < 1.0 || ancienne.1.abs() < 1.0 {
        return false;
    }
    let (kx, ky) = (ancre.offset_x / ancienne.0, ancre.offset_y / ancienne.1);
    if kx <= 0.0 || ((ky.abs() - kx) / kx).abs() > 0.01 {
        return false;
    }
    let (ddx, ddy) = (kx * dx, ky * dy);
    ancre.offset_x += ddx;
    ancre.offset_y += ddy;
    let mut sous_arbre = Vec::new();
    sous_arbre_ordonne(&gui_state.arena, idx, &mut sous_arbre);
    for i in sous_arbre {
        if let Some(r) = gui_state.rects.get_mut(&i) {
            r.x += ddx;
            r.y += ddy;
        }
    }
    gui_state.marquer_sale(idx);
    true
}

/// TSK-692 -- met a jour en place les noeuds d'une famille deja fusionnee,
/// quand sa structure n'a pas change : champs et rectangles recopies, indices
/// et parente conserves. La fusion complete clone toute l'arene (~21 000
/// noeuds) et en refait la disposition : impossible a chaque image pour des
/// plaques de nom qui suivent la camera. Rend `false` si la structure differe
/// (l'appelant fusionne alors normalement).
pub fn mettre_a_jour_en_place(gui_state: &mut GuiState, sous: &WidgetArena, racines: &[&str]) -> bool {
    let mut paires = Vec::new();
    for nom in racines {
        let (Some(&existant), Some(&nouveau)) = (gui_state.arena.by_name.get(*nom), sous.by_name.get(*nom)) else {
            return false;
        };
        let (mut a, mut b) = (Vec::new(), Vec::new());
        sous_arbre_ordonne(&gui_state.arena, existant, &mut a);
        sous_arbre_ordonne(sous, nouveau, &mut b);
        if a.len() != b.len()
            || a.iter().zip(&b).any(|(x, y)| {
                gui_state.arena.nodes[*x].name != sous.nodes[*y].name || gui_state.arena.nodes[*x].kind != sous.nodes[*y].kind
            })
        {
            return false;
        }
        paires.extend(a.into_iter().zip(b));
    }
    let rects = quest3d_gui::solve_layout(sous, gui_state.screen);
    // TSK-1061 : seuls ces sous-arbres sont a redessiner.
    let racines_existantes: Vec<usize> = racines.iter().filter_map(|nom| gui_state.arena.by_name.get(*nom).copied()).collect();
    for (existant, nouveau) in paires {
        let ancien = &gui_state.arena.nodes[existant];
        let mut noeud = sous.nodes[nouveau].clone();
        noeud.parent = ancien.parent;
        noeud.children = ancien.children.clone();
        gui_state.arena.nodes[existant] = noeud;
        match rects.get(&nouveau) {
            Some(r) => {
                gui_state.rects.insert(existant, *r);
            }
            None => {
                gui_state.rects.remove(&existant);
            }
        }
    }
    for r in racines_existantes {
        gui_state.marquer_sale(r);
    }
    true
}

#[allow(dead_code)] // TSK-1417 : sans appelant aujourd'hui (recursive), conservee
fn collect_subtree_indices(arena: &WidgetArena, idx: usize, collected: &mut HashSet<usize>) {
    if idx < arena.nodes.len() && collected.insert(idx) {
        for &child in &arena.nodes[idx].children {
            collect_subtree_indices(arena, child, collected);
        }
    }
}

/// Synchronise l'état confirmé des sacs (sac à dos 0 et sacs équipés 1..4) et de l'argent de jeu vers l'environnement Lua
/// Déclenche `BAG_UPDATE(id)` et `PLAYER_MONEY` uniquement si les données changent (TSK-528 / TSK-531).
pub fn sync_game_state_to_lua_bags(
    engine: &LuaEngine,
    player_stats: &PlayerStats,
    bags_config: &mut BagsUiConfig,
    item_cache: &HashMap<u64, (u32, String, u32, bool)>, // GUID -> (item_id, icon_path, count, locked)
    name_cache: &crate::net_entities::NameCache,
) -> Result<bool, String> {
    let mut changed = false;
    let current_money = player_stats.coinage.unwrap_or(0);
    if bags_config.last_synced_money != Some(current_money) {
        engine.state.write().money = current_money;
        engine.fire_event("PLAYER_MONEY", &[]).map_err(|e| e.to_string())?;
        bags_config.last_synced_money = Some(current_money);
        changed = true;
    }
    for bag_idx in 0..=12 {
        // TSK-545 : 5..=11 sacs de banque, 12 la banque (cle `SAC_BANQUE`).
        let owner = match bag_idx {
            0 | 12 => 0,
            1..=4 => player_stats.bag_items[bag_idx - 1].unwrap_or(0),
            _ => player_stats.bank_bag_items[bag_idx - 5].unwrap_or(0),
        };
        let cle = if bag_idx == 12 { quest3d_lua::state::SAC_BANQUE } else { bag_idx as u32 };
        let present = bag_idx == 0 || bag_idx == 12 || owner != 0;
        let guids: Vec<u64> = if bag_idx == 0 {
            player_stats.backpack_items.iter().map(|g| g.unwrap_or(0)).collect()
        } else if bag_idx == 12 {
            player_stats.bank_items.iter().map(|g| g.unwrap_or(0)).collect()
        } else if present {
            let size = name_cache.container_num_slots.get(&owner).copied().unwrap_or(0).min(36) as usize;
            (0..size).map(|i| name_cache.container_slots.get(&owner)
                .and_then(|s| s.get(i)).copied().flatten().unwrap_or(0)).collect()
        } else { Vec::new() };
        let contents = present.then(|| (owner, guids.iter().map(|&g| {
            let brut = item_cache.get(&g).cloned();
            let fiche = brut.as_ref().and_then(|(id, ..)| name_cache.items.get(id)).cloned();
            // TSK-632 : la durabilite appartient a l'exemplaire. Le modele ne
            // donne que le maximum, et sert de secours quand la mise a jour
            // d'objet ne l'a pas porte.
            let durabilite = name_cache
                .item_guid_to_durability
                .get(&g)
                .or_else(|| name_cache.item_guid_to_durability.get(&(g & 0xFFFF_FFFF)))
                .copied()
                .and_then(|(courante, max)| {
                    max.or_else(|| fiche.as_ref().and_then(|f| f.max_durability))
                        .map(|m| (courante, m))
                });
            (g, brut, fiche, durabilite)
        }).collect::<Vec<_>>()));
        if bags_config.last_synced_contents[bag_idx] == contents { continue; }
        // TSK-578 : un sac équipé n'apparaît ni dans la barre des sacs ni à
        // l'ouverture. Trois choses peuvent manquer — le GUID du porteur, sa
        // taille annoncée, son contenu — et rien ne les distingue de l'extérieur.
        if (1..=4).contains(&bag_idx) {
            // `info` et non `debug` : les essais se font en lançant le binaire tel
            // quel, sans `QUEST3D_LOG`. Une trace de diagnostic qui n'apparaît pas
            // dans le journal du joueur ne diagnostique rien. Elle ne sort qu'au
            // changement de contenu d'un sac, pas à chaque image.
            info!(
                "[gui_host] Sac {bag_idx} : porteur={owner:#x}, taille annoncée={:?}, {} case(s) lues",
                name_cache.container_num_slots.get(&owner),
                guids.len()
            );
        }
        {
            let mut state = engine.state.write();
            if let Some((_, entries)) = &contents {
                let items = entries.iter().map(|(guid, data, fiche, durabilite)| {
                    if *guid == 0 { return None; }
                    let (id, icon, count, locked) = data.clone().unwrap_or((0,
                        "Interface\\Icons\\INV_Misc_QuestionMark".into(), 0, false));
                    // TSK-632 : le nom du modele des qu'il est connu. « Item 6948 »
                    // reste la seule chose honnete a montrer avant sa reponse.
                    let nom = match fiche {
                        Some(f) => f.name.clone(),
                        None if id == 0 => "Chargement...".into(),
                        None => format!("Item {id}"),
                    };
                    Some(quest3d_lua::ItemData {
                        id, name: nom, icon, count, is_locked: locked,
                        quality: fiche.as_ref().map(|f| f.quality as u32).unwrap_or(1),
                        item_level: fiche.as_ref().and_then(|f| f.item_level),
                        required_level: fiche.as_ref().and_then(|f| f.required_level),
                        durability: *durabilite,
                        stats: fiche.as_ref().map(|f| f.stats.clone()).unwrap_or_default(),
                    })
                }).collect();
                state.bags.insert(cle, items);
            } else { state.bags.remove(&cle); }
        }
        if bag_idx == 12 {
            // La banque n'a pas de `BAG_UPDATE` : `BankFrame` suit
            // `PLAYERBANKSLOTS_CHANGED`, une case a la fois.
            for case in 1..=28 {
                engine.fire_event_with_values("PLAYERBANKSLOTS_CHANGED", LuaMultiValue::from_vec(vec![LuaValue::Integer(case)]))
                    .map_err(|e| e.to_string())?;
            }
        } else {
            // Numeric bag IDs, after committing the snapshot. Propagate errors and retry next sync.
            engine.fire_event_with_values("BAG_UPDATE", LuaMultiValue::from_vec(vec![LuaValue::Integer(bag_idx as _)]))
                .map_err(|e| e.to_string())?;
        }
        if (5..=11).contains(&bag_idx) {
            engine.fire_event("PLAYERBANKBAGSLOTS_CHANGED", &[]).map_err(|e| e.to_string())?;
        }
        // TSK-578 : le sac équipé reste invisible alors que l'état le connaît. La
        // chaîne complète passe en test mais échoue en jeu ; seul le bout de
        // chaîne réel — ce que le bouton porte après l'événement — distingue un
        // `BAG_UPDATE` non reçu d'une icône posée mais non exportée.
        if (1..=4).contains(&bag_idx) {
            let n = bag_idx - 1;
            let probe = engine.lua.load(format!(r#"
                local b = _G["CharacterBag{n}Slot"]
                if not b then return "bouton absent" end
                local icon = _G["CharacterBag{n}SlotIconTexture"]
                return string.format("bouton visible=%s id=%s ; icone=%s visible=%s texture=%s",
                    tostring(b:IsShown()), tostring(b:GetID()),
                    tostring(icon ~= nil),
                    tostring(icon and icon:IsShown()),
                    tostring(icon and icon:GetTexture()))
            "#)).eval::<String>();
            match probe {
                Ok(desc) => info!("[gui_host] Sac {bag_idx} après BAG_UPDATE : {desc}"),
                Err(e) => info!("[gui_host] Sac {bag_idx} après BAG_UPDATE : sonde en échec : {e}"),
            }
        }
        bags_config.last_synced_bags[bag_idx] = present.then_some(guids);
        bags_config.last_synced_contents[bag_idx] = contents;
        changed = true;
    }

    if changed {
        executer_script_lua(engine, "sync_game_state_to_lua_bags", r#"
            for i = 1, NUM_CONTAINER_FRAMES do
                local f = _G["ContainerFrame"..i]
                if f and f:IsShown() and ContainerFrame_Update then
                    ContainerFrame_Update(f)
                end
            end
        "#);
    }

    Ok(changed)
}

/// Alias pour compatibilité ascendante
pub fn sync_game_state_to_lua_backpack(
    engine: &LuaEngine,
    player_stats: &PlayerStats,
    bags_config: &mut BagsUiConfig,
    item_cache: &HashMap<u64, (u32, String, u32, bool)>,
) -> Result<bool, String> {
    let dummy_cache = crate::net_entities::NameCache::default();
    sync_game_state_to_lua_bags(engine, player_stats, bags_config, item_cache, &dummy_cache)
}

/// Système ECS synchronisant le sac à dos et sacs équipés Lua en jeu (TSK-527 / TSK-528 / TSK-531)
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn sync_lua_bags_system(
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    mut inventory_open: ResMut<crate::inventory::InventoryOpen>,
    player_stats: Res<PlayerStats>,
    name_cache: Res<crate::net_entities::NameCache>,
    icon_cache: Res<crate::icon_cache::IconCache>,
    player_skills: Res<crate::skills::PlayerSkills>,
    // TSK-628 : `Faction.dbc` n'est la que si les MPQ ont ete montes.
    faction_index: Option<Res<crate::factions::FactionIndex>>,
    player_reputations: Res<crate::factions::PlayerReputations>,
    // TSK-1051 : noms et en-tetes des competences (`SkillLine.dbc`), si les MPQ sont montes.
    // TSK-750 : et les noms de sous-classes d'objet (`ItemSubClass.dbc`), groupes pour la limite de parametres.
    (table_des_competences, tables_metiers): (
        Option<Res<crate::skills::TableDesCompetences>>,
        Option<Res<crate::metiers::TablesDesMetiers>>,
    ),
    mut bags_config: ResMut<BagsUiConfig>,
    lua_runtime: Res<crate::gui_bridge::LuaRuntime>,
    mut registry: Option<ResMut<UiFamilyRegistry>>,
    mut last_open: Local<bool>,
    mut last_shown: Local<String>,
    mut gui_events: MessageReader<GuiInputEvent>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("sync_lua_bags_system");
    if !registry.as_ref().is_some_and(|r| r.is_lua(UiFamily::Bags)) {
        gui_events.clear();
        return;
    }

    // Intercepter les clics du HUD natif ou des frames de conteneurs pour ouvrir/fermer l'inventaire
    for ev in gui_events.read() {
        if ev.script == "OnClick" {
            if ev.widget_name == "MainMenuBarBackpackButton" {
                inventory_open.0 = !inventory_open.0;
            } else if ev.widget_name.starts_with("ContainerFrame") && ev.widget_name.ends_with("CloseButton") {
                inventory_open.0 = false;
            }
        }
    }

    let Ok(window) = windows.single() else { return };
    let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());

    let Ok(engine) = lua_runtime.0.read() else { return };

    // 1. Initialisation unique du pack ContainerFrame en Lua si nécessaire (TSK-1296 : pas en Cata, sacs du 4.4).
    if !bags_config.is_initialized && !crate::hud_cata::cata_actif() {
        if let Err(e) = register_wow_file_loader(&engine.lua, &bags_config.profile) {
            error!("[gui_host] Échec d'enregistrement de __WOW_LOAD_FILE__: {:?}", e);
        }
        if let Err(e) = init_container_frame_lua(&engine, &bags_config.profile) {
            error!("[gui_host] Échec d'initialisation de ContainerFrame Lua: {:?}. Basculement automatique en mode sac natif.", e);
            if let Some(r) = registry.as_mut() {
                r.set_mode(UiFamily::Bags, BagsUiMode::Native);
            }
            return;
        } else {
            bags_config.is_initialized = true;
            info!("[gui_host] Pack ContainerFrame Lua initialisé avec succès pour le profil '{}'", bags_config.profile);
        }
    }

    // 2. Construction du cache GUID -> (item_id, icon_path, count, locked) pour le sac à dos ET les conteneurs
    let mut item_cache = HashMap::new();
    let mut all_guids: Vec<u64> = player_stats.backpack_items.iter().flatten().copied().collect();
    // TSK-542 palier C : les emplacements d'equipement passent par le meme
    // cache que les sacs. Ils etaient deja interroges aupres du serveur
    // (`net_entities`, TSK-197) mais personne ne lisait la reponse pour eux.
    all_guids.extend(player_stats.equipped_items.iter().flatten().copied());
    // TSK-545 : la banque et ses sacs.
    all_guids.extend(player_stats.bank_items.iter().flatten().copied());
    all_guids.extend(player_stats.bank_bag_items.iter().flatten().copied());
    // TSK-589 : les sacs portes eux-memes, pour leur icone.
    all_guids.extend(player_stats.bag_items.iter().flatten().copied());
    for slots in name_cache.container_slots.values() {
        for slot_guid in slots.iter().flatten() {
            all_guids.push(*slot_guid);
        }
    }

    for guid in all_guids {
        if guid == 0 { continue; }
        let entry = name_cache
            .item_guid_to_entry
            .get(&guid)
            .or_else(|| name_cache.item_guid_to_entry.get(&(guid & 0xFFFF_FFFF)))
            .copied();
        let item_info = entry.and_then(|e| name_cache.items.get(&e));
        let stack_count = name_cache
            .item_guid_to_count
            .get(&guid)
            .or_else(|| name_cache.item_guid_to_count.get(&(guid & 0xFFFF_FFFF)))
            .copied()
            .unwrap_or(1);

        let icon_path = if let Some(info) = item_info {
            if let Some(icon) = icon_cache.get_item_icon_name(info.display_id) {
                format!("Interface\\Icons\\{icon}")
            } else {
                "Interface\\Icons\\INV_Misc_QuestionMark".to_string()
            }
        } else {
            "Interface\\Icons\\INV_Misc_QuestionMark".to_string()
        };

        // TSK-632 : le modele part vers le Lua, source unique pour
        // `GetItemInfo` comme pour `GameTooltip:SetBagItem`. Sans lui,
        // `GetItemInfo` repondait « Consumable / Potion » pour tout.
        if let (Some(e), Some(info)) = (entry, item_info) {
            engine.state.write().item_templates.insert(e, quest3d_lua::ItemTemplate {
                name: info.name.clone(),
                quality: info.quality as u32,
                class: info.class,
                subclass: info.subclass,
                inventory_type: info.inventory_type,
                icon: icon_path.clone(),
                item_level: info.item_level,
                required_level: info.required_level,
                max_durability: info.max_durability,
                stats: info.stats.clone(),
                armor: info.armor,
                damage: info.damage,
                delay_ms: info.delay_ms,
                use_spell: info.spells.iter().find(|s| s.trigger == 0).map_or(0, |s| s.spell),
                socket_colors: info.socket_colors,
                gem_properties: info.gem_properties,
                // TSK-750 : liaison, unicite, classes, resistances, blocage, description, effets.
                liaison: info.details.bonding,
                drapeaux: info.details.flags,
                classes: info.details.allowable_class,
                nombre_max: info.details.max_count,
                resistances: info.details.resistances,
                blocage: info.details.block,
                description: info.details.description.clone(),
                nom_de_sous_classe: tables_metiers.as_ref().and_then(|t| t.sous_classes.get(&(info.class, info.subclass)).cloned()),
                effets: info
                    .spells
                    .iter()
                    .filter_map(|s| icon_cache.get_spell_description(s.spell).map(|d| (s.trigger, d)))
                    .collect(),
            });
        }

        item_cache.insert(guid, (entry.unwrap_or(0), icon_path, stack_count, false));
    }

    // 2 bis. Les dix-neuf emplacements d'equipement vers l'etat Lua.
    //
    // TSK-542 palier C : `PaperDollItemSlotButton_OnShow` ne rafraichit sa case
    // qu'une fois, a l'ouverture de la fiche ; ensuite il attend
    // `UNIT_INVENTORY_CHANGED`. Les reponses de requete d'objet arrivent apres
    // cette ouverture, donc les cases restaient sur leur texture de fond alors
    // que `GetInventoryItemTexture` rendait deja la bonne icone. On emet donc
    // l'evenement des que l'empreinte des dix-neuf emplacements bouge.
    let equipement_modifie = {
        let mut etat = engine.state.write();
        let avant: Vec<Option<(u32, String, String)>> = etat
            .equipment
            .iter()
            .map(|objet| objet.as_ref().map(|i| (i.id, i.icon.clone(), i.name.clone())))
            .collect();
        for (slot, cible) in etat.equipment.iter_mut().enumerate() {
            let guid = player_stats.equipped_items[slot].unwrap_or(0);
            *cible = (guid != 0)
                .then(|| item_cache.get(&guid))
                .flatten()
                .map(|(id, icon, count, locked)| {
                    // TSK-632 : meme fiche que pour les sacs. Tant que le
                    // serveur n'a pas repondu, « Item {id} » reste tout ce
                    // qu'on sait de la piece portee.
                    let fiche = name_cache.items.get(id);
                    let durabilite = name_cache
                        .item_guid_to_durability
                        .get(&guid)
                        .or_else(|| name_cache.item_guid_to_durability.get(&(guid & 0xFFFF_FFFF)))
                        .copied()
                        .and_then(|(courante, max)| {
                            max.or_else(|| fiche.and_then(|f| f.max_durability))
                                .map(|m| (courante, m))
                        });
                    quest3d_lua::ItemData {
                        id: *id,
                        name: fiche.map(|f| f.name.clone()).unwrap_or_else(|| format!("Item {id}")),
                        icon: icon.clone(),
                        count: *count,
                        is_locked: *locked,
                        quality: fiche.map(|f| f.quality as u32).unwrap_or(1),
                        item_level: fiche.and_then(|f| f.item_level),
                        required_level: fiche.and_then(|f| f.required_level),
                        durability: durabilite,
                        stats: fiche.map(|f| f.stats.clone()).unwrap_or_default(),
                    }
                });
        }
        etat.equipment
            .iter()
            .map(|objet| objet.as_ref().map(|i| (i.id, i.icon.clone(), i.name.clone())))
            .ne(avant)
    };
    // TSK-589 : l'objet sac de chaque emplacement de sac (1..4 portes, 5..11 banque), pour son icone.
    let sacs_modifies = {
        let sacs: HashMap<u32, quest3d_lua::ItemData> = player_stats
            .bag_items
            .iter()
            .enumerate()
            .map(|(i, g)| (i as u32 + 1, *g))
            .chain(player_stats.bank_bag_items.iter().enumerate().map(|(i, g)| (i as u32 + 5, *g)))
            .filter_map(|(conteneur, g)| {
                let g = g.filter(|g| *g != 0)?;
                let (id, icon, _, locked) = item_cache.get(&g)?;
                let fiche = name_cache.items.get(id);
                Some((conteneur, quest3d_lua::ItemData {
                    id: *id,
                    name: fiche.map(|f| f.name.clone()).unwrap_or_else(|| format!("Item {id}")),
                    icon: icon.clone(),
                    count: 1,
                    is_locked: *locked,
                    quality: fiche.map(|f| f.quality as u32).unwrap_or(1),
                    item_level: fiche.and_then(|f| f.item_level),
                    required_level: fiche.and_then(|f| f.required_level),
                    ..Default::default()
                }))
            })
            .collect();
        let mut etat = engine.state.write();
        let change = sacs.len() != etat.sacs_portes.len()
            || sacs.iter().any(|(k, v)| etat.sacs_portes.get(k).is_none_or(|a| a.id != v.id || a.icon != v.icon || a.name != v.name));
        if change {
            etat.sacs_portes = sacs;
        }
        change
    };
    if equipement_modifie || sacs_modifies {
        declencher_evenement_lua(
            &engine,
            "sync_game_state_to_lua_equipement",
            "UNIT_INVENTORY_CHANGED",
            &["player"],
        );
    }

    // 2 ter. L'onglet « Competences » (TSK-542 palier C).
    //
    // `PLAYER_SKILL_INFO_1_1` est deja decode par `skills::PlayerSkills`
    // (TSK-303) ; il ne manquait que le pont vers l'etat Lua, ce qui faisait
    // rendre zero a `GetNumSkillLines` et affichait un onglet vide. Le
    // FrameXML attend une liste plate ou chaque en-tete de categorie precede
    // ses lignes. Les en-tetes naissent deployees ; le pliage est ensuite tenu
    // par `CollapseSkillHeader` / `ExpandSkillHeader` (TSK-627), et repris
    // ci-dessous a chaque reconstruction.
    let competences_modifiees = {
        // TSK-1051 : nom et en-tete viennent de `SkillLine.dbc` comme dans le client ; une
        // competence de la categorie « Not Displayed » n'apparait pas. `skill_meta` (table
        // ecrite a la main) ne sert plus que pour un id absent ou sans MPQ.
        use crate::skills::LigneDeCompetence;
        let mut lignes: Vec<((u32, String), quest3d_lua::SkillLineData)> = player_skills
            .skills
            .values()
            .filter_map(|info| {
                let ligne = table_des_competences.as_ref().map_or(LigneDeCompetence::Inconnue, |t| t.ligne(info.skill_id));
                let (nom, en_tete, ordre) = match ligne {
                    LigneDeCompetence::Cachee => return None,
                    LigneDeCompetence::Visible { nom, en_tete, ordre } => (nom, en_tete, ordre),
                    LigneDeCompetence::Inconnue => {
                        let (nom, _icone, categorie) = skill_meta(info.skill_id);
                        (nom.to_string(), nom_de_categorie(categorie).to_string(), 100 + rang_de_categorie(categorie) as u32)
                    }
                };
                Some((
                    (ordre, en_tete),
                    quest3d_lua::SkillLineData {
                        name: nom,
                        is_header: false,
                        is_expanded: false,
                        rank: info.current_value as u32,
                        max_rank: info.max_value as u32,
                        modifier: info.bonus as i32,
                    },
                ))
            })
            .collect();
        lignes.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.cmp(&b.1.name)));

        let mut liste: Vec<quest3d_lua::SkillLineData> = Vec::with_capacity(lignes.len() + 6);
        let mut categorie_courante: Option<(u32, String)> = None;
        for (categorie, ligne) in lignes {
            if categorie_courante.as_ref() != Some(&categorie) {
                liste.push(quest3d_lua::SkillLineData {
                    name: categorie.1.clone(),
                    is_header: true,
                    is_expanded: true,
                    ..Default::default()
                });
                categorie_courante = Some(categorie);
            }
            liste.push(ligne);
        }

        let mut etat = engine.state.write();
        // TSK-627 : la liste est rebatie a chaque passage, en-tetes deployees.
        // Reprendre l'etat de pliage deja pose, sinon replier une categorie ne
        // tenait que jusqu'a la synchronisation suivante — et la difference de
        // drapeau suffisait a faire reecrire la liste.
        for ligne in liste.iter_mut().filter(|l| l.is_header) {
            if let Some(ancienne) = etat
                .skills
                .iter()
                .find(|a| a.is_header && a.name == ligne.name)
            {
                ligne.is_expanded = ancienne.is_expanded;
            }
        }
        let modifiee = etat.skills != liste;
        if modifiee {
            etat.skills = liste;
        }
        modifiee
    };
    if competences_modifiees {
        declencher_evenement_lua(
            &engine,
            "sync_game_state_to_lua_competences",
            "SKILL_LINES_CHANGED",
            &[],
        );
    }

    // 2 quater. L'onglet « Reputation » (TSK-628).
    //
    // Le serveur n'envoie que des standings indexes par `ReputationListID` :
    // les noms, les descriptions et l'arbre des groupes viennent de
    // `Faction.dbc`. Sans cet index -- MPQ absent -- il n'y a rien a montrer,
    // et une liste d'indices nus vaudrait moins qu'un onglet vide.
    let reputations_modifiees = if let Some(index) = faction_index.as_deref() {
        let mut liste = crate::factions::lignes_de_reputation(index, &player_reputations);
        let mut etat = engine.state.write();
        // Meme piege qu'en TSK-627 : la liste est rebatie a chaque passage, et
        // le pliage comme la faction suivie ne vivent que cote Lua. Sans cette
        // reprise, replier un groupe ne tenait que jusqu'a la synchronisation
        // suivante.
        for ligne in liste.iter_mut() {
            if let Some(ancienne) = etat.factions.iter().find(|a| a.faction_id == ligne.faction_id) {
                ligne.is_collapsed = ancienne.is_collapsed;
                ligne.is_watched = ancienne.is_watched;
            }
        }
        let modifiee = etat.factions != liste;
        if modifiee {
            etat.factions = liste;
        }
        modifiee
    } else {
        false
    };
    if reputations_modifiees {
        declencher_evenement_lua(
            &engine,
            "sync_game_state_to_lua_reputations",
            "UPDATE_FACTION",
            &[],
        );
    }

    // 3. Synchronisation des données (backpack + 4 sacs équipés + argent) vers Lua
    let changed = sync_game_state_to_lua_bags(
        &engine,
        &player_stats,
        &mut bags_config,
        &item_cache,
        &name_cache,
    ).unwrap_or_else(|error| {
        error!("[gui_host] Bag snapshot/event synchronization failed: {error}");
        false
    });

    // 4. Synchronisation de l'ouverture/fermeture via la ressource InventoryOpen (Touche B / HUD)
    let open_changed = *last_open != inventory_open.0;
    if open_changed {
        *last_open = inventory_open.0;
        let script = if inventory_open.0 {
            "OpenBackpack()"
        } else {
            "CloseAllBags()"
        };
        executer_script_lua(&engine, "sync_lua_bags_system", script);
    }

    // 4-ter. TSK-578 : l'affichage réel des treize cadres, relu à chaque image.
    //
    // `changed` suit les données, `open_changed` la ressource `InventoryOpen` :
    // ni l'un ni l'autre ne bouge quand c'est Lua qui montre un conteneur, ce
    // que font le clic sur un emplacement de la barre des sacs et `ToggleBag`.
    // Le cadre existait alors côté Lua sans jamais atteindre l'arène — le
    // journal disait « bagsShown=2 » et l'écran restait vide.
    let shown_signature = engine
        .lua
        .load(r#"
            local m = {}
            for i = 1, NUM_CONTAINER_FRAMES do
                local f = _G["ContainerFrame"..i]
                m[#m+1] = (f and f:IsShown()) and tostring(f:GetID()) or "-"
            end
            return table.concat(m, ",")
        "#)
        .eval::<String>()
        .unwrap_or_default();
    let shown_changed = *last_shown != shown_signature;
    if shown_changed {
        info!("[gui_host] Sacs affichés : {} -> {}", *last_shown, shown_signature);
        *last_shown = shown_signature;
    }

    // 5. Si les données ou l'état d'affichage ont changé, reconstruire la sous-arène des sacs
    if changed || open_changed || shown_changed {
        let root_frames = (1..=13).map(|i| format!("ContainerFrame{}", i)).collect::<Vec<_>>();
        let root_refs: Vec<&str> = root_frames.iter().map(|s| s.as_str()).collect();
        let sub_arena = build_widget_arena_from_lua(&engine.lua, &root_refs);
        merge_lua_sub_arena_into_gui_state(&mut gui_state, sub_arena, &root_refs, screen);
    }

    // 6. TSK-578 : les quatre emplacements de sacs vivent sous `MainMenuBar`,
    // donc dans la famille des barres d'action, mais leur contenu change sur
    // `BAG_UPDATE`. Or cette famille n'était réexportée que lorsque les données
    // d'une barre d'action changeaient. L'icône du sac équipé était bien posée
    // côté Lua — la sonde le montrait — mais l'arène gardait l'export d'avant
    // l'arrivée des sacs, soit la texture de fond vide.
    //
    // Observé : sonde d'arène à 12,088 s avec `Button-Backpack-Up`, sacs reçus à
    // 14,023 s, aucun réexport entre les deux.
    if changed && registry.as_ref().map(|r| r.is_lua(UiFamily::ActionBars)).unwrap_or(false) {
        let roots = UiFamily::ActionBars.root_frames();
        let sub_arena = build_widget_arena_from_lua(&engine.lua, &roots);
        merge_lua_sub_arena_into_gui_state(&mut gui_state, sub_arena, &roots, screen);
    }
}

/// Les sorts d'activation de specialisation, dans l'ordre des groupes
/// (`TALENT_ACTIVATION_SPELLS`, `Interface/FrameXML/Constants.lua:139`).
const SORTS_D_ACTIVATION_DE_SPE: [u32; 2] = [63645, 63644];

/// Système ECS nettoyant les sous-arènes Lua à la sortie du mode InGame (TSK-527)
pub fn cleanup_lua_bags_system(
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    registry: Option<Res<UiFamilyRegistry>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
) {
    if !registry.as_ref().is_some_and(|r| r.is_lua(UiFamily::Bags)) {
        return;
    }
    let screen = if let Ok(window) = windows.single() {
        quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height())
    } else {
        Rect::default()
    };

    if let Some(runtime) = lua_runtime {
        if let Ok(engine) = runtime.0.read() {
            executer_script_lua(&engine, "cleanup_lua_bags_system", r#"
                for i = 1, NUM_CONTAINER_FRAMES do
                    local f = _G["ContainerFrame"..i]
                    if f then f:Hide() end
                end
            "#);
        }
    }

    let root_frames = (1..=13).map(|i| format!("ContainerFrame{}", i)).collect::<Vec<_>>();
    let root_refs: Vec<&str> = root_frames.iter().map(|s| s.as_str()).collect();
    remove_lua_sub_arena_from_gui_state(&mut gui_state, &root_refs, screen);
    info!("[gui_host] Nettoyage complet des sacs Lua effectué à la sortie du monde");
}

/// Système ECS synchronisant le PlayerFrame Lua (TSK-538 / TSK-539)
/// TSK-631 -- reexporte l'infobulle vers l'arene quand ce qu'elle dit change.
///
/// Le Lua peut la declarer affichee et remplie sans que rien n'apparaisse :
/// l'arene garde l'export d'avant. Un seul systeme possede cette racine, pour
/// qu'aucun autre ne se batte avec lui sur le meme etat.
///
/// La signature porte l'etat d'affichage **et** le texte des huit lignes : une
/// infobulle qui passe d'un objet a l'autre reste affichee, et un signal reduit
/// a `IsShown()` laisserait l'ancien texte a l'ecran.
pub fn sync_lua_infobulle_system(
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut derniere_signature: Local<String>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("sync_lua_infobulle_system");
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    let signature = engine
        .lua
        .load(
            r#"
            -- TSK-750 : les trois infobulles de comparaison comptent aussi.
            local m = {}
            for _, nom in ipairs({ "GameTooltip", "ShoppingTooltip1", "ShoppingTooltip2", "ShoppingTooltip3" }) do
                local t = _G[nom]
                if not t or not t.IsShown then
                    m[#m+1] = nom..":absente"
                elseif not t:IsShown() then
                    m[#m+1] = nom..":cachee"
                else
                    m[#m+1] = nom..":affichee"
                    for i = 1, 8 do
                        local f = _G[nom.."TextLeft"..i]
                        if f and f:IsShown() then m[#m+1] = tostring(f:GetText()) end
                    end
                end
            end
            return table.concat(m, "|")
        "#,
        )
        .eval::<String>()
        .unwrap_or_else(|_| "erreur".into());
    if signature == *derniere_signature {
        return;
    }
    *derniere_signature = signature;
    let Ok(window) = windows.single() else { return };
    let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
    let roots = ["GameTooltip", "ShoppingTooltip1", "ShoppingTooltip2", "ShoppingTooltip3"];
    let sub_arena = build_widget_arena_from_lua(&engine.lua, &roots);
    merge_lua_sub_arena_into_gui_state(&mut gui_state, sub_arena, &roots, screen);
}

/// TSK-633 -- rend au Lua la geometrie que l'arene vient de resoudre.
///
/// `SetPoint` ne range que des ancres ; les bords naissent de `solve_layout`,
/// hors de la VM. Sans ce retour, `GetLeft` et ses pairs n'ont rien a lire et
/// `ContainerFrameItemButton_OnEnter` meurt sur sa premiere ligne.
///
/// Ne recopie que quand `GuiState` a change : les rectangles ne bougent qu'a
/// un `load`, et parcourir les huit mille noeuds a chaque frame couterait bien
/// plus que le service rendu.
pub fn publier_la_geometrie_resolue_system(
    mut gui_state: ResMut<GuiState>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut empreinte: Local<Option<(usize, usize, u64)>>,
    mut publie: Local<HashMap<String, (f32, f32, f32, f32)>>,
    mut revision: Local<u64>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("publier_la_geometrie_resolue_system");
    if !gui_state.is_changed() {
        return;
    }
    // TSK-1061 : sans redessin complet depuis la derniere fois, seuls les sous-arbres marques
    // (plaques deplacees...) sont recopies ; l'empreinte de toute l'arene coutait 7 ms par image.
    let a_publier = std::mem::take(&mut gui_state.bypass_change_detection().a_publier);
    let gui_state = gui_state.into_inner();
    if *revision == gui_state.revision_complete && !gui_state.dirty && !a_publier.is_empty() && empreinte.is_some() {
        let Some(runtime) = lua_runtime else { return };
        let Ok(engine) = runtime.0.read() else { return };
        let mut noeuds = Vec::new();
        for r in a_publier {
            sous_arbre_ordonne(&gui_state.arena, r, &mut noeuds);
        }
        let mut etat = engine.state.write();
        for idx in noeuds {
            let (Some(node), Some(r)) = (gui_state.arena.nodes.get(idx), gui_state.rects.get(&idx)) else { continue };
            if node.name.is_empty() || gui_state.arena.by_name.get(&node.name) != Some(&idx) {
                continue;
            }
            let rect = (r.x, r.y, r.w, r.h);
            if publie.get(&node.name) != Some(&rect) {
                etat.geometrie_resolue.insert(node.name.clone(), rect);
                publie.insert(node.name.clone(), rect);
            }
        }
        return;
    }
    *revision = gui_state.revision_complete;
    // TSK-914 : `GuiState` est marque change a chaque trame des qu'une plaque de nom suit la
    // camera (`mettre_a_jour_en_place`) ; avant de parcourir les ~21 000 noms, une empreinte
    // commutative des rectangles dit si quelque chose a bouge.
    let courante = empreinte_de_la_geometrie(gui_state);
    if *empreinte == Some(courante) {
        return;
    }
    *empreinte = Some(courante);
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    publier_la_geometrie_changee(gui_state, &engine, &mut publie);
}

/// TSK-914 : empreinte de la geometrie, independante de l'ordre d'iteration des tables.
fn empreinte_de_la_geometrie(gui_state: &GuiState) -> (usize, usize, u64) {
    let melange = |idx: usize, r: &Rect| -> u64 {
        let mut h = (idx as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        for v in [r.x, r.y, r.w, r.h] {
            h = (h ^ v.to_bits() as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        }
        h ^ (h >> 31)
    };
    let somme = gui_state.rects.iter().fold(0u64, |acc, (idx, r)| acc.wrapping_add(melange(*idx, r)));
    (gui_state.arena.by_name.len(), gui_state.rects.len(), somme)
}

/// TSK-914 : variante incrementale de [`publier_la_geometrie_resolue`] : seuls les rectangles qui
/// ont change depuis la derniere publication sont recrits dans l'etat Lua, et ceux qui ont disparu
/// retires. La recopie complete (clone de chaque nom) coutait la trame a chaque mouvement de camera.
pub fn publier_la_geometrie_changee(
    gui_state: &GuiState,
    engine: &LuaEngine,
    publie: &mut HashMap<String, (f32, f32, f32, f32)>,
) {
    let mut etat = engine.state.write();
    let mut presents = 0usize;
    for (nom, &idx) in &gui_state.arena.by_name {
        let Some(r) = gui_state.rects.get(&idx) else { continue };
        presents += 1;
        let rect = (r.x, r.y, r.w, r.h);
        if publie.get(nom) != Some(&rect) {
            etat.geometrie_resolue.insert(nom.clone(), rect);
            publie.insert(nom.clone(), rect);
        }
    }
    if publie.len() != presents {
        let (by_name, rects) = (&gui_state.arena.by_name, &gui_state.rects);
        publie.retain(|nom, _| {
            let garde = by_name.get(nom).is_some_and(|idx| rects.contains_key(idx));
            if !garde {
                etat.geometrie_resolue.remove(nom);
            }
            garde
        });
    }
    let s = gui_state.screen;
    etat.geometrie_resolue.entry("UIParent".to_string()).or_insert((s.x, s.y, s.w, s.h));
}

/// Recopie les rectangles de `GuiState` dans l'etat Lua (TSK-633).
pub fn publier_la_geometrie_resolue(gui_state: &GuiState, engine: &LuaEngine) {
    let mut etat = engine.state.write();
    etat.geometrie_resolue.clear();
    for (nom, &idx) in &gui_state.arena.by_name {
        if let Some(r) = gui_state.rects.get(&idx) {
            etat.geometrie_resolue.insert(nom.clone(), (r.x, r.y, r.w, r.h));
        }
    }
    // TSK-616 : `UIParent` n'est pas un noeud de l'arene, mais il couvre tout
    // l'ecran. `GetMaxUIPanelsWidth` lit son bord droit a chaque ouverture ou
    // fermeture de panneau ; nil, l'`OnHide` des panneaux d'options
    // s'interrompait et le menu de jeu ne revenait jamais.
    let s = gui_state.screen;
    etat.geometrie_resolue.entry("UIParent".to_string()).or_insert((s.x, s.y, s.w, s.h));
}

/// Monte une famille, puis rejoue les `OnLoad` tombes faute de geometrie
/// (TSK-670).
///
/// Un `OnLoad` part a la construction de son cadre, bien avant que l'arene
/// n'existe : tout ce qui y lit `GetLeft`/`GetRight` meurt sur un nil. Le
/// client, lui, resout la geometrie au fil de l'eau et n'a pas ce trou.
/// Plutot que de doubler le solveur d'ancres cote Lua, on monte une premiere
/// fois -- `merge_lua_sub_arena_into_gui_state` appelle `load`, donc les
/// rectangles existent --, on rend cette geometrie au Lua, on rejoue les
/// `OnLoad` en echec, puis on remonte pour prendre ce qu'ils ont change.
///
/// Un `OnLoad` rejoue est un `OnLoad` qui n'avait pas abouti : il n'y a pas de
/// second passage sur un cadre deja charge.
pub fn mount_ui_family_avec_geometrie(
    engine: &LuaEngine,
    gui_state: &mut GuiState,
    family: UiFamily,
    screen: Rect,
) -> Result<usize, String> {
    mount_ui_family(&engine.lua, gui_state, family, screen)?;
    publier_la_geometrie_resolue(gui_state, engine);

    let rejouer: Option<quest3d_lua::mlua::Function> = engine
        .lua
        .globals()
        .get::<Option<quest3d_lua::mlua::Function>>("__framexml_rejouer_les_onload")
        .ok()
        .flatten();
    if let Some(rejouer) = rejouer {
        let rejoues: i64 = rejouer.call(()).map_err(|e| e.to_string())?;
        if rejoues > 0 {
            info!("[gui_host] {rejoues} OnLoad rejoues avec la geometrie resolue ({family:?})");
        }
    }

    if family == UiFamily::Chat {
        // TSK-706 (A) : le client envoie `UPDATE_CHAT_WINDOWS` a des cadres deja
        // places. Le premier envoi (`init_chat_lua`) part sans geometrie :
        // `FCF_UpdateButtonSide` y lit un `GetRight` nil et la colonne de
        // boutons reste posee sur le texte. On le rejoue ici, geometrie connue.
        if let Err(e) = engine.fire_event("UPDATE_CHAT_WINDOWS", &[]) {
            warn!("[gui_host] UPDATE_CHAT_WINDOWS rejoue en echec : {e}");
        }
        enchainer_les_onglets_du_dock(engine);
    }

    mount_ui_family(&engine.lua, gui_state, family, screen)
}

/// Enchaine les onglets du dock de discussion (TSK-670).
///
/// Le XML pose chaque onglet a la meme place : c'est `FCFDock_UpdateTabs`
/// (`FloatingChatFrame.lua:2064`) qui les met bout a bout, chacun ancre sur la
/// droite du precedent. Dans le client, cette passe est declenchee par
/// `FCFDock_OnUpdate` (`:1955`) des que le dock est sali ; ici aucun `OnUpdate`
/// XML ne tourne, donc personne ne l'appelait et l'onglet du journal de combat
/// restait empile sur celui de la fenetre generale.
///
/// Une passe par montage suffit : la composition du dock ne change qu'entre
/// deux montages.
fn enchainer_les_onglets_du_dock(engine: &LuaEngine) {
    if let Err(e) = engine.lua.load("FCFDock_UpdateTabs(GENERAL_CHAT_DOCK, true)").exec() {
        warn!("[gui_host] enchainement des onglets du dock impossible : {e}");
    }
    // TSK-675 : `Blizzard_CombatLog` surcharge `FCF_DockUpdate` pour abaisser
    // le haut du journal de combat de la hauteur de sa barre de filtres
    // (`Blizzard_CombatLog_AdjustCombatLogHeight`). Sans cette passe, la barre
    // se posait sur les onglets du dock.
    if let Err(e) = engine.lua.load("if FCF_DockUpdate then FCF_DockUpdate() end").exec() {
        warn!("[gui_host] FCF_DockUpdate impossible : {e}");
    }
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn sync_lua_player_system(
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    registry: Option<Res<UiFamilyRegistry>>,
    player_guid: Res<crate::net_movement::LocalPlayerGuid>,
    player_appearance: Res<crate::net_movement::LocalPlayerAppearance>,
    player_stats: Res<PlayerStats>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut derniere_generation: Local<i64>,
    mut derniere_forme: Local<Option<u8>>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("sync_lua_player_system");
    let is_lua = registry.as_ref().map(|r| r.is_lua(UiFamily::PlayerFrame)).unwrap_or(false);
    if !is_lua {
        return;
    }
    let Ok(window) = windows.single() else { return };
    let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };

    let is_dead = player_stats.health.map(|h| h == 0).unwrap_or(false);
    let changed = sync_game_state_to_lua_player_frame(
        &engine,
        &player_stats,
        player_guid.0,
        Some(&*player_appearance),
        is_dead,
    ).unwrap_or(false);
    // Retour du 27/09 : le texte d'une jauge, montre au survol
    // (`ShowTextStatusBarText`), n'atteignait pas l'ecran : seul un changement
    // de donnees reexportait le cadre. Un Show/Hide quelque part suffit
    // desormais, par mise a jour en place (pas de fusion complete).
    let generation = engine
        .lua
        .globals()
        .get::<Option<i64>>(quest3d_lua::api::frame::GENERATION_AFFICHAGE)
        .ok()
        .flatten()
        .unwrap_or(0);
    let affichage_change = generation != *derniere_generation;
    *derniere_generation = generation;
    // TSK-1067 : un changement de forme bascule la barre bonus et l'etat de la barre des formes,
    // filles de `MainMenuBar` : la famille des barres se republie avec lui.
    if player_stats.forme != *derniere_forme {
        *derniere_forme = player_stats.forme;
        if registry.as_ref().is_some_and(|r| r.is_lua(UiFamily::ActionBars)) {
            let roots = UiFamily::ActionBars.root_frames();
            let sub_arena = build_widget_arena_from_lua(&engine.lua, &roots);
            merge_lua_sub_arena_into_gui_state(&mut gui_state, sub_arena, &roots, screen);
        }
    }
    if changed || affichage_change {
        let roots = UiFamily::PlayerFrame.root_frames();
        let sub_arena = build_widget_arena_from_lua(&engine.lua, &roots);
        if changed || !mettre_a_jour_en_place(&mut gui_state, &sub_arena, &roots) {
            merge_lua_sub_arena_into_gui_state(&mut gui_state, sub_arena, &roots, screen);
        }
    }
}

/// Nom d'evenement FrameXML d'un type de message serveur (TSK-650).
///
/// Le client officiel n'envoie pas le numero de type a l'interface : il envoie
/// un evenement nomme, et `ChatFrame_MessageEventHandler` branche dessus. Les
/// types que Quest3D ne sait pas encore nommer ne sont pas inventes -- ils
/// rendent `None` et restent au journal natif.
fn evenement_de_type_de_message(chat_type: u8) -> Option<&'static str> {
    use quest3d_net::world::chat::*;
    Some(match chat_type {
        CHAT_MSG_SAY => "CHAT_MSG_SAY",
        CHAT_MSG_PARTY => "CHAT_MSG_PARTY",
        CHAT_MSG_RAID => "CHAT_MSG_RAID",
        CHAT_MSG_GUILD => "CHAT_MSG_GUILD",
        CHAT_MSG_OFFICER => "CHAT_MSG_OFFICER",
        CHAT_MSG_YELL => "CHAT_MSG_YELL",
        CHAT_MSG_WHISPER => "CHAT_MSG_WHISPER",
        CHAT_MSG_WHISPER_INFORM => "CHAT_MSG_WHISPER_INFORM",
        CHAT_MSG_EMOTE => "CHAT_MSG_EMOTE",
        CHAT_MSG_TEXT_EMOTE => "CHAT_MSG_TEXT_EMOTE",
        CHAT_MSG_SYSTEM => "CHAT_MSG_SYSTEM",
        CHAT_MSG_MONSTER_SAY => "CHAT_MSG_MONSTER_SAY",
        CHAT_MSG_MONSTER_YELL => "CHAT_MSG_MONSTER_YELL",
        CHAT_MSG_MONSTER_EMOTE => "CHAT_MSG_MONSTER_EMOTE",
        CHAT_MSG_MONSTER_WHISPER => "CHAT_MSG_MONSTER_WHISPER",
        CHAT_MSG_CHANNEL => "CHAT_MSG_CHANNEL",
        _ => return None,
    })
}

/// Système ECS routant les messages recus vers les fenetres Lua (TSK-650).
///
/// Le chemin est celui du client : un evenement `CHAT_MSG_*` par message, que
/// `ChatFrame_MessageEventHandler` met en forme (prefixe, couleur du type,
/// lien sur le nom) avant d'appeler `AddMessage`. Rien n'est formate ici, sans
/// quoi on reecrirait a cote ce que le FrameXML sait deja faire.
pub fn sync_lua_chat_system(
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    registry: Option<Res<UiFamilyRegistry>>,
    chat_log: Res<crate::chat_ui::ChatLog>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut curseur: Local<u64>,
    mut dernier_affichage: Local<String>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("sync_lua_chat_system");
    let is_lua = registry.as_ref().map(|r| r.is_lua(UiFamily::Chat)).unwrap_or(false);
    if !is_lua {
        return;
    }
    let Ok(window) = windows.single() else { return };
    let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };

    if chat_log.total_recus == *curseur {
        reexporter_le_chat_si_l_affichage_change(&engine, &mut gui_state, screen, &mut dernier_affichage, false);
        return;
    }

    // Les messages deja perdus par la file bornee ne sont pas rattrapables.
    let deja_vus = chat_log.total_recus - *curseur;
    let a_envoyer = (deja_vus as usize).min(chat_log.messages.len());
    let debut = chat_log.messages.len() - a_envoyer;
    *curseur = chat_log.total_recus;

    let mut envoye = false;
    for (indice, entree) in chat_log.messages.iter().enumerate().skip(debut) {
        let ligne = (chat_log.total_recus as u32).wrapping_sub((chat_log.messages.len() - indice) as u32).wrapping_add(1);
        let Some(evenement) = evenement_de_type_de_message(entree.chat_type) else {
            continue;
        };
        // Les arguments de 3.3.5a, dans l'ordre : texte, auteur, langue, nom de
        // canal numerote, cible, drapeaux AFK/DND, puis l'identification du
        // canal. `ChatFrame_MessageEventHandler` les lit par position.
        // TSK-950 : un message de canal porte le numero du canal rejoint (« 1. General - ... »).
        let canal = entree.channel_name.as_deref().unwrap_or("");
        let numero = engine.state.read().canaux.iter().position(|c| c.nom == canal).map(|p| p as quest3d_lua::mlua::Integer + 1).unwrap_or(0);
        let numerote = if numero > 0 { format!("{numero}. {canal}") } else { canal.to_string() };
        let valeurs = LuaMultiValue::from_vec(vec![
            LuaValue::String(engine.lua.create_string(&entree.text).unwrap()),
            LuaValue::String(engine.lua.create_string(&entree.sender_name).unwrap()),
            LuaValue::String(engine.lua.create_string("").unwrap()),
            LuaValue::String(engine.lua.create_string(&numerote).unwrap()),
            LuaValue::String(engine.lua.create_string("").unwrap()),
            LuaValue::String(engine.lua.create_string("").unwrap()),
            LuaValue::Integer(0),
            LuaValue::Integer(numero),
            LuaValue::String(
                engine
                    .lua
                    .create_string(entree.channel_name.as_deref().unwrap_or(""))
                    .unwrap(),
            ),
            LuaValue::String(engine.lua.create_string("").unwrap()),
            LuaValue::Integer(ligne as quest3d_lua::mlua::Integer),
            // shortcut: entier Lua 32 bits sur wasm, le GUID d'un PNJ (bits hauts) y est tronque ; passer en chaine si un addon web le lit.
            LuaValue::Integer(entree.sender_guid as quest3d_lua::mlua::Integer),
        ]);
        // TSK-1000 : `lineID` (onzieme argument), garde pour `ComplainChat`.
        {
            let mut st = engine.state.write();
            let heure = f64::from(st.current_time);
            st.lignes_de_chat.push(quest3d_lua::state::LigneDeChat { id: ligne, auteur: entree.sender_guid, genre: entree.chat_type, texte: entree.text.clone(), heure });
            if st.lignes_de_chat.len() > quest3d_lua::state::LIGNES_DE_CHAT_GARDEES {
                let trop = st.lignes_de_chat.len() - quest3d_lua::state::LIGNES_DE_CHAT_GARDEES;
                st.lignes_de_chat.drain(..trop);
            }
        }
        if let Err(e) = engine.fire_event_with_values(evenement, valeurs) {
            warn!("[gui_host] {evenement} en echec : {e}");
        }
        envoye = true;
    }

    // Une seule reconstruction par image, meme si des messages sont arrives et
    // que la signature a change.
    reexporter_le_chat_si_l_affichage_change(&engine, &mut gui_state, screen, &mut dernier_affichage, envoye);
}

/// TSK-675 : relit quelles fenetres de discussion le Lua affiche, et
/// reexporte la famille si cela a change.
///
/// Le clic sur un onglet passe par `FCF_Tab_OnClick`, qui montre une fenetre
/// et cache l'autre cote Lua sans qu'aucun message n'arrive. Or l'arene n'etait
/// reexportee qu'a la reception d'un message : l'onglet changeait en Lua et
/// l'ecran gardait l'ancienne fenetre. Meme defaut, meme remede que pour les
/// sacs (TSK-578, `shown_signature`).
fn reexporter_le_chat_si_l_affichage_change(
    engine: &LuaEngine,
    gui_state: &mut GuiState,
    screen: Rect,
    dernier: &mut String,
    forcer: bool,
) -> bool {
    let signature = engine
        .lua
        .load(
            r#"
            local m = {}
            for i = 1, NUM_CHAT_WINDOWS do
                local f = _G["ChatFrame"..i]
                -- TSK-706 (B, D) : et la version de ses lignes (message ajoute
                -- par le Lua, defilement) et sa taille (redimensionnement).
                m[#m+1] = ((f and f:IsShown()) and "1" or "0") .. ":" .. tostring(f and f.__version_lignes or 0)
                    .. ":" .. tostring(f and f:GetWidth()) .. "x" .. tostring(f and f:GetHeight())
                -- TSK-779 : et l'affichage de sa zone de saisie.
                local e = _G["ChatFrame"..i.."EditBox"]
                m[#m+1] = (e and e:IsShown()) and "e" or "-"
                -- et l'en-tete du mode (« Party: », « Say: »…) avec sa couleur, que
                -- `ChatEdit_UpdateHeader` change sans toucher a l'affichage.
                local h = _G["ChatFrame"..i.."EditBoxHeader"]
                if e and e:IsShown() and h then
                    m[#m+1] = tostring(h:GetText()) .. tostring(h.colorR) .. tostring(h.colorG) .. tostring(h.colorB) .. tostring(e.colorR)
                end
            end
            return table.concat(m)
        "#,
        )
        .eval::<String>()
        .unwrap_or_default();
    if *dernier == signature && !forcer {
        return false;
    }
    *dernier = signature;
    let roots = UiFamily::Chat.root_frames();
    let sub_arena = build_widget_arena_from_lua(&engine.lua, &roots);
    merge_lua_sub_arena_into_gui_state(gui_state, sub_arena, &roots, screen);
    true
}

/// TSK-544 : plage de defilement vertical de chaque `ScrollFrame` exporte,
/// calculee apres mise en page comme le client (et WoWee, `scrollRange`) :
/// ce que l'enfant defilant contient reellement moins la hauteur de la
/// fenetre. Posee sur la table Lua (`GetVerticalScrollRange`) et annoncee par
/// `OnScrollRangeChanged`, qui montre ou cache la barre et fixe ses bornes.
/// Rend vrai si une plage a change : l'appelant doit alors reexporter.
pub fn mettre_a_jour_les_plages_de_defilement(lua: &Lua, gui_state: &GuiState, racines: &[&str]) -> bool {
    let arena = &gui_state.arena;
    let racine_de = |mut i: usize| {
        while let Some(p) = arena.nodes[i].parent {
            i = p;
        }
        arena.nodes[i].name.as_str()
    };
    let mut change = false;
    for (idx, node) in arena.nodes.iter().enumerate() {
        if !node.enfant_defilant || !racines.contains(&racine_de(idx)) {
            continue;
        }
        let Some(p) = node.parent else { continue };
        let (Some(fenetre), Some(enfant)) = (gui_state.rects.get(&p), gui_state.rects.get(&idx)) else { continue };
        let mut bas = enfant.y;
        let mut pile = node.children.clone();
        while let Some(i) = pile.pop() {
            if !arena.nodes[i].visible {
                continue;
            }
            if let Some(r) = gui_state.rects.get(&i) {
                bas = bas.min(r.y);
            }
            pile.extend(arena.nodes[i].children.iter().copied());
        }
        let plage = ((enfant.y + enfant.h - bas) - fenetre.h).max(0.0).round();
        let Ok(cadre) = lua.globals().get::<LuaTable>(arena.nodes[p].name.as_str()) else { continue };
        let avant = cadre.get::<Option<f32>>("verticalScrollRange").ok().flatten().unwrap_or(0.0);
        if (avant - plage).abs() < 0.5 {
            continue;
        }
        change = true;
        if let Err(e) = cadre.set("verticalScrollRange", plage) {
            journaliser_erreur_lua("mettre_a_jour_les_plages_de_defilement / verticalScrollRange", &e);
        }
        if let Some(f) = cadre
            .get::<Option<LuaTable>>("__scripts")
            .ok()
            .flatten()
            .and_then(|s| s.get::<Option<LuaFunction>>("OnScrollRangeChanged").ok().flatten())
        {
            if let Err(e) = f.call::<()>((cadre.clone(), 0.0f32, plage)) {
                warn!("[defilement] OnScrollRangeChanged de {} en echec : {e}", arena.nodes[p].name);
            }
        }
        // Une plage qui retrecit ramene un defilement devenu hors bornes.
        let actuel = cadre.get::<Option<f32>>("verticalScroll").ok().flatten().unwrap_or(0.0);
        if actuel > plage {
            if let Err(e) = cadre.call_method::<()>("SetVerticalScroll", plage) {
                journaliser_erreur_lua("mettre_a_jour_les_plages_de_defilement / SetVerticalScroll", &e);
            }
        }
    }
    change
}

/// Defilement courant des `ScrollFrame` exportes, pour savoir quand
/// reexporter apres un geste (molette, barre).
pub fn etat_des_defilements(lua: &Lua, gui_state: &GuiState, racines: &[&str]) -> Vec<(String, i32)> {
    // TSK-1061 : seulement sous les racines de la famille, et par nom. Indexe sur toute l'arene,
    // l'etat changeait a chaque republication d'une autre famille (les index bougent) et le
    // dialogue se reexportait a chaque image, fenetre fermee comprise (~12 ms sur le PC).
    let mut noeuds = Vec::new();
    for racine in racines {
        if let Some(&i) = gui_state.arena.by_name.get(*racine) {
            sous_arbre_ordonne(&gui_state.arena, i, &mut noeuds);
        }
    }
    noeuds
        .into_iter()
        .filter(|&i| gui_state.arena.nodes[i].enfant_defilant)
        .filter_map(|i| gui_state.arena.nodes[i].parent)
        .filter_map(|p| {
            let nom = gui_state.arena.nodes[p].name.as_str();
            let cadre = lua.globals().get::<LuaTable>(nom).ok()?;
            let v = cadre.get::<Option<f32>>("verticalScroll").ok().flatten().unwrap_or(0.0);
            Some((nom.to_string(), v.round() as i32))
        })
        .collect()
}

/// L'unite Lua d'une entite distante : nom (joueur ou creature), vie et
/// niveau tels que le reseau les a donnes. La cible et le PNJ d'un dialogue
/// (TSK-544) se lisent de la meme facon.
pub fn unite_distante(
    guid: u64,
    remote_query: &Query<(&crate::net_entities::RemoteEntity, Option<&crate::net_entities::NameplateStats>)>,
    name_cache: &crate::net_entities::NameCache,
) -> quest3d_lua::UnitData {
    let mut name = name_cache.familiers.get(&guid).or_else(|| name_cache.players.get(&guid)).cloned();
    let mut hp = 100;
    let mut max_hp = 100;
    let mut lvl = 1;
    // TSK-714 / TSK-727 : drapeaux dynamiques (`UnitIsTapped*`) et charme (`UnitIsCharmed`).
    let (mut drapeaux, mut charme) = (0, false);
    for (remote, stats_opt) in remote_query {
        if remote.guid == guid {
            if name.is_none() {
                if let Some(crate::net_entities::NameKey::Creature(entry)) = remote.name_key {
                    name = name_cache.creatures.get(&entry).cloned();
                }
            }
            if let Some(stats) = stats_opt {
                hp = stats.health.unwrap_or(100);
                max_hp = stats.max_health.unwrap_or(100);
                lvl = stats.level.unwrap_or(1);
                drapeaux = stats.dynamic_flags.unwrap_or(0);
                charme = stats.charmee();
            }
            break;
        }
    }
    let mut unit = quest3d_lua::UnitData::default();
    unit.guid = guid;
    unit.name = name.unwrap_or_else(|| format!("Target {guid}"));
    unit.exists = true;
    unit.health = hp;
    unit.max_health = max_hp;
    unit.level = lvl;
    unit.dynamic_flags = drapeaux;
    unit.charme = charme;
    // Vie connue a 0 : la cible est morte (`UnitIsDead`, cadre de cible), comme pour le joueur local.
    unit.is_dead = unit.health == 0 && unit.max_health > 0;
    unit
}

/// TSK-807 : le familier du joueur vu par l'API Lua (`UnitExists('pet')`, `UnitName('pet')`, `PetFrame`).
/// Le GUID vient de `UNIT_FIELD_SUMMON` du joueur ; nom, vie, niveau et ressource de l'entite distante.
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn sync_lua_pet_system(
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    registry: Option<Res<UiFamilyRegistry>>,
    player_stats: Res<crate::net_entities::PlayerStats>,
    remote_query: Query<(&crate::net_entities::RemoteEntity, Option<&crate::net_entities::NameplateStats>)>,
    name_cache: Res<crate::net_entities::NameCache>,
    icon_cache: Option<Res<crate::icon_cache::IconCache>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut derniere_barre: Local<Option<([u32; 10], bool, u8, u8)>>,
    mut republications_restantes: Local<u32>,
    noms_de_creatures: Res<crate::net_entities::NameCache>,
    world_conn: Option<Res<crate::net_movement::WorldConnection>>,
    mut templates_demandes: Local<std::collections::HashSet<u32>>,
) {
    if !registry.as_ref().is_some_and(|r| r.is_lua(UiFamily::PlayerFrame)) {
        return;
    }
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };

    // Un GUID sans entite connue (hors de portee) ne fait pas un familier : l'unite reste absente.
    let mut bonheur = 0u8;
    let neuve = player_stats.familier_guid().filter(|g| remote_query.iter().any(|(r, _)| r.guid == *g)).map(|guid| {
        let mut unit = unite_distante(guid, &remote_query, &name_cache);
        if let Some(stats) = remote_query.iter().find(|(r, _)| r.guid == guid).and_then(|(_, s)| s.copied()) {
            unit.power = stats.power.unwrap_or(0);
            unit.max_power = stats.max_power.unwrap_or(0);
            unit.power_type = stats.power_type.unwrap_or(0);
            bonheur = stats.bonheur.map_or(0, |b| match b { 0 => 0, 1..=333_000 => 1, 333_001..=666_000 => 2, _ => 3 });
            let mut st = engine.state.write();
            st.pet_xp = stats.pet_xp;
            st.pet_feuille = stats.pet_stats.map(|c| quest3d_lua::state::FeuilleFamilier {
                caracteristiques: c,
                armure: stats.pet_armure.unwrap_or(0),
                puissance: stats.pet_puissance.unwrap_or(0),
            });
        }
        unit
    });

    engine.state.write().pet_bonheur = bonheur;

    // Noms et icones des sorts de la barre du familier (Spell.dbc), pour `GetPetActionInfo`.
    if let Some(icones) = icon_cache.as_ref() {
        let mut st = engine.state.write();
        for b in st.pet_boutons {
            let (id, tipo) = (b & 0x00FF_FFFF, (b >> 24) as u8);
            if id == 0 || matches!(tipo, 0x06 | 0x07) || st.spells_by_id.contains_key(&id) {
                continue;
            }
            if let Some(nom) = icones.get_spell_name(id) {
                let icone = icones.get_spell_icon_name(id).map(|i| format!("Interface\\Icons\\{i}")).unwrap_or_default();
                st.spells_by_id.insert(id, quest3d_lua::state::SpellData { id, name: nom.to_string(), icon: icone, ..Default::default() });
            }
        }
    }

    // L'entree du familier (son GUID de familier n'en porte pas) : sa famille se lit dans son template,
    // demande ici car le nom d'une creature deja connue n'est plus interroge.
    let entree_du_familier = player_stats
        .familier_guid()
        .and_then(|g| remote_query.iter().find(|(r, _)| r.guid == g))
        .and_then(|(r, _)| match r.name_key {
            Some(crate::net_entities::NameKey::Creature(e)) => Some(e),
            _ => None,
        })
        .unwrap_or(0);
    if entree_du_familier != 0 && !noms_de_creatures.creature_families.contains_key(&entree_du_familier) && templates_demandes.insert(entree_du_familier) {
        if let (Some(guid), Some(conn)) = (player_stats.familier_guid(), world_conn.as_deref()) {
            conn.send(quest3d_net::world::WorldCommand::QueryCreatureName { entry: entree_du_familier, guid });
        }
    }

    // Familles de creature : la table du client une fois, puis la famille de chaque template recu.
    {
        let mut st = engine.state.write();
        st.pet_entree = entree_du_familier;
        if st.familles_creature.is_empty() {
            if let Some(ic) = icon_cache.as_deref() {
                st.familles_creature = ic.familles_creature().clone();
            }
        }
        if st.famille_par_creature.len() != noms_de_creatures.creature_families.len() {
            st.famille_par_creature = noms_de_creatures.creature_families.clone();
        }
    }

    // La barre (boutons, posture, commande) change : `PET_BAR_UPDATE` puis republication des cadres.
    let signature = {
        let st = engine.state.read();
        (st.pet_boutons, st.pet_barre, st.pet_posture, st.pet_commande)
    };
    // Premiere lecture : sans familier, rien n'a change (sinon 120 republications de `ActionBars`
    // a l'entree en jeu, ~30 ms chacune, et un monde a 5-9 fps pendant 15 s).
    let barre_changee = match *derniere_barre {
        None => engine.state.read().pet.is_some() || neuve.is_some(),
        Some(precedente) => precedente != signature,
    };
    *derniere_barre = Some(signature);

    let ancien = engine.state.read().pet.clone();
    let guid_change = ancien.as_ref().map(|u| u.guid) != neuve.as_ref().map(|u| u.guid);
    // La barre glisse (entree ou sortie) par l'`OnUpdate` du FrameXML, apres l'evenement : une seule
    // republication la laissait affichee a l'ecran alors que le Lua l'avait cachee.
    if guid_change || barre_changee {
        *republications_restantes = 120;
    }
    if ancien == neuve && !barre_changee {
        if *republications_restantes > 0 {
            *republications_restantes -= 1;
            if let Ok(window) = windows.single() {
                let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
                let roots = UiFamily::ActionBars.root_frames();
                let sub_arena = build_widget_arena_from_lua(&engine.lua, &roots);
                merge_lua_sub_arena_into_gui_state(&mut gui_state, sub_arena, &roots, screen);
            }
        }
        return;
    }
    engine.state.write().pet = neuve;
    if guid_change {
        declencher_evenement_lua(&engine, "sync_lua_pet_system", "UNIT_PET", &["player"]);
    }
    if guid_change || barre_changee {
        declencher_evenement_lua(&engine, "sync_lua_pet_system", "PET_BAR_UPDATE", &[]);
    }
    for evenement in ["UNIT_HEALTH", "UNIT_MAXHEALTH", "UNIT_POWER", "UNIT_MAXPOWER", "UNIT_NAME_UPDATE", "UNIT_LEVEL"] {
        declencher_evenement_lua(&engine, "sync_lua_pet_system", evenement, &["pet"]);
    }
    executer_script_lua(&engine, "sync_lua_pet_system", "if PetFrame_Update and PetFrame then PetFrame_Update(PetFrame) end");
    // Le cadre n'est pas dans une famille : sa republication suit le changement du familier.
    if let Ok(window) = windows.single() {
        let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
        // `PetFrame` s'ancre sur `PlayerFrame` : les deux se republient ensemble (racines de la famille).
        let roots = UiFamily::PlayerFrame.root_frames();
        let sub_arena = build_widget_arena_from_lua(&engine.lua, &roots);
        merge_lua_sub_arena_into_gui_state(&mut gui_state, sub_arena, &roots, screen);
        // La barre du familier est fille de `MainMenuBar` : republiee avec sa famille.
        if barre_changee || guid_change {
            let roots = UiFamily::ActionBars.root_frames();
            let sub_arena = build_widget_arena_from_lua(&engine.lua, &roots);
            merge_lua_sub_arena_into_gui_state(&mut gui_state, sub_arena, &roots, screen);
        }
    }
}

/// Système ECS synchronisant le TargetFrame Lua (TSK-538 / TSK-539)
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn sync_lua_target_system(
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    registry: Option<Res<UiFamilyRegistry>>,
    current_target: Res<crate::combat_target::CurrentTarget>,
    remote_query: Query<(&crate::net_entities::RemoteEntity, Option<&crate::net_entities::NameplateStats>)>,
    name_cache: Res<crate::net_entities::NameCache>,
    apparence: Option<Res<crate::net_movement::LocalPlayerAppearance>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    local_guid: Option<Res<crate::net_movement::LocalPlayerGuid>>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("sync_lua_target_system");
    let is_lua = registry.as_ref().map(|r| r.is_lua(UiFamily::TargetFrame)).unwrap_or(false);
    if !is_lua {
        return;
    }
    let Ok(window) = windows.single() else { return };
    let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };

    // TSK-1112 : soi-meme en cible (`TargetUnit('player')`, clic sur PlayerFrame) : l'unite du joueur,
    // absente des entites distantes (sinon « Target <guid> »).
    let soi = local_guid.as_ref().map(|g| g.0);
    let mut target_unit = current_target.0.map(|guid| {
        if Some(guid) == soi {
            let mut u = engine.state.read().player.clone();
            u.guid = guid;
            u
        } else {
            unite_distante(guid, &remote_query, &name_cache)
        }
    });
    // `UnitCanAttack`, `UnitReaction` et `UnitIsEnemy` lisent `can_attack`, qui restait a faux pour toute
    // cible reelle (un loup « n'etait pas attaquable ») : on le derive de la faction du serveur.
    if let (Some(unite), Some(guid)) = (target_unit.as_mut(), current_target.0) {
        let horde = apparence.as_ref().is_some_and(|a| crate::net_entities::race_is_horde(a.race));
        let stats = remote_query.iter().find(|(r, _)| r.guid == guid).and_then(|(_, s)| s);
        unite.can_attack = stats.is_some_and(|s| s.attaquable(horde)); // TSK-729 : drapeaux d'unite compris
        // TSK-727 : `UnitReaction` (2/4/5 du gabarit ; la reputation du joueur avec `faction_id` l'emporte cote Lua).
        if Some(guid) != soi {
            unite.reaction = stats.map_or(0, |s| crate::faction_templates::reaction_lua(s, horde));
            unite.faction_id = stats.and_then(|s| s.faction_template).and_then(crate::faction_templates::faction_du_modele).unwrap_or(0);
        }
    }

    let changed = sync_game_state_to_lua_target_frame(&engine, current_target.0, target_unit.as_ref()).unwrap_or(false);
    if changed {
        let roots = UiFamily::TargetFrame.root_frames();
        let sub_arena = build_widget_arena_from_lua(&engine.lua, &roots);
        merge_lua_sub_arena_into_gui_state(&mut gui_state, sub_arena, &roots, screen);
    }
}

/// Système ECS synchronisant le CastingBarFrame Lua (TSK-538 / TSK-539 / TSK-711)
/// TSK-781 -- l'aubergiste a repondu `SMSG_BINDER_CONFIRM` : ouvre la boite `CONFIRM_BINDER` du FrameXML
/// (`UIParent.lua`, evenement `CONFIRM_BINDER`, argument = nom du lieu).
pub fn binder_lua_system(
    mut noms: ResMut<crate::net_entities::NameCache>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
) {
    // TSK-837 : « Reset talents » : la boite `CONFIRM_TALENT_WIPE` du FrameXML recoit le cout en argument.
    if let (Some((npc, cout)), Some(runtime)) = (noms.remise_a_zero_en_attente.take(), lua_runtime.as_ref()) {
        if let Ok(engine) = runtime.0.read() {
            engine.state.write().talent_wipe_npc = Some(npc);
            declencher_evenement_lua(&engine, "binder_lua_system", "CONFIRM_TALENT_WIPE", &[cout.to_string().as_str()]);
        }
    }
    let Some(guid) = noms.binder_en_attente.take() else { return };
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    engine.state.write().binder_guid = guid;
    declencher_evenement_lua(&engine, "binder_lua_system", "CONFIRM_BINDER", &["cette auberge"]);
}

/// TSK-839 : publie une fois les descriptions de sorts (jetons remplaces) pour les infobulles du Lua.
pub fn publier_les_descriptions_system(icon_cache: Option<Res<crate::icon_cache::IconCache>>, mut fait: Local<bool>) {
    if *fait {
        return;
    }
    let Some(ic) = icon_cache else { return };
    let table = ic.descriptions_interpolees();
    if table.is_empty() {
        return;
    }
    info!("[gui_host] {} descriptions de sorts publiees (jetons remplaces)", table.len());
    quest3d_lua::state::publier_les_descriptions(table);
    *fait = true;
}

/// TSK-781 -- recopie les recharges de sorts (reçues du serveur) dans l'état Lua, en secondes
/// `GetTime()`, pour `GetSpellCooldown` et `GetContainerItemCooldown`.
pub fn sync_lua_recharges_system(
    vitesses: Option<Res<crate::settings::VitessesServeur>>,
    vitesses_des_unites: Option<Res<crate::settings::VitessesDesUnites>>,
    player_stats: Option<Res<crate::net_entities::PlayerStats>>,
    recharges: Option<Res<crate::spell_mechanics::SpellCooldowns>>,
    recharges_du_client: Option<Res<crate::spell_mechanics::RechargesDuClient>>,
    time: Option<Res<Time>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
) {
    let (Some(recharges), Some(time), Some(runtime)) = (recharges, time, lua_runtime) else { return };
    let Ok(engine) = runtime.0.read() else { return };
    let now = time.elapsed_secs() as f64;
    let mut st = engine.state.write();
    st.current_time = time.elapsed_secs();
    if let Some(v) = vitesses.as_ref() {
        st.vitesses_joueur = v.0;
    }
    if let (Some(u), Some(stats)) = (vitesses_des_unites.as_ref(), player_stats.as_ref()) {
        st.vitesses_familier = stats.familier_guid().and_then(|g| u.0.get(&g).copied()).unwrap_or([None; 9]);
    }
    st.recharge_globale = (recharges.gcd > 0.05).then(|| (now - (recharges.gcd_total - recharges.gcd) as f64, recharges.gcd_total as f64));
    // TSK-802 : une fois, les sorts que la recharge globale concerne (`GetSpellCooldown`).
    if st.sorts_a_recharge_globale.is_none() {
        if let Some(t) = recharges_du_client.as_ref().filter(|t| !t.1.is_empty()) {
            st.sorts_a_recharge_globale = Some(std::sync::Arc::new(t.1.keys().copied().collect()));
        }
    }
    st.recharges.clear();
    for (&spell, &(restant, total)) in recharges.cooldowns.iter() {
        if restant > 0.05 {
            st.recharges.insert(spell, (now - (total - restant) as f64, total as f64));
        }
    }
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn sync_lua_casting_bar_system(
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    registry: Option<Res<UiFamilyRegistry>>,
    mut casting_res: Option<ResMut<crate::spell_mechanics::PlayerCastingState>>,
    active_channels: Option<Res<crate::spell_mechanics::ActiveChannels>>,
    player_guid: Option<Res<crate::net_movement::LocalPlayerGuid>>,
    icon_cache: Option<Res<crate::icon_cache::IconCache>>,
    time: Option<Res<Time>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut derniere_generation: Local<i64>,
    mut version_des_erreurs: Local<i64>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("sync_lua_casting_bar_system");
    // TSK-613 : echecs et interruptions relevees depuis la derniere image.
    let fins = match casting_res.as_mut() {
        Some(c) if !c.fins.is_empty() => std::mem::take(&mut c.fins),
        _ => Vec::new(),
    };
    let is_lua = registry.as_ref().map(|r| r.is_lua(UiFamily::CastingBar)).unwrap_or(false);
    if !is_lua {
        return;
    }
    let Ok(window) = windows.single() else { return };
    let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };

    if let Some(t) = &time {
        engine.state.write().current_time = t.elapsed_secs();
    }

    let casting = casting_res.as_ref().and_then(|c| {
        if c.is_casting {
            let icon = icon_cache.as_ref().and_then(|ic| ic.get_spell_icon_name(c.spell_id))
                .map(|s| format!("Interface\\Icons\\{s}"))
                .unwrap_or_else(|| "Interface\\Icons\\INV_Misc_QuestionMark".to_string());
            let now = time.as_ref().map(|t| t.elapsed_secs_f64()).unwrap_or(0.0);
            let start_time = (now - c.elapsed as f64) * 1000.0;
            let end_time = start_time + (c.cast_time as f64 * 1000.0);
            Some(quest3d_lua::CastingInfo {
                name: c.spell_name.clone(),
                name_subtext: String::new(),
                text: c.spell_name.clone(),
                texture: icon,
                start_time,
                end_time,
                is_trade_skill: false,
                cast_id: c.spell_id,
                not_interruptible: !c.interruptible_on_move,
            })
        } else {
            None
        }
    });

    let channeling = player_guid.as_ref().and_then(|guid| {
        active_channels.as_ref().and_then(|ac| {
            ac.0.get(&guid.0).map(|chan| {
                let icon = icon_cache.as_ref().and_then(|ic| ic.get_spell_icon_name(chan.spell_id))
                    .map(|s| format!("Interface\\Icons\\{s}"))
                    .unwrap_or_else(|| "Interface\\Icons\\INV_Misc_QuestionMark".to_string());
                let now = time.as_ref().map(|t| t.elapsed_secs_f64()).unwrap_or(0.0);
                let elapsed_ms = (chan.duration_ms.saturating_sub(chan.remaining_ms)) as f64;
                let start_time = (now * 1000.0) - elapsed_ms;
                let end_time = start_time + (chan.duration_ms as f64);
                quest3d_lua::CastingInfo {
                    name: format!("Spell {}", chan.spell_id),
                    name_subtext: String::new(),
                    text: format!("Spell {}", chan.spell_id),
                    texture: icon,
                    start_time,
                    end_time,
                    is_trade_skill: false,
                    cast_id: chan.spell_id,
                    not_interruptible: false,
                }
            })
        })
    });

    // Le client 3.3.5 signale l'echec avant l'arret : `CastingBarFrame` ignore un `FAILED` recu apres `STOP`.
    emettre_fins_d_incantation(&engine, &fins);
    let changed = sync_game_state_to_lua_casting_bar(&engine, casting.as_ref(), channeling.as_ref()).unwrap_or(false);

    let generation = engine
        .lua
        .globals()
        .get::<Option<i64>>(quest3d_lua::api::frame::GENERATION_AFFICHAGE)
        .ok()
        .flatten()
        .unwrap_or(0);
    let affichage_change = generation != *derniere_generation;
    *derniere_generation = generation;
    // TSK-1055 : les erreurs rouges s'effacent en fondu ; la famille se reexporte quand leurs
    // lignes changent (message arrive, fondu, effacement), pas a chaque image.
    let lignes: i64 = engine
        .lua
        .load("if UIErrorsFrame and UIErrorsFrame.__Expirer then UIErrorsFrame:__Expirer(GetTime()) return UIErrorsFrame.__version_lignes or 0 end return 0")
        .eval()
        .unwrap_or(0);
    let erreurs_changees = lignes != *version_des_erreurs;
    *version_des_erreurs = lignes;

    if changed || affichage_change || erreurs_changees {
        let roots = UiFamily::CastingBar.root_frames();
        let sub_arena = build_widget_arena_from_lua(&engine.lua, &roots);
        if !mettre_a_jour_en_place(&mut gui_state, &sub_arena, &roots) {
            merge_lua_sub_arena_into_gui_state(&mut gui_state, sub_arena, &roots, screen);
        }
    }

    // Mise à jour de la progression en place sans reconstruire l'arène
    if let Some(c) = casting_res.as_ref().filter(|c| c.is_casting) {
        if c.cast_time > 0.0 {
            let fill = (c.elapsed / c.cast_time).clamp(0.0, 1.0);
            crate::gui_widget_sync::set_value(&mut gui_state, "CastingBarFrame", fill);
        }
    } else if let Some(chan) = player_guid.as_ref().and_then(|guid| active_channels.as_ref().and_then(|ac| ac.0.get(&guid.0))) {
        if chan.duration_ms > 0 {
            let fill = (chan.remaining_ms as f32 / chan.duration_ms as f32).clamp(0.0, 1.0);
            crate::gui_widget_sync::set_value(&mut gui_state, "CastingBarFrame", fill);
        }
    }
}

/// TSK-795 -- fichier du choix des barres supplementaires d'un personnage.
fn fichier_des_barres(personnage: &str) -> Option<std::path::PathBuf> {
    let dossier = quest3d_features::chemin_des_cvars()?.parent()?.to_path_buf();
    let _ = quest3d_plateforme::fs::create_dir_all(&dossier);
    Some(dossier.join(format!("barres_{}.txt", crate::nom_capture::tranche(personnage))))
}

/// TSK-591 : contenu d'une case de barre posée par le curseur Lua (`PlaceAction`) :
/// un sort, ou un objet (par son entrée : la case ne connaît pas la position de
/// l'objet en sac, comme pour les boutons d'objet reçus du serveur).
fn action_de_la_barre(d: &quest3d_lua::state::ActionSlotData) -> crate::spell_ui::ActionSlot {
    if d.action_type == "item" {
        crate::spell_ui::ActionSlot::Item { bag: 0, slot: 0, guid: 0, entry: d.id }
    } else {
        crate::spell_ui::ActionSlot::Spell(d.id)
    }
}

/// TSK-591 : action et type du bouton pour `CMSG_SET_ACTION_BUTTON` (0 sort,
/// 0x80 objet, `ACTION_BUTTON_ITEM` du serveur 3.3.5).
fn type_d_action_reseau(d: &quest3d_lua::state::ActionSlotData) -> (u32, u8) {
    (d.id, if d.action_type == "item" { 0x80 } else { 0 })
}

#[cfg(test)]
mod tests_tsk591_curseur {
    use bevy::prelude::*;
    use crate::gui_bridge::{bridge_gui_input_system, LuaRuntime};
    use crate::gui_host::{UiFamilyRegistry, UiFamily};
    use quest3d_gui::{GuiFocusState, GuiInputEvent, GuiInputState, GuiState, Rect};
    use quest3d_lua::LuaEngine;
    use quest3d_net::world::{WorldCommand, WorldHandle};
    use std::sync::mpsc::{channel, Receiver};
    use std::sync::{Arc, Mutex, RwLock};

    const LARGEUR: f32 = 1024.0;
    const HAUTEUR: f32 = 768.0;

    fn connexion() -> (crate::net_movement::WorldConnection, Receiver<WorldCommand>) {
        let (commands_tx, commandes) = channel();
        let (_tx, events_rx) = channel();
        (crate::net_movement::WorldConnection { handle: Mutex::new(Some(WorldHandle { events_rx, commands_tx })) }, commandes)
    }

    fn echanges(commandes: &Receiver<WorldCommand>) -> Vec<(u8, u8, u8, u8)> {
        commandes
            .try_iter()
            .filter_map(|c| match c {
                WorldCommand::SwapItem { dst_bag, dst_slot, src_bag, src_slot } => Some((src_bag, src_slot, dst_bag, dst_slot)),
                _ => None,
            })
            .collect()
    }

    /// TSK-591 : en interface Lua, un glisser à la souris d'un objet du sac à dos
    /// vers une case libre produit exactement un échange.
    ///
    /// Toute la chaîne d'entrée tourne : souris -> `gui_input_system` (hit-test
    /// sur l'arène montée du vrai `ContainerFrame.xml`) -> `bridge_gui_input_system`
    /// (scripts `OnDragStart`/`OnReceiveDrag` du FrameXML, donc `PickupContainerItem`)
    /// -> file `pending_item_moves`, que `gui_bridge` vide en un `SwapItem` chacune.
    /// Aucun autre système n'envoie d'échange (l'ancien `item_drag.rs`, retiré, ne
    /// le faisait déjà plus : il recevait `OnDragStop` avant `OnReceiveDrag`).
    #[test]
    fn en_lua_un_glisser_de_sac_donne_un_seul_echange() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        crate::gui_host::register_wow_file_loader(&engine.lua, "wotlk-stock").expect("chargeur");
        crate::gui_host::init_action_bars_lua(&engine, "wotlk-stock").expect("barres d'action");
        crate::gui_host::init_container_frame_lua(&engine, "wotlk-stock").expect("sacs");
        {
            let mut st = engine.state.write();
            let mut sac = vec![None; 16];
            sac[13] = Some(quest3d_lua::ItemData { id: 2592, name: "Wool Cloth".into(), icon: "Interface\\Icons\\INV_Fabric_Wool_01".into(), quality: 1, count: 20, ..Default::default() });
            st.bags.insert(0, sac);
        }
        engine.lua.load("OpenBag(0)").exec().expect("ouverture du sac a dos");
        let bouton = |id: u32| -> String {
            engine
                .lua
                .load(format!("for i = 1, 16 do local b = _G['ContainerFrame1Item'..i]; if b and b:GetID() == {id} then return b:GetName() end end return ''"))
                .eval()
                .unwrap()
        };
        let (source, cible) = (bouton(14), bouton(16));
        assert!(!source.is_empty() && !cible.is_empty());

        let mut gui_state = GuiState::default();
        let ecran = quest3d_gui::ui_scale::ecran_virtuel(LARGEUR, HAUTEUR);
        crate::gui_host::mount_ui_family_avec_geometrie(&engine, &mut gui_state, UiFamily::Bags, Rect { x: 0.0, y: 0.0, w: ecran.w, h: ecran.h })
            .expect("montage des sacs");
        let centre = |nom: &str| -> Vec2 {
            let i = gui_state.arena.find(nom).unwrap_or_else(|| panic!("{nom} absent de l'arene"));
            let r = gui_state.rects.get(&i).copied().unwrap_or_else(|| panic!("{nom} sans geometrie"));
            Vec2::new(r.x + r.w / 2.0, r.y + r.h / 2.0)
        };
        let (depart, arrivee) = (centre(&source), centre(&cible));
        assert_eq!(
            quest3d_gui::topmost_widget_at(&gui_state, depart).map(|i| gui_state.arena.nodes[i].name.clone()),
            Some(source.clone()),
            "le hit-test doit trouver la case de depart"
        );

        let (conn, commandes) = connexion();
        let runtime = LuaRuntime(Arc::new(RwLock::new(engine)));
        let mut app = App::new();
        app.add_message::<GuiInputEvent>();
        app.init_resource::<Time>();
        app.init_resource::<ButtonInput<MouseButton>>();
        app.insert_resource(gui_state);
        app.init_resource::<GuiInputState>();
        app.init_resource::<GuiFocusState>();
        app.insert_resource(runtime.clone());
        app.insert_resource(UiFamilyRegistry::default());
        app.insert_resource(conn);
        let mut fenetre = Window::default();
        fenetre.resolution.set(LARGEUR, HAUTEUR);
        fenetre.resolution.set_scale_factor_override(Some(1.0));
        app.world_mut().spawn(fenetre);
        app.add_systems(
            Update,
            (
                quest3d_gui::gui_input_system,
                bridge_gui_input_system.after(quest3d_gui::gui_input_system),
            ),
        );
        let image = |app: &mut App, point: Vec2, appui: Option<bool>| {
            let pos = quest3d_gui::screen_to_window(point, LARGEUR, HAUTEUR);
            let mut q = app.world_mut().query::<&mut Window>();
            q.single_mut(app.world_mut()).unwrap().set_cursor_position(Some(pos));
            match appui {
                Some(true) => app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Left),
                Some(false) => app.world_mut().resource_mut::<ButtonInput<MouseButton>>().release(MouseButton::Left),
                None => {}
            }
            app.update();
            app.world_mut().resource_mut::<ButtonInput<MouseButton>>().clear();
        };
        image(&mut app, depart, None);
        image(&mut app, depart, Some(true));
        image(&mut app, depart + Vec2::new(12.0, 0.0), None);
        image(&mut app, arrivee, None);
        image(&mut app, arrivee, Some(false));

        let directs = echanges(&commandes);
        let engine = runtime.0.read().unwrap();
        let intentions = std::mem::take(&mut engine.state.write().pending_item_moves);
        assert_eq!(directs, vec![], "aucun SwapItem direct hors du curseur Lua");
        assert_eq!(intentions, vec![(0, 14, 0, 16)], "une seule intention, par le curseur Lua");
        // Chaque intention part en un seul `SwapItem` (`gui_bridge`), vers ces cases réseau.
        assert_eq!(crate::gui_host::lua_bag_slot_to_network(0, 14), Some((255, 36)));
        assert_eq!(crate::gui_host::lua_bag_slot_to_network(0, 16), Some((255, 38)));
        assert_eq!(engine.state.read().cursor_bag_slot, None, "le curseur est vide apres le depot");
    }

    /// C01 (test de garde) : seul le vidage des intentions du curseur Lua
    /// (`gui_bridge.rs`) envoie des déplacements d'objet au réseau. Le module
    /// `item_drag` n'existe plus.
    #[test]
    fn seul_le_curseur_lua_envoie_des_deplacements_d_objet() {
        let racine = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        assert!(!racine.join("item_drag.rs").exists(), "item_drag.rs doit rester retire");
        let mut emetteurs = Vec::new();
        for entree in std::fs::read_dir(&racine).unwrap() {
            let chemin = entree.unwrap().path();
            if chemin.extension().is_some_and(|e| e == "rs") {
                let texte = std::fs::read_to_string(&chemin).unwrap();
                for motif in ["WorldCommand::SwapItem {", "WorldCommand::SplitItem {", "WorldCommand::SwapInvItem"] {
                    if texte.contains(motif) {
                        emetteurs.push(chemin.file_name().unwrap().to_string_lossy().into_owned());
                    }
                }
            }
        }
        emetteurs.sort();
        emetteurs.dedup();
        // gui_host.rs : ce module de test seulement (motifs de filtrage ci-dessus et `echanges`).
        // TSK-991 decision 22 : familles_joueur_2.rs vide les intentions du curseur Lua de la VM du
        // joueur 2 (meme regle : seul un curseur Lua deplace un objet) ; pile_joueur_2.rs : ses tests.
        assert_eq!(
            emetteurs,
            vec!["familles_joueur_2.rs".to_string(), "gui_bridge.rs".to_string(), "gui_host.rs".to_string(), "pile_joueur_2.rs".to_string()]
        );
    }
}

#[cfg(test)]
mod tests_tsk591_barre {
    use super::*;

    /// Un objet posé par le curseur part au serveur en bouton d'objet (0x80), un sort en 0.
    #[test]
    fn un_objet_pose_part_en_bouton_d_objet() {
        let objet = quest3d_lua::state::ActionSlotData { action_type: "item".into(), id: 6948, ..Default::default() };
        let sort = quest3d_lua::state::ActionSlotData { action_type: "spell".into(), id: 78, ..Default::default() };
        assert_eq!(type_d_action_reseau(&objet), (6948, 0x80));
        assert_eq!(type_d_action_reseau(&sort), (78, 0));
        assert_eq!(action_de_la_barre(&objet), crate::spell_ui::ActionSlot::Item { bag: 0, slot: 0, guid: 0, entry: 6948 });
        assert_eq!(action_de_la_barre(&sort), crate::spell_ui::ActionSlot::Spell(78));
        // Paquet : type dans l'octet de poids fort, comme le lit `ActionButton::from_packed`.
        assert_eq!((6948u32 & 0x00FF_FFFF) | (0x80u32 << 24), 0x8000_0000 | 6948);
    }
}

/// TSK-991 etape 8 : d'ou se mesure la portee des boutons (`sync_lua_action_bars_system`) : avatar du
/// joueur 1, avatar du joueur 2, contextes (joueur en place).
type AvatarsDeLaPortee<'w, 's> = (
    Query<'w, 's, &'static Transform, With<crate::camera_follow::Avatar>>,
    Query<'w, 's, &'static Transform, (With<crate::sessions::AvatarSecondaire>, Without<crate::camera_follow::Avatar>)>,
    Option<Res<'w, crate::contexte_joueur::Contextes>>,
);

/// Système ECS synchronisant les Barres d'actions Lua (TSK-538 / TSK-540 / TSK-705)
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn sync_lua_action_bars_system(
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    registry: Option<Res<UiFamilyRegistry>>,
    mut spellbook: ResMut<crate::spell_ui::Spellbook>,
    icon_cache: Res<crate::icon_cache::IconCache>,
    player_stats: Option<Res<PlayerStats>>,
    cooldowns: Option<Res<crate::spell_mechanics::SpellCooldowns>>,
    current_target: Option<Res<crate::combat_target::CurrentTarget>>,
    // TSK-991 etape 8 : avatar du joueur 1, avatar du joueur 2, joueur dont le contexte est en place
    // (dans la pile du joueur 2, la portee se mesure depuis son avatar). Un seul parametre (16 au plus).
    (avatar_q, avatar_2_q, contextes): AvatarsDeLaPortee,
    cibles_q: Query<(&crate::net_entities::RemoteEntity, &Transform)>,
    time: Option<Res<Time>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    world_conn: Option<Res<crate::net_movement::WorldConnection>>,
    mut bag_node_probed: Local<bool>,
    mut barres_lues: Local<bool>,
    mut derniere_barres: Local<String>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("sync_lua_action_bars_system");
    let is_lua = registry.as_ref().map(|r| r.is_lua(UiFamily::ActionBars)).unwrap_or(false);
    if !is_lua {
        return;
    }
    let Ok(window) = windows.single() else { return };
    let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };

    // TSK-705 : Consommer les actions posées / ramassées par le joueur via PlaceAction / PickupAction
    let placements = {
        let mut st = engine.state.write();
        std::mem::take(&mut st.pending_action_placements)
    };
    for (slot, opt_data) in placements {
        // TSK-794/796 : toutes les cases (1..=120), pas seulement la page 1 ; le
        // numero de bouton serveur est la case moins un.
        if !(1..=120).contains(&slot) {
            continue;
        }
        if spellbook.bars.is_empty() {
            spellbook.bars.push(crate::spell_ui::ActionBarState::default());
        }
        let bouton = (slot - 1) as u8;
        let nouveau = opt_data.as_ref().map(action_de_la_barre);
        if slot <= 12 {
            spellbook.bars[0].slots[(slot - 1) as usize] = nouveau;
        } else if let Some(n) = nouveau {
            spellbook.cases_hautes.insert(slot, n);
        } else {
            spellbook.cases_hautes.remove(&slot);
        }
        let (action, action_type) = opt_data.as_ref().map_or((0, 0), type_d_action_reseau);
        if let Some(conn) = world_conn.as_ref() {
            conn.send(quest3d_net::world::WorldCommand::SetActionButton { button: bouton, action, action_type });
            info!("[gui_host] CMSG_SET_ACTION_BUTTON envoyé : slot={slot} (bouton {bouton}) -> {action} (type {action_type:#x})");
        }
    }

    // TSK-795 : barres supplementaires. Au premier passage avec un personnage,
    // on relit son choix sauvegarde ; ensuite tout changement est ecrit sur
    // disque (par personnage) et envoye au serveur.
    {
        let nom = {
            let st = engine.state.read();
            st.player.exists.then(|| st.player.name.clone())
        };
        if let Some(nom) = nom.filter(|n| !n.is_empty() && n != "Unknown") {
            let fichier = fichier_des_barres(&nom);
            if !*barres_lues {
                *barres_lues = true;
                if let Some(texte) = fichier.as_ref().and_then(|f| quest3d_plateforme::fs::read_to_string(f).ok()) {
                    let c: Vec<bool> = texte.trim().chars().map(|c| c == '1').collect();
                    if c.len() == 4 {
                        executer_script_lua(&engine, "sync_lua_action_bars_system", &format!(
                            "SetActionBarToggles({}, {}, {}, {})", c[0], c[1], c[2], c[3]
                        ));
                        engine.state.write().barres_a_sauver = false;
                    }
                }
            }
            if std::mem::take(&mut engine.state.write().barres_a_sauver) {
                let b = engine.state.read().barres_laterales;
                if let Some(f) = fichier {
                    let _ = quest3d_plateforme::fs::write(&f, b.iter().map(|v| if *v { '1' } else { '0' }).collect::<String>());
                }
                if let Some(conn) = world_conn.as_ref() {
                    let masque = b.iter().enumerate().fold(0u8, |m, (i, v)| m | ((*v as u8) << i));
                    conn.send(quest3d_net::world::WorldCommand::BarresLaterales(masque));
                }
            }
        }
    }
    let affichage_barres: String = engine
        .lua
        .load("local s='' for _,n in ipairs({'MultiBarBottomLeft','MultiBarBottomRight','MultiBarRight','MultiBarLeft'}) do local f=_G[n]; s=s..((f and f:IsShown()) and '1' or '0') end return s")
        .eval()
        .unwrap_or_default();
    let barres_changent = *derniere_barres != affichage_barres;
    *derniere_barres = affichage_barres;

    // TSK-794 : changement de page -> l'evenement du client, puis chaque bouton
    // recalcule son numero d'action (`ActionButton_UpdateAction`).
    let page_changee = std::mem::take(&mut engine.state.write().page_changee);
    let mut page_annoncee = false;
    if page_changee {
        page_annoncee = true;
        declencher_evenement_lua(&engine, "sync_lua_action_bars_system", "ACTIONBAR_PAGE_CHANGED", &[]);
        executer_script_lua(&engine, "sync_lua_action_bars_system", r#"
            for i = 1, 12 do
                local btn = _G["ActionButton"..i]
                if btn and ActionButton_UpdateAction then ActionButton_UpdateAction(btn) end
            end
        "#);
    }

    let is_dead = player_stats.as_ref().and_then(|s| s.health).map(|h| h == 0).unwrap_or(false);
    let now = time.as_ref().map(|t| t.elapsed_secs()).unwrap_or(0.0);
    // Distance a la cible : l'indicateur de portee des boutons compare avec la portee du sort
    // (`SpellRange.dbc`) et non plus avec « une cible existe ».
    let actif = contextes.as_ref().map_or(0, |c| c.actif);
    let moi = quest3d_multi::interface::joueur_2::origine_de_la_portee(
        actif,
        avatar_q.single().ok().map(|t| t.translation),
        avatar_2_q.iter().next().map(|t| t.translation),
    );
    let distance_cible = current_target.as_ref().and_then(|t| t.0).and_then(|guid| {
        let moi = moi?;
        cibles_q.iter().find(|(r, _)| r.guid == guid).map(|(_, t)| t.translation.distance(moi))
    });
    let portee_du_sort = |sort: u32| -> (bool, bool) {
        // (dans la portee, sans portee a verifier)
        match (distance_cible, icon_cache.get_spell_range(sort)) {
            (Some(d), Some((min, max))) if max > 0.0 => (d >= min && d <= max.max(5.0), false),
            _ => (true, true),
        }
    };
    let mut sans_portee: Vec<(u32, bool)> = Vec::new();

    let mut slots_data = Vec::new();
    if let Some(bar) = spellbook.bars.first() {
        for (i, slot) in bar.slots.iter().enumerate().take(12) {
            let slot_idx = (i + 1) as u32;
            match slot {
                Some(crate::spell_ui::ActionSlot::Spell(spell_id)) => {
                    let tex = icon_cache
                        .get_spell_icon_name(*spell_id)
                        .map(|s| format!("Interface\\Icons\\{s}"))
                        .unwrap_or_else(|| "Interface\\Icons\\INV_Misc_QuestionMark".into());
                    
                    let (cd_start, cd_duration, is_on_cd) = if let Some(ref cd) = cooldowns {
                        if let Some((rem, dur)) = cd.get_remaining(*spell_id) {
                            (now - (dur - rem), dur, true)
                        } else {
                            (0.0, 0.0, false)
                        }
                    } else {
                        (0.0, 0.0, false)
                    };

                    let is_usable = !is_dead && !is_on_cd;
                    let (is_in_range, sans) = portee_du_sort(*spell_id);
                    sans_portee.push((slot_idx, sans));

                    slots_data.push((slot_idx, "spell", tex, *spell_id, is_usable, cd_start, cd_duration, is_in_range));
                }
                Some(crate::spell_ui::ActionSlot::Item { entry, .. }) => {
                    let tex = icon_cache
                        .get_item_icon_name(*entry)
                        .map(|s| format!("Interface\\Icons\\{s}"))
                        .unwrap_or_else(|| "Interface\\Icons\\INV_Misc_QuestionMark".into());
                    sans_portee.push((slot_idx, true));
                    slots_data.push((slot_idx, "item", tex, *entry, !is_dead, 0.0, 0.0, true));
                }
                None => {
                    sans_portee.push((slot_idx, true));
                    slots_data.push((slot_idx, "empty", "Interface\\Icons\\INV_Misc_QuestionMark".into(), 0, false, 0.0, 0.0, false));
                }
            }
        }
    }

    // TSK-794 : les cases au-dela de la page 1, pour que changer de page ou
    // montrer une barre laterale affiche leurs icones.
    for (&slot_idx, slot) in spellbook.cases_hautes.iter() {
        if let crate::spell_ui::ActionSlot::Item { entry, .. } = slot {
            let tex = icon_cache
                .get_item_icon_name(*entry)
                .map(|s| format!("Interface\\Icons\\{s}"))
                .unwrap_or_else(|| "Interface\\Icons\\INV_Misc_QuestionMark".into());
            sans_portee.push((slot_idx, true));
            slots_data.push((slot_idx, "item", tex, *entry, !is_dead, 0.0, 0.0, true));
        }
        if let crate::spell_ui::ActionSlot::Spell(spell_id) = slot {
            let tex = icon_cache
                .get_spell_icon_name(*spell_id)
                .map(|s| format!("Interface\\Icons\\{s}"))
                .unwrap_or_else(|| "Interface\\Icons\\INV_Misc_QuestionMark".into());
            let (cd_start, cd_duration, sur_recharge) = match cooldowns.as_ref().and_then(|cd| cd.get_remaining(*spell_id)) {
                Some((rem, dur)) => (now - (dur - rem), dur, true),
                None => (0.0, 0.0, false),
            };
            let (dans_portee, sans) = portee_du_sort(*spell_id);
            sans_portee.push((slot_idx, sans));
            slots_data.push((slot_idx, "spell", tex, *spell_id, !is_dead && !sur_recharge, cd_start, cd_duration, dans_portee));
        }
    }

    // Une case publiee autrefois et vide aujourd'hui (sort retire, autre personnage, rechargement des
    // boutons du serveur) gardait son ancienne icone : on la republie vide (TSK-831).
    {
        let publiees: std::collections::HashSet<u32> = slots_data.iter().map(|d| d.0).collect();
        let a_vider: Vec<u32> = engine
            .state
            .read()
            .action_slots
            .iter()
            .filter(|(k, v)| !publiees.contains(k) && v.action_type != "empty" && v.id != 0)
            .map(|(k, _)| *k)
            .collect();
        for slot_idx in a_vider {
            sans_portee.push((slot_idx, true));
            slots_data.push((slot_idx, "empty", "Interface\\Icons\\INV_Misc_QuestionMark".into(), 0, false, 0.0, 0.0, false));
        }
    }

    #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
    let slice_refs: Vec<(u32, &str, &str, u32, bool, f32, f32, bool)> = slots_data
        .iter()
        .map(|(slot, typ, tex, id, usable, cds, cdd, inr)| (*slot, *typ, tex.as_str(), *id, *usable, *cds, *cdd, *inr))
        .collect();

    let mut changed = sync_game_state_to_lua_action_bars(&engine, &slice_refs).unwrap_or(false) || page_annoncee || barres_changent;
    {
        let mut st = engine.state.write();
        for (slot, sans) in &sans_portee {
            if let Some(e) = st.action_slots.get_mut(slot) {
                if e.sans_portee != *sans {
                    e.sans_portee = *sans;
                    changed = true;
                }
            }
        }
    }
    if changed {
        let roots = UiFamily::ActionBars.root_frames();
        let sub_arena = build_widget_arena_from_lua(&engine.lua, &roots);
        // TSK-578 : côté Lua le bouton de sac est parfait — visible, identifiant
        // 20, icône posée. Rien à l'écran pour autant. La sonde precedente ne
        // disait rien de l'export ; celle-ci dit ce que l'arène contient
        // réellement, ou qu'elle ne contient rien.
        if !*bag_node_probed {
            *bag_node_probed = true;
            let found: Vec<String> = sub_arena
                .nodes
                .iter()
                .filter(|n| n.name.starts_with("CharacterBag0Slot"))
                .map(|n| {
                    format!(
                        "{} (visible={}, {:?}x{:?}, ancres={}, texture={:?})",
                        n.name, n.visible, n.width, n.height, n.anchors.len(), n.texture_file
                    )
                })
                .collect();
            if found.is_empty() {
                info!(
                    "[gui_host] Sonde arène : aucun nœud 'CharacterBag0Slot*' parmi les {} exportés depuis {roots:?}",
                    sub_arena.nodes.len()
                );
            } else {
                info!("[gui_host] Sonde arène : {}", found.join(" | "));
            }
        }
        merge_lua_sub_arena_into_gui_state(&mut gui_state, sub_arena, &roots, screen);
    }
}

/// Système ECS réexportant le panneau des options graphiques quand il s'ouvre
/// ou se ferme (TSK-595).
///
/// La famille n'était montée qu'une fois, au démarrage du HUD. Tant que le
/// compilateur la laissait visible à la création, personne ne le voyait : le
/// panneau était affiché en permanence. Une fois `hidden` hérité du gabarit,
/// `ShowUIPanel` n'atteignait plus l'écran — mesuré, pas déduit, au run
/// `quest-manager/audits/TSK-595/run2/` : Lua `IsShown()=true` face à un nœud d'arène
/// resté `visible=false` avec la géométrie de son montage.
pub fn sync_lua_video_options_system(
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    registry: Option<Res<UiFamilyRegistry>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut derniere_visibilite: Local<Option<(bool, bool, bool)>>,
) {
    // La famille est montée avec les barres d'action (`hud_native.rs`) et
    // n'a pas d'entrée propre dans le registre : `is_lua(VideoOptions)` y
    // répondrait toujours `Native`, et ce système ne se serait jamais exécuté
    // — observé au run `quest-manager/audits/TSK-595/run3/`, dont le journal ne porte
    // aucune ligne « Options graphiques ».
    let is_lua = registry.as_ref().map(|r| r.is_lua(UiFamily::ActionBars)).unwrap_or(false);
    if !is_lua {
        return;
    }
    let Ok(window) = windows.single() else { return };
    let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };

    // La signature couvre aussi les deux listes deroulantes : elles s'ouvrent
    // apres le panneau, donc un simple suivi de sa visibilite ne les aurait
    // jamais fait reexporter.
    let affiche = |nom: &str| {
        engine
            .lua
            .load(format!("return {nom} ~= nil and {nom}:IsShown() == true"))
            .eval::<bool>()
            .unwrap_or(false)
    };
    let visible = (affiche("VideoOptionsFrame"), affiche("DropDownList1"), affiche("DropDownList2"));
    if *derniere_visibilite == Some(visible) {
        return;
    }
    info!("[gui_host] Options graphiques : affichage {:?} -> {visible:?}", *derniere_visibilite);
    *derniere_visibilite = Some(visible);

    let roots = UiFamily::VideoOptions.root_frames();
    let sub_arena = build_widget_arena_from_lua(&engine.lua, &roots);
    merge_lua_sub_arena_into_gui_state(&mut gui_state, sub_arena, &roots, screen);
}

/// Bascule la fiche par le raccourci clavier, en mode Lua (TSK-542 étape 3).
///
/// Double de `player_sheet_toggle_system`, qui ne pilote que l'état natif : les
/// deux ne tournent jamais ensemble, le registre tranche. Passer par
/// `ToggleCharacter` plutôt que par un `Show` force fait suivre exactement le
/// chemin du client, onglet compris.
pub fn lua_character_toggle_system(
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<crate::keybindings::KeyBindings>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
) {
    if !crate::keybindings::action_just_pressed(&bindings, &keys, crate::keybindings::Action::TogglePlayerSheet) {
        return;
    }
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    executer_script_lua(
        &engine,
        "lua_character_toggle_system",
        "if ToggleCharacter then ToggleCharacter(\"PaperDollFrame\") end",
    );
}

/// Alimente la fiche de personnage en Lua et la réexporte vers l'arène
/// (TSK-542 étape 3, palier A).
///
/// Ne pousse que des champs recus du serveur (`UNIT_FIELD_STAT0..4`,
/// `RESISTANCES`, les deux puissances d'attaque). Les notes de combat
/// viennent de champs `PLAYER_*` encore non lus : ce système n'en invente
/// aucune.
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn sync_lua_character_system(
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    registry: Option<Res<UiFamilyRegistry>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    stats: Res<crate::net_entities::PlayerStats>,
    apparence: Option<Res<crate::net_movement::LocalPlayerAppearance>>,
    table_de_cotes: Option<Res<crate::combat_ratings::CombatRatingTable>>,
    // TSK-619 : tables de critique et competence de defense.
    tables_de_conversion: Option<Res<crate::combat_ratings::TablesDeConversionRes>>,
    competences: Option<Res<crate::skills::PlayerSkills>>,
    mut derniere_fiche: Local<Option<quest3d_lua::state::PlayerSheet>>,
    mut derniere_visibilite: Local<Option<bool>>,
    mut derniere_signature_onglets: Local<Option<String>>,
    mut derniere_signature_equipement: Local<Option<String>>,
    mut derniere_signature_competences: Local<Option<String>>,
    mut derniere_signature_reputations: Local<Option<String>>,
) {
    if !registry.as_ref().map(|r| r.is_lua(UiFamily::Character)).unwrap_or(false) {
        return;
    }
    let Ok(window) = windows.single() else { return };
    let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };

    // TSK-619 : la table de conversion ne change jamais ; elle est posee au
    // premier passage et l'etat la garde. Sa presence ou son absence est ce
    // qui distingue, plus bas dans les ponts, un pourcentage nul d'une
    // conversion impossible.
    if let Some(table) = &table_de_cotes {
        let mut st = engine.state.write();
        if st.combat_rating_ratios.is_none() {
            st.combat_rating_ratios = Some(table.0.clone());
        }
    }
    if let Some(tables) = &tables_de_conversion {
        let mut st = engine.state.write();
        if st.tables_de_conversion.is_none() {
            st.tables_de_conversion = Some(tables.0.clone());
        }
    }

    let mut fiche = quest3d_lua::state::PlayerSheet::default();
    for (cible, source) in fiche.stats.iter_mut().zip(stats.stats) {
        *cible = source.unwrap_or(0);
    }
    for (cible, source) in fiche.resistances.iter_mut().zip(stats.resistances) {
        *cible = source.unwrap_or(0);
    }
    fiche.attack_power = stats.attack_power.unwrap_or(0);
    fiche.ranged_attack_power = stats.ranged_attack_power.unwrap_or(0);
    // Palier B. Le `unwrap_or` perd ici la difference entre « le serveur n'a
    // rien envoye » et « la valeur vaut zero » ; la fiche d'origine affiche
    // zero dans les deux cas, mais la reserve est notee au ticket.
    fiche.crit_percentage = stats.crit_percentage.unwrap_or(0.0);
    fiche.ranged_crit_percentage = stats.ranged_crit_percentage.unwrap_or(0.0);
    fiche.dodge_percentage = stats.dodge_percentage.unwrap_or(0.0);
    fiche.parry_percentage = stats.parry_percentage.unwrap_or(0.0);
    fiche.block_percentage = stats.block_percentage.unwrap_or(0.0);
    fiche.expertise = stats.expertise.unwrap_or(0);
    fiche.offhand_expertise = stats.offhand_expertise.unwrap_or(0);
    fiche.spell_healing_done = stats.spell_healing_done.unwrap_or(0);
    fiche.mastery = stats.mastery.unwrap_or(0.0);
    fiche.average_item_level = stats.average_item_level.map(|v| v.unwrap_or(0.0));
    for (cible, source) in fiche.base_attack_time.iter_mut().zip(stats.base_attack_time) {
        *cible = source.unwrap_or(0);
    }
    fiche.ranged_attack_time = stats.ranged_attack_time.unwrap_or(0);
    fiche.min_damage = stats.min_damage.unwrap_or(0.0);
    fiche.max_damage = stats.max_damage.unwrap_or(0.0);
    fiche.min_offhand_damage = stats.min_offhand_damage.unwrap_or(0.0);
    fiche.max_offhand_damage = stats.max_offhand_damage.unwrap_or(0.0);
    fiche.min_ranged_damage = stats.min_ranged_damage.unwrap_or(0.0);
    fiche.max_ranged_damage = stats.max_ranged_damage.unwrap_or(0.0);
    fiche.mana_regen = stats.mana_regen.unwrap_or(0.0);
    fiche.mana_regen_interrupted = stats.mana_regen_interrupted.unwrap_or(0.0);
    // Emplacement 16 = main gauche ; un GUID nul y vaut « vide », comme dans
    // `char_composite`.
    fiche.has_offhand = matches!(stats.equipped_items[16], Some(guid) if guid != 0);
    for (cible, source) in fiche.spell_crit_percentage.iter_mut().zip(stats.spell_crit_percentage) {
        *cible = source.unwrap_or(0.0);
    }
    for (cible, source) in fiche.combat_ratings.iter_mut().zip(stats.combat_ratings) {
        *cible = source.unwrap_or(0);
    }
    for (cible, source) in fiche.spell_damage_done.iter_mut().zip(stats.spell_damage_done) {
        *cible = source.unwrap_or(0);
    }
    // TSK-839 / TSK-619 : malus et multiplicateur de degats, blocage, penetration, defense.
    for (cible, source) in fiche.damage_done_neg.iter_mut().zip(stats.damage_done_neg) {
        *cible = source.unwrap_or(0);
    }
    for (cible, source) in fiche.damage_done_pct.iter_mut().zip(stats.damage_done_pct) {
        *cible = source.unwrap_or(0.0);
    }
    fiche.shield_block = stats.shield_block.unwrap_or(0);
    fiche.spell_penetration = stats.mod_target_resistance.map_or(0, |v| -v);
    // Competence 95 (Defense) : valeur et bonus (`PLAYER_SKILL_INFO`).
    fiche.defense = competences.as_ref().and_then(|c| c.skills.get(&95)).map(|c| (u32::from(c.current_value), i32::from(c.bonus)));
    // `UnitSex` compte à partir de 1 (neutre), le champ réseau à partir de 0.
    fiche.gender = apparence.map(|a| a.gender + 2).unwrap_or(2);

    let fiche_changee = derniere_fiche.as_ref() != Some(&fiche);
    if fiche_changee {
        engine.state.write().player_sheet = fiche.clone();
        *derniere_fiche = Some(fiche);
        for evenement in [
            "UNIT_STATS",
            "UNIT_ATTACK_POWER",
            "UNIT_RANGED_ATTACK_POWER",
            "UNIT_RESISTANCES",
            // Palier B : sans lui, les cotes changent sans que la fiche
            // ouverte s'en apercoive.
            "COMBAT_RATING_UPDATE",
        ] {
            declencher_evenement_lua(&engine, "sync_lua_character_system", evenement, &["player"]);
        }
    }

    let visible = engine
        .lua
        .load("return CharacterFrame ~= nil and CharacterFrame:IsShown() == true")
        .eval::<bool>()
        .unwrap_or(false);

    // Signature de l'onglet affiché. Sans elle, changer d'onglet ne déclenchait
    // aucun export : ni les statistiques ni la visibilité du parent ne bougent,
    // et Compétences ou Réputations restait figé sur l'onglet précédent alors
    // que l'état Lua, lui, était juste.
    let signature_onglets = engine
        .lua
        .load(
            r#"
            local marques = {}
            for _, nom in ipairs(CHARACTERFRAME_SUBFRAMES or {}) do
                local f = _G[nom]
                marques[#marques + 1] = (f and f:IsShown()) and "1" or "0"
            end
            -- TSK-628 : le panneau de detail d'une faction n'est pas un
            -- sous-onglet. Cliquer une ligne l'ouvre cote Lua sans toucher
            -- aucune des marques ci-dessus : mesure en jeu (run2), le panneau
            -- etait montre et l'arene gardait l'ecran d'avant.
            marques[#marques + 1] = (ReputationDetailFrame and ReputationDetailFrame:IsShown())
                and "D" or "-"
            return table.concat(marques)
        "#,
        )
        .eval::<String>()
        .unwrap_or_default();

    // TSK-634 : signature des dix-neuf emplacements. Les caracteristiques se
    // mettaient a jour en direct et pas les icones : `fiche_changee` ne suit
    // que `PlayerSheet`, et equiper une piece ne touche ni la visibilite, ni
    // l'onglet, ni une statistique dans le cas general. Le Lua avait bien la
    // bonne icone -- le bouton la portait -- mais l'arene gardait l'export de
    // l'ouverture, et il fallait refermer la fiche pour la voir.
    let signature_equipement = {
        let etat = engine.state.read();
        etat.equipment
            .iter()
            .map(|piece| match piece {
                Some(objet) => format!("{}:{}", objet.id, objet.icon),
                None => "-".to_string(),
            })
            .collect::<Vec<_>>()
            .join(",")
    };
    let equipement_change =
        derniere_signature_equipement.as_deref() != Some(signature_equipement.as_str());
    *derniere_signature_equipement = Some(signature_equipement);

    // TSK-627 : meme classe de defaut pour l'onglet « Competences ». Replier
    // une categorie, ou recevoir une competence du serveur pendant que
    // l'onglet est ouvert, ne touche ni la visibilite, ni l'onglet affiche, ni
    // `PlayerSheet`, ni l'equipement : le Lua se mettait a jour et l'arene
    // gardait l'export de l'ouverture. Le drapeau de pliage fait partie de la
    // signature, puisque c'est lui que le clic change.
    let signature_competences = {
        let etat = engine.state.read();
        etat.skills
            .iter()
            .map(|l| format!("{}:{}:{}:{}", l.name, l.rank, l.max_rank, l.is_expanded))
            .collect::<Vec<_>>()
            .join(",")
    };
    let competences_changees =
        derniere_signature_competences.as_deref() != Some(signature_competences.as_str());
    *derniere_signature_competences = Some(signature_competences);

    // TSK-628 : l'onglet « Reputation » plie sur le meme defaut. Le pliage et
    // la faction suivie ne changent rien d'autre dans l'etat, et le standing
    // arrive du serveur sans toucher la fiche.
    let signature_reputations = {
        let etat = engine.state.read();
        etat.factions
            .iter()
            .map(|f| format!("{}:{}:{}:{}", f.name, f.bar_value, f.is_collapsed, f.is_watched))
            .collect::<Vec<_>>()
            .join(",")
    };
    let reputations_changees =
        derniere_signature_reputations.as_deref() != Some(signature_reputations.as_str());
    *derniere_signature_reputations = Some(signature_reputations);

    // Réexporter à chaque frame reconstruirait l'arène en continu ; ne rien
    // réexporter laisserait la fiche affichée avec les chiffres de son
    // ouverture. D'où les deux seuls déclencheurs : elle s'ouvre ou se ferme,
    // ou ses valeurs ont bougé pendant qu'elle est ouverte.
    let onglet_change = derniere_signature_onglets.as_deref() != Some(signature_onglets.as_str());
    if *derniere_visibilite == Some(visible)
        && !onglet_change
        && !(visible && fiche_changee)
        && !(visible && equipement_change)
        && !(visible && competences_changees)
        && !(visible && reputations_changees)
    {
        return;
    }
    *derniere_signature_onglets = Some(signature_onglets);
    if visible {
        executer_script_lua(
            &engine,
            "sync_lua_character_system",
            "if PaperDollFrame_UpdateStats then PaperDollFrame_UpdateStats() end",
        );
    }
    if *derniere_visibilite != Some(visible) {
        info!("[gui_host] Fiche de personnage : affichage {:?} -> {visible}", *derniere_visibilite);
    }
    *derniere_visibilite = Some(visible);

    let roots = UiFamily::Character.root_frames();
    let sub_arena = build_widget_arena_from_lua(&engine.lua, &roots);
    merge_lua_sub_arena_into_gui_state(&mut gui_state, sub_arena, &roots, screen);
}

/// TSK-645 -- Le raccourci des talents en mode Lua. Comme pour la fiche de
/// personnage, passer par `ToggleTalentFrame` plutot que par un `Show` force
/// fait suivre le chemin du client : c'est lui qui refuse d'ouvrir sous le
/// niveau 10 et qui choisit l'onglet.
pub fn lua_talent_toggle_system(
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<crate::keybindings::KeyBindings>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
) {
    if !crate::keybindings::action_just_pressed(&bindings, &keys, crate::keybindings::Action::ToggleTalentsMenu) {
        return;
    }
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    executer_script_lua(
        &engine,
        "lua_talent_toggle_system",
        "if ToggleTalentFrame then ToggleTalentFrame() end",
    );
}

/// TSK-674 -- Les panneaux du client qu'aucune touche n'atteignait.
///
/// Ils existent et se montent, mais rien ne les ouvrait : la fiche, le
/// grimoire et les talents avaient chacun leur systeme, les autres n'avaient
/// personne. Plutot qu'un systeme de plus par panneau, une table -- chaque
/// ligne est une action et l'appel du FrameXML qui lui correspond.
///
/// Les appels passent par les fonctions du client (`ToggleQuestLog`,
/// `VideoOptionsFrame_Toggle`...) et non par un `Show` force : c'est le client
/// qui sait refermer un panneau concurrent et choisir son onglet. Les quatre
/// dernieres lignes ouvrent des fenetres que le serveur pilote normalement
/// (banque, marchand, hotel des ventes, vol, courrier) : la touche ne sert
/// qu'a les regarder.
const BASCULES_DE_PANNEAU: &[(crate::keybindings::Action, &str)] = &[
    (crate::keybindings::Action::ToggleClientVideoOptions, "if VideoOptionsFrame_Toggle then VideoOptionsFrame_Toggle() end"),
    (crate::keybindings::Action::ToggleQuestLogPanel, "if QuestLogFrame and ToggleFrame then ToggleFrame(QuestLogFrame) end"),
    (crate::keybindings::Action::ToggleSocialPanel, "if ToggleFriendsFrame then ToggleFriendsFrame(1) end"),
    (crate::keybindings::Action::ToggleAchievementPanel, "if ToggleAchievementFrame then ToggleAchievementFrame() end"),
    (crate::keybindings::Action::ToggleWorldMapPanel, "if ToggleWorldMap then ToggleWorldMap() end"),
    (crate::keybindings::Action::TogglePvpPanel, "if TogglePVPFrame then TogglePVPFrame() end"),
    (crate::keybindings::Action::ToggleBankPanel, "if BankFrame and ToggleFrame then ToggleFrame(BankFrame) end"),
    (crate::keybindings::Action::ToggleMerchantPanel, "if MerchantFrame and ToggleFrame then ToggleFrame(MerchantFrame) end"),
    (crate::keybindings::Action::ToggleAuctionPanel, "if AuctionFrame and ToggleFrame then ToggleFrame(AuctionFrame) end"),
    (crate::keybindings::Action::ToggleTaxiPanel, "if TaxiFrame and ToggleFrame then ToggleFrame(TaxiFrame) end"),
    (crate::keybindings::Action::ToggleMailPanel, "if MailFrame and ToggleFrame then ToggleFrame(MailFrame) end"),
    (crate::keybindings::Action::ToggleArmory, "if Quest3DArmory_Toggle then Quest3DArmory_Toggle('player') end"),
    // Deux actions sur la cible : elles passent par le client, donc par le
    // serveur (`CMSG_INSPECT`, `CMSG_INITIATE_TRADE`), pas par un `Show` force.
    (crate::keybindings::Action::ToggleHelpPanel, "if ToggleHelpFrame then ToggleHelpFrame() end"),
    (crate::keybindings::Action::InspectTarget, "if InspectUnit and UnitExists('target') then InspectUnit('target') end"),
    (crate::keybindings::Action::TradeWithTarget, "if InitiateTrade and UnitExists('target') then InitiateTrade('target') end"),
];

/// TSK-674 -- tire la bascule du panneau dont la touche vient d'etre frappee.
pub fn lua_panel_toggle_system(
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<crate::keybindings::KeyBindings>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    chat_log: Option<ResMut<crate::chat_ui::ChatLog>>,
) {
    let mut chat_log = chat_log;
    let frappees: Vec<&(crate::keybindings::Action, &str)> = BASCULES_DE_PANNEAU
        .iter()
        .filter(|(action, _)| crate::keybindings::action_just_pressed(&bindings, &keys, *action))
        .collect();
    if frappees.is_empty() {
        return;
    }
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    for (action, script) in frappees {
        // Chaque ligne commence par `if <Fonction> ...` : si la famille qui
        // la definit n'est pas montee, la touche ne faisait rien, en silence,
        // et l'on croyait l'assignation perdue. Le dire dans le chat.
        if !panneau_disponible(&engine.lua, script) {
            let message = format!("« {} » : cet écran n'est pas encore disponible.", action.label());
            warn!("[gui_host] {message}");
            if let Some(log) = chat_log.as_mut() {
                log.push_system(&message);
            }
            continue;
        }
        info!("[gui_host] Panneau « {} » : bascule demandee", action.label());
        executer_script_lua(&engine, "lua_panel_toggle_system", script);
    }
}

/// La fonction du FrameXML que la ligne appelle existe-t-elle ? C'est le mot
/// qui suit `if` dans chaque script de `BASCULES_DE_PANNEAU`.
fn panneau_disponible(lua: &Lua, script: &str) -> bool {
    let Some(fonction) = script.split_whitespace().nth(1) else { return false };
    lua.globals()
        .get::<LuaValue>(fonction)
        .map(|v| !v.is_nil())
        .unwrap_or(false)
}

/// TSK-645 -- Alimente l'ecran des talents et renvoie ses demandes au serveur.
///
/// Deux sens, et deux sources qui ne se melangent pas : la grille (noms,
/// icones, rangees, prerequis) vient du client via `Talent.dbc`, les rangs
/// appris et les points libres viennent du serveur (`SMSG_TALENTS_INFO`).
/// Dans l'autre sens, un talent pose a l'ecran n'est qu'une demande : la file
/// `pending_learn_talents` part en `CMSG_LEARN_TALENT` et le rang reel ne
/// bouge qu'au paquet suivant du serveur.
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn sync_lua_talent_system(
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    registry: Option<Res<UiFamilyRegistry>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    talents: Res<crate::talent_catalog::PlayerTalents>,
    icon_cache: Res<crate::icon_cache::IconCache>,
    apparence: Res<crate::net_movement::LocalPlayerAppearance>,
    world_conn: Option<Res<crate::net_movement::WorldConnection>>,
    mut catalogue: Local<Option<crate::talent_catalog::TalentCatalog>>,
    mut catalogue_tente: Local<bool>,
    mut derniere_signature: Local<Option<String>>,
    mut derniere_visibilite: Local<Option<bool>>,
    mut derniers_defilements: Local<Vec<(String, i32)>>,
    mut dernier_onglet: Local<String>,
) {
    if !registry.as_ref().map(|r| r.is_lua(UiFamily::Talents)).unwrap_or(false) {
        return;
    }
    let Ok(window) = windows.single() else { return };
    let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };

    // Les deux tables ne changent jamais : elles sont lues une fois, et une
    // seule, meme si le client n'est pas monte (d'ou le drapeau separe, sans
    // lequel chaque frame retenterait l'ouverture).
    if !*catalogue_tente {
        *catalogue_tente = true;
        *catalogue = icon_cache
            .mpq()
            .and_then(crate::talent_catalog::TalentCatalog::from_mpq);
        match catalogue.as_ref() {
            Some(c) => info!("[gui_host] Talents : {} arbres lus du client", c.tabs_for_class(apparence.class).len()),
            None => warn!("[gui_host] Talents : `Talent.dbc` introuvable, l'ecran restera vide"),
        }
    }

    // Ce qui change oblige à refaire la grille et les glyphes : la classe, les rangs
    // confirmés, les points libres, le groupe actif, les glyphes du groupe, et le niveau du joueur.
    let player_level = engine.state.read().player.level.max(1);
    // TSK-807 : type de talents de la famille du familier actif (-1 sans familier), et son GUID.
    let (type_talent_familier, entree_familier) = {
        let st = engine.state.read();
        let t = st
            .pet
            .as_ref()
            .filter(|u| u.exists)
            .and_then(|_| st.famille_par_creature.get(&st.pet_entree))
            .and_then(|f| st.familles_creature.get(f))
            .map_or(-1, |f| f.talent);
        (t, st.pet_entree)
    };
    let signature = {
        let mut rangs: Vec<String> =
            talents.learned_ranks.iter().map(|(id, r)| format!("{id}:{r}")).collect();
        rangs.sort();
        // TSK-1362 : les rangs de la specialisation inactive comptent aussi.
        for (i, g) in talents.rangs_des_groupes.iter().enumerate() {
            let mut v: Vec<String> = g.iter().map(|(id, r)| format!("g{i}:{id}:{r}")).collect();
            v.sort();
            rangs.extend(v);
        }
        let glyphes_str: Vec<String> = talents
            .group_glyphs
            .iter()
            .map(|g| g.iter().map(|id| id.to_string()).collect::<Vec<_>>().join(","))
            .collect();
        let mut rangs_familier: Vec<String> =
            talents.familier_rangs.iter().map(|(id, r)| format!("{id}:{r}")).collect();
        rangs_familier.sort();
        format!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            type_talent_familier,
            entree_familier,
            talents.familier_points,
            rangs_familier.join(","),
            apparence.class,
            talents.unspent_points,
            talents.active_group,
            talents.num_groups,
            player_level,
            glyphes_str.join(";"),
            rangs.join(",")
        )
    };
    let signature_changee = derniere_signature.as_deref() != Some(signature.as_str());
    if signature_changee {
        if let Some(catalogue) = catalogue.as_ref() {
            let arbres = crate::talent_catalog::arbres_de_la_classe(
                catalogue,
                apparence.class,
                &icon_cache,
                &talents.learned_ranks,
            );
            let mut all_group_glyphs = Vec::new();
            for g_glyphs in &talents.group_glyphs {
                all_group_glyphs.push(crate::talent_catalog::glyphes_du_groupe(
                    catalogue,
                    g_glyphs,
                    player_level,
                    &icon_cache,
                ));
            }
            if all_group_glyphs.is_empty() {
                all_group_glyphs.push(crate::talent_catalog::glyphes_du_groupe(
                    catalogue,
                    &[],
                    player_level,
                    &icon_cache,
                ));
            }
            let active_idx = (talents.active_group.max(1) as usize - 1).min(all_group_glyphs.len().saturating_sub(1));
            let active_glyphs = all_group_glyphs.get(active_idx).cloned().unwrap_or_else(quest3d_lua::state::glyphes_wotlk_par_defaut);

            let mut etat = engine.state.write();
            etat.talent_tabs = arbres;
            etat.unspent_talent_points = talents.unspent_points;
            etat.pet_talent_tabs = crate::talent_catalog::arbres_du_familier(
                catalogue,
                type_talent_familier,
                &icon_cache,
                &talents.familier_rangs,
            );
            etat.pet_unspent_talent_points = talents.familier_points;
            etat.num_talent_groups = talents.num_groups.max(1);
            etat.active_talent_group = talents.active_group.max(1);
            etat.arbres_principaux = talents.arbres_principaux.clone();
            etat.rangs_des_groupes = talents.rangs_des_groupes.clone();
            etat.glyph_sockets = active_glyphs;
            etat.talent_group_glyphs = all_group_glyphs;
        }
        *derniere_signature = Some(signature);
    }

    // Les demandes posées à l'écran repartent au serveur (talents et changement de spé).
    // La file n'est vidée que par l'envoi : hors connexion, vider quand même ferait
    // disparaître l'action cliquée sans que rien ne soit appris/activé.
    if let Some(conn) = world_conn.as_ref() {
        if let Ok(guard) = conn.handle.lock() {
            if let Some(handle) = guard.as_ref() {
                // Accord de la remise a zero (`ConfirmTalentWipe`) : le GUID est celui du maitre qui l'a proposee.
                let accord = {
                    let mut etat = engine.state.write();
                    if std::mem::take(&mut etat.pending_talent_wipe_confirm) { etat.talent_wipe_npc.take() } else { None }
                };
                if let Some(npc) = accord {
                    let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::ConfirmTalentWipe(npc));
                    info!("[Talents] remise a zero acceptee aupres de 0x{npc:X}");
                }
                // TSK-1347 : Cata, l'arbre principal part avant les talents (le serveur refuse un talent hors de lui).
                let arbre = engine.state.write().pending_primary_tree.take();
                if let Some(rang) = arbre {
                    let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::SetPrimaryTalentTree(rang));
                    info!("[Talents] CMSG_SET_PRIMARY_TALENT_TREE (arbre {rang})");
                }
                let (demandes, pending_group, demandes_familier, guid_familier) = {
                    let mut etat = engine.state.write();
                    (
                        std::mem::take(&mut etat.pending_learn_talents),
                        etat.pending_talent_group.take(),
                        std::mem::take(&mut etat.pending_learn_pet_talents),
                        etat.pet.as_ref().filter(|u| u.exists).map_or(0, |u| u.guid),
                    )
                };
                if guid_familier != 0 && demandes_familier.len() > 1 {
                    // Plusieurs talents d'un apercu : un seul paquet, comme le client d'origine.
                    let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::PetLearnTalents {
                        pet_guid: guid_familier,
                        talents: demandes_familier.clone(),
                    });
                } else if guid_familier != 0 {
                    for (talent_id, requested_rank) in &demandes_familier {
                        let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::PetLearnTalent {
                            pet_guid: guid_familier,
                            talent_id: *talent_id,
                            requested_rank: *requested_rank,
                        });
                        info!("[Talents] CMSG_PET_LEARN_TALENT (talent #{talent_id}, rang {requested_rank})");
                    }
                }
                // TSK-1000 : plusieurs talents d'un apercu partent en bloc (`CMSG_LEARN_PREVIEW_TALENTS`),
                // comme le client ; un seul garde `CMSG_LEARN_TALENT`.
                if demandes.len() > 1 {
                    info!("[Talents] CMSG_LEARN_PREVIEW_TALENTS ({} talents)", demandes.len());
                    let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::LearnPreviewTalents(demandes.clone()));
                } else {
                    for (talent_id, requested_rank) in &demandes {
                        let _ = handle.commands_tx.send(
                            quest3d_net::world::WorldCommand::LearnTalent {
                                talent_id: *talent_id,
                                requested_rank: *requested_rank,
                            },
                        );
                        info!("[Talents] CMSG_LEARN_TALENT (talent #{talent_id}, rang {requested_rank})");
                    }
                }
                // Changer de specialisation n'a pas d'opcode : le client 3.3.5a
                // lance le sort d'activation du groupe. Son propre FrameXML le
                // dit -- `TALENT_ACTIVATION_SPELLS` (Constants.lua:139) et le
                // bouton grise tant que `IsCurrentSpell` est vrai
                // (Blizzard_TalentUI.lua:549) -- et le serveur le prend par la
                // meme porte (`EffectActivateSpec` -> `ActivateSpec`,
                // SpellEffects.cpp:6385). `CMSG_SET_ACTIVE_TALENT_GROUP_OBSOLETE`,
                // essaye d'abord, est jete par AzerothCore.
                if let Some(groupe) = pending_group {
                    if let Some(sort) = SORTS_D_ACTIVATION_DE_SPE.get(groupe.saturating_sub(1) as usize) {
                        let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::CastSpell {
                            spell_id: *sort,
                            // Un sort sur soi : `TARGET_FLAG_SELF`.
                            target_guid: 0,
                        });
                        info!("[Talents] activation de la spe {groupe} par le sort {sort}");
                    } else {
                        warn!("[Talents] pas de sort d'activation pour la spe {groupe}");
                    }
                }
            }
        }
    }

    let visible: bool = engine
        .lua
        .load("return PlayerTalentFrame ~= nil and PlayerTalentFrame:IsShown() or false")
        .eval()
        .unwrap_or(false);

    // Memes deux declencheurs que la fiche de personnage : l'ecran s'ouvre ou
    // se ferme, ou ses valeurs bougent pendant qu'il est ouvert.
    // TSK-793 : un clic sur un onglet change l'arbre cote Lua sans toucher ni la
    // visibilite ni les rangs : l'arene gardait l'arbre d'avant (le clic
    // « ne marchait » qu'une fois sur deux, quand autre chose forcait un export).
    let onglet: String = engine
        .lua
        .load("return PlayerTalentFrame and PanelTemplates_GetSelectedTab and tostring(PanelTemplates_GetSelectedTab(PlayerTalentFrame)) .. ':' .. tostring(PlayerTalentFrame.talentGroup) .. ':' .. tostring(selectedSpec) or ''")
        .eval()
        .unwrap_or_default();
    let onglet_change = *dernier_onglet != onglet;
    *dernier_onglet = onglet;
    // TSK-1068 : la molette ou la barre deplacent la liste sans rien montrer ni cacher.
    let defilements = etat_des_defilements(&engine.lua, &gui_state, &UiFamily::Talents.root_frames());
    let defilement_change = *derniers_defilements != defilements;
    *derniers_defilements = defilements;
    if *derniere_visibilite == Some(visible) && !(visible && (signature_changee || onglet_change || defilement_change)) {
        return;
    }
    if visible && signature_changee {
        // TSK-792 : le client d'origine relit les boutons d'un arbre sur ces
        // deux evenements (`PlayerTalentFrame_OnEvent` -> `PlayerTalentFrame_Refresh`
        // -> `TalentFrame_Update`). `PlayerTalentFrame_Update` seul ne touche ni
        // les rangs des boutons ni l'activation des branches : le compteur restait
        // a l'ancienne valeur et les talents dependants ne se debloquaient pas.
        declencher_evenement_lua(&engine, "sync_lua_talent_system", "CHARACTER_POINTS_CHANGED", &["-1"]);
        declencher_evenement_lua(&engine, "sync_lua_talent_system", "PLAYER_TALENT_UPDATE", &[]);
        executer_script_lua(
            &engine,
            "sync_lua_talent_system",
            "if PlayerTalentFrame_Update then PlayerTalentFrame_Update() end",
        );
    }
    if *derniere_visibilite != Some(visible) {
        info!("[gui_host] Ecran des talents : affichage {:?} -> {visible}", *derniere_visibilite);
    }
    *derniere_visibilite = Some(visible);

    let roots = UiFamily::Talents.root_frames();
    let sub_arena = build_widget_arena_from_lua(&engine.lua, &roots);
    merge_lua_sub_arena_into_gui_state(&mut gui_state, sub_arena, &roots, screen);
    // TSK-1068 : la portee de defilement de l'arbre (onze rangees dans une fenetre de 332 px)
    // n'etait jamais calculee : la barre restait cachee, les rangees du bas inaccessibles.
    if visible && mettre_a_jour_les_plages_de_defilement(&engine.lua, &gui_state, &roots) {
        let sub_arena = build_widget_arena_from_lua(&engine.lua, &roots);
        merge_lua_sub_arena_into_gui_state(&mut gui_state, sub_arena, &roots, screen);
    }
}

/// Familles montees en jeu sans systeme dedie : leur affichage est pilote par
/// le Lua (micro-bouton, touche, evenement serveur), l'hote ne fait que suivre.
pub const FAMILLES_A_LA_DEMANDE: &[UiFamily] =
    &[UiFamily::Party, UiFamily::Spellbook, UiFamily::PVP, UiFamily::Taxi, UiFamily::Auction, UiFamily::Trade, UiFamily::Inspect, UiFamily::Social, UiFamily::GameMenu, UiFamily::Minimap, UiFamily::Buffs, UiFamily::Dialogue, UiFamily::Quest, UiFamily::Popups, UiFamily::Bank, UiFamily::Merchant, UiFamily::Stable, UiFamily::TradeSkill, UiFamily::Mail, UiFamily::Loot, UiFamily::ItemText, UiFamily::WorldMap, UiFamily::Calendar, UiFamily::Achievements, UiFamily::Registrar, UiFamily::Armory, UiFamily::DressUp, UiFamily::Trainer];

/// Signature d'affichage des cadres racines d'une famille.
fn signature_d_affichage(lua: &Lua, racines: &[&str]) -> String {
    racines
        .iter()
        .map(|nom| {
            let vu = lua
                .globals()
                .get::<Option<LuaTable>>(*nom)
                .ok()
                .flatten()
                .and_then(|t| t.get::<Option<bool>>("isShown").ok().flatten())
                .unwrap_or(false);
            if vu { '1' } else { '0' }
        })
        .collect()
}

/// TSK-1182 : enfants nommes d'UIParent deja la avant les addons tiers (FrameXML, familles).
const CADRES_AVANT_ADDONS: &str = "__quest3d_cadres_avant_addons";

fn noter_les_cadres_avant_addons(lua: &Lua) {
    executer_sur_lua(
        lua,
        "noter_les_cadres_avant_addons",
        "local t = {} for _, c in ipairs(UIParent and UIParent.__children or {}) do local n = c.__name or c.name if n then t[n] = true end end __quest3d_cadres_avant_addons = t",
    );
}

/// TSK-1182 : cadres de premier niveau crees par les addons tiers (sous-titres de Spoken) : enfants
/// nommes d'UIParent absents avant les addons et racines d'aucune famille. Aucune famille ne les
/// exportait, ils n'atteignaient jamais l'ecran.
fn racines_des_addons(lua: &Lua, racines_des_familles: &HashSet<&str>) -> Vec<String> {
    let g = lua.globals();
    let Ok(Some(avant)) = g.get::<Option<LuaTable>>(CADRES_AVANT_ADDONS) else { return Vec::new() };
    let Some(enfants) = g
        .get::<Option<LuaTable>>("UIParent")
        .ok()
        .flatten()
        .and_then(|u| u.get::<Option<LuaTable>>("__children").ok().flatten())
    else {
        return Vec::new();
    };
    enfants
        .sequence_values::<LuaTable>()
        .filter_map(|c| c.ok().and_then(|c| quest3d_lua::api::frame::nom_de_widget(&c)))
        .filter(|n| !racines_des_familles.contains(n.as_str()) && !avant.contains_key(n.as_str()).unwrap_or(true))
        .collect()
}

/// TSK-1182 : affichage, textes et opacites des cadres d'addons visibles : un sous-titre change de
/// texte sans rien montrer ni cacher.
fn signature_des_addons(lua: &Lua, racines: &[String]) -> String {
    let script = r#"
        local out = {}
        local function visiter(f, prof)
            if prof > 8 or not f.isShown then return end
            out[#out + 1] = (f.__name or "") .. string.format("%.1f", f.GetAlpha and f:GetAlpha() or 1)
            for _, r in ipairs(f.__regions or {}) do
                if r.text then out[#out + 1] = r.text .. string.format("%.1f", r.GetAlpha and r:GetAlpha() or 1) end
            end
            for _, c in ipairs(f.__children or {}) do visiter(c, prof + 1) end
        end
        for _, nom in ipairs(...) do out[#out + 1] = nom local f = _G[nom] if f then visiter(f, 0) end end
        return table.concat(out, "|")
    "#;
    lua.load(script).call::<String>(racines.to_vec()).unwrap_or_default()
}

#[cfg(test)]
mod tsk1182_cadres_d_addons {
    use super::*;

    #[test]
    fn un_cadre_d_addon_sous_uiparent_est_une_racine_et_son_texte_change_la_signature() {
        let engine = LuaEngine::new().unwrap();
        engine.lua.load(r#"if not UIParent then UIParent = CreateFrame("Frame", "UIParent") end CreateFrame("Frame", "CadreDuJeu", UIParent)"#).exec().unwrap();
        noter_les_cadres_avant_addons(&engine.lua);
        engine
            .lua
            .load(r#"
                local f = CreateFrame("Frame", "SousTitreAddon", UIParent)
                f:SetSize(512, 100) f:SetPoint("BOTTOM", UIParent, "BOTTOM", 0, 336)
                SousTitreAddon.ligne = f:CreateFontString(nil, "OVERLAY", "GameFontNormalLarge")
                SousTitreAddon.ligne:SetText("Bonjour") f:Show()
                CreateFrame("Frame", "RacineDeFamille", UIParent)
            "#)
            .exec()
            .unwrap();
        let familles: HashSet<&str> = ["RacineDeFamille"].into_iter().collect();
        let noms = racines_des_addons(&engine.lua, &familles);
        assert_eq!(noms, vec!["SousTitreAddon".to_string()]);
        let avant = signature_des_addons(&engine.lua, &noms);
        engine.lua.load(r#"SousTitreAddon.ligne:SetText("Au revoir")"#).exec().unwrap();
        assert_ne!(avant, signature_des_addons(&engine.lua, &noms));
        let arene = build_widget_arena_from_lua(&engine.lua, &["SousTitreAddon"]);
        assert!(!arene.nodes.is_empty());
    }

    /// TSK-1354 : `WowStyle1DropdownTemplate` : le texte s'ancre `TOPRIGHT` sur la fleche soeur (`relativeKey`). Dans
    /// le jeu, la mise en page le placait sur le bord gauche du menu (largeur negative, texte cache).
    #[test]
    fn tsk1354_le_texte_du_menu_finit_a_la_fleche() {
        let engine = LuaEngine::new().unwrap();
        let lua = quest3d_lua::framexml::Compilateur::compiler_moderne(r#"<Ui><DropdownButton name="MenuT1354" virtual="true"><Size x="60" y="24"/><Layers><Layer level="BACKGROUND"><Texture parentKey="Background"><Anchors><Anchor point="TOPLEFT" x="-9" y="8"/><Anchor point="BOTTOMRIGHT" x="8" y="-9"/></Anchors></Texture></Layer><Layer level="OVERLAY"><Texture parentKey="Arrow"><Size x="16" y="16"/><Anchors><Anchor point="RIGHT" relativePoint="RIGHT" x="-1" y="0"/></Anchors></Texture><FontString parentKey="Text" inherits="GameFontHighlight" wordwrap="false" justifyH="LEFT"><Size x="0" y="10"/><Anchors><Anchor point="TOPRIGHT" relativeKey="$parent.Arrow" relativePoint="LEFT"/><Anchor point="TOPLEFT" x="9" y="-7"/></Anchors></FontString></Layer></Layers></DropdownButton><Frame name="Hote1354" parent="UIParent"><Size x="400" y="100"/><Anchors><Anchor point="CENTER"/></Anchors><Frames><DropdownButton parentKey="Menu" inherits="MenuT1354"><Size x="150" y="24"/><Anchors><Anchor point="TOPLEFT" x="10" y="-10"/></Anchors></DropdownButton></Frames></Frame></Ui>"#, "m.xml").unwrap();
        engine.lua.load("if not UIParent then UIParent = CreateFrame('Frame', 'UIParent') end").exec().unwrap();
        engine.lua.load(&lua).exec().unwrap();
        engine.lua.load("Hote1354.Menu.Text:SetText('Donjon aleatoire')").exec().unwrap();
        let arene = build_widget_arena_from_lua(&engine.lua, &["Hote1354"]);
        let texte = arene.nodes.iter().position(|n| n.text.as_deref() == Some("Donjon aleatoire")).expect("texte du menu dans l'arene");
        let cibles: Vec<String> = arene.nodes[texte].anchors.iter().map(|a| format!("{:?}>{:?}:{}", a.point, a.relative_to, a.relative_to.as_ref().map_or("parent".into(), |c| arene.find(c).map_or("INTROUVABLE".to_string(), |i| arene.nodes[i].name.clone())))).collect();
        let rects = quest3d_gui::layout::solve_layout(&arene, quest3d_gui::widget::Rect { x: 0.0, y: 0.0, w: 1920.0, h: 1080.0 });
        let r = rects.get(&texte).copied();
        assert!(r.is_some_and(|r| r.w > 100.0), "texte {r:?}, ancres {cibles:?}");
    }

    /// Le point du sous-titre s'ancre a droite d'un titre anonyme : l'ancre doit garder sa cible.
    #[test]
    fn une_ancre_sur_un_texte_anonyme_garde_sa_cible() {
        let engine = LuaEngine::new().unwrap();
        let nom: String = engine
            .lua
            .load(r#"
                if not UIParent then UIParent = CreateFrame("Frame", "UIParent") end
                local f = CreateFrame("Frame", "LigneAnonyme", UIParent)
                f:SetSize(512, 100) f:SetPoint("CENTER")
                local titre = f:CreateFontString(nil, "OVERLAY", "GameFontNormalLarge")
                titre:SetPoint("TOPLEFT", f, "TOP", -100, -10) titre:SetText("Sten Stoutarm")
                local point = f:CreateFontString(nil, "OVERLAY", "GameFontNormalLarge")
                point:SetPoint("LEFT", titre, "RIGHT", 6, 0) point:SetText("·")
                titre:SetWordWrap(false)
                return tostring(titre:GetName())
            "#)
            .eval()
            .unwrap();
        assert_eq!(nom, "", "le nom interne d'ancrage ne doit pas se voir");
        let arene = build_widget_arena_from_lua(&engine.lua, &["LigneAnonyme"]);
        let cibles: Vec<&String> = arene.nodes.iter().flat_map(|n| n.anchors.iter().filter_map(|a| a.relative_to.as_ref())).collect();
        let cible = cibles.iter().find(|c| c.starts_with("AnonymousRegion_")).expect("ancre vers le titre perdue");
        let titre = arene.find(cible).expect("le titre doit etre un noeud de l'arene");
        assert!(arene.nodes[titre].sans_retour_a_la_ligne, "SetWordWrap(false) perdu a l'export");
    }
}

/// Reexporte une famille a la demande quand ses cadres racines changent
/// d'affichage cote Lua. Meme remede que le chat (TSK-675) et les sacs
/// (TSK-578) : sans lui, un cadre ouvert en Lua n'atteint jamais l'ecran.
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn reexporter_les_familles_system(
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    registry: Option<Res<UiFamilyRegistry>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut signatures: Local<HashMap<UiFamily, String>>,
    mut derniere_generation: Local<i64>,
    mut dernier_export: Local<HashMap<UiFamily, quest3d_plateforme::time::Instant>>,
    mut en_attente: Local<HashSet<UiFamily>>,
    mut couts: Local<HashMap<UiFamily, quest3d_plateforme::time::Duration>>,
    mut addons: Local<(String, Option<quest3d_plateforme::time::Instant>)>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("reexporter_les_familles_system");
    // TSK-1061 : au plus une republication « de confort » (signature inchangee) par image.
    let mut confort_fait = false;
    let Some(registry) = registry else { return };
    let Ok(window) = windows.single() else { return };
    let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    // Un `Show`/`Hide` a eu lieu quelque part depuis la derniere image : une
    // famille ouverte peut avoir change d'onglet sans que ses racines bougent.
    let generation = engine
        .lua
        .globals()
        .get::<Option<i64>>(quest3d_lua::api::frame::GENERATION_AFFICHAGE)
        .ok()
        .flatten()
        .unwrap_or(0);
    let affichage_change = generation != *derniere_generation;
    *derniere_generation = generation;
    // TSK-1061 : cadres (et ancetres) dont l'affichage a change depuis la derniere image ; sans
    // cette table (moteur ancien), toute famille ouverte compte comme touchee.
    let touches: Option<HashSet<String>> = engine
        .lua
        .globals()
        .get::<Option<LuaTable>>(quest3d_lua::api::frame::RACINES_CHANGEES)
        .ok()
        .flatten()
        .map(|t| t.pairs::<String, LuaValue>().filter_map(|p| p.ok().map(|(k, _)| k)).collect());
    if touches.is_some() {
        if let Ok(vide) = engine.lua.create_table() {
            let _ = engine.lua.globals().set(quest3d_lua::api::frame::RACINES_CHANGEES, vide);
        }
    }
    for famille in FAMILLES_A_LA_DEMANDE {
        if !registry.is_lua(*famille) {
            continue;
        }
        let racines = famille.root_frames();
        let mut signature = signature_d_affichage(&engine.lua, &racines);
        let ouverte = signature.contains('1');
        // TSK-683 : changer de continent ou de zone ne montre ni ne cache rien,
        // mais remplace les tuiles ; sans cela l'ecran garderait l'ancienne carte.
        if *famille == UiFamily::WorldMap {
            let st = engine.state.read();
            signature.push_str(&format!("|{}:{}", st.map_continent, st.map_zone));
            // La fleche du joueur et la zone survolee changent sans rien montrer ni cacher.
            signature.push_str(&format!("|{}", st.zones_explorees.iter().map(|m| m.count_ones()).sum::<u32>()));
            for cle in ["Quest3D_CarteFleche", "Quest3D_CarteSurvol"] {
                let v = engine.lua.globals().get::<Option<String>>(cle).ok().flatten().unwrap_or_default();
                signature.push_str(&format!("|{v}"));
            }
        }
        signature.push_str(&signature_propre(&engine, *famille));
        let signature_inchangee = signatures.get(famille) == Some(&signature);
        let touchee = match &touches {
            Some(t) => racines.iter().any(|r| t.contains(*r)),
            None => affichage_change,
        };
        let demande = ouverte && (touchee || en_attente.contains(famille));
        if signature_inchangee && !demande {
            continue;
        }
        // Une famille ouverte en permanence (minicarte, auras, suivi de quetes) voit un `Show`/`Hide`
        // a presque chaque trame : republier sa sous-arene (~30 ms) a chaque fois ramenait le jeu a
        // 8 FPS. Sans changement de signature, au plus une republication toutes les 250 ms, la
        // derniere demande etant gardee en attente.
        //
        // TSK-1061 : a 8 images par seconde, 250 ms valaient deux images et la famille repartait
        // une image sur deux (~80 ms sur le PC). L'intervalle suit desormais le cout mesure de la
        // famille (au moins huit fois ce cout, jamais moins de 250 ms), et une seule republication
        // de ce genre passe par image.
        if signature_inchangee {
            let intervalle = quest3d_plateforme::time::Duration::from_millis(250).max(couts.get(famille).copied().unwrap_or_default() * 8);
            if confort_fait || dernier_export.get(famille).is_some_and(|t| t.elapsed() < intervalle) {
                en_attente.insert(*famille);
                continue;
            }
            confort_fait = true;
        }
        en_attente.remove(famille);
        dernier_export.insert(*famille, quest3d_plateforme::time::Instant::now());
        signatures.insert(*famille, signature);
        let debut = quest3d_plateforme::time::Instant::now();
        let _famille = crate::profil_systemes::Chrono::demarrer_nomme("famille:", &format!("{famille:?}"));
        let sub_arena = build_widget_arena_from_lua(&engine.lua, &racines);
        merge_lua_sub_arena_into_gui_state(&mut gui_state, sub_arena, &racines, screen);
        // TSK-682 : sans plage calculee, `SetVerticalScroll` bornait tout a 0 : la molette et les
        // fleches de `KeyBindingFrameScrollFrame` (menu de jeu) ne faisaient rien.
        if ouverte && mettre_a_jour_les_plages_de_defilement(&engine.lua, &gui_state, &racines) {
            let sub_arena = build_widget_arena_from_lua(&engine.lua, &racines);
            merge_lua_sub_arena_into_gui_state(&mut gui_state, sub_arena, &racines, screen);
        }
        couts.insert(*famille, debut.elapsed());
    }
    // TSK-1182 : cadres des addons tiers, relus au plus tous les 100 ms (leurs textes changent sans Show/Hide).
    if addons.1.is_some_and(|t| t.elapsed() < quest3d_plateforme::time::Duration::from_millis(100)) {
        return;
    }
    addons.1 = Some(quest3d_plateforme::time::Instant::now());
    let des_familles: HashSet<&str> = registry.modes.keys().flat_map(|f| f.root_frames()).collect();
    let noms = racines_des_addons(&engine.lua, &des_familles);
    if noms.is_empty() {
        return;
    }
    let signature = signature_des_addons(&engine.lua, &noms);
    if addons.0 == signature {
        return;
    }
    addons.0 = signature;
    let racines: Vec<&str> = noms.iter().map(String::as_str).collect();
    let _famille = crate::profil_systemes::Chrono::demarrer_nomme("famille:", "Addons");
    let sub_arena = build_widget_arena_from_lua(&engine.lua, &racines);
    merge_lua_sub_arena_into_gui_state(&mut gui_state, sub_arena, &racines, screen);
}

/// Ce qu'une famille change sans rien montrer ni cacher, et qui doit pourtant la faire redessiner.
/// TSK-1032 : l'armurerie compte ses rafraichissements (`Quest3DArmory.version`) ; pour une cible
/// inspectee, passer d'un onglet d'une ligne a un autre laissait l'ancien a l'ecran.
/// TSK-1052 : les icones de la fenetre d'inspection changent a l'arrivee des objets inspectes, sans
/// Show/Hide ; la signature porte donc les objets de la cible.
pub(crate) fn signature_propre(engine: &LuaEngine, famille: UiFamily) -> String {
    match famille {
        UiFamily::Armory => {
            let v = engine.lua.load("return Quest3DArmory and Quest3DArmory.version or 0").eval::<i64>().unwrap_or(0);
            format!("|v{v}")
        }
        UiFamily::Inspect => {
            let s = engine.state.read();
            let ids: Vec<String> = s.inspect.equipment.iter().map(|o| o.as_ref().map_or(0, |o| o.id).to_string()).collect();
            format!("|{:?}|{}", s.inspect.guid, ids.join(","))
        }
        _ => String::new(),
    }
}

#[cfg(test)]
mod tsk677_panneau_absent {
    use super::*;

    /// Une touche assignee a un ecran non monte doit se reconnaitre comme
    /// telle, au lieu de partir dans le vide.
    #[test]
    fn un_ecran_non_monte_est_reconnu() {
        let engine = LuaEngine::new().unwrap();
        let hauts_faits = BASCULES_DE_PANNEAU
            .iter()
            .find(|(a, _)| *a == crate::keybindings::Action::ToggleAchievementPanel)
            .unwrap()
            .1;
        assert!(!panneau_disponible(&engine.lua, hauts_faits));
        engine.lua.load("function ToggleAchievementFrame() end").exec().unwrap();
        assert!(panneau_disponible(&engine.lua, hauts_faits));
    }
}

/// TSK-677 -- ouvre la saisie du chat du FrameXML au clavier.
///
/// Le chat natif ouvre sa propre saisie ; celui du FrameXML n'avait rien
/// d'equivalent, on ne pouvait y ecrire qu'apres un clic dans la zone. Le
/// `text` que pose `ChatFrame_OpenChat` n'est recopie que par
/// `ChatEdit_OnUpdate`, et aucun `OnUpdate` ne tourne ici : le `/` est donc
/// pose directement.
pub fn lua_chat_open_system(
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<crate::keybindings::KeyBindings>,
    registry: Option<Res<UiFamilyRegistry>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
) {
    use crate::keybindings::{action_just_pressed, Action};
    if !registry.as_ref().is_some_and(|r| r.is_lua(UiFamily::Chat)) || bindings.saisie_en_cours() {
        return;
    }
    let script = if action_just_pressed(&bindings, &keys, Action::OpenChatCommand) {
        "ChatFrame_OpenChat(''); local b = ChatEdit_GetActiveWindow(); if b then b:SetText('/') end"
    } else if action_just_pressed(&bindings, &keys, Action::ToggleChatLog) {
        "ChatFrame_OpenChat('')"
    } else {
        return;
    };
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    executer_script_lua(&engine, "lua_chat_open_system", script);
}

/// TSK-646 -- Raccourci clavier pour basculer l'écran de Recherche de Donjons en mode Lua.
pub fn lua_lfd_toggle_system(
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<crate::keybindings::KeyBindings>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
) {
    if !crate::keybindings::action_just_pressed(&bindings, &keys, crate::keybindings::Action::ToggleLFD) {
        return;
    }
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    executer_script_lua(
        &engine,
        "lua_lfd_toggle_system",
        "if ToggleLFDParentFrame then ToggleLFDParentFrame() end",
    );
}

/// TSK-646 -- Synchronise l'état de l'écran LFD/LFG (`LFDParentFrame`) et relaie ses intentions au serveur.
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn sync_lua_lfd_system(
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    registry: Option<Res<UiFamilyRegistry>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    world_conn: Option<Res<crate::net_movement::WorldConnection>>,
    catalogue: Option<Res<crate::donjons_lfg::CatalogueDesDonjons>>,
    mut infos_lfg: ResMut<crate::donjons_lfg::InfosLfgRecues>,
    mut cycle_lfg: ResMut<crate::donjons_lfg::EvenementsLfgRecus>,
    guid_local: Option<Res<crate::net_shared::LocalPlayerGuid>>,
    mut chat_log: Option<ResMut<crate::chat_ui::ChatLog>>,
    noms: Res<crate::net_entities::NameCache>,
    icones: Option<Res<crate::icon_cache::IconCache>>,
    noms_du_client: Option<Res<crate::social::NomsDuClient>>,
    mut initialized: Local<bool>,
    mut derniere_visibilite: Local<Option<bool>>,
    mut derniere_generation: Local<i64>,
) {
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };

    let profile = registry
        .as_ref()
        .map(|r| r.profile.clone())
        .unwrap_or_else(|| "wotlk-stock".to_string());

    // TSK-1348 : en Cata, l'interface 4.4 lit le meme etat : le catalogue (donjons, aleatoires, raids) y est pose une
    // fois ; sans lui, les aleatoires ouverts par le serveur ne trouvaient pas leur fiche (`donjons_lfg::appliquer`).
    if !*initialized && crate::hud_cata::cata_actif() {
        if let Some(c) = catalogue.as_ref() {
            *initialized = true;
            let mut etat = engine.state.write();
            etat.lfg.specific_dungeons = c.liste.clone();
            etat.lfg.catalogue_aleatoires = c.aleatoires.clone();
            etat.lfg.raids = c.raids.clone();
        }
    }
    // TSK-1296 : en Cata, la recherche de donjon est celle de l'interface 4.4.
    if !*initialized && !crate::hud_cata::cata_actif() {
        *initialized = true;
        // TSK-654 : le catalogue avant le FrameXML, qui le lit une fois
        // (`LFGDungeonList_Setup` : « this will never change »).
        if let Some(c) = catalogue.as_ref() {
            let mut etat = engine.state.write();
            etat.lfg.specific_dungeons = c.liste.clone();
            etat.lfg.catalogue_aleatoires = c.aleatoires.clone();
            etat.lfg.raids = c.raids.clone();
        }
        if let Err(e) = init_lfd_lua(&engine, &profile) {
            error!("[gui_host] Échec initialisation LFD Lua : {e}");
        } else {
            info!("[gui_host] Famille LFD Lua initialisée avec succès");
        }
        executer_lua!(&engine.lua, r#"
            SHOW_LFD_LEVEL = 1
            if LFDMicroButton then
                LFDMicroButton.minLevel = 1
                LFDMicroButton:Enable()
                LFDMicroButton:SetButtonState("NORMAL")
            end
        "#);
    }

    // Traiter les intentions réseau (Join, Leave, SetRoles, etc.)
    if let Some(conn) = world_conn.as_ref() {
        if let Ok(guard) = conn.handle.lock() {
            if let Some(handle) = guard.as_ref() {
                let (join_req, leave_req, roles_req, verrous_req, reponse_req, teleport_req, vote_req, lfr_req) = {
                    let mut etat = engine.state.write();
                    (
                        etat.pending_lfg_join.take(),
                        std::mem::take(&mut etat.pending_lfg_leave),
                        etat.pending_lfg_roles.take(),
                        std::mem::take(&mut etat.pending_lfg_lock_request),
                        etat.pending_lfg_proposal_response.take(),
                        etat.pending_lfg_teleport.take(),
                        etat.pending_lfg_boot_vote.take(),
                        etat.pending_lfr.take(),
                    )
                };
                // TSK-984 suite : navigateur de raids (`SearchLFGJoin` / `SearchLFGLeave`).
                if let Some(demande) = lfr_req {
                    let donjon = demande.unwrap_or_else(|| engine.state.read().lfg.lfr.recherche.unwrap_or(0));
                    let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::LfrRecherche { donjon, quitter: demande.is_none() });
                }
                // TSK-646 : ces trois gestes posaient une demande que personne n'envoyait.
                if let Some(accept) = reponse_req {
                    let id = engine.state.read().lfg.proposal.as_ref().map(|p| p.id);
                    if let Some(proposal_id) = id {
                        let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::LfgProposalResult { proposal_id, accept });
                    }
                }
                if let Some(out) = teleport_req {
                    let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::LfgTeleport { out });
                }
                if let Some(accord) = vote_req {
                    let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::LfgBootVote { accord });
                }
                // TSK-654 : une demande par sorte, meme si le FrameXML en
                // pose plusieurs dans l'image.
                for groupe in [false, true] {
                    if verrous_req.contains(&groupe) {
                        let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::LfgLockInfoRequest { groupe });
                    }
                }
                if let Some((_category, dungeons)) = join_req {
                    let roles_mask = {
                        let s = engine.state.read();
                        quest3d_net::world::lfg::roles_to_mask(
                            s.lfg.roles.leader,
                            s.lfg.roles.tank,
                            s.lfg.roles.healer,
                            s.lfg.roles.dps,
                        )
                    };
                    let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::LfgJoin {
                        roles: roles_mask,
                        dungeons,
                        comment: String::new(),
                    });
                }
                if leave_req {
                    let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::LfgLeave {
                        dungeon_id: 0,
                    });
                }
                if let Some(roles) = roles_req {
                    let mask = quest3d_net::world::lfg::roles_to_mask(roles.leader, roles.tank, roles.healer, roles.dps);
                    let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::LfgSetRoles {
                        roles: mask,
                    });
                }
            }
        }
    }

    // TSK-646 : file, proposition, verification des roles et vote annonces par le serveur.
    let mut a_reexporter = false;
    let moi = guid_local.as_ref().map_or(0, |g| g.0);
    for ev in std::mem::take(&mut cycle_lfg.0) {
        a_reexporter = true;
        let sortie = {
            let mut etat = engine.state.write();
            crate::donjons_lfg::appliquer_cycle_complet(
                &mut etat.lfg,
                ev,
                moi,
                |g| noms.players.get(&g).cloned().unwrap_or_default(),
                |zone| noms_du_client.as_ref().and_then(|n| n.zone(zone)).map_or_else(|| zone.to_string(), str::to_string),
            )
        };
        if let (Some(chat), Some(texte)) = (chat_log.as_mut(), sortie.message.as_deref()) {
            chat.push_system(texte);
        }
        for (nom, args) in sortie.evenements {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            if let Err(e) = engine.fire_event(nom, &args) {
                warn!("[lfd] {nom} : {e}");
            }
        }
    }

    // TSK-654 : reponse du serveur -> aleatoires, recompenses et verrous.
    for infos in std::mem::take(&mut infos_lfg.0) {
        a_reexporter = true;
        {
            let mut etat = engine.state.write();
            crate::donjons_lfg::appliquer(&mut etat.lfg, &infos, |id, affichage| {
                let nom = noms.items.get(&id).filter(|i| i.du_serveur).map(|i| i.name.clone()).unwrap_or_default();
                let icone = icones
                    .as_ref()
                    .and_then(|c| c.get_item_icon_name(affichage))
                    .map(|n| format!("Interface\\Icons\\{n}"))
                    .unwrap_or_default();
                (nom, icone)
            });
        }
        for ev in ["LFG_LOCK_INFO_RECEIVED", "LFG_UPDATE_RANDOM_INFO"] {
            if let Err(e) = engine.fire_event(ev, &[]) {
                warn!("[lfd] {ev} : {e}");
            }
        }
        info!("[lfd] {} aleatoire(s) ouvert(s), {} verrou(s) poses", engine.state.read().lfg.random_dungeons.len(), infos.verrous.len());
    }

    let visible = engine
        .lua
        .load("return LFDParentFrame ~= nil and LFDParentFrame:IsShown() == true")
        .eval::<bool>()
        .unwrap_or(false);
    // TSK-654 : la liste et le type changent sous un evenement, sans que le
    // cadre s'ouvre ou se ferme ; le compteur d'affichage et la reponse du
    // serveur declenchent aussi l'export tant que le cadre est visible.
    let generation = engine
        .lua
        .globals()
        .get::<Option<i64>>(quest3d_lua::api::frame::GENERATION_AFFICHAGE)
        .ok()
        .flatten()
        .unwrap_or(0);
    let bouge = visible && (a_reexporter || generation != *derniere_generation);
    *derniere_generation = generation;

    if *derniere_visibilite == Some(visible) && !bouge {
        return;
    }
    if *derniere_visibilite != Some(visible) {
        info!("[gui_host] LFD / Recherche de Donjons : affichage {:?} -> {visible}", *derniere_visibilite);
    }
    *derniere_visibilite = Some(visible);

    let Ok(window) = windows.single() else { return };
    let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());

    let roots = UiFamily::LFD.root_frames();
    let sub_arena = build_widget_arena_from_lua(&engine.lua, &roots);
    merge_lua_sub_arena_into_gui_state(&mut gui_state, sub_arena, &roots, screen);
}

#[cfg(test)]
mod tsk542_reexport_sur_changement_d_onglet {
    use super::*;
    use std::sync::{Arc, RwLock};

    /// Le systeme ne reexporte que sur deux declencheurs : la fiche s'ouvre ou
    /// se ferme, ou ses valeurs bougent pendant qu'elle est ouverte. Changer
    /// d'onglet ne touche ni l'un ni l'autre -- l'arene restait donc sur
    /// l'onglet precedent alors que l'etat Lua etait juste. Ce test fait
    /// tourner le vrai systeme et lit l'arene, pas la garde.
    fn application() -> App {
        let engine = LuaEngine::new().expect("moteur Lua");
        init_hud_lua(&engine, "wotlk-stock").expect("HUD");
        init_character_lua(&engine, "wotlk-stock").expect("pack Character");

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<quest3d_gui::GuiState>();
        app.init_resource::<crate::net_entities::PlayerStats>();
        app.world_mut().spawn(Window::default());

        let mut registre = UiFamilyRegistry::default();
        registre.set_mode(UiFamily::Character, BagsUiMode::Lua);
        app.insert_resource(registre);
        app.insert_resource(crate::gui_bridge::LuaRuntime(Arc::new(RwLock::new(engine))));
        app.add_systems(Update, sync_lua_character_system);
        app
    }

    /// Rend l'etat exporte d'un widget nomme : `None` s'il est absent de l'arene.
    fn exporte(app: &App, nom: &str) -> Option<bool> {
        let gui_state = app.world().resource::<quest3d_gui::GuiState>();
        gui_state.arena.nodes.iter().find(|n| n.name == nom).map(|n| n.visible)
    }

    fn script(app: &App, code: &str) {
        let runtime = app.world().resource::<crate::gui_bridge::LuaRuntime>();
        let engine = runtime.0.read().expect("VM Lua");
        engine.lua.load(code).exec().expect("script de test");
    }

    #[test]
    fn changer_d_onglet_sans_rien_d_autre_reexporte_l_arene() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let mut app = application();

        // Ouverture : le premier export doit avoir lieu, sinon le reste du test
        // ne mesurerait rien.
        script(&app, "CharacterFrame:Show() PaperDollFrame:Show()");
        app.update();
        assert_eq!(
            exporte(&app, "PaperDollFrame"),
            Some(true),
            "l'ouverture n'exporte deja pas la fiche",
        );

        // Le second onglet, pris dans la liste du FrameXML plutot qu'ecrit en
        // dur : c'est elle que le systeme signe.
        let second: String = {
            let runtime = app.world().resource::<crate::gui_bridge::LuaRuntime>();
            let engine = runtime.0.read().expect("VM Lua");
            engine
                .lua
                .load(
                    r#"
                    for _, nom in ipairs(CHARACTERFRAME_SUBFRAMES or {}) do
                        if nom ~= "PaperDollFrame" and nom ~= "PetPaperDollFrame" and _G[nom] then return nom end
                    end
                    return ""
                "#,
                )
                .eval()
                .expect("liste des onglets")
        };
        assert!(!second.is_empty(), "aucun second onglet monte : CHARACTERFRAME_SUBFRAMES est vide");

        // Ni les statistiques ni la visibilite du parent ne changent ici.
        script(&app, &format!("PaperDollFrame:Hide() {second}:Show()"));
        app.update();

        assert_eq!(
            exporte(&app, &second),
            Some(true),
            "l'onglet {second} n'est pas exporte : l'ecran reste sur le precedent",
        );
        assert_eq!(
            exporte(&app, "PaperDollFrame"),
            Some(false),
            "l'onglet precedent reste exporte visible : les deux se superposeraient",
        );
    }

    /// TSK-634 : equiper une piece pendant que la fiche est ouverte ne
    /// changeait aucun des declencheurs d'export. Le bouton portait la bonne
    /// icone cote Lua, mais l'arene -- ce qui s'affiche -- gardait celle de
    /// l'ouverture, d'ou le « il faut refermer et rouvrir ».
    ///
    /// On lit la texture exportee, pas celle du bouton : mesurer le Lua ici
    /// ne prouverait que le Lua, qui n'a jamais ete en cause.
    #[test]
    fn equiper_pendant_que_la_fiche_est_ouverte_reexporte_l_icone() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let mut app = application();

        script(&app, "CharacterFrame:Show() PaperDollFrame:Show()");
        app.update();

        let texture = |app: &App| -> Option<String> {
            let gui_state = app.world().resource::<quest3d_gui::GuiState>();
            gui_state
                .arena
                .nodes
                .iter()
                .find(|n| n.name == "CharacterHeadSlotIconTexture")
                .and_then(|n| n.texture_file.clone())
        };
        let avant = texture(&app);

        // L'equipement arrive comme en jeu : l'etat Lua d'abord (ce que fait
        // `sync_lua_bags_system`), puis l'evenement que les boutons ecoutent.
        {
            let runtime = app.world().resource::<crate::gui_bridge::LuaRuntime>();
            let engine = runtime.0.read().expect("VM Lua");
            engine.state.write().equipment[0] = Some(quest3d_lua::ItemData {
                id: 6098,
                name: "Item 6098".into(),
                icon: "Interface\\Icons\\INV_Helmet_01".into(),
                count: 0,
                is_locked: false,
                quality: 1,
                ..Default::default()
            });
            engine
                .fire_event("UNIT_INVENTORY_CHANGED", &["player"])
                .expect("diffusion de UNIT_INVENTORY_CHANGED");
        }
        app.update();

        let apres = texture(&app);
        assert_ne!(avant, apres, "l'arene n'a pas bouge : l'ecran garde l'icone d'avant");
        assert_eq!(
            apres.as_deref(),
            Some("Interface\\Icons\\INV_Helmet_01"),
            "l'emplacement de tete n'exporte pas l'icone de la piece equipee",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-815 : un guerrier gardait le mana (`UnitPowerType` = 0) car l'etat Lua demarre deja
    /// « guerrier » et le type de pouvoir n'etait ecrit qu'au changement de classe.
    #[test]
    fn tsk815_un_guerrier_a_la_rage_des_la_premiere_synchronisation() {
        for (classe, attendu) in [(1u8, 1u8), (2, 0), (4, 3), (6, 6)] {
            let engine = LuaEngine::new().expect("moteur Lua");
            let apparence = crate::net_movement::LocalPlayerAppearance { class: classe, name: "Test".into(), ..Default::default() };
            sync_game_state_to_lua_player_frame(&engine, &crate::net_entities::PlayerStats::default(), 7, Some(&apparence), false)
                .expect("synchronisation");
            assert_eq!(engine.state.read().player.power_type, attendu, "classe {classe}");
            let jeton: String = engine.lua.load("return select(2, UnitClass('player'))").eval().expect("UnitClass");
            assert_eq!(jeton, nom_de_classe(classe).replace(' ', "").to_uppercase(), "jeton de classe {classe}");
        }
    }

    /// TSK-1434 : la rage d'un vrai combat de guerrier (corpus AzerothCore de TSK-1239 : guerrier guid 11,
    /// `SMSG_ATTACKSTART`, coups, `SMSG_POWER_UPDATE` de 90 a 280 sur le fil) arrive a l'interface : 9 de rage
    /// sur 100, jeton `RAGE`, et Frappe heroique (15) refusee faute de rage puis permise a 20.
    #[test]
    fn tsk1434_la_rage_du_corpus_wotlk_arrive_a_l_interface() {
        use quest3d_net::world::dispatch::{dispatch_packet, WorldEvent};
        use quest3d_net::world::update_object::ObjectUpdate;
        const GUERRIER: u64 = 11;
        let chemin = concat!(env!("CARGO_MANIFEST_DIR"), "/quest3d-net/tests/corpus_wotlk/paquets_recus.q3p");
        let octets = std::fs::read(chemin).expect("corpus WotLK");
        let entrees = quest3d_net::world::replay::lire_le_journal(&octets).expect("journal Q3P1");
        let mut stats = crate::net_entities::PlayerStats::default();
        let (mut attaque, mut rage_max_vue) = (false, 0);
        for e in &entrees {
            for ev in dispatch_packet(quest3d_net::packet::Packet::with_data(e.opcode, e.donnees.clone())) {
                match ev {
                    WorldEvent::Combat(c) if matches!(*c, quest3d_net::world::combat::CombatEvent::AttackStart { attacker_guid: GUERRIER, .. }) => attaque = true,
                    WorldEvent::Object(u) => match *u {
                        ObjectUpdate::Create { guid: GUERRIER, fields, .. } | ObjectUpdate::Values { guid: GUERRIER, fields } => {
                            stats.merge(&fields);
                            rage_max_vue = rage_max_vue.max(stats.power.unwrap_or(0));
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
        }
        assert!(attaque, "le corpus contient l'auto-attaque du guerrier");
        assert_eq!((stats.power_type, stats.max_power), (Some(1), Some(100)), "rage, 1000 sur le fil");
        assert_eq!(rage_max_vue, 28, "rage gagnee au fil du combat (9 au premier coup, puis 19 a 28)");

        let engine = LuaEngine::new().expect("moteur Lua");
        let apparence = crate::net_movement::LocalPlayerAppearance { class: 1, name: "Testp".into(), ..Default::default() };
        let mut au_combat = crate::net_entities::PlayerStats::default();
        let mut champs = quest3d_net::world::update_object::UpdateFields { power_type: Some(1), ..Default::default() };
        champs.max_powers[1] = Some(100);
        champs.powers[1] = Some(9);
        au_combat.merge(&champs);
        sync_game_state_to_lua_player_frame(&engine, &au_combat, GUERRIER, Some(&apparence), false).expect("synchronisation");
        let (rage, max, jeton): (u32, u32, String) = engine
            .lua
            .load("return UnitPower('player'), UnitPowerMax('player'), select(2, UnitPowerType('player'))")
            .eval()
            .expect("UnitPower");
        assert_eq!((rage, max, jeton.as_str()), (9, 100, "RAGE"));

        engine.state.write().grimoire_sorts.insert(
            78,
            quest3d_lua::state::SortDuGrimoire { nom: "Heroic Strike".into(), cout: 15, ressource: 1, ..Default::default() },
        );
        let utilisable = |e: &LuaEngine| -> (bool, bool) { e.lua.load("return IsUsableSpell(78)").eval().expect("IsUsableSpell") };
        assert_eq!(utilisable(&engine), (false, true), "9 de rage pour 15 : pas assez de rage");
        champs.powers[1] = Some(20);
        au_combat.merge(&champs);
        sync_game_state_to_lua_player_frame(&engine, &au_combat, GUERRIER, Some(&apparence), false).expect("synchronisation");
        assert_eq!(utilisable(&engine), (true, false), "20 de rage : Frappe heroique permise");
    }

    /// TSK-637 : le joueur voyait « deux dessins l'un sur l'autre » sous les
    /// icones du bas de l'ecran. Un bouton range le chemin de sa texture
    /// normale dans un champ *et* construit une region nommee qui porte la
    /// meme image ; les deux etaient exportes, donc dessines.
    ///
    /// Le test balaie toute la famille des barres d'action et n'admet aucun
    /// bouton qui dessine ce que sa region dessine deja : viser les seuls
    /// micro-boutons laisserait passer les douze boutons d'action.
    /// TSK-1122 : `SetStatusBarTexture(region)` (sortie du compilateur Rust) : la barre dessine la texture,
    /// la region ne se dessine pas seule par-dessus.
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
        assert!(barre.visible && barre.texture_file.as_deref().is_some_and(|f| f.contains("UI-StatusBar")));
        let region = arene.nodes.iter().find(|n| n.name == "BarreTestTexture").expect("region exportee");
        assert!(!region.visible, "la region de la barre est dessinee seule (blanche)");
    }

    #[test]
    fn tsk637_un_bouton_ne_redessine_pas_sa_texture_normale() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_ui_family(&engine, UiFamily::ActionBars, "wotlk-stock").expect("famille ActionBars");

        let roots = UiFamily::ActionBars.root_frames();
        let arene = build_widget_arena_from_lua(&engine.lua, &roots);

        let doublons: Vec<String> = arene
            .nodes
            .iter()
            .filter_map(|bouton| {
                let region = arene
                    .nodes
                    .iter()
                    .find(|n| n.name == format!("{}NormalTexture", bouton.name))?;
                let dessinee = bouton.texture_file.as_deref()?;
                (Some(dessinee) == region.texture_file.as_deref())
                    .then(|| format!("{} dessine deja {dessinee}", bouton.name))
            })
            .collect();

        assert!(
            doublons.is_empty(),
            "{} bouton(s) dessinent deux fois leur texture normale : {:?}",
            doublons.len(),
            &doublons[..doublons.len().min(5)],
        );
    }

    /// TSK-542 etape 3 (palier A) -- les ponts de la fiche repondent avec les
    /// valeurs recues, et avec le nombre exact de retours que le FrameXML
    /// destructure.
    ///
    /// Les arites sont verifiees une a une : une valeur de trop ou de moins ne
    /// leve rien cote Lua, elle decale silencieusement la ligne affichee.
    #[test]
    fn tsk542_les_ponts_de_la_fiche_rendent_les_valeurs_recues() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("LuaEngine");
        init_character_lua(&engine, "wotlk-stock").expect("init character");
        {
            let mut st = engine.state.write();
            st.player_sheet.stats = [21, 25, 24, 20, 21];
            st.player_sheet.resistances = [98, 1, 2, 3, 4, 5, 6];
            st.player_sheet.attack_power = 31;
            st.player_sheet.ranged_attack_power = 13;
            st.player_sheet.gender = 2;
        }

        // UnitStat -> stat, effectiveStat, posBuff, negBuff
        let (stat, effectif, pos, neg): (u32, u32, u32, u32) = engine
            .lua
            .load("return UnitStat(\"player\", 2)")
            .eval()
            .expect("UnitStat");
        assert_eq!((stat, effectif, pos, neg), (25, 25, 0, 0), "Agilite");

        // UnitArmor -> base, effectiveArmor, armor, posBuff, negBuff
        let (base, effective, armure, pos, neg): (u32, u32, u32, u32, u32) = engine
            .lua
            .load("return UnitArmor(\"player\")")
            .eval()
            .expect("UnitArmor");
        assert_eq!((base, effective, armure, pos, neg), (98, 98, 98, 0, 0));

        // UnitResistance(unit, 0) doit rendre l'armure : c'est l'indice 0 de
        // UNIT_FIELD_RESISTANCES, et le FrameXML passe `frame:GetID()` tel quel.
        let (_, armure_par_resistance, _, _): (u32, u32, u32, u32) = engine
            .lua
            .load("return UnitResistance(\"player\", 0)")
            .eval()
            .expect("UnitResistance 0");
        assert_eq!(armure_par_resistance, 98);
        let (_, feu, _, _): (u32, u32, u32, u32) = engine
            .lua
            .load("return UnitResistance(\"player\", 2)")
            .eval()
            .expect("UnitResistance 2");
        assert_eq!(feu, 2);

        let (ap, pos, neg): (u32, u32, u32) = engine
            .lua
            .load("return UnitAttackPower(\"player\")")
            .eval()
            .expect("UnitAttackPower");
        assert_eq!((ap, pos, neg), (31, 0, 0));

        let (rap, _, _): (u32, u32, u32) = engine
            .lua
            .load("return UnitRangedAttackPower(\"player\")")
            .eval()
            .expect("UnitRangedAttackPower");
        assert_eq!(rap, 13);

        let sexe: u8 = engine.lua.load("return UnitSex(\"player\")").eval().expect("UnitSex");
        assert_eq!(sexe, 2);
    }

    /// TSK-542 etape 3 (palier B) -- les statistiques de combat rendent ce que
    /// le serveur a envoye, et au bon rang.
    ///
    /// Le decalage des indices est la faute qui ne se voit pas : les `CR_*` du
    /// FrameXML comptent a partir de 1, les tableaux a partir de 0. Une cote
    /// lue un cran a cote afficherait la voisine sans rien signaler. On donne
    /// donc a chaque rang une valeur distincte et on verifie les bornes.
    #[test]
    fn tsk542_les_statistiques_de_combat_sont_lues_au_bon_rang() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("LuaEngine");
        init_character_lua(&engine, "wotlk-stock").expect("init character");
        {
            let mut st = engine.state.write();
            let f = &mut st.player_sheet;
            f.crit_percentage = 4.25;
            f.ranged_crit_percentage = 3.5;
            f.dodge_percentage = 2.75;
            f.parry_percentage = 5.0;
            f.block_percentage = 1.5;
            f.expertise = 12;
            f.offhand_expertise = 8;
            f.spell_healing_done = 77;
            for (i, v) in f.spell_crit_percentage.iter_mut().enumerate() {
                *v = i as f32 + 10.0;
            }
            for (i, v) in f.combat_ratings.iter_mut().enumerate() {
                *v = i as u32 + 100;
            }
            for (i, v) in f.spell_damage_done.iter_mut().enumerate() {
                *v = i as u32 + 200;
            }
        }

        let nombre = |code: &str| -> f32 {
            engine.lua.load(code).eval().unwrap_or_else(|e| panic!("{code} : {e}"))
        };
        assert_eq!(nombre("return GetCritChance()"), 4.25);
        assert_eq!(nombre("return GetRangedCritChance()"), 3.5);
        assert_eq!(nombre("return GetDodgeChance()"), 2.75);
        assert_eq!(nombre("return GetParryChance()"), 5.0);
        assert_eq!(nombre("return GetBlockChance()"), 1.5);
        assert_eq!(nombre("return GetSpellBonusHealing()"), 77.0);

        // `CR_WEAPON_SKILL = 1` doit rendre le rang 0, et `CR_ARMOR_PENETRATION
        // = 25` le rang 24 -- les deux bouts, la ou un decalage se voit.
        assert_eq!(nombre("return GetCombatRating(1)"), 100.0, "CR_WEAPON_SKILL");
        assert_eq!(nombre("return GetCombatRating(25)"), 124.0, "CR_ARMOR_PENETRATION");
        assert_eq!(nombre("return GetCombatRating(3)"), 102.0, "CR_DODGE");
        // Hors bornes : zero, pas une lecture qui deborde.
        assert_eq!(nombre("return GetCombatRating(0)"), 0.0);
        assert_eq!(nombre("return GetCombatRating(26)"), 0.0);

        // Les ecoles de sort, meme decalage (1 = physique).
        assert_eq!(nombre("return GetSpellCritChance(1)"), 10.0);
        assert_eq!(nombre("return GetSpellCritChance(7)"), 16.0);
        assert_eq!(nombre("return GetSpellBonusDamage(2)"), 201.0, "ecole sacre");
        assert_eq!(nombre("return GetSpellCritChance(8)"), 0.0);

        // Arites destructurees telles que `PaperDollFrame.lua` les lit.
        let (exp, exp_gauche): (u32, u32) =
            engine.lua.load("return GetExpertise()").eval().expect("GetExpertise");
        assert_eq!((exp, exp_gauche), (12, 8));
        let (pct, pct_gauche): (f32, f32) = engine
            .lua
            .load("return GetExpertisePercent()")
            .eval()
            .expect("GetExpertisePercent");
        assert_eq!((pct, pct_gauche), (3.0, 2.0), "un point d'expertise vaut un quart de pourcent");

        // Les conversions absentes rendent zero sans lever : le FrameXML les
        // appelle en chaine, une seule erreur laisserait la fiche a moitie
        // remplie. `GetCombatRatingBonus` en fait encore partie *ici* faute de
        // table posee dans ce harnais -- sa valeur, elle, est eprouvee dans
        // `quest3d-lua` (TSK-619), table en main.
        assert_eq!(nombre("return GetCombatRatingBonus(3)"), 0.0);
        assert_eq!(nombre("return GetArmorPenetration()"), 0.0);
    }

    /// TSK-542 etape 3 -- la frontiere entre les deux paliers, tenue par une
    /// assertion plutot que par un commentaire.
    ///
    /// Le palier A doit repondre ; le palier B est encore absent, et le restera
    /// tant que `update_object.rs` ne lira pas les champs `PLAYER_*`. Ce test
    /// echouera des qu'on franchira la frontiere dans un sens ou dans l'autre.
    #[test]
    fn tsk542_la_frontiere_entre_les_deux_paliers_est_celle_annoncee() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("LuaEngine");
        init_character_lua(&engine, "wotlk-stock").expect("init character");

        let manquants = |noms: &[&str]| -> Vec<String> {
            noms.iter()
                .filter(|n| {
                    !engine
                        .lua
                        .load(format!("return _G[\"{n}\"] ~= nil"))
                        .eval::<bool>()
                        .unwrap_or(false)
                })
                .map(|n| n.to_string())
                .collect()
        };

        let palier_a = [
            "UnitStat", "UnitArmor", "UnitResistance", "UnitAttackPower",
            "UnitRangedAttackPower", "UnitSex",
        ];
        assert!(manquants(&palier_a).is_empty(), "palier A incomplet : {:?}", manquants(&palier_a));

        // Palier B : ouvert. Ces fonctions doivent repondre, sans quoi la
        // fiche s'interrompt en plein remplissage.
        let palier_b = [
            "GetCritChance", "GetRangedCritChance", "GetSpellCritChance",
            "GetDodgeChance", "GetParryChance", "GetBlockChance",
            "GetCombatRating", "GetExpertise", "GetExpertisePercent",
            "GetSpellBonusDamage", "GetSpellBonusHealing",
        ];
        assert!(manquants(&palier_b).is_empty(), "palier B incomplet : {:?}", manquants(&palier_b));

        // Les conversions cote -> pourcent doivent repondre : un appel nil
        // interromprait la fiche. Depuis TSK-619, les deux premieres calculent
        // vraiment, des lors que `gtCombatRatings.dbc` a ete lue ; leur valeur
        // s'eprouve dans `quest3d-lua`, pas ici, ou seule leur presence est en
        // jeu. Les quatre suivantes demandent d'autres tables et rendent
        // toujours zero.
        let conversions = [
            "GetCombatRatingBonus", "GetMaxCombatRatingBonus", "GetArmorPenetration",
            "GetShieldBlock", "GetCritChanceFromAgility", "GetSpellCritChanceFromIntellect",
        ];
        assert!(manquants(&conversions).is_empty(), "conversions absentes : {:?}", manquants(&conversions));

        // Palier C, ouvert : l'entete (titre, nom, niveau), les dix-neuf
        // emplacements d'equipement et l'onglet des competences. `SkillFrame`
        // mourait sur `GetCurrentTitle` nil, appele avant la mise a jour du
        // nom -- ces fonctions doivent donc rester presentes.
        let palier_c = [
            "GetNumTitles", "GetTitleName", "GetCurrentTitle", "IsTitleKnown",
            "UnitPVPName", "GetInventoryItemTexture", "GetInventoryItemID",
            "GetNumSkillLines", "GetSkillLineInfo",
        ];
        assert!(manquants(&palier_c).is_empty(), "palier C incomplet : {:?}", manquants(&palier_c));

        // Jeux d'equipement et icones de macros : hors de la fiche, mais fournis depuis TSK-955.
        let autres = ["GetNumEquipmentSets", "GetEquipmentSetInfo", "GetMacroIconInfo"];
        assert!(manquants(&autres).is_empty(), "TSK-955 absentes : {:?}", manquants(&autres));
    }

    /// TSK-576 : la barre principale Lua était construite depuis un extrait
    /// écrit à la main qui ne créait que l'habillage et les douze boutons
    /// d'action. Micro-boutons et emplacements de sacs n'existaient nulle part,
    /// si bien qu'aucun clic ne pouvait les atteindre — et que leur absence se
    /// confondait avec une absence de réaction.
    #[test]
    fn action_bars_init_creates_micro_buttons_and_bag_slots() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("LuaEngine creation failed");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("Loader registration failed");
        init_action_bars_lua(&engine, "wotlk-stock").expect("ActionBars init failed");

        let globals = engine.lua.globals();

        // Les dix micro-boutons du client d'origine.
        for name in [
            "CharacterMicroButton",
            "SpellbookMicroButton",
            "TalentMicroButton",
            "AchievementMicroButton",
            "QuestLogMicroButton",
            "SocialsMicroButton",
            "PVPMicroButton",
            "LFDMicroButton",
            "MainMenuMicroButton",
            "HelpMicroButton",
        ] {
            assert!(globals.contains_key(name).unwrap_or(false), "micro-bouton absent : {name}");
        }

        // Le sac à dos et ses quatre emplacements de sacs.
        for name in [
            "MainMenuBarBackpackButton",
            "CharacterBag0Slot",
            "CharacterBag1Slot",
            "CharacterBag2Slot",
            "CharacterBag3Slot",
        ] {
            assert!(globals.contains_key(name).unwrap_or(false), "emplacement de sac absent : {name}");
        }

        // TSK-578 : exister ne suffit pas. L'apparence des micro-boutons est posée
        // dans leur `OnLoad`, qui n'était jamais exécuté : ils naissaient sans
        // aucune texture et ne dessinaient donc rien, tout en passant les
        // assertions d'existence ci-dessus.
        for name in ["CharacterMicroButton", "SpellbookMicroButton", "QuestLogMicroButton"] {
            let path: String = engine
                .lua
                .load(format!("return {name}.__normalTexture or \"\""))
                .eval()
                .expect("lecture de normalTexture");
            assert!(
                path.contains("MicroButton"),
                "{name} n'a pas de texture normale : son OnLoad n'a pas abouti (obtenu {path:?})",
            );
        }

        // TSK-578 : les emplacements de sacs tirent leur fond de
        // `ItemButtonTemplate`, via un `<NormalTexture>` que le compilateur
        // n'émettait pas. Le FrameXML le relit par son nom global, et l'`OnLoad`
        // s'interrompait dessus avant d'inscrire le bouton comme cible de dépôt.
        let bag_texture: String = engine
            .lua
            .load(r#"return CharacterBag0SlotNormalTexture and CharacterBag0SlotNormalTexture.texturePath or """#)
            .eval()
            .expect("lecture de la texture de fond");
        assert!(
            !bag_texture.is_empty(),
            "CharacterBag0SlotNormalTexture absent ou vide : le dépôt d'un sac reste impossible",
        );

        // Le déclenchement des OnLoad doit rester silencieux : toute erreur ici
        // signale une globale manquante, et donc un bouton partiellement initialisé.
        let onload_ok: bool = engine
            .lua
            .load(r#"return type(CharacterBag0Slot.GetID) == "function" and CharacterBag0Slot:GetID() == 20"#)
            .eval()
            .expect("lecture de l'identifiant d'emplacement");
        assert!(
            onload_ok,
            "CharacterBag0Slot n'a pas reçu son identifiant d'emplacement (20) : son OnLoad s'est interrompu",
        );

        // TSK-578 : `PaperDollItemSlotButton_Update` s'exécute sur chaque
        // `BAG_UPDATE`, donc à chaque frame via la synchronisation des sacs. Il
        // manquait toute la famille `GetInventoryItem*`, ce qui faisait boucler
        // une erreur Lua en jeu et laissait les emplacements de sacs vides.
        engine
            .lua
            .load(r#"PaperDollItemSlotButton_Update(CharacterBag0Slot)"#)
            .exec()
            .expect("PaperDollItemSlotButton_Update doit s'exécuter sans erreur");

        // Le socle de constantes : `MainMenuBarBackpackButton_OnEvent` compare
        // l'identifiant de conteneur reçu à ces bornes sur chaque `BAG_UPDATE`.
        // Absentes, la comparaison levait « attempt to compare nil with number »
        // à chaque frame.
        let constants: String = engine
            .lua
            .load(
                "return tostring(BACKPACK_CONTAINER)..'/'..tostring(NUM_BAG_SLOTS)..'/'..type(EQUIP_CONTAINER)",
            )
            .eval()
            .expect("lecture des constantes FrameXML");
        assert_eq!(
            constants, "0/4/string",
            "Constants.lua ou GlobalStrings.lua n'est pas chargé"
        );

        // Un sac équipé doit se voir dans la barre des sacs. Le journal de jeu
        // montre l'état correctement renseigné (`Sac 1 : taille annoncée=Some(6),
        // 6 case(s) lues`) alors que le bouton reste vide : on refait ici le
        // chemin complet, de l'état jusqu'à l'icône du bouton.
        engine.state.write().bags.insert(1, vec![None; 6]);
        // L'événement passe par le moteur, comme en jeu : appeler `OnEvent`
        // directement sauterait la distribution, qui est précisément le maillon
        // que rien ne couvre.
        engine
            .fire_event_with_values(
                "BAG_UPDATE",
                LuaMultiValue::from_vec(vec![LuaValue::Integer(1)]),
            )
            .expect("la distribution de BAG_UPDATE doit s'exécuter sans erreur");
        let icone: Option<String> = engine
            .lua
            .load("return CharacterBag0SlotIconTexture:GetTexture()")
            .eval()
            .expect("lecture de l'icône de l'emplacement de sac");
        assert_eq!(
            icone.as_deref(),
            Some("Interface\\Icons\\INV_Misc_Bag_08"),
            "l'emplacement de sac ne montre pas le sac équipé"
        );
        // Et jusqu'à ce que le pont exporte : l'icône peut être posée côté Lua
        // sans jamais atteindre le rendu.
        let arene = build_widget_arena_from_lua(&engine.lua, &["CharacterBag0Slot"]);
        let icone_exportee = arene.nodes.iter().find(|n| {
            n.visible
                && n.texture_file
                    .as_deref()
                    .is_some_and(|p| p.contains("INV_Misc_Bag_08"))
        });
        assert!(
            icone_exportee.is_some(),
            "l'icône du sac équipé n'est pas exportée vers le rendu"
        );

        // Le geste que tout ceci sert : déposer un sac pris dans le sac à dos sur
        // l'emplacement `CharacterBag0Slot`. Le clic doit produire une intention
        // d'équipement, et non ouvrir le sac.
        //
        // Le gestionnaire est appelé directement, et non par `Click()` : celui-ci
        // fait son appel en `let _ =`, donc il avalait l'erreur de fin de course
        // (`SetChecked` introuvable). L'intention partait bien — c'est ce que
        // l'assertion voyait — mais le geste se terminait en erreur en jeu.
        //
        // Le pack des sacs est monté comme en jeu : `BagSlotButton_UpdateChecked`
        // balaie les `ContainerFrame1..13` et appelle `frame:GetID()` sans garde.
        // C'est lui qui les bâtit, pas la barre d'action.
        init_container_frame_lua(&engine, "wotlk-stock").expect("pack ContainerFrame");

        {
            let mut s = engine.state.write();
            s.cursor_bag_slot = Some((0, 3));
            s.pending_bag_equips.clear();
        }
        engine
            .lua
            .load(r#"CharacterBag0Slot.__scripts.OnClick(CharacterBag0Slot, "LeftButton")"#)
            .exec()
            .expect("le clic sur un emplacement de sac doit s'exécuter sans erreur");
        let equips = engine.state.read().pending_bag_equips.clone();
        assert_eq!(
            equips,
            vec![(0, 3, 0)],
            "le dépôt d'un sac n'a produit aucune intention d'équipement"
        );

        // Le compte de places libres sous le sac à dos, réévalué à chaque
        // `BAG_UPDATE`. Son erreur interrompait la synchronisation entière des
        // sacs, plusieurs centaines de fois par partie.
        engine
            .lua
            .load("MainMenuBarBackpackButton_UpdateFreeSlots()")
            .exec()
            .expect("la mise à jour des places libres doit s'exécuter sans erreur");

        // Ouvrir le sac à dos, le geste le plus courant de toute l'interface.
        // `BackpackButton_OnClick` commence par `PutItemInBackpack()` : son
        // absence interrompait le gestionnaire avant `ToggleBackpack()`, et le
        // sac à dos ne s'ouvrait plus, ni au clic ni à la touche.
        engine
            .lua
            .load(
                r#"MainMenuBarBackpackButton.__scripts.OnClick(MainMenuBarBackpackButton, "LeftButton")"#,
            )
            .exec()
            .expect("le clic sur le sac à dos doit s'exécuter sans erreur");
        let shown: bool = engine
            .lua
            .load("return ContainerFrame1:IsShown() and true or false")
            .eval()
            .expect("lecture de la visibilité du sac à dos");
        assert!(shown, "le clic sur le sac à dos ne l'a pas ouvert");

        // Le montant, sous le sac à dos ouvert. `MoneyFrame_UpdateMoney` est celle
        // du vrai FrameXML : sans `info`, elle partait dans sa branche d'erreur et
        // les trois pièces restaient sans chiffre.
        engine.state.write().money = 123_456; // 12 po, 34 pa, 56 pc
        engine
            .lua
            .load("ContainerFrame_Update(ContainerFrame1)")
            .exec()
            .expect("la mise à jour du sac à dos doit s'exécuter sans erreur");
        // TSK-587 : le vrai FrameXML ne met pas l'argent à jour dans
        // `ContainerFrame_Update` — c'est `MoneyFrame_OnEvent` qui s'en charge,
        // sur `PLAYER_MONEY`. C'est exactement ce que fait le client
        // (`sync_lua_bags_system` émet l'événement quand le montant change) ;
        // la version manuscrite, elle, repeignait les pièces au fil de la mise
        // à jour du sac.
        engine
            .fire_event("PLAYER_MONEY", &[])
            .expect("l'événement PLAYER_MONEY doit s'exécuter sans erreur");
        let montant: String = engine
            .lua
            .load(
                "return ContainerFrame1MoneyFrameGoldButtonText:GetText()..'/'\
                 ..ContainerFrame1MoneyFrameSilverButtonText:GetText()..'/'\
                 ..ContainerFrame1MoneyFrameCopperButtonText:GetText()",
            )
            .eval()
            .expect("lecture des trois montants");
        assert_eq!(
            montant, "12/34/56",
            "le cadre d'argent du sac à dos n'affiche pas les montants"
        );

        // Ce que le pont exporte réellement pour les trois pièces. Le montant peut
        // être juste côté Lua et illisible à l'écran : les pièces sont découpées
        // dans un seul atlas, `UI-MoneyIcons`, par `SetTexCoord`. Sans ces
        // coordonnées, chaque bouton dessine l'atlas entier — soit les trois
        // pièces côte à côte, avec le chiffre par-dessus.
        let arena = build_widget_arena_from_lua(&engine.lua, &["ContainerFrame1"]);
        let pieces: Vec<_> = arena
            .nodes
            .iter()
            .filter(|n| {
                n.texture_file
                    .as_deref()
                    .is_some_and(|p| p.contains("UI-MoneyIcons"))
            })
            .collect();
        assert!(
            !pieces.is_empty(),
            "aucune pièce exportée pour le cadre d'argent"
        );
        assert!(
            pieces.iter().all(|n| n.tex_coords.is_some()),
            "des pièces sont dessinées sans découpe : l'atlas UI-MoneyIcons entier apparaîtra"
        );

        // Les dénominations nulles se replient : avec 39 pièces de cuivre, WoW ne
        // montre que la pièce de cuivre. C'est le cas réel du joueur, et celui où
        // l'on voyait les trois pièces alignées.
        engine.state.write().money = 39;
        engine
            .fire_event("PLAYER_MONEY", &[])
            .expect("l'événement PLAYER_MONEY doit s'exécuter sans erreur");
        let arena = build_widget_arena_from_lua(&engine.lua, &["ContainerFrame1"]);
        // On compte les dénominations, pas les nœuds : une pièce est dessinée à la
        // fois par son bouton et par la région adoptée, au même endroit.
        let mut denominations: Vec<_> = arena
            .nodes
            .iter()
            .filter(|n| {
                n.visible
                    && n.texture_file
                        .as_deref()
                        .is_some_and(|p| p.contains("UI-MoneyIcons"))
            })
            .filter_map(|n| n.tex_coords.map(|c| c.0.to_bits()))
            .collect();
        denominations.sort_unstable();
        denominations.dedup();
        assert_eq!(
            denominations,
            vec![0.5f32.to_bits()],
            "39 pièces de cuivre ne doivent montrer que la pièce de cuivre, pas les trois"
        );

        // Les micro-boutons sont des `Button` : typés `Frame`, ils seraient
        // dessinés mais inertes, exactement le défaut corrigé en TSK-565.
        let kind: String = engine
            .lua
            .load(r#"return CharacterMicroButton.frameType"#)
            .eval()
            .expect("lecture de frameType");
        assert_eq!(kind, "Button");

        // Tout est ancré sur le cadre d'art, qui doit donc exister et coïncider
        // avec la barre — sinon les ancres retombent sur l'écran.
        assert!(globals.contains_key("MainMenuBarArtFrame").unwrap_or(false));
        let parent: String = engine
            .lua
            .load(r#"return CharacterBag0Slot:GetParent().name"#)
            .eval()
            .expect("lecture du parent");
        assert_eq!(parent, "MainMenuBarArtFrame");
    }

    #[test]
    fn test_bags_ui_mode_parsing() {
        assert_eq!(BagsUiMode::from_str("native"), Some(BagsUiMode::Native));
        assert_eq!(BagsUiMode::from_str("NATIVE"), Some(BagsUiMode::Native));
        assert_eq!(BagsUiMode::from_str("lua"), Some(BagsUiMode::Lua));
        assert_eq!(BagsUiMode::from_str("LUA"), Some(BagsUiMode::Lua));
        assert_eq!(BagsUiMode::from_str("invalid"), None);
    }

    #[test]
    fn test_valid_profiles() {
        assert!(is_valid_profile("wotlk-stock"));
        assert!(is_valid_profile("wotlk-hd"));
        assert!(is_valid_profile("ascension"));
        assert!(!is_valid_profile("unknown"));
    }

    #[test]
    fn test_lua_bag_slot_to_network() {
        // Backpack slots 1..16 -> network (255, 23..38)
        assert_eq!(lua_bag_slot_to_network(0, 1), Some((255, 23)));
        assert_eq!(lua_bag_slot_to_network(0, 16), Some((255, 38)));
        assert_eq!(lua_bag_slot_to_network(0, 0), None);
        assert_eq!(lua_bag_slot_to_network(0, 17), None);

        // Equipped bag 1 slots 1..36 -> network (19, 0..35)
        assert_eq!(lua_bag_slot_to_network(1, 1), Some((19, 0)));
        assert_eq!(lua_bag_slot_to_network(1, 16), Some((19, 15)));

        // Equipped bag 4 slots 1..36 -> network (22, 0..35)
        assert_eq!(lua_bag_slot_to_network(4, 1), Some((22, 0)));
        assert_eq!(lua_bag_slot_to_network(4, 20), Some((22, 19)));
    }

    #[test]
    fn test_register_wow_file_loader_and_container_init() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("LuaEngine creation failed");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("Loader registration failed");
        init_container_frame_lua(&engine, "wotlk-stock").expect("ContainerFrame init failed");

        let globals = engine.lua.globals();
        assert!(globals.contains_key("OpenBackpack").unwrap());
        assert!(globals.contains_key("CloseBackpack").unwrap());
        assert!(globals.contains_key("ContainerFrame1").unwrap());
    }

    #[test]
    fn test_build_and_merge_sub_arena() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("LuaEngine creation");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("Loader registration");
        init_container_frame_lua(&engine, "wotlk-stock").expect("Container init");

        let sub_arena = build_widget_arena_from_lua(&engine.lua, &["ContainerFrame1"]);
        assert!(!sub_arena.nodes.is_empty());
        assert_eq!(sub_arena.nodes[0].name, "ContainerFrame1");

        let mut gui_state = GuiState::default();
        let screen = Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 };
        
        // Initialiser avec un widget fictif HUD
        gui_state.arena.push(WidgetNode {
            name: "MainMenuBar".into(),
            kind: Some(WidgetKind::Frame),
            parent: None,
            children: Vec::new(),
            anchors: Vec::new(),
            width: Some(1024.0),
            height: Some(50.0),
            strata: FrameStrata::Medium,
            level: 1,
            draw_layer: 0,
            visible: true,
            movable: false,
            mouse_enabled: false,
            texture_file: None,
            tex_coords: None,
            tex_rot90: false,
            blend_mode: None,
            slice_border: None,
            font_size: None,
            font_file: None,
            text: None,
            scripts: HashMap::new(),
            is_password: false,
            color: None,
            justify_h: None,
            justify_v: None,
            value: None,
            backdrop: None,
            enfant_defilant: false,
            defilement_vertical: 0.0,
            fraction_curseur: None,
            sans_clic_gauche: false,
            sans_retour_a_la_ligne: false,
            portrait_rond: false,
            decoupe_ses_enfants: false,
        });
        gui_state.arena.roots.push(0);

        let initial_count = gui_state.arena.nodes.len();
        merge_lua_sub_arena_into_gui_state(&mut gui_state, sub_arena, &["ContainerFrame1"], screen);

        assert!(gui_state.arena.nodes.len() > initial_count);
        assert!(gui_state.arena.nodes.iter().any(|n| n.name == "MainMenuBar"));
        assert!(gui_state.arena.nodes.iter().any(|n| n.name == "ContainerFrame1"));

        // Nettoyage / retrait de la sous-arène
        remove_lua_sub_arena_from_gui_state(&mut gui_state, &["ContainerFrame1"], screen);
        assert_eq!(gui_state.arena.nodes.len(), 1);
        assert_eq!(gui_state.arena.nodes[0].name, "MainMenuBar");
    }

    #[test]
    fn test_sync_game_state_to_lua_equipped_bags() {
        let engine = LuaEngine::new().expect("LuaEngine creation");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("Loader registration");
        init_container_frame_lua(&engine, "wotlk-stock").expect("Container init");

        let mut config = BagsUiConfig::default();
        let mut stats = PlayerStats {
            coinage: Some(123456), // 12g 34s 56c
            ..Default::default()
        };
        stats.backpack_items[0] = Some(0x1001);

        // Sac 1 équipé (GUID 0x2001) avec 8 slots
        stats.bag_items[0] = Some(0x2001);
        // Sac 2 équipé (GUID 0x2002) avec 20 slots
        stats.bag_items[1] = Some(0x2002);

        let mut name_cache = crate::net_entities::NameCache::default();
        name_cache.container_num_slots.insert(0x2001, 8);
        name_cache.container_slots.insert(0x2001, vec![Some(0x3001), None, None, None, None, None, None, None]);

        name_cache.container_num_slots.insert(0x2002, 20);
        let mut slots20 = vec![None; 20];
        slots20[4] = Some(0x3002);
        name_cache.container_slots.insert(0x2002, slots20);

        let mut item_cache = HashMap::new();
        item_cache.insert(0x1001, (101, "Interface\\Icons\\Spell_Holy_FlashHeal".into(), 1, false));
        item_cache.insert(0x3001, (102, "Interface\\Icons\\INV_Potion_51".into(), 5, false));
        item_cache.insert(0x3002, (103, "Interface\\Icons\\INV_Sword_04".into(), 1, false));

        let changed = sync_game_state_to_lua_bags(
            &engine,
            &stats,
            &mut config,
            &item_cache,
            &name_cache,
        ).expect("sync failed");

        assert!(changed);
        assert_eq!(config.last_synced_money, Some(123456));

        // Vérification des slots via l'API Lua
        let bag0_slots: u32 = engine.lua.load("GetContainerNumSlots(0)").eval().unwrap();
        assert_eq!(bag0_slots, 16);

        let bag1_slots: u32 = engine.lua.load("GetContainerNumSlots(1)").eval().unwrap();
        assert_eq!(bag1_slots, 8);

        let bag2_slots: u32 = engine.lua.load("GetContainerNumSlots(2)").eval().unwrap();
        assert_eq!(bag2_slots, 20);

        let bag3_slots: u32 = engine.lua.load("GetContainerNumSlots(3)").eval().unwrap();
        assert_eq!(bag3_slots, 0); // Non équipé

        // Vérification du contenu du sac 1 slot 1
        let (icon, count, locked): (Option<String>, Option<u32>, Option<bool>) = engine
            .lua
            .load("local icon, count, locked = GetContainerItemInfo(1, 1); return icon, count, locked")
            .eval()
            .unwrap();
        assert_eq!(icon, Some("Interface\\Icons\\INV_Potion_51".into()));
        assert_eq!(count, Some(5));
        assert_eq!(locked, Some(false));

        // Vérification du sac 2 slot 5
        let (icon2, count2, _): (Option<String>, Option<u32>, Option<bool>) = engine
            .lua
            .load("local icon, count, locked = GetContainerItemInfo(2, 5); return icon, count, locked")
            .eval()
            .unwrap();
        assert_eq!(icon2, Some("Interface\\Icons\\INV_Sword_04".into()));
        assert_eq!(count2, Some(1));
    }

    #[test]
    fn test_inter_bag_swap_intentions() {
        let engine = LuaEngine::new().expect("LuaEngine creation");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("Loader registration");
        init_container_frame_lua(&engine, "wotlk-stock").expect("Container init");

        // Initialiser 2 sacs avec des objets
        {
            let mut state = engine.state.write();
            let mut bag0 = vec![None; 16];
            bag0[0] = Some(quest3d_lua::ItemData {
                id: 111,
                name: "Backpack Item".into(),
                icon: "icon1".into(),
                count: 1,
                is_locked: false,
                quality: 1,
                ..Default::default()
            });
            state.bags.insert(0, bag0);

            let mut bag2 = vec![None; 12];
            bag2[3] = Some(quest3d_lua::ItemData {
                id: 222,
                name: "Bag2 Item".into(),
                icon: "icon2".into(),
                count: 1,
                is_locked: false,
                quality: 1,
                ..Default::default()
            });
            state.bags.insert(2, bag2);
        }

        // Simuler PickupContainerItem(0, 1) puis PickupContainerItem(2, 4)
        engine.lua.load("PickupContainerItem(0, 1)").exec().unwrap();
        assert_eq!(engine.state.read().cursor_bag_slot, Some((0, 1)));

        engine.lua.load("PickupContainerItem(2, 4)").exec().unwrap();
        assert_eq!(engine.state.read().cursor_bag_slot, None);

        // Vérifier l'intention générée sans sentinelle
        let moves = std::mem::take(&mut engine.state.write().pending_item_moves);
        assert_eq!(moves.len(), 1);
        assert_eq!(moves[0], (0, 1, 2, 4));

        // Vérifier la traduction réseau :
        // Sac 0 slot 1 -> net (255, 23)
        // Sac 2 slot 4 -> net (18 + 2, 4 - 1) = (20, 3)
        assert_eq!(lua_bag_slot_to_network(moves[0].0, moves[0].1), Some((255, 23)));
        assert_eq!(lua_bag_slot_to_network(moves[0].2, moves[0].3), Some((20, 3)));
    }

    #[test]
    fn test_container_frame_variable_sizing_and_reuse() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("LuaEngine creation");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("Loader registration");
        init_container_frame_lua(&engine, "wotlk-stock").expect("Container init");

        // Peupler le sac 1 avec 8 slots et le sac 2 avec 20 slots
        {
            let mut state = engine.state.write();
            state.bags.insert(0, vec![None; 16]);
            state.bags.insert(1, vec![None; 8]);
            state.bags.insert(2, vec![None; 20]);
        }

        // Ouvrir les sacs et vérifier la génération dynamique
        engine.lua.load("OpenBag(0); OpenBag(1); OpenBag(2)").exec().unwrap();

        let cf1_shown: bool = engine.lua.load("ContainerFrame1:IsShown()").eval().unwrap();
        let cf2_shown: bool = engine.lua.load("ContainerFrame2:IsShown()").eval().unwrap();
        let cf3_shown: bool = engine.lua.load("ContainerFrame3:IsShown()").eval().unwrap();
        assert!(cf1_shown);
        assert!(cf2_shown);
        assert!(cf3_shown);

        let cf1_id: u32 = engine.lua.load("ContainerFrame1:GetID()").eval().unwrap();
        let cf2_id: u32 = engine.lua.load("ContainerFrame2:GetID()").eval().unwrap();
        let cf3_id: u32 = engine.lua.load("ContainerFrame3:GetID()").eval().unwrap();
        assert_eq!(cf1_id, 0);
        assert_eq!(cf2_id, 1);
        assert_eq!(cf3_id, 2);

        // Fermer le sac 1 et vérifier réutilisation propre
        engine.lua.load("CloseBag(1)").exec().unwrap();
        let cf2_shown_after: bool = engine.lua.load("ContainerFrame2:IsShown()").eval().unwrap();
        assert!(!cf2_shown_after);
    }

    /// TSK-590 : le clic sur une case de sac doit charger le curseur.
    ///
    /// Les tests voisins appellent `PickupContainerItem` directement : ils
    /// couvrent le maillon Lua, jamais le chemin qu'emprunte le joueur. En jeu,
    /// la mesure du 2026-09-18 montre le contraire — le gestionnaire du bouton
    /// est atteint, et `GetCursorInfo()` reste `nil`. Ce test rejoue donc le
    /// geste par le `OnClick` du bouton réel, issu du pack FrameXML, sur la case
    /// que la mesure en jeu visait (case 14 du sac à dos).
    #[test]
    fn clic_sur_une_case_de_sac_charge_le_curseur_puis_depose() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("LuaEngine creation");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("Loader registration");
        // Comme en jeu : la barre d'action est montée elle aussi, et c'est elle
        // qui charge `MerchantFrame.xml.lua` — dont le vrai gestionnaire de case
        // dépend dès sa première ligne (`MerchantFrame_ResetRefundItem`).
        init_action_bars_lua(&engine, "wotlk-stock").expect("ActionBars init");
        init_container_frame_lua(&engine, "wotlk-stock").expect("Container init");

        {
            let mut state = engine.state.write();
            let mut bag0 = vec![None; 16];
            bag0[13] = Some(quest3d_lua::ItemData {
                id: 2592,
                name: "Wool Cloth".into(),
                icon: "Interface\\Icons\\INV_Fabric_Wool_01".into(),
                quality: 1,
                count: 20,
                is_locked: false,
                ..Default::default()
            });
            state.bags.insert(0, bag0);
        }

        engine.lua.load("OpenBag(0)").exec().expect("ouverture du sac à dos");

        // Le bouton visé est désigné par son identifiant de case, pas par son
        // rang : en jeu les boutons sont posés à l'envers (`Item3` -> case 14).
        let nom: String = engine
            .lua
            .load(
                r#"
                for i = 1, 16 do
                    local b = _G["ContainerFrame1Item"..i]
                    if b and b:GetID() == 14 then return b:GetName() end
                end
                return ""
                "#,
            )
            .eval()
            .expect("recherche du bouton de la case 14");
        assert!(!nom.is_empty(), "aucun bouton de sac ne porte la case 14");

        engine
            .lua
            .load(format!(
                r#"local b = _G["{nom}"]; b.__scripts.OnClick(b, "LeftButton")"#
            ))
            .exec()
            .expect("le clic sur une case de sac doit s'exécuter sans erreur");

        assert_eq!(
            engine.state.read().cursor_bag_slot,
            Some((0, 14)),
            "le clic sur une case occupée n'a pas chargé le curseur"
        );

        // Le second clic, sur une case libre : c'est lui qui fait naître
        // l'intention envoyée au serveur. Prendre sans pouvoir reposer ne
        // déplace rien.
        let cible: String = engine
            .lua
            .load(
                r#"
                for i = 1, 16 do
                    local b = _G["ContainerFrame1Item"..i]
                    if b and b:GetID() == 16 then return b:GetName() end
                end
                return ""
                "#,
            )
            .eval()
            .expect("recherche du bouton de la case 16");
        assert!(!cible.is_empty(), "aucun bouton de sac ne porte la case 16");

        engine
            .lua
            .load(format!(
                r#"local b = _G["{cible}"]; b.__scripts.OnClick(b, "LeftButton")"#
            ))
            .exec()
            .expect("le dépôt sur une case libre doit s'exécuter sans erreur");

        let moves = std::mem::take(&mut engine
            .state
            .write()
            .pending_item_moves);
        assert_eq!(
            moves,
            vec![(0, 14, 0, 16)],
            "le dépôt n'a produit aucune intention de déplacement"
        );
        assert_eq!(
            engine.state.read().cursor_bag_slot,
            None,
            "le curseur n'a pas été vidé par le dépôt"
        );
    }

    #[test]
    fn test_split_item_intent_and_network_mapping() {
        let engine = LuaEngine::new().expect("LuaEngine creation");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("Loader registration");
        init_container_frame_lua(&engine, "wotlk-stock").expect("Container init");

        {
            let mut state = engine.state.write();
            let mut bag0 = vec![None; 16];
            bag0[0] = Some(quest3d_lua::ItemData {
                id: 2592,
                name: "Wool Cloth".into(),
                icon: "Interface\\Icons\\INV_Fabric_Wool_01".into(),
                quality: 1,
                count: 20,
                is_locked: false,
                ..Default::default()
            });
            state.bags.insert(0, bag0);
            state.bags.insert(1, vec![None; 8]);
        }

        // Fractionner 7 Wool Cloth du sac 0 slot 1 vers le sac 1 slot 3
        engine.lua.load("SplitContainerItem(0, 1, 7)").exec().unwrap();
        assert!(engine.eval::<bool>("CursorHasItem()").unwrap());

        engine.lua.load("PickupContainerItem(1, 3)").exec().unwrap();
        assert!(!engine.eval::<bool>("CursorHasItem()").unwrap());

        let splits = std::mem::take(&mut engine.state.write().pending_item_splits);
        assert_eq!(splits.len(), 1);
        assert_eq!(splits[0], (0, 1, 1, 3, 7));

        // Vérification de la conversion d'indices réseau
        assert_eq!(lua_bag_slot_to_network(splits[0].0, splits[0].1), Some((255, 23)));
        assert_eq!(lua_bag_slot_to_network(splits[0].2, splits[0].3), Some((19, 2)));
    }

    #[test]
    fn bags_refresh_metadata_without_changing_guids() {
        let engine = LuaEngine::new().unwrap();
        let mut config = BagsUiConfig::default();
        let mut stats = PlayerStats::default();
        stats.backpack_items[0] = Some(101);
        stats.bag_items[0] = Some(201);
        let mut names = crate::net_entities::NameCache::default();
        names.container_num_slots.insert(201, 8);
        names.container_slots.insert(201, vec![Some(102); 8]);
        let mut items = HashMap::new();
        for guid in [101, 102] { items.insert(guid, (2592, "old-icon".into(), 20, false)); }
        sync_game_state_to_lua_bags(&engine, &stats, &mut config, &items, &names).unwrap();
        assert!(!sync_game_state_to_lua_bags(&engine, &stats, &mut config, &items, &names).unwrap());
        for guid in [101, 102] { items.insert(guid, (2592, "new-icon".into(), 13, true)); }
        assert!(sync_game_state_to_lua_bags(&engine, &stats, &mut config, &items, &names).unwrap(), "same GUID metadata changes must invalidate Lua snapshot");
        for bag in [0, 1] {
            let state = engine.state.read();
            let item = state.bags[&bag][0].as_ref().unwrap();
            assert_eq!((item.count, item.is_locked, item.icon.as_str()), (13, true, "new-icon"));
        }
        assert!(!sync_game_state_to_lua_bags(&engine, &stats, &mut config, &items, &names).unwrap());
    }

    #[test]
    fn bags_late_metadata_and_removal_refresh_lua() {
        let engine = LuaEngine::new().unwrap();
        let mut config = BagsUiConfig::default();
        let mut stats = PlayerStats::default();
        stats.backpack_items[0] = Some(101);
        let names = crate::net_entities::NameCache::default();
        let mut items = HashMap::new();
        sync_game_state_to_lua_bags(&engine, &stats, &mut config, &items, &names).unwrap();
        items.insert(101, (2592, "resolved-icon".into(), 7, false));
        assert!(sync_game_state_to_lua_bags(&engine, &stats, &mut config, &items, &names).unwrap());
        assert_eq!(engine.state.read().bags[&0][0].as_ref().unwrap().id, 2592);
        stats.backpack_items[0] = Some(0);
        assert!(sync_game_state_to_lua_bags(&engine, &stats, &mut config, &items, &names).unwrap());
        assert!(engine.state.read().bags[&0][0].is_none());
    }

    #[test]
    fn bags_update_event_is_numeric_and_sees_updated_snapshot() {
        let engine = LuaEngine::new().unwrap();
        engine.execute(r#"
            observed = {}
            local f = CreateFrame("Frame", "BagObserver")
            f:RegisterEvent("BAG_UPDATE")
            f:SetScript("OnEvent", function(self, event, bag)
                assert(type(bag) == "number", "bag id must be numeric")
                local _, count = GetContainerItemInfo(bag, 1)
                table.insert(observed, {bag, count})
            end)
        "#).unwrap();
        let mut config = BagsUiConfig::default();
        let mut stats = PlayerStats::default();
        stats.backpack_items[0] = Some(101);
        let mut items = HashMap::new(); items.insert(101, (2592, "icon".into(), 7, false));
        sync_game_state_to_lua_bags(&engine, &stats, &mut config, &items, &crate::net_entities::NameCache::default()).unwrap();
        let observed: (u32,u32,u32) = engine.eval("return #observed, observed[1][1], observed[1][2]").unwrap();
        assert_eq!(observed, (1,0,7));
    }

    #[test]
    fn test_ui_family_mounting_and_unmounting_coexistence() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("LuaEngine");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("Loader");
        init_player_frame_lua(&engine, "wotlk-stock").expect("PlayerFrame init");
        init_casting_bar_frame_lua(&engine, "wotlk-stock").expect("CastingBar init");
        init_action_bars_lua(&engine, "wotlk-stock").expect("ActionBars init");

        let screen = Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 };
        let mut gui_state = GuiState::default();

        // 1. Monter PlayerFrame
        let p_count = mount_ui_family(&engine.lua, &mut gui_state, UiFamily::PlayerFrame, screen).unwrap();
        assert!(p_count > 0);
        let total_after_player = gui_state.arena.nodes.len();
        assert!(gui_state.arena.nodes.iter().any(|n| n.name == "PlayerFrame"));

        // 2. Monter CastingBar sans casser PlayerFrame
        let c_count = mount_ui_family(&engine.lua, &mut gui_state, UiFamily::CastingBar, screen).unwrap();
        assert!(c_count > 0);
        assert_eq!(gui_state.arena.nodes.len(), total_after_player + c_count);
        assert!(gui_state.arena.nodes.iter().any(|n| n.name == "PlayerFrame"));
        assert!(gui_state.arena.nodes.iter().any(|n| n.name == "CastingBarFrame"));

        // 3. Monter ActionBars
        let a_count = mount_ui_family(&engine.lua, &mut gui_state, UiFamily::ActionBars, screen).unwrap();
        assert!(a_count > 0);
        assert!(gui_state.arena.nodes.iter().any(|n| n.name == "MainMenuBar"));
        assert!(gui_state.arena.nodes.iter().any(|n| n.name == "ActionButton1"));

        // 4. Démonter CastingBar : PlayerFrame et ActionBars restent intacts
        let removed = unmount_ui_family(&mut gui_state, UiFamily::CastingBar, screen);
        assert_eq!(removed, c_count);
        assert!(!gui_state.arena.nodes.iter().any(|n| n.name == "CastingBarFrame"));
        assert!(gui_state.arena.nodes.iter().any(|n| n.name == "PlayerFrame"));
        assert!(gui_state.arena.nodes.iter().any(|n| n.name == "MainMenuBar"));
    }

    /// TSK-1099 : la sortie de combat (`CombatFeedback_StopFullscreenStatus`) ne tombe plus en erreur.
    #[test]
    fn tsk1099_sortie_de_combat_sans_erreur() {
        if !crate::chemins::pack_compile_present() {
            return;
        }
        let engine = LuaEngine::new().expect("LuaEngine");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("Loader");
        init_player_frame_lua(&engine, "wotlk-stock").expect("PlayerFrame init");
        let r = engine.lua.load("CombatFeedback_StopFullscreenStatus() return LowHealthFrame ~= nil").eval::<bool>();
        assert_eq!(r.map_err(|e| e.to_string()), Ok(true));
    }

    #[test]
    fn test_player_frame_lua_sync_and_events() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("LuaEngine");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("Loader");
        init_player_frame_lua(&engine, "wotlk-stock").expect("PlayerFrame init");

        let stats = PlayerStats {
            health: Some(3500),
            max_health: Some(4000),
            power: Some(1500),
            max_power: Some(2000),
            level: Some(80),
            ..Default::default()
        };

        let changed = sync_game_state_to_lua_player_frame(&engine, &stats, 0x12345678, None, false).unwrap();
        assert!(changed);

        let (hp, max_hp, power, max_power, lvl): (u32, u32, u32, u32, u32) = engine.eval(r#"
            return UnitHealth("player"), UnitHealthMax("player"), UnitPower("player"), UnitPowerMax("player"), UnitLevel("player")
        "#).unwrap();

        assert_eq!(hp, 3500);
        assert_eq!(max_hp, 4000);
        assert_eq!(power, 1500);
        assert_eq!(max_power, 2000);
        assert_eq!(lvl, 80);

        // Vérifier l'état StatusBar dans l'arbre Lua
        let hb_val: f32 = engine.eval("return PlayerFrameHealthBar:GetValue()").unwrap();
        assert_eq!(hb_val, 3500.0);
    }

    #[test]
    fn test_target_frame_lua_sync_and_events() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("LuaEngine");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("Loader");
        init_target_frame_lua(&engine, "wotlk-stock").expect("TargetFrame init");

        assert!(!engine.eval::<bool>("return TargetFrame:IsShown()").unwrap());

        let target = quest3d_lua::UnitData {
            guid: 0x9999,
            name: "Lich King".into(),
            level: 83,
            health: 500000,
            max_health: 500000,
            power: 100000,
            max_power: 100000,
            exists: true,
            ..default()
        };

        let changed = sync_game_state_to_lua_target_frame(&engine, Some(0x9999), Some(&target)).unwrap();
        assert!(changed);
        assert!(engine.eval::<bool>("return TargetFrame:IsShown()").unwrap());
        assert_eq!(engine.eval::<String>("return UnitName('target')").unwrap(), "Lich King");
        assert_eq!(engine.eval::<u32>("return UnitHealth('target')").unwrap(), 500000);

        // Perte de cible
        let changed2 = sync_game_state_to_lua_target_frame(&engine, None, None).unwrap();
        assert!(changed2);
        assert!(!engine.eval::<bool>("return TargetFrame:IsShown()").unwrap());
    }

    #[test]
    fn test_casting_bar_frame_lua_sync_and_events() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("LuaEngine");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("Loader");
        init_casting_bar_frame_lua(&engine, "wotlk-stock").expect("CastingBar init");

        let cast_info = quest3d_lua::CastingInfo {
            name: "Fireball".into(),
            name_subtext: "".into(),
            text: "Fireball".into(),
            texture: "Interface\\Icons\\Spell_Fire_FlameBolt".into(),
            start_time: 1000.0,
            end_time: 3500.0,
            is_trade_skill: false,
            cast_id: 133,
            not_interruptible: false,
        };

        // Début d'incantation
        sync_game_state_to_lua_casting_bar(&engine, Some(&cast_info), None).unwrap();
        assert!(engine.eval::<bool>("return CastingBarFrame:IsShown()").unwrap());
        assert_eq!(engine.eval::<String>("return CastingBarFrameText:GetText()").unwrap(), "Fireball");

        // Fin d'incantation. TSK-585 : le vrai `CastingBarFrame.lua` ne masque
        // pas la barre d'un coup — il la passe au vert, la tient une seconde
        // (`CASTING_BAR_HOLD_TIME`) puis la fait disparaitre en fondu. L'extrait
        // manuscrit appelait `Hide()` tout de suite ; le test qui le verifiait
        // mesurait donc l'extrait, pas le client.
        let mut engine = engine;
        sync_game_state_to_lua_casting_bar(&engine, None, None).unwrap();
        assert!(engine.eval::<bool>("return CastingBarFrame:IsShown()").unwrap());
        assert_eq!(engine.eval::<u32>("return CastingBarFrame.fadeOut or 0").unwrap(), 1);

        assert!(
            barre_effacee_apres_fondu(&mut engine),
            "apres le maintien et le fondu, la barre doit disparaitre"
        );
    }

    /// TSK-585 -- fait tourner `CastingBarFrame_OnUpdate` le temps du maintien
    /// puis du fondu, et dit si la barre a fini par se masquer.
    fn barre_effacee_apres_fondu(engine: &mut LuaEngine) -> bool {
        for _ in 0..120 {
            engine.update(0.1).unwrap();
            if !engine.eval::<bool>("return CastingBarFrame:IsShown()").unwrap() {
                return true;
            }
        }
        false
    }

    /// Les scripts compagnons des XML doivent être chargés par l'initialisation
    /// elle-même, sans que l'appelant ait à enregistrer `__WOW_LOAD_FILE__`.
    ///
    /// En jeu, seule la synchronisation des sacs l'enregistrait, et trop tard :
    /// les `.xml.lua` sautaient alors silencieusement leur `<Script file=>`, et le
    /// manque ne se voyait qu'au premier survol (`BagSlotButton_OnEnter` nil).
    /// Les tests, eux, l'enregistraient à la main — ils ne pouvaient pas voir le
    /// défaut. Celui-ci ne l'enregistre délibérément pas.
    #[test]
    fn ui_family_init_loads_companion_scripts_without_prior_loader() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("LuaEngine");
        init_ui_family(&engine, UiFamily::ActionBars, "wotlk-stock").expect("ActionBars init");

        for global in [
            "SetItemButtonTexture",            // ItemButtonTemplate.lua
            "SetItemButtonTextureVertexColor", // ItemButtonTemplate.lua
            "BagSlotButton_OnEnter",           // MainMenuBarBagButtons.lua
            "BagSlotButton_OnClick",           // MainMenuBarBagButtons.lua
            "BackpackButton_OnClick",          // MainMenuBarBagButtons.lua
            "MicroButtonTooltipText",          // MainMenuBarMicroButtons.lua
            "PVPMicroButton_SetPushed",        // MainMenuBarMicroButtons.lua
        ] {
            let kind: String = engine
                .lua
                .load(format!("return type(_G[{global:?}])"))
                .eval()
                .expect("lecture du type de la globale");
            assert_eq!(
                kind, "function",
                "{global} absente : le script compagnon de son XML n'a pas été chargé"
            );
        }
    }

    #[test]
    fn test_action_bars_lua_sync_and_use_action() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("LuaEngine");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("Loader");
        init_action_bars_lua(&engine, "wotlk-stock").expect("ActionBars init");

        let actions = vec![
            (1, "spell", "Interface\\Icons\\Spell_Fire_FlameBolt", 133, true, 0.0, 0.0, true),
            (2, "spell", "Interface\\Icons\\Spell_Frost_FrostBolt02", 116, true, 10.0, 1.5, true),
        ];

        sync_game_state_to_lua_action_bars(&engine, &actions).unwrap();

        let tex1: String = engine.eval("return GetActionTexture(1)").unwrap();
        assert_eq!(tex1, "Interface\\Icons\\Spell_Fire_FlameBolt");

        // TSK-586 : la texture connue ne suffit pas, c'est ce que ce test
        // croyait. En jeu, `GetActionTexture` repondait alors que les douze
        // boutons restaient vides : `ActionButton_Update` s'interrompait avant
        // la pose de l'icone. On verifie donc le bouton, pas seulement l'etat.
        let icone1: Option<String> = engine.eval("return ActionButton1Icon:GetTexture()").unwrap();
        assert_eq!(
            icone1.as_deref(),
            Some("Interface\\Icons\\Spell_Fire_FlameBolt"),
            "le bouton d'action ne porte pas l'icone de son sort"
        );

        // TSK-586 : `ActionButton_Update` ecrit `GetActionText` dans
        // `ActionButtonNName`. Le client ne remplit ce texte que pour une macro ;
        // en y rendant le nom du sort, « Colere (Rang 1) » barrait chaque bouton.
        // Le nom est donc pose dans l'etat pour les deux slots : seul le slot
        // macro doit ressortir a l'ecran.
        {
            let mut st = engine.state.write();
            st.action_slots.get_mut(&1).unwrap().name = "Colere (Rang 1)".into();
            let macro_slot = st.action_slots.get_mut(&2).unwrap();
            macro_slot.action_type = "macro".into();
            macro_slot.name = "MaMacro".into();
        }
        engine
            .lua
            .load("ActionButton_Update(ActionButton1); ActionButton_Update(ActionButton2)")
            .exec()
            .unwrap();

        let nom1: String = engine
            .eval("return ActionButton1Name:GetText() or ''")
            .unwrap();
        assert_eq!(
            nom1, "",
            "un sort ne porte pas de libelle sur son bouton, seule une macro en a un"
        );
        let nom2: String = engine
            .eval("return ActionButton2Name:GetText() or ''")
            .unwrap();
        assert_eq!(nom2, "MaMacro", "le nom d'une macro doit rester affiche");

        let (cd_start, cd_dur, _): (f32, f32, u32) = engine.eval("return GetActionCooldown(2)").unwrap();
        assert_eq!(cd_start, 10.0);
        assert_eq!(cd_dur, 1.5);

        // Clic sur l'action 1
        engine.lua.load("ActionButton1:Click()").exec().unwrap();
        let pending = std::mem::take(&mut engine.state.write().pending_actions);
        assert_eq!(pending, vec![1]);
    }

    #[test]
    fn test_reset_ui_session_clean_slate() {
        let engine = LuaEngine::new().expect("LuaEngine");
        let mut gui_state = GuiState::default();
        let mut registry = UiFamilyRegistry::default();
        let screen = Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 };

        mount_ui_family(&engine.lua, &mut gui_state, UiFamily::PlayerFrame, screen).unwrap();
        registry.mounted_families.insert(UiFamily::PlayerFrame);

        {
            let mut st = engine.state.write();
            st.pending_casts.push((133, None));
            st.pending_actions.push(1);
            st.cursor_item = Some(quest3d_lua::ItemData::default());
        }

        reset_ui_session(&engine, &mut gui_state, &mut registry, screen);

        assert!(registry.mounted_families.is_empty());
        assert_eq!(gui_state.arena.nodes.len(), 0);
        assert!(engine.state.read().pending_casts.is_empty());
        assert!(engine.state.read().pending_actions.is_empty());
        assert!(engine.state.read().cursor_item.is_none());
    }

    #[test]
    fn test_tsk551_pilot_spells_hud_lua_full_chain() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        // TSK-551 : Vérification de bout en bout des 4 sorts pilotes déclenchés depuis les boutons d'action Lua
        let engine = LuaEngine::new().expect("LuaEngine");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("Loader");
        init_hud_lua(&engine, "wotlk-stock").expect("HUD Lua init");

        // 1. Initialiser le joueur, la cible et les 4 sorts pilotes dans les barres d'action
        // Sort 133: Trait de feu (Fireball)
        // Sort 116: Éclair de givre (Frostbolt)
        // Sort 403: Éclair (Lightning Bolt)
        // Sort 331: Vague de soins (Healing Wave)
        let spells_actions = vec![
            (1, "spell", "Interface\\Icons\\Spell_Fire_FlameBolt", 133, true, 0.0, 0.0, true),
            (2, "spell", "Interface\\Icons\\Spell_Frost_FrostBolt02", 116, true, 0.0, 0.0, true),
            (3, "spell", "Interface\\Icons\\Spell_Nature_Lightning", 403, true, 0.0, 0.0, true),
            (4, "spell", "Interface\\Icons\\Spell_Nature_MagicImmunity", 331, true, 0.0, 0.0, true),
        ];
        sync_game_state_to_lua_action_bars(&engine, &spells_actions).unwrap();

        let target = quest3d_lua::UnitData {
            guid: 0xF130000000000001,
            name: "Training Dummy".into(),
            level: 80,
            health: 100000,
            max_health: 100000,
            power: 10000,
            max_power: 10000,
            exists: true,
            ..default()
        };
        sync_game_state_to_lua_target_frame(&engine, Some(0xF130000000000001), Some(&target)).unwrap();

        // 2. Test Sort 133 (Trait de feu)
        engine.lua.load("ActionButton1:Click()").exec().unwrap();
        let action1 = std::mem::take(&mut engine.state.write().pending_actions);
        assert_eq!(action1, vec![1], "Clic bouton 1 doit émettre une intention pour slot 1");

        let fire_cast = quest3d_lua::CastingInfo {
            name: "Trait de feu".into(),
            name_subtext: "Rang 14".into(),
            text: "Trait de feu".into(),
            texture: "Interface\\Icons\\Spell_Fire_FlameBolt".into(),
            start_time: 1000.0,
            end_time: 3500.0,
            is_trade_skill: false,
            cast_id: 133,
            not_interruptible: false,
        };
        sync_game_state_to_lua_casting_bar(&engine, Some(&fire_cast), None).unwrap();
        assert!(engine.eval::<bool>("return CastingBarFrame:IsShown()").unwrap());
        assert_eq!(engine.eval::<String>("return CastingBarFrameText:GetText()").unwrap(), "Trait de feu");

        // Fin de cast 133 & déclenchement cooldown
        sync_game_state_to_lua_casting_bar(&engine, None, None).unwrap();
        // TSK-585 : le vrai FrameXML tient la barre une seconde puis l'efface en
        // fondu ; elle ne disparait pas a l'instant de la fin d'incantation.
        assert_eq!(engine.eval::<u32>("return CastingBarFrame.fadeOut or 0").unwrap(), 1);

        // 3. Test Sort 116 (Éclair de givre)
        engine.lua.load("ActionButton2:Click()").exec().unwrap();
        let action2 = std::mem::take(&mut engine.state.write().pending_actions);
        assert_eq!(action2, vec![2]);

        let frost_cast = quest3d_lua::CastingInfo {
            name: "Éclair de givre".into(),
            name_subtext: "Rang 16".into(),
            text: "Éclair de givre".into(),
            texture: "Interface\\Icons\\Spell_Frost_FrostBolt02".into(),
            start_time: 4000.0,
            end_time: 6500.0,
            is_trade_skill: false,
            cast_id: 116,
            not_interruptible: false,
        };
        sync_game_state_to_lua_casting_bar(&engine, Some(&frost_cast), None).unwrap();
        assert_eq!(engine.eval::<String>("return CastingBarFrameText:GetText()").unwrap(), "Éclair de givre");
        sync_game_state_to_lua_casting_bar(&engine, None, None).unwrap();

        // 4. Test Sort 403 (Éclair)
        engine.lua.load("ActionButton3:Click()").exec().unwrap();
        let action3 = std::mem::take(&mut engine.state.write().pending_actions);
        assert_eq!(action3, vec![3]);

        let lightning_cast = quest3d_lua::CastingInfo {
            name: "Éclair".into(),
            name_subtext: "Rang 14".into(),
            text: "Éclair".into(),
            texture: "Interface\\Icons\\Spell_Nature_Lightning".into(),
            start_time: 7000.0,
            end_time: 9000.0,
            is_trade_skill: false,
            cast_id: 403,
            not_interruptible: false,
        };
        sync_game_state_to_lua_casting_bar(&engine, Some(&lightning_cast), None).unwrap();
        assert_eq!(engine.eval::<String>("return CastingBarFrameText:GetText()").unwrap(), "Éclair");
        sync_game_state_to_lua_casting_bar(&engine, None, None).unwrap();

        // 5. Test Sort 331 (Vague de soins)
        engine.lua.load("ActionButton4:Click()").exec().unwrap();
        let action4 = std::mem::take(&mut engine.state.write().pending_actions);
        assert_eq!(action4, vec![4]);

        let heal_cast = quest3d_lua::CastingInfo {
            name: "Vague de soins".into(),
            name_subtext: "Rang 14".into(),
            text: "Vague de soins".into(),
            texture: "Interface\\Icons\\Spell_Nature_MagicImmunity".into(),
            start_time: 10000.0,
            end_time: 12500.0,
            is_trade_skill: false,
            cast_id: 331,
            not_interruptible: false,
        };
        sync_game_state_to_lua_casting_bar(&engine, Some(&heal_cast), None).unwrap();
        assert_eq!(engine.eval::<String>("return CastingBarFrameText:GetText()").unwrap(), "Vague de soins");
        sync_game_state_to_lua_casting_bar(&engine, None, None).unwrap();

        // 6. Test Cas Limite : Interruption de cast
        sync_game_state_to_lua_casting_bar(&engine, Some(&fire_cast), None).unwrap();
        // TSK-585 : le vrai FrameXML n'accepte l'interruption que si l'evenement
        // porte le `castID` de l'incantation en cours (`CastingBarFrame.lua:145`),
        // comme le serveur l'envoie. Sans lui le client l'ignore — l'ancien test,
        // qui n'envoyait que l'unite, ne mesurait que l'extrait manuscrit.
        engine
            .fire_event_with_values(
                "UNIT_SPELLCAST_INTERRUPTED",
                LuaMultiValue::from_vec(vec![
                    LuaValue::String(engine.lua.create_string("player").unwrap()),
                    LuaValue::String(engine.lua.create_string(&*fire_cast.name).unwrap()),
                    LuaValue::String(engine.lua.create_string("").unwrap()),
                    LuaValue::Integer(fire_cast.cast_id as _),
                    LuaValue::Integer(fire_cast.cast_id as _),
                ]),
            )
            .unwrap();
        assert_eq!(
            engine.eval::<String>("return CastingBarFrameText:GetText()").unwrap(),
            "Interrupted",
            "le libelle vient de `INTERRUPTED` dans GlobalStrings, pas d'une chaine en dur"
        );
        // La barre interrompue reste rouge a l'ecran le temps du maintien.
        assert!(engine.eval::<bool>("return CastingBarFrame:IsShown()").unwrap());
    }

    /// TSK-613 : un echec ou une interruption releves en jeu atteignent `CastingBarFrame` avant
    /// le `STOP` (sinon la barre passe au vert « fini ») ; le libelle vient de GlobalStrings.
    #[test]
    fn tsk613_echec_et_interruption_remontent_a_la_barre_avant_l_arret() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        use crate::spell_mechanics::{FinIncantation, MotifFin};
        let engine = LuaEngine::new().expect("LuaEngine");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("Loader");
        init_hud_lua(&engine, "wotlk-stock").expect("HUD Lua init");
        engine.lua.load("__tsk613 = {} local f = CreateFrame('Frame') \
            for _, e in ipairs({'UNIT_SPELLCAST_FAILED', 'UNIT_SPELLCAST_FAILED_QUIET', 'UNIT_SPELLCAST_INTERRUPTED', 'UNIT_SPELLCAST_STOP'}) do f:RegisterEvent(e) end \
            f:SetScript('OnEvent', function(_, e, u, n, r, id) table.insert(__tsk613, e..':'..u..':'..n..':'..tostring(id)) end)").exec().unwrap();
        let cast = |id: u32, debut: f64| quest3d_lua::CastingInfo {
            name: "Trait de feu".into(),
            name_subtext: String::new(),
            text: "Trait de feu".into(),
            texture: "Interface\\Icons\\Spell_Fire_FlameBolt".into(),
            start_time: debut,
            end_time: debut + 3000.0,
            is_trade_skill: false,
            cast_id: id,
            not_interruptible: false,
        };
        let journal = || engine.eval::<Vec<String>>("local t = __tsk613 __tsk613 = {} return t").unwrap();
        let texte = || engine.eval::<String>("return CastingBarFrameText:GetText()").unwrap();

        for (motif, libelle, evenement) in [
            (MotifFin::Echec, "Failed", "UNIT_SPELLCAST_FAILED"),
            (MotifFin::Interruption, "Interrupted", "UNIT_SPELLCAST_INTERRUPTED"),
        ] {
            sync_game_state_to_lua_casting_bar(&engine, Some(&cast(133, 1000.0)), None).unwrap();
            journal();
            emettre_fins_d_incantation(&engine, &[FinIncantation { motif, spell_id: 133, nom: "Trait de feu".into() }]);
            sync_game_state_to_lua_casting_bar(&engine, None, None).unwrap();
            assert_eq!(journal(), vec![format!("{evenement}:player:Trait de feu:133"), "UNIT_SPELLCAST_STOP:player:Trait de feu:133".to_string()]);
            assert_eq!(texte(), libelle);
            assert!(engine.eval::<bool>("return CastingBarFrame:IsShown()").unwrap(), "la barre rouge reste le temps du maintien");
            // Une nouvelle incantation repart d'une barre propre.
            engine.lua.load("CastingBarFrame.fadeOut = nil CastingBarFrame:Hide()").exec().unwrap();
        }

        // Le refus silencieux (`SPELL_FAILED_DONT_REPORT`) a son propre evenement.
        emettre_fins_d_incantation(&engine, &[FinIncantation { motif: MotifFin::EchecSilencieux, spell_id: 75, nom: "Tir automatique".into() }]);
        assert_eq!(journal(), vec!["UNIT_SPELLCAST_FAILED_QUIET:player:Tir automatique:75".to_string()]);
    }

    /// TSK-593 : le panneau des options graphiques se charge et propose les
    /// resolutions publiees par le moteur.
    #[test]
    fn le_panneau_video_liste_les_resolutions_et_demande_le_changement() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().unwrap();
        let profile = "wotlk-stock";
        {
            let mut st = engine.state.write();
            st.screen_resolutions = vec!["1280x720".into(), "1920x1080".into(), "2560x1440".into()];
            st.current_resolution = 2;
            st.refresh_rates = vec![60];
        }

        init_game_menu_lua(&engine, profile).unwrap();
        init_video_options_lua(&engine, profile).unwrap();

        assert!(
            engine.eval::<bool>("return VideoOptionsFrame ~= nil").unwrap(),
            "VideoOptionsFrame doit exister apres le chargement du pack"
        );

        // Le menu deroulant lit la liste par GetScreenResolutions().
        let n: i32 = engine
            .eval("return select('#', GetScreenResolutions())")
            .unwrap();
        assert_eq!(n, 3);

        // Le menu deroulant des resolutions doit exister et savoir se remplir.
        let sonde: String = engine
            .eval(
                r#"
                local dd = VideoOptionsResolutionPanelResolutionDropDown
                if not dd then return "menu deroulant absent" end
                if not VideoOptionsResolutionPanelResolutionDropDown_Initialize then
                    return "initialiseur absent"
                end
                local entrees = {}
                local vrai_creer = UIDropDownMenu_AddButton
                UIDropDownMenu_AddButton = function(info, level)
                    table.insert(entrees, info.text)
                end
                local ok, err = pcall(VideoOptionsResolutionPanelResolutionDropDown_Initialize)
                UIDropDownMenu_AddButton = vrai_creer
                if not ok then return "echec initialisation : " .. tostring(err) end
                return table.concat(entrees, ",")
            "#,
            )
            .unwrap();
        assert_eq!(
            sonde, "1280x720 (Wide),1920x1080 (Wide),2560x1440 (Wide)",
            "le menu deroulant doit proposer les resolutions publiees par le moteur"
        );

        // Un choix dans le menu passe par SetValue, exactement comme le panneau.
        engine
            .execute(
                "VideoOptionsResolutionPanelResolutionDropDown_OnLoad(VideoOptionsResolutionPanelResolutionDropDown)\n\
                 VideoOptionsResolutionPanelResolutionDropDown:SetValue(3)",
            )
            .unwrap();
        assert_eq!(engine.state.read().pending_resolution, Some(3));
    }


    /// TSK-593 : le panneau affichait « RESOLUTION_LABEL » et « REFRESH_RATE »
    /// en clair. L'attribut `text` d'un `<FontString>` est une cle de chaine
    /// globale, que le compilateur XML emettait telle quelle.
    ///
    /// La mesure passe par la VM et les fichiers compiles reels : c'est le
    /// texte effectivement pose sur le widget qui est lu, pas la forme du code
    /// genere (verifiee, elle, cote compilateur).
    #[test]
    fn le_panneau_video_affiche_les_chaines_globales_et_non_les_cles() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().unwrap();
        let profile = "wotlk-stock";
        init_game_menu_lua(&engine, profile).unwrap();
        init_video_options_lua(&engine, profile).unwrap();

        let titre: String = engine
            .eval("return VideoOptionsResolutionPanelTitle:GetText()")
            .unwrap();
        assert_eq!(
            titre,
            engine.eval::<String>("return RESOLUTION_LABEL").unwrap(),
            "le titre doit afficher la chaine globale, pas la cle"
        );
        assert_ne!(titre, "RESOLUTION_LABEL");
    }

    /// TSK-552 : Validation du menu de jeu (GameMenuFrame), des boutons Quit / Logout et de la sortie complète du process
    #[test]
    fn test_tsk552_game_menu_quit_and_logout() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().unwrap();
        let profile = "wotlk-stock";

        // 1. Initialisation de la famille GameMenu
        init_game_menu_lua(&engine, profile).unwrap();

        // 2. Montage dans GuiState
        let mut gui_state = GuiState::default();
        let screen = Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 };
        let count = mount_ui_family(&engine.lua, &mut gui_state, UiFamily::GameMenu, screen).unwrap();
        assert!(count > 0, "GameMenuFrame doit instancier des noeuds de rendu");
        assert!(gui_state.arena.by_name.contains_key("GameMenuFrame"));
        assert!(gui_state.arena.by_name.contains_key("GameMenuButtonQuit"));
        assert!(gui_state.arena.by_name.contains_key("GameMenuButtonLogout"));
        assert!(gui_state.arena.by_name.contains_key("GameMenuButtonContinue"));

        // 3. Test de ToggleGameMenu
        assert!(!engine.eval::<bool>("return GameMenuFrame:IsShown()").unwrap());
        engine.lua.load("ToggleGameMenu()").exec().unwrap();
        assert!(engine.eval::<bool>("return GameMenuFrame:IsShown()").unwrap());
        engine.lua.load("ToggleGameMenu()").exec().unwrap();
        assert!(!engine.eval::<bool>("return GameMenuFrame:IsShown()").unwrap());

        // 4. Test du bouton Quitter le jeu (GameMenuButtonQuit -> Quit() -> pending_quit = true)
        assert!(!engine.state.read().pending_quit);
        engine.lua.load("GameMenuFrame:Show()").exec().unwrap();
        engine.lua.load("GameMenuButtonQuit:Click()").exec().unwrap();
        assert!(engine.state.read().pending_quit);
        assert!(!engine.eval::<bool>("return GameMenuFrame:IsShown()").unwrap(), "GameMenuFrame doit se masquer après clic Quit");

        // Reset intent
        engine.state.write().pending_quit = false;

        // 5. Test du bouton Déconnexion (GameMenuButtonLogout -> Logout() -> pending_logout = true)
        assert!(!engine.state.read().pending_logout);
        engine.lua.load("GameMenuFrame:Show()").exec().unwrap();
        engine.lua.load("GameMenuButtonLogout:Click()").exec().unwrap();
        assert!(engine.state.read().pending_logout);
        assert!(!engine.eval::<bool>("return GameMenuFrame:IsShown()").unwrap(), "GameMenuFrame doit se masquer après clic Logout");

        // 6. Test direct de l'API ForceQuit()
        engine.state.write().pending_quit = false;
        engine.lua.load("ForceQuit()").exec().unwrap();
        assert!(engine.state.read().pending_quit);
    }

    /// TSK-538 : Validation du socle de montage multi-familles, isolation des sous-arènes et coexistence
    #[test]
    fn test_tsk538_family_mounting_unmounting_and_coexistence() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().unwrap();
        let profile = "wotlk-stock";
        register_wow_file_loader(&engine.lua, profile).unwrap();
        init_hud_lua(&engine, profile).unwrap();

        let mut gui_state = GuiState::default();
        let screen = Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 };
        let mut registry = UiFamilyRegistry::default();

        // 1. Montage dynamique de PlayerFrame et TargetFrame
        let c_player = mount_ui_family(&engine.lua, &mut gui_state, UiFamily::PlayerFrame, screen).unwrap();
        assert!(c_player > 0, "PlayerFrame doit produire des nœuds");
        registry.mounted_families.insert(UiFamily::PlayerFrame);
        registry.set_mode(UiFamily::PlayerFrame, BagsUiMode::Lua);

        let c_target = mount_ui_family(&engine.lua, &mut gui_state, UiFamily::TargetFrame, screen).unwrap();
        assert!(c_target > 0, "TargetFrame doit produire des nœuds");
        registry.mounted_families.insert(UiFamily::TargetFrame);
        registry.set_mode(UiFamily::TargetFrame, BagsUiMode::Lua);

        assert!(gui_state.arena.by_name.contains_key("PlayerFrame"));
        assert!(gui_state.arena.by_name.contains_key("TargetFrame"));
        let total_nodes = gui_state.arena.nodes.len();

        // 2. Montage de ActionBars
        let c_actions = mount_ui_family(&engine.lua, &mut gui_state, UiFamily::ActionBars, screen).unwrap();
        assert!(c_actions > 0, "ActionBars doit produire des nœuds");
        registry.mounted_families.insert(UiFamily::ActionBars);
        assert!(gui_state.arena.nodes.len() > total_nodes);
        assert!(gui_state.arena.by_name.contains_key("MainMenuBar"));
        assert!(gui_state.arena.by_name.contains_key("ActionButton1"));

        // 3. Démontage ciblé de TargetFrame : PlayerFrame et ActionBars doivent rester intacts
        let removed = unmount_ui_family(&mut gui_state, UiFamily::TargetFrame, screen);
        assert!(removed > 0);
        registry.mounted_families.remove(&UiFamily::TargetFrame);
        registry.set_mode(UiFamily::TargetFrame, BagsUiMode::Native);

        assert!(!gui_state.arena.by_name.contains_key("TargetFrame"));
        assert!(gui_state.arena.by_name.contains_key("PlayerFrame"));
        assert!(gui_state.arena.by_name.contains_key("MainMenuBar"));

        // 4. Remise à zéro complète de la session
        reset_ui_session(&engine, &mut gui_state, &mut registry, screen);
        assert_eq!(gui_state.arena.nodes.len(), 0);
        assert!(registry.mounted_families.is_empty());
    }

    /// TSK-539 : Qualification complète du PlayerFrame, TargetFrame et CastingBarFrame en Lua
    #[test]
    fn test_tsk539_player_target_and_casting_bar_full_lifecycle() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().unwrap();
        let profile = "wotlk-stock";
        register_wow_file_loader(&engine.lua, profile).unwrap();
        init_hud_lua(&engine, profile).unwrap();

        let mut gui_state = GuiState::default();
        let screen = Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 };

        // 1. Montage initial des trois familles
        mount_ui_family(&engine.lua, &mut gui_state, UiFamily::PlayerFrame, screen).unwrap();
        mount_ui_family(&engine.lua, &mut gui_state, UiFamily::TargetFrame, screen).unwrap();
        mount_ui_family(&engine.lua, &mut gui_state, UiFamily::CastingBar, screen).unwrap();

        assert!(gui_state.arena.by_name.contains_key("PlayerFrame"));
        assert!(gui_state.arena.by_name.contains_key("TargetFrame"));
        assert!(gui_state.arena.by_name.contains_key("CastingBarFrame"));

        // 2. Test du cycle de vie du PlayerFrame (Stats, Classe, Race, Mort, Résurrection)
        let player_appearance = crate::net_movement::LocalPlayerAppearance {
            race: 1, // Human
            class: 8, // Mage
            gender: 0,
            skin: 0,
            face: 0,
            hair_style: 0,
            hair_color: 0,
            facial_hair: 0,
            name: "Archimage".into(),
            initial_equipment: [(0, 0); 23],
        };

        let mut player_stats = PlayerStats {
            health: Some(4500),
            max_health: Some(4500),
            power: Some(6200),
            max_power: Some(6200),
            level: Some(80),
            ..default()
        };

        sync_game_state_to_lua_player_frame(&engine, &player_stats, 0x1001, Some(&player_appearance), false).unwrap();
        assert_eq!(engine.eval::<String>("return UnitName('player')").unwrap(), "Archimage");
        assert_eq!(engine.eval::<u32>("return UnitHealth('player')").unwrap(), 4500);
        assert_eq!(engine.eval::<u32>("return UnitHealthMax('player')").unwrap(), 4500);
        assert_eq!(engine.eval::<u32>("return UnitPower('player')").unwrap(), 6200);
        assert_eq!(engine.eval::<u32>("return UnitPowerMax('player')").unwrap(), 6200);
        assert_eq!(engine.eval::<u32>("return UnitLevel('player')").unwrap(), 80);
        assert!(!engine.eval::<bool>("return UnitIsDead('player')").unwrap());

        // Mise à jour partielle (Dégâts reçus)
        player_stats.health = Some(2100);
        player_stats.power = Some(4800);
        sync_game_state_to_lua_player_frame(&engine, &player_stats, 0x1001, Some(&player_appearance), false).unwrap();
        assert_eq!(engine.eval::<u32>("return UnitHealth('player')").unwrap(), 2100);
        assert_eq!(engine.eval::<u32>("return UnitPower('player')").unwrap(), 4800);

        // Mort du joueur
        player_stats.health = Some(0);
        sync_game_state_to_lua_player_frame(&engine, &player_stats, 0x1001, Some(&player_appearance), true).unwrap();
        assert_eq!(engine.eval::<u32>("return UnitHealth('player')").unwrap(), 0);
        assert!(engine.eval::<bool>("return UnitIsDead('player')").unwrap());

        // Résurrection
        player_stats.health = Some(4500);
        sync_game_state_to_lua_player_frame(&engine, &player_stats, 0x1001, Some(&player_appearance), false).unwrap();
        assert!(!engine.eval::<bool>("return UnitIsDead('player')").unwrap());

        // 3. Test du cycle de vie du TargetFrame (Acquisition, Stats, Perte de cible)
        assert!(!engine.eval::<bool>("return UnitExists('target')").unwrap());

        let target_data = quest3d_lua::UnitData {
            guid: 0x9999,
            name: "Roi-Liche".into(),
            class_name: "DEATHKNIGHT".into(),
            class_id: 6,
            race_name: "SCOURGE".into(),
            race_id: 5,
            level: 83,
            health: 1200000,
            max_health: 1200000,
            power: 100,
            max_power: 100,
            base_mana: 0,
            base_health: 0,
            power_type: 6,
            is_dead: false,
            can_attack: true,
            exists: true,
            speed: 7.0,
            casting: None,
            channeling: None,
            auras: Vec::new(),
            ..Default::default()
        };

        sync_game_state_to_lua_target_frame(&engine, Some(0x9999), Some(&target_data)).unwrap();
        assert!(engine.eval::<bool>("return UnitExists('target')").unwrap());
        assert_eq!(engine.eval::<String>("return UnitName('target')").unwrap(), "Roi-Liche");
        assert_eq!(engine.eval::<u32>("return UnitHealth('target')").unwrap(), 1200000);
        assert_eq!(engine.eval::<u32>("return UnitHealthMax('target')").unwrap(), 1200000);
        assert_eq!(engine.eval::<u32>("return UnitLevel('target')").unwrap(), 83);

        // Perte de cible
        sync_game_state_to_lua_target_frame(&engine, None, None).unwrap();
        assert!(!engine.eval::<bool>("return UnitExists('target')").unwrap());

        // 4. Test du cycle de vie du CastingBarFrame (Incantation, Progression, Fin, Interruption, Canalisation)
        let fireball = quest3d_lua::CastingInfo {
            name: "Boule de feu".into(),
            name_subtext: "Rang 14".into(),
            text: "Boule de feu".into(),
            texture: "Interface\\Icons\\Spell_Fire_FlameBolt".into(),
            start_time: 1000.0,
            end_time: 4000.0,
            is_trade_skill: false,
            cast_id: 133,
            not_interruptible: false,
        };

        // Début incantation
        sync_game_state_to_lua_casting_bar(&engine, Some(&fireball), None).unwrap();
        let (cast_name, _, _, _, start_t, end_t, _, cast_id, _) = engine.eval::<(Option<String>, Option<String>, Option<String>, Option<String>, Option<f64>, Option<f64>, Option<bool>, Option<u32>, Option<bool>)>("return UnitCastingInfo('player')").unwrap();
        assert_eq!(cast_name, Some("Boule de feu".into()));
        assert_eq!(start_t, Some(1000.0));
        assert_eq!(end_t, Some(4000.0));
        assert_eq!(cast_id, Some(133));

        // Fin normale d'incantation
        sync_game_state_to_lua_casting_bar(&engine, None, None).unwrap();
        let (no_cast, _, _, _, _, _, _, _, _) = engine.eval::<(Option<String>, Option<String>, Option<String>, Option<String>, Option<f64>, Option<f64>, Option<bool>, Option<u32>, Option<bool>)>("return UnitCastingInfo('player')").unwrap();
        assert_eq!(no_cast, None);

        // Interruption d'incantation
        sync_game_state_to_lua_casting_bar(&engine, Some(&fireball), None).unwrap();
        // TSK-585 : le vrai FrameXML n'accepte l'interruption que si l'evenement
        // porte le `castID` de l'incantation en cours (`CastingBarFrame.lua:145`),
        // comme le serveur l'envoie. Sans lui le client l'ignore — l'ancien test,
        // qui n'envoyait que l'unite, ne mesurait que l'extrait manuscrit.
        engine
            .fire_event_with_values(
                "UNIT_SPELLCAST_INTERRUPTED",
                LuaMultiValue::from_vec(vec![
                    LuaValue::String(engine.lua.create_string("player").unwrap()),
                    LuaValue::String(engine.lua.create_string(&*fireball.name).unwrap()),
                    LuaValue::String(engine.lua.create_string("").unwrap()),
                    LuaValue::Integer(fireball.cast_id as _),
                    LuaValue::Integer(fireball.cast_id as _),
                ]),
            )
            .unwrap();
        assert_eq!(
            engine.eval::<String>("return CastingBarFrameText:GetText()").unwrap(),
            "Interrupted",
            "le libelle vient de `INTERRUPTED` dans GlobalStrings, pas d'une chaine en dur"
        );

        // Canalisation
        let blizzard = quest3d_lua::CastingInfo {
            name: "Blizzard".into(),
            name_subtext: "Rang 9".into(),
            text: "Blizzard".into(),
            texture: "Interface\\Icons\\Spell_Frost_IceStorm".into(),
            start_time: 5000.0,
            end_time: 13000.0,
            is_trade_skill: false,
            cast_id: 10,
            not_interruptible: false,
        };

        sync_game_state_to_lua_casting_bar(&engine, None, Some(&blizzard)).unwrap();
        let (chan_name, _, _, _, chan_start, chan_end, _, _) = engine.eval::<(Option<String>, Option<String>, Option<String>, Option<String>, Option<f64>, Option<f64>, Option<bool>, Option<bool>)>("return UnitChannelInfo('player')").unwrap();
        assert_eq!(chan_name, Some("Blizzard".into()));
        assert_eq!(chan_start, Some(5000.0));
        assert_eq!(chan_end, Some(13000.0));

        // Fin de canalisation
        sync_game_state_to_lua_casting_bar(&engine, None, None).unwrap();
        let (no_chan, _, _, _, _, _, _, _) = engine.eval::<(Option<String>, Option<String>, Option<String>, Option<String>, Option<f64>, Option<f64>, Option<bool>, Option<bool>)>("return UnitChannelInfo('player')").unwrap();
        assert_eq!(no_chan, None);
    }

    /// TSK-540 : Qualification complète des barres d'action, cooldowns, clics et glisser-déposer en Lua
    #[test]
    fn test_tsk540_action_bars_cooldowns_and_shortcuts() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().unwrap();
        let profile = "wotlk-stock";
        register_wow_file_loader(&engine.lua, profile).unwrap();
        init_hud_lua(&engine, profile).unwrap();

        let mut gui_state = GuiState::default();
        let screen = Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 };

        // 1. Montage de la famille ActionBars
        let count = mount_ui_family(&engine.lua, &mut gui_state, UiFamily::ActionBars, screen).unwrap();
        assert!(count > 0, "ActionBars doit créer des nœuds de rendu");
        assert!(gui_state.arena.by_name.contains_key("MainMenuBar"));
        assert!(gui_state.arena.by_name.contains_key("ActionButton1"));
        assert!(gui_state.arena.by_name.contains_key("ActionButton12"));

        // 2. Synchronisation initiale des 12 slots de la barre d'action
        let slots = vec![
            (1, "spell", "Interface\\Icons\\Spell_Fire_FlameBolt", 133, true, 0.0, 0.0, true),
            (2, "spell", "Interface\\Icons\\Spell_Frost_FrostBolt02", 116, true, 0.0, 0.0, true),
            (3, "spell", "Interface\\Icons\\Spell_Nature_Lightning", 403, true, 0.0, 0.0, true),
            (4, "spell", "Interface\\Icons\\Spell_Nature_MagicImmunity", 331, true, 0.0, 0.0, true),
            (5, "item", "Interface\\Icons\\INV_Potion_51", 118, true, 0.0, 0.0, true),
            (6, "empty", "Interface\\Icons\\INV_Misc_QuestionMark", 0, false, 0.0, 0.0, false),
            (7, "empty", "Interface\\Icons\\INV_Misc_QuestionMark", 0, false, 0.0, 0.0, false),
            (8, "empty", "Interface\\Icons\\INV_Misc_QuestionMark", 0, false, 0.0, 0.0, false),
            (9, "empty", "Interface\\Icons\\INV_Misc_QuestionMark", 0, false, 0.0, 0.0, false),
            (10, "empty", "Interface\\Icons\\INV_Misc_QuestionMark", 0, false, 0.0, 0.0, false),
            (11, "empty", "Interface\\Icons\\INV_Misc_QuestionMark", 0, false, 0.0, 0.0, false),
            (12, "empty", "Interface\\Icons\\INV_Misc_QuestionMark", 0, false, 0.0, 0.0, false),
        ];

        let changed = sync_game_state_to_lua_action_bars(&engine, &slots).unwrap();
        assert!(changed);

        // 3. Assertions sur les APIs WoW Action*
        assert!(engine.eval::<bool>("return HasAction(1)").unwrap());
        assert!(engine.eval::<bool>("return HasAction(5)").unwrap());
        assert!(!engine.eval::<bool>("return HasAction(6)").unwrap());

        let (act_type, id, _): (Option<String>, Option<u32>, Option<String>) = engine.eval("return GetActionInfo(1)").unwrap();
        assert_eq!(act_type, Some("spell".into()));
        assert_eq!(id, Some(133));

        let tex: String = engine.eval("return GetActionTexture(1)").unwrap();
        assert_eq!(tex, "Interface\\Icons\\Spell_Fire_FlameBolt");

        let (cd_start, cd_dur, cd_enable): (f32, f32, u32) = engine.eval("return GetActionCooldown(1)").unwrap();
        assert_eq!(cd_start, 0.0);
        assert_eq!(cd_dur, 0.0);
        assert_eq!(cd_enable, 1);

        let (is_usable, not_mana): (bool, bool) = engine.eval("return IsUsableAction(1)").unwrap();
        assert!(is_usable);
        assert!(!not_mana);

        // 4. Test de mise sous cooldown (ex: Boule de feu en cooldown pendant 6s)
        let slots_cd = vec![
            (1, "spell", "Interface\\Icons\\Spell_Fire_FlameBolt", 133, false, 50.0, 6.0, true),
        ];
        sync_game_state_to_lua_action_bars(&engine, &slots_cd).unwrap();

        let (cd_start2, cd_dur2, _): (f32, f32, u32) = engine.eval("return GetActionCooldown(1)").unwrap();
        assert_eq!(cd_start2, 50.0);
        assert_eq!(cd_dur2, 6.0);

        let (is_usable2, _): (bool, bool) = engine.eval("return IsUsableAction(1)").unwrap();
        assert!(!is_usable2);

        // 5. Test d'exécution d'action (UseAction -> pending_actions)
        assert_eq!(engine.state.read().pending_actions.len(), 0);
        engine.lua.load("UseAction(2)").exec().unwrap();
        assert_eq!(engine.state.read().pending_actions, vec![2]);
        engine.state.write().pending_actions.clear();

        // 6. Test de clic direct sur le bouton FrameXML ActionButton3
        engine.lua.load("ActionButton3:Click()").exec().unwrap();
        assert_eq!(engine.state.read().pending_actions, vec![3]);
        engine.state.write().pending_actions.clear();

        // 7. Test de glisser-déposer d'action (PickupAction / PlaceAction / GetCursorInfo / CursorHasItem)
        assert!(!engine.eval::<bool>("return CursorHasItem()").unwrap());
        engine.lua.load("PickupAction(1)").exec().unwrap();
        assert!(engine.eval::<bool>("return CursorHasItem()").unwrap());

        let (cur_type, cur_id, cur_subtype): (Option<String>, Option<u32>, Option<String>) = engine.eval("return GetCursorInfo()").unwrap();
        assert_eq!(cur_type, Some("action".into()));
        assert_eq!(cur_id, Some(133));
        assert_eq!(cur_subtype, Some("spell".into()));

        // Slot 1 est maintenant vide
        assert!(!engine.eval::<bool>("return HasAction(1)").unwrap());

        // Déposer sur le slot 6
        engine.lua.load("PlaceAction(6)").exec().unwrap();
        assert!(!engine.eval::<bool>("return CursorHasItem()").unwrap());
        assert!(engine.eval::<bool>("return HasAction(6)").unwrap());

        let (new_type, new_id, _): (Option<String>, Option<u32>, Option<String>) = engine.eval("return GetActionInfo(6)").unwrap();
        assert_eq!(new_type, Some("spell".into()));
        assert_eq!(new_id, Some(133));

        // TSK-705 : Les deux opérations (PickupAction(1) puis PlaceAction(6)) sont enregistrées
        assert_eq!(engine.state.read().pending_action_placements.len(), 2);
    }

    /// TSK-705 : Vérification de la prise en compte des actions posées depuis Lua (PlaceAction)
    /// vers Spellbook et répercussion dans le GuiState
    #[test]
    fn test_tsk705_place_action_syncs_to_spellbook() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().unwrap();
        let profile = "wotlk-stock";
        register_wow_file_loader(&engine.lua, profile).unwrap();
        init_hud_lua(&engine, profile).unwrap();

        let mut spellbook = crate::spell_ui::Spellbook::default();
        assert_eq!(spellbook.bars[0].slots[4], None); // slot 5 vide

        // Simuler le dépôt d'un sort dans le curseur puis PlaceAction(5)
        {
            let mut s = engine.state.write();
            s.cursor_action = Some(quest3d_lua::ActionSlotData {
                slot: 0,
                action_type: "spell".into(),
                id: 1126,
                name: "Mark of the Wild".into(),
                texture: "Interface\\Icons\\Spell_Nature_Regeneration".into(),
                is_usable: true,
                ..Default::default()
            });
        }
        engine.lua.load("PlaceAction(5)").exec().unwrap();

        // Vérifier que pending_action_placements contient le slot 5
        let placements = {
            let mut st = engine.state.write();
            std::mem::take(&mut st.pending_action_placements)
        };
        assert_eq!(placements.len(), 1);
        let (slot, opt_data) = &placements[0];
        assert_eq!(*slot, 5);
        let idx = (*slot - 1) as usize;
        spellbook.bars[0].slots[idx] = opt_data.as_ref().map(|d| crate::spell_ui::ActionSlot::Spell(d.id));

        assert_eq!(spellbook.bars[0].slots[4], Some(crate::spell_ui::ActionSlot::Spell(1126)));
    }

    /// TSK-536 : Qualification des scénarios de sacs en conditions réelles (split, annulation, transferts inter-sacs, autorité serveur)
    #[test]
    fn test_tsk536_bag_scenarios_cancellation_split_and_server_authority() {
        let engine = LuaEngine::new().expect("LuaEngine creation");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("Loader registration");
        init_container_frame_lua(&engine, "wotlk-stock").expect("Container init");

        let mut config = BagsUiConfig::default();
        let mut stats = PlayerStats::default();
        stats.backpack_items[0] = Some(0x1001); // Wool Cloth stack de 20
        stats.bag_items[0] = Some(0x2001);     // Sac 1 (8 slots)
        stats.bag_items[1] = Some(0x2002);     // Sac 2 (20 slots)

        let mut name_cache = crate::net_entities::NameCache::default();
        name_cache.container_num_slots.insert(0x2001, 8);
        name_cache.container_slots.insert(0x2001, vec![None; 8]);
        name_cache.container_num_slots.insert(0x2002, 20);
        name_cache.container_slots.insert(0x2002, vec![None; 20]);

        let mut item_cache = HashMap::new();
        item_cache.insert(0x1001, (2592, "Interface\\Icons\\INV_Fabric_Wool_01".into(), 20, false));

        // 1. Initialisation et synchronisation initiale
        sync_game_state_to_lua_bags(&engine, &stats, &mut config, &item_cache, &name_cache).unwrap();

        assert_eq!(engine.eval::<u32>("return GetContainerNumSlots(0)").unwrap(), 16);
        assert_eq!(engine.eval::<u32>("return GetContainerNumSlots(1)").unwrap(), 8);
        assert_eq!(engine.eval::<u32>("return GetContainerNumSlots(2)").unwrap(), 20);

        let (_, count, _): (Option<String>, Option<u32>, Option<bool>) = engine.eval("local icon, count, locked = GetContainerItemInfo(0, 1); return icon, count, locked").unwrap();
        assert_eq!(count, Some(20));

        // 2. Scénario Split de 7 : sac 0 slot 1 vers sac 1 slot 3
        engine.lua.load("SplitContainerItem(0, 1, 7)").exec().unwrap();
        assert!(engine.eval::<bool>("return CursorHasItem()").unwrap());

        engine.lua.load("PickupContainerItem(1, 3)").exec().unwrap();
        assert!(!engine.eval::<bool>("return CursorHasItem()").unwrap());

        let splits = std::mem::take(&mut engine.state.write().pending_item_splits);
        assert_eq!(splits, vec![(0, 1, 1, 3, 7)]);
        assert_eq!(lua_bag_slot_to_network(0, 1), Some((255, 23)));
        assert_eq!(lua_bag_slot_to_network(1, 3), Some((19, 2)));

        // 3. Scénario Annulation de Split : reposer sur le slot d'origine
        engine.lua.load("SplitContainerItem(0, 1, 5)").exec().unwrap();
        assert!(engine.eval::<bool>("return CursorHasItem()").unwrap());
        engine.lua.load("PickupContainerItem(0, 1)").exec().unwrap();
        assert!(!engine.eval::<bool>("return CursorHasItem()").unwrap());
        assert_eq!(engine.state.read().pending_item_splits.len(), 0, "L'annulation ne doit générer aucun paquet réseau");

        // 4. Scénario Transfert / Swap : sac 0 slot 1 vers sac 2 slot 20 (slot limite 20)
        engine.lua.load("PickupContainerItem(0, 1)").exec().unwrap();
        assert!(engine.eval::<bool>("return CursorHasItem()").unwrap());
        engine.lua.load("PickupContainerItem(2, 20)").exec().unwrap();
        assert!(!engine.eval::<bool>("return CursorHasItem()").unwrap());

        let moves = std::mem::take(&mut engine.state.write().pending_item_moves);
        assert_eq!(moves, vec![(0, 1, 2, 20)]);
        assert_eq!(lua_bag_slot_to_network(0, 1), Some((255, 23)));
        assert_eq!(lua_bag_slot_to_network(2, 20), Some((20, 19)));

        // 5. Scénario Autorité Serveur : confirmation du split par le serveur (delta partiel)
        // Le serveur réduit le stack d'origine à 13 et place 7 dans le sac 1 slot 3 (GUID 0x1002)
        item_cache.insert(0x1001, (2592, "Interface\\Icons\\INV_Fabric_Wool_01".into(), 13, false));
        item_cache.insert(0x1002, (2592, "Interface\\Icons\\INV_Fabric_Wool_01".into(), 7, false));
        name_cache.container_slots.get_mut(&0x2001).unwrap()[2] = Some(0x1002);

        let changed_srv = sync_game_state_to_lua_bags(&engine, &stats, &mut config, &item_cache, &name_cache).unwrap();
        assert!(changed_srv);

        let (_, count_src, _): (Option<String>, Option<u32>, Option<bool>) = engine.eval("local icon, count, locked = GetContainerItemInfo(0, 1); return icon, count, locked").unwrap();
        assert_eq!(count_src, Some(13));

        let (_, count_dst, _): (Option<String>, Option<u32>, Option<bool>) = engine.eval("local icon, count, locked = GetContainerItemInfo(1, 3); return icon, count, locked").unwrap();
        assert_eq!(count_dst, Some(7));
    }
    /// TSK-595 : un cadre cree a l'execution depuis un gabarit doit voir partir
    /// l'`OnLoad` de ce gabarit, comme dans le client.
    ///
    /// Les boutons de categorie du panneau video naissent dans
    /// `OptionsList_OnLoad`, par `CreateFrame(..., "OptionsListButtonTemplate")`.
    /// Leur `OnLoad` pose `self.text`, dont depend `OptionsList_DisplayButton`.
    /// Sans le declenchement, le script etait bien enregistre et la
    /// `FontString` bien creee, mais `button.text` restait nil : la liste des
    /// categories s'affichait sans libelles.
    #[test]
    fn le_onload_d_un_gabarit_part_a_la_creation_a_l_execution() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("LuaEngine");
        init_video_options_lua(&engine, "wotlk-stock").expect("init VideoOptions");

        let rapport = engine
            .lua
            .load(
                r#"
                local b = VideoOptionsFrameCategoryFrameButton1
                if not b then return "bouton absent" end
                if b.text == nil then return "text nil" end
                if b.text ~= _G["VideoOptionsFrameCategoryFrameButton1Text"] then
                    return "text ne designe pas la FontString globale"
                end
                return "ok"
            "#,
            )
            .eval::<String>()
            .expect("sonde");
        assert_eq!(rapport, "ok");
    }
}

#[cfg(test)]
mod tsk595_menu_deroulant {
    use super::*;

    /// TSK-595 -- au-dela de huit entrees, `UIDropDownMenu_AddButton` demande
    /// l'agrandissement de la liste en reposant `createframes = true`. Tant que
    /// `SetAttribute` taisait les valeurs inchangees, le neuvieme bouton
    /// n'existait pas et le menu de resolution s'arretait sur un `button` nil.
    #[test]
    fn un_menu_deroulant_agrandit_sa_liste_au_dela_de_huit_boutons() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_video_options_lua(&engine, "wotlk-stock").expect("pack options graphiques");
        let rapport = engine
            .lua
            .load(
                r#"
            for i = 1, 12 do
                local ok, err = pcall(UIDropDownMenu_AddButton, { text = "x" .. i }, 1)
                if not ok then return "echec au bouton " .. i .. " : " .. tostring(err) end
            end
            if DropDownList1Button9 == nil then return "DropDownList1Button9 absent" end
            return "ok"
        "#,
            )
            .eval::<String>()
            .expect("sonde menu deroulant");
        assert_eq!(rapport, "ok");
    }

    /// TSK-595/TSK-696 -- un bouton cree a l'execution avec
    /// `UIDropDownMenuButtonTemplate` recoit les regions du gabarit, comme
    /// ceux du XML compile : libelle, coche, texte lisible.
    #[test]
    fn un_bouton_de_menu_cree_a_l_execution_a_les_regions_du_gabarit() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_video_options_lua(&engine, "wotlk-stock").expect("pack options graphiques");
        let rapport = engine
            .lua
            .load(
                r#"
            UIDropDownMenu_Initialize(DropDownList1, function() end)
            DropDownList1.numButtons = 0
            for i = 1, 12 do UIDropDownMenu_AddButton({ text = "x" .. i }, 1) end
            local t = {}
            for _, n in ipairs({ "DropDownList1Button1", "DropDownList1Button12" }) do
                local b = _G[n]
                t[#t + 1] = n .. " texte=" .. tostring(_G[n .. "NormalText"] ~= nil)
                    .. " coche=" .. tostring(_G[n .. "Check"] ~= nil)
                    .. " GetText=" .. tostring(b and b:GetText())
            end
            return table.concat(t, " | ")
        "#,
            )
            .eval::<String>()
            .expect("sonde menu deroulant");
        assert_eq!(
            rapport,
            "DropDownList1Button1 texte=true coche=true GetText=x1 | DropDownList1Button12 texte=true coche=true GetText=x12"
        );
    }

}

#[cfg(test)]
mod tsk692_mise_a_jour_en_place {
    use super::*;

    /// TSK-692 : une plaque deplacee se met a jour dans l'arene sans fusion
    /// complete ; une structure changee est refusee (fusion normale).
    #[test]
    fn une_plaque_se_deplace_sans_refaire_l_arene() {
        let engine = LuaEngine::new().unwrap();
        engine
            .execute(
                r#"
            P = CreateFrame("Frame", "PlaqueTest", UIParent)
            P:SetSize(128, 32)
            P:SetPoint("BOTTOM", nil, "BOTTOMLEFT", 100, 50)
            local b = CreateFrame("StatusBar", "PlaqueTestBarre", P)
            b:SetSize(105, 9) b:SetPoint("TOPLEFT", P, "TOPLEFT", 4, -16)
        "#,
            )
            .unwrap();
        let ecran = Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 };
        let mut gui = GuiState::default();
        gui.arena.push(WidgetNode::new("Autre", Some(WidgetKind::Frame)));
        merge_lua_sub_arena_into_gui_state(&mut gui, build_widget_arena_from_lua(&engine.lua, &["PlaqueTest"]), &["PlaqueTest"], ecran);
        let idx = gui.arena.by_name["PlaqueTestBarre"];
        let avant = gui.rects[&idx];
        let taille = gui.arena.nodes.len();

        engine.execute(r#"P:ClearAllPoints() P:SetPoint("BOTTOM", nil, "BOTTOMLEFT", 300, 80)"#).unwrap();
        let sous = build_widget_arena_from_lua(&engine.lua, &["PlaqueTest"]);
        assert!(mettre_a_jour_en_place(&mut gui, &sous, &["PlaqueTest"]));
        assert_eq!(gui.arena.nodes.len(), taille);
        assert_eq!(gui.arena.by_name["PlaqueTestBarre"], idx, "indices conserves");
        let apres = gui.rects[&idx];
        assert_eq!((apres.x - avant.x, apres.y - avant.y), (200.0, 30.0));

        engine.execute(r#"CreateFrame("Frame", "PlaqueTestNouveau", P)"#).unwrap();
        let sous = build_widget_arena_from_lua(&engine.lua, &["PlaqueTest"]);
        assert!(!mettre_a_jour_en_place(&mut gui, &sous, &["PlaqueTest"]), "structure changee");
    }
}

#[cfg(test)]
mod tsk701_fusion_additive {
    use super::*;

    /// Un cadre sans texture et sans couleur, a demi transparent, ne recoit
    /// pas de couleur (il serait dessine en aplat blanc) ; ses textures, si.
    #[test]
    fn un_cadre_transparent_sans_texture_n_a_pas_d_aplat() {
        let engine = LuaEngine::new().unwrap();
        engine
            .execute(
                r#"
            local b = CreateFrame("Button", "OngletFantome", UIParent)
            b:SetSize(80, 30) b:SetAlpha(0.4)
            local t = b:CreateTexture("OngletFantomeFond", "BACKGROUND") t:SetTexture("Interface\\ChatFrame\\ChatFrameTab-BGMid")
        "#,
            )
            .unwrap();
        let arene = build_widget_arena_from_lua(&engine.lua, &["OngletFantome"]);
        assert_eq!(arene.nodes[arene.by_name["OngletFantome"]].color, None);
        assert_eq!(arene.nodes[arene.by_name["OngletFantomeFond"]].color, Some((1.0, 1.0, 1.0, 0.4)));
    }

    /// TSK-1291 : une texture videe puis teintee (bordure de backdrop 4.4 sans fichier de bord) ne dessine rien ;
    /// un aplat (`SetTexture(r, g, b)`) garde sa couleur.
    #[test]
    fn une_texture_videe_et_teintee_ne_dessine_rien() {
        let engine = LuaEngine::new().unwrap();
        engine
            .execute(
                r#"
            local f = CreateFrame("Frame", "CadreVide", UIParent)
            local v = f:CreateTexture("CadreVideBord", "BORDER") v:SetTexture(nil) v:SetVertexColor(1, 1, 1, 1)
            local a = f:CreateTexture("CadreVideAplat", "BACKGROUND") a:SetTexture(0, 0, 0, 0.5)
        "#,
            )
            .unwrap();
        let arene = build_widget_arena_from_lua(&engine.lua, &["CadreVide"]);
        assert_eq!(arene.nodes[arene.by_name["CadreVideBord"]].color, None);
        assert_eq!(arene.nodes[arene.by_name["CadreVideAplat"]].color, Some((0.0, 0.0, 0.0, 0.5)));
    }

    /// TSK-701 : `SetBlendMode("ADD")` atteint l'arene ; le melange alpha
    /// n'y laisse rien.
    #[test]
    fn le_mode_de_fusion_est_exporte() {
        let engine = LuaEngine::new().unwrap();
        engine
            .execute(
                r#"
            local f = CreateFrame("Frame", "CadreFusion", UIParent)
            local a = f:CreateTexture("CadreFusionLueur", "OVERLAY") a:SetBlendMode("ADD")
            local b = f:CreateTexture("CadreFusionFond", "BACKGROUND") b:SetBlendMode("BLEND")
        "#,
            )
            .unwrap();
        let arene = build_widget_arena_from_lua(&engine.lua, &["CadreFusion"]);
        assert_eq!(arene.nodes[arene.by_name["CadreFusionLueur"]].blend_mode.as_deref(), Some("ADD"));
        assert_eq!(arene.nodes[arene.by_name["CadreFusionFond"]].blend_mode, None);
    }
}

#[cfg(test)]
mod tsk682_menu_des_touches {
    use super::*;

    /// TSK-682 : le menu des touches du client s'ouvre et atteint l'arene.
    #[test]
    fn le_menu_des_touches_s_ouvre_dans_l_arene() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        // Comme en jeu : `UIPanelWindows` vient de la famille des auras,
        // `StaticPopupDialogs` de celle des boites de confirmation.
        init_ui_family(&engine, UiFamily::Buffs, "wotlk-stock").expect("famille des auras");
        init_ui_family(&engine, UiFamily::Popups, "wotlk-stock").expect("boites de confirmation");
        init_ui_family(&engine, UiFamily::GameMenu, "wotlk-stock").expect("famille menu de jeu");
        let diag = engine
            .lua
            .load(
                r#"
            KeyBindingFrame.mode = 1
            KeyBindingFrame:Show()
            return tostring(KeyBindingFrame:IsShown()) .. " ei=" .. tostring(rawget(KeyBindingFrame, "__etatInteraction"))
                .. " en=" .. tostring(rawget(KeyBindingFrame, "enabled"))
        "#,
            )
            .eval::<String>()
            .unwrap();
        let arene = build_widget_arena_from_lua(&engine.lua, &UiFamily::GameMenu.root_frames());
        let idx = arene.by_name["KeyBindingFrame"];
        assert!(arene.nodes[idx].visible, "{diag}");
    }

    /// TSK-682 : comme en jeu (Echap puis Raccourcis), le menu des touches remplace le menu de jeu ;
    /// la molette et la fleche du bas font defiler la liste jusqu'a la derniere commande, et une
    /// touche se reassigne sur une ligne du bas.
    #[test]
    fn le_menu_des_touches_remplace_le_menu_de_jeu_et_defile_jusqu_en_bas() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        // L'ordre du jeu : `Chat` rejoue `UIParent.lua` apres le menu de jeu.
        use UiFamily::*;
        for f in [Bags, PlayerFrame, TargetFrame, CastingBar, ActionBars, VideoOptions, Character, Talents, Social, Buffs, Popups, GameMenu, Chat] {
            init_ui_family(&engine, f, "wotlk-stock").expect("famille");
        }
        crate::keybindings::preparer_les_commandes(&engine.lua, "wotlk-stock").expect("Bindings.xml");
        engine.state.write().touches = crate::keybindings::touches_de_commande(&crate::keybindings::KeyBindings::default(), true);
        let ouverture: String = engine
            .lua
            .load(r#"
            ToggleGameMenu()
            local avant = GameMenuFrame:IsShown()
            GameMenuButtonKeybindings:Click()
            return tostring(avant) .. " " .. tostring(GameMenuFrame:IsShown()) .. " " .. tostring(KeyBindingFrame:IsShown())
        "#)
            .eval()
            .expect("ouverture");
        assert_eq!(ouverture, "true false true", "menu avant, menu apres, touches");

        let mut gui = GuiState::default();
        let ecran = Rect { x: 0.0, y: 0.0, w: 1920.0, h: 1080.0 };
        let racines = GameMenu.root_frames();
        merge_lua_sub_arena_into_gui_state(&mut gui, build_widget_arena_from_lua(&engine.lua, &racines), &racines, ecran);
        assert!(mettre_a_jour_les_plages_de_defilement(&engine.lua, &gui, &racines), "plage du menu des touches");
        let (molette, fleche, bas, total, derniere, attendue): (i64, i64, i64, i64, String, String) = engine
            .lua
            .load(r#"
            local sf, sb = KeyBindingFrameScrollFrame, KeyBindingFrameScrollFrameScrollBar
            sf:GetScript("OnMouseWheel")(sf, -1)
            local molette = FauxScrollFrame_GetOffset(sf)
            KeyBindingFrameScrollFrameScrollBarScrollDownButton:Click()
            local fleche = FauxScrollFrame_GetOffset(sf)
            sb:SetValue(select(2, sb:GetMinMaxValues()))
            return molette, fleche, FauxScrollFrame_GetOffset(sf), GetNumBindings(),
                KeyBindingFrameBinding17Description:GetText(), GetBindingText(GetBinding(GetNumBindings()), "BINDING_NAME_")
        "#)
            .eval()
            .expect("defilement");
        assert!(molette > 0 && fleche > molette, "molette {molette}, fleche {fleche}");
        assert_eq!(bas, total - 17, "derniere page");
        assert_eq!(derniere, attendue, "la derniere commande est visible");

        let lien: String = engine
            .lua
            .load(r#"
            KeyBindingFrameBinding17Key1Button:Click()
            KeyBindingFrame_OnKeyDown(KeyBindingFrame, "F8")
            KeyBindingFrameOkayButton:Click()
            return GetBindingAction("F8") .. " " .. tostring(KeyBindingFrame:IsShown())
        "#)
            .eval()
            .expect("reassignation");
        let commande: String = engine.lua.load("return (GetBinding(GetNumBindings()))").eval().unwrap();
        assert_eq!(lien, format!("{commande} false"));
        assert!(engine.state.read().touches_a_sauver.is_some(), "Okay enregistre les touches");
    }
}

#[cfg(test)]
mod options_interface {
    use super::*;

    /// Retours du 26/09 : panneau Interface sans libelles et « Controls » en
    /// double. Les cases recoivent leur libelle, chaque categorie n'est
    /// inscrite qu'une fois.
    #[test]
    fn le_panneau_interface_a_ses_libelles_et_une_seule_categorie_controls() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_ui_family(&engine, UiFamily::GameMenu, "wotlk-stock").expect("famille menu de jeu");
        let rapport = engine
            .lua
            .load(
                r#"
            local libelle = InterfaceOptionsControlsPanelStickyTargetingText:GetText()
            InterfaceOptionsFrame:Show()
            InterfaceCategoryList_Update()
            local controls = 0
            for i = 1, 30 do
                local b = _G["InterfaceOptionsFrameCategoriesButton" .. i]
                if b and b.element and b.element.name == CONTROLS_LABEL then controls = controls + 1 end
            end
            return tostring(libelle) .. " | controls=" .. controls
                .. " | " .. GetModifiedClick("AUTOLOOTTOGGLE")
        "#,
            )
            .eval::<String>()
            .expect("sonde du panneau Interface");
        assert_eq!(rapport, "Sticky Targeting | controls=1 | SHIFT");
    }
}

#[cfg(test)]
mod tsk595_strate {
    use super::*;

    /// TSK-595 -- un enfant qui ne pose pas sa strate prend celle de son parent.
    /// Sans cet heritage, les enfants d'un panneau `HIGH` restaient `MEDIUM` et
    /// le panneau lui-meme remportait le hit-test : aucun de ses controles
    /// n'etait cliquable.
    #[test]
    fn un_enfant_herite_de_la_strate_de_son_parent() {
        let engine = LuaEngine::new().expect("moteur Lua");
        engine
            .execute(
                r#"
                PanneauHaut = CreateFrame("Frame", "PanneauHaut", UIParent)
                PanneauHaut:SetFrameStrata("HIGH")
                PanneauHaut:SetWidth(100) PanneauHaut:SetHeight(100)
                BoutonDedans = CreateFrame("Button", "BoutonDedans", PanneauHaut)
                BoutonDedans:SetWidth(10) BoutonDedans:SetHeight(10)
            "#,
            )
            .expect("cadres de test");

        let arene = build_widget_arena_from_lua(&engine.lua, &["PanneauHaut"]);
        let idx = arene.by_name["BoutonDedans"];
        assert_eq!(arene.nodes[idx].strata, FrameStrata::High);
    }
}

#[cfg(test)]
mod tsk583_portrait_joueur {
    use super::*;

    /// TSK-583 -- le pack PlayerFrame doit venir de `PlayerFrame.xml.lua`, pas
    /// d'un extrait manuscrit. Ces quatre regions n'existent que dans le vrai
    /// FrameXML : le cadre d'art, la texture d'etat, le menu contextuel et
    /// l'icone de repos. L'extrait a la main n'en creait aucune.
    #[test]
    fn le_pack_joueur_cree_les_regions_du_vrai_framexml() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("chargeur de fichiers");
        init_player_frame_lua(&engine, "wotlk-stock").expect("pack PlayerFrame");

        let manquantes = engine
            .lua
            .load(
                r#"
            local absentes = {}
            for _, nom in ipairs({
                "PlayerFrameTexture", "PlayerStatusTexture",
                "PlayerFrameDropDown", "PlayerRestIcon",
            }) do
                if _G[nom] == nil then absentes[#absentes + 1] = nom end
            end
            return table.concat(absentes, ", ")
        "#,
            )
            .eval::<String>()
            .expect("sonde des regions");
        assert_eq!(manquantes, "", "regions du vrai FrameXML absentes : {manquantes}");
    }

    /// TSK-583 -- `UnitFrame_Initialize` range le `FontString` du nom de
    /// l'unite dans `self.name`. Tant que l'identite du cadre vivait dans ce
    /// meme champ, `PlayerFrame` perdait son nom en cours d'`OnLoad` et
    /// disparaissait de l'arene : la famille se montait vide.
    #[test]
    fn le_cadre_garde_son_nom_apres_l_initialisation_de_l_unite() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("chargeur de fichiers");
        init_player_frame_lua(&engine, "wotlk-stock").expect("pack PlayerFrame");

        let nom: String = engine
            .lua
            .load("return tostring(PlayerFrame:GetName())")
            .eval()
            .expect("sonde du nom");
        assert_eq!(nom, "PlayerFrame");

        let arene = build_widget_arena_from_lua(&engine.lua, &["PlayerFrame"]);
        assert!(
            arene.by_name.contains_key("PlayerFrame"),
            "PlayerFrame absent de l'arene : {:?}",
            arene.nodes.iter().map(|n| &n.name).take(5).collect::<Vec<_>>()
        );
    }
}


#[cfg(test)]
mod tsk585_barre_incantation {
    use super::*;

    /// TSK-585 -- le pack CastingBarFrame doit venir de
    /// `CastingBarFrame.xml.lua`. `CastingBarFrameBorderShield`, le bouclier des
    /// incantations ininterruptibles, n'existe que dans le vrai FrameXML :
    /// l'extrait manuscrit ne creait ni lui, ni le fond sombre de la barre.
    #[test]
    fn le_pack_incantation_cree_les_regions_du_vrai_framexml() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("chargeur de fichiers");
        init_casting_bar_frame_lua(&engine, "wotlk-stock").expect("pack CastingBar");

        let manquantes = engine
            .lua
            .load(
                r#"
            local absentes = {}
            for _, nom in ipairs({
                "CastingBarFrame", "CastingBarFrameBorder",
                "CastingBarFrameBorderShield", "CastingBarFrameIcon",
                "CastingBarFrameSpark", "CastingBarFrameFlash",
                "CastingBarFrameText",
            }) do
                if _G[nom] == nil then absentes[#absentes + 1] = nom end
            end
            return table.concat(absentes, ", ")
        "#,
            )
            .eval::<String>()
            .expect("sonde des regions");
        assert_eq!(manquantes, "", "regions du vrai FrameXML absentes : {manquantes}");
    }

    /// TSK-585 -- un canalise descend au lieu de monter, et le vrai FrameXML le
    /// colore en vert. L'extrait manuscrit faisait de meme avec ses widgets ;
    /// ici c'est `CastingBarFrame.lua` qui decide.
    #[test]
    fn un_canalise_part_du_haut_et_descend() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let mut engine = LuaEngine::new().expect("moteur Lua");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("chargeur de fichiers");
        init_casting_bar_frame_lua(&engine, "wotlk-stock").expect("pack CastingBar");

        let canalise = quest3d_lua::CastingInfo {
            name: "Blizzard".into(),
            name_subtext: "Rang 9".into(),
            text: "Blizzard".into(),
            texture: "Interface\\Icons\\Spell_Frost_IceStorm".into(),
            start_time: 0.0,
            end_time: 8000.0,
            is_trade_skill: false,
            cast_id: 10,
            not_interruptible: false,
        };
        sync_game_state_to_lua_casting_bar(&engine, None, Some(&canalise)).expect("canalisation");

        assert!(engine.eval::<bool>("return CastingBarFrame:IsShown()").unwrap());
        let depart: f32 = engine.eval("return CastingBarFrame:GetValue()").unwrap();
        engine.update(1.0).unwrap();
        let apres: f32 = engine.eval("return CastingBarFrame:GetValue()").unwrap();
        assert!(
            apres < depart,
            "un canalise doit decroitre : depart={depart}, apres une seconde={apres}"
        );
    }
}

#[cfg(test)]
mod tsk584_cadre_de_cible {
    use super::*;

    /// TSK-584 -- le pack TargetFrame doit venir de `TargetFrame.xml.lua`, pas
    /// d'un extrait manuscrit. Ces regions n'existent que dans le vrai
    /// FrameXML : l'habillage, la texture de saignement, le menu contextuel,
    /// le cadre de la cible de la cible (`TargetFrameToT`) et la barre
    /// d'incantation.
    #[test]
    fn le_pack_cible_cree_les_regions_du_vrai_framexml() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("chargeur de fichiers");
        init_target_frame_lua(&engine, "wotlk-stock").expect("pack TargetFrame");

        let manquantes = engine
            .lua
            .load(
                r#"
            local absentes = {}
            for _, nom in ipairs({
                "TargetFrame", "TargetFrameTextureFrameTexture",
                "TargetFrameHealthBar", "TargetFrameManaBar",
                "TargetFrameDropDown", "TargetFrameToT",
                "TargetFrameSpellBar",
            }) do
                if _G[nom] == nil then absentes[#absentes + 1] = nom end
            end
            return table.concat(absentes, ", ")
        "#,
            )
            .eval::<String>()
            .expect("sonde des regions");
        assert_eq!(manquantes, "", "regions du vrai FrameXML absentes : {manquantes}");
    }

    /// TSK-584 -- le vrai `TargetFrame` se montre quand une cible existe et se
    /// cache quand elle est perdue, et son nom, son niveau et sa barre de vie
    /// suivent l'etat. L'extrait manuscrit faisait la meme chose avec ses
    /// propres widgets ; ici c'est le FrameXML qui s'en charge.
    #[test]
    fn le_cadre_de_cible_suit_l_acquisition_et_la_perte() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("chargeur de fichiers");
        init_target_frame_lua(&engine, "wotlk-stock").expect("pack TargetFrame");

        let visible = |e: &LuaEngine| -> bool {
            e.lua.load("return TargetFrame:IsShown()").eval().expect("sonde de visibilite")
        };
        assert!(!visible(&engine), "sans cible, le cadre doit rester cache");

        let cible = quest3d_lua::UnitData {
            guid: 0xF130000000000001,
            name: "Sanglier".into(),
            level: 5,
            health: 40,
            max_health: 60,
            exists: true,
            ..Default::default()
        };
        sync_game_state_to_lua_target_frame(&engine, Some(cible.guid), Some(&cible))
            .expect("acquisition de cible");

        assert!(visible(&engine), "avec une cible, le cadre doit se montrer");
        let (nom, niveau, vie): (String, String, f32) = engine
            .lua
            .load(
                "return TargetFrameTextureFrameName:GetText(), \
                 TargetFrameTextureFrameLevelText:GetText(), \
                 TargetFrameHealthBar:GetValue()",
            )
            .eval()
            .expect("sonde du cadre");
        assert_eq!(nom, "Sanglier");
        assert_eq!(niveau, "5");
        assert_eq!(vie, 40.0);

        sync_game_state_to_lua_target_frame(&engine, None, None).expect("perte de cible");
        assert!(!visible(&engine), "cible perdue, le cadre doit se cacher");
    }
}


#[cfg(test)]
mod tsk586_barres_action {
    use super::*;

    /// TSK-615 -- un decor ne doit pas voler le clic des boutons qu'il couvre.
    ///
    /// `MainMenuBarOverlayFrame` vient de `MainMenuBar.xml` : cadre vide de
    /// 1024x53, sans script de souris, mais en strate `Dialog`, donc au-dessus
    /// de tout le contenu de la barre. Le test de survol retenait n'importe quel
    /// cadre visible : il captait donc chaque clic destine aux douze boutons
    /// d'action, aux sacs et au micro-menu. Les clics arrivaient bien -- c'est
    /// leur destinataire qui etait faux.
    ///
    /// La recette ne pouvait pas le voir : `click_widget` appelle l'`OnClick` du
    /// widget nomme sans traverser le test de survol (cf. TSK-565).
    #[test]
    fn un_decor_ne_capte_pas_le_clic_de_la_barre() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("chargeur");
        init_action_bars_lua(&engine, "wotlk-stock").expect("pack ActionBars");
        let roots = UiFamily::ActionBars.root_frames();
        let arena = build_widget_arena_from_lua(&engine.lua, &roots);
        let ecran = quest3d_gui::ui_scale::ecran_virtuel(1280.0, 720.0);
        let rects = quest3d_gui::layout::solve_layout(&arena, ecran);
        let etat = quest3d_gui::GuiState {
            screen: ecran,
            arena,
            rects,
            ..Default::default()
        };

        let idx_bouton = etat
            .arena
            .nodes
            .iter()
            .position(|n| n.name == "ActionButton1")
            .expect("ActionButton1 absent de l'arene");
        let r = etat.rects.get(&idx_bouton).copied().expect("rectangle d'ActionButton1");
        let centre = bevy::prelude::Vec2::new(r.x + r.w / 2.0, r.y + r.h / 2.0);

        let retenu = quest3d_gui::input::topmost_widget_at(&etat, centre)
            .and_then(|i| etat.arena.nodes.get(i))
            .map(|n| n.name.clone());
        assert_ne!(
            retenu.as_deref(),
            Some("MainMenuBarOverlayFrame"),
            "le decor de la barre capte le clic au lieu du bouton qu'il couvre"
        );
    }

    /// TSK-586 -- l'habillage de la barre principale doit venir de
    /// `MainMenuBar.xml`. L'extrait manuscrit posait ses quatre pans sur des
    /// ancres inventees (`BOTTOMLEFT` a 0/256/512/768) ; le vrai XML les centre
    /// sur l'ecran (`BOTTOM` a -384/-128/128/384), ce qui est la seule maniere
    /// de rester aligne quelle que soit la largeur de fenetre.
    #[test]
    fn l_habillage_de_la_barre_vient_du_xml() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("chargeur de fichiers");
        init_action_bars_lua(&engine, "wotlk-stock").expect("pack ActionBars");

        let manquantes: String = engine
            .lua
            .load(
                r#"
            local absentes = {}
            for _, nom in ipairs({
                "MainMenuBar", "MainMenuBarArtFrame",
                "MainMenuBarTexture0", "MainMenuBarTexture1",
                "MainMenuBarTexture2", "MainMenuBarTexture3",
                "MainMenuBarLeftEndCap", "MainMenuBarRightEndCap",
                "MainMenuBarPageNumber", "MainMenuExpBar",
            }) do
                if _G[nom] == nil then absentes[#absentes + 1] = nom end
            end
            return table.concat(absentes, ", ")
        "#,
            )
            .eval()
            .expect("inventaire de l'habillage");
        assert_eq!(
            manquantes, "",
            "regions absentes : le pack ne vient pas de MainMenuBar.xml"
        );
    }

    /// TSK-586 -- le clic d'un bouton d'action passe par le gabarit securise du
    /// client, pas par un `OnClick` maison. La preuve tient a un attribut :
    /// `ActionButton_OnLoad` pose `type = "action"`, que
    /// `SecureActionButton_OnClick` relit pour choisir son gestionnaire.
    ///
    /// Cet attribut manquait sur les douze boutons : l'`OnLoad` s'interrompait
    /// des sa premiere ligne, parce que `SetAttribute` rejoue
    /// `ActionButton_Update`, qui grise le raccourci d'un bouton hors de portee
    /// par un `SetVertexColor` que les FontStrings ne savaient pas faire.
    #[test]
    fn les_douze_boutons_sont_des_boutons_securises() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("chargeur de fichiers");
        init_action_bars_lua(&engine, "wotlk-stock").expect("pack ActionBars");

        let defauts: String = engine
            .lua
            .load(
                r#"
            local defauts = {}
            for i = 1, 12 do
                local nom = "ActionButton"..i
                local bouton = _G[nom]
                if not bouton then
                    defauts[#defauts + 1] = nom.." absent"
                else
                    if bouton:GetAttribute("type") ~= "action" then
                        defauts[#defauts + 1] = nom.." sans attribut type"
                    end
                    for _, suffixe in ipairs({"Icon", "HotKey", "Cooldown", "Border"}) do
                        if _G[nom..suffixe] == nil then
                            defauts[#defauts + 1] = nom..suffixe.." absent"
                        end
                    end
                end
            end
            return table.concat(defauts, ", ")
        "#,
            )
            .eval()
            .expect("inventaire des boutons");
        assert_eq!(defauts, "", "les boutons ne viennent pas du vrai gabarit");
    }

    /// TSK-586 -- la forme a trois arguments de `GetAttribute`, sur laquelle
    /// repose toute la resolution des attributs modifies des gabarits
    /// securises. Le client cherche du plus precis au plus general ; n'en
    /// garder que la lecture directe suffisait a rendre tout clic inerte.
    #[test]
    fn get_attribute_suit_la_chaine_des_attributs_modifies() {
        let engine = LuaEngine::new().expect("moteur Lua");
        let resultat: String = engine
            .lua
            .load(
                r#"
            local f = CreateFrame("Button", "SondeAttributs", UIParent)
            f:SetAttribute("type", "general")
            f:SetAttribute("shift-type1", "precis")
            f:SetAttribute("*type2", "joker")
            return table.concat({
                tostring(f:GetAttribute("shift-", "type", "1")),
                tostring(f:GetAttribute("", "type", "2")),
                tostring(f:GetAttribute("", "type", "3")),
                tostring(f:GetAttribute("type")),
            }, "/")
        "#,
            )
            .eval()
            .expect("lecture des attributs modifies");
        assert_eq!(
            resultat, "precis/joker/general/general",
            "la chaine des attributs modifies ne suit pas l'ordre du client"
        );
    }
}

/// TSK-542 -- montage de l'ecran de personnage depuis le FrameXML.
#[cfg(test)]
mod tsk542_ecran_personnage {
    use super::*;

    /// TSK-620 C01/C02/C03 -- la chaine d'heritage des polices, de bout en
    /// bout : le compilateur emet les objets, `CreateFontString` applique le
    /// gabarit, et les proprietes effectives sont celles que l'arene relit.
    ///
    /// Le test porte sur `CharacterLevelText`, cree avec le gabarit
    /// `GameFontNormalSmall` (`PaperDollFrame.xml`). Ce gabarit n'a pas de
    /// taille propre : il la tient de `SystemFont_Shadow_Small`, dix points.
    /// Verifier dix points ici, c'est donc verifier les trois maillons a la
    /// fois -- emission, heritage, application.
    #[test]
    fn tsk620_la_chaine_d_heritage_des_polices_arrive_jusqu_a_la_fiche() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_hud_lua(&engine, "wotlk-hd").expect("HUD");
        init_character_lua(&engine, "wotlk-hd").expect("pack Character");

        // Maillon 1 : les objets de police existent comme globales.
        let absents: String = engine
            .lua
            .load(
                r#"
            local attendus = {"SystemFont_Shadow_Small", "GameFontNormalSmall", "GameFontHighlightSmall"}
            local absents = {}
            for _, nom in ipairs(attendus) do
                if not _G[nom] then table.insert(absents, nom) end
            end
            return table.concat(absents, ", ")
        "#,
            )
            .eval()
            .expect("inventaire des objets de police");
        assert_eq!(absents, "", "objets de police absents : le compilateur ne les emet pas");

        // Maillon 2 : l'heritage a transmis la taille, que le gabarit ne
        // porte pas lui-meme.
        let (fichier, taille): (String, f32) = engine
            .lua
            .load("local f, t = GameFontNormalSmall:GetFont() return f, t")
            .eval()
            .expect("police de GameFontNormalSmall");
        assert!(!fichier.is_empty(), "GameFontNormalSmall sans fichier de fonte");
        assert_eq!(taille, 10.0, "GameFontNormalSmall doit tenir ses 10 points de SystemFont_Shadow_Small");

        // Maillon 3 : la FontString de la fiche a recu ces proprietes, sous
        // les cles que `gui_host` exporte vers l'arene.
        let hauteur: f32 = engine
            .lua
            .load(r#"return CharacterLevelText.fontHeight"#)
            .eval()
            .expect("proprietes effectives de CharacterLevelText");
        assert_eq!(hauteur, 10.0, "le gabarit de CharacterLevelText n'est pas applique");

        // La justification suit le meme chemin quand le gabarit en porte une.
        // `GameFontNormalSmall` n'en porte pas -- centre est sa vraie valeur,
        // contrairement a ce que TSK-620 supposait : c'est `...SmallLeft` qui
        // aligne a gauche, et c'est lui que les libelles de statistiques
        // demandent.
        let justif: String = engine
            .lua
            .load(
                r#"
            local fs = PaperDollFrame:CreateFontString(nil, "ARTWORK", "GameFontNormalSmallLeft")
            return fs.justifyH
        "#,
            )
            .eval()
            .expect("justification heritee du gabarit");
        assert_eq!(justif, "LEFT", "la justification du gabarit n'est pas transmise");

        // `SetFontObject` resout aussi, au lieu de retenir un champ inerte.
        let apres: f32 = engine
            .lua
            .load(
                r#"
            CharacterLevelText:SetFontObject(GameFontNormal)
            return CharacterLevelText.fontHeight
        "#,
            )
            .eval()
            .expect("SetFontObject");
        assert_ne!(apres, 10.0, "SetFontObject n'a rien change aux proprietes effectives");
    }

    /// Mesure l'ordre de chargement plutot que de le deviner : le pack est
    /// monte, puis on demande a Lua quels cadres de la fiche existent
    /// reellement. Un `OnLoad` interrompu se voit ici, pas en jeu.
    #[test]
    fn l_ecran_de_personnage_se_monte_depuis_le_framexml() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        // Un `OnLoad` interrompu n'est qu'un `print` (cf. TSK-614) : on detourne
        // `print` pour que le test les voie, sinon le montage passerait au vert
        // avec la moitie de la fiche non construite.
        engine
            .lua
            .load(
                r#"
            __journal_onload = {}
            local _print = print
            print = function(...)
                local msg = table.concat({...}, " ")
                if msg:find("OnLoad en echec") or msg:find("non charge") then
                    table.insert(__journal_onload, msg)
                end
                _print(...)
            end
        "#,
            )
            .exec()
            .expect("detournement de print");
        // Les familles sont montees comme le jeu les monte : la fiche parle au
        // HUD des son `OnLoad` (`PlayerFrameHealthBar`, `MainMenuExpBar`).
        // Monter `Character` seule testerait une combinaison qui n'existe pas.
        init_hud_lua(&engine, "wotlk-stock").expect("HUD");
        // Le journal ne retient que le montage de la fiche : le HUD a ses
        // propres `OnLoad` interrompus, anterieurs a ce ticket.
        engine.lua.load("__journal_onload = {}").exec().expect("remise a zero du journal");
        init_character_lua(&engine, "wotlk-stock").expect("pack Character");

        let manquants: String = engine
            .lua
            .load(
                r#"
            local attendus = {
                "CharacterFrame", "PaperDollFrame", "CharacterFrameTab1",
                "CharacterNameText", "CharacterHeadSlot", "CharacterMainHandSlot",
                "CharacterModelFrame", "ReputationFrame", "SkillFrame",
            }
            local absents = {}
            for _, nom in ipairs(attendus) do
                if not _G[nom] then table.insert(absents, nom) end
            end
            return table.concat(absents, ", ")
        "#,
            )
            .eval()
            .expect("inventaire des cadres de la fiche");
        assert_eq!(manquants, "", "cadres absents apres montage de la famille Character");

        let echecs: String = engine
            .lua
            .load(r#"return table.concat(__journal_onload, "\n")"#)
            .eval()
            .expect("journal des OnLoad");
        // Un seul echec subsiste, et il ne vient pas d'une API absente :
        // `SkillDetailFrame_SetStatusBar` additionne le rang de la competence
        // selectionnee, et aucune competence n'est encore alimentee depuis le
        // reseau (`PLAYER_SKILL_INFO_1_1`). Il disparaitra avec les donnees
        // reelles ; d'ici la, le test refuse tout *autre* echec.
        let restants: Vec<&str> = echecs
            .lines()
            .filter(|l| !l.contains("OnLoad en echec pour SkillFrame"))
            .collect();
        assert!(
            restants.is_empty(),
            "des OnLoad se sont interrompus pendant le montage : {}",
            restants.join("\n")
        );
    }

    /// Les dix-neuf emplacements d'equipement doivent naitre du XML, avec leur
    /// identifiant d'emplacement resolu par `GetInventorySlotInfo` : c'est lui
    /// qui relie un bouton a l'objet porte.
    #[test]
    fn les_emplacements_d_equipement_portent_leur_identifiant() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_character_lua(&engine, "wotlk-stock").expect("pack Character");

        let id_tete: i32 = engine
            .lua
            .load(r#"return CharacterHeadSlot and CharacterHeadSlot:GetID() or -1"#)
            .eval()
            .expect("identifiant de l'emplacement de tete");
        assert_eq!(id_tete, 1, "l'emplacement de tete doit porter l'ID d'inventaire 1");
    }


    /// Le micro-bouton du personnage est le seul chemin d'ouverture en jeu.
    /// Il vit dans la famille ActionBars, la fiche dans la famille Character :
    /// le clic ne prouve quelque chose que si les deux sont montees ensemble,
    /// comme en session.
    #[test]
    fn le_micro_bouton_ouvre_la_fiche_de_personnage() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_hud_lua(&engine, "wotlk-stock").expect("HUD");
        init_action_bars_lua(&engine, "wotlk-stock").expect("pack ActionBars");
        init_character_lua(&engine, "wotlk-stock").expect("pack Character");

        let etat_initial: bool = engine
            .lua
            .load("return CharacterFrame:IsShown()")
            .eval()
            .expect("visibilite initiale");
        assert!(!etat_initial, "la fiche doit naitre fermee");

        // Mesure : ce bouton n'a pas d'`OnClick`. Le client d'origine le fait
        // basculer depuis `OnMouseDown`/`OnMouseUp`, et c'est bien cette paire
        // que `quest3d-gui` emet (cf. `input.rs`). Un test qui appellerait
        // `ToggleCharacter` prouverait la fonction, pas l'ouverture en jeu.
        let scripts_de_clic: String = engine
            .lua
            .load(r#"
                local noms = {}
                for _, s in ipairs({"OnClick", "OnMouseDown", "OnMouseUp"}) do
                    if CharacterMicroButton:GetScript(s) then table.insert(noms, s) end
                end
                return table.concat(noms, ",")
            "#)
            .eval()
            .expect("scripts du micro-bouton");
        assert_eq!(
            scripts_de_clic, "OnMouseDown,OnMouseUp",
            "le chemin d'ouverture du micro-bouton a change : le pont d'entree doit livrer ces scripts-la",
        );

        // Le relachement finit par `UpdateMicroButtons`, qui touche les cadres
        // des *autres* micro-boutons (`SpellBookFrame`, `PlayerTalentFrame`...).
        // Ces familles-la ne sont pas migrees : en session, le pont d'entree
        // avale l'erreur script par script, la fiche s'ouvre quand meme. On
        // reproduit ce decoupage avec `pcall`, puis on exige que l'erreur
        // restante soit exactement celle-la (suivie en TSK-616) — toute autre
        // fait echouer le test.
        let presser_puis_relacher = r#"
            CharacterMicroButton:GetScript("OnMouseDown")(CharacterMicroButton, "LeftButton")
            local ok, err = pcall(CharacterMicroButton:GetScript("OnMouseUp"), CharacterMicroButton, "LeftButton")
            return CharacterFrame:IsShown(), (ok and "" or tostring(err))
        "#;

        let (ouverte, erreur): (bool, String) = engine
            .lua
            .load(presser_puis_relacher)
            .eval()
            .expect("clic sur le micro-bouton");
        assert!(ouverte, "le clic sur CharacterMicroButton n'ouvre pas la fiche");
        // TSK-645 : les panneaux absents ne sont plus le point d'arret — un
        // cadre masque repond « non » a leur place. Reste les sacs, dont
        // `IsBagOpen` parcourt les treize `ContainerFrame`, et que seule leur
        // propre famille peut batir (les substituer ici les ferait adopter
        // par `init_container_frame_lua`, qui les reprend par `_G[...] or
        // CreateFrame`).
        assert!(
            erreur.is_empty() || erreur.contains("containerFrame"),
            "le clic a echoue pour une autre raison que les familles non montees : {erreur}",
        );

        // Second clic : la fiche se referme, sinon le bouton n'est pas une
        // bascule et l'ecran resterait ouvert en jeu.
        let (refermee, _): (bool, String) = engine
            .lua
            .load(presser_puis_relacher)
            .eval()
            .expect("second clic sur le micro-bouton");
        assert!(!refermee, "le second clic ne referme pas la fiche");
    }

    /// Le panneau de statistiques etait vide en session sans qu'aucune erreur
    /// le dise : `UpdatePaperdollStats` choisit sa categorie par
    /// `GetCVar("playerStat*Dropdown")` et, faute de valeur, ne prend aucune
    /// branche. On ne teste donc pas le CVar (ce serait se relire soi-meme)
    /// mais le texte effectivement ecrit dans les deux colonnes.
    #[test]
    fn les_deux_colonnes_de_statistiques_sont_remplies() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_hud_lua(&engine, "wotlk-stock").expect("HUD");
        init_action_bars_lua(&engine, "wotlk-stock").expect("pack ActionBars");
        init_character_lua(&engine, "wotlk-stock").expect("pack Character");

        let (gauche, droite): (String, String) = engine
            .lua
            .load(
                r#"
                PaperDollFrame_UpdateStats()
                local function lire(prefixe)
                    local lignes = {}
                    for i = 1, 6 do
                        local etiquette = _G[prefixe .. i .. "Label"]
                        local valeur = _G[prefixe .. i .. "StatText"]
                        lignes[#lignes + 1] = tostring(etiquette and etiquette:GetText())
                            .. "=" .. tostring(valeur and valeur:GetText())
                    end
                    return table.concat(lignes, " | ")
                end
                return lire("PlayerStatFrameLeft"), lire("PlayerStatFrameRight")
            "#,
            )
            .eval()
            .expect("mise a jour des statistiques");

        // Une etiquette vide signe une branche jamais prise : la colonne a ete
        // parcourue sans rien ecrire.
        assert!(
            gauche.contains("Force") || gauche.contains("Strength"),
            "la colonne gauche n'affiche pas les caracteristiques de base : {gauche}",
        );
        assert!(
            !droite.starts_with("nil=") && droite.contains('='),
            "la colonne droite n'a rien ecrit : {droite}",
        );
    }

    /// Les emplacements d'equipement restaient vides parce que rien ne les
    /// decrivait cote Lua : `GetInventoryItemTexture` ne connaissait que les
    /// sacs. On mesure ce que le bouton porte apres coup, pas ce que le pont
    /// repond — c'est le bout de chaine qui s'affiche.
    #[test]
    fn un_objet_equipe_donne_son_icone_au_bouton_d_emplacement() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_hud_lua(&engine, "wotlk-stock").expect("HUD");
        init_character_lua(&engine, "wotlk-stock").expect("pack Character");

        engine.state.write().equipment[0] = Some(quest3d_lua::ItemData {
            id: 6098,
            name: "Item 6098".into(),
            icon: "Interface\\Icons\\INV_Helmet_01".into(),
            count: 0,
            is_locked: false,
            quality: 1,
            ..Default::default()
        });

        let (tete, poitrine): (Option<String>, Option<String>) = engine
            .lua
            .load(
                r#"
                PaperDollItemSlotButton_Update(CharacterHeadSlot)
                PaperDollItemSlotButton_Update(CharacterChestSlot)
                return CharacterHeadSlotIconTexture:GetTexture(),
                       CharacterChestSlotIconTexture:GetTexture()
            "#,
            )
            .eval()
            .expect("mise a jour des emplacements");

        assert_eq!(
            tete.as_deref(),
            Some("Interface\\Icons\\INV_Helmet_01"),
            "l'emplacement de tete ne porte pas l'icone de l'objet equipe",
        );
        // Emplacement vide : le bouton retombe sur sa texture de fond, il ne
        // garde pas celle du voisin.
        assert_ne!(
            poitrine.as_deref(),
            Some("Interface\\Icons\\INV_Helmet_01"),
            "un emplacement vide a herite de l'icone d'un autre",
        );
    }

    /// Le serveur envoie 2000 ms de vitesse de main gauche a tout le monde,
    /// arme ou pas. `PaperDollFrame_SetAttackSpeed` n'a qu'un test de presence :
    /// sans garde, la fiche affichait « 2.90 / 2.00 » pour un personnage qui
    /// tient une seule arme.
    #[test]
    fn la_vitesse_de_main_gauche_suit_l_arme_equipee() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_hud_lua(&engine, "wotlk-stock").expect("HUD");
        init_character_lua(&engine, "wotlk-stock").expect("pack Character");

        let regler = |gauche: bool| {
            let mut etat = engine.state.write();
            etat.player_sheet.base_attack_time = [2900, 2000];
            etat.player_sheet.has_offhand = gauche;
        };

        regler(false);
        let (principale, gauche): (f64, Option<f64>) = engine
            .lua
            .load("return UnitAttackSpeed('player')")
            .eval()
            .expect("vitesse sans arme gauche");
        assert_eq!(principale, 2.9);
        assert_eq!(
            gauche, None,
            "une vitesse de main gauche est annoncee sans arme a gauche",
        );

        regler(true);
        let (_, gauche): (f64, Option<f64>) = engine
            .lua
            .load("return UnitAttackSpeed('player')")
            .eval()
            .expect("vitesse avec arme gauche");
        assert_eq!(gauche, Some(2.0));
    }

    /// Le diagnostic d'appui suppose une double bascule : la fiche s'ouvrirait
    /// a l'appui puis se refermerait au relachement, ce qui laisserait le
    /// parent cache avec un enfant affiche. Lire les scripts ne dit pas
    /// combien de fois `ToggleCharacter` part — on l'instrumente et on compte.
    #[test]
    fn le_clic_du_micro_bouton_ne_bascule_la_fiche_qu_une_fois() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_hud_lua(&engine, "wotlk-stock").expect("HUD");
        init_action_bars_lua(&engine, "wotlk-stock").expect("pack ActionBars");
        init_character_lua(&engine, "wotlk-stock").expect("pack Character");

        engine
            .lua
            .load(
                r#"
                QUEST3D_BASCULES = {}
                local originale = ToggleCharacter
                ToggleCharacter = function(onglet)
                    QUEST3D_BASCULES[#QUEST3D_BASCULES + 1] = tostring(onglet)
                    return originale(onglet)
                end
            "#,
            )
            .exec()
            .expect("instrumentation de ToggleCharacter");

        let (nombre, appels, ouverte): (usize, String, bool) = engine
            .lua
            .load(
                r#"
                CharacterMicroButton:GetScript("OnMouseDown")(CharacterMicroButton, "LeftButton")
                pcall(CharacterMicroButton:GetScript("OnMouseUp"), CharacterMicroButton, "LeftButton")
                return #QUEST3D_BASCULES, table.concat(QUEST3D_BASCULES, ","), CharacterFrame:IsShown()
            "#,
            )
            .eval()
            .expect("clic instrumente");

        assert_eq!(
            nombre, 1,
            "un clic complet doit basculer la fiche une seule fois ; appels observes : [{appels}]",
        );
        assert!(
            ouverte,
            "apres un clic complet la fiche est fermee ; appels observes : [{appels}]",
        );
    }

    /// Ce que la VM appelle « affiche » et ce que l'arene exporte ne sont pas
    /// la meme chose : `IsShown()` rend le fanion propre du cadre, tandis que
    /// l'export multiplie par la visibilite des parents (cf. `add_frame_to_arena`).
    /// Un `PaperDollFrame` affiche sous un `CharacterFrame` ferme donne donc
    /// exactement la contradiction relevee en session — et rien ne s'affiche.
    #[test]
    fn un_enfant_affiche_sous_un_parent_cache_n_est_pas_exporte_visible() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_hud_lua(&engine, "wotlk-stock").expect("HUD");
        init_character_lua(&engine, "wotlk-stock").expect("pack Character");

        let etats = |lua: &Lua| -> (bool, bool) {
            lua.load("return CharacterFrame:IsShown(), PaperDollFrame:IsShown()")
                .eval()
                .expect("etats propres")
        };
        let exporte = |lua: &Lua, nom: &str| -> bool {
            let arene = build_widget_arena_from_lua(lua, &UiFamily::Character.root_frames());
            arene
                .nodes
                .iter()
                .find(|n| n.name == nom)
                .map(|n| n.visible)
                .unwrap_or_else(|| panic!("{nom} absent de l'arene"))
        };

        engine
            .lua
            .load("CharacterFrame:Hide() PaperDollFrame:Show()")
            .exec()
            .expect("parent ferme, enfant affiche");

        let (parent_propre, enfant_propre) = etats(&engine.lua);
        assert!(!parent_propre, "le parent devait etre ferme");
        assert!(enfant_propre, "l'enfant devait porter son propre fanion affiche");
        assert!(
            !exporte(&engine.lua, "PaperDollFrame"),
            "l'enfant est exporte visible alors que son parent est ferme : l'ecran \
             montrerait quelque chose que la hierarchie interdit",
        );

        engine
            .lua
            .load("CharacterFrame:Show()")
            .exec()
            .expect("ouverture du parent");
        assert!(
            exporte(&engine.lua, "PaperDollFrame") && exporte(&engine.lua, "CharacterFrame"),
            "ouvrir le parent ne suffit pas a exporter la fiche : la cause est ailleurs",
        );
    }
}

#[cfg(test)]
mod tsk614_erreurs_lua_journalisees {
    use super::*;

    /// Le journal est global : deux tests qui le vident en parallele se
    /// voleraient leurs traces. Ils passent donc chacun leur tour.
    static UN_A_LA_FOIS: Mutex<()> = Mutex::new(());

    /// Le defaut d'origine : `ActionButton_Update` s'interrompt sur une API
    /// absente, le bouton reste vide a l'ecran et rien n'apparait au journal.
    /// On reproduit la forme exacte — une erreur levee par la fonction que le
    /// pont appelle — et on exige que le message et l'origine survivent.
    #[test]
    fn une_erreur_levee_par_un_pont_laisse_sa_trace() {
        let _tour = UN_A_LA_FOIS.lock().unwrap_or_else(|e| e.into_inner());
        vider_journal_erreurs_lua();
        let engine = LuaEngine::new().expect("moteur Lua");
        engine
            .lua
            .load(
                r#"
                -- Un vrai cadre : le pont pose `showgrid` avant la mise a jour (TSK-705).
                ActionButton1 = CreateFrame("CheckButton", "ActionButton1", UIParent)
                ActionButton_Update = function() error("IsCurrentAction absente") end
            "#,
            )
            .exec()
            .expect("preparation du bouton");

        // Le pont ne parle a Lua que si l'etat a change : un slot inedit suffit.
        let slots = [(1u32, "spell", "Interface\\Icons\\Test", 42u32, true, 0.0f32, 0.0f32, true)];
        let change = sync_game_state_to_lua_action_bars(&engine, &slots)
            .expect("la synchronisation ne doit pas remonter d'erreur");
        assert!(change, "un slot inedit doit compter comme un changement");

        let journal = erreurs_lua_journalisees();
        let trace = journal
            .iter()
            .find(|(origine, _)| origine == "sync_game_state_to_lua_action_bars")
            .unwrap_or_else(|| panic!("aucune trace pour le pont ; journal={journal:?}"));
        assert!(
            trace.1.contains("IsCurrentAction absente"),
            "le message Lua doit survivre tel quel : {}",
            trace.1
        );
    }

    /// Ces ponts tournent a chaque frame : sans dedoublonnage, la premiere
    /// erreur repetee noierait toutes les suivantes.
    #[test]
    fn la_meme_erreur_n_est_journalisee_qu_une_fois() {
        let _tour = UN_A_LA_FOIS.lock().unwrap_or_else(|e| e.into_inner());
        vider_journal_erreurs_lua();
        let engine = LuaEngine::new().expect("moteur Lua");
        for _ in 0..3 {
            executer_script_lua(&engine, "pont_de_test", "error('toujours la meme')");
        }
        executer_script_lua(&engine, "pont_de_test", "error('une autre')");

        let journal = erreurs_lua_journalisees();
        let du_pont: Vec<_> = journal.iter().filter(|(o, _)| o == "pont_de_test").collect();
        assert_eq!(du_pont.len(), 2, "deux messages distincts attendus : {du_pont:?}");
    }
}

/// TSK-542 palier C : l'ordre des categories dans l'onglet « Competences »,
/// celui du client (armes, armures, metiers, langues, divers).
fn rang_de_categorie(categorie: SkillCategory) -> u8 {
    match categorie {
        SkillCategory::Weapon => 0,
        SkillCategory::Armor => 1,
        SkillCategory::PrimaryProfession => 2,
        SkillCategory::SecondaryProfession => 3,
        SkillCategory::Language => 4,
        SkillCategory::General => 5,
    }
}

/// Le libelle de l'en-tete de categorie, tel que le client francais l'affiche.
fn nom_de_categorie(categorie: SkillCategory) -> &'static str {
    match categorie {
        SkillCategory::Weapon => "Armes",
        SkillCategory::Armor => "Armures",
        SkillCategory::PrimaryProfession => "Métiers principaux",
        SkillCategory::SecondaryProfession => "Métiers secondaires",
        SkillCategory::Language => "Langues",
        SkillCategory::General => "Divers",
    }
}

/// TSK-623/624 -- l'aiguillage du double-clic.
///
/// Les boutons sont des tables minimales : seul compte ce que l'aiguillage lit
/// d'eux, c'est-a-dire `GetID` et, pour une case de sac, le `GetID` de son
/// cadre. Ce qui est verifie ici est le chemin pris, pas le rendu.
#[cfg(test)]
mod tsk623_aiguillage_du_double_clic {
    use quest3d_lua::LuaEngine;

    fn moteur() -> LuaEngine {
        let engine = LuaEngine::new().unwrap();
        super::init_double_clic_objet(&engine.lua).unwrap();
        {
            let mut st = engine.state.write();
            st.equipment[0] = Some(quest3d_lua::ItemData {
                id: 12640,
                name: "Heaume".into(),
                icon: "Interface\\Icons\\INV_Helmet_24".into(),
                quality: 2,
                count: 1,
                is_locked: false,
                ..Default::default()
            });
            st.bags.insert(0, vec![None; 16]);
        }
        engine
    }

    #[test]
    fn un_emplacement_de_la_fiche_part_vers_use_inventory_item() {
        let engine = moteur();
        engine
            .execute("CharacterHeadSlot = { GetID = function() return 1 end }")
            .unwrap();
        let route: bool = engine.eval("Quest3D_DoubleClicObjet('CharacterHeadSlot')").unwrap();
        assert!(route);
        assert_eq!(engine.state.read().pending_item_unequips, vec![(1, 0, 1)]);
    }

    #[test]
    fn une_case_de_sac_part_vers_use_container_item_avec_le_numero_de_son_cadre() {
        let engine = moteur();
        engine
            .execute(
                "ContainerFrame2Item3 = { GetID = function() return 3 end, \
                 GetParent = function() return { GetID = function() return 4 end } end }",
            )
            .unwrap();
        let route: bool = engine.eval("Quest3D_DoubleClicObjet('ContainerFrame2Item3')").unwrap();
        assert!(route);
        // Le numero de sac vient du cadre (4), pas du nom du bouton (2) : le
        // cadre `ContainerFrame2` peut afficher n'importe quel sac.
        assert_eq!(engine.state.read().pending_item_uses, vec![(4, 3)]);
    }

    #[test]
    fn un_widget_sans_rapport_ne_declenche_rien() {
        let engine = moteur();
        engine.execute("CharacterFrame = { GetID = function() return 0 end }").unwrap();
        let route: bool = engine.eval("Quest3D_DoubleClicObjet('CharacterFrame')").unwrap();
        assert!(!route);
        let st = engine.state.read();
        assert!(st.pending_item_unequips.is_empty());
        assert!(st.pending_item_uses.is_empty());
    }

    #[test]
    fn un_nom_inconnu_ne_leve_pas_derreur() {
        let engine = moteur();
        let route: bool = engine.eval("Quest3D_DoubleClicObjet('CadreQuiNExistePas')").unwrap();
        assert!(!route);
    }
}

/// TSK-631 -- l'infobulle est-elle un cadre, et ses lignes arrivent-elles
/// jusqu'aux chaines de police ? Mesure sur la vraie famille compilee : une
/// souche qui range ses lignes dans un champ que rien ne lit passerait tous
/// les tests qu'on ecrirait sur ce champ.
#[cfg(test)]
mod tsk631_linfobulle_est_un_cadre {
    use super::*;

    fn fiche() -> LuaEngine {
        let engine = LuaEngine::new().expect("moteur Lua");
        init_hud_lua(&engine, "wotlk-hd").expect("HUD");
        init_character_lua(&engine, "wotlk-hd").expect("pack Character");
        engine
    }

    #[test]
    fn tsk732_le_survol_long_est_enroule_et_le_suivant_retrecit() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = fiche();
        engine.execute(r#"
            GameTooltip:ClearLines()
            GameTooltip:Show()
            GameTooltip:AddLine("Chat Options")
            GameTooltip:AddLine("Right-click to get a list of customizable options for this window. Left-click and drag to move the window.", 1, 1, 0, true)
            assert(GameTooltip:GetWidth() <= 340, "infobulle longue sans limite")
            assert(GameTooltipTextLeft2:GetHeight() > 14, "description sans retour a la ligne")
            assert(GameTooltip:GetHeight() >= GameTooltipTextLeft1:GetHeight() + GameTooltipTextLeft2:GetHeight() + 20, "hauteur tronquee")
            GameTooltip:ClearLines()
            GameTooltip:AddLine("Court")
            assert(GameTooltip:GetWidth() < 150, "largeur du precedent conservee")
        "#).unwrap();
    }

    #[test]
    fn tsk732_la_colonne_droite_et_la_largeur_minimale_comptent() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = fiche();
        engine.execute(r#"
            GameTooltip:Show()
            GameTooltip:ClearLines()
            GameTooltip:SetMinimumWidth(240)
            GameTooltip:AddDoubleLine("Prix", "123 pieces d'or")
            assert(GameTooltip:GetWidth() >= 240, "largeur minimale ignoree")
            assert(GameTooltipTextLeft1:GetWidth() + GameTooltipTextRight1:GetWidth() + 20 <= GameTooltip:GetWidth(), "colonnes superposees")
        "#).unwrap();
    }

    /// TSK-1032 : la colonne droite d'une ligne double est poussee au bord droit de l'infobulle
    /// (le gabarit la laisse a 40 du debut de la ligne : « Speed 2.90 » couvrait les degats).
    #[test]
    fn tsk1032_la_colonne_droite_touche_le_bord_droit() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = fiche();
        engine.execute(r#"
            GameTooltip:Show()
            GameTooltip:ClearLines()
            GameTooltip:AddLine("Worn Greatsword")
            GameTooltip:AddDoubleLine("3 - 5 Damage", "Speed 2.90")
            local point, relatif, point_relatif, x = GameTooltipTextRight2:GetPoint(1)
            assert(point == "RIGHT" and point_relatif == "LEFT", "ancre " .. tostring(point) .. "/" .. tostring(point_relatif))
            assert(relatif == GameTooltipTextLeft2 or relatif == "GameTooltipTextLeft2", "ancree sur la colonne gauche de sa ligne")
            assert(math.abs(x - (GameTooltip:GetWidth() - 20)) < 0.5, "decalage " .. tostring(x) .. " pour une largeur " .. GameTooltip:GetWidth())
            assert(x >= GameTooltipTextLeft2:GetStringWidth() + GameTooltipTextRight2:GetStringWidth(), "les deux colonnes se chevauchent")
        "#).unwrap();
    }

    /// Le vrai cadre existait deja dans la famille compilee ; aucune famille
    /// ne le chargeait. La souche n'a ni `SetWidth` ni `__scripts` : c'est a
    /// cela qu'on la reconnait.
    #[test]
    fn game_tooltip_est_un_cadre_et_non_une_table() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = fiche();
        let est_un_cadre: bool = engine
            .lua
            .load("return GameTooltip ~= nil and GameTooltip.SetWidth ~= nil and GameTooltip.__scripts ~= nil")
            .eval()
            .expect("nature de GameTooltip");
        assert!(est_un_cadre, "GameTooltip est encore une table sans cadre");
    }

    /// Les methodes d'infobulle sont du C chez Blizzard : `CreateFrame` rend
    /// un cadre ordinaire, qui ne les connait pas. Sans la greffe, le premier
    /// `OnEnter` venu s'arrete sur un `SetBagItem` nil.
    #[test]
    fn les_methodes_de_la_souche_sont_greffees_sur_le_cadre() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = fiche();
        let absentes: String = engine
            .lua
            .load(
                r#"
            local manquantes = {}
            -- TSK-636 : `NumLines` manquait au cadre reel alors que la souche
            -- l'avait. C'est le cadre qui s'affiche en jeu ; toute methode que
            -- l'infobulle emploie doit donc se retrouver ici.
            for _, nom in ipairs({"SetOwner", "IsOwned", "AddLine", "ClearLines",
                                  "SetBagItem", "SetInventoryItem", "SetText",
                                  "NumLines"}) do
                if not GameTooltip[nom] then table.insert(manquantes, nom) end
            end
            return table.concat(manquantes, ", ")
        "#,
            )
            .eval()
            .expect("inventaire des methodes");
        assert_eq!(absentes, "", "methodes d'infobulle absentes du cadre");
    }

    /// Les huit lignes du gabarit sont la, nommees comme le FrameXML les
    /// nomme : c'est par ce nom que le rafraichissement les retrouve.
    #[test]
    fn le_gabarit_a_pose_ses_chaines_de_police() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = fiche();
        let present: bool = engine
            .lua
            .load("return _G.GameTooltipTextLeft1 ~= nil and _G.GameTooltipTextLeft2 ~= nil")
            .eval()
            .expect("lignes du gabarit");
        assert!(present, "le gabarit GameTooltipTemplate n'a pas ete applique");
    }

    /// Le coeur du ticket : une ligne ajoutee doit arriver dans la chaine de
    /// police, pas seulement dans le champ `lines`.
    #[test]
    fn une_ligne_ajoutee_arrive_dans_la_chaine_de_police() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = fiche();
        let texte: String = engine
            .lua
            .load(
                r#"
            GameTooltip:ClearLines()
            GameTooltip:Show()
            GameTooltip:AddLine("Epee longue", 1, 1, 1)
            return GameTooltipTextLeft1:GetText()
        "#,
            )
            .eval()
            .expect("texte de la premiere ligne");
        assert_eq!(texte, "Epee longue");
    }

    /// Sans hauteur, la ligne suivante — ancree sous la precedente — retombe
    /// exactement dessus, et les huit lignes se superposent en une seule.
    #[test]
    fn chaque_ligne_recoit_une_hauteur() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = fiche();
        let hauteur: f32 = engine
            .lua
            .load(
                r#"
            GameTooltip:ClearLines()
            GameTooltip:Show()
            GameTooltip:AddLine("Epee longue", 1, 1, 1)
            return GameTooltipTextLeft1:GetHeight()
        "#,
            )
            .eval()
            .expect("hauteur de la premiere ligne");
        assert!(hauteur > 0.0, "ligne sans hauteur : les lignes se superposeraient");
    }

    /// Une infobulle videe ne doit pas garder son texte a l'ecran : ses lignes
    /// sont effacees et cachees.
    #[test]
    fn vider_linfobulle_efface_les_chaines() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = fiche();
        let (texte, visible): (String, bool) = engine
            .lua
            .load(
                r#"
            GameTooltip:Show()
            GameTooltip:AddLine("Epee longue", 1, 1, 1)
            GameTooltip:ClearLines()
            return GameTooltipTextLeft1:GetText(), GameTooltipTextLeft1:IsShown()
        "#,
            )
            .eval()
            .expect("etat apres vidage");
        assert_eq!(texte, "");
        assert!(!visible);
    }

    /// TSK-1034 : l'ordre des OnEnter du FrameXML (`SetOwner`, `SetText`,
    /// `AddLine`, puis `Show`) montre ses lignes des le premier survol.
    #[test]
    fn tsk1034_lignes_ecrites_avant_show_affichees_au_premier_survol() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = fiche();
        let (texte, visible, deuxieme): (String, bool, bool) = engine
            .lua
            .load(
                r#"
            GameTooltip:Hide()
            GameTooltip:SetOwner(UIParent, "ANCHOR_LEFT")
            GameTooltip:SetText("Sac a dos", 1, 1, 1)
            GameTooltip:AddLine("16 emplacements libres")
            GameTooltip:Show()
            return GameTooltipTextLeft1:GetText(), GameTooltipTextLeft1:IsShown(), GameTooltipTextLeft2:IsShown()
        "#,
            )
            .eval()
            .expect("etat apres le premier survol");
        assert_eq!(texte, "Sac a dos");
        assert!(visible && deuxieme, "lignes cachees au premier survol");
    }

    /// Survol d'un noeud de recolte : le Lua de `noeuds_recolte` remplit et montre le
    /// `GameTooltip` du FrameXML, puis le cache sans toucher a une infobulle prise par un bouton.
    /// TSK-547 : le refus du serveur s'affiche avec son argument, par la chaine du client :
    /// « Missing reagent: Linen Cloth », « Requires Forge » ; sans argument, la chaine seule.
    #[test]
    fn tsk547_un_refus_s_affiche_avec_son_composant() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = fiche();
        if !engine.lua.load("return UIErrorsFrame ~= nil").eval::<bool>().unwrap() {
            panic!("UIErrorsFrame absent du HUD");
        }
        let afficher = |nom: &str, arg: Option<&str>| engine.lua.load(crate::echecs_de_sort::LUA_ERREUR_UI).call::<()>((nom, arg)).expect("erreur");
        let dernier = || engine.lua.load("local m = UIErrorsFrame.__messages return m[#m].texte").eval::<String>().unwrap();
        afficher("SPELL_FAILED_REAGENTS", Some("Linen Cloth"));
        assert_eq!(dernier(), "Missing reagent: Linen Cloth");
        afficher("SPELL_FAILED_REQUIRES_SPELL_FOCUS", Some("Forge"));
        assert_eq!(dernier(), "Requires Forge");
        afficher("SPELL_FAILED_INTERRUPTED", None);
        assert_eq!(dernier(), "Interrupted");
        // TSK-1097 : gabarit a trou sans argument : jamais de « %s » affiche.
        afficher("SPELL_FAILED_ONLY_SHAPESHIFT", None);
        assert_eq!(dernier(), "Must be in");
        // TSK-1055 : la `UIErrorsFrame` du pack porte les reglages de son XML d'origine.
        let reglages: (f32, String, String) = engine.lua.load("return UIErrorsFrame.timeVisible, UIErrorsFrame.insertMode, UIErrorsFrame:GetJustifyH()").eval().unwrap();
        assert_eq!(reglages, (5.0, "TOP".to_string(), "CENTER".to_string()));
    }

    #[test]
    fn infobulle_d_un_noeud_de_recolte() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = fiche();
        engine
            .lua
            .load(crate::noeuds_recolte::LUA_MONTRER_INFOBULLE)
            .call::<()>(("Copper Vein", "Requires Mining", 1.0f32, 0.125f32, 0.125f32))
            .expect("montrer");
        let (nom, ligne, rouge, vert, visible): (String, String, f32, f32, bool) = engine
            .lua
            .load("local r, g = GameTooltipTextLeft2:GetTextColor() return GameTooltipTextLeft1:GetText(), GameTooltipTextLeft2:GetText(), r, g, GameTooltip:IsShown()")
            .eval()
            .expect("infobulle");
        assert_eq!((nom.as_str(), ligne.as_str(), visible), ("Copper Vein", "Requires Mining", true));
        assert!(rouge > 0.9 && vert < 0.2, "metier manquant en rouge : {rouge} {vert}");
        engine.lua.load(crate::noeuds_recolte::LUA_CACHER_INFOBULLE).exec().expect("cacher");
        assert!(!engine.lua.load("return GameTooltip:IsShown()").eval::<bool>().unwrap(), "cachee en quittant le noeud");
        // Un bouton a pris l'infobulle entre-temps : la quitter ne la cache pas.
        let reste: bool = engine
            .lua
            .load(format!("GameTooltip:SetOwner(PlayerFrame, 'ANCHOR_RIGHT') GameTooltip:SetText('Bouton') GameTooltip:Show() {} return GameTooltip:IsShown()", crate::noeuds_recolte::LUA_CACHER_INFOBULLE))
            .eval()
            .unwrap();
        assert!(reste, "l'infobulle d'un bouton survit");
    }

    /// La taille du cadre n'est ecrite nulle part : elle se deduit des lignes.
    /// Un cadre de taille nulle ne dessine ni fond ni bordure.
    #[test]
    fn le_cadre_prend_la_taille_de_ses_lignes() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = fiche();
        let (l, h): (f32, f32) = engine
            .lua
            .load(
                r#"
            GameTooltip:ClearLines()
            GameTooltip:Show()
            GameTooltip:AddLine("Epee longue", 1, 1, 1)
            GameTooltip:AddLine("Niveau 30", 1, 1, 1)
            return GameTooltip:GetWidth(), GameTooltip:GetHeight()
        "#,
            )
            .eval()
            .expect("taille du cadre");
        assert!(l > 20.0, "largeur {l}");
        // Deux lignes de 14, un ecart de 2, dix de marge de chaque cote.
        assert!((h - 50.0).abs() < 0.01, "hauteur {h}");
    }

    /// TSK-636 : survoler une piece portee effacait ce que l'infobulle venait
    /// d'ecrire.
    ///
    /// `PaperDollItemSlotButton_OnEnter` lit `hasItem` du retour de
    /// `SetInventoryItem` ; sans retour, il concluait « emplacement vide » et
    /// appelait `GameTooltip:SetText(MAINHANDSLOT)`, qui vide les lignes et
    /// n'y laisse que « Main Hand ». Mesure en jeu sur le baton de Druidou :
    /// `lignes=1`, `t1=Main Hand`.
    ///
    /// On passe par le gestionnaire reel, pas par `SetInventoryItem` : c'est
    /// l'appelant qui se trompait, l'infobulle ecrivait deja les bonnes
    /// lignes.
    #[test]
    fn survoler_une_piece_portee_garde_le_nom_de_l_objet() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = fiche();
        engine.state.write().equipment[15] = Some(quest3d_lua::ItemData {
            id: 2504,
            name: "Handcrafted Staff".into(),
            icon: "Interface\\Icons\\INV_Staff_08".into(),
            count: 0,
            is_locked: false,
            quality: 1,
            durability: Some((25, 25)),
            ..Default::default()
        });

        let (premiere, erreur): (String, String) = engine
            .lua
            .load(
                r#"
            local bouton = CharacterMainHandSlot
            local ok, err = pcall(bouton:GetScript("OnEnter"), bouton)
            return tostring(GameTooltipTextLeft1:GetText()), tostring(ok and "" or err)
        "#,
            )
            .eval()
            .expect("survol de l'emplacement d'arme");

        assert_eq!(
            erreur, "",
            "le survol d'un emplacement d'equipement leve une erreur",
        );
        assert_eq!(
            premiere, "Handcrafted Staff",
            "l'infobulle montre l'emplacement au lieu de l'objet",
        );
    }

    #[test]
    fn tsk639_infobulle_geometrie_apres_survol() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = fiche();
        engine.state.write().equipment[15] = Some(quest3d_lua::ItemData {
            id: 2504,
            name: "Handcrafted Staff".into(),
            icon: "Interface\\Icons\\INV_Staff_08".into(),
            count: 0,
            is_locked: false,
            quality: 1,
            durability: Some((25, 25)),
            ..Default::default()
        });

        engine.lua.load(r#"
            local bouton = CharacterMainHandSlot
            bouton:GetScript("OnEnter")(bouton)
        "#).exec().expect("survol");

        let roots = UiFamily::Character.root_frames();
        let mut arena = build_widget_arena_from_lua(&engine.lua, &roots);
        let tt_arena = build_widget_arena_from_lua(&engine.lua, &["GameTooltip"]);
        let offset = arena.nodes.len();
        for mut node in tt_arena.nodes {
            node.parent = node.parent.map(|p| p + offset);
            node.children = node.children.iter().map(|&c| c + offset).collect();
            arena.push(node);
        }
        for r in tt_arena.roots {
            arena.roots.push(r + offset);
        }

        let screen = quest3d_gui::ui_scale::ecran_virtuel(1280.0, 720.0);
        let rects = quest3d_gui::layout::solve_layout(&arena, screen);

        let tt_idx = arena.by_name.get("GameTooltip").copied().expect("GameTooltip dans l'arène");
        let tt_rect = rects.get(&tt_idx).copied();
        let l1_idx = arena.by_name.get("GameTooltipTextLeft1").copied().expect("GameTooltipTextLeft1 dans l'arène");
        let l1_rect = rects.get(&l1_idx).copied();

        eprintln!("[TSK-639] GameTooltip rect: {:?}", tt_rect);
        eprintln!("[TSK-639] GameTooltip node: {:?}", arena.nodes[tt_idx]);
        eprintln!("[TSK-639] GameTooltipTextLeft1 rect: {:?}", l1_rect);
        eprintln!("[TSK-639] GameTooltipTextLeft1 node: {:?}", arena.nodes[l1_idx]);

        assert!(tt_rect.is_some(), "GameTooltip n'a pas pu être résolu par solve_layout");
        assert!(l1_rect.is_some(), "GameTooltipTextLeft1 n'a pas pu être résolu");
    }
}


/// TSK-627 -- l'onglet « Competences ». La chaine serveur existait deja
/// (`PLAYER_SKILL_INFO_1_1` decode en TSK-303, pont vers `skills` en TSK-542) ;
/// ce qui manquait etait la qualification du rendu : rien ne prouvait qu'une
/// ligne de competence atteignait l'arene.
#[cfg(test)]
mod tsk627_onglet_competences {
    use super::*;

    fn fiche_avec_competences() -> LuaEngine {
        let engine = LuaEngine::new().expect("moteur Lua");
        init_hud_lua(&engine, "wotlk-stock").expect("HUD");
        init_character_lua(&engine, "wotlk-stock").expect("pack Character");
        {
            let mut etat = engine.state.write();
            // Assez de lignes pour depasser les douze barres affichables : en
            // dessous, `SkillListScrollFrame` reste cache et le hit-test ne
            // mesure pas la meme chose qu'en jeu, ou le joueur a 26 lignes.
            etat.skills = vec![
                quest3d_lua::SkillLineData {
                    name: "Armes".into(),
                    is_header: true,
                    is_expanded: true,
                    ..Default::default()
                },
                quest3d_lua::SkillLineData {
                    name: "Dagues".into(),
                    is_header: false,
                    is_expanded: false,
                    rank: 42,
                    max_rank: 75,
                    modifier: 0,
                },
            ];
            for i in 3..=16 {
                etat.skills.push(quest3d_lua::SkillLineData {
                    name: format!("Arme {i}"),
                    is_header: false,
                    is_expanded: false,
                    rank: 10,
                    max_rank: 75,
                    modifier: 0,
                });
            }
        }
        engine
    }

    /// Le FrameXML branche sur `stepCost` avant tout le reste : zero est vrai
    /// en Lua, donc un zero a la neuvieme place faisait passer chaque ligne
    /// pour une competence a acheter. Le nom devenait « Learn Dagues » et le
    /// rang etait efface. Mesure prise par le vrai chemin -- l'onglet est
    /// montre, c'est son `OnShow` qui rafraichit.
    #[test]
    fn une_ligne_de_competence_porte_son_nom_et_son_rang() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = fiche_avec_competences();
        let (nom, rang, en_tete): (String, String, String) = engine
            .lua
            .load(
                r#"
                CharacterFrame:Show()
                CharacterFrame_ShowSubFrame("SkillFrame")
                return tostring(SkillRankFrame2SkillName:GetText()),
                       tostring(SkillRankFrame2SkillRank:GetText()),
                       tostring(SkillTypeLabel1:GetText())
            "#,
            )
            .eval()
            .expect("lecture de la premiere ligne de competence");
        assert_eq!(en_tete, "Armes", "l'en-tete de categorie ne s'affiche pas");
        assert_eq!(nom, "Dagues", "la ligne s'intitule encore « Learn ... »");
        assert_eq!(rang, "42/75", "le rang de la competence est efface");
    }

    /// Mesurer le Lua ne prouverait que le Lua : ce que le joueur voit est
    /// l'arene. Le test lit donc le texte **exporte**, apres le meme montage
    /// que le systeme de la fiche.
    #[test]
    fn le_rang_de_competence_atteint_l_arene() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = fiche_avec_competences();
        engine
            .lua
            .load(r#"CharacterFrame:Show() CharacterFrame_ShowSubFrame("SkillFrame")"#)
            .exec()
            .expect("ouverture de l'onglet");
        let roots = UiFamily::Character.root_frames();
        let arene = build_widget_arena_from_lua(&engine.lua, &roots);
        let textes: Vec<String> = arene
            .nodes
            .iter()
            .filter(|n| n.visible)
            .filter_map(|n| n.text.clone())
            .collect();
        assert!(
            textes.iter().any(|t| t == "Dagues"),
            "le nom de la competence n'atteint pas l'arene : {textes:?}"
        );
        assert!(
            textes.iter().any(|t| t == "42/75"),
            "le rang de la competence n'atteint pas l'arene"
        );
    }

    /// Replier une categorie doit retirer ses lignes, pas seulement retourner
    /// l'icone `+`/`-` de l'en-tete. Le test passe par le vrai chemin : le
    /// `OnClick` du modele `SkillLabelTemplate`, qui appelle
    /// `CollapseSkillHeader` ; le rafraichissement doit venir de
    /// `SKILL_LINES_CHANGED`, comme dans le client.
    #[test]
    fn replier_une_categorie_retire_ses_lignes() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = fiche_avec_competences();
        // `SkillFrame_UpdateSkills` ne vide pas les lignes inutilisees, il les
        // **cache** : lire leur texte verrait encore « Dagues » apres le
        // pliage. Ce que le joueur voit est l'arene, donc c'est elle qu'on lit.
        let a_l_ecran = |engine: &LuaEngine, cherche: &str| -> bool {
            let arene = build_widget_arena_from_lua(&engine.lua, &UiFamily::Character.root_frames());
            arene
                .nodes
                .iter()
                .any(|n| n.visible && n.text.as_deref() == Some(cherche))
        };

        engine
            .lua
            .load(r#"CharacterFrame:Show() CharacterFrame_ShowSubFrame("SkillFrame")"#)
            .exec()
            .expect("ouverture de l'onglet");
        assert!(
            a_l_ecran(&engine, "Dagues"),
            "la ligne manque avant le pliage",
        );

        let clic = r#"
            local e = SkillTypeLabel1
            e:GetScript("OnClick")(e)
        "#;
        engine.lua.load(clic).exec().expect("clic de pliage");
        assert!(
            !a_l_ecran(&engine, "Dagues"),
            "la categorie repliee affiche toujours ses lignes",
        );
        assert!(
            a_l_ecran(&engine, "Armes"),
            "l'en-tete disparait avec sa section",
        );

        engine.lua.load(clic).exec().expect("clic de depliage");
        assert!(
            a_l_ecran(&engine, "Dagues"),
            "la categorie redeployee ne retrouve pas ses lignes",
        );
    }

    /// Meme defaut que TSK-634, un onglet plus loin : le Lua peut avoir raison
    /// pendant que l'ecran garde l'export de l'ouverture. Ce test fait tourner
    /// le vrai systeme et lit `GuiState`, pas l'etat Lua.
    #[test]
    fn le_pliage_atteint_l_arene_exportee() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        use std::sync::{Arc, RwLock};

        let engine = fiche_avec_competences();
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<quest3d_gui::GuiState>();
        app.init_resource::<crate::net_entities::PlayerStats>();
        app.world_mut().spawn(Window::default());
        let mut registre = UiFamilyRegistry::default();
        registre.set_mode(UiFamily::Character, BagsUiMode::Lua);
        app.insert_resource(registre);
        app.insert_resource(crate::gui_bridge::LuaRuntime(Arc::new(RwLock::new(engine))));
        app.add_systems(Update, sync_lua_character_system);

        let script = |app: &App, code: &str| {
            let runtime = app.world().resource::<crate::gui_bridge::LuaRuntime>();
            let engine = runtime.0.read().expect("VM Lua");
            engine.lua.load(code).exec().expect("script de test");
        };
        let exporte = |app: &App, cherche: &str| -> bool {
            let gui_state = app.world().resource::<quest3d_gui::GuiState>();
            gui_state
                .arena
                .nodes
                .iter()
                .any(|n| n.visible && n.text.as_deref() == Some(cherche))
        };

        script(&app, r#"CharacterFrame:Show() CharacterFrame_ShowSubFrame("SkillFrame")"#);
        app.update();
        assert!(exporte(&app, "Dagues"), "l'onglet ouvert n'exporte rien");

        // Mesure en jeu (run2, 22/09/2026) : le clic vise `SkillTypeLabel1` et
        // c'est `SkillListScrollFrame` qui le recoit. Le hit-test est donc
        // interroge au centre du rectangle resolu de l'en-tete, comme le fait
        // un vrai clic.
        {
            let gui_state = app.world().resource::<quest3d_gui::GuiState>();
            let idx = gui_state
                .arena
                .nodes
                .iter()
                .position(|n| n.name == "SkillTypeLabel1")
                .expect("en-tete absente de l'arene");
            let rect = gui_state.rects[&idx];
            let centre = Vec2::new(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
            let touche = quest3d_gui::input::topmost_widget_at(gui_state, centre)
                .map(|i| gui_state.arena.nodes[i].name.clone());
            assert_eq!(
                touche.as_deref(),
                Some("SkillTypeLabel1"),
                "le clic sur l'en-tete est capte par un autre cadre",
            );
        }

        script(
            &app,
            r#"local e = SkillTypeLabel1 e:GetScript("OnClick")(e)"#,
        );
        app.update();
        assert!(
            !exporte(&app, "Dagues"),
            "l'arene garde la ligne d'une categorie repliee",
        );
    }
}

/// TSK-628 -- l'onglet « Reputation », de l'etat Lua jusqu'a l'arene.
///
/// Le decodage serveur et la construction des lignes ont leurs propres tests
/// (`quest3d-net/src/world/factions.rs`, `src/factions.rs`) ; ici on mesure ce
/// que le joueur voit, et ce que son clic declenche.
#[cfg(test)]
mod tsk628_onglet_reputation {
    use super::*;

    fn en_tete(nom: &str, faction_id: u32, depth: u8) -> quest3d_lua::FactionData {
        quest3d_lua::FactionData {
            faction_id,
            rep_list_id: u32::MAX,
            name: nom.into(),
            // Une en-tete nue reste a zero, donc « Neutre » : le FrameXML
            // indexe `FACTION_BAR_COLORS[standingID]` sans garde, meme pour
            // une ligne sans barre. C'est ce que rend `lignes_de_reputation`.
            standing_id: 4,
            bar_max: 3000,
            is_header: true,
            is_child: depth > 0,
            depth,
            ..Default::default()
        }
    }

    fn fiche_avec_reputations() -> LuaEngine {
        let engine = LuaEngine::new().expect("moteur Lua");
        init_hud_lua(&engine, "wotlk-stock").expect("HUD");
        init_character_lua(&engine, "wotlk-stock").expect("pack Character");
        {
            let mut etat = engine.state.write();
            etat.factions = vec![
                en_tete("Classique", 1118, 0),
                en_tete("Alliance", 469, 1),
                quest3d_lua::FactionData {
                    faction_id: 72,
                    rep_list_id: 72,
                    name: "Hurlevent".into(),
                    description: "La capitale humaine.".into(),
                    standing_id: 5,
                    bar_min: 3000,
                    bar_max: 9000,
                    bar_value: 4200,
                    is_child: true,
                    depth: 2,
                    can_toggle_at_war: true,
                    has_rep: true,
                    ..Default::default()
                },
                quest3d_lua::FactionData {
                    faction_id: 47,
                    rep_list_id: 47,
                    name: "Forgefer".into(),
                    description: "La cite naine.".into(),
                    standing_id: 4,
                    bar_min: 0,
                    bar_max: 3000,
                    bar_value: 1000,
                    is_child: true,
                    depth: 2,
                    can_toggle_at_war: true,
                    has_rep: true,
                    ..Default::default()
                },
            ];
        }
        engine
    }

    /// `ReputationFrame_Update` lit les treize valeurs de `GetFactionInfo` d'un
    /// coup : une valeur de moins et `isWatched` tombait sur `hasRep`. Le test
    /// passe par le vrai chemin -- l'onglet est montre, son `OnShow` rafraichit.
    #[test]
    fn une_ligne_de_reputation_porte_son_nom_et_son_rang() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = fiche_avec_reputations();
        let (en_tete, nom, rang): (String, String, String) = engine
            .lua
            .load(
                r#"
                CharacterFrame:Show()
                CharacterFrame_ShowSubFrame("ReputationFrame")
                return tostring(ReputationBar1FactionName:GetText()),
                       tostring(ReputationBar3FactionName:GetText()),
                       tostring(ReputationBar3ReputationBarFactionStanding:GetText())
            "#,
            )
            .eval()
            .expect("lecture des lignes de reputation");
        assert_eq!(en_tete, "Classique", "l'en-tete de groupe ne s'affiche pas");
        assert_eq!(nom, "Hurlevent");
        assert_eq!(rang, "Friendly", "le rang vient de FACTION_STANDING_LABEL5");
    }

    /// Mesurer le Lua ne prouverait que le Lua : ce que le joueur voit est
    /// l'arene.
    #[test]
    fn le_nom_de_faction_atteint_l_arene() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = fiche_avec_reputations();
        engine
            .lua
            .load(r#"CharacterFrame:Show() CharacterFrame_ShowSubFrame("ReputationFrame")"#)
            .exec()
            .expect("ouverture de l'onglet");
        let arene = build_widget_arena_from_lua(&engine.lua, &UiFamily::Character.root_frames());
        let textes: Vec<String> = arene
            .nodes
            .iter()
            .filter(|n| n.visible)
            .filter_map(|n| n.text.clone())
            .collect();
        assert!(
            textes.iter().any(|t| t == "Hurlevent"),
            "le nom de la faction n'atteint pas l'arene : {textes:?}"
        );
        assert!(
            textes.iter().any(|t| t == "Friendly"),
            "le rang n'atteint pas l'arene"
        );
    }

    /// Le pliage passe par `ExpandOrCollapseButton`, qui appelle
    /// `CollapseFactionHeader` ; le redessin doit venir de `UPDATE_FACTION`,
    /// comme dans le client.
    #[test]
    fn replier_un_groupe_retire_toute_sa_descendance() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = fiche_avec_reputations();
        let a_l_ecran = |engine: &LuaEngine, cherche: &str| -> bool {
            let arene = build_widget_arena_from_lua(&engine.lua, &UiFamily::Character.root_frames());
            arene
                .nodes
                .iter()
                .any(|n| n.visible && n.text.as_deref() == Some(cherche))
        };

        engine
            .lua
            .load(r#"CharacterFrame:Show() CharacterFrame_ShowSubFrame("ReputationFrame")"#)
            .exec()
            .expect("ouverture de l'onglet");
        assert!(a_l_ecran(&engine, "Hurlevent"), "la ligne manque avant le pliage");

        // Replier « Classique », tout en haut : ses petits-enfants doivent
        // partir avec, pas seulement ses enfants directs.
        let clic = r#"
            local b = ReputationBar1ExpandOrCollapseButton
            b:GetScript("OnClick")(b)
        "#;
        engine.lua.load(clic).exec().expect("clic de pliage");
        assert!(
            !a_l_ecran(&engine, "Hurlevent"),
            "le groupe replie affiche toujours ses villes",
        );
        assert!(
            !a_l_ecran(&engine, "Alliance"),
            "le groupe replie affiche toujours son sous-groupe",
        );
        assert!(a_l_ecran(&engine, "Classique"), "l'en-tete part avec sa section");

        engine.lua.load(clic).exec().expect("clic de depliage");
        assert!(
            a_l_ecran(&engine, "Hurlevent"),
            "le groupe redeploye ne retrouve pas ses lignes",
        );
    }

    /// Cocher « en guerre » ne doit pas rester dans l'ecran : sans le paquet,
    /// la prochaine connexion decocherait la case.
    #[test]
    fn la_case_en_guerre_depose_une_demande_pour_le_serveur() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = fiche_avec_reputations();
        engine
            .lua
            .load(
                r#"
                CharacterFrame:Show()
                CharacterFrame_ShowSubFrame("ReputationFrame")
                SetSelectedFaction(3)
                ReputationDetailFrame:Show()
                ReputationFrame_Update()
                local c = ReputationDetailAtWarCheckBox
                c:SetChecked(1)
                c:GetScript("OnClick")(c)
            "#,
            )
            .exec()
            .expect("clic sur la case en guerre");

        let etat = engine.state.read();
        assert!(etat.factions[2].at_war, "la case ne coche pas a l'ecran");
        assert_eq!(
            etat.pending_faction_requests,
            vec![quest3d_lua::FactionRequest::AtWar { rep_list_id: 72, at_war: true }],
            "rien ne part vers le serveur",
        );
    }
}

/// TSK-629 -- l'onglet « Monnaies » (TokenFrame), du moteur Lua jusqu'à l'arène.
#[cfg(test)]
mod tsk629_onglet_monnaies {
    use super::*;

    fn fiche_avec_monnaies() -> LuaEngine {
        let engine = LuaEngine::new().expect("moteur Lua");
        init_hud_lua(&engine, "wotlk-stock").expect("HUD");
        init_character_lua(&engine, "wotlk-stock").expect("pack Character");
        {
            let mut etat = engine.state.write();
            etat.currencies = vec![
                quest3d_lua::CurrencyData {
                    name: "Donjons & Raids".into(),
                    is_header: true,
                    is_expanded: true,
                    ..Default::default()
                },
                quest3d_lua::CurrencyData {
                    name: "Emblème de vaillance".into(),
                    is_header: false,
                    is_expanded: false,
                    is_unused: false,
                    is_watched: false,
                    count: 42,
                    extra_currency_type: 0,
                    icon: "Interface/Icons/Spell_Holy_ProclaimChampion".into(),
                    item_id: 40753,
                },
                quest3d_lua::CurrencyData {
                    name: "Emblème d'héroïsme".into(),
                    is_header: false,
                    is_expanded: false,
                    is_unused: false,
                    is_watched: false,
                    count: 15,
                    extra_currency_type: 0,
                    icon: "Interface/Icons/Spell_Holy_ProclaimChampion_02".into(),
                    item_id: 40752,
                },
            ];
        }
        engine
    }

    #[test]
    fn onglet_monnaies_affiche_les_devises_dans_l_arene() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = fiche_avec_monnaies();
        engine
            .lua
            .load(
                r#"
                CharacterFrame:Show()
                CharacterFrame_ShowSubFrame("TokenFrame")
                TokenFrame_Update()
            "#,
            )
            .exec()
            .expect("ouverture onglet monnaies");

        let arene = build_widget_arena_from_lua(&engine.lua, &UiFamily::Character.root_frames());
        let textes: Vec<String> = arene
            .nodes
            .iter()
            .filter(|n| n.visible)
            .filter_map(|n| n.text.clone())
            .collect();

        assert!(
            textes.iter().any(|t| t == "Donjons & Raids"),
            "l'en-tete de devise n'atteint pas l'arene : {textes:?}"
        );
        assert!(
            textes.iter().any(|t| t == "Emblème de vaillance"),
            "le nom de devise n'atteint pas l'arene : {textes:?}"
        );
        assert!(
            textes.iter().any(|t| t == "42"),
            "le montant de devise n'atteint pas l'arene : {textes:?}"
        );
    }

    /// TSK-1113 : les correctifs du projet passent sur les vrais fichiers (fiche, journal), sans double effet sur
    /// le pack du Mac encore retouche a la main.
    #[test]
    fn tsk1113_correctifs_sur_la_fiche_et_le_journal() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_hud_lua(&engine, "wotlk-stock").expect("HUD");
        init_character_lua(&engine, "wotlk-stock").expect("fiche");
        init_journal_lua(&engine, "wotlk-stock").expect("journal");
        let (onglet1, onglet5, journal, nombre, enveloppe): (String, bool, String, i64, bool) = engine
            .lua
            .load(
                r#"
                local n = 0
                for _, f in ipairs({ QuestLogFrame:GetChildren() }) do
                    if f:GetName() == "QuestLogFrameTab1" then n = n + 1 end
                end
                return CharacterFrameTab1:GetText(), CharacterFrameTab5:IsShown() == true,
                    QuestLogFrameTab2:GetText(), n, Quest3D_Correctifs.QuestLog_Update == QuestLog_Update
            "#,
            )
            .eval()
            .expect("lecture");
        assert_eq!(onglet1, engine.lua.load("return CHARACTER_INFO or 'Personnage'").eval::<String>().unwrap());
        assert!(onglet5, "onglet Monnaies visible");
        assert_eq!((journal.as_str(), nombre, enveloppe), ("Terminées", 1, true), "un seul onglet 1, crochet pose");
    }

    #[test]
    fn clic_sur_onglet_5_active_token_frame() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = fiche_avec_monnaies();
        engine
            .lua
            .load(
                r#"
                CharacterFrame:Show()
                local tab5 = CharacterFrameTab5
                tab5:GetScript("OnClick")(tab5)
            "#,
            )
            .exec()
            .expect("clic sur l'onglet 5");

        let (token_shown, paperdoll_shown): (bool, bool) = engine
            .lua
            .load(
                r#"
                return TokenFrame:IsShown() == true, PaperDollFrame:IsShown() == true
            "#,
            )
            .eval()
            .expect("visibilité des sous-cadres");

        assert!(token_shown, "TokenFrame doit être visible après clic sur Tab5");
        assert!(!paperdoll_shown, "PaperDollFrame doit être masqué après clic sur Tab5");
    }

    #[test]
    fn replier_en_tete_met_a_jour_les_lignes_visibles() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = fiche_avec_monnaies();
        engine
            .lua
            .load(
                r#"
                CharacterFrame:Show()
                CharacterFrame_ShowSubFrame("TokenFrame")
                TokenFrame_Update()
                -- Clic sur la première ligne (l'en-tête "Donjons & Raids")
                local btn = _G["TokenContainerButton1"] or _G["TokenButton1"]
                if btn and btn:GetScript("OnClick") then
                    btn:GetScript("OnClick")(btn)
                else
                    ExpandCurrencyList(1, 0)
                    TokenFrame_Update()
                end
            "#,
            )
            .exec()
            .expect("repli de l'en-tête");

        let size: u32 = engine
            .lua
            .load("return GetCurrencyListSize()")
            .eval()
            .expect("taille de la liste");

        assert_eq!(size, 1, "la liste repliée ne doit contenir que l'en-tête");
    }

}

/// TSK-519 -- la famille GlueXML : les ecrans d'avant-jeu montes depuis les
/// artefacts compiles du client, et non reecrits a la main.
#[cfg(test)]
mod tsk519_famille_glue {
    use super::*;

    /// Ce test ne verifie pas une structure que le harnais aurait lui-meme
    /// batie : il charge la chaine `GlueXML.toc` du client et demande ensuite a
    /// Lua quels cadres existent. Verifie rouge avec l'artefact d'avant TSK-643
    /// (blob `400f5f3802`, 6 911 octets) : les cinq cadres de l'ecran de
    /// connexion manquaient a l'appel.
    #[test]
    fn la_chaine_glue_batit_le_vrai_ecran_de_connexion() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_glue_lua(&engine, "wotlk-stock").expect("famille Glue");

        let manquants: Vec<String> = engine
            .lua
            .load(
                r#"
                local manquants = {}
                for _, nom in ipairs({
                    "GlueParent", "AccountLogin", "AccountLoginUI",
                    "AccountLoginAccountEdit", "AccountLoginPasswordEdit",
                    "AccountLoginLoginButton", "CharacterSelect", "RealmList",
                }) do
                    if not _G[nom] then table.insert(manquants, nom) end
                end
                return manquants
            "#,
            )
            .eval()
            .expect("inventaire des cadres Glue");

        assert!(
            manquants.is_empty(),
            "la chaine Glue ne batit pas ces cadres : {manquants:?}"
        );
    }

    /// TSK-732 : le bouton Options de l'ecran de connexion ouvre
    /// `OptionsSelectFrame`, puis les panneaux video et audio.
    #[test]
    fn tsk732_les_options_de_l_ecran_de_connexion_existent_et_s_ouvrent() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_glue_lua(&engine, "wotlk-stock").expect("famille Glue");
        let bilan: Vec<String> = engine
            .lua
            .load(
                r#"
                local r = {}
                for _, nom in ipairs({"OptionsSelectFrame", "VideoOptionsFrame", "AudioOptionsFrame"}) do
                    if not _G[nom] then table.insert(r, nom .. " : absent") end
                end
                if _G.OptionsSelectFrame then
                    local ok, err = pcall(function() OptionsSelectFrame:Show() end)
                    if not ok then table.insert(r, "Show : " .. tostring(err)) end
                end
                return r
            "#,
            )
            .eval()
            .expect("options Glue");
        assert!(bilan.is_empty(), "options de connexion : {bilan:#?}");
    }

    /// TSK-739 : chaque bouton de menu de l'ecran de connexion s'execute sans
    /// erreur Lua (cadres presents, API du client presente).
    #[test]
    fn tsk739_les_menus_de_l_ecran_de_connexion_s_executent() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_glue_lua(&engine, "wotlk-stock").expect("famille Glue");
        let bilan: Vec<String> = engine
            .lua
            .load(
                r#"
                local r = {}
                for _, nom in ipairs({"OptionsButton", "CinematicsButton1", "CinematicsButton2", "AccountLoginCreditsButton", "TOSAccept", "TOSDecline", "AccountLoginTOSButton"}) do
                    local b = _G[nom]
                    local f = b and b:GetScript("OnClick")
                    if not b then table.insert(r, nom .. " : bouton absent")
                    elseif not f then table.insert(r, nom .. " : sans OnClick")
                    else
                        local ok, err = pcall(f, b)
                        if not ok then table.insert(r, nom .. " : " .. tostring(err):sub(1, 160)) end
                    end
                end
                return r
            "#,
            )
            .eval()
            .expect("menus Glue");
        assert!(bilan.is_empty(), "menus de connexion : {bilan:#?}");
    }

    /// TSK-740 : afficher `MovieFrame` lance la lecture du premier film de la
    /// liste ; la fonction de lecture recoit le chemin du client, et l'arret
    /// (Hide) la coupe.
    #[test]
    fn tsk740_le_cadre_de_cinematique_demande_la_lecture() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_glue_lua(&engine, "wotlk-stock").expect("famille Glue");
        let bilan: Vec<String> = engine
            .lua
            .load(
                r#"
                local r = {}
                local ok, err = pcall(function() MovieFrame:Show() end)
                if not ok then table.insert(r, "Show : " .. tostring(err):sub(1, 200)) end
                local m = __QUEST3D_MOVIE__ or {}
                if not (m.request and tostring(m.request):find("Cinematics")) then
                    table.insert(r, "aucune demande de lecture : " .. tostring(m.request))
                end
                local ok2, err2 = pcall(function() MovieFrame:Hide() end)
                if not ok2 then table.insert(r, "Hide : " .. tostring(err2):sub(1, 200)) end
                if (__QUEST3D_MOVIE__ or {}).request ~= nil then table.insert(r, "demande non retiree a l'arret") end
                return r
            "#,
            )
            .eval()
            .expect("cinematique Glue");
        assert!(bilan.is_empty(), "cinematique : {bilan:#?}");
    }

    /// Le chemin d'entree en jeu : connexion, royaumes, selection. Leur `OnShow`
    /// doit aller au bout — c'est lui qui appelle l'API du client (nom du
    /// royaume, etat du compte, liste des personnages), et chaque fonction
    /// manquante interrompait l'ecran a l'endroit exact de son appel.
    ///
    /// `CharacterCreate` est hors de ce parcours : son `OnShow` enumere les
    /// races et ne peut aboutir sans les DBC `ChrRaces`/`ChrClasses`, que
    /// l'hote ne lit pas encore (voir TSK-519).
    #[test]
    fn les_ecrans_glue_d_entree_passent_leur_onshow() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_glue_lua(&engine, "wotlk-stock").expect("famille Glue");

        let echecs: Vec<String> = engine
            .lua
            .load(
                r#"
                local echecs = {}
                for _, nom in ipairs({
                    "AccountLogin_OnShow", "RealmList_OnShow",
                    "CharacterSelect_OnShow",
                }) do
                    local f = _G[nom]
                    if not f then
                        table.insert(echecs, nom .. " : absente")
                    else
                        local cadre = _G[nom:gsub("_OnShow$", "")]
                        local ok, err = pcall(f, cadre)
                        if not ok then
                            table.insert(echecs, nom .. " : " .. tostring(err))
                        end
                    end
                end
                return echecs
            "#,
            )
            .eval()
            .expect("parcours des OnShow");

        assert!(echecs.is_empty(), "des ecrans Glue s'interrompent : {echecs:#?}");
    }

    /// TSK-519 : l'ecran de connexion de Quest3D porte trois reglages de plus
    /// que celui de WotLK. Ils ne servent a rien s'ils ne partent pas avec la
    /// demande de connexion : ce test suit le chemin complet, de la saisie a
    /// l'etat de l'hote.
    #[test]
    fn la_connexion_emporte_le_serveur_le_port_et_la_provenance_des_assets() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_glue_lua(&engine, "wotlk-stock").expect("famille Glue");

        engine
            .lua
            .load(
                r#"
                AccountLoginAccountEdit:SetText("compte")
                AccountLoginPasswordEdit:SetText("secret")
                Quest3DServerEdit:SetText("logon.turtle-wow.org")
                Quest3DPortEdit:SetText("3784")
                -- Le bouton part de `mpq` (defaut) ; un clic donne le suivant.
                Quest3DPipelineButton_Cycle()
                AccountLogin_Login()
            "#,
            )
            .exec()
            .expect("saisie puis connexion");

        let etat = engine.state.read();
        assert_eq!(etat.server_host, "logon.turtle-wow.org");
        assert_eq!(etat.server_port, "3784");
        assert_eq!(etat.pipeline_mode, "bake", "le clic n'a pas fait tourner le choix");
        assert_eq!(
            etat.pending_login,
            Some(("compte".to_string(), "secret".to_string())),
            "le compte et le mot de passe doivent partir comme avant"
        );
    }

    /// Le defaut compte autant que la saisie : sans reglage sauvegarde, l'ecran
    /// doit s'ouvrir sur `mpq`, la lecture directe du client.
    #[test]
    fn l_ecran_s_ouvre_sur_la_lecture_mpq_par_defaut() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_glue_lua(&engine, "wotlk-stock").expect("famille Glue");

        let mode: String = engine
            .lua
            .load("return Quest3DPipelineButton.mode")
            .eval()
            .expect("mode affiche");
        assert_eq!(mode, "mpq");
    }
}

#[cfg(test)]
mod tsk645_famille_talents {
    use super::*;

    /// La chaine `Blizzard_TalentUI` du client, chargee telle quelle : le test
    /// demande ensuite a Lua ce qui existe, sans rien batir lui-meme. C'est le
    /// point 1 de TSK-645 -- `PlayerTalentFrame` se charge sans erreur.
    #[test]
    fn la_chaine_talents_batit_l_ecran_et_ses_trois_onglets() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_talent_lua(&engine, "wotlk-stock").expect("famille Talents");

        let manquants: Vec<String> = engine
            .lua
            .load(
                r#"
                local manquants = {}
                for _, nom in ipairs({
                    "PlayerTalentFrame", "PlayerTalentFrameTab1",
                    "PlayerTalentFrameTab2", "PlayerTalentFrameTab3",
                    "PlayerTalentFramePointsLeft", "PlayerTalentFrameTitleText",
                    "PlayerTalentFrame_Toggle", "PlayerTalentFrame_Update",
                    "TalentFrame_Update", "TalentFrame_LoadUI",
                }) do
                    if not _G[nom] then table.insert(manquants, nom) end
                end
                return manquants
            "#,
            )
            .eval()
            .expect("inventaire des cadres de talents");

        assert!(
            manquants.is_empty(),
            "la chaine Blizzard_TalentUI ne batit pas ceci : {manquants:?}"
        );
    }
}


#[cfg(test)]
mod tsk645_onload_talents {
    use super::*;

    /// Meme chaine, mais le test ecoute ce que le compilateur imprime quand un
    /// `OnLoad` echoue : les cadres existent toujours, meme quand leur `OnLoad`
    /// s'est interrompu, donc leur seule presence ne prouve rien.
    #[test]
    fn aucun_onload_de_la_famille_talents_ne_s_interrompt() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        // `print` est resolu a l'appel : le remplacer avant le chargement
        // suffit a capturer les echecs signales par `__framexml_fire_onload`.
        engine
            .lua
            .load(
                r#"
                __echecs_onload = {}
                local ancien = print
                print = function(...)
                    local msg = tostring((...))
                    if msg:find("OnLoad en echec", 1, true) then
                        table.insert(__echecs_onload, msg)
                    end
                    return ancien(...)
                end
            "#,
            )
            .exec()
            .expect("interception des messages");

        init_talent_lua(&engine, "wotlk-stock").expect("famille Talents");

        let echecs: Vec<String> = engine
            .lua
            .load("return __echecs_onload")
            .eval()
            .expect("echecs releves");
        assert!(echecs.is_empty(), "des OnLoad s'interrompent : {echecs:#?}");
    }
}

#[cfg(test)]
mod tsk645_arbres_a_l_ecran {
    use super::*;

    /// Les trois arbres du guerrier, lus du client monte sur cette machine.
    /// `None` quand il n'y en a pas : mieux vaut un test neutre qu'un test qui
    /// se prouverait a lui-meme sur des donnees inventees.
    pub(crate) fn arbres_du_guerrier() -> Option<Vec<quest3d_lua::state::TalentTabData>> {
        let dir = crate::world_source::resolve_mpq_client_dir()?;
        let sans_extra: [std::path::PathBuf; 0] = [];
        let mpq = quest3d_mpq::MpqSet::open(&dir, &sans_extra).ok()?;
        let catalogue = crate::talent_catalog::TalentCatalog::from_mpq(&std::sync::Arc::new(mpq))?;
        Some(crate::talent_catalog::arbres_de_la_classe(
            &catalogue,
            1,
            &crate::icon_cache::IconCache::new(),
            &std::collections::HashMap::new(),
        ))
    }

    /// L'ecran des talents rempli des vrais arbres du client : `OnShow` puis
    /// `PlayerTalentFrame_Update` doivent aller au bout, et les trois onglets
    /// porter leur nom et leurs points. Le test ne batit aucun cadre : il lit
    /// ce que le FrameXML a pose apres avoir interroge l'hote.
    #[test]
    fn l_ecran_montre_les_trois_arbres_du_guerrier() {
        let Some(arbres) = arbres_du_guerrier() else {
            eprintln!("aucun client monte : mesure impossible, test neutre");
            return;
        };

        let engine = LuaEngine::new().expect("moteur Lua");
        {
            let mut etat = engine.state.write();
            etat.talent_tabs = arbres;
            etat.unspent_talent_points = 51;
        }
        // Ordre de montage reel, et il compte : `PlayerTalentFrame_OnShow`
        // fait pulser le micro-bouton des talents, ce qui entraine
        // `UpdateMicroButtons` — laquelle demande a la fiche, aux sacs et aux
        // autres panneaux s'ils sont ouverts.
        init_hud_lua(&engine, "wotlk-stock").expect("HUD");
        init_action_bars_lua(&engine, "wotlk-stock").expect("barres d'action");
        init_container_frame_lua(&engine, "wotlk-stock").expect("sacs");
        init_character_lua(&engine, "wotlk-stock").expect("fiche du personnage");
        init_talent_lua(&engine, "wotlk-stock").expect("famille Talents");

        let erreur: Option<String> = engine
            .lua
            .load(
                r#"
                local ok, err = pcall(function()
                    PlayerTalentFrame_OnShow(PlayerTalentFrame)
                    PlayerTalentFrame_Update()
                end)
                if ok then return nil end
                return tostring(err)
            "#,
            )
            .eval()
            .expect("ouverture de l'ecran des talents");
        assert_eq!(erreur, None, "l'ecran des talents s'interrompt");

        let libelles: Vec<String> = engine
            .lua
            .load(
                r#"
                local noms = {}
                for i = 1, 3 do
                    local onglet = _G["PlayerTalentFrameTab" .. i]
                    table.insert(noms, tostring(onglet and onglet:GetText()))
                end
                return noms
            "#,
            )
            .eval()
            .expect("libelles des onglets");
        assert_eq!(
            libelles,
            ["Arms", "Fury", "Protection"],
            "les onglets ne portent pas les noms des arbres du client"
        );
    }
}

#[cfg(test)]
mod menu_de_jeu_libelles {
    use super::*;

    /// Monte seul, le menu de jeu porte les libelles du client.
    #[test]
    fn le_menu_de_jeu_seul_a_ses_libelles() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_game_menu_lua(&engine, "wotlk-stock").expect("menu de jeu");
        let (titre, options): (String, String) = engine
            .lua
            .load("return GameMenuFrameHeaderText and GameMenuFrameHeaderText:GetText() or MAIN_MENU, GameMenuButtonOptions:GetText()")
            .eval()
            .expect("libelles");
        assert_ne!(titre, "MAIN_MENU");
        assert!(!options.is_empty(), "bouton Video sans texte");
    }
}

#[cfg(test)]
mod tsk646_recherche_de_donjons {
    use super::*;

    /// TSK-1185 : PLAYER_FLAGS_CHANGED (absent, ne pas deranger) ne doit plus lever d'erreur dans la
    /// fenetre sociale (`SynchronizeBNetStatus` nil, 91 fois dans les sessions du 9 au 10 novembre).
    #[test]
    fn tsk1185_player_flags_changed_ne_leve_plus_d_erreur() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_social_lua(&engine, "wotlk-stock").expect("famille sociale");
        let (ok, err): (bool, Option<String>) = engine
            .lua
            .load("local ok, e = pcall(FriendsFrame_OnEvent, FriendsFrame, 'PLAYER_FLAGS_CHANGED') return ok, e and tostring(e)")
            .eval()
            .expect("appel");
        assert!(ok, "FriendsFrame_OnEvent(PLAYER_FLAGS_CHANGED) : {err:?}");
    }

    /// TSK-646 : vérifie qu'aucun script `OnLoad` de la famille LFD ne s'interrompt à l'initialisation.
    #[test]
    fn aucun_onload_de_la_famille_lfd_ne_s_interrompt() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        // TSK-654 : comme dans le jeu, la fenetre sociale est montee avant ;
        // ses propres echecs ne sont pas ceux de la famille LFD.
        init_social_lua(&engine, "wotlk-stock").expect("famille sociale");
        engine
            .lua
            .load(
                r#"
                __echecs_onload = {}
                local ancien = print
                print = function(...)
                    local msg = tostring((...))
                    if msg:find("OnLoad en echec", 1, true) then
                        table.insert(__echecs_onload, msg)
                    end
                    return ancien(...)
                end
            "#,
            )
            .exec()
            .expect("interception des messages");

        init_lfd_lua(&engine, "wotlk-stock").expect("famille LFD");

        let echecs: Vec<String> = engine
            .lua
            .load("return __echecs_onload")
            .eval()
            .expect("echecs releves");
        assert!(echecs.is_empty(), "des OnLoad s'interrompent : {echecs:#?}");
    }

    /// TSK-646 : vérifie que le clic sur LFDMicroButton déclenche l'affichage de LFDParentFrame même au niveau 1.
    #[test]
    fn micro_bouton_lfd_ouvre_lfd_parent_frame_au_niveau_1() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        engine.state.write().player.level = 1;
        engine.state.write().player.exists = true;
        init_hud_lua(&engine, "wotlk-stock").expect("HUD");
        init_action_bars_lua(&engine, "wotlk-stock").expect("barres d'action");
        init_lfd_lua(&engine, "wotlk-stock").expect("famille LFD");

        let ouvert: bool = engine
            .lua
            .load(
                r#"
                LFDMicroButton:Click()
                return LFDParentFrame and LFDParentFrame:IsShown() or false
            "#,
            )
            .eval()
            .expect("clic sur LFDMicroButton");
        assert!(ouvert, "LFDParentFrame doit être affiché après clic sur LFDMicroButton dès le niveau 1");
    }

    /// TSK-646 : vérifie la sélection de rôles et l'inscription LFG via les APIs Lua.
    #[test]
    fn selection_roles_et_inscription_lfd() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_lfd_lua(&engine, "wotlk-stock").expect("famille LFD");

        let res: (bool, bool, bool, bool) = engine
            .lua
            .load(
                r#"
                SetLFGRoles(true, false, true, false)
                return GetLFGRoles()
            "#,
            )
            .eval()
            .expect("SetLFGRoles");
        assert_eq!(res, (true, false, true, false));

        // Inscription
        engine
            .lua
            .load(
                r#"
                ClearAllLFGDungeons(1)
                SetLFGDungeon(1, 242)
                JoinLFG(1)
            "#,
            )
            .exec()
            .expect("JoinLFG");

        let state = engine.state.read();
        assert_eq!(state.pending_lfg_join, Some((1, vec![242])));
    }
}


#[cfg(test)]
mod tsk645_api_de_l_ecran {
    use super::*;

    /// L'inventaire complet de ce que la famille des talents appelle en
    /// globale : les 51 noms extraits de `Blizzard_TalentUI.lua`,
    /// `TalentFrameBase.lua`, `TalentFrameTemplates.lua` et
    /// `MainMenuBarMicroButtons.lua` (dont l'ecran declenche la mise a jour).
    /// Mesurer d'un coup evite de decouvrir les manques un echec a la fois.
    #[test]
    fn toute_l_api_appelee_par_l_ecran_existe() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_hud_lua(&engine, "wotlk-stock").expect("HUD");
        init_action_bars_lua(&engine, "wotlk-stock").expect("barres d'action");
        init_character_lua(&engine, "wotlk-stock").expect("fiche du personnage");
        init_talent_lua(&engine, "wotlk-stock").expect("famille Talents");

        let absents: Vec<String> = engine
            .lua
            .load(
                r#"
                local absents = {}
                for _, nom in ipairs({
                    "AddPreviewTalentPoints", "CanShowAchievementUI",
                    "GetActiveTalentGroup", "GetBindingKey", "GetCVarBool",
                    "GetGroupPreviewTalentPointsSpent", "GetNumTalentGroups",
                    "GetNumTalentTabs", "GetNumTalents", "GetTalentInfo",
                    "GetTalentLink", "GetTalentPrereqs", "GetTalentTabInfo",
                    "GetUnspentTalentPoints", "GlyphFrame_LoadUI",
                    "GlyphFrame_Update", "HasCompletedAnyAchievement",
                    "HideUIPanel", "IsBagOpen", "IsCurrentSpell",
                    "IsModifiedClick", "LearnPreviewTalents", "LearnTalent",
                    "MainMenuBar_ToPlayerArt", "PVPFrame_IsJustBG",
                    "PVPMicroButton_SetNormal", "PVPMicroButton_SetPushed",
                    "PanelTemplates_GetSelectedTab", "PanelTemplates_GetTabWidth",
                    "PanelTemplates_SetNumTabs", "PanelTemplates_SetTab",
                    "PanelTemplates_TabResize", "PanelTemplates_UpdateTabs",
                    "PlaySound", "ResetGroupPreviewTalentPoints",
                    "SetActiveTalentGroup", "SetButtonPulse", "SetCVar",
                    "SetDesaturation", "SetItemButtonDesaturated",
                    "SetItemButtonTexture", "SetPortraitTexture", "ShowUIPanel",
                    "StaticPopup_Show", "UIFrameFlash", "UIFrameFlashStop",
                    "UnitLevel", "UnitName",
                }) do
                    if type(_G[nom]) ~= "function" then table.insert(absents, nom) end
                end
                return absents
            "#,
            )
            .eval()
            .expect("inventaire de l'API");

        assert!(absents.is_empty(), "l'ecran des talents appelle ces absentes : {absents:?}");
    }
}

#[cfg(test)]
mod tsk645_micro_bouton_des_talents {
    use super::tsk645_arbres_a_l_ecran::arbres_du_guerrier;
    use super::*;

    /// Point 2 de TSK-645 : le micro-bouton ouvre et referme l'ecran. Le test
    /// passe par le script du bouton, pas par `ToggleTalentFrame` : c'est le
    /// chemin du clic en jeu qui doit marcher, pas la fonction seule.
    #[test]
    fn le_micro_bouton_bascule_l_ecran_des_talents() {
        let Some(arbres) = arbres_du_guerrier() else {
            eprintln!("aucun client monte : mesure impossible, test neutre");
            return;
        };
        let engine = LuaEngine::new().expect("moteur Lua");
        // Sous le niveau 10, `ToggleTalentFrame` renonce sans rien ouvrir :
        // sans personnage assez avance, le test ne mesurerait que ce refus.
        engine.state.write().player.level = 80;
        // Et sans arbres, l'ecran s'ouvrirait sur l'onglet des glyphes : le
        // second clic ne le refermerait pas, faute d'onglet de talents choisi.
        engine.state.write().talent_tabs = arbres;
        init_hud_lua(&engine, "wotlk-stock").expect("HUD");
        init_action_bars_lua(&engine, "wotlk-stock").expect("barres d'action");
        init_container_frame_lua(&engine, "wotlk-stock").expect("sacs");
        init_character_lua(&engine, "wotlk-stock").expect("fiche du personnage");
        init_talent_lua(&engine, "wotlk-stock").expect("famille Talents");

        let (ouvert, referme, erreur): (bool, bool, String) = engine
            .lua
            .load(
                r#"
                local clic = TalentMicroButton:GetScript("OnClick")
                if not clic then return false, false, "TalentMicroButton sans OnClick" end
                local ok, err = pcall(clic, TalentMicroButton, "LeftButton")
                if not ok then return false, false, tostring(err) end
                local ouvert = PlayerTalentFrame:IsShown()
                local ok2, err2 = pcall(clic, TalentMicroButton, "LeftButton")
                if not ok2 then return ouvert, false, tostring(err2) end
                return ouvert, not PlayerTalentFrame:IsShown(), ""
            "#,
            )
            .eval()
            .expect("clic sur le micro-bouton des talents");

        assert_eq!(erreur, "", "le clic s'interrompt");
        assert!(ouvert, "le premier clic n'ouvre pas l'ecran des talents");
        assert!(referme, "le second clic ne le referme pas");
    }

    /// TSK-676 : sous le niveau 10, le micro-bouton des talents se dessine
    /// desactive, et au-dessus il ouvre l'ecran.
    ///
    /// L'arene est composee comme en jeu sous `--ui-lua` : HUD natif de base,
    /// puis les familles Lua dans l'ordre de `hud_native`. Mesure d'origine :
    /// le clic atteignait le bouton et `ToggleTalentFrame` refusait a raison
    /// (personnages du compte de 1 a 3), mais `Disable()` ne changeait rien a
    /// l'ecran -- le bouton gardait sa texture normale, et le refus passait
    /// pour un clic perdu.
    /// TSK-1107 : memoire du Lua une fois l'interface de jeu montee, rapportee au nombre de cadres.
    /// Mesure de reference du partage des methodes de cadre (le telephone mourait par manque de
    /// memoire, ~1 Go dans `create_function` d'apres heapprofd). Le plafond suit la mesure.
    #[test]
    fn tsk1107_memoire_lua_de_l_interface_de_jeu() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let (engine, _, _) = arene_en_jeu(20);
        engine.lua.gc_collect().expect("gc");
        engine.lua.gc_collect().expect("gc");
        let octets = engine.lua.used_memory();
        let cadres: usize = engine
            .lua
            .load("local t = rawget(_G, '__QUEST3D_CADRES_ORDONNES__') return t and #t or 0")
            .eval()
            .expect("cadres");
        let par_cadre = octets / cadres.max(1);
        eprintln!("[TSK-1107] Lua : {} Mo pour {cadres} cadres, {par_cadre} octets par cadre", octets / (1 << 20));
        assert!(cadres > 500, "l'interface de jeu compte des centaines de cadres ({cadres})");
        assert!(par_cadre < PLAFOND_PAR_CADRE, "{par_cadre} octets par cadre (plafond {PLAFOND_PAR_CADRE})");
    }
    // Mesure du 2026-11-06 : 63 470 octets par cadre avant le partage des methodes, 33 033 apres.
    const PLAFOND_PAR_CADRE: usize = 40_000;

    fn arene_en_jeu(niveau: u32) -> (LuaEngine, GuiState, Rect) {
        let engine = LuaEngine::new().expect("moteur Lua");
        engine.state.write().player.level = niveau;
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("chargeur");
        let screen = Rect { x: 0.0, y: 0.0, w: 1920.0, h: 1080.0 };
        let mut gui_state = GuiState::default();
        let xml = crate::hud_native::HUD_FRAMEXML.to_string();
        gui_state.load(quest3d_gui::parser::parse_framexml(&xml), screen);
        for famille in [
            UiFamily::Bags, UiFamily::PlayerFrame, UiFamily::TargetFrame, UiFamily::CastingBar,
            UiFamily::ActionBars, UiFamily::VideoOptions, UiFamily::Character, UiFamily::Talents,
        ] {
            init_ui_family(&engine, famille, "wotlk-stock").expect("famille initialisee");
            mount_ui_family(&engine.lua, &mut gui_state, famille, screen).expect("famille montee");
        }
        engine.lua.load("UpdateMicroButtons()").exec().expect("UpdateMicroButtons");
        let roots = UiFamily::ActionBars.root_frames();
        let sub = build_widget_arena_from_lua(&engine.lua, &roots);
        merge_lua_sub_arena_into_gui_state(&mut gui_state, sub, &roots, screen);
        (engine, gui_state, screen)
    }

    /// Clique au centre du bouton, par le hit-test puis la voie du pont, et
    /// rend l'etat de l'ecran des talents cote Lua.
    fn cliquer_le_micro_bouton(engine: &LuaEngine, gui_state: &GuiState) -> bool {
        let idx = *gui_state.arena.by_name.get("TalentMicroButton").expect("bouton");
        let r = *gui_state.rects.get(&idx).expect("bouton sans rectangle");
        let centre = bevy::prelude::Vec2::new(r.x + r.w / 2.0, r.y + r.h / 2.0);
        assert_eq!(
            quest3d_gui::topmost_widget_at(gui_state, centre),
            Some(idx),
            "le clic au centre doit atteindre le micro-bouton"
        );
        let inline = gui_state.arena.nodes[idx].scripts.get("OnClick").cloned();
        let bouton = engine.lua.create_string("LeftButton").unwrap();
        engine
            .fire_frame_script_with_args(
                "TalentMicroButton",
                "OnClick",
                LuaMultiValue::from_vec(vec![LuaValue::String(bouton)]),
                inline.as_deref(),
            )
            .expect("OnClick du micro-bouton");
        engine
            .lua
            .load("return PlayerTalentFrame:IsShown() and true or false")
            .eval()
            .unwrap()
    }

    fn visible(gui_state: &GuiState, nom: &str) -> bool {
        let idx = *gui_state.arena.by_name.get(nom).unwrap_or_else(|| panic!("{nom} absent"));
        gui_state.arena.is_visible(idx)
    }

    #[test]
    fn sous_le_niveau_10_le_micro_bouton_est_dessine_desactive() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let (engine, gui_state, _) = arene_en_jeu(3);
        assert!(
            !visible(&gui_state, "TalentMicroButtonNormalTexture"),
            "desactive, le bouton ne doit plus montrer sa texture normale"
        );
        assert!(
            visible(&gui_state, "TalentMicroButtonDisabledTexture"),
            "desactive, le bouton doit montrer sa texture grisee"
        );
        assert!(
            !cliquer_le_micro_bouton(&engine, &gui_state),
            "sous le niveau 10, le client refuse d'ouvrir l'ecran (SHOW_TALENT_LEVEL)"
        );
    }

    #[test]
    fn au_dessus_du_niveau_10_le_micro_bouton_ouvre_l_ecran() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let (engine, gui_state, _) = arene_en_jeu(80);
        assert!(visible(&gui_state, "TalentMicroButtonNormalTexture"), "actif : texture normale");
        assert!(!visible(&gui_state, "TalentMicroButtonDisabledTexture"), "actif : pas de grise");
        assert!(cliquer_le_micro_bouton(&engine, &gui_state), "le clic ouvre l'ecran des talents");
    }
}

#[cfg(test)]
mod tsk645_branchement_au_jeu {
    use super::*;
    use std::sync::{Arc, RwLock};

    /// L'application telle qu'elle tourne en jeu, reduite a ce que le systeme
    /// des talents lit : le registre en Lua, le moteur avec la famille montee,
    /// la classe du personnage et ce que le serveur a dit des talents.
    fn application(talents: crate::talent_catalog::PlayerTalents) -> App {
        let engine = LuaEngine::new().expect("moteur Lua");
        engine.state.write().player.level = 80;
        init_hud_lua(&engine, "wotlk-stock").expect("HUD");
        init_action_bars_lua(&engine, "wotlk-stock").expect("barres d'action");
        init_container_frame_lua(&engine, "wotlk-stock").expect("sacs");
        init_character_lua(&engine, "wotlk-stock").expect("fiche du personnage");
        init_talent_lua(&engine, "wotlk-stock").expect("famille Talents");

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<quest3d_gui::GuiState>();
        app.init_resource::<crate::icon_cache::IconCache>();
        app.init_resource::<crate::net_movement::LocalPlayerAppearance>();
        app.world_mut().spawn(Window::default());
        // Guerrier : ses trois arbres servent de mesure dans tout TSK-645.
        app.world_mut().resource_mut::<crate::net_movement::LocalPlayerAppearance>().class = 1;
        app.insert_resource(talents);

        let mut registre = UiFamilyRegistry::default();
        registre.set_mode(UiFamily::Talents, BagsUiMode::Lua);
        app.insert_resource(registre);
        app.insert_resource(crate::gui_bridge::LuaRuntime(Arc::new(RwLock::new(engine))));
        app.add_systems(Update, sync_lua_talent_system);
        app
    }

    fn etat(app: &App) -> quest3d_lua::state::LuaGameState {
        let runtime = app.world().resource::<crate::gui_bridge::LuaRuntime>();
        let engine = runtime.0.read().expect("VM Lua");
        let lu = engine.state.read();
        lu.clone()
    }

    fn script(app: &App, code: &str) {
        let runtime = app.world().resource::<crate::gui_bridge::LuaRuntime>();
        let engine = runtime.0.read().expect("VM Lua");
        engine.lua.load(code).exec().expect("script de test");
    }

    /// TSK-1068 : arbre ouvert, la liste a une portee de defilement (onze rangees dans 332 px) et la
    /// barre la montre ; defiler deplace bien les rangees du bas dans la fenetre.
    #[test]
    fn tsk1068_l_arbre_des_talents_defile() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let mut app = application(crate::talent_catalog::PlayerTalents { unspent_points: 51, num_groups: 1, active_group: 1, ..Default::default() });
        app.update();
        if etat(&app).talent_tabs.is_empty() {
            eprintln!("aucun client monte : mesure impossible, test neutre");
            return;
        }
        script(&app, "ShowUIPanel(PlayerTalentFrame) if not PlayerTalentFrame:IsShown() then PlayerTalentFrame:Show() end");
        app.update();
        app.update();
        let lire = |app: &App| -> (f32, bool) {
            let runtime = app.world().resource::<crate::gui_bridge::LuaRuntime>();
            let engine = runtime.0.read().unwrap();
            engine.lua.load("return PlayerTalentFrameScrollFrame:GetVerticalScrollRange(), PlayerTalentFrameScrollFrameScrollBar:IsShown()").eval().unwrap()
        };
        let (plage, barre) = lire(&app);
        assert!(plage > 50.0, "portee de defilement : {plage}");
        assert!(barre, "barre de defilement montree");
        script(&app, "PlayerTalentFrameScrollFrameScrollBar:SetValue(PlayerTalentFrameScrollFrame:GetVerticalScrollRange())");
        app.update();
        let v: f32 = {
            let runtime = app.world().resource::<crate::gui_bridge::LuaRuntime>();
            let engine = runtime.0.read().unwrap();
            engine.lua.load("return PlayerTalentFrameScrollFrame:GetVerticalScroll()").eval().unwrap()
        };
        assert!((v - plage).abs() < 1.0, "defilement jusqu'en bas : {v} sur {plage}");
    }

    /// Point 3 de TSK-645 : sans ce systeme, l'ecran monte mais reste vide --
    /// le FrameXML ne lit que `talent_tabs`, que rien ne remplissait en jeu.
    /// Le test fait tourner le vrai systeme et lit l'etat, pas le catalogue.
    #[test]
    fn le_systeme_remplit_les_arbres_depuis_le_client() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let mut app = application(crate::talent_catalog::PlayerTalents {
            unspent_points: 51,
            num_groups: 1,
            active_group: 1,
            ..Default::default()
        });
        app.update();

        let lu = etat(&app);
        if lu.talent_tabs.is_empty() {
            eprintln!("aucun client monte : mesure impossible, test neutre");
            return;
        }
        assert_eq!(lu.talent_tabs.len(), 3, "le guerrier a trois arbres");
        assert_eq!(lu.unspent_talent_points, 51);
        assert!(lu.talent_tabs[0].talents.iter().all(|t| t.current_rank == 0));
    }

    /// Le rang confirme par le serveur doit arriver jusqu'a la case de la
    /// grille : c'est lui que l'ecran affiche « 3/5 ».
    #[test]
    fn un_rang_appris_du_serveur_atteint_la_grille() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        // Premier passage sans rien d'appris, pour connaitre un id de talent
        // reel plutot que d'en inventer un.
        let mut app = application(crate::talent_catalog::PlayerTalents::default());
        app.update();
        let lu = etat(&app);
        let Some(premier) = lu.talent_tabs.first().and_then(|t| t.talents.first()).cloned() else {
            eprintln!("aucun client monte : mesure impossible, test neutre");
            return;
        };

        let mut appris = std::collections::HashMap::new();
        appris.insert(premier.id, 2);
        let mut app = application(crate::talent_catalog::PlayerTalents {
            learned_ranks: appris,
            unspent_points: 49,
            num_groups: 1,
            active_group: 1,
            ..Default::default()
        });
        app.update();

        let lu = etat(&app);
        let case = lu.talent_tabs[0]
            .talents
            .iter()
            .find(|t| t.id == premier.id)
            .expect("le talent reste dans la grille");
        assert_eq!(case.current_rank, 2);
        assert_eq!(case.preview_rank, 2, "l'apercu part du rang appris");
    }

    /// Hors connexion, une demande d'apprentissage ne part pas -- et ne doit
    /// donc pas disparaitre : la vider quand meme effacerait le point clique
    /// sans que rien ne soit appris.
    #[test]
    fn une_demande_non_envoyee_reste_en_file() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let mut app = application(crate::talent_catalog::PlayerTalents::default());
        app.update();
        {
            let runtime = app.world().resource::<crate::gui_bridge::LuaRuntime>();
            let engine = runtime.0.read().expect("VM Lua");
            engine.state.write().pending_learn_talents.push((1234, 1));
        }
        app.update();

        assert_eq!(etat(&app).pending_learn_talents, vec![(1234, 1)]);
    }

    /// L'ecran ouvert doit se retrouver dans l'arene : c'est elle que le
    /// rendu lit. Le test passe par `ToggleTalentFrame`, le chemin du jeu.
    #[test]
    fn l_ecran_ouvert_ressort_dans_l_arene() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let mut app = application(crate::talent_catalog::PlayerTalents {
            unspent_points: 51,
            num_groups: 1,
            active_group: 1,
            ..Default::default()
        });
        app.update();
        if etat(&app).talent_tabs.is_empty() {
            eprintln!("aucun client monte : mesure impossible, test neutre");
            return;
        }

        script(&app, "ToggleTalentFrame()");
        app.update();

        let gui_state = app.world().resource::<quest3d_gui::GuiState>();
        let cadre = gui_state
            .arena
            .nodes
            .iter()
            .find(|n| n.name == "PlayerTalentFrame")
            .expect("l'ecran des talents n'est pas dans l'arene");
        assert!(cadre.visible, "l'ecran est dans l'arene mais invisible");
    }
}

#[cfg(test)]
mod tsk645_infobulle_de_talent {
    use super::tsk645_arbres_a_l_ecran::arbres_du_guerrier;
    use super::*;

    /// Point 4 de TSK-645 : le survol d'une icone de talent. Le test passe par
    /// le `OnEnter` du bouton, pas par `GameTooltip:SetTalent` : c'est le
    /// chemin du survol en jeu qui doit marcher.
    #[test]
    fn le_survol_d_un_talent_remplit_l_infobulle() {
        let Some(arbres) = arbres_du_guerrier() else {
            eprintln!("aucun client monte : mesure impossible, test neutre");
            return;
        };
        let premier = arbres[0].talents[0].clone();
        let engine = LuaEngine::new().expect("moteur Lua");
        engine.state.write().player.level = 80;
        engine.state.write().talent_tabs = arbres;
        init_hud_lua(&engine, "wotlk-stock").expect("HUD");
        init_action_bars_lua(&engine, "wotlk-stock").expect("barres d'action");
        init_container_frame_lua(&engine, "wotlk-stock").expect("sacs");
        init_character_lua(&engine, "wotlk-stock").expect("fiche du personnage");
        init_talent_lua(&engine, "wotlk-stock").expect("famille Talents");

        let (lignes, erreur): (Vec<String>, String) = engine
            .lua
            .load(
                r#"
                ToggleTalentFrame()
                local bouton = _G["PlayerTalentFrameTalent1"]
                if not bouton then return {}, "PlayerTalentFrameTalent1 absent" end
                local survol = bouton:GetScript("OnEnter")
                if not survol then return {}, "le bouton n'a pas d'OnEnter" end
                local ok, err = pcall(survol, bouton)
                if not ok then return {}, tostring(err) end
                local lignes = {}
                for _, ligne in ipairs(GameTooltip.lines or {}) do
                    table.insert(lignes, ligne.text)
                end
                return lignes, ""
            "#,
            )
            .eval()
            .expect("survol d'une icone de talent");

        assert_eq!(erreur, "", "le survol s'interrompt");
        assert!(!lignes.is_empty(), "l'infobulle reste vide au survol");
        assert_eq!(lignes[0], premier.name, "la premiere ligne doit etre le nom du talent");
        assert!(
            lignes.iter().any(|l| l.contains(&format!("/{}", premier.max_rank))),
            "le rang n'est pas dans l'infobulle : {lignes:?}"
        );
        assert!(
            lignes.iter().any(|l| l.len() > premier.name.len() + 10),
            "aucune description de rang : {lignes:?}"
        );
    }
}

#[cfg(test)]
mod tsk648_proposition_de_donjon {
    use super::*;

    /// La proposition de donjon s'affichait des la connexion, etiree sur tout
    /// l'ecran et impossible a fermer : `LFDDungeonReadyDialog` et
    /// `LFDDungeonReadyStatus` etaient montes comme racines, alors que le
    /// `Hide()` du XML n'est pose que sur leur parent `LFDDungeonReadyPopup`.
    /// Au repos, rien de la proposition ne doit ressortir visible dans l'arene.
    #[test]
    fn la_proposition_de_donjon_reste_invisible_au_repos() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_lfd_lua(&engine, "wotlk-stock").expect("famille LFD");

        let screen = Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 };
        let mut gui_state = quest3d_gui::GuiState::default();
        let roots = UiFamily::LFD.root_frames();
        let sub_arena = build_widget_arena_from_lua(&engine.lua, &roots);
        merge_lua_sub_arena_into_gui_state(&mut gui_state, sub_arena, &roots, screen);

        let visibles: Vec<&str> = gui_state
            .arena
            .nodes
            .iter()
            .enumerate()
            .filter(|(idx, n)| n.name.starts_with("LFDDungeonReady") && gui_state.arena.is_visible(*idx))
            .map(|(_, n)| n.name.as_str())
            .collect();
        assert!(visibles.is_empty(), "la proposition de donjon sort visible au repos : {visibles:#?}");
    }
}

#[cfg(test)]
mod tsk647_glyphes_et_double_specialisation {
    use super::*;

    #[test]
    fn onglet_glyphes_et_infobulle_dans_blizzard_glyph_ui() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        engine.state.write().player.level = 80;
        engine.state.write().glyph_sockets[0] = quest3d_lua::state::GlyphSocketData {
            enabled: true,
            glyph_type: 1, // Major
            spell_id: Some(58098),
            icon: Some("Interface\\Icons\\Spell_Holy_GlyphOfHolyLight".into()),
            name: Some("Glyphe de lumière sacrée".into()),
            tooltip: Some("Votre Lumière sacrée rend des points de vie à 5 cibles supplémentaires.".into()),
        };

        init_hud_lua(&engine, "wotlk-stock").expect("HUD");
        init_action_bars_lua(&engine, "wotlk-stock").expect("barres d'action");
        init_container_frame_lua(&engine, "wotlk-stock").expect("sacs");
        init_character_lua(&engine, "wotlk-stock").expect("fiche du personnage");
        init_talent_lua(&engine, "wotlk-stock").expect("famille Talents");

        let (enabled, g_type, spell_id, icon): (bool, u32, Option<u32>, Option<String>) = engine
            .lua
            .load("return GetGlyphSocketInfo(1, 1)")
            .eval()
            .expect("GetGlyphSocketInfo");

        assert!(enabled);
        assert_eq!(g_type, 1);
        assert_eq!(spell_id, Some(58098));
        assert_eq!(icon.as_deref(), Some("Interface\\Icons\\Spell_Holy_GlyphOfHolyLight"));

        let link: Option<String> = engine
            .lua
            .load("return GetGlyphLink(1, 1)")
            .eval()
            .expect("GetGlyphLink");
        assert_eq!(link.as_deref(), Some("|cff71d5ff|Hspell:58098|h[Glyphe de lumière sacrée]|h|r"));

        // Infobulle de glyphe
        let (lignes, err): (Vec<String>, String) = engine
            .lua
            .load(
                r#"
                local ok, res = pcall(function()
                    GameTooltip:ClearLines()
                    GameTooltip:SetGlyph(1, 1)
                    local t = {}
                    for _, l in ipairs(GameTooltip.lines or {}) do
                        table.insert(t, l.text)
                    end
                    return t
                end)
                if not ok then return {}, tostring(res) end
                return res, ""
            "#,
            )
            .eval()
            .expect("SetGlyph evaluation");

        assert_eq!(err, "");
        assert!(!lignes.is_empty(), "l'infobulle de glyphe ne doit pas être vide");
        assert_eq!(lignes[0], "Glyphe de lumière sacrée");
        assert!(lignes.iter().any(|l| l.contains("Glyphe majeur")));
    }

    #[test]
    fn changement_de_specialisation_met_la_demande_en_file() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        engine.state.write().num_talent_groups = 2;
        engine.state.write().active_talent_group = 1;

        init_hud_lua(&engine, "wotlk-stock").expect("HUD");
        init_action_bars_lua(&engine, "wotlk-stock").expect("barres d'action");
        init_character_lua(&engine, "wotlk-stock").expect("fiche");
        init_talent_lua(&engine, "wotlk-stock").expect("famille Talents");

        engine
            .lua
            .load("SetActiveTalentGroup(2)")
            .exec()
            .expect("SetActiveTalentGroup");

        assert_eq!(engine.state.read().pending_talent_group, Some(2));
    }

    /// Le changement de spe part en sort, pas en opcode. Le sort choisi doit
    /// rester celui que le FrameXML designe lui-meme : le lire depuis le Lua
    /// charge, plutot que de repeter la constante, fait echouer le test si le
    /// profil d'interface change d'avis.
    #[test]
    fn les_sorts_d_activation_suivent_le_framexml() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_hud_lua(&engine, "wotlk-stock").expect("HUD");
        init_action_bars_lua(&engine, "wotlk-stock").expect("barres d'action");
        init_character_lua(&engine, "wotlk-stock").expect("fiche");
        init_talent_lua(&engine, "wotlk-stock").expect("famille Talents");

        let depuis_le_framexml: Vec<u32> = engine
            .lua
            .load("return TALENT_ACTIVATION_SPELLS")
            .eval()
            .expect("TALENT_ACTIVATION_SPELLS");
        assert_eq!(depuis_le_framexml, SORTS_D_ACTIVATION_DE_SPE.to_vec());
    }
}


#[cfg(test)]
mod tsk658_onglets_du_marchand {
    use super::*;

    /// Le journal du run du 2026-09-23 portait « OnLoad en echec pour
    /// MerchantFrame : [...]:128: attempt to index field '?' (a nil value) ».
    /// Le test ecoute la meme sortie que le run, et verifie ensuite que les
    /// textures reclamees par `PanelTemplates_SelectTab` existent : sans le
    /// gabarit des onglets, elles sont nil et l'`OnLoad` s'arrete la.
    #[test]
    fn l_onload_du_marchand_va_au_bout() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        engine
            .lua
            .load(
                r#"
                __echecs_onload = {}
                local ancien = print
                print = function(...)
                    local msg = tostring((...))
                    if msg:find("OnLoad en echec", 1, true) then
                        table.insert(__echecs_onload, msg)
                    end
                    return ancien(...)
                end
            "#,
            )
            .exec()
            .expect("interception des messages");

        // Comme `init_ui_family` : sans ce hook, chaque `.xml.lua` saute le
        // chargement de son `.lua` compagnon et le test mesurerait un
        // environnement que le jeu ne connait pas.
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("hook de chargement");
        init_action_bars_lua(&engine, "wotlk-stock").expect("famille ActionBars");

        let echecs: Vec<String> = engine
            .lua
            .load("return __echecs_onload")
            .eval()
            .expect("echecs releves");
        let du_marchand: Vec<&String> = echecs
            .iter()
            .filter(|m| m.contains("Merchant"))
            .collect();
        assert!(
            du_marchand.is_empty(),
            "des OnLoad du marchand s'interrompent : {du_marchand:#?}"
        );

        // Les trois textures que `PanelTemplates_SelectTab` masque et remontre
        // (`UIPanelTemplates.lua:128`), plus le libelle qu'il repositionne.
        let manquantes: Vec<String> = engine
            .lua
            .load(
                r#"
                local manquantes = {}
                for _, onglet in ipairs({"MerchantFrameTab1", "MerchantFrameTab2"}) do
                    for _, suffixe in ipairs({"Left", "Middle", "Right", "Text"}) do
                        if not _G[onglet .. suffixe] then
                            table.insert(manquantes, onglet .. suffixe)
                        end
                    end
                end
                return manquantes
            "#,
            )
            .eval()
            .expect("inventaire des textures d'onglet");
        assert!(
            manquantes.is_empty(),
            "le gabarit des onglets ne pose pas ceci : {manquantes:?}"
        );
    }
}

#[cfg(test)]
mod tsk660_fenetres_modales {
    use super::*;

    /// `StaticPopup_Hide` balaie `_G["StaticPopup"..index]` de 1 a
    /// `STATICPOPUP_NUMDIALOGS` sans garde (`StaticPopup.lua:3285`). Le run du
    /// 2026-09-23 y mourait a chaque `PLAYER_ALIVE`, entrainant tout le relais
    /// d'evenement du cadre du joueur. Le test appelle la fonction reelle, pas
    /// un inventaire des cadres : c'est l'appel qui echouait.
    #[test]
    fn masquer_une_fenetre_modale_n_interrompt_plus_l_evenement() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_talent_lua(&engine, "wotlk-stock").expect("famille Talents");

        let nombre: i32 = engine
            .lua
            .load("return STATICPOPUP_NUMDIALOGS or 0")
            .eval()
            .expect("STATICPOPUP_NUMDIALOGS");
        assert!(nombre > 0, "StaticPopup.lua n'est pas charge");

        // Les deux masquages que `UIParent.lua:495` enchaine sur PLAYER_ALIVE.
        engine
            .lua
            .load(
                r#"
                StaticPopup_Hide("DEATH")
                StaticPopup_Hide("RESURRECT_NO_SICKNESS")
            "#,
            )
            .exec()
            .expect("StaticPopup_Hide sur les deux modales de la mort");
    }
}

#[cfg(test)]
mod tsk659_experience_coupee {
    use super::*;

    /// Deux mesures, pas une : d'abord que le FrameXML appelle vraiment
    /// `IsXPUserDisabled` (sinon le test se prouverait a lui-meme), ensuite que
    /// l'appel aboutit dans un moteur neuf. Le run du 2026-09-23 echouait sur
    /// `ReputationFrame.lua:399` a chaque `UPDATE_FACTION`.
    #[test]
    fn les_appelants_du_framexml_trouvent_la_fonction() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        // TSK-1117 : le pack trouve (installe ou calcule depuis le client), pas un chemin fixe.
        let pack = crate::chemins::packs_d_interface("wotlk-stock").into_iter().find(|p| p.join("Interface").est_dossier()).expect("pack");
        let racine = pack.join("Interface/FrameXML");
        let appelants: Vec<&str> = ["ReputationFrame.lua", "MainMenuBar.lua"]
            .into_iter()
            .filter(|f| {
                quest3d_plateforme::fs::read_to_string(racine.join(f))
                    .map(|c| c.contains("IsXPUserDisabled()"))
                    .unwrap_or(false)
            })
            .collect();
        assert_eq!(
            appelants.len(),
            2,
            "les appelants attendus ont bouge : {appelants:?}"
        );

        let engine = LuaEngine::new().expect("moteur Lua");
        let coupee: bool = engine
            .lua
            .load("return IsXPUserDisabled()")
            .eval()
            .expect("IsXPUserDisabled doit exister avant tout chargement de famille");
        assert!(
            !coupee,
            "faute de PLAYER_FLAGS_NO_XP_GAIN lu du serveur, la reponse est « non coupe »"
        );
    }
}

#[cfg(test)]
mod tsk653_textes_enroules {
    use super::*;

    /// Mesure du 2026-09-23, sur l'ecran de recherche de donjon.
    ///
    /// Le XML d'origine (`LFDFrame.xml:1106`, lu dans `patch-enUS-3.MPQ`) donne
    /// a `$parentDescription` un `<AbsDimension x="280" y="0"/>` : largeur
    /// imposee, hauteur libre. Le test verifie les deux consequences, sur la
    /// geometrie resolue et non sur l'apparence du texte :
    ///
    /// 1. la largeur arrive jusqu'a l'arene (le rendu n'enroule qu'au-dessus
    ///    de 1, `render.rs`) ;
    /// 2. le voisin ancre sous ce texte tombe sous *toutes* ses lignes, pas
    ///    sous la premiere -- c'est le chevauchement vu a l'ecran.
    #[test]
    fn un_texte_a_largeur_imposee_s_enroule_et_pousse_son_voisin() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("chargeur");
        init_lfd_lua(&engine, "wotlk-stock").expect("famille LFD");

        let roots = UiFamily::LFD.root_frames();
        let arena = build_widget_arena_from_lua(&engine.lua, &roots);
        let ecran = quest3d_gui::ui_scale::ecran_virtuel(1280.0, 720.0);
        let rects = quest3d_gui::layout::solve_layout(&arena, ecran);

        let rect = |nom: &str| -> quest3d_gui::widget::Rect {
            let idx = arena
                .find(nom)
                .unwrap_or_else(|| panic!("{nom} absent de l'arene"));
            *rects
                .get(&idx)
                .unwrap_or_else(|| panic!("{nom} non resolu par solve_layout"))
        };

        let description = rect("LFDQueueFrameRandomScrollFrameChildFrameDescription");
        assert_eq!(
            description.w, 280.0,
            "la largeur du XML doit atteindre l'arene, sinon le rendu passe en UNBOUNDED"
        );

        // Le texte fait plus d'une ligne a 280 de large : le rectangle doit le
        // dire. Une seule ligne ici signifie que la hauteur est restee figee.
        let une_ligne = arena.nodes[arena
            .find("LFDQueueFrameRandomScrollFrameChildFrameDescription")
            .unwrap()]
        .resolved_font_size()
            * 1.1;
        assert!(
            description.h > une_ligne * 1.5,
            "hauteur {} pour un texte de plusieurs lignes (une ligne = {une_ligne})",
            description.h
        );

        // `$parentRewardsLabel` est ancre TOPLEFT sur le BOTTOMLEFT du texte
        // (`LFDFrame.xml:1120`) : son haut ne doit pas mordre dedans.
        let etiquette = rect("LFDQueueFrameRandomScrollFrameChildFrameRewardsLabel");
        assert!(
            etiquette.y + etiquette.h <= description.y,
            "l etiquette des recompenses ({} a {}) chevauche le texte ({} a {})",
            etiquette.y,
            etiquette.y + etiquette.h,
            description.y,
            description.y + description.h
        );
    }
}

#[cfg(test)]
mod tsk653_sous_titre_des_options_video {
    use super::*;

    /// Second ecran nomme par TSK-653 : le sous-titre des options video
    /// (`RESOLUTION_SUBTEXT`, deux lignes) sortait du panneau. Sa largeur vient
    /// de deux ancres opposees (TOPLEFT sur `$parentTitle`, RIGHT sur le
    /// panneau), mais sa hauteur, elle, etait ecrite `<AbsDimension x="0" y="32"/>`
    /// et le compilateur la jetait faute de largeur -- le texte tombait donc
    /// sur les menus deroulants poses dessous.
    #[test]
    fn le_sous_titre_tient_sur_deux_lignes_sans_mordre_les_menus() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("chargeur");
        init_video_options_lua(&engine, "wotlk-stock").expect("famille des options video");

        let roots = UiFamily::VideoOptions.root_frames();
        let arena = build_widget_arena_from_lua(&engine.lua, &roots);
        let ecran = quest3d_gui::ui_scale::ecran_virtuel(1280.0, 720.0);
        let rects = quest3d_gui::layout::solve_layout(&arena, ecran);

        let rect = |nom: &str| -> quest3d_gui::widget::Rect {
            let idx = arena
                .find(nom)
                .unwrap_or_else(|| panic!("{nom} absent de l arene"));
            *rects
                .get(&idx)
                .unwrap_or_else(|| panic!("{nom} non resolu par solve_layout"))
        };

        let panneau = rect("VideoOptionsResolutionPanel");
        let sous_titre = rect("VideoOptionsResolutionPanelSubText");

        assert!(
            sous_titre.w > 1.0,
            "sans largeur resolue le rendu passe en UNBOUNDED et le texte file sur une ligne (w = {})",
            sous_titre.w
        );
        assert!(
            sous_titre.x + sous_titre.w <= panneau.x + panneau.w,
            "le sous-titre ({} a {}) deborde du panneau ({} a {})",
            sous_titre.x,
            sous_titre.x + sous_titre.w,
            panneau.x,
            panneau.x + panneau.w
        );
        assert_eq!(
            sous_titre.h, 32.0,
            "la hauteur du XML doit atteindre l arene : deux lignes, pas une"
        );

        // Le menu deroulant de la resolution est pose sous le sous-titre (y
        // vers le haut). TSK-541 : ecrite a l'envers, l'assertion passait tant
        // que le compilateur perdait `<Offset x= y=/>` et collait le menu en
        // haut du panneau, par-dessus le titre.
        let menu = rect("VideoOptionsResolutionPanelResolutionDropDown");
        assert!(
            menu.y + menu.h <= sous_titre.y,
            "le sous-titre ({} a {}) mord sur le menu de resolution ({} a {})",
            sous_titre.y,
            sous_titre.y + sous_titre.h,
            menu.y,
            menu.y + menu.h
        );
    }
}

#[cfg(test)]
mod tsk650_fenetres_de_discussion {
    use super::*;

    /// Les fenetres de discussion officielles se chargent sans qu'un seul
    /// `OnLoad` echoue, et les cadres attendus existent.
    ///
    /// Deux murs ont ete mesures avant d'y arriver, tous deux hors de toute
    /// protection dans le corps de `ChatFrame.lua` : `GetChatTypeIndex`
    /// (ligne 2273) puis `AUTOCOMPLETE_LIST` (ligne 4115). Chacun interrompait
    /// le fichier entier, et tout ce qui suivait -- `ChatFrame_OnLoad`,
    /// `ChatEdit_OnLoad` -- manquait sans que rien ne le dise.
    #[test]
    fn la_famille_se_charge_sans_onload_en_echec() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        let journal = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let j = journal.clone();
        engine
            .lua
            .globals()
            .set(
                "print",
                engine
                    .lua
                    .create_function(move |_, vals: LuaMultiValue| {
                        let ligne = vals
                            .iter()
                            .map(|v| match v {
                                LuaValue::String(s) => s.to_string_lossy().to_string(),
                                autre => format!("{autre:?}"),
                            })
                            .collect::<Vec<_>>()
                            .join(" ");
                        j.lock().unwrap().push(ligne);
                        Ok(())
                    })
                    .unwrap(),
            )
            .unwrap();

        init_chat_lua(&engine, "wotlk-stock").expect("famille de discussion");

        let echecs: Vec<String> = journal
            .lock()
            .unwrap()
            .iter()
            .filter(|l| l.contains("OnLoad en echec"))
            .cloned()
            .collect();

        // Reste une limite connue, et une seule : `FCF_UpdateButtonSide`
        // (`FloatingChatFrame.lua:1281`) lit `chatFrame:GetRight()` pendant
        // l'`OnLoad`, alors que la geometrie n'est resolue qu'au premier
        // `solve_layout` -- les neuf fenetres secondaires s'y arretent. Le
        // test la nomme au lieu de l'ignorer : toute *autre* panne rouvre.
        let attendus = |l: &String| l.contains("ChatFrame") && l.contains(":1281:");
        let inattendus: Vec<&String> = echecs.iter().filter(|l| !attendus(l)).collect();
        assert!(inattendus.is_empty(), "OnLoad en echec : {inattendus:#?}");
        assert!(
            !echecs.iter().any(|l| l.contains("ChatFrame1 ")),
            "la fenetre principale doit se charger entiere : {echecs:#?}"
        );

        for nom in [
            "ChatFrame1",
            "ChatFrame1Tab",
            "ChatFrame1EditBox",
            "GeneralDockManager",
            "ChatFrameMenuButton",
        ] {
            let present: bool = engine
                .lua
                .load(format!("return _G['{nom}'] ~= nil"))
                .eval()
                .unwrap();
            assert!(present, "{nom} absent apres le chargement de la famille");
        }
    }

    /// Le fond de la fenetre principale est teinte et translucide.
    ///
    /// Le premier montage a l'ecran donnait un rectangle blanc opaque. La
    /// cause n'etait ni le rendu ni la texture : `FloatingChatFrame_Update`
    /// ne teinte le fond que dans sa branche `onUpdateEvent`, qui n'est prise
    /// que sur `UPDATE_CHAT_WINDOWS` -- un evenement que le client officiel
    /// envoie a la connexion et que Quest3D n'envoyait pas. Le test mesure la
    /// couleur reellement posee sur la texture, pas la presence d'un appel.
    #[test]
    fn le_fond_de_la_premiere_fenetre_est_teinte_et_translucide() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_chat_lua(&engine, "wotlk-stock").expect("famille de discussion");

        let (r, g, b, a): (f32, f32, f32, f32) = engine
            .lua
            .load(
                "local t = ChatFrame1Background
                 return t.colorR or 1, t.colorG or 1, t.colorB or 1, t.alpha or 1",
            )
            .eval()
            .expect("couleur du fond");

        assert_eq!(
            (r, g, b),
            (0.0, 0.0, 0.0),
            "le fond doit prendre DEFAULT_CHATFRAME_COLOR (noir)"
        );
        assert!(
            (a - 0.25).abs() < 1e-6,
            "le fond doit prendre DEFAULT_CHATFRAME_ALPHA (0.25), obtenu {a}"
        );
    }

    /// Un message ajoute a `ChatFrame1` devient une ligne visible, ancree au
    /// bas du cadre, et le defilement change la ligne du bas.
    ///
    /// Le test lit les `FontString` reellement creees et leur ancrage, pas le
    /// contenu de la liste de messages : c'est l'affichage qui etait vide.
    #[test]
    fn les_messages_deviennent_des_lignes_ancrees_au_bas_du_cadre() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_chat_lua(&engine, "wotlk-stock").expect("famille de discussion");

        let (nb_lignes, texte_bas, point, relatif): (usize, String, String, String) = engine
            .lua
            .load(
                "for i = 1, 5 do ChatFrame1:AddMessage('message '..i, 1, 0.5, 0.25) end
                 local bas = ChatFrame1MessageLine1
                 local ancre = bas.__points[1]
                 return ChatFrame1:GetNumMessages(), bas:GetText(), ancre.point, ancre.relativePoint",
            )
            .eval()
            .expect("lignes affichees");

        assert_eq!(nb_lignes, 5);
        assert_eq!(
            texte_bas, "message 5",
            "la ligne du bas doit porter le dernier message"
        );
        assert_eq!((point.as_str(), relatif.as_str()), ("BOTTOMLEFT", "BOTTOMLEFT"));

        // La deuxieme ligne se chaine au sommet de la premiere : c'est ce
        // chainage qui absorbe l'enroulement d'un message long.
        let (texte, relatif): (String, String) = engine
            .lua
            .load(
                "local l = ChatFrame1MessageLine2
                 return l:GetText(), l.__points[1].relativePoint",
            )
            .eval()
            .unwrap();
        assert_eq!(texte, "message 4");
        assert_eq!(relatif, "TOPLEFT");

        // Tant que tout tient dans la fenetre, remonter ne fait rien -- c'est
        // aussi ce que fait le client. Il faut deborder pour que le defilement
        // ait un sens.
        let bas_sans_debordement: String = engine
            .lua
            .load("ChatFrame1:ScrollUp() return ChatFrame1MessageLine1:GetText()")
            .eval()
            .unwrap();
        assert_eq!(bas_sans_debordement, "message 5");

        let (texte_bas, decalage): (String, i64) = engine
            .lua
            .load(
                "for i = 6, 60 do ChatFrame1:AddMessage('message '..i) end
                 ChatFrame1:ScrollUp()
                 return ChatFrame1MessageLine1:GetText(), ChatFrame1:GetScrollOffset()",
            )
            .eval()
            .unwrap();
        assert_eq!(decalage, 1);
        assert_eq!(texte_bas, "message 59", "ScrollUp doit remonter d'un message");

        // `Clear` vide l'affichage, pas seulement la liste.
        let (nb, visible): (usize, bool) = engine
            .lua
            .load("ChatFrame1:Clear() return ChatFrame1:GetNumMessages(), ChatFrame1MessageLine1:IsShown()")
            .eval()
            .unwrap();
        assert_eq!(nb, 0);
        assert!(!visible, "les lignes doivent etre masquees apres Clear");
    }

    /// Un `CHAT_MSG_SAY` venu du reseau ressort en ligne affichee, mise en
    /// forme par le FrameXML.
    ///
    /// C'est le chemin du client entier : l'evenement atteint
    /// `ChatFrame_MessageEventHandler`, qui prefixe le nom de l'auteur et
    /// colore selon le type, puis appelle `AddMessage`. Le test verifie que la
    /// ligne du bas contient l'auteur *et* le texte : si le routage tombait a
    /// `AddMessage` en direct, le nom manquerait.
    #[test]
    fn un_message_du_reseau_ressort_en_ligne_mise_en_forme() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_chat_lua(&engine, "wotlk-stock").expect("famille de discussion");

        let valeurs = LuaMultiValue::from_vec(vec![
            LuaValue::String(engine.lua.create_string("bonjour Azeroth").unwrap()),
            LuaValue::String(engine.lua.create_string("Qatestzrqjru").unwrap()),
            LuaValue::String(engine.lua.create_string("").unwrap()),
            LuaValue::String(engine.lua.create_string("").unwrap()),
            LuaValue::String(engine.lua.create_string("").unwrap()),
            LuaValue::String(engine.lua.create_string("").unwrap()),
            LuaValue::Integer(0),
            LuaValue::Integer(0),
            LuaValue::String(engine.lua.create_string("").unwrap()),
            LuaValue::String(engine.lua.create_string("").unwrap()),
            LuaValue::Integer(0),
            LuaValue::Integer(0),
        ]);
        engine
            .fire_event_with_values("CHAT_MSG_SAY", valeurs)
            .expect("CHAT_MSG_SAY");

        let ligne: String = engine
            .lua
            .load("return ChatFrame1MessageLine1:GetText() or ''")
            .eval()
            .unwrap();

        assert!(
            ligne.contains("bonjour Azeroth"),
            "le texte doit arriver jusqu'a la ligne affichee : {ligne:?}"
        );
        // La couleur d'une ligne vient de `ChatTypeInfo`, que le FrameXML ne
        // remplit pas : il n'y met que `sticky` et le clignotement d'onglet.
        // C'est `UPDATE_CHAT_COLOR` qui l'y depose, un par type. Le test
        // compare a la palette de `chat_ui`, seule source de verite du projet,
        // plutot qu'a une constante recopiee ici.
        let (r, g, b): (f32, f32, f32) = engine
            .lua
            .load(
                "local t = ChatTypeInfo['SYSTEM']
                 return t.r, t.g, t.b",
            )
            .eval()
            .expect("couleur du type SYSTEM");
        let attendue = crate::chat_ui::color_for_chat_type(
            quest3d_net::world::chat::CHAT_MSG_SYSTEM,
        )
        .to_srgba();
        assert_eq!(
            (r, g, b),
            (attendue.red, attendue.green, attendue.blue),
            "un message systeme doit ressortir jaune, pas blanc"
        );

        assert!(
            ligne.contains("Qatestzrqjru"),
            "le FrameXML doit prefixer l'auteur, signe que le routage passe par \
             ChatFrame_MessageEventHandler : {ligne:?}"
        );
    }

    /// `ChatTypeInfo` recopie l'enumeration native dans son ordre et demande a
    /// `GetChatTypeIndex` l'indice de chaque cle : si les deux listes divergent,
    /// les couleurs et les filtres par type se decalent sans erreur visible.
    #[test]
    fn les_indices_suivent_l_ordre_du_framexml() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_chat_lua(&engine, "wotlk-stock").expect("famille de discussion");

        for (nom, attendu) in [("SYSTEM", 1), ("SAY", 2), ("WHISPER", 8), ("CHANNEL", 18)] {
            let indice: u32 = engine
                .lua
                .load(format!("return GetChatTypeIndex('{nom}')"))
                .eval()
                .unwrap();
            assert_eq!(indice, attendu, "indice de {nom}");
        }
        let inconnu: u32 = engine
            .lua
            .load("return GetChatTypeIndex('PAS_UN_TYPE')")
            .eval()
            .unwrap();
        assert_eq!(inconnu, 0, "un type inconnu vaut 0, comme dans le client");
    }

    /// TSK-670 : les `OnLoad` tombes faute de geometrie aboutissent au montage.
    ///
    /// `FCF_UpdateButtonSide` (`FloatingChatFrame.lua:1281`) lit `GetRight()`
    /// des sa deuxieme ligne, bien avant qu'une arene n'existe : les neuf
    /// fenetres secondaires s'y arretaient, et leurs boutons de defilement
    /// restaient empiles la ou le XML les avait poses. `buttonSide` n'est ecrit
    /// que par `FCF_SetButtonSide`, donc seulement si la lecture a abouti :
    /// c'est la trace que l'`OnLoad` est alle jusqu'au bout.
    #[test]
    fn les_onload_tombes_faute_de_geometrie_sont_rejoues() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_chat_lua(&engine, "wotlk-stock").expect("famille de discussion");

        // TSK-1030 : avant le montage, les ancres sans parent se rapportent a l'ecran (comme le
        // client) : l'OnLoad de ChatFrame3 aboutit des le chargement, sans attendre l'arene.
        let avant: Option<String> = engine
            .lua
            .load("return ChatFrame3 and ChatFrame3.buttonSide")
            .eval()
            .unwrap();
        assert!(
            matches!(avant.as_deref(), Some("left") | Some("right")),
            "ChatFrame3 : buttonSide des le chargement, vaut {avant:?}"
        );

        let mut gui_state = GuiState::default();
        let screen = Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 };
        mount_ui_family_avec_geometrie(&engine, &mut gui_state, UiFamily::Chat, screen)
            .expect("montage de la famille Chat");

        // `ChatFrame2` est le journal de combat : son `OnLoad` repart plus loin
        // qu'avant mais bute alors sur `CombatLogQuickButtonFrame_Custom`
        // (`:1305`), qui vit dans `Blizzard_CombatLog`, non charge. Ce n'est
        // plus un probleme de geometrie, et c'est nomme ici plutot qu'ignore.
        for fenetre in 3..=10 {
            let cote: Option<String> = engine
                .lua
                .load(format!("return ChatFrame{fenetre} and ChatFrame{fenetre}.buttonSide"))
                .eval()
                .unwrap();
            assert!(
                matches!(cote.as_deref(), Some("left") | Some("right")),
                "ChatFrame{fenetre} : l'OnLoad doit aboutir une fois la geometrie connue, \
                 buttonSide vaut {cote:?}"
            );
        }
    }

    /// TSK-706 (C) : la fenetre de discussion prend la police de
    /// `ChatFrameTemplate` (`ChatFontNormal`, Arial Narrow), et ses lignes aussi.
    #[test]
    fn le_chat_utilise_la_police_du_client() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_chat_lua(&engine, "wotlk-stock").expect("famille de discussion");
        let r: String = engine.lua.load(r#"
            ChatFrame1:AddMessage("essai")
            local f = ChatFrame1:GetFont()
            local l = ChatFrame1MessageLine1:GetFont()
            return f .. "|" .. l"#).eval().unwrap();
        assert_eq!(r, "Fonts\\ARIALN.TTF|Fonts\\ARIALN.TTF");
    }

    /// TSK-706 (B) : un message ajoute par le Lua et un defilement changent les
    /// lignes sans message reseau ; l'arene doit suivre les deux.
    #[test]
    fn un_message_lua_et_un_defilement_atteignent_l_arene() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_chat_lua(&engine, "wotlk-stock").expect("famille de discussion");
        let mut gui_state = GuiState::default();
        let screen = Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 };
        mount_ui_family_avec_geometrie(&engine, &mut gui_state, UiFamily::Chat, screen)
            .expect("montage de la famille Chat");
        let mut dernier = String::new();
        reexporter_le_chat_si_l_affichage_change(&engine, &mut gui_state, screen, &mut dernier, false);
        let texte_bas = |g: &GuiState| {
            let idx = g.arena.by_name["ChatFrame1MessageLine1"];
            g.arena.nodes[idx].text.clone().unwrap_or_default()
        };
        engine.lua.load("for i = 1, 20 do ChatFrame1:AddMessage('Message ' .. i) end").exec().unwrap();
        assert!(reexporter_le_chat_si_l_affichage_change(&engine, &mut gui_state, screen, &mut dernier, false));
        assert_eq!(texte_bas(&gui_state), "Message 20");
        engine.lua.load("ChatFrame1:ScrollUp()").exec().unwrap();
        assert!(reexporter_le_chat_si_l_affichage_change(&engine, &mut gui_state, screen, &mut dernier, false));
        assert_eq!(texte_bas(&gui_state), "Message 19");
        assert!(!reexporter_le_chat_si_l_affichage_change(&engine, &mut gui_state, screen, &mut dernier, false),
            "sans changement, pas de reconstruction");
    }

    /// TSK-706 (A) : la colonne de boutons de la fenetre generale est posee a
    /// gauche du cadre, pas dessus. `FCF_UpdateButtonSide` lit `GetRight` ;
    /// sans geometrie, `buttonSide` restait nil et la colonne couvrait le
    /// debut de chaque ligne (le « texte qui depasse »).
    #[test]
    fn la_colonne_de_boutons_du_chat_est_hors_du_cadre() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_chat_lua(&engine, "wotlk-stock").expect("famille de discussion");
        let mut gui_state = GuiState::default();
        let screen = Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 };
        mount_ui_family_avec_geometrie(&engine, &mut gui_state, UiFamily::Chat, screen)
            .expect("montage de la famille Chat");
        let cote: Option<String> = engine.lua.load("return ChatFrame1.buttonSide").eval().unwrap();
        assert_eq!(cote.as_deref(), Some("left"));
        let rect = |nom: &str| {
            let idx = gui_state.arena.by_name[nom];
            gui_state.rects[&idx]
        };
        let (cadre, boutons) = (rect("ChatFrame1"), rect("ChatFrame1ButtonFrame"));
        assert!(boutons.x + boutons.w <= cadre.x + 0.5, "boutons {boutons:?} sur le cadre {cadre:?}");
    }

    /// TSK-670 : les onglets du dock sont poses bout a bout, pas empiles.
    ///
    /// Le XML donne la meme ancre a tous les onglets ; seul
    /// `FCFDock_UpdateTabs` les enchaine, et rien ne l'appelait ici faute
    /// d'`OnUpdate`. L'onglet du journal de combat se dessinait donc par-dessus
    /// celui de la fenetre generale. Le test mesure les rectangles resolus,
    /// pas les ancres : c'est le chevauchement a l'ecran qui etait le defaut.
    #[test]
    fn les_onglets_du_dock_ne_se_chevauchent_pas() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_chat_lua(&engine, "wotlk-stock").expect("famille de discussion");

        let mut gui_state = GuiState::default();
        let screen = Rect { x: 0.0, y: 0.0, w: 1920.0, h: 1080.0 };
        mount_ui_family_avec_geometrie(&engine, &mut gui_state, UiFamily::Chat, screen)
            .expect("montage de la famille Chat");

        let rect = |nom: &str| {
            let idx = gui_state
                .arena
                .by_name
                .get(nom)
                .unwrap_or_else(|| panic!("{nom} absent de l'arene"));
            *gui_state.rects.get(idx).unwrap_or_else(|| panic!("{nom} sans rectangle"))
        };
        let general = rect("ChatFrame1Tab");
        let combat = rect("ChatFrame2Tab");

        assert!(
            combat.x >= general.x + general.w,
            "l'onglet du journal de combat doit commencer la ou finit celui de la fenetre \
             generale : general={general:?}, combat={combat:?}"
        );
    }

    /// TSK-675 : le journal de combat se charge, et sa barre de filtres se
    /// range entre la fenetre et les onglets.
    ///
    /// Trois defauts l'en empechaient, mesures un a un : `SetParent` refusait
    /// un nom de cadre (l'`OnLoad` de la barre s'arretait la), l'API C
    /// `CombatLog*` n'existait pas (`ADDON_LOADED` s'arretait sur
    /// `CombatLogResetFilter`), et le recalage de `FCF_DockUpdate` ne passait
    /// jamais (`GetPoint` absent, CVar `uiScale` absent). Sans l'AddOn, l'onglet
    /// n'avait pas de libelle : 32 de large.
    #[test]
    fn le_journal_de_combat_se_charge_et_se_range_sous_ses_onglets() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_chat_lua(&engine, "wotlk-stock").expect("famille de discussion");
        let mut gui_state = GuiState::default();
        let screen = Rect { x: 0.0, y: 0.0, w: 1920.0, h: 1080.0 };
        mount_ui_family_avec_geometrie(&engine, &mut gui_state, UiFamily::Chat, screen)
            .expect("montage de la famille Chat");

        let charge: bool = engine
            .lua
            .load("return COMBATLOG == ChatFrame2 and CombatLogQuickButtonFrame_Custom:GetParent() == ChatFrame2Tab")
            .eval()
            .unwrap();
        assert!(charge, "l'OnLoad de la barre de filtres doit aller jusqu'au bout");

        let rect = |nom: &str| {
            let i = *gui_state.arena.by_name.get(nom).unwrap_or_else(|| panic!("{nom} absent"));
            *gui_state.rects.get(&i).unwrap_or_else(|| panic!("{nom} sans rectangle"))
        };
        let onglet = rect("ChatFrame2Tab");
        let barre = rect("CombatLogQuickButtonFrame_Custom");
        let fenetre = rect("ChatFrame2");

        assert!(onglet.w > 81.0, "l'onglet porte son libelle « Combat Log » : {onglet:?}");
        assert!(
            (barre.y - (fenetre.y + fenetre.h)).abs() < 0.5,
            "la barre de filtres commence au haut de la fenetre : barre={barre:?} fenetre={fenetre:?}"
        );
        assert!(
            barre.y + barre.h <= onglet.y,
            "la barre de filtres ne doit pas recouvrir les onglets : barre={barre:?} onglet={onglet:?}"
        );
    }

    /// TSK-675 : un clic sur l'onglet du journal de combat change la fenetre
    /// affichee a l'ecran.
    ///
    /// Trois etapes mesurees, dans l'ordre du chemin d'un clic : le hit-test
    /// rend bien l'onglet, `FCF_Tab_OnClick` bascule bien les fenetres cote Lua,
    /// et c'est l'arene qui restait sur l'ancienne fenetre faute de reexport.
    /// Seule cette derniere etape etait fausse ; les deux premieres sont
    /// gardees pour qu'une regression en amont ne se deguise pas en celle-ci.
    #[test]
    fn un_clic_sur_un_onglet_change_la_fenetre_affichee() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_chat_lua(&engine, "wotlk-stock").expect("famille de discussion");

        let mut gui_state = GuiState::default();
        let screen = Rect { x: 0.0, y: 0.0, w: 1920.0, h: 1080.0 };
        mount_ui_family_avec_geometrie(&engine, &mut gui_state, UiFamily::Chat, screen)
            .expect("montage de la famille Chat");
        let mut dernier = String::new();
        reexporter_le_chat_si_l_affichage_change(&engine, &mut gui_state, screen, &mut dernier, false);

        let visible = |gui_state: &GuiState, nom: &str| {
            let idx = *gui_state.arena.by_name.get(nom).unwrap_or_else(|| panic!("{nom} absent"));
            gui_state.arena.is_visible(idx)
        };
        assert!(visible(&gui_state, "ChatFrame1"), "la fenetre generale est affichee au depart");
        assert!(!visible(&gui_state, "ChatFrame2"), "le journal de combat est cache au depart");

        // 1. Le hit-test rend l'onglet.
        let idx = *gui_state.arena.by_name.get("ChatFrame2Tab").expect("onglet dans l'arene");
        let r = *gui_state.rects.get(&idx).expect("onglet sans rectangle");
        let centre = bevy::prelude::Vec2::new(r.x + r.w / 2.0, r.y + r.h / 2.0);
        assert_eq!(
            quest3d_gui::topmost_widget_at(&gui_state, centre),
            Some(idx),
            "le clic au centre de l'onglet doit atteindre l'onglet"
        );

        // 2. Le script, par la voie de `bridge_gui_input_system`.
        let inline = gui_state.arena.nodes[idx].scripts.get("OnClick").cloned();
        let bouton = engine.lua.create_string("LeftButton").unwrap();
        engine
            .fire_frame_script_with_args(
                "ChatFrame2Tab",
                "OnClick",
                LuaMultiValue::from_vec(vec![LuaValue::String(bouton)]),
                inline.as_deref(),
            )
            .expect("OnClick de l'onglet");
        let cote_lua: (bool, bool) = engine
            .lua
            .load("return ChatFrame1:IsShown() and true or false, ChatFrame2:IsShown() and true or false")
            .eval()
            .unwrap();
        assert_eq!(cote_lua, (false, true), "FCF_Tab_OnClick bascule les fenetres cote Lua");

        // Le defaut : a lui seul, le clic ne touche pas l'arene.
        assert!(
            visible(&gui_state, "ChatFrame1") && !visible(&gui_state, "ChatFrame2"),
            "sans reexport, l'arene garde l'ancienne fenetre"
        );

        // 3. L'arene suit.
        assert!(
            reexporter_le_chat_si_l_affichage_change(&engine, &mut gui_state, screen, &mut dernier, false),
            "le changement d'affichage doit declencher un reexport"
        );
        assert!(visible(&gui_state, "ChatFrame2"), "le journal de combat doit etre affiche");
        assert!(!visible(&gui_state, "ChatFrame1"), "la fenetre generale doit etre cachee");
    }

    /// TSK-670 : un cran de molette fait defiler la fenetre.
    ///
    /// Le FrameXML n'installe `FloatingChatFrame_OnMouseScroll` que sur
    /// `VARIABLES_LOADED`, et seulement si le CVar `chatMouseScroll` est leve
    /// (`ChatFrame.lua:2548`). Le test part du script pose sur le cadre, pas
    /// d'un appel direct a `ScrollUp` : c'est ce chainage-la qui manquait.
    #[test]
    fn un_cran_de_molette_fait_defiler_la_fenetre() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_chat_lua(&engine, "wotlk-stock").expect("famille de discussion");

        let pose: bool = engine
            .lua
            .load("return ChatFrame1:GetScript('OnMouseWheel') ~= nil")
            .eval()
            .unwrap();
        assert!(pose, "VARIABLES_LOADED doit poser OnMouseWheel sur la fenetre");

        engine
            .lua
            .load(
                r#"
                for i = 1, 60 do ChatFrame1:AddMessage("message " .. i) end
                ChatFrame1:GetScript("OnMouseWheel")(ChatFrame1, 1)
            "#,
            )
            .exec()
            .expect("un cran vers le haut");
        assert_eq!(
            engine
                .lua
                .load("return ChatFrame1:GetScrollOffset()")
                .eval::<i64>()
                .unwrap(),
            1,
            "un cran vers le haut remonte d'un message"
        );

        engine
            .lua
            .load(r#"ChatFrame1:GetScript("OnMouseWheel")(ChatFrame1, -1)"#)
            .exec()
            .expect("un cran vers le bas");
        assert_eq!(
            engine
                .lua
                .load("return ChatFrame1:GetScrollOffset()")
                .eval::<i64>()
                .unwrap(),
            0,
            "un cran vers le bas recolle en bas"
        );
    }

    /// TSK-670 : les deux mesures d'un texte enroule doivent s'accorder.
    ///
    /// L'arene (`WidgetNode::hauteur_enroulee`, `quest3d-gui`) decide de la
    /// place prise a l'ecran ; le Lua (`GetStringHeight`, `quest3d-lua`) decide
    /// du nombre de lignes de discussion a dessiner. Les deux crates ne peuvent
    /// pas partager ce code -- l'une depend de Bevy, l'autre ne doit pas -- et
    /// si elles divergent, la fenetre dessine soit du vide, soit des lignes qui
    /// sortent par le haut. Ce test est le seul endroit ou les deux se croisent.
    #[test]
    fn la_mesure_du_texte_est_la_meme_des_deux_cotes() {
        let engine = LuaEngine::new().expect("moteur Lua");

        for (texte, largeur, taille) in [
            ("un message court", 300.0f32, 14.0f32),
            (
                "un message beaucoup plus long, de ceux qui s'enroulent sur plusieurs \
                 lignes dans une fenetre de discussion etroite",
                200.0,
                14.0,
            ),
            ("deux\nlignes explicites", 120.0, 12.0),
        ] {
            let cote_lua: f32 = engine
                .lua
                .load(format!(
                    r#"
                    local cadre = CreateFrame("Frame", "MesureCadre", UIParent)
                    local texte = cadre:CreateFontString("MesureTexte", "ARTWORK")
                    texte:SetFont("Fonts\\FRIZQT__.TTF", {taille})
                    texte:SetWidth({largeur})
                    texte:SetText({texte:?})
                    return texte:GetStringHeight()
                "#
                ))
                .eval()
                .expect("mesure cote Lua");

            let mut noeud = WidgetNode {
                name: "MesureTexte".into(),
                kind: Some(WidgetKind::FontString),
                parent: None,
                children: Vec::new(),
                anchors: Vec::new(),
                width: Some(largeur),
                height: None,
                strata: FrameStrata::Medium,
                level: 1,
                draw_layer: 0,
                visible: true,
                movable: false,
                mouse_enabled: false,
                texture_file: None,
                tex_coords: None,
                tex_rot90: false,
                blend_mode: None,
                slice_border: None,
                font_size: Some(taille),
                font_file: None,
                text: Some(texte.to_string()),
                scripts: HashMap::new(),
                is_password: false,
                color: None,
                justify_h: None,
                justify_v: None,
                value: None,
                backdrop: None,
                enfant_defilant: false,
                defilement_vertical: 0.0,
                fraction_curseur: None,
                sans_clic_gauche: false,
                sans_retour_a_la_ligne: false,
            portrait_rond: false,
            decoupe_ses_enfants: false,
            };
            noeud.text = Some(texte.to_string());
            let cote_arene = noeud.hauteur_enroulee(largeur).expect("mesure cote arene");

            assert!(
                (cote_lua - cote_arene).abs() < 0.01,
                "texte {texte:?} a {largeur} : Lua {cote_lua}, arene {cote_arene}"
            );
        }
    }

    /// TSK-662 : chargement et montage de la famille TaxiFrame.
    #[test]
    fn test_taxi_family_init_and_mount() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        engine.state.write().player.exists = true;
        engine.state.write().player.name = "Aventurier".into();
        engine.state.write().target = Some(quest3d_lua::state::UnitData {
            exists: true,
            name: "Maître de vol".into(),
            level: 80,
            health: 10000,
            max_health: 10000,
            power: 100,
            max_power: 100,
            power_type: 0,
            guid: 0x1234,
            class_name: "Warrior".into(),
            race_name: "Human".into(),
            ..Default::default()
        });
        engine.state.write().taxi_nodes = vec![
            quest3d_lua::state::TaxiNodeLua {
                id: 1,
                name: "Hurlevent".into(),
                x: 0.5,
                y: 0.5,
                cost: 0,
                node_type: "CURRENT".into(),
                routes: Vec::new(),
                chemin: Vec::new(),
            },
            quest3d_lua::state::TaxiNodeLua {
                id: 2,
                name: "Forgefer".into(),
                x: 0.6,
                y: 0.4,
                cost: 150,
                node_type: "REACHABLE".into(),
                routes: Vec::new(),
                chemin: Vec::new(),
            },
        ];

        init_taxi_lua(&engine, "wotlk-stock").expect("init taxi lua");

        let frame_exists: bool = engine.lua.load("return TaxiFrame ~= nil").eval().unwrap();
        assert!(frame_exists, "TaxiFrame doit exister");

        let mut gui_state = GuiState::default();
        let screen = Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 };
        let count = mount_ui_family(&engine.lua, &mut gui_state, UiFamily::Taxi, screen)
            .expect("montage TaxiFrame");
        assert!(count > 0, "au moins un noeud monté pour TaxiFrame");
        assert!(gui_state.arena.by_name.contains_key("TaxiFrame"));
    }

    /// TSK-683 : les menus continent/zone de la carte du monde changent la carte affichee.
    #[test]
    fn test_world_map_dropdowns_change_continent() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_world_map_lua(&engine, "wotlk-stock").expect("init carte du monde");
        let lua = &engine.lua;
        let n: i32 = lua.load("return select('#', GetMapContinents())").eval().unwrap();
        assert_eq!(n, 4);
        // Entrees reelles du menu : doivent contenir Northrend
        let rapport: String = lua.load(
            r#"local t = {}
               local reelle = WorldMapFrame_LoadContinents
               WorldMapFrame_LoadContinents = function(...) for i=1,select('#',...) do t[#t+1]=select(i,...) end end
               WorldMapContinentsDropDown_Initialize()
               WorldMapFrame_LoadContinents = reelle
               return table.concat(t, ',')"#,
        ).eval().unwrap();
        assert!(rapport.contains("Northrend"), "menu continents: {rapport}");
        // Clic sur le 4e continent (comme WorldMapContinentButton_OnClick)
        lua.load("SetMapZoom(4)").exec().unwrap();
        let (c, z, nom): (i32, i32, String) =
            lua.load("return GetCurrentMapContinent(), GetCurrentMapZone(), GetMapInfo()").eval().unwrap();
        assert_eq!((c, z, nom.as_str()), (4, 0, "Northrend"));
        assert!(UiFamily::WorldMap.root_frames().contains(&"DropDownList1"));
        lua.load("ToggleDropDownMenu(1, nil, WorldMapContinentDropDown)").exec().unwrap();
        // Pas de passe de mise en page ici : `GetCenter()` est nil et la liste se
        // recache d'elle-meme ; seul le remplissage est verifiable hors rendu.
        let n: i32 = lua.load("return DropDownList1.numButtons").eval().unwrap();
        assert_eq!(n, 4, "la liste des continents doit compter 4 entrees");
        let tuile: String = lua.load("return WorldMapDetailTile1:GetTexture()").eval().unwrap_or_default();
        assert!(tuile.contains("Northrend"), "tuile: {tuile}");
    }

    /// TSK-761 : le survol du menu de la carte posait `WorldMapTooltip:SetOwner`, absent
    /// (seul `GameTooltip` portait les methodes d'infobulle). L'etiquette « BLAH! » et
    /// `UpdateMapHighlight` restent a faire (TSK-761 C02) : il faut une mise en page.
    #[test]
    fn tsk761_la_carte_a_son_infobulle() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_world_map_lua(&engine, "wotlk-stock").expect("init carte du monde");
        let lua = &engine.lua;
        lua.load("WorldMapZoneMinimapDropDown.__scripts.OnEnter(WorldMapZoneMinimapDropDown)")
            .exec()
            .expect("le survol du menu ne doit plus lever d'erreur");
    }

    /// TSK-761 : le menu des continents et le bouton de zoom arriere, par leurs vrais gestionnaires.
    #[test]
    fn tsk761_menu_des_continents_et_zoom_arriere() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_world_map_lua(&engine, "wotlk-stock").expect("init carte du monde");
        let lua = &engine.lua;
        lua.load("ToggleDropDownMenu(1, nil, WorldMapContinentDropDown)").exec().unwrap();
        let info: String = lua
            .load("local b = DropDownList1Button1; return tostring(b:GetID()) .. '|' .. tostring(b.func ~= nil) .. '|' .. tostring(b.__scripts and b.__scripts.OnClick ~= nil)")
            .eval()
            .unwrap();
        lua.load("DropDownList1Button4.__scripts.OnClick(DropDownList1Button4, 'LeftButton')").exec().unwrap_or(());
        let (c, z): (i32, i32) = lua.load("return GetCurrentMapContinent(), GetCurrentMapZone()").eval().unwrap();
        assert_eq!((c, z), (4, 0), "clic sur le 4e continent (bouton 1 : {info})");
        lua.load("WorldMapZoomOutButton_OnClick()").exec().expect("zoom arriere depuis un continent");
        lua.load("WorldMapZoomOutButton_OnClick()").exec().expect("zoom arriere depuis le monde");
    }

    /// TSK-668 / 657 / 686 / 659 : les ecrans sociaux se chargent comme en jeu (`init_ui_family`), sans `OnLoad`
    /// interrompu, puis se montent dans l'arene. Un `OnLoad` interrompu n'est qu'un `print` : on le detourne.
    #[test]
    fn tsk_ecrans_sociaux_se_chargent_et_se_montent() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        for (famille, globales) in [
            (UiFamily::Calendar, vec!["CalendarFrame", "CalendarViewEventFrame", "CalendarCreateEventFrame", "CalendarMassInviteFrame"]),
            (UiFamily::Achievements, vec!["AchievementFrame", "AchievementFrameAchievements", "AchievementFrameCategories"]),
            (UiFamily::Registrar, vec!["GuildRegistrarFrame", "PetitionFrame"]),
            (UiFamily::Social, vec!["FriendsFrame", "GuildFrame", "GuildInfoFrame", "GuildMemberDetailFrame", "GuildControlPopupFrame"]),
        ] {
            let engine = LuaEngine::new().expect("moteur Lua");
            engine.state.write().player.exists = true;
            engine.state.write().player.name = "Aventurier".into();
            engine
                .lua
                .load(
                    r#"
                __journal_onload = {}
                local _print = print
                print = function(...)
                    local msg = table.concat({...}, " ")
                    if msg:find("OnLoad en echec") or msg:find("non charge") then table.insert(__journal_onload, msg) end
                    _print(...)
                end
            "#,
                )
                .exec()
                .expect("detournement de print");
            init_ui_family(&engine, famille, "wotlk-stock").unwrap_or_else(|e| panic!("init {} : {e}", famille.as_str()));
            for nom in &globales {
                let existe: bool = engine.lua.load(format!("return {nom} ~= nil")).eval().unwrap();
                assert!(existe, "{nom} doit exister apres l'init de {}", famille.as_str());
            }
            let journal: Vec<String> = engine
                .lua
                .load("return __journal_onload")
                .eval::<Vec<String>>()
                .unwrap_or_default();
            assert!(journal.is_empty(), "{} : OnLoad interrompus : {journal:#?}", famille.as_str());
            let mut gui_state = GuiState::default();
            let screen = Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 };
            let n = mount_ui_family(&engine.lua, &mut gui_state, famille, screen).expect("montage");
            assert!(n > 0, "{} : au moins un noeud monte", famille.as_str());
            for racine in famille.root_frames() {
                assert!(gui_state.arena.by_name.contains_key(racine), "{racine} doit etre dans l'arene ({})", famille.as_str());
            }
        }
    }

    /// Ouvre vraiment les ecrans sociaux avec des donnees du serveur : un `OnShow` ou une mise a jour qui
    /// plante n'apparait ni au chargement ni au montage. Chaque geste passe par `pcall` et rend son erreur.
    #[test]
    fn tsk_ecrans_sociaux_s_ouvrent_avec_des_donnees() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        use quest3d_lua::state::{CalendrierLua, EvenementCalendrierLua, GuildeLua, MembreGuildeLua, RangGuildeLua};
        let essai = |engine: &LuaEngine, script: &str| -> String {
            engine
                .lua
                .load(format!("local ok, err = pcall(function() {script} end) if ok then return '' else return tostring(err) end"))
                .eval::<String>()
                .unwrap()
        };
        let moteur = |famille: UiFamily| {
            let engine = LuaEngine::new().expect("moteur Lua");
            {
                let mut s = engine.state.write();
                s.player.exists = true;
                s.player.name = "Aventurier".into();
                s.player.level = 80;
                s.player.guid = 1;
            }
            init_ui_family(&engine, famille, "wotlk-stock").expect("init");
            engine
        };

        // Calendrier : grille, evenement d'autrui, creation d'un evenement.
        let e = moteur(UiFamily::Calendar);
        e.state.write().calendrier = CalendrierLua {
            charge: true,
            aujourdhui: Some((2026, 10, 9)),
            en_attente: 1,
            evenements: vec![EvenementCalendrierLua {
                id: 10, titre: "Raid Naxx".into(), annee: 2026, mois: 10, jour: 12, heure: 20, minute: 30, invitation: 77,
                statut: Some(0), createur_guid: 5, invite_par: "Toile".into(), ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(essai(&e, "Calendar_Toggle()"), "", "ouverture du calendrier");
        assert!(e.lua.load("return CalendarFrame:IsShown()").eval::<bool>().unwrap(), "le calendrier doit etre visible");
        assert_eq!(essai(&e, "CalendarFrame_Update()"), "", "mise a jour de la grille");
        assert_eq!(essai(&e, "CalendarSetMonth(1); CalendarFrame_Update(); CalendarSetMonth(-1); CalendarFrame_Update()"), "", "changement de mois");
        let titre_du_jour: String = e
            .lua
            .load("for i = 1, 42 do local b = _G['CalendarDayButton'..i] if b and b.day == 12 and b.monthOffset == 0 then local t = _G['CalendarDayButton'..i..'EventButton1Text1'] return t and t:GetText() or '<absent>' end end return '<sans bouton>'")
            .eval()
            .unwrap();
        assert!(titre_du_jour.contains("Raid Naxx"), "le titre de l'evenement s'affiche dans la grille : {titre_du_jour:?}");
        let jour_12 = e.lua.load("for i = 1, 42 do local b = _G['CalendarDayButton'..i] if b and b.day == 12 and b.monthOffset == 0 then return i end end return 0").eval::<u32>().unwrap();
        assert!(jour_12 > 0, "le 12 octobre doit etre dans la grille");
        let n_evts: u32 = e.lua.load(format!("return CalendarGetNumDayEvents(CalendarDayButton{jour_12}.monthOffset, CalendarDayButton{jour_12}.day)")).eval().unwrap();
        assert_eq!(n_evts, 1, "l'evenement est sur ce bouton");
        assert_eq!(essai(&e, &format!("CalendarFrame_OpenEvent(CalendarDayButton{jour_12}, 1)")), "", "ouverture d'un evenement");
        assert!(e.state.read().calendrier.ouvert.is_some(), "l'evenement est ouvert cote etat");
        assert_eq!(
            std::mem::take(&mut e.state.write().intentions_calendrier),
            vec![quest3d_lua::state::IntentionCalendrier::Evenement(10)],
            "l'ouverture demande le detail au serveur"
        );
        assert_eq!(essai(&e, "CalendarCloseEvent(); CalendarFrame_ShowEventFrame(nil)"), "", "fermeture");
        assert_eq!(essai(&e, "CalendarNewEvent(); CalendarCreateEventFrame_Update(); CalendarFrame_ShowEventFrame(CalendarCreateEventFrame)"), "", "creation");
        assert_eq!(
            essai(&e, "CalendarEventSetTitle('Soiree'); CalendarEventSetType(4); CalendarEventSetDate(10, 20, 2026); CalendarEventSetTime(21, 0); CalendarCreateEventFrame_Update()"),
            "",
            "saisie d'un evenement"
        );
        assert_eq!(essai(&e, "CalendarEventInvite('Lutop'); CalendarAddEvent()"), "");
        assert!(e.state.read().intentions_calendrier.len() == 2, "invitation puis creation partent : {:?}", e.state.read().intentions_calendrier);

        // Hauts faits : ouverture, resume, une categorie.
        let e = moteur(UiFamily::Achievements);
        {
            use quest3d_lua::state::{CategorieHautFait, HautFaitCatalogue, HautsFaitsLua};
            e.state.write().hauts_faits = HautsFaitsLua {
                categories: vec![
                    CategorieHautFait { id: 92, parent: -1, nom: "General".into(), ordre: 1, ..Default::default() },
                    CategorieHautFait { id: 1, parent: -1, nom: "Statistics".into(), ordre: 2, ..Default::default() },
                ],
                catalogue: vec![
                    HautFaitCatalogue { id: 6, nom: "Level 10".into(), description: "Reach level 10.".into(), categorie: 92, points: 10, faction: -1, ordre: 1, ..Default::default() },
                    HautFaitCatalogue { id: 7, nom: "Level 20".into(), categorie: 92, points: 10, precedent: 6, faction: -1, ordre: 2, ..Default::default() },
                ],
                acquis: vec![(6, 2026, 3, 2)],
                recu: true,
                ..Default::default()
            };
        }
        assert_eq!(essai(&e, "ToggleAchievementFrame()"), "", "ouverture des hauts faits");
        assert!(e.lua.load("return AchievementFrame:IsShown()").eval::<bool>().unwrap());
        assert_eq!(essai(&e, "AchievementFrameBaseTab_OnClick(1)"), "", "clic sur l'onglet des hauts faits");
        assert_eq!(essai(&e, "AchievementFrameCategories_Update()"), "", "liste des categories");
        let libelles: String = e
            .lua
            .load("local t = {} for i = 1, 6 do local b = _G['AchievementFrameCategoriesContainerButton'..i] if b and b:IsShown() then t[#t+1] = b.label:GetText() end end return table.concat(t, ',')")
            .eval()
            .unwrap();
        assert!(libelles.contains("General"), "la categorie du catalogue s'affiche : {libelles:?}");
        assert_eq!(essai(&e, "AchievementFrameCategories_SelectButton(AchievementFrameCategoriesContainerButton1)"), "", "choix d'une categorie");
        assert_eq!(essai(&e, "AchievementFrameAchievements_Update()"), "", "liste des hauts faits");

        // Guilde : onglet de guilde du FriendsFrame avec un roster.
        let e = moteur(UiFamily::Social);
        e.state.write().guilde = GuildeLua {
            dans_guilde: true,
            nom: "Les Gardiens".into(),
            motd: "Bienvenue".into(),
            rang_local: Some(0),
            rangs: vec![RangGuildeLua { nom: "Maitre".into(), droits: 0x1DF1FF }, RangGuildeLua { nom: "Membre".into(), droits: 0x41 }],
            membres: vec![
                MembreGuildeLua { nom: "Aventurier".into(), rang: 0, niveau: 80, classe: "Guerrier".into(), jeton_classe: "WARRIOR".into(), zone: "Dalaran".into(), en_ligne: true, ..Default::default() },
                MembreGuildeLua { nom: "Lutop".into(), rang: 1, niveau: 70, classe: "Mage".into(), jeton_classe: "MAGE".into(), jours_hors_ligne: 3.0, ..Default::default() },
            ],
            ..Default::default()
        };
        assert_eq!(essai(&e, "ToggleFriendsFrame(3)"), "", "ouverture de l'onglet guilde");
        assert!(e.lua.load("return FriendsFrame:IsShown()").eval::<bool>().unwrap());
        assert_eq!(essai(&e, "GuildStatus_Update()"), "", "liste de la guilde");
        let ligne = |nom: &str| -> String { e.lua.load(format!("local f = _G['{nom}'] return f and f:GetText() or '<absent>'")).eval::<String>().unwrap() };
        assert_eq!(ligne("GuildFrameButton1Name"), "Aventurier", "premiere ligne du roster");
        assert_eq!(ligne("GuildFrameButton2Name"), "Lutop", "deuxieme ligne du roster");
        assert_eq!(ligne("GuildFrameButton1Class"), "Guerrier", "classe affichee");
        assert_eq!(ligne("GuildFrameButton1Zone"), "Dalaran");
        assert_eq!(essai(&e, "FriendsFrame_OnEvent(FriendsFrame, 'GUILD_ROSTER_UPDATE')"), "", "mise a jour du roster");
        assert_eq!(essai(&e, "GuildInfoFrame:Show()"), "", "informations de guilde");

        // Maitre de guilde et charte, ouverts par les evenements du serveur comme en jeu.
        let e = moteur(UiFamily::Registrar);
        {
            let mut s = e.state.write();
            s.guilde.charte.vendeur = Some((9, 1000));
            s.guilde.charte.requises = 9;
        }
        e.fire_event("GUILD_REGISTRAR_SHOW", &[]).expect("GUILD_REGISTRAR_SHOW");
        assert!(e.lua.load("return GuildRegistrarFrame:IsShown()").eval::<bool>().unwrap(), "le maitre de guilde s'affiche");
        assert_eq!(essai(&e, "BuyGuildCharter('Les Gardiens')"), "");
        assert_eq!(
            std::mem::take(&mut e.state.write().intentions_guilde),
            vec![quest3d_lua::state::IntentionGuilde::AcheterCharte("Les Gardiens".into())]
        );
        {
            let mut s = e.state.write();
            s.guilde.charte = quest3d_lua::state::CharteLua {
                ouverte: true, guid: 100, proprietaire: "Toile".into(), titre: "Les Gardiens".into(), requises: 9, maximum: 9,
                signataires: vec!["Lutop".into()], ..Default::default()
            };
        }
        e.fire_event("PETITION_SHOW", &[]).expect("PETITION_SHOW");
        assert!(e.lua.load("return PetitionFrame:IsShown()").eval::<bool>().unwrap(), "la charte s'affiche");
        let nom_charte: String = e.lua.load("return PetitionFrameCharterName:GetText() or ''").eval().unwrap();
        assert!(nom_charte.contains("Les Gardiens"), "titre de la charte : {nom_charte:?}");
        let signataire: String = e.lua.load("return PetitionFrameMemberName1:GetText() or ''").eval().unwrap();
        assert_eq!(signataire, "Lutop", "signataire affiche");
        assert_eq!(essai(&e, "SignPetition()"), "");
        assert_eq!(std::mem::take(&mut e.state.write().intentions_guilde), vec![quest3d_lua::state::IntentionGuilde::SignerCharte]);
    }

    /// TSK-661 : chargement et montage de la famille Blizzard_AuctionUI.
    #[test]
    fn test_auction_family_init_and_mount() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        engine.state.write().player.exists = true;
        engine.state.write().player.name = "Aventurier".into();

        init_auction_lua(&engine, "wotlk-stock").expect("init auction lua");

        let frame_exists: bool = engine.lua.load("return AuctionFrame ~= nil").eval().unwrap();
        assert!(frame_exists, "AuctionFrame doit exister");

        let is_addon_loaded: bool = engine.lua.load("return IsAddOnLoaded('Blizzard_AuctionUI')").eval().unwrap();
        assert!(is_addon_loaded, "Blizzard_AuctionUI doit être marqué comme chargé");

        let mut gui_state = GuiState::default();
        let screen = Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 };
        let count = mount_ui_family(&engine.lua, &mut gui_state, UiFamily::Auction, screen)
            .expect("montage AuctionFrame");
        assert!(count > 0, "au moins un noeud monté pour AuctionFrame");
        assert!(gui_state.arena.by_name.contains_key("AuctionFrame"));
    }

    /// TSK-656 : chargement et montage de la famille PVP (PVPFrame, PVPParentFrame, BattlefieldFrame).
    #[test]
    fn test_pvp_family_init_and_mount() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        engine.state.write().player.exists = true;
        engine.state.write().player.name = "Gladiateur".into();
        engine.state.write().player.level = 1;
        // TSK-1117 : aucun OnLoad de la famille ne tombe (l'ordre du .toc pose PVPParentFrame.numTabs
        // avant l'OnLoad de PVPBattlegroundFrame).
        engine.lua.load(r#"
            __echecs_onload = {}
            local ancien = print
            print = function(...)
                local msg = tostring((...))
                if msg:find("OnLoad en echec", 1, true) then table.insert(__echecs_onload, msg) end
                return ancien(...)
            end
        "#).exec().expect("interception");

        init_pvp_lua(&engine, "wotlk-stock").expect("init pvp lua");
        let echecs: Vec<String> = engine.lua.load("return __echecs_onload").eval().unwrap();
        assert!(echecs.is_empty(), "OnLoad en echec : {echecs:?}");

        let pvp_parent_exists: bool = engine.lua.load("return PVPParentFrame ~= nil").eval().unwrap();
        assert!(pvp_parent_exists, "PVPParentFrame doit exister");

        let pvp_frame_exists: bool = engine.lua.load("return PVPFrame ~= nil").eval().unwrap();
        assert!(pvp_frame_exists, "PVPFrame doit exister");

        let bf_frame_exists: bool = engine.lua.load("return BattlefieldFrame ~= nil").eval().unwrap();
        assert!(bf_frame_exists, "BattlefieldFrame doit exister");

        let show_pvp_level: u32 = engine.lua.load("return SHOW_PVP_LEVEL").eval().unwrap();
        assert_eq!(show_pvp_level, 1, "SHOW_PVP_LEVEL doit être 1 pour accès dès niveau 1");

        let mut gui_state = GuiState::default();
        let screen = Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 };
        let count = mount_ui_family(&engine.lua, &mut gui_state, UiFamily::PVP, screen)
            .expect("montage PVPParentFrame / BattlefieldFrame");
        assert!(count > 0, "au moins un noeud monté pour PVP");
        assert!(gui_state.arena.by_name.contains_key("PVPParentFrame"));
        assert!(gui_state.arena.by_name.contains_key("BattlefieldFrame"));
    }

    /// TSK-547 : sur le vrai `Blizzard_TradeSkillUI`, une forge absente s'ecrit en rouge sous
    /// « Requires: », la case « Have Materials » ne garde que les recettes fabricables, et le
    /// compteur suit les fabrications restantes (`UPDATE_TRADESKILL_RECAST`).
    #[test]
    fn tsk547_outils_filtre_et_compteur_du_vrai_cadre_des_metiers() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        use quest3d_lua::state::{MetierLua, RecetteLua};
        let engine = LuaEngine::new().expect("moteur Lua");
        engine.state.write().player.exists = true;
        let recette = |sort, nom: &str, fabricables, outils: Vec<(String, bool)>| RecetteLua {
            sort,
            nom: nom.into(),
            difficulte: "optimal".into(),
            nombre_min: 1,
            nombre_max: 1,
            fabricables,
            outils,
            ..Default::default()
        };
        {
            let mut s = engine.state.write();
            s.metier = Some(MetierLua {
                nom: "Mining".into(),
                rang: 3,
                rang_max: 75,
                recettes: vec![recette(2657, "Copper Bar", 3, vec![("Forge".into(), false)]), recette(3304, "Tin Bar", 0, vec![("Forge".into(), true)])],
            });
            s.metier_selection = 1;
        }
        init_metiers_lua(&engine, "wotlk-stock").expect("init metiers");
        engine.lua.load("ShowUIPanel(TradeSkillFrame) TradeSkillFrame_Show() TradeSkillFrame_SetSelection(1)").exec().expect("ouverture");
        // Lignes de la liste : alignees a gauche, nom en orange pour une recette « optimal ».
        let (alignement, r, g): (String, f32, f32) = engine.lua.load("local r, g = TradeSkillSkill1Text:GetTextColor() return TradeSkillSkill1Text:GetJustifyH(), r, g").eval().unwrap();
        assert_eq!(alignement, "LEFT");
        // TSK-1055 : « All » du bouton de repli, aligne a gauche par le gabarit (il chevauchait
        // le menu « All Subclasses », centre sur 270 px).
        let tous: String = engine.lua.load("return TradeSkillCollapseAllButtonText:GetJustifyH()").eval().unwrap();
        assert_eq!(tous, "LEFT");
        assert!(r > 0.9 && (0.4..0.6).contains(&g), "orange : {r} {g}");
        let (exige, texte): (bool, String) = engine.lua.load("return TradeSkillRequirementLabel:IsShown(), TradeSkillRequirementText:GetText()").eval().unwrap();
        assert!(exige, "« Requires: » montre");
        assert!(texte.contains("Forge") && texte.to_lowercase().contains("ff2020"), "forge absente en rouge : {texte:?}");
        assert_eq!(engine.lua.load("return GetNumTradeSkills()").eval::<u32>().unwrap(), 2);
        engine.lua.load("TradeSkillFrameAvailableFilterCheckButton:Click()").exec().expect("case");
        assert!(std::mem::take(&mut engine.state.write().metier_filtre_change), "la case regle le filtre");
        engine.fire_event("TRADE_SKILL_FILTER_UPDATE", &[]).expect("filtre");
        let (n, ligne): (u32, String) = engine.lua.load("return GetNumTradeSkills(), TradeSkillSkill1:GetText()").eval().unwrap();
        assert_eq!(n, 1);
        assert!(ligne.contains("Copper Bar"), "ligne 1 : {ligne:?}");
        engine.state.write().metier_repetitions = 3;
        engine.fire_event("UPDATE_TRADESKILL_RECAST", &[]).expect("recast");
        assert_eq!(engine.lua.load("return TradeSkillInputBox:GetNumber()").eval::<u32>().unwrap(), 3);
    }

    /// TSK-1067 / TSK-1069 : sur le vrai FrameXML des barres, `UPDATE_SHAPESHIFT_FORMS` montre la
    /// barre des formes, et en forme feline (forme 1, page 1) `UPDATE_BONUS_ACTIONBAR` montre la
    /// barre bonus, dont le premier bouton vise la case 73.
    #[test]
    fn tsk1069_la_forme_feline_bascule_la_barre_et_montre_les_formes() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        use quest3d_lua::state::FormeConnue;
        let engine = LuaEngine::new().expect("moteur Lua");
        {
            let mut s = engine.state.write();
            s.player.exists = true;
            s.formes_connues = vec![
                FormeConnue { sort: 5487, forme: 5, nom: "Bear Form".into(), icone: "Interface\\Icons\\Ability_Racial_BearForm".into() },
                FormeConnue { sort: 768, forme: 1, nom: "Cat Form".into(), icone: "Interface\\Icons\\Ability_Druid_CatForm".into() },
            ];
            s.barres_de_forme = [(1u8, 1u32), (5, 3)].into_iter().collect();
        }
        init_action_bars_lua(&engine, "wotlk-stock").expect("init barres");
        // TSK-1092 : le vrai `UIParent_ManageFramePositions` tourne ; seules la discussion et les sacs,
        // non charges ici, sont remplaces (`FCF_DockUpdate`, `updateContainerFrameAnchors`).
        engine.lua.load("FCF_DockUpdate = function() end updateContainerFrameAnchors = function() end").exec().unwrap();
        engine.fire_event("UPDATE_SHAPESHIFT_FORMS", &[]).expect("formes");
        // Sans forme (mage, chasseur, demoniste) : `PetActionBarFrame_IsAboveShapeshift` interroge la
        // barre des totems (`HasMultiCastActionBar`).
        let formes = std::mem::take(&mut engine.state.write().formes_connues);
        let erreur: Option<String> = engine.lua.load("local ok, e = pcall(UIParent_ManageFramePositions) return (not ok) and tostring(e) or nil").eval().unwrap();
        assert_eq!(erreur, None, "repositionnement des cadres sans forme");
        engine.state.write().formes_connues = formes;
        let erreur: Option<String> = engine.lua.load("local ok, e = pcall(UIParent_ManageFramePositions) return (not ok) and tostring(e) or nil").eval().unwrap();
        assert_eq!(erreur, None, "repositionnement des cadres");
        let (formes, n): (bool, u32) = engine.lua.load("return ShapeshiftBarFrame:IsShown(), GetNumShapeshiftForms()").eval().unwrap();
        assert!(formes && n == 2, "barre des formes : {formes} {n}");
        let (bonus_avant, page0): (bool, u32) = engine.lua.load("return BonusActionBarFrame:IsShown(), GetBonusBarOffset()").eval().unwrap();
        assert_eq!((bonus_avant, page0), (false, 0));
        engine.state.write().contexte_de_cout.forme = 1;
        engine.fire_event("UPDATE_SHAPESHIFT_FORM", &[]).expect("forme");
        engine.fire_event("UPDATE_BONUS_ACTIONBAR", &[]).expect("bonus");
        let (page, action, actif): (u32, u32, bool) = engine
            .lua
            .load("local _, _, a = GetShapeshiftFormInfo(2) return GetBonusBarOffset(), ActionButton_CalculateAction(BonusActionButton1), a")
            .eval()
            .unwrap();
        assert_eq!((page, action, actif), (1, 73, true), "page, case du premier bouton bonus, forme active");
    }

    /// TSK-664 : chargement et montage de la famille Trade (TradeFrame).
    #[test]
    fn test_trade_family_init_and_mount() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        engine.state.write().player.exists = true;
        engine.state.write().player.name = "Négociant".into();

        init_trade_lua(&engine, "wotlk-stock").expect("init trade lua");

        let frame_exists: bool = engine.lua.load("return TradeFrame ~= nil").eval().unwrap();
        assert!(frame_exists, "TradeFrame doit exister");

        let mut gui_state = GuiState::default();
        let screen = Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 };
        let count = mount_ui_family(&engine.lua, &mut gui_state, UiFamily::Trade, screen)
            .expect("montage TradeFrame");
        assert!(count > 0, "au moins un noeud monté pour TradeFrame");
        assert!(gui_state.arena.by_name.contains_key("TradeFrame"));
    }

    /// TSK-1032 C04 : pour une cible inspectee, l'onglet Hauts faits montre les points et les
    /// derniers hauts faits de la comparaison (`INSPECT_ACHIEVEMENT_READY`), du plus recent au plus ancien.
    #[test]
    fn tsk1032_les_hauts_faits_d_une_cible_inspectee() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        use quest3d_lua::state::{CategorieHautFait, HautFaitCatalogue};
        let engine = LuaEngine::new().expect("moteur Lua");
        {
            let mut s = engine.state.write();
            s.player.race_id = 1;
            s.hauts_faits.categories = vec![CategorieHautFait { id: 92, parent: -1, nom: "General".into(), ordre: 1, ..Default::default() }];
            s.hauts_faits.catalogue = vec![
                HautFaitCatalogue { id: 6, nom: "Level 10".into(), categorie: 92, ordre: 1, points: 10, faction: -1, ..Default::default() },
                HautFaitCatalogue { id: 7, nom: "Level 20".into(), categorie: 92, precedent: 6, ordre: 2, points: 10, faction: -1, ..Default::default() },
            ];
            s.hauts_faits.comparaison = Some((0xA3, vec![(6, 2026, 3, 2), (7, 2026, 4, 5)], vec![]));
        }
        init_armurerie_lua(&engine, "wotlk-stock").expect("init armurerie");
        let (points, premier, second): (String, String, String) = engine
            .lua
            .load("local l = Quest3DArmory_Snapshot('target').listes[7] return l[1][2], l[3][1], l[4][1]")
            .eval()
            .expect("liste des hauts faits de la cible");
        assert_eq!(points, "20");
        assert_eq!((premier.as_str(), second.as_str()), ("Level 20", "Level 10"), "du plus recent au plus ancien");
    }

    /// TSK-1032 C04 : changer d'onglet change la signature de la famille, meme sans Show/Hide.
    #[test]
    fn tsk1032_un_changement_d_onglet_change_la_signature() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_armurerie_lua(&engine, "wotlk-stock").expect("init armurerie");
        engine.lua.load("Quest3DArmory_Toggle('player') Quest3DArmory_SelectTab(3)").exec().unwrap();
        let avant = signature_propre(&engine, UiFamily::Armory);
        engine.lua.load("Quest3DArmory_SelectTab(7)").exec().unwrap();
        let apres = signature_propre(&engine, UiFamily::Armory);
        assert_ne!(avant, apres, "l'onglet 7 doit se redessiner");
        assert_eq!(signature_propre(&engine, UiFamily::Bags), "");
        // TSK-1052 : un objet inspecte qui arrive change la signature de la famille Inspect.
        let inspection = signature_propre(&engine, UiFamily::Inspect);
        engine.state.write().inspect.equipment[15] = Some(quest3d_lua::state::ItemData { id: 12282, ..Default::default() });
        assert_ne!(inspection, signature_propre(&engine, UiFamily::Inspect));
    }

    /// TSK-1032 C07 : la fiche du personnage porte un bouton qui ouvre et ferme l'armurerie,
    /// que la famille Character soit chargee avant l'addon ou apres (bouton cree a l'evenement).
    #[test]
    fn tsk1032_le_bouton_de_la_fiche_ouvre_l_armurerie() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        for fiche_d_abord in [true, false] {
            let engine = LuaEngine::new().expect("moteur Lua");
            if fiche_d_abord {
                init_character_lua(&engine, "wotlk-stock").expect("init character");
                init_armurerie_lua(&engine, "wotlk-stock").expect("init armurerie");
            } else {
                init_armurerie_lua(&engine, "wotlk-stock").expect("init armurerie");
                assert!(engine.lua.load("return Quest3DArmoryPaperDollButton == nil").eval::<bool>().unwrap(), "pas de fiche, pas de bouton");
                init_character_lua(&engine, "wotlk-stock").expect("init character");
                // Seul le gestionnaire de l'armurerie : les autres du FrameXML attendent des familles absentes ici.
                engine.lua.load("Quest3DArmoryFrame:GetScript('OnEvent')(Quest3DArmoryFrame, 'PLAYER_ENTERING_WORLD')").exec().expect("evenement");
            }
            let lua = &engine.lua;
            let (parent, texte): (String, String) = lua
                .load("local b = Quest3DArmoryPaperDollButton return b:GetParent():GetName(), b:GetText()")
                .eval()
                .unwrap_or_else(|e| panic!("bouton absent (fiche d'abord : {fiche_d_abord}) : {e}"));
            assert_eq!(parent, "PaperDollFrame");
            assert!(texte == "Armory" || texte == "Armurerie", "libelle : {texte}");
            lua.load("Quest3DArmoryPaperDollButton:Click()").exec().expect("clic");
            assert!(lua.load("return Quest3DArmoryFrame:IsShown() and Quest3DArmory.unite == 'player'").eval::<bool>().unwrap(), "ouverte sur le joueur");
            lua.load("Quest3DArmoryPaperDollButton:Click()").exec().expect("second clic");
            assert!(!lua.load("return Quest3DArmoryFrame:IsShown()").eval::<bool>().unwrap(), "refermee");
        }
    }

    /// TSK-1032 : l'armurerie s'ouvre (touche Y -> `Quest3DArmory_Toggle`), montre l'en-tete et
    /// l'equipement du personnage, change d'onglet sans erreur Lua, rend un instantane qui sert de
    /// cache, s'affiche depuis ce cache, puis se monte dans l'arene avec ses cadres nommes.
    #[test]
    fn tsk1032_l_armurerie_s_ouvre_se_remplit_et_se_monte() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        {
            let mut s = engine.state.write();
            s.player.exists = true;
            s.player.name = "Toile".into();
            s.player.level = 60;
            s.item_templates.insert(
                25,
                quest3d_lua::state::ItemTemplate { name: "Worn Shortsword".into(), quality: 4, class: 2, inventory_type: 21, item_level: Some(66), ..Default::default() },
            );
            s.equipment[15] = Some(quest3d_lua::state::ItemData {
                id: 25,
                name: "Worn Shortsword".into(),
                icon: "Interface\\Icons\\INV_Sword_04".into(),
                quality: 4,
                count: 1,
                item_level: Some(66),
                ..Default::default()
            });
        }
        init_armurerie_lua(&engine, "wotlk-stock").expect("init armurerie");
        let lua = &engine.lua;
        assert!(lua.load("return Quest3DArmoryFrame ~= nil and not Quest3DArmoryFrame:IsShown()").eval::<bool>().unwrap());
        lua.load("Quest3DArmory_Toggle('player')").exec().expect("ouverture");
        assert!(lua.load("return Quest3DArmoryFrame:IsShown()").eval::<bool>().unwrap(), "ouverte");
        let nom: String = lua.load("return Quest3DArmoryFrame.nom:GetText()").eval().unwrap();
        assert!(nom.contains("Toile"), "en-tete : {nom}");
        let arme: String = lua.load("return Quest3DArmorySlot16.nom:GetText()").eval().unwrap();
        assert_eq!(arme, "Worn Shortsword", "main droite (emplacement 16)");
        let (r, g, b): (f32, f32, f32) = lua.load("return Quest3DArmorySlot16.nom:GetTextColor()").eval().unwrap();
        assert!((r - 0.64).abs() < 0.01 && (g - 0.21).abs() < 0.01 && (b - 0.93).abs() < 0.01, "couleur epique : {r} {g} {b}");
        let moyenne: String = lua.load("return Quest3DArmoryFrame.moyenne:GetText()").eval().unwrap();
        assert!(moyenne.ends_with("66"), "niveau d'objet moyen : {moyenne}");
        for onglet in 1..=8 {
            lua.load(format!("Quest3DArmory_SelectTab({onglet})")).exec().unwrap_or_else(|e| panic!("onglet {onglet} : {e}"));
            // Aucune ligne ne doit afficher une valeur Lua brute (table rendue au lieu d'une liste).
            let brute: bool = lua
                .load("for _, e in ipairs((Quest3DArmory.affiche.listes or {})[Quest3DArmory.onglet] or {}) do if tostring(e[1]):find('^table:') then return true end end return false")
                .eval()
                .unwrap();
            assert!(!brute, "onglet {onglet} : valeur brute affichee");
        }
        // Instantane pour le cache, puis vue depuis ce cache (selection de personnage).
        lua.load("Quest3D_TestSnap = Quest3DArmory_Snapshot('player')").exec().expect("instantane");
        let objet: String = lua.load("return Quest3D_TestSnap.objets[16].nom").eval().unwrap();
        assert_eq!(objet, "Worn Shortsword");
        lua.load("Quest3DArmoryFrame:Hide(); Quest3D_TestSnap.entete.nom = 'Depuis le cache'; Quest3DArmory_ShowCache(Quest3D_TestSnap)").exec().unwrap();
        let nom: String = lua.load("return Quest3DArmoryFrame.nom:GetText()").eval().unwrap();
        assert_eq!(nom, "Depuis le cache");
        // Cache local : ecrit sur disque, relu dans un nouvel etat, affiche depuis la selection.
        let dossier = quest3d_plateforme::env::temp_dir().join(format!("q3d-armurerie-{}", std::process::id()));
        let _ = quest3d_plateforme::fs::remove_dir_all(&dossier);
        lua.load("UnitName = function() return 'Toile' end").exec().unwrap();
        let chemin = crate::armurerie_cache::ecrire_l_instantane(lua, &dossier).expect("instantane ecrit");
        assert!(chemin.ends_with("Toile.json") && chemin.existe());
        lua.load("Quest3DArmory_CacheData = nil; Quest3DArmoryFrame:Hide()").exec().unwrap();
        assert!(crate::armurerie_cache::charger_dans_lua(lua, &dossier, "Toile").expect("relu"));
        assert!(!crate::armurerie_cache::charger_dans_lua(lua, &dossier, "Inconnu").unwrap(), "sans fichier : rien");
        assert!(lua.load("return Quest3DArmory_ShowCache()").eval::<bool>().unwrap());
        let arme: String = lua.load("return Quest3DArmorySlot16.nom:GetText()").eval().unwrap();
        assert_eq!(arme, "Worn Shortsword", "objet relu depuis le fichier");
        let _ = quest3d_plateforme::fs::remove_dir_all(&dossier);
        lua.load("Quest3DArmory_Toggle('player')").exec().unwrap();
        assert!(!lua.load("return Quest3DArmoryFrame:IsShown()").eval::<bool>().unwrap(), "refermee par la meme touche");
        lua.load("Quest3DArmory_Toggle('player')").exec().unwrap();
        let mut gui_state = GuiState::default();
        let screen = Rect { x: 0.0, y: 0.0, w: 1365.0, h: 768.0 };
        let count = mount_ui_family(lua, &mut gui_state, UiFamily::Armory, screen).expect("montage");
        assert!(count > 50, "noeuds montes : {count}");
        for nom in ["Quest3DArmoryFrame", "Quest3DArmoryModel", "Quest3DArmorySlot1", "Quest3DArmorySlot18", "Quest3DArmoryTab8", "Quest3DArmoryCloseButton"] {
            assert!(gui_state.arena.by_name.contains_key(nom), "{nom} absent de l'arene");
        }
    }

    /// TSK-663 : chargement et montage de la famille Inspect (InspectFrame / Blizzard_InspectUI).
    #[test]
    fn test_inspect_family_init_and_mount() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        engine.state.write().player.exists = true;
        engine.state.write().player.name = "Observateur".into();
        engine.state.write().target = Some(quest3d_lua::UnitData {
            guid: 0x888,
            name: "Cible".into(),
            class_name: "Guerrier".into(),
            class_id: 1,
            race_name: "Orc".into(),
            race_id: 2,
            level: 80,
            health: 25000,
            max_health: 25000,
            power: 100,
            max_power: 100,
            base_mana: 0,
            base_health: 0,
            power_type: 1,
            is_dead: false,
            can_attack: false,
            exists: true,
            speed: 7.0,
            casting: None,
            channeling: None,
            auras: Vec::new(),
            ..Default::default()
        });

        init_inspect_lua(&engine, "wotlk-stock").expect("init inspect lua");

        let frame_exists: bool = engine.lua.load("return InspectFrame ~= nil").eval().unwrap();
        assert!(frame_exists, "InspectFrame doit exister");

        let paperdoll_exists: bool = engine.lua.load("return InspectPaperDollFrame ~= nil").eval().unwrap();
        assert!(paperdoll_exists, "InspectPaperDollFrame doit exister");

        let pvp_exists: bool = engine.lua.load("return InspectPVPFrame ~= nil").eval().unwrap();
        assert!(pvp_exists, "InspectPVPFrame doit exister");

        let talent_exists: bool = engine.lua.load("return InspectTalentFrame ~= nil").eval().unwrap();
        assert!(talent_exists, "InspectTalentFrame doit exister");

        let is_addon_loaded: bool = engine.lua.load("return IsAddOnLoaded('Blizzard_InspectUI')").eval().unwrap();
        assert!(is_addon_loaded, "Blizzard_InspectUI doit être marqué comme chargé");

        // Ouvrir InspectFrame pour la cible
        engine.lua.load("InspectFrame_Show('target')").exec().expect("InspectFrame_Show");
        let is_shown: bool = engine.lua.load("return InspectFrame:IsShown()").eval().unwrap();
        assert!(is_shown, "InspectFrame doit être affichée après InspectFrame_Show");

        let mut gui_state = GuiState::default();
        let screen = Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 };
        let count = mount_ui_family(&engine.lua, &mut gui_state, UiFamily::Inspect, screen)
            .expect("montage InspectFrame");
        assert!(count > 0, "au moins un noeud monté pour InspectFrame");
        assert!(gui_state.arena.by_name.contains_key("InspectFrame"));
        assert!(gui_state.arena.by_name.contains_key("InspectPaperDollFrame"));
    }

    /// TSK-1199 : `ACHIEVEMENT_EARNED` (haut fait 6, « Niveau 10 ») affiche l'alerte sans erreur Lua : le cadre
    /// cree par `AchievementAlertFrame_GetAlertFrame` porte son groupe d'animation `animIn`.
    #[test]
    fn tsk1199_l_alerte_de_haut_fait_s_affiche_sans_erreur() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        init_butin_lua(&engine, "wotlk-stock").unwrap();
        // `AlertFrame_AnimateIn` joue `frame.animIn`, `frame.glow.animIn` et `frame.shine.animIn` : les deux derniers
        // sont des animations de textures (`<Texture><Animations>`), jusqu'ici non compilees.
        let r: String = engine
            .eval("local f = CreateFrame('Button', 'ZzAlerteHautFait', UIParent, 'AchievementAlertFrameTemplate') return tostring(f.animIn ~= nil)..' '..tostring(f.glow and f.glow.animIn ~= nil)..' '..tostring(f.shine and f.shine.animIn ~= nil)")
            .unwrap();
        assert_eq!(r, "true true true");
    }

    /// TSK-681 : `START_LOOT_ROLL` ouvre une fenetre de jet montee dans l'arene, et un clic sur
    /// « Besoin » emet l'intention de jet correspondante.
    #[test]
    fn test_tsk681_group_loot_frame_shows_and_rolls() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        engine.state.write().player.exists = true;
        engine.state.write().jets_de_butin = vec![quest3d_lua::state::JetDeButin {
            id: 77,
            nom: "Lame du crepuscule".into(),
            icone: "Interface\\Icons\\INV_Sword_01".into(),
            quantite: 1,
            qualite: 4,
            masque: 15,
            annonce: true,
            delai_ms: 60000,
            ..Default::default()
        }];
        init_butin_lua(&engine, "wotlk-stock").expect("init butin lua");
        let mut gui_state = GuiState::default();
        let screen = Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 };
        mount_ui_family(&engine.lua, &mut gui_state, UiFamily::Loot, screen).expect("montage");
        for i in 1..=4 {
            assert!(gui_state.arena.by_name.contains_key(&format!("GroupLootFrame{i}")), "GroupLootFrame{i} monte");
        }
        engine.fire_event("START_LOOT_ROLL", &["77", "60000"]).expect("evenement");
        let visible: bool = engine.lua.load("return GroupLootFrame1:IsShown()").eval().unwrap();
        assert!(visible, "la fenetre de jet doit s'afficher");
        let nom: String = engine.lua.load("return GroupLootFrame1Name:GetText()").eval().unwrap();
        assert_eq!(nom, "Lame du crepuscule");
        engine.lua.load("GroupLootFrame1RollButton:GetScript('OnClick')(GroupLootFrame1RollButton)").exec().expect("clic besoin");
        let intentions = std::mem::take(&mut engine.state.write().intentions_butin);
        assert!(intentions.iter().any(|i| matches!(i, quest3d_lua::state::IntentionButin::Jet { .. })), "intention de jet emise : {intentions:?}");
    }

    /// TSK-710 : le bouton « Tout prendre » existe sur `LootFrame` et ramasse tous les objets.
    #[test]
    fn test_tsk710_loot_frame_loot_all_and_button_anchors() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        engine.state.write().player.exists = true;
        engine.state.write().butin_ouvert = true;
        engine.state.write().butin_argent = 500;
        engine.state.write().butin_objets = vec![
            quest3d_lua::state::ObjetDeButin {
                slot: 1,
                id: 1234,
                nom: "Crocs de loup".into(),
                icone: "Interface\\Icons\\INV_Misc_MonsterClaw_04".into(),
                quantite: 2,
                qualite: 1,
            },
            quest3d_lua::state::ObjetDeButin {
                slot: 2,
                id: 5678,
                nom: "Venin d'araignee".into(),
                icone: "Interface\\Icons\\INV_Misc_MonsterVenom_01".into(),
                quantite: 1,
                qualite: 2,
            },
        ];

        init_butin_lua(&engine, "wotlk-stock").expect("init butin lua");

        let loot_all_exists: bool = engine.lua.load("return LootFrameLootAllButton ~= nil").eval().unwrap();
        assert!(loot_all_exists, "LootFrameLootAllButton doit exister");

        let mut gui_state = GuiState::default();
        let screen = Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 };
        let count = mount_ui_family(&engine.lua, &mut gui_state, UiFamily::Loot, screen)
            .expect("montage LootFrame");
        assert!(count > 0, "au moins un noeud monté pour LootFrame");
        assert!(gui_state.arena.by_name.contains_key("LootFrame"));
        assert!(gui_state.arena.by_name.contains_key("LootFrameLootAllButton"));
        assert!(gui_state.arena.by_name.contains_key("LootButton1"));
        assert!(gui_state.arena.by_name.contains_key("LootButton2"));
        assert!(gui_state.arena.by_name.contains_key("LootButton3"));
        assert!(gui_state.arena.by_name.contains_key("LootButton4"));

        // Cliquer sur le bouton « Tout prendre » déclenche le ramassage de tous les slots
        engine.lua.load("LootFrameLootAllButton:GetScript('OnClick')(LootFrameLootAllButton)").exec().expect("clic tout prendre");
        let intentions = std::mem::take(&mut engine.state.write().intentions_butin);
        assert_eq!(intentions.len(), 3, "3 intentions de ramassage (1 argent + 2 objets)");
        assert_eq!(intentions[0], quest3d_lua::state::IntentionButin::Prendre(None));
        assert_eq!(intentions[1], quest3d_lua::state::IntentionButin::Prendre(Some(1)));
        assert_eq!(intentions[2], quest3d_lua::state::IntentionButin::Prendre(Some(2)));
    }

    /// TSK-712 : le texte des quêtes est visible à 100% d'opacité dès l'ouverture de QuestFrame (QUEST_FADING_DISABLE = 1).
    #[test]
    fn test_tsk712_quest_text_and_fading_disable() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        engine.state.write().player.exists = true;
        engine.state.write().player.name = "Druidou".into();
        engine.state.write().dialogue = quest3d_lua::state::DialogueLua {
            etape: quest3d_lua::state::EtapeDialogue::Detail,
            titre: "Une quete d'essai".into(),
            texte: "Rendez-vous a Teldrassil et rapportez 5 glands.".into(),
            objectifs: "Glands de Teldrassil: 0/5".into(),
            groupe_suggere: 0,
            choix: vec![],
            recompenses: vec![],
            argent: 100,
            xp: 250,
            ..Default::default()
        };

        init_dialogue_lua(&engine, "wotlk-stock").expect("init dialogue lua");

        let fading_disabled: String = engine.lua.load("return QUEST_FADING_DISABLE").eval().unwrap();
        assert_eq!(fading_disabled, "1", "QUEST_FADING_DISABLE doit être activé");

        // Simuler l'événement QUEST_DETAIL
        engine.fire_event("QUEST_DETAIL", &[]).expect("fire QUEST_DETAIL");

        let title: String = engine.lua.load("return QuestInfoTitleHeader:GetText()").eval().unwrap();
        assert_eq!(title, "Une quete d'essai");

        let desc: String = engine.lua.load("return QuestInfoDescriptionText:GetText()").eval().unwrap();
        assert_eq!(desc, "Rendez-vous a Teldrassil et rapportez 5 glands.");

        let fading_alpha: f32 = engine.lua.load("return QuestInfoFadingFrame:GetAlpha()").eval().unwrap_or(1.0);
        assert_eq!(fading_alpha, 1.0, "QuestInfoFadingFrame doit avoir une opacité de 1.0");

        let mut gui_state = GuiState::default();
        let screen = Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 };
        let count = mount_ui_family(&engine.lua, &mut gui_state, UiFamily::Dialogue, screen)
            .expect("montage QuestFrame");
        assert!(count > 0, "au moins un noeud monté pour QuestFrame");
        assert!(gui_state.arena.by_name.contains_key("QuestFrame"));
        assert!(gui_state.arena.by_name.contains_key("QuestInfoDescriptionText"));
    }
}


#[cfg(test)]
mod commandes_slash_apres_le_chat {
    use super::*;

    #[test]
    fn les_commandes_posees_avant_chatframe_survivent_a_sa_remise_a_zero() {
        let lua = Lua::new();
        lua.load(r#"SlashCmdList = {}; SLASH_QUEST3DSTREAM1 = "/stream"; SlashCmdList.QUEST3DSTREAM = function() LANCE = true end; SlashCmdList.SAY = function() end"#).exec().unwrap();
        lua.load(GARDER_LES_COMMANDES).exec().unwrap();
        // `ChatFrame.lua` : la table repart de zero, puis le client pose les siennes.
        lua.load(r#"SlashCmdList = { }; SlashCmdList.SAY = function() CLIENT = true end"#).exec().unwrap();
        lua.load(REPOSER_LES_COMMANDES).exec().unwrap();
        lua.load("SlashCmdList.QUEST3DSTREAM('start'); SlashCmdList.SAY('x')").exec().unwrap();
        assert!(lua.globals().get::<bool>("LANCE").unwrap(), "/stream revient");
        assert!(lua.globals().get::<bool>("CLIENT").unwrap(), "celle du client reste");
    }
}

#[cfg(test)]
mod tsk1061_fusion {
    use super::*;
    use quest3d_gui::widget::{WidgetArena, WidgetKind, WidgetNode};

    /// Une racine nommee et `n` descendants nommes, en arbre a deux niveaux.
    fn famille(arena: &mut WidgetArena, racine: &str, n: usize) {
        let r = arena.push(WidgetNode::new(racine, Some(WidgetKind::Frame)));
        arena.roots.push(r);
        let mut parent = r;
        for j in 0..n {
            let mut node = WidgetNode::new(format!("{racine}_{j}"), Some(WidgetKind::Texture));
            node.parent = Some(parent);
            let i = arena.push(node);
            arena.nodes[parent].children.push(i);
            if j % 10 == 0 {
                parent = i;
            }
        }
    }

    pub(super) fn famille_pub(arena: &mut WidgetArena, racine: &str, n: usize) {
        famille(arena, racine, n)
    }

    fn interface(familles: usize, taille: usize) -> GuiState {
        let mut arena = WidgetArena::default();
        for f in 0..familles {
            famille(&mut arena, &format!("Famille{f}"), taille);
        }
        let mut gui = GuiState::default();
        gui.load(arena, Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 });
        gui
    }

    /// TSK-1061 : une plaque deplacee en place emmene tout son sous-arbre, et son ancre reste
    /// celle qu'aurait posee `SetPoint` : un calcul complet retrouve les memes rectangles.
    #[test]
    fn une_plaque_decalee_en_place_egale_un_calcul_complet() {
        use quest3d_gui::widget::{Anchor, AnchorPoint};
        let ecran = Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 };
        let mut arena = WidgetArena::default();
        let mut plaque = WidgetNode::new("NamePlate1", Some(WidgetKind::Frame));
        plaque.width = Some(100.0);
        plaque.height = Some(20.0);
        plaque.anchors.push(Anchor { point: AnchorPoint::Bottom, relative_to: None, relative_point: AnchorPoint::BottomLeft, offset_x: 300.0, offset_y: -200.0 });
        let p = arena.push(plaque);
        arena.roots.push(p);
        let mut barre = WidgetNode::new("NamePlate1Barre", Some(WidgetKind::Texture));
        barre.parent = Some(p);
        barre.width = Some(50.0);
        barre.height = Some(5.0);
        barre.anchors.push(Anchor { point: AnchorPoint::TopLeft, relative_to: None, relative_point: AnchorPoint::TopLeft, offset_x: 4.0, offset_y: -2.0 });
        let b = arena.push(barre);
        arena.nodes[p].children.push(b);
        let mut gui = GuiState::default();
        gui.load(arena, ecran);
        assert!(decaler_le_cadre(&mut gui, "NamePlate1", (300.0, 200.0), (340.0, 250.0)));
        let complet = quest3d_gui::layout::solve_layout(&gui.arena, ecran);
        for i in [p, b] {
            let (a, c) = (gui.rects[&i], complet[&i]);
            assert!((a.x - c.x).abs() < 0.01 && (a.y - c.y).abs() < 0.01, "{i} : {a:?} contre {c:?}");
        }
        assert!(!decaler_le_cadre(&mut gui, "NamePlate1", (0.0, 0.0), (10.0, 10.0)), "ancre inattendue : reconstruction");
    }

    /// TSK-1061 : republier une famille ne doit couter que sa taille, pas celle de l'interface
    /// entiere ; l'arene et l'index des noms restent ceux d'un chargement complet.
    #[test]
    fn republier_une_famille_garde_l_arene_coherente() {
        let ecran = Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 };
        let mut gui = interface(300, 200);
        let total = gui.arena.nodes.len();
        let debut = quest3d_plateforme::time::Instant::now();
        for _ in 0..10 {
            let mut sous = WidgetArena::default();
            famille(&mut sous, "Famille7", 200);
            merge_lua_sub_arena_into_gui_state(&mut gui, sous, &["Famille7"], ecran);
        }
        let par_fusion = debut.elapsed().as_secs_f64() * 100.0;
        eprintln!("[tsk1061] {total} noeuds, {par_fusion:.2} ms par fusion");
        assert_eq!(gui.arena.nodes.len(), total);
        for (nom, &i) in &gui.arena.by_name {
            assert_eq!(&gui.arena.nodes[i].name, nom);
        }
        assert_eq!(gui.arena.by_name.len(), total);
        for (i, node) in gui.arena.nodes.iter().enumerate() {
            for &c in &node.children {
                assert_eq!(gui.arena.nodes[c].parent, Some(i));
            }
        }
        assert_eq!(gui.rects.len(), quest3d_gui::layout::solve_layout(&gui.arena, ecran).len());
        remove_lua_sub_arena_from_gui_state(&mut gui, &["Famille7"], ecran);
        assert_eq!(gui.arena.nodes.len(), total - 201);
        assert!(!gui.arena.by_name.contains_key("Famille7_3"));
        assert_eq!(gui.arena.nodes[gui.arena.by_name["Famille8_3"]].name, "Famille8_3");
    }
}

#[cfg(test)]
mod tsk1061_decomposition {
    use super::*;
    use quest3d_gui::widget::WidgetArena;

    #[test]
    fn tsk1061_cout_des_etapes_de_la_fusion() {
        let ecran = Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 };
        let mut arena = WidgetArena::default();
        for f in 0..300 {
            super::tsk1061_fusion::famille_pub(&mut arena, &format!("Famille{f}"), 200);
        }
        let mut gui = GuiState::default();
        gui.load(arena, ecran);
        let t = quest3d_plateforme::time::Instant::now();
        let table = retirer_les_sous_arbres(&mut gui.arena, &["Famille7"]).unwrap();
        let retrait = t.elapsed();
        let t = quest3d_plateforme::time::Instant::now();
        let mut rects = std::mem::take(&mut gui.rects);
        table.renumeroter(&mut rects);
        let remap = t.elapsed();
        let mut sous = WidgetArena::default();
        super::tsk1061_fusion::famille_pub(&mut sous, "Famille7", 200);
        let offset = gui.arena.nodes.len();
        let t = quest3d_plateforme::time::Instant::now();
        for mut node in sous.nodes {
            node.parent = node.parent.map(|p| p + offset);
            node.children = node.children.iter().map(|&c| c + offset).collect();
            gui.arena.push(node);
        }
        let injection = t.elapsed();
        let t = quest3d_plateforme::time::Instant::now();
        let rects = quest3d_gui::layout::solve_layout_partiel(&gui.arena, ecran, rects);
        let solve = t.elapsed();
        let t = quest3d_plateforme::time::Instant::now();
        let _d = quest3d_gui::layout::rectangles_de_decoupe_depuis(&gui.arena, &rects, offset);
        let decoupe = t.elapsed();
        eprintln!("[tsk1061] retrait {retrait:?} remap {remap:?} injection {injection:?} solve {solve:?} decoupe {decoupe:?}");
    }
}

#[cfg(test)]
mod tests_menu_de_la_cible {
    use super::*;

    fn entrees_du_menu(guid_cible: u64, attaquable: bool) -> Vec<String> {
        let engine = LuaEngine::new().expect("moteur Lua");
        init_hud_lua(&engine, "wotlk-stock").expect("HUD");
        {
            let mut st = engine.state.write();
            st.player.guid = 0x11;
            st.player.name = "Moi".into();
            st.player.exists = true;
            st.target = Some(quest3d_lua::UnitData { guid: guid_cible, name: "Botanix".into(), class_id: 1, race_id: 1, level: 80, health: 100, max_health: 100, exists: true, can_attack: attaquable, ..Default::default() });
        }
        engine
            .lua
            .load(
                r#"
            TargetFrame:Show()
            TargetFrame:GetScript("OnClick")(TargetFrame, "RightButton")
            local v = {}
            for i = 1, DropDownList1.numButtons do v[#v+1] = tostring(_G["DropDownList1Button" .. i].value) end
            return v
        "#,
            )
            .eval::<Vec<String>>()
            .expect("clic droit sur le portrait")
    }

    /// TSK-1205 : clic droit sur le portrait d'un autre joueur (un bot compris) : Chuchoter, Inviter,
    /// Echanger et Suivre manquaient (`UnitCanCooperate` ne repondait vrai que pour soi-meme).
    #[test]
    fn le_menu_d_un_autre_joueur_propose_chuchoter_et_inviter() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let v = entrees_du_menu(0x55, false);
        for e in ["WHISPER", "INVITE", "TRADE", "FOLLOW"] {
            assert!(v.iter().any(|x| x == e), "{e} absent : {v:?}");
        }
        // Cliquer « Inviter » part au serveur (intention d'invitation au nom de la cible).
        let engine = LuaEngine::new().expect("moteur Lua");
        init_hud_lua(&engine, "wotlk-stock").expect("HUD");
        {
            let mut st = engine.state.write();
            st.player.guid = 0x11;
            st.player.exists = true;
            st.target = Some(quest3d_lua::UnitData { guid: 0x55, name: "Botanix".into(), exists: true, ..Default::default() });
        }
        let erreur: String = engine
            .lua
            .load(
                r#"
            TargetFrame:Show()
            TargetFrame:GetScript("OnClick")(TargetFrame, "RightButton")
            for i = 1, DropDownList1.numButtons do
                local b = _G["DropDownList1Button" .. i]
                if b.value == "INVITE" then
                    local ok, e = pcall(b:GetScript("OnClick"), b, "LeftButton")
                    return ok and "" or tostring(e)
                end
            end
            return "INVITE absent"
        "#,
            )
            .eval()
            .unwrap();
        assert_eq!(erreur, "");
        let intentions = format!("{:?}", engine.state.read().intentions_sociales);
        assert!(intentions.contains("InviterGroupe") && intentions.contains("Botanix"), "{intentions}");

        // Une creature (GUID de PNJ) ou un joueur hostile : pas de groupe ni de chuchotement.
        for (guid, hostile) in [(0xF130_0000_0000_0042, false), (0x56, true)] {
            let v = entrees_du_menu(guid, hostile);
            assert!(!v.iter().any(|x| x == "WHISPER" || x == "INVITE"), "{guid:#x} : {v:?}");
        }
    }
}
