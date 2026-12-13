//! TSK-154 -- table centrale action -> touche, remplaçant les
//! `KeyCode::...` en dur dispersés par fichier (`main.rs`, `minimap.rs`),
//! persistée entre lancements (même pattern JSON que
//! `connection.rs::{config_path,load_saved,save}`). L'écran de
//! réassignation dynamique est le panneau FrameXML natif
//! `keybinding_native::keybinding_native_ui_system` (TSK-454 étape 3.8).

use std::collections::HashMap;
use std::path::PathBuf;

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// Une action mappable à une touche. Un nouveau contrôle ajouté au jeu
/// doit avoir sa propre variante ici (touche dédiée, jamais partagée
/// avec une autre action) plutôt qu'un `KeyCode::...` en dur dans son
/// module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[allow(clippy::enum_variant_names)] // TSK-1417 : noms des actions serialises dans les reglages (ActionBarN), a ne pas renommer
pub enum Action {
    CycleCameraMode,
    ToggleMenu,
    ToggleCursorCapture,
    ToggleMinimap,
    ToggleKeybindingsMenu,
    /// TSK-155 -- panneau des quêtes en cours du personnage.
    ToggleQuestTracker,
    /// TSK-156 -- affichage vie/mana/énergie des mobs à proximité.
    ToggleNameplateStats,
    /// TSK-157 -- fiche du personnage (stats de base + équipement).
    TogglePlayerSheet,
    /// TSK-104 -- journal de combat (dégâts de mêlée, incantations).
    ToggleCombatLog,
    /// TSK-162 -- cible le mob (créature vivante) le plus proche.
    TargetNearestEnemy,
    /// TSK-162 -- démarre/arrête l'auto-attack mêlée sur la cible sélectionnée.
    EngageCombat,
    /// TSK-164 -- interagit avec le PNJ donneur de quête le plus proche (gossip).
    Interact,
    /// TSK-165 -- déconnecte la session monde et retourne à l'écran de choix des personnages.
    LogoutToCharSelect,
    /// TSK-170 -- ouvre/ferme l'inventaire et les sacs.
    ToggleInventory,
    /// TSK-179 -- libère l'esprit du personnage mort ou ressuscite auprès du Gardien des âmes.
    ReleaseSpiritOrResurrect,
    /// TSK-180 -- Livre des sorts (grimoire).
    ToggleSpellbook,
    /// TSK-180 -- Barre d'actions (slots 1 à 10).
    ActionBar1,
    ActionBar2,
    ActionBar3,
    ActionBar4,
    ActionBar5,
    ActionBar6,
    ActionBar7,
    ActionBar8,
    ActionBar9,
    ActionBar10,
    /// TSK-199 -- Panneau des réglages visuels et graphiques.
    ToggleVisualOptions,
    /// TSK-218 -- Saut du personnage (espace par défaut).
    Jump,
    /// TSK-272 -- Métiers et recettes d'artisanat.
    ToggleProfessionsMenu,
    /// TSK-204 -- Arbre de talents et spécialisations.
    ToggleTalentsMenu,
    /// TSK-105 -- Fenêtre et saisie du chat.
    ToggleChatLog,
    /// TSK-236 -- Affichage des Auras (Buffs & Débuffs).
    ToggleAuras,
    /// TSK-352 -- Capture d'écran in-game (enregistrée dans screenshots/).
    TakeScreenshot,
    /// TSK-404 -- Rengainer / Dégainer les armes (Sheath / Unsheath).
    ToggleSheath,
    /// TSK-482 -- Caméra drone tactique 3D temps réel (fenêtre détachable/repositionnable).
    ToggleTacticalDrone,
    /// TSK-646 -- Recherche de donjons (LFD / LFG).
    ToggleLFD,
    // TSK-674 -- Panneaux montes par le client mais qu'aucune touche
    // n'atteignait. Ils naissent **sans touche** (`default_key` rend `None`) :
    // leur donner un defaut d'office aurait pioche dans les touches deja
    // choisies par le joueur. Le menu des touches les liste pour qu'on puisse
    // les essayer.
    /// Panneau des options video du client (FrameXML), distinct du panneau
    /// natif de `ToggleVisualOptions`.
    ToggleClientVideoOptions,
    /// Journal des quetes du client (`QuestLogFrame`), distinct du suivi de
    /// quetes de `ToggleQuestTracker`.
    ToggleQuestLogPanel,
    /// Liste sociale (amis, guilde, qui).
    ToggleSocialPanel,
    /// Hauts faits.
    ToggleAchievementPanel,
    /// Carte du monde.
    ToggleWorldMapPanel,
    /// JcJ, champs de bataille et arenes.
    TogglePvpPanel,
    /// Banque -- ouverte par le serveur en jeu, la touche sert a l'essayer.
    ToggleBankPanel,
    /// Marchand -- meme reserve que la banque.
    ToggleMerchantPanel,
    /// Hotel des ventes -- meme reserve.
    ToggleAuctionPanel,
    /// Maitre de vol -- meme reserve.
    ToggleTaxiPanel,
    /// Courrier -- meme reserve.
    ToggleMailPanel,
    /// TSK-1032 -- armurerie plein ecran (addon `Quest3D_Armory`).
    ToggleArmory,
    // Ces actions remplacent des touches codees en dur dans les systemes : une
    // touche qu'on ne peut pas changer depuis le menu entrait en conflit en
    // silence avec celles qu'on y choisit (F12 prenait a la fois la
    // deconnexion et la capture d'ecran).
    /// Plein ecran / fenetre (etait F11, Alt+Entree et Cmd+F en dur).
    ToggleFullscreen,
    /// TSK-957 : enregistrement video de la vue (demarrer / arreter).
    ToggleRecording,
    /// TSK-962 : panneau du profileur.
    ToggleProfiler,
    /// TSK-985 : commandes de relecture d'un journal de paquets (sans effet hors `--replay`).
    ReplayPause,
    ReplayFaster,
    ReplaySlower,
    ReplayForward,
    ReplayBack,
    ReplayRestart,
    /// Avancer.
    MoveForward,
    /// Reculer.
    MoveBackward,
    /// Pas de cote a gauche.
    StrafeLeft,
    /// Pas de cote a droite.
    StrafeRight,
    /// Descendre en vol ou a la nage ; monter passe par `Jump`.
    Descend,
    /// Maintenue, fait marcher au lieu de courir.
    WalkModifier,
    /// Ouvre la saisie du chat avec `/` deja tape.
    OpenChatCommand,
    /// Inspecter la cible (`InspectUnit`).
    InspectTarget,
    /// Proposer un echange a la cible (`InitiateTrade`).
    TradeWithTarget,
    /// Menu de teleportation (outil de developpement), distinct du menu de
    /// jeu qu'ouvre Echap en mode Lua.
    ToggleTeleportMenu,
    /// Aide et tickets MJ (`HelpFrame`).
    ToggleHelpPanel,
    /// TSK-1439 -- vue du dessus facon Diablo (choix du contexte : survie ou jeu libre).
    BasculerVueDessus,
}

