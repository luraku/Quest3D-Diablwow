//! TSK-550 -- les ecrans d'avant-jeu du client (GlueXML) dans le jeu.
//!
//! La chaine GlueXML (connexion, royaumes, personnages) se charge depuis les
//! artefacts compiles (`gui_host::init_glue_lua`, TSK-519) ; ce module la
//! monte a l'ecran et relaie ses intentions aux services existants :
//! authentification (`spawn_connect`), royaume (`connect_world`), choix du
//! personnage (`CMSG_PLAYER_LOGIN`). Il lui renvoie les evenements du client :
//! boite d'etat, liste des royaumes, liste des personnages.
//!
//! Comme dans le client, l'environnement Lua d'avant-jeu n'est pas celui du
//! jeu : les deux chaines definissent les memes globales
//! (`OptionsFrameTemplates`, `GameTooltip`...). Pendant `MainMenu`,
//! `LuaRuntime` porte un moteur Glue et le moteur du jeu attend a cote
//! (`MoteurDuJeu`) ; il revient a l'entree en jeu. C'est le meme moteur de
//! partie en partie, comme sur le chemin natif : les systemes qui retiennent
//! « famille deja initialisee » restent justes apres une deconnexion. Le pont
//! d'entree et le clavier de `gui_bridge` servent les deux sans copie.

use std::sync::mpsc::channel;

use bevy::prelude::*;
use quest3d_gui::GuiState;
use quest3d_lua::state::{CharacterSelectData, RealmData};
use quest3d_lua::LuaEngine;

use crate::connection::{save, spawn_connect, ConnectionChannels, ConnectionParams, ConnectionState, ConnectionStatus, CLASSES, RACES};
use crate::gui_bridge::LuaRuntime;
use crate::gui_host::{UiFamilyRegistry, UiFamily};
use crate::net_movement::{connect_world, CharCreateStatusRes, CharDeleteStatusRes, ServicePersonnageRes, WorldConnection, WorldStatus, WorldStatusRes};

/// Cadres racines de l'avant-jeu : les ecrans naissent sous `GlueParent`, mais
/// les fenetres d'options, la cinematique et les credits sont crees sans
/// parent (TSK-739) : hors de cette liste ils s'affichaient cote Lua sans
/// jamais atteindre l'ecran.
pub const RACINES: [&str; 6] = [
    "GlueParent", "OptionsSelectFrame", "VideoOptionsFrame", "AudioOptionsFrame", "MovieFrame", "CreditsFrame",
];

/// TSK-1283 : racines de l'avant-jeu 4.4 (Cata) : les ecrans naissent sous `GlueParent` ; le reste n'a pas de parent.
pub const RACINES_CATA: [&str; 4] = ["GlueParent", "MovieFrame", "SettingsPanel", "GlueTooltip"];

/// Les racines de l'avant-jeu du mode courant.
pub fn racines() -> &'static [&'static str] {
    if crate::mode_cata::actif() { &RACINES_CATA } else { &RACINES }
}

/// TSK-1283 : etat de connexion lu par `C_Login.GetState` (interface 4.4), puis `LOGIN_STATE_CHANGED`.
/// `aurora`/`wow` : 0 aucun, 1 en cours (constantes de `api/glue_cata.rs`).
fn etat_cata(engine: &LuaEngine, aurora: i64, connecte: bool, wow: i64, erreur: Option<&str>) {
    let r = engine.lua.load("local a, c, w, e = ... ; local L = __QUEST3D_LOGIN__ ; if L then L.aurora, L.connecte, L.wow, L.erreur = a, c, w, e end").call::<()>((aurora, connecte, wow, erreur));
    if let Err(e) = r {
        warn!("[glue] etat de connexion 4.4 : {e}");
    }
    evenement(engine, "LOGIN_STATE_CHANGED", &[]);
}

/// Vrai quand l'avant-jeu passe par le GlueXML (`--ui-lua`).
#[derive(Resource, Default)]
pub struct GlueActif(pub bool);

impl GlueActif {
    pub fn depuis(registry: &UiFamilyRegistry) -> Self {
        Self(registry.is_lua(UiFamily::ActionBars))
    }
}

pub fn glue_actif(g: Res<GlueActif>) -> bool {
    g.0
}

/// Vrai une fois le GlueXML monte pour ce passage en `MainMenu` ; remis a
/// faux a l'entree en jeu, pour qu'une deconnexion le remonte.
#[derive(Resource, Default)]
pub struct GlueMonte(pub bool);

/// Le moteur Lua du jeu, mis de cote pendant l'avant-jeu.
#[derive(Resource, Default)]
pub struct MoteurDuJeu(pub Option<LuaEngine>);

#[derive(Default)]
pub struct EtatGlue {
    /// Ce que l'hote a deja annonce, pour n'envoyer chaque evenement qu'une fois.
    connexion: String,
    monde: String,
    /// Boite d'etat du client pour le dernier refus d'authentification.
    refus: Option<&'static str>,
    /// Guids de la derniere liste annoncee ; `None` tant qu'aucune liste n'est arrivee.
    persos: Option<Vec<u64>>,
    generation: i64,
    /// Un fondu du GlueXML (`FADEFRAMES`) etait en cours a l'image precedente.
    fondu: bool,
    /// Derniere signature de l'armurerie (TSK-1032 C05) : un changement d'onglet ne montre ni ne cache rien.
    armurerie: String,
}

/// TSK-1050 : gestes de la partie solo (`--solo`), poses comme ceux d'un joueur : la connexion au
/// monde interne, puis, quand la liste des personnages arrive (le seul royaume est rejoint
/// d'office), le premier personnage et l'entree en jeu. Une fois par lancement : apres une
/// deconnexion, les ecrans sont au joueur. Sans personnage, l'ecran de creation reste affiche.
#[derive(Default)]
pub struct SoloAuto {
    connexion_faite: bool,
    entree_faite: bool,
    creation_faite: bool,
}

/// Nom de race et de classe comme `GetCharacterInfo` les rend.
fn nom_de(table: &[(u8, &'static str)], id: u8) -> String {
    table.iter().find(|(i, _)| *i == id).map_or_else(String::new, |(_, n)| n.to_string())
}

fn signature_connexion(s: &ConnectionStatus) -> String {
    match s {
        ConnectionStatus::Connecting => "authentification".into(),
        ConnectionStatus::Connected { realms, .. } => format!("royaumes:{}", realms.len()),
        ConnectionStatus::ConnectFailed(e) => format!("echec:{e}"),
        _ => String::new(),
    }
}

fn signature_monde(s: &WorldStatus) -> String {
    match s {
        WorldStatus::Idle => String::new(),
        WorldStatus::Connecting => "royaume".into(),
        WorldStatus::SelectingCharacter(_) => "personnages".into(),
        WorldStatus::InWorld { .. } => "monde".into(),
        WorldStatus::ConnectFailed(e) => format!("echec:{e}"),
        WorldStatus::Disconnected(e) => format!("coupe:{e}"),
    }
}

/// Chaine du client pour un refus d'authentification. Codes `AuthResult` du
/// 3.3.5a (`WOW_FAIL_*`) ; AzerothCore rend 0x04 pour un mot de passe faux
/// comme pour un compte inconnu.
fn message_du_client(e: &quest3d_net::auth::handler::AuthError) -> &'static str {
    use quest3d_net::auth::handler::AuthError;
    let code = match e {
        AuthError::LogonChallengeFailed(c) | AuthError::LogonProofFailed(c) => *c,
        // Serveur injoignable ou coupe : « Unable to connect ».
        _ => return "LOGIN_FAILED",
    };
    match code {
        0x03 => "LOGIN_BANNED",
        0x04 => "LOGIN_UNKNOWN_ACCOUNT",
        0x05 => "LOGIN_INCORRECT_PASSWORD",
        0x06 => "LOGIN_ALREADYONLINE",
        0x07 => "LOGIN_NOTIME",
        0x08 => "LOGIN_DBBUSY",
        0x09 => "LOGIN_BADVERSION",
        0x0C => "LOGIN_SUSPENDED",
        _ => "LOGIN_FAILED",
    }
}

/// Le client montre ses chaines HTML dans une boite `SimpleHTML`
/// (`OKAY_HTML`), que Quest3D ne rend pas (`GetBoundsRect` absent) : le texte
/// part dans la boite ordinaire, balises retirees, fins de paragraphe gardees.
fn sans_balises(texte: &str) -> String {
    let mut sortie = String::new();
    let mut dans_balise = false;
    let mut balise = String::new();
    for c in texte.chars() {
        match (dans_balise, c) {
            (false, '<') => {
                dans_balise = true;
                balise.clear();
            }
            (true, '>') => {
                dans_balise = false;
                let b = balise.to_ascii_lowercase();
                if (b.starts_with("br") || b == "/p") && !sortie.is_empty() && !sortie.ends_with('\n') {
                    sortie.push('\n');
                }
            }
            (true, c) => balise.push(c),
            (false, c) => sortie.push(c),
        }
    }
    sortie.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&").trim().to_string()
}

/// TSK-998 : envoie une commande au fil reseau, s'il est la.
fn envoyer_au_monde(world_conn: &WorldConnection, commande: quest3d_net::world::WorldCommand) {
    if let Ok(guard) = world_conn.handle.lock() {
        if let Some(handle) = guard.as_ref() {
            let _ = handle.commands_tx.send(commande);
        }
    }
}

/// TSK-998 : le texte d'un refus de service de personnage (`ResponseCodes`).
pub fn message_de_service(code: u8) -> &'static str {
    use quest3d_net::world::personnage as p;
    match code {
        p::NOM_DEJA_PRIS => "Ce nom est deja pris.",
        p::NOM_VIDE => "Entrez un nom.",
        p::NOM_TROP_COURT => "Ce nom est trop court.",
        p::NOM_TROP_LONG => "Ce nom est trop long.",
        p::NOM_CARACTERE_INVALIDE => "Ce nom contient des caracteres interdits.",
        p::CREATION_ERREUR => "Ce service n'est pas disponible pour ce personnage.",
        _ => "Le service de personnage a echoue.",
    }
}

fn evenement(engine: &LuaEngine, nom: &str, args: &[&str]) {
    if let Err(e) = engine.fire_event(nom, args) {
        warn!("[glue] {nom} : {e}");
    }
}

fn couper_le_monde(world_conn: &WorldConnection, world_status: &mut WorldStatusRes) {
    if let Ok(mut guard) = world_conn.handle.lock() {
        *guard = None;
    }
    world_status.0 = WorldStatus::Idle;
}

/// Monte le GlueXML une fois par passage en `MainMenu`, puis relaie.
#[allow(clippy::too_many_arguments)]
pub fn glue_lua_system(
    runtime: Res<LuaRuntime>,
    registry: Res<UiFamilyRegistry>,
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    mut params: ResMut<ConnectionParams>,
    mut connexion: ResMut<ConnectionState>,
    channels: Res<ConnectionChannels>,
    world_conn: Res<WorldConnection>,
    mut world_status: ResMut<WorldStatusRes>,
    // TSK-1259 : creation et suppression regroupees (limite de 16 parametres d'un systeme Bevy).
    (mut char_create, mut char_delete): (ResMut<CharCreateStatusRes>, ResMut<CharDeleteStatusRes>),
    mut service: ResMut<ServicePersonnageRes>,
    mut monte: ResMut<GlueMonte>,
    mut moteur_du_jeu: ResMut<MoteurDuJeu>,
    mut etat: Local<EtatGlue>,
    mut solo: Local<SoloAuto>,
    partie_solo: Option<Res<crate::solo::PartieSolo>>,
) {
    let Ok(window) = windows.single() else { return };
    let ecran = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());

    if !monte.0 {
        let moteur = match LuaEngine::new() {
            Ok(m) => m,
            Err(e) => {
                error!("[glue] moteur Lua : {e}");
                return;
            }
        };
        let cata = crate::mode_cata::actif();
        if cata {
            #[cfg(feature = "cata")]
            {
                // TSK-1283 : l'avant-jeu 4.4 du client Cata, lu en memoire dans son CASC (aucun fichier WotLK).
                match (crate::mode_cata::client_cata(), crate::world_source::open_world_mpq_set(true)) {
                    (Some(dossier), Some(set)) => {
                        let lire: quest3d_lua::interface_moderne::Lecteur = std::sync::Arc::new(move |n: &str| set.read(n));
                        match crate::mode_cata::monter_l_interface(&moteur, &dossier, &lire, true) {
                            Ok(i) => {
                                let erreurs: usize = i.bilans.iter().map(|(_, b)| b.erreurs.len()).sum();
                                info!("[glue] avant-jeu 4.4 : {} addons sur {} du client, {erreurs} erreur(s), socle {:?}", i.bilans.len(), i.addons, i.socle);
                            }
                            Err(e) => error!("[glue] avant-jeu 4.4 : {e}"),
                        }
                    }
                    _ => error!("[glue] avant-jeu 4.4 : client Cata (QUEST3D_CASC_CLIENT) introuvable"),
                }
            }
        } else if let Err(e) = crate::gui_host::init_glue_lua(&moteur, &registry.profile) {
            error!("[glue] chaine GlueXML : {e}");
        }
        {
            let mut s = moteur.state.write();
            s.server_host = params.host.clone();
            s.server_port = params.port.clone();
            s.pipeline_mode = params.pipeline_mode.clone();
            s.saved_account_name = params.username.clone();
        }
        if cata {
            // Le Lua 4.4 choisit lui-meme son ecran (`GlueParent_EnsureValidScreen`) a ces evenements.
            for e in ["FRAMES_LOADED", "SCREEN_FIRST_DISPLAYED", "LOGIN_STATE_CHANGED"] {
                evenement(&moteur, e, &[]);
            }
        } else {
            let _ = moteur
                .lua
                .load("if Quest3D_AccountLogin_Refresh then Quest3D_AccountLogin_Refresh() end SetGlueScreen('login')")
                .exec()
                .map_err(|e| warn!("[glue] ecran de connexion : {e}"));
        }
        let Ok(mut ecrit) = runtime.0.write() else { return };
        moteur_du_jeu.0 = Some(std::mem::replace(&mut *ecrit, moteur));
        drop(ecrit);
        // Comme l'ecran natif : l'avant-jeu remplace l'arene. Les cadres du
        // jeu restaient sinon dessus apres une deconnexion et prenaient les
        // clics (`ExhaustionTick` sur « Enter World »).
        gui_state.load(quest3d_gui::WidgetArena::default(), ecran);
        *etat = EtatGlue::default();
        monte.0 = true;
        info!("[glue] ecrans d'avant-jeu montes depuis le GlueXML");
    }

    let Ok(engine) = runtime.0.read() else { return };

    // TSK-1050 : connexion de la partie solo, comme un clic sur « Connexion ».
    if partie_solo.is_some() && !solo.connexion_faite {
        solo.connexion_faite = true;
        info!("[glue] partie solo : connexion au monde interne");
        engine.state.write().pending_login = Some((crate::solo::COMPTE.0.into(), crate::solo::COMPTE.1.into()));
    }

    // Reponse de l'authentification.
    if let Ok(mut rx) = channels.connect_rx.lock() {
        if let Some(resultat) = rx.as_ref().and_then(|r| r.try_recv().ok()) {
            connexion.status = match resultat {
                Ok(session) => ConnectionStatus::Connected { realms: session.realms, session_key: session.session_key },
                Err(e) => {
                    etat.refus = Some(message_du_client(&e));
                    ConnectionStatus::ConnectFailed(e.to_string())
                }
            };
            *rx = None;
        }
    }

    // TSK-1233 : reponse de la connexion 4.4.x (la liste ouvre l'ecran des personnages, l'erreur celui de connexion).
    #[cfg(feature = "cata")]
    if let Ok(mut rx) = channels.moderne_rx.lock() {
        if let Some(resultat) = rx.as_ref().and_then(|r| r.try_recv().ok()) {
            world_status.0 = match resultat {
                Ok(mut liste) => {
                    info!("[glue] royaume 4.4.x '{}' : {} personnage(s)", liste.royaume, liste.personnages.len());
                    // TSK-1236 : la session attend Enter World (`SelectCharacter`), comme celle de WotLK.
                    if let (Some(h), Ok(mut slot)) = (liste.session.take(), world_conn.handle.lock()) {
                        *slot = Some(h);
                    }
                    // Le royaume rejoint d'office, comme dans la liste de l'ecran des personnages.
                    engine.state.write().realms = vec![RealmData { name: liste.royaume.clone(), num_characters: liste.personnages.len() as u32, ..Default::default() }];
                    connexion.connected_realm_name = Some(liste.royaume);
                    WorldStatus::SelectingCharacter(liste.personnages)
                }
                Err(e) => {
                    warn!("[glue] connexion 4.4.x : {e}");
                    WorldStatus::ConnectFailed(e)
                }
            };
            *rx = None;
        }
    }

    // Intentions du Lua.
    let (login, royaume, choix, entrer, annuler, quitter, supprimer, creer, renommer, service_payant) = {
        let mut s = engine.state.write();
        (
            s.pending_login.take(),
            s.pending_realm_change.take(),
            s.pending_char_select.take(),
            std::mem::take(&mut s.pending_enter_world),
            std::mem::take(&mut s.pending_cancel_login),
            std::mem::take(&mut s.pending_disconnect),
            s.pending_char_delete.take(),
            s.pending_char_create.take(),
            s.pending_char_rename.take(),
            s.pending_paid_change.take(),
        )
    };
    if let Some((compte, mot_de_passe)) = login {
        let (hote, port) = {
            let s = engine.state.read();
            (s.server_host.trim().to_string(), s.server_port.trim().to_string())
        };
        match port.parse::<u16>() {
            Ok(p) => {
                params.host = hote.clone();
                params.port = port.clone();
                params.username = compte.trim().to_string();
                // TSK-1106 C01 : un espace ajoute par l'autocompletion du clavier Android faisait
                // refuser le mot de passe (`LOGON_PROOF` 0x04). Les comptes AzerothCore n'en portent pas.
                let mot_de_passe = mot_de_passe.trim().to_string();
                params.password = mot_de_passe.clone();
                // TSK-1050 : en solo, le port du monde interne change a chaque partie ; le
                // `connection.json` du joueur garde son serveur.
                if partie_solo.is_none() {
                    save(&params);
                }
                if params.protocole == crate::connection::PROTOCOLE_4_4_2 {
                    #[cfg(feature = "cata")]
                    {
                        // TSK-1233 : Battle.net puis monde 4.4.x jusqu'a la liste des personnages.
                        let (tx, rx) = channel();
                        *channels.moderne_rx.lock().unwrap() = Some(rx);
                        world_status.0 = WorldStatus::Connecting;
                        info!("[glue] connexion 4.4.x de '{}' sur {hote}:{p}", params.username);
                        if crate::mode_cata::actif() {
                            etat_cata(&engine, 1, false, 1, None);
                        }
                        let cata = crate::mode_cata::ParametresCata::depuis_le_formulaire(&hote, p, &params.username, &mot_de_passe);
                        std::thread::spawn(move || {
                            let _ = tx.send(crate::mode_cata::lister_les_personnages(&cata));
                        });
                    }
                } else {
                let (tx, rx) = channel();
                *channels.connect_rx.lock().unwrap() = Some(rx);
                connexion.status = ConnectionStatus::Connecting;
                info!("[glue] authentification de '{}' sur {hote}:{p}", params.username);
                spawn_connect(hote, p, params.username.clone(), mot_de_passe, tx);
                }
            }
            Err(_) => {
                connexion.status = ConnectionStatus::ConnectFailed(format!("port invalide : {port}"));
            }
        }
    }
    if annuler {
        // Le fil d'authentification ne s'interrompt pas : sa reponse est jetee.
        *channels.connect_rx.lock().unwrap() = None;
        *channels.moderne_rx.lock().unwrap() = None;
        connexion.status = ConnectionStatus::Idle;
        couper_le_monde(&world_conn, &mut world_status);
        info!("[glue] connexion abandonnee");
    }
    if quitter {
        couper_le_monde(&world_conn, &mut world_status);
        connexion.status = ConnectionStatus::Idle;
        if crate::mode_cata::actif() {
            etat_cata(&engine, 0, false, 0, None);
        }
        info!("[glue] royaume quitte");
    }
    if let Some(index) = royaume {
        rejoindre(index.saturating_sub(1), &params, &mut connexion, &world_conn, &mut world_status);
    }

    let persos: Vec<quest3d_net::world::CharacterSummary> = match &world_status.0 {
        WorldStatus::SelectingCharacter(c) => c.clone(),
        _ => Vec::new(),
    };
    // TSK-1050 : entree en jeu de la partie solo (premier personnage), traitee a l'image suivante
    // par les memes chemins que « Entrer dans le monde ».
    if partie_solo.is_some() && !solo.entree_faite && !persos.is_empty() {
        solo.entree_faite = true;
        info!("[glue] partie solo : entree en jeu avec '{}'", persos[0].name);
        let mut s = engine.state.write();
        s.pending_char_select = Some(1);
        s.pending_enter_world = true;
    }
    // TSK-1177 : en survie, une installation neuve n'a pas a passer par la creation : le mode
    // n'utilise du personnage que sa place dans le monde (l'archetype donne classe et apparence).
    if partie_solo.is_some() && !solo.creation_faite && persos.is_empty()
        && matches!(world_status.0, WorldStatus::SelectingCharacter(_))
        && crate::arguments::args().any(|a| a == "--survie")
    {
        solo.creation_faite = true;
        info!("[glue] survie sans personnage : creation de 'Survivant'");
        envoyer_au_monde(&world_conn, quest3d_net::world::WorldCommand::CreateCharacter(quest3d_net::world::CharCreateRequest {
            name: "Survivant".into(), race: partie_solo.as_ref().map_or(1, |p| p.race_de_depart), class: 1, gender: 0, skin: 0, face: 0, hair_style: 0, hair_color: 0, facial_hair: 0,
        }));
    }
    if let Some(index) = choix {
        connexion.selected_character_guid = persos.get(index.saturating_sub(1)).map(|c| c.guid);
        // TSK-726 : le client annonce la selection ; `CharacterSelect_OnEvent`
        // en tire le nom affiche sous le modele et `selectedIndex`. Sans cet
        // evenement le nom restait celui du premier personnage.
        let arg = quest3d_lua::mlua::MultiValue::from_vec(vec![quest3d_lua::mlua::Value::Integer(index as quest3d_lua::mlua::Integer)]);
        if let Err(e) = engine.fire_event_with_values("UPDATE_SELECTED_CHARACTER", arg) {
            warn!("[glue] UPDATE_SELECTED_CHARACTER : {e}");
        }
        // Le nom change par `SetText`, qui ne marque pas l'affichage : sans ce
        // coup de generation l'arene garde l'ancien nom a l'ecran (mesure
        // 2026-09-29 : Lua « Totuil », capture « Locki »).
        let g = engine.lua.globals();
        let suivante = g.get::<Option<i64>>(quest3d_lua::api::frame::GENERATION_AFFICHAGE).ok().flatten().unwrap_or(0) + 1;
        let _ = g.set(quest3d_lua::api::frame::GENERATION_AFFICHAGE, suivante);
    }
    // TSK-771 : `DeleteCharacter(index)` du GlueXML (index 1-based, comme `SelectCharacter`). Le
    // thread reseau relance CMSG_CHAR_ENUM apres un succes : la liste revient par `Characters`.
    if let Some(index) = supprimer {
        match persos.get(index.saturating_sub(1)).map(|c| c.guid) {
            Some(guid) => {
                if let Ok(guard) = world_conn.handle.lock() {
                    if let Some(handle) = guard.as_ref() {
                        info!("[glue] suppression du personnage {guid:#x}");
                        let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::DeleteCharacter(guid));
                    }
                }
            }
            None => warn!("[glue] suppression : aucun personnage a l'index {index}"),
        }
    }
    // TSK-773 : `CreateCharacter(nom)` du GlueXML. Le Lua garde des positions de liste (base 1) ;
    // le serveur attend les identifiants ChrRaces/ChrClasses. TSK-1432 : l'apparence est celle de l'apercu.
    // TSK-1291 : creation 4.4, identifiants bruts.
    let creer_cata = engine.state.write().pending_char_create_cata.take();
    if let (Some((nom, race, classe, genre)), Ok(guard)) = (creer_cata, world_conn.handle.lock()) {
        if let Some(handle) = guard.as_ref() {
            info!("[glue] creation Cata du personnage '{nom}' : race={race}, classe={classe}, genre={genre}");
            let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::CreateCharacter(quest3d_net::world::CharCreateRequest {
                name: nom,
                race,
                class: classe,
                gender: genre,
                skin: 0,
                face: 0,
                hair_style: 0,
                hair_color: 0,
                facial_hair: 0,
            }));
        }
    }
    if let Some((nom, race, classe, sexe)) = creer {
        use quest3d_lua::api::glue::{CLASSES_CREATION, RACES_CREATION};
        let race_id = RACES_CREATION.get(usize::from(race.max(1)) - 1).map(|r| r.0);
        let classe_id = CLASSES_CREATION.get(usize::from(classe.max(1)) - 1).map(|c| c.0);
        if let (Some(race_id), Some(classe_id), Ok(guard)) = (race_id, classe_id, world_conn.handle.lock()) {
            if let Some(handle) = guard.as_ref() {
                let genre = u8::from(sexe == 3);
                // TSK-1432 : l'apparence choisie (fleches, de), celle de l'apercu.
                let a = engine.state.read().char_create_state.clone();
                info!("[glue] creation du personnage '{nom}' : race={race_id}, classe={classe_id}, genre={genre}, apparence={:?}", (a.skin_color, a.face_type, a.hair_style, a.hair_color, a.facial_hair));
                let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::CreateCharacter(
                    quest3d_net::world::CharCreateRequest {
                        name: nom,
                        race: race_id,
                        class: classe_id,
                        gender: genre,
                        skin: a.skin_color,
                        face: a.face_type,
                        hair_style: a.hair_style,
                        hair_color: a.hair_color,
                        facial_hair: a.facial_hair,
                    },
                ));
            }
        } else {
            warn!("[glue] creation : race {race} / classe {classe} inconnues ou monde coupe");
        }
    }
    // TSK-998 : renommage force et services payants (personnalisation, faction, race).
    if let Some((index, nom)) = renommer {
        match persos.get(index.saturating_sub(1)).map(|c| c.guid) {
            Some(guid) => envoyer_au_monde(&world_conn, quest3d_net::world::WorldCommand::RenameCharacter { guid, nom }),
            None => warn!("[glue] renommage : aucun personnage a l'index {index}"),
        }
    }
    if let Some((index, nom, race, sexe)) = service_payant {
        use quest3d_lua::api::glue::RACES_CREATION;
        use quest3d_net::world::personnage::{Apparence, PERSONNALISATION_FACTION, PERSONNALISATION_RACE};
        match persos.get(index.saturating_sub(1)) {
            Some(c) => {
                let apparence = Apparence { sexe: u8::from(sexe == 3), peau: c.skin, visage: c.face, coiffure: c.hair_style, couleur: c.hair_color, pilosite: c.facial_hair };
                let race_id = RACES_CREATION.get(usize::from(race.max(1)) - 1).map_or(c.race, |r| r.0);
                let commande = if c.customization & PERSONNALISATION_FACTION != 0 {
                    quest3d_net::world::WorldCommand::ChangeFactionOrRace { faction: true, guid: c.guid, nom, apparence, race: race_id }
                } else if c.customization & PERSONNALISATION_RACE != 0 {
                    quest3d_net::world::WorldCommand::ChangeFactionOrRace { faction: false, guid: c.guid, nom, apparence, race: race_id }
                } else {
                    quest3d_net::world::WorldCommand::CustomizeCharacter { guid: c.guid, nom, apparence }
                };
                envoyer_au_monde(&world_conn, commande);
            }
            None => warn!("[glue] service payant : aucun personnage a l'index {index}"),
        }
    }
    if let Some(resultat) = service.0.take() {
        use quest3d_net::world::personnage::{EvenementPersonnage as E, REPONSE_SUCCES};
        let code = match &resultat {
            E::Renomme { code, .. } | E::Personnalise { code, .. } | E::FactionOuRaceChangee { code, .. } => Some(*code),
            E::NomsDeclinesPoses { .. } => None,
        };
        match code {
            Some(REPONSE_SUCCES) => {
                info!("[glue] service de personnage accepte : {resultat:?}");
                let _ = engine.lua.load("SetGlueScreen('charselect')").exec().map_err(|e| warn!("[glue] charselect : {e}"));
            }
            Some(code) => {
                warn!("[glue] service de personnage refuse (0x{code:02X})");
                evenement(&engine, "OPEN_STATUS_DIALOG", &["OKAY", message_de_service(code)]);
            }
            None => {}
        }
    }
    if let Some(resultat) = char_create.0.take() {
        use quest3d_net::world::CharCreateResult as R;
        match resultat {
            R::Success => {
                info!("[glue] personnage cree");
                // TSK-1291 : l'avant-jeu 4.4 change d'ecran par `GlueParent_SetScreen` (pas de `SetGlueScreen`).
                let retour = if crate::mode_cata::actif() { "GlueParent_SetScreen('charselect')" } else { "SetGlueScreen('charselect')" };
                let _ = engine.lua.load(retour).exec().map_err(|e| warn!("[glue] charselect : {e}"));
            }
            autre => {
                // Codes consecutifs a 0x2F (succes) : 0x34 PvP, 0x35 serveur plein, 0x36 compte plein,
                // 0x37 file d'attente, 0x38 joueurs existants seulement, 0x39/0x3A extension,
                // 0x3B niveau 55 requis, 0x3C un seul chevalier de la mort.
                let cle = match autre {
                    R::NameInUse => "CHAR_CREATE_NAME_IN_USE",
                    R::Disabled => "CHAR_CREATE_DISABLED",
                    R::Failed => "CHAR_CREATE_FAILED",
                    R::Other(0x34) => "CHAR_CREATE_PVP_TEAMS_VIOLATION",
                    R::Other(0x35) => "CHAR_CREATE_SERVER_LIMIT",
                    R::Other(0x36) => "CHAR_CREATE_ACCOUNT_LIMIT",
                    R::Other(0x37) => "CHAR_CREATE_SERVER_QUEUE",
                    R::Other(0x38) => "CHAR_CREATE_ONLY_EXISTING",
                    R::Other(0x39) => "CHAR_CREATE_EXPANSION",
                    R::Other(0x3A) => "CHAR_CREATE_EXPANSION_CLASS",
                    R::Other(0x3B) => "CHAR_CREATE_LEVEL_REQUIREMENT",
                    R::Other(0x3C) => "CHAR_CREATE_UNIQUE_CLASS_LIMIT",
                    _ => "CHAR_CREATE_ERROR",
                };
                warn!("[glue] creation refusee : {autre:?} -> {cle}");
                let texte = engine.lua.globals().get::<Option<String>>(cle).ok().flatten().unwrap_or_else(|| cle.to_string());
                if crate::mode_cata::actif() {
                    // Boite de l'avant-jeu 4.4 (`OPEN_STATUS_DIALOG` est celle du 3.3.5).
                    let f: Option<quest3d_lua::mlua::Function> = engine.lua.globals().get("GlueDialog_Show").ok();
                    let _ = f.map(|f| f.call::<()>(("OKAY", texte.as_str())).map_err(|e| warn!("[glue] boite de refus : {e}")));
                } else {
                    evenement(&engine, "OPEN_STATUS_DIALOG", &["OKAY", &texte]);
                }
            }
        }
    }
    // TSK-1259 : l'avant-jeu 4.4 ouvre « Suppression du personnage » (`CHAR_DELETE_IN_PROGRESS`) et ne la
    // ferme qu'a `CHARACTER_DELETION_RESULT(succes, jeton d'erreur)`. Le GlueXML 3.3.5 n'a pas cette boite.
    if let Some(resultat) = char_delete.0.take() {
        if crate::mode_cata::actif() {
            use quest3d_lua::mlua::{MultiValue, Value};
            let reussi = matches!(resultat, quest3d_net::world::CharDeleteResult::Success);
            info!("[glue] suppression : {resultat:?}");
            let jeton = engine.lua.create_string(if reussi { "" } else { "CHAR_DELETE_FAILED" });
            if let Ok(jeton) = jeton {
                let args = MultiValue::from_vec(vec![Value::Boolean(reussi), Value::String(jeton)]);
                if let Err(e) = engine.fire_event_with_values("CHARACTER_DELETION_RESULT", args) {
                    warn!("[glue] CHARACTER_DELETION_RESULT : {e}");
                }
            }
        }
    }
    if entrer {
        let guid = connexion.selected_character_guid.or_else(|| {
            let i = engine.state.read().selected_character_index;
            persos.get(i.saturating_sub(1)).map(|c| c.guid)
        });
        if let (Some(guid), Ok(guard)) = (guid, world_conn.handle.lock()) {
            if let Some(handle) = guard.as_ref() {
                info!("[glue] entree en jeu du personnage {guid:#x}");
                let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::SelectCharacter(guid));
            }
        }
    }

    // Etat de l'authentification -> boite d'etat du client.
    let sig = signature_connexion(&connexion.status);
    if sig != etat.connexion {
        etat.connexion = sig;
        match &connexion.status {
            ConnectionStatus::Connecting => evenement(&engine, "OPEN_STATUS_DIALOG", &["CANCEL", "Authenticating"]),
            ConnectionStatus::ConnectFailed(e) => match etat.refus.take() {
                Some(cle) => {
                    let texte = engine.lua.globals().get::<Option<String>>(cle).ok().flatten().unwrap_or_else(|| e.clone());
                    info!("[glue] refus : {e} -> {cle}");
                    evenement(&engine, "OPEN_STATUS_DIALOG", &["OKAY", &sans_balises(&texte)]);
                }
                None => evenement(&engine, "OPEN_STATUS_DIALOG", &["OKAY", e]),
            },
            ConnectionStatus::Connected { realms, .. } => {
                engine.state.write().realms = realms
                    .iter()
                    .map(|r| RealmData {
                        name: r.name.clone(),
                        num_characters: r.characters as u32,
                        invalid: r.flags & 0x02 != 0,
                        realm_type: r.icon as u32,
                        load: (r.population.clamp(0.0, 2.0)) as u32,
                        locked: r.lock != 0,
                        ..Default::default()
                    })
                    .collect();
                // Un seul royaume : le client y entre sans passer par la liste.
                if realms.len() == 1 {
                    rejoindre(0, &params, &mut connexion, &world_conn, &mut world_status);
                } else {
                    evenement(&engine, "CLOSE_STATUS_DIALOG", &[]);
                    evenement(&engine, "OPEN_REALM_LIST", &[]);
                }
            }
            _ => {}
        }
    }

    // Etat du royaume -> boite d'etat, puis ecran des personnages.
    let sig = signature_monde(&world_status.0);
    if sig != etat.monde {
        let avant = std::mem::replace(&mut etat.monde, sig);
        match &world_status.0 {
            WorldStatus::Connecting => evenement(&engine, "OPEN_STATUS_DIALOG", &["CANCEL", "Retrieving character list"]),
            WorldStatus::SelectingCharacter(_) if crate::mode_cata::actif() => {
                if avant != "personnages" {
                    etat_cata(&engine, 0, true, 0, None);
                }
            }
            WorldStatus::SelectingCharacter(_) => {
                evenement(&engine, "CLOSE_STATUS_DIALOG", &[]);
                if avant != "personnages" {
                    let _ = engine.lua.load("SetGlueScreen('charselect')").exec().map_err(|e| warn!("[glue] charselect : {e}"));
                }
            }
            // 4.4 : l'erreur passe par `C_Login.GetLastError`, montree par `GlueParent_UpdateDialogs`.
            WorldStatus::ConnectFailed(e) | WorldStatus::Disconnected(e) if crate::mode_cata::actif() => etat_cata(&engine, 0, false, 0, Some(e)),
            WorldStatus::ConnectFailed(e) | WorldStatus::Disconnected(e) => {
                let _ = engine.lua.load("SetGlueScreen('login')").exec();
                evenement(&engine, "OPEN_STATUS_DIALOG", &["OKAY", e]);
            }
            _ => {}
        }
    }

    // Liste des personnages.
    let liste = match &world_status.0 {
        WorldStatus::SelectingCharacter(c) => Some(c.as_slice()),
        _ => None,
    };
    annoncer_la_liste(&engine, &mut etat, liste);

    // Export : quand l'affichage a bouge (Show/Hide), ou a chaque evenement.
    let generation = engine
        .lua
        .globals()
        .get::<Option<i64>>(quest3d_lua::api::frame::GENERATION_AFFICHAGE)
        .ok()
        .flatten()
        .unwrap_or(0);
    // TSK-1050 C02b : `GlueFrameFadeIn` monte l'opacite par `SetAlpha`, qui ne touche pas la
    // generation d'affichage : l'arene restait figee en plein fondu (ecran de selection voile).
    // On reexporte tant qu'un fondu court, et une fois encore quand il s'acheve.
    let fondu = fondu_en_cours(&engine, crate::mode_cata::actif());
    let fin_de_fondu = etat.fondu && !fondu;
    etat.fondu = fondu;
    let armurerie = crate::gui_host::signature_propre(&engine, crate::gui_host::UiFamily::Armory);
    let armurerie_changee = armurerie != etat.armurerie;
    etat.armurerie = armurerie;
    if generation != etat.generation || fondu || fin_de_fondu || armurerie_changee || !gui_state.arena.by_name.contains_key("GlueParent") {
        etat.generation = generation;
        let sous_arene = crate::gui_host::build_widget_arena_from_lua(&engine.lua, racines());
        crate::gui_host::merge_lua_sub_arena_into_gui_state(&mut gui_state, sous_arene, racines(), ecran);
    }
}