impl Action {
    pub const ALL: &'static [Action] = &[
        Action::CycleCameraMode,
        Action::ToggleMenu,
        Action::ToggleCursorCapture,
        Action::ToggleMinimap,
        Action::ToggleKeybindingsMenu,
        Action::ToggleQuestTracker,
        Action::ToggleNameplateStats,
        Action::TogglePlayerSheet,
        Action::ToggleCombatLog,
        Action::TargetNearestEnemy,
        Action::EngageCombat,
        Action::Interact,
        Action::LogoutToCharSelect,
        Action::ToggleInventory,
        Action::ReleaseSpiritOrResurrect,
        Action::ToggleSpellbook,
        Action::ActionBar1,
        Action::ActionBar2,
        Action::ActionBar3,
        Action::ActionBar4,
        Action::ActionBar5,
        Action::ActionBar6,
        Action::ActionBar7,
        Action::ActionBar8,
        Action::ActionBar9,
        Action::ActionBar10,
        Action::ToggleVisualOptions,
        Action::Jump,
        Action::ToggleProfessionsMenu,
        Action::ToggleTalentsMenu,
        Action::ToggleChatLog,
        Action::ToggleAuras,
        Action::TakeScreenshot,
        Action::ToggleSheath,
        Action::ToggleTacticalDrone,
        Action::ToggleLFD,
        Action::ToggleClientVideoOptions,
        Action::ToggleQuestLogPanel,
        Action::ToggleSocialPanel,
        Action::ToggleAchievementPanel,
        Action::ToggleWorldMapPanel,
        Action::TogglePvpPanel,
        Action::ToggleBankPanel,
        Action::ToggleMerchantPanel,
        Action::ToggleAuctionPanel,
        Action::ToggleTaxiPanel,
        Action::ToggleMailPanel,
        Action::ToggleArmory,
        Action::ToggleFullscreen,
        Action::ToggleRecording,
        Action::ToggleProfiler,
        Action::ReplayPause,
        Action::ReplayFaster,
        Action::ReplaySlower,
        Action::ReplayForward,
        Action::ReplayBack,
        Action::ReplayRestart,
        Action::MoveForward,
        Action::MoveBackward,
        Action::StrafeLeft,
        Action::StrafeRight,
        Action::Descend,
        Action::WalkModifier,
        Action::OpenChatCommand,
        Action::InspectTarget,
        Action::TradeWithTarget,
        Action::ToggleTeleportMenu,
        Action::ToggleHelpPanel,
        Action::BasculerVueDessus,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Action::CycleCameraMode => "Changer de caméra (Orbite/FPS/Suivi)",
            Action::ToggleMenu => "Menu du jeu",
            Action::ToggleCursorCapture => "Libérer/capturer la souris",
            Action::ToggleMinimap => "Minimap",
            Action::ToggleKeybindingsMenu => "Menu des touches",
            Action::ToggleQuestTracker => "Suivi de quêtes",
            Action::ToggleNameplateStats => "Barres de vie/mana des mobs",
            Action::TogglePlayerSheet => "Fiche du personnage",
            Action::ToggleCombatLog => "Journal de combat",
            Action::TargetNearestEnemy => "Cibler le mob le plus proche",
            Action::EngageCombat => "Engager/arrêter le combat",
            Action::Interact => "Interagir avec un PNJ (dialogue/quête)",
            Action::LogoutToCharSelect => "Déconnexion (retour sélection personnage)",
            Action::ToggleInventory => "Inventaire (Sacs & Sac à dos)",
            Action::ReleaseSpiritOrResurrect => "Libérer l'esprit / Ressusciter (cimetière/Gardien)",
            Action::ToggleSpellbook => "Grimoire / Livre des sorts",
            Action::ActionBar1 => "Barre d'action - Sort 1",
            Action::ActionBar2 => "Barre d'action - Sort 2",
            Action::ActionBar3 => "Barre d'action - Sort 3",
            Action::ActionBar4 => "Barre d'action - Sort 4",
            Action::ActionBar5 => "Barre d'action - Sort 5",
            Action::ActionBar6 => "Barre d'action - Sort 6",
            Action::ActionBar7 => "Barre d'action - Sort 7",
            Action::ActionBar8 => "Barre d'action - Sort 8",
            Action::ActionBar9 => "Barre d'action - Sort 9",
            Action::ActionBar10 => "Barre d'action - Sort 10",
            Action::ToggleVisualOptions => "Options graphiques & résolution",
            Action::Jump => "Sauter",
            Action::ToggleProfessionsMenu => "Métiers & Recettes d'Artisanat",
            Action::ToggleTalentsMenu => "Arbre de Talents & Spécialisations",
            Action::ToggleChatLog => "Ouvrir / Fermer la saisie du Chat",
            Action::ToggleAuras => "Affichage des Auras (Buffs & Débuffs)",
            Action::TakeScreenshot => "Capture d'écran (sauvegardée dans screenshots/)",
            Action::ToggleSheath => "Rengainer / Dégainer les armes (Sheath / Unsheath)",
            Action::ToggleTacticalDrone => "Caméra drone tactique (3D temps réel)",
            Action::ToggleLFD => "Recherche de donjons (LFD)",
            Action::ToggleClientVideoOptions => "Options vidéo du client (FrameXML)",
            Action::ToggleQuestLogPanel => "Journal des quêtes (client)",
            Action::ToggleSocialPanel => "Social (amis, guilde, qui)",
            Action::ToggleAchievementPanel => "Hauts faits",
            Action::ToggleWorldMapPanel => "Carte du monde",
            Action::TogglePvpPanel => "JcJ, champs de bataille et arènes",
            Action::ToggleBankPanel => "Banque (essai)",
            Action::ToggleMerchantPanel => "Marchand (essai)",
            Action::ToggleAuctionPanel => "Hôtel des ventes (essai)",
            Action::ToggleTaxiPanel => "Maître de vol (essai)",
            Action::ToggleMailPanel => "Courrier (essai)",
            Action::ToggleArmory => "Armurerie",
            Action::ToggleFullscreen => "Plein écran / fenêtre",
            Action::ToggleRecording => "Enregistrer la vidéo (marche / arrêt)",
            Action::ToggleProfiler => "Profileur (panneau)",
            Action::ReplayPause => "Replay : pause / reprise",
            Action::ReplayFaster => "Replay : plus vite",
            Action::ReplaySlower => "Replay : moins vite",
            Action::ReplayForward => "Replay : +10 s",
            Action::ReplayBack => "Replay : -10 s",
            Action::ReplayRestart => "Replay : recommencer",
            Action::MoveForward => "Avancer",
            Action::MoveBackward => "Reculer",
            Action::StrafeLeft => "Pas de côté à gauche",
            Action::StrafeRight => "Pas de côté à droite",
            Action::Descend => "Descendre (vol, nage)",
            Action::WalkModifier => "Marcher (maintenir)",
            Action::OpenChatCommand => "Chat : commande (/)",
            Action::InspectTarget => "Inspecter la cible",
            Action::TradeWithTarget => "Échanger avec la cible",
            Action::ToggleTeleportMenu => "Menu de téléportation (dév.)",
            Action::ToggleHelpPanel => "Aide / ticket MJ",
            Action::BasculerVueDessus => "Vue du dessus (façon Diablo)",
        }
    }

    /// Touche d'origine (avant TSK-154) pour les actions déjà en jeu ---
    /// migrées telles quelles pour ne pas surprendre les habitudes déjà
    /// prises (`Tab`/`Escape`/`$`/`M`) --- et une touche dédiée par
    /// nouvelle action (TSK-155/156/157), jamais partagée.
    /// La touche d'usine, ou `None` pour une action livree **non assignee**
    /// (TSK-674) : les panneaux ajoutes pour l'essai n'ont pas de touche tant
    /// que le joueur ne leur en donne pas une.
    fn default_key(self) -> Option<KeyCode> {
        Some(match self {
            Action::CycleCameraMode => KeyCode::Tab,
            Action::ToggleMenu => KeyCode::Escape,
            Action::ToggleCursorCapture => KeyCode::BracketRight,
            // 2026-11-04 (demande de l'utilisateur) : M ouvre la carte du monde, comme dans le client
            // d'origine ; la bascule de la minimap n'a plus de touche d'usine.
            Action::ToggleWorldMapPanel => KeyCode::KeyM,
            Action::ToggleKeybindingsMenu => KeyCode::F10,
            Action::ToggleQuestTracker => KeyCode::KeyL,
            Action::TogglePlayerSheet => KeyCode::KeyC,
            Action::ToggleCombatLog => KeyCode::KeyJ,
            Action::TargetNearestEnemy => KeyCode::KeyT,
            Action::EngageCombat => KeyCode::KeyR,
            Action::Interact => KeyCode::KeyF,
            Action::LogoutToCharSelect => KeyCode::F12,
            Action::ToggleInventory => KeyCode::KeyB,
            Action::ReleaseSpiritOrResurrect => KeyCode::KeyX,
            Action::ToggleSpellbook => KeyCode::KeyP,
            Action::ActionBar1 => KeyCode::Digit1,
            Action::ActionBar2 => KeyCode::Digit2,
            Action::ActionBar3 => KeyCode::Digit3,
            Action::ActionBar4 => KeyCode::Digit4,
            Action::ActionBar5 => KeyCode::Digit5,
            Action::ActionBar6 => KeyCode::Digit6,
            Action::ActionBar7 => KeyCode::Digit7,
            Action::ActionBar8 => KeyCode::Digit8,
            Action::ActionBar9 => KeyCode::Digit9,
            Action::ActionBar10 => KeyCode::Digit0,
            Action::ToggleVisualOptions => KeyCode::Equal,
            Action::Jump => KeyCode::Space,
            Action::ToggleProfessionsMenu => KeyCode::KeyK,
            Action::ToggleTalentsMenu => KeyCode::KeyN,
            Action::ToggleChatLog => KeyCode::Enter,
            Action::ToggleAuras => KeyCode::KeyU,
            // TSK-1188 : Page suivante, demandee par l'utilisateur (2026-11-10) ; Impr. ecran manque aux claviers Mac.
            Action::TakeScreenshot => KeyCode::PageDown,
            Action::ToggleSheath => KeyCode::KeyZ,
            Action::ToggleTacticalDrone => KeyCode::KeyH,
            Action::ToggleLFD => KeyCode::KeyI,
            // TSK-1032 : demande de l'utilisateur (2026-11-04), Y etait libre.
            Action::ToggleArmory => KeyCode::KeyY,
            // TSK-626 : la touche `^` d'un clavier AZERTY, demandee par
            // l'utilisateur. `KeyCode` est physique : c'est la position du `[`
            // en QWERTY, et la touche morte y remonte bien a l'appui. Elle
            // etait sur `)` (TSK-677) faute de choix exprime.
            Action::ToggleClientVideoOptions => KeyCode::BracketLeft,
            Action::ToggleFullscreen => KeyCode::F11,
            Action::ToggleRecording => KeyCode::F9,
            Action::ToggleProfiler => KeyCode::F8,
            Action::ReplayPause => KeyCode::Pause,
            Action::ReplayFaster => KeyCode::PageUp,
            Action::ReplaySlower => KeyCode::Delete,
            Action::ReplayForward => KeyCode::End,
            Action::ReplayBack => KeyCode::Insert,
            Action::ReplayRestart => KeyCode::Home,
            Action::MoveForward => KeyCode::KeyW,
            Action::MoveBackward => KeyCode::KeyS,
            Action::StrafeLeft => KeyCode::KeyA,
            Action::StrafeRight => KeyCode::KeyD,
            Action::Descend => KeyCode::ControlLeft,
            Action::WalkModifier => KeyCode::ShiftLeft,
            Action::OpenChatCommand => KeyCode::Slash,
            // TSK-1439 : F6 etait libre (F7 ouvre la survie).
            Action::BasculerVueDessus => KeyCode::F6,
            Action::ToggleQuestLogPanel
            | Action::ToggleSocialPanel
            | Action::ToggleAchievementPanel
            | Action::ToggleMinimap
            | Action::TogglePvpPanel
            | Action::ToggleBankPanel
            | Action::ToggleMerchantPanel
            | Action::ToggleAuctionPanel
            | Action::ToggleTaxiPanel
            | Action::ToggleMailPanel
            | Action::InspectTarget
            | Action::TradeWithTarget
            | Action::ToggleTeleportMenu
            | Action::ToggleHelpPanel
            // TSK-692 : V est NAMEPLATES du client (`TOUCHES_DU_CLIENT`) ; le cycle des modes
            // Quest3D reste assignable mais n'a plus de touche d'usine.
            | Action::ToggleNameplateStats => return None,
        })
    }
}