fn rejoindre(
    index: usize,
    params: &ConnectionParams,
    connexion: &mut ConnectionState,
    world_conn: &WorldConnection,
    world_status: &mut WorldStatusRes,
) {
    let ConnectionStatus::Connected { realms, session_key } = &connexion.status else { return };
    let Some(royaume) = realms.get(index) else { return };
    let Some((hote, port)) = royaume.address.rsplit_once(':').and_then(|(h, p)| p.parse::<u16>().ok().map(|p| (h.to_string(), p)))
    else {
        warn!("[glue] adresse de royaume illisible : {}", royaume.address);
        return;
    };
    info!("[glue] royaume '{}' ({hote}:{port})", royaume.name);
    connect_world(world_conn, hote, port, params.username.clone(), session_key.clone(), royaume.id as u32);
    world_status.0 = WorldStatus::Connecting;
    connexion.connected_realm_name = Some(royaume.name.clone());
}

/// A l'entree en jeu : l'avant-jeu quitte l'ecran et le moteur du jeu
/// revient, avant que le HUD n'y charge le FrameXML.
pub fn quitter_le_glue_system(
    runtime: Res<LuaRuntime>,
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    mut monte: ResMut<GlueMonte>,
    mut moteur_du_jeu: ResMut<MoteurDuJeu>,
) {
    monte.0 = false;
    if let Ok(window) = windows.single() {
        let ecran = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
        crate::gui_host::remove_lua_sub_arena_from_gui_state(&mut gui_state, racines(), ecran);
    }
    let jeu = match moteur_du_jeu.0.take() {
        Some(m) => m,
        None => match LuaEngine::new() {
            Ok(m) => m,
            Err(e) => {
                error!("[glue] moteur Lua du jeu : {e}");
                return;
            }
        },
    };
    if let Ok(mut ecrit) = runtime.0.write() {
        *ecrit = jeu;
    }
    info!("[glue] avant-jeu quitte, moteur Lua du jeu remis en place");
}