/// Table active action -> touche. `Default` charge la config sauvegardée
/// (`load()`) et complète les actions manquantes (nouvelles depuis la
/// dernière sauvegarde) avec leur touche par défaut.
#[derive(Resource, Clone)]
pub struct KeyBindings(HashMap<Action, KeyCode>, bool, Option<RoutageLua>);

impl Default for KeyBindings {
    fn default() -> Self {
        let mut map = load().unwrap_or_default();
        migrer_la_touche_v(&mut map);
        for action in Action::ALL {
            if let Some(defaut) = action.default_key() {
                map.entry(*action).or_insert(defaut);
            }
        }
        resoudre_les_conflits(&mut map);
        Self(map, false, None)
    }
}

/// TSK-673 -- rend une touche a une seule action.
///
/// `action_using` empeche d'en poser deux sur la meme touche depuis le menu,
/// mais rien ne relisait le fichier deja sauvegarde : une config portant
/// `ToggleTalentsMenu` et `ToggleNameplateStats` toutes deux sur `N` faisait
/// partir les deux systemes a chaque frappe. La completion par defaut juste
/// au-dessus peut aussi creer le doublon, en donnant a une action nouvelle une
/// touche qu'une ancienne s'etait deja fait attribuer.
///
/// Regle : **celui dont c'est la touche par defaut la garde.** Les autres
/// reviennent a leur propre defaut s'il est libre. Un conflit qu'on ne sait pas
/// denouer est laisse en place, mais dit a voix haute -- le taire etait
/// justement le defaut.
#[allow(clippy::map_entry)] // TSK-1417 : l'entree emprunterait la table pendant la lecture de prises (le correctif automatique ne compilait pas)
fn resoudre_les_conflits(map: &mut HashMap<Action, KeyCode>) {
    let mut prises: HashMap<KeyCode, Action> = HashMap::new();
    // TSK-1137 : les touches du replay (TSK-985 : Fin, Inser, Page suiv....) ne servent que pendant un replay ;
    // elles ne reprennent pas une touche choisie par le joueur pour une action du jeu (capture d'ecran sur Fin).
    let ordre: Vec<&Action> = Action::ALL.iter().filter(|a| !a.est_du_replay()).chain(Action::ALL.iter().filter(|a| a.est_du_replay())).collect();

    for action in ordre.iter().copied().filter(|a| !a.est_du_replay()) {
        let Some(defaut) = action.default_key() else { continue };
        if map.get(action) == Some(&defaut) {
            prises.insert(defaut, *action);
        }
    }

    for action in ordre {
        let Some(&touche) = map.get(action) else { continue };
        match prises.get(&touche) {
            Some(proprietaire) if proprietaire == action => continue,
            None => {
                prises.insert(touche, *action);
            }
            Some(proprietaire) => {
                // Sans defaut a soi (TSK-674), l'action perd simplement sa
                // touche : la rendre non assignee vaut mieux que de laisser
                // deux systemes partir sur la meme frappe.
                let Some(repli) = action.default_key() else {
                    warn!(
                        "[keybindings] « {} » occupait {:?}, deja pris par « {} » : laissee non assignee",
                        action.label(), touche, proprietaire.label(),
                    );
                    map.remove(action);
                    continue;
                };
                if prises.contains_key(&repli) && action.est_du_replay() {
                    warn!("[keybindings] « {} » cede {:?} a « {} » : laissee non assignee", action.label(), touche, proprietaire.label());
                    map.remove(action);
                } else if prises.contains_key(&repli) {
                    warn!(
                        "[keybindings] « {} » et « {} » partagent {:?}, et le defaut de la seconde est pris : conflit laisse en place",
                        proprietaire.label(), action.label(), touche,
                    );
                } else {
                    warn!(
                        "[keybindings] « {} » occupait {:?}, deja pris par « {} » : rendue a son defaut {:?}",
                        action.label(), touche, proprietaire.label(), repli,
                    );
                    map.insert(*action, repli);
                    prises.insert(repli, *action);
                }
            }
        }
    }
}

impl Action {
    fn est_du_replay(&self) -> bool {
        matches!(
            self,
            Action::ReplayPause | Action::ReplayFaster | Action::ReplaySlower | Action::ReplayForward | Action::ReplayBack | Action::ReplayRestart
        )
    }
}

impl KeyBindings {
    /// Une zone de saisie a-t-elle le focus ? Tenu a jour par
    /// `suivre_la_saisie_system`.
    pub fn saisie_en_cours(&self) -> bool {
        self.1
    }

    /// `None` = action non assignee : aucune frappe ne la declenche.
    pub fn key_for(&self, action: Action) -> Option<KeyCode> {
        if let Some(k) = self.0.get(&action) {
            return Some(*k);
        }
        // TSK-1188 : le defaut ne revient que s'il est libre ; sinon l'action cedee reprenait sa
        // touche (Replay +10 s sur Fin, quand le joueur y a mis la capture d'ecran, qui la perdait).
        let defaut = action.default_key()?;
        (!self.0.iter().any(|(a, k)| *a != action && *k == defaut)).then_some(defaut)
    }

    /// Retire la touche d'une action, la laissant non assignee.
    pub fn clear(&mut self, action: Action) {
        self.0.remove(&action);
    }

    pub fn set(&mut self, action: Action, key: KeyCode) {
        self.0.insert(action, key);
    }

    /// Une autre action est-elle déjà sur cette touche ? -- consulté par
    /// `keybindings_ui_system` avant de valider un remap, pour ne jamais
    /// laisser deux actions partager la même touche silencieusement.
    pub fn action_using(&self, key: KeyCode, except: Action) -> Option<Action> {
        Action::ALL.iter().copied().find(|&a| a != except && self.key_for(a) == Some(key))
    }

    pub fn reset_to_defaults(&mut self) {
        self.0.clear();
        for action in Action::ALL {
            if let Some(defaut) = action.default_key() {
                self.0.insert(*action, defaut);
            }
        }
    }
}

/// L'action est-elle maintenue ? -- pour les deplacements, qui durent.
pub fn action_pressed(bindings: &KeyBindings, keys: &ButtonInput<KeyCode>, action: Action) -> bool {
    // TSK-975 : la manette tient l'action comme une touche (hors saisie de texte).
    if !bindings.1 && crate::manette::manette_tient(action) {
        return true;
    }
    if let Some(routage) = bindings.2.as_ref().filter(|_| action.commande().is_some()) {
        return !bindings.1 && routage.maintenues.contains(&action);
    }
    !bindings.1 && bindings.key_for(action).is_some_and(|touche| keys.pressed(touche))
}

/// Seule action que l'on frappe en cours de saisie : Entree valide la ligne.
fn vaut_pendant_la_saisie(action: Action) -> bool {
    action == Action::ToggleChatLog
}

/// Recopie l'etat du focus de saisie dans `KeyBindings`, avant tout systeme
/// qui lit une touche.
///
/// Sans lui, une lettre tapee dans le chat partait aussi vers son action :
/// taper « b » ouvrait les sacs, « k » les metiers. Le chat natif s'en
/// protegeait lui-meme ; le chat du FrameXML, lui, n'avait personne.
pub fn suivre_la_saisie_system(
    focus: Option<Res<quest3d_gui::GuiFocusState>>,
    mut bindings: ResMut<KeyBindings>,
) {
    let en_cours = focus.is_some_and(|f| f.focused.is_some());
    if bindings.1 != en_cours {
        bindings.1 = en_cours;
    }
}

/// Remplace `keys.just_pressed(KeyCode::...)` dans tous les systèmes de
/// contrôle -- la touche effective vient de `KeyBindings`, pas d'une
/// constante en dur.
pub fn action_just_pressed(bindings: &KeyBindings, keys: &ButtonInput<KeyCode>, action: Action) -> bool {
    if bindings.1 && !vaut_pendant_la_saisie(action) {
        return false;
    }
    if crate::manette::manette_a_declenche(action) {
        return true;
    }
    if let Some(routage) = bindings.2.as_ref().filter(|_| action.commande().is_some()) {
        return routage.declenchees.contains(&action);
    }
    bindings.key_for(action).is_some_and(|touche| keys.just_pressed(touche))
}

fn config_path() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("quest3d").join("keybindings.json"))
}

fn load() -> Option<HashMap<Action, KeyCode>> {
    let data = quest3d_plateforme::fs::read_to_string(config_path()?).ok()?;
    serde_json::from_str(&data).ok()
}

pub fn save(bindings: &KeyBindings) {
    let Some(path) = config_path() else {
        return;
    };
    let Some(dir) = path.parent() else {
        return;
    };
    if quest3d_plateforme::fs::create_dir_all(dir).is_err() {
        return;
    }
    if let Ok(json) = serde_json::to_string_pretty(&bindings.0) {
        let _ = quest3d_plateforme::fs::write(path, json);
    }
}

/// Le menu de réassignation est-il ouvert -- indépendant de `AppState`
/// comme `menu::MenuOpen`, pour rester utilisable en jeu.
#[derive(Resource, Default)]
pub struct KeybindingsMenuOpen(pub bool);

pub fn keybindings_toggle_system(
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<KeyBindings>,
    mut open: ResMut<KeybindingsMenuOpen>,
) {
    if action_just_pressed(&bindings, &keys, Action::ToggleKeybindingsMenu) {
        open.0 = !open.0;
    }
}

// ---------------------------------------------------------------------------
// TSK-694 -- touches resolues par `Bindings.xml` en interface Lua.
//
// En interface Lua, la touche d'une action n'est plus lue ici : la frappe est
// traduite en nom de touche WoW (`SHIFT-B`), la commande liee est executee par
// `RunBinding`, et son corps rend l'action au moteur (`Quest3D_Action`). Les
// systemes continuent de demander `action_just_pressed` : seule l'origine de
// la reponse change. Restent physiques les actions sans commande (Echap,
// capture de la souris, chat, descendre, marcher).
// ---------------------------------------------------------------------------

/// Actions rendues au moteur par une commande, pour l'image en cours.
#[derive(Default, Clone)]
pub struct RoutageLua {
    maintenues: std::collections::HashSet<Action>,
    declenchees: std::collections::HashSet<Action>,
}

impl Action {
    /// Commande de `Bindings.xml` qui porte l'action : celle du client quand
    /// elle existe, une commande `QUEST3D_*` de l'addon Quest3D sinon.
    pub fn commande(self) -> Option<&'static str> {
        Some(match self {
            Action::MoveForward => "MOVEFORWARD",
            Action::MoveBackward => "MOVEBACKWARD",
            Action::StrafeLeft => "STRAFELEFT",
            Action::StrafeRight => "STRAFERIGHT",
            Action::Jump => "JUMP",
            Action::TargetNearestEnemy => "TARGETNEARESTENEMY",
            Action::EngageCombat => "ATTACKTARGET",
            Action::Interact => "INTERACTTARGET",
            Action::ToggleSheath => "TOGGLESHEATH",
            Action::TakeScreenshot => "SCREENSHOT",
            Action::ActionBar1 => "ACTIONBUTTON1",
            Action::ActionBar2 => "ACTIONBUTTON2",
            Action::ActionBar3 => "ACTIONBUTTON3",
            Action::ActionBar4 => "ACTIONBUTTON4",
            Action::ActionBar5 => "ACTIONBUTTON5",
            Action::ActionBar6 => "ACTIONBUTTON6",
            Action::ActionBar7 => "ACTIONBUTTON7",
            Action::ActionBar8 => "ACTIONBUTTON8",
            Action::ActionBar9 => "ACTIONBUTTON9",
            Action::ActionBar10 => "ACTIONBUTTON10",
            Action::TogglePlayerSheet => "TOGGLECHARACTER0",
            Action::ToggleInventory => "TOGGLEBACKPACK",
            Action::ToggleSpellbook => "TOGGLESPELLBOOK",
            Action::ToggleTalentsMenu => "TOGGLETALENTS",
            Action::ToggleQuestLogPanel => "TOGGLEQUESTLOG",
            Action::ToggleSocialPanel => "TOGGLESOCIAL",
            Action::ToggleAchievementPanel => "TOGGLEACHIEVEMENT",
            Action::ToggleWorldMapPanel => "TOGGLEWORLDMAP",
            Action::TogglePvpPanel => "TOGGLECHARACTER4",
            Action::ToggleLFD => "TOGGLELFGPARENT",
            Action::ToggleMinimap => "TOGGLEMINIMAP",
            Action::CycleCameraMode => "QUEST3D_CYCLE_CAMERA",
            Action::ToggleTacticalDrone => "QUEST3D_TOGGLE_TACTICAL",
            Action::ToggleNameplateStats => "QUEST3D_NAMEPLATE_MODE",
            Action::ToggleQuestTracker => "QUEST3D_QUEST_TRACKER",
            Action::ToggleCombatLog => "QUEST3D_COMBAT_LOG",
            Action::ToggleAuras => "QUEST3D_AURAS",
            Action::ToggleProfessionsMenu => "QUEST3D_PROFESSIONS",
            Action::ToggleVisualOptions => "QUEST3D_VISUAL_OPTIONS",
            Action::ToggleClientVideoOptions => "QUEST3D_VIDEO_OPTIONS",
            Action::ToggleFullscreen => "QUEST3D_FULLSCREEN",
            Action::ToggleRecording => "QUEST3D_RECORD",
            Action::ToggleProfiler => "QUEST3D_PROFILER",
            Action::ReplayPause => "QUEST3D_REPLAY_PAUSE",
            Action::ReplayFaster => "QUEST3D_REPLAY_FASTER",
            Action::ReplaySlower => "QUEST3D_REPLAY_SLOWER",
            Action::ReplayForward => "QUEST3D_REPLAY_FORWARD",
            Action::ReplayBack => "QUEST3D_REPLAY_BACK",
            Action::ReplayRestart => "QUEST3D_REPLAY_RESTART",
            Action::ToggleKeybindingsMenu => "QUEST3D_KEYBINDINGS",
            Action::ToggleHelpPanel => "QUEST3D_HELP",
            Action::InspectTarget => "QUEST3D_INSPECT",
            Action::TradeWithTarget => "QUEST3D_TRADE",
            Action::ReleaseSpiritOrResurrect => "QUEST3D_RELEASE_SPIRIT",
            Action::LogoutToCharSelect => "QUEST3D_LOGOUT",
            Action::ToggleTeleportMenu => "QUEST3D_TELEPORT",
            Action::ToggleBankPanel => "QUEST3D_BANK",
            Action::ToggleMerchantPanel => "QUEST3D_MERCHANT",
            Action::ToggleAuctionPanel => "QUEST3D_AUCTION",
            Action::ToggleTaxiPanel => "QUEST3D_TAXI",
            Action::ToggleMailPanel => "QUEST3D_MAIL",
            Action::ToggleArmory => "QUEST3D_ARMORY",
            Action::ToggleMenu
            | Action::ToggleCursorCapture
            | Action::ToggleChatLog
            | Action::OpenChatCommand
            | Action::Descend
            | Action::WalkModifier
            // TSK-1439 : touche physique ; une commande `QUEST3D_*` demanderait de modifier
            // `Bindings.xml` de quest3d-assets (crate commun, DEC-050).
            | Action::BasculerVueDessus => return None,
        })
    }

    /// Nom de l'action tel que l'ecrit `Quest3D_Action` (celui de l'enum).
    pub fn depuis_nom(nom: &str) -> Option<Action> {
        Action::ALL.iter().copied().find(|a| format!("{a:?}") == nom)
    }
}