/// Un cadre du GlueXML est en train d'apparaitre ou de disparaitre (`GlueParent.lua`, `FADEFRAMES`).
pub fn fondu_en_cours(engine: &LuaEngine, cata: bool) -> bool {
    // TSK-1286 : l'interface 4.4 fond ses ecrans par des groupes d'animations (`CharacterSelectUI.FadeIn`), pas
    // par `FADEFRAMES` : sans eux, l'ecran des personnages restait fige a l'alpha du debut du fondu. Les groupes
    // en boucle (lueurs) sont ignores, sinon l'arene serait reexportee a chaque image.
    let code = if cata {
        "if type(FADEFRAMES) == 'table' and #FADEFRAMES > 0 then return true end
         for _, g in ipairs(__QUEST3D_ANIMATIONS__ or {}) do
             if g.__joue and not g.__pause and g.__boucle ~= 'REPEAT' and g.__boucle ~= 'BOUNCE' then return true end
         end
         return false"
    } else {
        "return type(FADEFRAMES) == 'table' and #FADEFRAMES > 0"
    };
    engine.lua.load(code).eval::<bool>().unwrap_or(false)
}

/// Reporte la liste des personnages dans l'etat Lua et previent le GlueXML.
///
/// TSK-1050 C02b : `CHARACTER_LIST_UPDATE` part a chaque liste recue, vide comprise, comme
/// apres un `SMSG_CHAR_ENUM` du client. Il ne partait que pour une liste non vide : avec zero
/// personnage, `UpdateCharacterList` ne tournait jamais et le bouton « Create New Character »
/// restait cache (compte neuf, partie solo sans personnage).
fn annoncer_la_liste(engine: &LuaEngine, etat: &mut EtatGlue, liste: Option<&[quest3d_net::world::CharacterSummary]>) {
    let Some(persos) = liste else {
        if etat.persos.take().is_some() {
            engine.state.write().characters.clear();
        }
        return;
    };
    let cata = crate::mode_cata::actif();
    let guids: Vec<u64> = persos.iter().map(|c| c.guid).collect();
    if etat.persos.as_ref() == Some(&guids) {
        // TSK-1283 : `CharacterSelect_GetCharacterListUpdate` (4.4) attend un nouvel evenement pour remplir la liste.
        if cata && engine.lua.load("local d = __QUEST3D_LISTE_DEMANDEE__ ; __QUEST3D_LISTE_DEMANDEE__ = nil ; return d == true").eval::<bool>().unwrap_or(false) {
            liste_mise_a_jour(engine, persos.len(), cata);
        }
        return;
    }
    etat.persos = Some(guids);
    engine.state.write().characters = persos
        .iter()
        .map(|c| CharacterSelectData {
            name: c.name.clone(),
            race: nom_de(RACES, c.race),
            class: nom_de(CLASSES, c.class),
            race_id: c.race,
            class_id: c.class,
            guid: c.guid,
            level: c.level as u32,
            sex: c.gender,
            flags: c.flags,
            force_name_change: c.flags & quest3d_net::world::personnage::DRAPEAU_RENOMMAGE != 0,
            pcc: c.customization & quest3d_net::world::personnage::PERSONNALISATION_APPARENCE != 0,
            prc: c.customization & quest3d_net::world::personnage::PERSONNALISATION_RACE != 0,
            pfc: c.customization & quest3d_net::world::personnage::PERSONNALISATION_FACTION != 0,
            ..Default::default()
        })
        .collect();
    // TSK-1032 C05 : les instantanes de l'armurerie des personnages de la liste.
    if let Some(dossier) = crate::armurerie_cache::dossier() {
        let noms: Vec<String> = persos.iter().map(|c| c.name.clone()).collect();
        match crate::armurerie_cache::charger_les_caches(&engine.lua, &dossier, &noms) {
            Ok(n) => info!("[glue] armurerie : {n} instantane(s) pour {} personnage(s)", noms.len()),
            Err(e) => warn!("[glue] armurerie : {e}"),
        }
    }
    liste_mise_a_jour(engine, persos.len(), cata);
    // TSK-998 : un personnage a renommer ouvre le dialogue de renommage force du client.
    if let Some(c) = persos.iter().find(|c| c.flags & quest3d_net::world::personnage::DRAPEAU_RENOMMAGE != 0) {
        evenement(engine, "FORCE_RENAME_CHARACTER", &[&c.name]);
    }
}