/// Nom WoW d'une touche physique (`KEY_*` du client sans le prefixe). Les
/// touches de ponctuation portent le caractere de leur position QWERTY, comme
/// le client ; les modificateurs seuls n'en ont pas (ils prefixent).
pub fn nom_de_touche(touche: KeyCode) -> Option<&'static str> {
    use KeyCode::*;
    Some(match touche {
        KeyA => "A", KeyB => "B", KeyC => "C", KeyD => "D", KeyE => "E", KeyF => "F", KeyG => "G",
        KeyH => "H", KeyI => "I", KeyJ => "J", KeyK => "K", KeyL => "L", KeyM => "M", KeyN => "N",
        KeyO => "O", KeyP => "P", KeyQ => "Q", KeyR => "R", KeyS => "S", KeyT => "T", KeyU => "U",
        KeyV => "V", KeyW => "W", KeyX => "X", KeyY => "Y", KeyZ => "Z",
        Digit0 => "0", Digit1 => "1", Digit2 => "2", Digit3 => "3", Digit4 => "4",
        Digit5 => "5", Digit6 => "6", Digit7 => "7", Digit8 => "8", Digit9 => "9",
        F1 => "F1", F2 => "F2", F3 => "F3", F4 => "F4", F5 => "F5", F6 => "F6",
        F7 => "F7", F8 => "F8", F9 => "F9", F10 => "F10", F11 => "F11", F12 => "F12",
        Numpad0 => "NUMPAD0", Numpad1 => "NUMPAD1", Numpad2 => "NUMPAD2", Numpad3 => "NUMPAD3",
        Numpad4 => "NUMPAD4", Numpad5 => "NUMPAD5", Numpad6 => "NUMPAD6", Numpad7 => "NUMPAD7",
        Numpad8 => "NUMPAD8", Numpad9 => "NUMPAD9", NumpadAdd => "NUMPADPLUS",
        NumpadSubtract => "NUMPADMINUS", NumpadMultiply => "NUMPADMULTIPLY", NumpadDivide => "NUMPADDIVIDE",
        NumpadDecimal => "NUMPADDECIMAL", NumLock => "NUMLOCK",
        Space => "SPACE", Tab => "TAB", Enter => "ENTER", Escape => "ESCAPE", Backspace => "BACKSPACE",
        PrintScreen => "PRINTSCREEN", Insert => "INSERT", Delete => "DELETE", Home => "HOME", End => "END",
        PageUp => "PAGEUP", PageDown => "PAGEDOWN", ArrowUp => "UP", ArrowDown => "DOWN",
        ArrowLeft => "LEFT", ArrowRight => "RIGHT", CapsLock => "CAPSLOCK", Pause => "PAUSE",
        Minus => "-", Equal => "=", BracketLeft => "[", BracketRight => "]", Backslash => "\\",
        Semicolon => ";", Quote => "'", Comma => ",", Period => ".", Slash => "/", Backquote => "`",
        IntlBackslash => "<",
        _ => return None,
    })
}

/// Inverse de [`nom_de_touche`].
pub fn touche_depuis_nom(nom: &str) -> Option<KeyCode> {
    TOUTES_LES_TOUCHES.iter().copied().find(|t| nom_de_touche(*t) == Some(nom))
}

const TOUTES_LES_TOUCHES: &[KeyCode] = {
    use KeyCode::*;
    &[
        KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM, KeyN, KeyO, KeyP,
        KeyQ, KeyR, KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ, Digit0, Digit1, Digit2, Digit3,
        Digit4, Digit5, Digit6, Digit7, Digit8, Digit9, F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11,
        F12, Numpad0, Numpad1, Numpad2, Numpad3, Numpad4, Numpad5, Numpad6, Numpad7, Numpad8, Numpad9,
        NumpadAdd, NumpadSubtract, NumpadMultiply, NumpadDivide, NumpadDecimal, NumLock, Space, Tab,
        Enter, Escape, Backspace, PrintScreen, Insert, Delete, Home, End, PageUp, PageDown, ArrowUp,
        ArrowDown, ArrowLeft, ArrowRight, CapsLock, Pause, Minus, Equal, BracketLeft, BracketRight,
        Backslash, Semicolon, Quote, Comma, Period, Slash, Backquote, IntlBackslash,
    ]
};

/// Nom WoW complet de la frappe, modificateurs compris (`ALT-CTRL-SHIFT-`,
/// dans l'ordre du client).
pub fn nom_de_frappe(touche: KeyCode, keys: &ButtonInput<KeyCode>) -> Option<String> {
    let nom = nom_de_touche(touche)?;
    let mut s = String::new();
    if keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]) {
        s.push_str("ALT-");
    }
    if keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]) {
        s.push_str("CTRL-");
    }
    if keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]) {
        s.push_str("SHIFT-");
    }
    s.push_str(nom);
    Some(s)
}

/// TSK-692 : touches d'usine du client 3.3.5a dont la commande n'est pas une action du moteur
/// (`Bindings.xml` du client : bascule des plaques ennemies, amies, toutes).
pub const TOUCHES_DU_CLIENT: &[(&str, &str)] = &[("V", "NAMEPLATES"), ("SHIFT-V", "FRIENDNAMEPLATES"), ("CTRL-V", "ALLNAMEPLATES")];

/// TSK-692 : l'ancienne touche d'usine V du cycle des modes de plaques, sauvegardee dans
/// `keybindings.json`, est rendue a NAMEPLATES du client.
fn migrer_la_touche_v(map: &mut HashMap<Action, KeyCode>) {
    if map.get(&Action::ToggleNameplateStats) == Some(&KeyCode::KeyV) {
        map.remove(&Action::ToggleNameplateStats);
    }
}

/// TSK-692 : meme migration pour le jeu de touches Lua sauvegarde (`bindings_lua.json`).
pub fn migrer_les_touches_lua(touches: &mut std::collections::BTreeMap<String, String>) {
    if touches.get("V").map(String::as_str) == Some("QUEST3D_NAMEPLATE_MODE") {
        touches.insert("V".into(), "NAMEPLATES".into());
    }
}

/// Touches WoW -> commandes, depuis une table action -> touche : les touches
/// du joueur (config Quest3D) ou d'usine (`default_key`), plus les touches du
/// client sans action (`TOUCHES_DU_CLIENT`) quand ni la touche ni la commande ne sont prises.
pub fn touches_de_commande(bindings: &KeyBindings, usine: bool) -> std::collections::BTreeMap<String, String> {
    let mut t = std::collections::BTreeMap::new();
    for action in Action::ALL {
        let touche = if usine { action.default_key() } else { bindings.key_for(*action) };
        if let (Some(commande), Some(nom)) = (action.commande(), touche.and_then(nom_de_touche)) {
            t.insert(nom.to_string(), commande.to_string());
        }
    }
    for (touche, commande) in TOUCHES_DU_CLIENT {
        if !t.contains_key(*touche) && !t.values().any(|c| c == commande) {
            t.insert(touche.to_string(), commande.to_string());
        }
    }
    t
}

impl KeyBindings {
    /// Reporte dans la table Quest3D la touche que le jeu Lua donne a chaque
    /// commande d'action (premiere touche sans modificateur). Une commande sans
    /// touche laisse l'action non assignee.
    pub fn depuis_touches(&mut self, touches: &std::collections::BTreeMap<String, String>) {
        for action in Action::ALL {
            let Some(commande) = action.commande() else { continue };
            match touches.iter().find(|(t, c)| c.as_str() == commande && touche_depuis_nom(t).is_some()) {
                Some((t, _)) => {
                    self.0.insert(*action, touche_depuis_nom(t).unwrap());
                }
                None => {
                    self.0.remove(action);
                }
            }
        }
    }
}

/// Jeu de touches Lua enregistre (`SaveBindings`) : fait foi en interface Lua,
/// deuxiemes touches et commandes du client comprises. `keybindings.json`
/// n'en recoit que ce que sa table sait porter (une touche par action).
fn chemin_du_jeu_lua() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("quest3d").join("bindings_lua.json"))
}

/// Etat de la repartition entre deux images.
#[derive(Default)]
pub struct EtatRepartition {
    /// Au moins une preparation faite (pour la resynchronisation du menu natif).
    pret: bool,
    /// Touche physique enfoncee -> commande lancee, pour son `up`.
    enfoncees: HashMap<KeyCode, String>,
    /// Table Quest3D vue a la derniere synchronisation (menu natif des touches).
    reflet: Option<HashMap<Action, KeyCode>>,
    /// TSK-682 : textes du menu des touches a la derniere image.
    textes_du_menu: String,
}

/// Charge `Bindings.xml` du client et de l'addon Quest3D dans la VM et rend
/// les commandes d'action au moteur : leur corps devient `Quest3D_Action`,
/// l'effet restant celui du systeme Rust qui le produisait deja (TSK-694,
/// en attendant que chaque panneau passe entierement par le client).
pub(crate) fn preparer_les_commandes(lua: &quest3d_lua::mlua::Lua, profil: &str) -> Result<(), String> {
    for fichier in [
        "Interface/FrameXML/Bindings.xml.lua",
        "Interface/AddOns/Quest3D/Quest3D.lua",
        "Interface/AddOns/Quest3D/Bindings.xml.lua",
    ] {
        crate::gui_host::load_compiled_file(lua, fichier, profil)?;
    }
    let reprises: Vec<(String, String)> = Action::ALL
        .iter()
        // SCREENSHOT garde son corps du client (`TakeScreenshot()`, TSK-693).
        .filter_map(|a| a.commande().filter(|c| !c.starts_with("QUEST3D_") && *c != "SCREENSHOT").map(|c| (c.to_string(), format!("{a:?}"))))
        .collect();
    let code = r#"
        local reprises = ...
        for _, b in ipairs(__QUEST3D_BINDINGS__) do
            local action = reprises[b.name]
            if action then
                b.func = function(keystate) Quest3D_Action(action, keystate) end
                b.runOnUp = true
            end
        end
    "#;
    let table = lua.create_table().map_err(|e| e.to_string())?;
    for (c, a) in reprises {
        table.set(c, a).map_err(|e| e.to_string())?;
    }
    lua.load(code).call::<()>(table).map_err(|e| e.to_string())
}