/// `CHARACTER_LIST_UPDATE` ; l'interface 4.4 recoit la taille de la liste (`listSize`).
fn liste_mise_a_jour(engine: &LuaEngine, taille: usize, cata: bool) {
    let args = if cata { vec![quest3d_lua::mlua::Value::Integer(taille as quest3d_lua::mlua::Integer)] } else { Vec::new() };
    if let Err(e) = engine.fire_event_with_values("CHARACTER_LIST_UPDATE", quest3d_lua::mlua::MultiValue::from_vec(args)) {
        warn!("[glue] CHARACTER_LIST_UPDATE : {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;


    /// La chaine GlueXML montee donne l'ecran de connexion visible sous
    /// `GlueParent`, et lui seul parmi les ecrans.
    #[test]
    fn l_ecran_de_connexion_s_exporte_sous_glueparent() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let moteur = LuaEngine::new().unwrap();
        crate::gui_host::init_glue_lua(&moteur, "wotlk-stock").unwrap();
        moteur.lua.load("SetGlueScreen('login')").exec().unwrap();
        let visibles: (bool, bool, bool) = moteur
            .lua
            .load("return AccountLogin:IsShown(), CharacterSelect:IsShown(), RealmList:IsShown()")
            .eval()
            .unwrap();
        assert_eq!(visibles, (true, false, false));
        let arene = crate::gui_host::build_widget_arena_from_lua(&moteur.lua, &RACINES);
        assert!(arene.by_name.contains_key("AccountLoginAccountEdit"), "champ du compte absent de l'arene");
    }

    /// TSK-1184 : l'`OnLoad` d'`AccountLogin` ne doit plus echouer (`GetBuildInfo` a quatre retours :
    /// « bad argument #6 to 'natif' ») ; la ligne de version est celle du client.
    #[test]
    fn tsk1184_la_version_de_l_ecran_de_connexion() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let moteur = LuaEngine::new().unwrap();
        crate::gui_host::init_glue_lua(&moteur, "wotlk-stock").unwrap();
        let texte: String = moteur.lua.load("return AccountLoginVersion:GetText() or ''").eval().unwrap();
        assert_eq!(texte, "Version 3.3.5 (12340) (Release)\nJun 24 2010");
        // Le moteur du jeu garde la signature des addons (TSK-934).
        let jeu = LuaEngine::new().unwrap();
        let n: i32 = jeu.lua.load("return select('#', GetBuildInfo())").eval().unwrap();
        assert_eq!(n, 4);
    }

    /// TSK-1106 C02 : un appui au centre de chaque champ de l'ecran de connexion doit atteindre ce
    /// champ. Sur le telephone, un tap sur Port laissait le focus au mot de passe : le hit-test ne
    /// tombait pas sur une zone de saisie et le pont Lua rendait le focus au dernier champ nomme.
    #[test]
    fn chaque_champ_de_connexion_prend_l_appui_en_son_centre() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let moteur = LuaEngine::new().unwrap();
        crate::gui_host::init_glue_lua(&moteur, "wotlk-stock").unwrap();
        moteur.lua.load("SetGlueScreen('login')").exec().unwrap();
        // L'ecran du telephone en paysage (2340x1080 physiques, echelle 1).
        let ecran = quest3d_gui::Rect { x: 0.0, y: 0.0, w: 2340.0, h: 1080.0 };
        let mut etat = quest3d_gui::GuiState::default();
        let arene = crate::gui_host::build_widget_arena_from_lua(&moteur.lua, &RACINES);
        crate::gui_host::merge_lua_sub_arena_into_gui_state(&mut etat, arene, &RACINES, ecran);
        let mut ratés = Vec::new();
        for champ in ["AccountLoginAccountEdit", "AccountLoginPasswordEdit", "Quest3DServerEdit", "Quest3DPortEdit"] {
            let idx = *etat.arena.by_name.get(champ).unwrap_or_else(|| panic!("{champ} absent de l'arene"));
            let r = *etat.rects.get(&idx).unwrap_or_else(|| panic!("{champ} sans rectangle"));
            let centre = bevy::prelude::Vec2::new(r.x + r.w / 2.0, r.y + r.h / 2.0);
            let touche = quest3d_gui::input::topmost_widget_at(&etat, centre);
            if touche != Some(idx) {
                let pile: Vec<String> = quest3d_gui::input::widgets_at(&etat, centre).into_iter().map(|(_, n, k)| format!("{n} {k:?}")).collect();
                ratés.push(format!("{champ} : retenu {:?}, pile {pile:?}", touche.map(|i| etat.arena.nodes[i].name.clone())));
            }
        }
        assert!(ratés.is_empty(), "appuis perdus : {ratés:#?}");
    }

    /// Un refus d'AzerothCore (0x04) et un serveur injoignable donnent les
    /// chaines du client, qui existent dans `GlueStrings`.
    #[test]
    fn les_refus_prennent_les_chaines_du_client() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        use quest3d_net::auth::handler::AuthError;
        assert_eq!(message_du_client(&AuthError::LogonProofFailed(0x04)), "LOGIN_UNKNOWN_ACCOUNT");
        assert_eq!(message_du_client(&AuthError::Io("refused".into())), "LOGIN_FAILED");
        let moteur = LuaEngine::new().unwrap();
        crate::gui_host::init_glue_lua(&moteur, "wotlk-stock").unwrap();
        for code in [0x03u8, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0C, 0x42] {
            let cle = message_du_client(&AuthError::LogonProofFailed(code));
            assert!(moteur.lua.globals().get::<Option<String>>(cle).unwrap().is_some(), "{cle} absente des chaines");
        }
        assert_eq!(
            sans_balises("<html><body><p align=\"CENTER\">Un <a href=\"x\">lien</a>.</p><p>A&amp;B</p></body></html>"),
            "Un lien.\nA&B"
        );
    }

    /// Les intentions de la boite d'etat et du retour arriere arrivent a l'hote.
    #[test]
    fn annuler_et_quitter_le_royaume_sont_des_intentions() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let moteur = LuaEngine::new().unwrap();
        crate::gui_host::init_glue_lua(&moteur, "wotlk-stock").unwrap();
        moteur.lua.load("StatusDialogClick() CharacterSelect_Exit()").exec().unwrap();
        let s = moteur.state.read();
        assert!(s.pending_cancel_login && s.pending_disconnect);
        assert_eq!(s.current_glue_screen, "login");
    }

    /// TSK-1050 C02b : une liste vide recue montre « Create New Character », comme le client.
    #[test]
    fn tsk1050_une_liste_vide_montre_le_bouton_de_creation() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let moteur = LuaEngine::new().unwrap();
        crate::gui_host::init_glue_lua(&moteur, "wotlk-stock").unwrap();
        moteur.state.write().realms.push(quest3d_lua::RealmData { name: "Quest3D".into(), ..Default::default() });
        moteur.lua.load("SetGlueScreen('charselect')").exec().unwrap();
        let mut etat = EtatGlue::default();
        annoncer_la_liste(&moteur, &mut etat, None);
        let avant: bool = moteur.lua.load("return CharSelectCreateCharacterButton:IsShown()").eval().unwrap();
        annoncer_la_liste(&moteur, &mut etat, Some(&[]));
        let apres: bool = moteur.lua.load("return CharSelectCreateCharacterButton:IsShown()").eval().unwrap();
        assert!(!avant, "pas de liste recue : rien a montrer");
        assert!(apres, "liste vide recue : le bouton de creation doit paraitre");
        assert_eq!(etat.persos, Some(vec![]));
    }

    /// TSK-1431 : creation par le code de l'ecran Blizzard : classe Paladin, race Nain (2e de l'Alliance), puis
    /// « Creer » : la demande part avec la race et la classe choisies (positions 2, 2), quel que soit l'ordre des clics.
    #[test]
    fn tsk1431_la_creation_garde_la_race_et_la_classe_choisies() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let moteur = LuaEngine::new().unwrap();
        crate::gui_host::init_glue_lua(&moteur, "wotlk-stock").unwrap();
        moteur.lua.load("SetGlueScreen('charcreate')").exec().unwrap();
        let r: String = moteur
            .lua
            .load(
                r#"
                local function f(n) local b = _G[n]; if not b then return n .. "=absent" end
                    if b.SetChecked then b:SetChecked(1) end
                    local s = b:GetScript("OnClick"); if s then s(b, "LeftButton") end
                    local _, _, c = GetSelectedClass()
                    return n .. " -> race " .. tostring(GetSelectedRace()) .. " classe " .. tostring(c) end
                local t = {}
                table.insert(t, f("CharacterCreateClassButton2"))
                table.insert(t, f("CharacterCreateRaceButton2"))
                table.insert(t, f("CharacterCreateClassButton2"))
                CharacterCreateNameEdit:SetText("Testp")
                table.insert(t, f("CharCreateOkayButton"))
                return table.concat(t, " | ")
            "#,
            )
            .eval()
            .unwrap();
        let demande = moteur.state.read().pending_char_create.clone();
        assert_eq!(demande.map(|d| (d.1, d.2)), Some((2, 2)), "{r}");
    }

    /// TSK-1431 (b) : sur l'ecran de creation exporte comme en jeu, le centre de chaque case de race et de
    /// classe touche cette case (et pas sa voisine), et cliquer nain puis paladin par le chemin de l'hote
    /// (`fire_frame_script_with_args`, qui coche la case avant son `OnClick`) demande nain paladin.
    #[test]
    fn tsk1431_chaque_case_de_classe_recoit_son_clic() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let moteur = LuaEngine::new().unwrap();
        crate::gui_host::init_glue_lua(&moteur, "wotlk-stock").unwrap();
        moteur.lua.load("SetGlueScreen('charcreate')").exec().unwrap();
        let cases: Vec<String> = (1..=10)
            .map(|i| format!("CharacterCreateRaceButton{i}"))
            .chain((1..=10).map(|i| format!("CharacterCreateClassButton{i}")))
            .collect();
        let (mut ecarts, mut vues) = (Vec::new(), 0);
        // 4:3, 16:10, 16:9, 21:9 (largeur en unites d'interface pour 768 de haut).
        for (largeur, nom) in [1024.0, 1228.8, 1365.3, 1792.0].into_iter().flat_map(|l| cases.iter().map(move |n| (l, n))) {
            let ecran = quest3d_gui::Rect { x: 0.0, y: 0.0, w: largeur, h: 768.0 };
            // Le survol montre l'infobulle de la case (`OnEnter`) : elle est la quand le clic tombe.
            moteur.fire_frame_script_with_args(nom, "OnEnter", Default::default(), None).unwrap();
            let mut gui_state = quest3d_gui::GuiState::default();
            let arene = crate::gui_host::build_widget_arena_from_lua(&moteur.lua, racines());
            crate::gui_host::merge_lua_sub_arena_into_gui_state(&mut gui_state, arene, racines(), ecran);
            let a = &gui_state.arena;
            moteur.fire_frame_script_with_args(nom, "OnLeave", Default::default(), None).unwrap();
            let Some(i) = a.find(nom).filter(|&i| a.is_visible(i)) else { continue };
            vues += 1;
            let r = gui_state.rects[&i];
            for p in [Vec2::new(r.x + r.w / 2.0, r.y + r.h / 2.0), Vec2::new(r.x + r.w - 2.0, r.y + r.h - 2.0), Vec2::new(r.x + 2.0, r.y + 2.0)] {
                let touche = quest3d_gui::input::topmost_widget_at(&gui_state, p).map(|k| a.nodes[k].name.clone());
                if touche.as_deref() != Some(nom.as_str()) {
                    ecarts.push(format!("{largeur} {nom} {r:?} {p:?} -> {touche:?}"));
                }
            }
        }
        assert!(vues >= 4 * 19, "cases visibles : {vues}");
        assert!(ecarts.is_empty(), "clics detournes : {ecarts:?}");
        let clic = |nom: &str| {
            let b = moteur.lua.create_string("LeftButton").unwrap();
            moteur.fire_frame_script_with_args(nom, "OnClick", mlua_multi(b), None).unwrap();
        };
        clic("CharacterCreateRaceButton2");
        clic("CharacterCreateClassButton2");
        // Cases en surbrillance dans l'arene exportee : la coche (region anonyme du gabarit) dessinee, et au-dessus
        // de l'icone (`NormalTexture`), sinon elle est cachee dessous.
        let surbrillance = |genre: &str| -> Vec<u8> {
            let ecran = quest3d_gui::Rect { x: 0.0, y: 0.0, w: 1228.8, h: 768.0 };
            let mut gui_state = quest3d_gui::GuiState::default();
            let arene = crate::gui_host::build_widget_arena_from_lua(&moteur.lua, racines());
            crate::gui_host::merge_lua_sub_arena_into_gui_state(&mut gui_state, arene, racines(), ecran);
            let a = &gui_state.arena;
            (1..=10u8)
                .filter(|i| {
                    let Some(b) = a.find(&format!("CharacterCreate{genre}Button{i}")) else { return false };
                    let icone = a.find(&format!("CharacterCreate{genre}Button{i}NormalTexture")).map_or(0, |k| a.nodes[k].draw_layer);
                    a.nodes[b].children.iter().any(|&k| a.nodes[k].name.is_empty() && a.is_visible(k) && a.nodes[k].draw_layer > icone)
                })
                .collect()
        };
        assert_eq!((surbrillance("Race"), surbrillance("Class")), (vec![2], vec![2]), "nain et paladin en surbrillance");
        moteur.lua.load("CharacterCreateNameEdit:SetText('Testp') CharacterCreate_Okay()").exec().unwrap();
        let demande = moteur.state.write().pending_char_create.take();
        assert_eq!(demande.map(|d| (d.1, d.2)), Some((2, 2)), "nain paladin");
        // Paladin clique sous l'elfe de la nuit (case grisee : refuse), puis nain : la classe reste guerrier, et
        // c'est guerrier qui est en surbrillance ; ce qui est montre est ce qui est cree.
        clic("CharacterCreateRaceButton3");
        clic("CharacterCreateClassButton1");
        clic("CharacterCreateClassButton2");
        clic("CharacterCreateRaceButton2");
        assert_eq!((surbrillance("Race"), surbrillance("Class")), (vec![2], vec![1]));
        moteur.lua.load("CharacterCreate_Okay()").exec().unwrap();
        let demande = moteur.state.write().pending_char_create.take();
        assert_eq!(demande.map(|d| (d.1, d.2)), Some((2, 1)));
    }

    fn mlua_multi(s: quest3d_lua::mlua::String) -> quest3d_lua::mlua::MultiValue {
        quest3d_lua::mlua::MultiValue::from_vec(vec![quest3d_lua::mlua::Value::String(s)])
    }

    /// TSK-1132 : apres une deconnexion, l'avant-jeu est remonte dans un moteur neuf (ecran de connexion,
    /// boite « Retrieving character list »), puis la liste arrive : un seul ecran de glue reste visible,
    /// la selection des personnages, et aucun cadre du jeu ne reste dans l'arene.
    #[test]
    fn tsk1132_apres_la_deconnexion_un_seul_ecran_de_glue() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let ecran = quest3d_gui::Rect { x: 0.0, y: 0.0, w: 1228.8, h: 768.0 };
        // L'arene du jeu, comme avant la deconnexion.
        let mut gui_state = quest3d_gui::GuiState::default();
        let mut jeu = quest3d_gui::WidgetArena::default();
        jeu.push(quest3d_gui::WidgetNode { name: "MainMenuBar".into(), visible: true, ..Default::default() });
        gui_state.load(jeu, ecran);
        // Remontage, comme `glue_lua_system` quand `GlueMonte` est faux.
        let moteur = LuaEngine::new().unwrap();
        crate::gui_host::init_glue_lua(&moteur, "wotlk-stock").unwrap();
        moteur.lua.load("SetGlueScreen('login')").exec().unwrap();
        gui_state.load(quest3d_gui::WidgetArena::default(), ecran);
        moteur.state.write().realms.push(quest3d_lua::RealmData { name: "AzerothCore".into(), ..Default::default() });
        // Le monde est encore joint : la liste est redemandee, puis arrive.
        evenement(&moteur, "OPEN_STATUS_DIALOG", &["CANCEL", "Retrieving character list"]);
        let dialogue: bool = moteur.lua.load("return GlueDialog:IsShown()").eval().unwrap();
        assert!(dialogue, "la boite d'attente s'ouvre pendant la demande de la liste");
        evenement(&moteur, "CLOSE_STATUS_DIALOG", &[]);
        moteur.lua.load("SetGlueScreen('charselect')").exec().unwrap();
        let mut etat = EtatGlue::default();
        annoncer_la_liste(&moteur, &mut etat, Some(&[]));
        let arene = crate::gui_host::build_widget_arena_from_lua(&moteur.lua, racines());
        crate::gui_host::merge_lua_sub_arena_into_gui_state(&mut gui_state, arene, racines(), ecran);
        let a = &gui_state.arena;
        assert!(a.find("MainMenuBar").is_none(), "aucun cadre du jeu ne reste dans l'arene");
        let visibles: Vec<&str> = ["AccountLogin", "CharacterSelect", "RealmList", "CharacterCreate", "GlueDialog"]
            .into_iter()
            .filter(|n| a.find(n).is_some_and(|i| a.is_visible(i)))
            .collect();
        assert_eq!(visibles, vec!["CharacterSelect"], "un seul ecran de glue visible apres la deconnexion");
        assert_eq!(moteur.state.read().current_glue_screen, "charselect");
    }

    /// TSK-1050 C02b : un fondu du GlueXML se voit, l'hote doit reexporter tant qu'il court.
    #[test]
    fn tsk1050_un_fondu_du_glue_se_voit() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let moteur = LuaEngine::new().unwrap();
        crate::gui_host::init_glue_lua(&moteur, "wotlk-stock").unwrap();
        moteur.lua.load("FADEFRAMES = {}").exec().unwrap();
        assert!(!fondu_en_cours(&moteur, false));
        moteur.lua.load("SetGlueScreen('charselect')").exec().unwrap();
        assert!(fondu_en_cours(&moteur, false), "CharacterSelect_OnShow lance GlueFrameFadeIn");
    }

    /// TSK-1286 : en Cata, un fondu par groupe d'animations se voit ; une animation en boucle, non ; WotLK ignore
    /// les groupes d'animations comme avant.
    #[test]
    fn tsk1286_un_fondu_par_animation_se_voit_en_cata() {
        let moteur = LuaEngine::new().unwrap();
        moteur.lua.load(r#"
            local f = CreateFrame("Frame")
            Fondu = f:CreateAnimationGroup() ; local a = Fondu:CreateAnimation("Alpha") ; a:SetFromAlpha(0) ; a:SetToAlpha(1) ; a:SetDuration(10)
            Lueur = f:CreateAnimationGroup() ; Lueur:SetLooping("REPEAT") ; local b = Lueur:CreateAnimation("Alpha") ; b:SetDuration(1)
            Lueur:Play()
        "#).exec().unwrap();
        assert!(!fondu_en_cours(&moteur, true), "une boucle n'est pas un fondu");
        moteur.lua.load("Fondu:Play()").exec().unwrap();
        assert!(fondu_en_cours(&moteur, true));
        assert!(!fondu_en_cours(&moteur, false), "WotLK : inchange");
        moteur.lua.load("Fondu:Stop()").exec().unwrap();
        assert!(!fondu_en_cours(&moteur, true));
    }

    /// TSK-1032 C05 : a la selection, le bouton « Armurerie » montre l'instantane du personnage
    /// choisi (relu du disque a l'arrivee de la liste), dans l'arene de l'avant-jeu.
    #[test]
    fn tsk1032_l_armurerie_s_ouvre_depuis_la_selection() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let dossier = quest3d_plateforme::env::temp_dir().join(format!("q3d-armurerie-glue-{}", std::process::id()));
        quest3d_plateforme::fs::create_dir_all(&dossier).unwrap();
        quest3d_plateforme::fs::write(
            crate::armurerie_cache::fichier_du_personnage(&dossier, "Toile"),
            r#"{"entete":{"nom":"Toile","niveau":60},"objets":{"16":{"nom":"Worn Shortsword","qualite":4}},"listes":{"1":[["Strength","47"]]}}"#,
        )
        .unwrap();
        let moteur = LuaEngine::new().unwrap();
        crate::gui_host::init_glue_lua(&moteur, "wotlk-stock").unwrap();
        let n = crate::armurerie_cache::charger_les_caches(&moteur.lua, &dossier, &["Toile".into(), "Sansdonnees".into()]).unwrap();
        assert_eq!(n, 1, "un seul instantane sur disque");
        moteur.state.write().characters = vec![
            CharacterSelectData { name: "Toile".into(), level: 60, ..Default::default() },
            CharacterSelectData { name: "Sansdonnees".into(), level: 1, ..Default::default() },
        ];
        moteur.lua.load("SetGlueScreen('charselect') CharacterSelect.selectedIndex = 1").exec().unwrap();
        let (parent, texte): (String, String) = moteur
            .lua
            .load("local b = Quest3DArmoryCharSelectButton return b:GetParent():GetName(), b:GetText()")
            .eval()
            .expect("bouton de la selection");
        assert_eq!(parent, "CharacterSelectUI");
        assert!(texte == "Armory" || texte == "Armurerie");
        moteur.lua.load("Quest3DArmoryCharSelectButton:Click()").exec().unwrap();
        let (visible, nom, arme): (bool, String, String) = moteur
            .lua
            .load("return Quest3DArmoryFrame:IsVisible(), Quest3DArmoryFrame.nom:GetText(), Quest3DArmorySlot16.nom:GetText()")
            .eval()
            .unwrap();
        assert!(visible, "visible sous GlueParent");
        assert_eq!((nom.as_str(), arme.as_str()), ("Toile", "Worn Shortsword"));
        let arene = crate::gui_host::build_widget_arena_from_lua(&moteur.lua, &RACINES);
        assert!(arene.by_name.contains_key("Quest3DArmoryCharSelectButton"), "bouton exporte avec l avant-jeu");
        assert!(arene.by_name.contains_key("Quest3DArmoryFrame"), "armurerie exportee avec l avant-jeu");
        // Personnage sans instantane : l'ecran s'ouvre quand meme, et le dit.
        moteur.lua.load("Quest3DArmoryFrame:Hide() CharacterSelect.selectedIndex = 2 Quest3DArmoryCharSelectButton:Click()").exec().unwrap();
        let nom: String = moteur.lua.load("return Quest3DArmoryFrame.nom:GetText()").eval().unwrap();
        assert_eq!(nom, "Sansdonnees");
        let _ = quest3d_plateforme::fs::remove_dir_all(&dossier);
    }
}