/// TSK-694 -- repartit les frappes vers `RunBinding` en interface Lua.
pub fn repartir_les_touches_system(
    keys: Res<ButtonInput<KeyCode>>,
    mut bindings: ResMut<KeyBindings>,
    registry: Option<Res<crate::gui_host::UiFamilyRegistry>>,
    config: Option<Res<crate::gui_host::BagsUiConfig>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut etat: Local<EtatRepartition>,
) {
    let lua_actif = registry.as_ref().is_some_and(|r| r.is_lua(crate::gui_host::UiFamily::ActionBars));
    let Some(runtime) = lua_runtime.filter(|_| lua_actif) else {
        if bindings.2.is_some() {
            bindings.2 = None;
        }
        return;
    };
    let Ok(engine) = runtime.0.read() else { return };

    // L'avant-jeu (GlueXML) echange le moteur dans le meme `Arc`
    // (`glue_lua.rs`) : un moteur neuf se reconnait a l'absence du temoin.
    let prepare = engine.lua.globals().get::<Option<bool>>("__QUEST3D_TOUCHES_PRETES__").ok().flatten().unwrap_or(false);
    if !prepare {
        let profil = config.as_ref().map(|c| c.profile.clone()).unwrap_or_else(|| "wotlk-stock".into());
        if let Err(e) = preparer_les_commandes(&engine.lua, &profil) {
            warn!("[touches] Bindings.xml non charge : {e}");
            return;
        }
        let mut st = engine.state.write();
        st.touches_par_defaut = touches_de_commande(&bindings, true);
        let touches: std::collections::BTreeMap<String, String> = chemin_du_jeu_lua()
            .and_then(|p| quest3d_plateforme::fs::read_to_string(p).ok())
            .and_then(|d| serde_json::from_str(&d).ok())
            .unwrap_or_else(|| touches_de_commande(&bindings, false));
        let mut touches = touches;
        migrer_les_touches_lua(&mut touches);
        st.touches_enregistrees.insert(1, touches.clone());
        st.touches = touches;
        info!("[touches] {} commandes, {} touches liees (Bindings.xml)", quest3d_lua::api::bindings::lignes(&engine.lua).map(|l| l.len()).unwrap_or(0), st.touches.len());
        drop(st);
        etat.reflet = Some(bindings.0.clone());
        etat.enfoncees.clear();
        etat.pret = true;
        let _ = engine.lua.globals().set("__QUEST3D_TOUCHES_PRETES__", true);
        bindings.2 = Some(RoutageLua::default());
    }

    // Le menu natif des touches a change une touche : le jeu Lua la suit.
    if etat.reflet.as_ref() != Some(&bindings.0) {
        let mut st = engine.state.write();
        st.touches.retain(|_, c| !Action::ALL.iter().any(|a| a.commande() == Some(c.as_str())));
        let nouvelles = touches_de_commande(&bindings, false);
        st.touches.extend(nouvelles);
        etat.reflet = Some(bindings.0.clone());
    }

    // TSK-682 : menu des touches du client ouvert, il capte le clavier comme
    // chez Blizzard (`EnableKeyboard`) : la frappe sert a lier une touche, pas
    // a lancer sa commande. Echap reste au moteur (fermeture des fenetres).
    let menu_des_touches = engine
        .lua
        .load("return KeyBindingFrame ~= nil and KeyBindingFrame:IsShown() and KeyBindingFrame_OnKeyDown ~= nil")
        .eval::<bool>()
        .unwrap_or(false);
    // Le menu reecrit ses libelles (`KeyBindingFrame_Update`) sans Show/Hide :
    // tant qu'il est ouvert, sa famille est reexportee a chaque image.
    if menu_des_touches {
        let g = engine.lua.globals();
        let n = g.get::<Option<i64>>(quest3d_lua::api::frame::GENERATION_AFFICHAGE).ok().flatten().unwrap_or(0);
        let _ = g.set(quest3d_lua::api::frame::GENERATION_AFFICHAGE, n + 1);
        // TSK-682 : depuis TSK-1061 l'hote ne reexporte que les racines nommees ici : sans elles,
        // une touche reassignee restait affichee sur son ancienne commande. Seulement quand un texte
        // change : reexporter le menu de jeu a chaque image faisait tomber le jeu de 80 a 22 FPS.
        let textes = engine
            .lua
            .load(
                r#"local t = { KeyBindingFrameOutputText:GetText() or "" }
                for i = 1, KEY_BINDINGS_DISPLAYED or 17 do
                    for _, b in ipairs({ "Key1Button", "Key2Button" }) do
                        local bouton = _G["KeyBindingFrameBinding" .. i .. b]
                        t[#t + 1] = bouton and bouton:GetText() or ""
                    end
                end
                return table.concat(t, "|")"#,
            )
            .eval::<String>()
            .unwrap_or_default();
        if textes != etat.textes_du_menu {
            etat.textes_du_menu = textes;
            if let Ok(Some(t)) = g.get::<Option<quest3d_lua::mlua::Table>>(quest3d_lua::api::frame::RACINES_CHANGEES) {
                let _ = t.set("KeyBindingFrame", true);
            }
        }
    }
    if menu_des_touches && !bindings.1 {
        for touche in keys.get_just_pressed().filter(|t| **t != KeyCode::Escape) {
            let Some(frappe) = nom_de_frappe(*touche, &keys) else { continue };
            let appel = engine
                .lua
                .load("KeyBindingFrame_OnKeyDown(KeyBindingFrame, ...)")
                .call::<()>(frappe.clone());
            if let Err(e) = appel {
                warn!("[touches] KeyBindingFrame_OnKeyDown({frappe}) en echec : {e}");
            }
        }
    }

    let saisie = bindings.1 || menu_des_touches;
    let mut lancees: Vec<(String, &'static str)> = Vec::new();
    if !saisie {
        for touche in keys.get_just_pressed() {
            let Some(frappe) = nom_de_frappe(*touche, &keys) else { continue };
            let st = engine.state.read();
            let commande = st
                .touches
                .get(&frappe)
                .or_else(|| nom_de_touche(*touche).and_then(|n| st.touches.get(n)))
                .cloned();
            drop(st);
            if let Some(commande) = commande {
                etat.enfoncees.insert(*touche, commande.clone());
                lancees.push((commande, "down"));
            }
        }
    }
    for touche in keys.get_just_released() {
        if let Some(commande) = etat.enfoncees.remove(touche) {
            lancees.push((commande, "up"));
        }
    }
    for (commande, keystate) in &lancees {
        if let Err(e) = quest3d_lua::api::bindings::executer(&engine.lua, commande, keystate) {
            warn!("[touches] {commande} ({keystate}) en echec : {e}");
        }
    }

    let (demandes, a_sauver) = {
        let mut st = engine.state.write();
        (std::mem::take(&mut st.actions_demandees), st.touches_a_sauver.take().map(|_| st.touches.clone()))
    };
    let routage = bindings.2.get_or_insert_with(RoutageLua::default);
    routage.declenchees.clear();
    for (nom, enfoncee) in demandes {
        let Some(action) = Action::depuis_nom(&nom) else {
            warn!("[touches] Quest3D_Action : action inconnue « {nom} »");
            continue;
        };
        if enfoncee {
            routage.maintenues.insert(action);
            routage.declenchees.insert(action);
        } else {
            routage.maintenues.remove(&action);
        }
    }

    // `SaveBindings` : le jeu complet dans son fichier, et la table Quest3D
    // (keybindings.json) suit pour l'interface legacy.
    if let Some(touches) = a_sauver {
        bindings.depuis_touches(&touches);
        etat.reflet = Some(bindings.0.clone());
        save(&bindings);
        if let (Some(p), Ok(json)) = (chemin_du_jeu_lua(), serde_json::to_string_pretty(&touches)) {
            let _ = quest3d_plateforme::fs::write(p, json);
        }
        info!("[touches] jeu enregistre ({} touches)", touches.len());
    }
}

#[cfg(test)]
mod tsk673_conflits {
    use super::*;

    fn carte(paires: &[(Action, KeyCode)]) -> HashMap<Action, KeyCode> {
        paires.iter().copied().collect()
    }

    /// Taper une lettre dans une zone de saisie ne declenche pas son action ;
    /// seule Entree, qui valide la ligne, passe.
    #[test]
    fn une_saisie_en_cours_retient_les_touches() {
        let mut bindings = KeyBindings(HashMap::new(), false, None);
        bindings.set(Action::ToggleInventory, KeyCode::KeyB);
        bindings.set(Action::ToggleChatLog, KeyCode::Enter);
        let mut keys = ButtonInput::<KeyCode>::default();
        keys.press(KeyCode::KeyB);
        keys.press(KeyCode::Enter);

        assert!(action_just_pressed(&bindings, &keys, Action::ToggleInventory));
        bindings.1 = true;
        assert!(
            !action_just_pressed(&bindings, &keys, Action::ToggleInventory),
            "« b » tape dans le chat ne doit pas ouvrir les sacs"
        );
        assert!(
            !action_pressed(&bindings, &keys, Action::ToggleInventory),
            "ni une touche maintenue"
        );
        assert!(action_just_pressed(&bindings, &keys, Action::ToggleChatLog), "Entree valide la saisie");
    }

    /// TSK-626 : le panneau d'options du client a sa touche d'usine, `^`, que
    /// nulle autre action n'occupe ; et elle ne part pas pendant une saisie.
    #[test]
    fn les_options_du_client_sont_sur_l_accent_circonflexe() {
        assert_eq!(Action::ToggleClientVideoOptions.default_key(), Some(KeyCode::BracketLeft));
        let autres: Vec<&Action> = Action::ALL
            .iter()
            .filter(|a| **a != Action::ToggleClientVideoOptions && a.default_key() == Some(KeyCode::BracketLeft))
            .collect();
        assert!(autres.is_empty(), "`^` deja pris : {autres:?}");

        let mut bindings = KeyBindings(HashMap::new(), false, None);
        bindings.set(Action::ToggleClientVideoOptions, KeyCode::BracketLeft);
        let mut keys = ButtonInput::<KeyCode>::default();
        keys.press(KeyCode::BracketLeft);
        assert!(action_just_pressed(&bindings, &keys, Action::ToggleClientVideoOptions));
        bindings.1 = true;
        assert!(!action_just_pressed(&bindings, &keys, Action::ToggleClientVideoOptions), "`^` tape dans le chat");
    }

    /// Le cas rencontre : une config sauvegardee posait `ToggleTalentsMenu` et
    /// `ToggleNameplateStats` toutes deux sur `N`, si bien qu'une frappe
    /// partait aux deux -- l'ecran des talents et le cycle des barres de vie.
    #[test]
    fn celui_dont_c_est_le_defaut_garde_la_touche() {
        let mut map = carte(&[
            (Action::ToggleTalentsMenu, KeyCode::KeyN),
            (Action::ToggleNameplateStats, KeyCode::KeyN),
        ]);
        resoudre_les_conflits(&mut map);

        assert_eq!(map.get(&Action::ToggleTalentsMenu), Some(&KeyCode::KeyN));
        // TSK-692 : sans touche d'usine, le cycle des plaques perd simplement N.
        assert_eq!(map.get(&Action::ToggleNameplateStats), None);
    }

    /// TSK-692 : V n'est plus au moteur mais a NAMEPLATES du client (Maj-V amies, Ctrl-V toutes) ;
    /// une ancienne sauvegarde de V sur le cycle des modes est rendue au client.
    #[test]
    fn tsk692_v_est_la_bascule_des_plaques_du_client() {
        assert_eq!(Action::ToggleNameplateStats.default_key(), None);
        let mut usine = KeyBindings(HashMap::new(), false, None);
        usine.reset_to_defaults();
        let t = touches_de_commande(&usine, true);
        assert_eq!(t.get("V").map(String::as_str), Some("NAMEPLATES"));
        assert_eq!(t.get("SHIFT-V").map(String::as_str), Some("FRIENDNAMEPLATES"));
        assert_eq!(t.get("CTRL-V").map(String::as_str), Some("ALLNAMEPLATES"));
        let mut ancienne = carte(&[(Action::ToggleNameplateStats, KeyCode::KeyV)]);
        migrer_la_touche_v(&mut ancienne);
        assert_eq!(ancienne.get(&Action::ToggleNameplateStats), None);
        let mut lua: std::collections::BTreeMap<String, String> = [("V".to_string(), "QUEST3D_NAMEPLATE_MODE".to_string())].into();
        migrer_les_touches_lua(&mut lua);
        assert_eq!(lua.get("V").map(String::as_str), Some("NAMEPLATES"));
        // Une touche que le joueur a donnee a une action n'est pas reprise.
        let mut joueur = KeyBindings(HashMap::new(), false, None);
        joueur.reset_to_defaults();
        joueur.0.insert(Action::ToggleQuestTracker, KeyCode::KeyV);
        assert_eq!(touches_de_commande(&joueur, false).get("V").map(String::as_str), Some("QUEST3D_QUEST_TRACKER"));
    }

    /// TSK-1137 : la capture d'ecran mise sur Fin par le joueur la garde ; l'avance du replay (Fin par defaut) cede.
    #[test]
    fn tsk1137_une_touche_du_replay_ne_prend_pas_celle_du_joueur() {
        let mut map = carte(&[(Action::TakeScreenshot, KeyCode::End), (Action::ReplayForward, KeyCode::End)]);
        resoudre_les_conflits(&mut map);
        assert_eq!(map.get(&Action::TakeScreenshot), Some(&KeyCode::End));
        assert_ne!(map.get(&Action::ReplayForward), Some(&KeyCode::End));
    }

    /// Une action sans touche d'usine (TSK-674) ne peut pas se replier : elle
    /// redevient non assignee plutot que de partager la frappe.
    #[test]
    fn une_action_sans_defaut_perd_sa_touche_au_lieu_de_la_partager() {
        let mut map = carte(&[
            (Action::ToggleInventory, KeyCode::KeyB),
            (Action::ToggleMailPanel, KeyCode::KeyB),
        ]);
        resoudre_les_conflits(&mut map);

        assert_eq!(map.get(&Action::ToggleInventory), Some(&KeyCode::KeyB));
        assert_eq!(map.get(&Action::ToggleMailPanel), None);
    }

    /// Les panneaux ajoutes pour l'essai sont bien proposes par le menu, et
    /// sans touche : c'est ce que `key_label` doit afficher comme telle.
    /// 2026-11-04 : M ouvre la carte du monde (commande du client `TOGGLEWORLDMAP`).
    #[test]
    fn m_ouvre_la_carte_du_monde() {
        assert_eq!(Action::ToggleWorldMapPanel.default_key(), Some(KeyCode::KeyM));
        assert_eq!(Action::ToggleWorldMapPanel.commande(), Some("TOGGLEWORLDMAP"));
        assert_eq!(Action::ToggleMinimap.default_key(), None);
    }

    #[test]
    fn les_panneaux_d_essai_sont_listes_et_non_assignes() {
        let bindings = KeyBindings(HashMap::new(), false, None);
        // `ToggleClientVideoOptions` en est sortie avec TSK-677 : elle a
        // desormais sa touche d'usine.
        for action in [
            Action::ToggleMinimap,
            Action::ToggleMailPanel,
        ] {
            assert!(Action::ALL.contains(&action), "{action:?} absente du menu");
            assert_eq!(bindings.key_for(action), None, "{action:?} ne devrait pas avoir de touche");
        }
    }

    /// Aucune action livree ne doit naitre en conflit avec une autre.
    #[test]
    fn les_touches_d_usine_ne_se_marchent_pas_dessus() {
        let mut vues: HashMap<KeyCode, Action> = HashMap::new();
        for action in Action::ALL {
            let Some(touche) = action.default_key() else { continue };
            if let Some(autre) = vues.insert(touche, *action) {
                panic!("{:?} et {:?} partagent {:?} d'usine", autre, action, touche);
            }
        }
    }
}

#[cfg(test)]
mod tsk694_bindings {
    use super::*;

    #[test]
    fn noms_de_touches_du_client() {
        let mut keys = ButtonInput::<KeyCode>::default();
        assert_eq!(nom_de_frappe(KeyCode::KeyB, &keys).as_deref(), Some("B"));
        keys.press(KeyCode::ShiftLeft);
        keys.press(KeyCode::ControlRight);
        assert_eq!(nom_de_frappe(KeyCode::F10, &keys).as_deref(), Some("CTRL-SHIFT-F10"));
        assert_eq!(nom_de_frappe(KeyCode::ShiftLeft, &keys), None, "un modificateur seul prefixe");
        for t in TOUTES_LES_TOUCHES {
            assert_eq!(touche_depuis_nom(nom_de_touche(*t).unwrap()), Some(*t), "{t:?}");
        }
    }

    /// TSK-1188 : capture d'ecran mise sur Fin (defaut de Replay +10 s) : Fin reste a la capture,
    /// cote moteur comme dans le jeu de touches du Lua.
    #[test]
    fn une_touche_cedee_ne_revient_pas_par_le_defaut() {
        let mut map: HashMap<Action, KeyCode> = [(Action::TakeScreenshot, KeyCode::End), (Action::ReplayForward, KeyCode::End)].into_iter().collect();
        resoudre_les_conflits(&mut map);
        let b = KeyBindings(map, false, None);
        assert_eq!(b.key_for(Action::TakeScreenshot), Some(KeyCode::End));
        assert_eq!(b.key_for(Action::ReplayForward), None);
        let touches = touches_de_commande(&b, false);
        assert_eq!(touches.get("END").map(String::as_str), Some("SCREENSHOT"));
    }

    /// TSK-1188 : sans configuration, Page suivante prend la capture d'ecran (clavier Mac).
    #[test]
    fn la_capture_d_usine_est_sur_page_suivante() {
        let b = KeyBindings(HashMap::new(), false, None);
        assert_eq!(b.key_for(Action::TakeScreenshot), Some(KeyCode::PageDown));
        assert_eq!(touches_de_commande(&b, false).get("PAGEDOWN").map(String::as_str), Some("SCREENSHOT"));
    }

    /// Toute action d'usine a une touche de commande, sans collision, et la
    /// table revient intacte d'un aller-retour par le jeu Lua.
    #[test]
    fn les_touches_d_usine_font_l_aller_retour() {
        let mut usine = KeyBindings(HashMap::new(), false, None);
        usine.reset_to_defaults();
        let touches = touches_de_commande(&usine, true);
        let routees = Action::ALL.iter().filter(|a| a.commande().is_some() && a.default_key().is_some()).count();
        assert_eq!(touches.len(), routees + TOUCHES_DU_CLIENT.len(), "deux actions sur une meme touche");
        assert_eq!(touches.get("B").map(String::as_str), Some("TOGGLEBACKPACK"));
        assert_eq!(touches.get("H").map(String::as_str), Some("QUEST3D_TOGGLE_TACTICAL"));
        let mut retour = KeyBindings(HashMap::new(), false, None);
        retour.depuis_touches(&touches);
        for a in Action::ALL.iter().filter(|a| a.commande().is_some()) {
            assert_eq!(retour.key_for(*a), usine.key_for(*a), "{a:?}");
        }
        for a in Action::ALL {
            assert_eq!(Action::depuis_nom(&format!("{a:?}")), Some(*a));
        }
    }

    /// En interface Lua, une action a commande ne part que si sa commande l'a
    /// rendue ; les actions physiques gardent leur touche.
    #[test]
    fn le_routage_remplace_la_touche_physique() {
        let mut b = KeyBindings(HashMap::new(), false, Some(RoutageLua::default()));
        b.reset_to_defaults();
        let mut keys = ButtonInput::<KeyCode>::default();
        keys.press(KeyCode::KeyB);
        keys.press(KeyCode::Escape);
        assert!(!action_just_pressed(&b, &keys, Action::ToggleInventory), "B seul ne suffit plus");
        assert!(action_just_pressed(&b, &keys, Action::ToggleMenu), "Echap reste physique");
        b.2.as_mut().unwrap().declenchees.insert(Action::ToggleInventory);
        b.2.as_mut().unwrap().maintenues.insert(Action::MoveForward);
        assert!(action_just_pressed(&b, &keys, Action::ToggleInventory));
        assert!(action_pressed(&b, &keys, Action::MoveForward));
        b.1 = true;
        assert!(!action_pressed(&b, &keys, Action::MoveForward), "pas pendant une saisie");
    }
}

#[cfg(test)]
mod tsk694_preparation {
    use super::*;

    /// C01/C04 : Bindings.xml du client et de l'addon Quest3D charges ensemble,
    /// en-tete « Quest3D » dans les lignes du menu, et une commande du client
    /// reprise rend son action au moteur.
    #[test]
    fn les_commandes_du_client_et_de_quest3d_se_chargent() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = quest3d_lua::LuaEngine::new().unwrap();
        crate::gui_host::register_wow_file_loader(&engine.lua, "wotlk-stock").unwrap();
        crate::gui_host::load_compiled_file(&engine.lua, "Interface/FrameXML/GlobalStrings.lua", "wotlk-stock").unwrap();
        preparer_les_commandes(&engine.lua, "wotlk-stock").unwrap();
        let lignes = quest3d_lua::api::bindings::lignes(&engine.lua).unwrap();
        assert!(lignes.iter().any(|l| l == "HEADER_QUEST3D"));
        assert!(lignes.iter().any(|l| l == "QUEST3D_TOGGLE_TACTICAL"));
        for a in Action::ALL {
            if let Some(c) = a.commande() {
                assert!(lignes.iter().any(|l| l == c), "commande {c} absente");
            }
        }
        let libelle: String = engine.lua.globals().get("BINDING_HEADER_QUEST3D").unwrap();
        assert_eq!(libelle, "Quest3D");
        quest3d_lua::api::bindings::executer(&engine.lua, "TOGGLEBACKPACK", "down").unwrap();
        quest3d_lua::api::bindings::executer(&engine.lua, "QUEST3D_TOGGLE_TACTICAL", "down").unwrap();
        assert_eq!(
            engine.state.read().actions_demandees,
            vec![("ToggleInventory".to_string(), true), ("ToggleTacticalDrone".to_string(), true)]
        );
    }
}
